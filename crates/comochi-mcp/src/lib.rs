//! Model Context Protocol over stdio, for both the stateless 2026-07-28
//! revision and the older `initialize` handshake.
//!
//! This only translates: each tool call becomes one call on the [`Daemon`].

use comochi_proto::{method, tools, Response, INSTRUCTIONS, SIMPLE_INSTRUCTIONS};
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};

const MODERN: &str = "2026-07-28";
const LEGACY: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// Where tool calls go.
pub trait Daemon {
    /// Failures to reach it are reported as an error response.
    fn call(&mut self, method: &str, params: Value) -> Response;
}

/// Which tools a client is offered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    /// Everything.
    #[default]
    Full,
    /// Two tools with flat arguments, for small models.
    Simple,
}

impl Profile {
    fn methods(self) -> &'static [&'static str] {
        match self {
            Profile::Full => &method::AGENT,
            Profile::Simple => &method::SIMPLE,
        }
    }
    fn definitions(self) -> Value {
        match self {
            Profile::Full => tools::definitions(),
            Profile::Simple => tools::simple(),
        }
    }
    fn instructions(self) -> &'static str {
        match self {
            Profile::Full => INSTRUCTIONS,
            Profile::Simple => SIMPLE_INSTRUCTIONS,
        }
    }
}

fn server_info() -> Value {
    json!({"name": "comochi", "version": env!("CARGO_PKG_VERSION")})
}

struct Failure {
    code: i32,
    message: String,
    data: Option<Value>,
}

impl Failure {
    fn new(code: i32, message: impl Into<String>) -> Self {
        Failure {
            code,
            message: message.into(),
            data: None,
        }
    }
}

fn versions() -> Vec<&'static str> {
    let mut all = vec![MODERN];
    all.extend_from_slice(LEGACY);
    all
}

fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn dispatch(
    daemon: &mut dyn Daemon,
    profile: Profile,
    name: &str,
    params: &Value,
) -> Result<Value, Failure> {
    let declared = params["_meta"]["io.modelcontextprotocol/protocolVersion"].as_str();
    let modern = declared.is_some();
    if let Some(version) = declared {
        if !versions().contains(&version) {
            return Err(Failure {
                code: -32022,
                message: "Unsupported protocol version".into(),
                data: Some(json!({"supported": versions(), "requested": version})),
            });
        }
    }
    let mut result: Map<String, Value> = match name {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or("");
            let version = LEGACY
                .iter()
                .find(|&&v| v == asked)
                .copied()
                .unwrap_or(LEGACY[0]);
            object(json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": server_info(),
                "instructions": profile.instructions()
            }))
        }
        "server/discover" => object(json!({
            "resultType": "complete",
            "supportedVersions": versions(),
            "capabilities": {"tools": {}},
            "instructions": profile.instructions(),
            "ttlMs": 3_600_000,
            "cacheScope": "public",
            "_meta": {"io.modelcontextprotocol/serverInfo": server_info()}
        })),
        "ping" => Map::new(),
        "tools/list" => {
            let mut result = object(json!({"tools": profile.definitions()}));
            if modern {
                result.insert("ttlMs".into(), json!(3_600_000));
                result.insert("cacheScope".into(), json!("public"));
            }
            result
        }
        "tools/call" => {
            let tool = params["name"]
                .as_str()
                .ok_or_else(|| Failure::new(-32602, "missing tool name"))?;
            // Only agent methods: the others are for CoMochi's own programs.
            if !profile.methods().contains(&tool) {
                return Err(Failure::new(-32602, format!("Unknown tool: {tool}")));
            }
            let arguments = match &params["arguments"] {
                Value::Null => json!({}),
                Value::Object(map) => Value::Object(map.clone()),
                _ => return Err(Failure::new(-32602, "arguments must be an object")),
            };
            let response = daemon.call(tool, arguments);
            object(json!({"content": response.content, "isError": !response.ok}))
        }
        _ => return Err(Failure::new(-32601, format!("Method not found: {name}"))),
    };
    if modern {
        result.insert("resultType".into(), json!("complete"));
    }
    Ok(Value::Object(result))
}

/// The response line for one incoming line, if it calls for one.
pub fn handle(daemon: &mut dyn Daemon, profile: Profile, line: &str) -> Option<String> {
    let error = |id: Value, f: Failure| {
        let mut e = json!({"code": f.code, "message": f.message});
        if let Some(data) = f.data {
            e["data"] = data;
        }
        json!({"jsonrpc": "2.0", "id": id, "error": e}).to_string()
    };
    let message: Value = match serde_json::from_str(line) {
        Ok(m) => m,
        Err(_) => return Some(error(Value::Null, Failure::new(-32700, "Parse error"))),
    };
    if !message.is_object() {
        return Some(error(Value::Null, Failure::new(-32600, "Invalid request")));
    }
    // Notifications and responses need no answer.
    let id = message.get("id").cloned()?;
    let name = message["method"].as_str()?;
    Some(match dispatch(daemon, profile, name, &message["params"]) {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string(),
        Err(f) => error(id, f),
    })
}

/// Serves until the input closes.
pub fn serve(
    daemon: &mut dyn Daemon,
    profile: Profile,
    mut input: impl BufRead,
    mut output: impl Write,
) -> std::io::Result<()> {
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        if input.read_until(b'\n', &mut buffer)? == 0 {
            return Ok(());
        }
        let line = String::from_utf8_lossy(&buffer);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(response) = handle(daemon, profile, line) {
            writeln!(output, "{response}")?;
            output.flush()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Recorder(Vec<(String, Value)>);

    impl Daemon for Recorder {
        fn call(&mut self, method: &str, params: Value) -> Response {
            self.0.push((method.into(), params));
            if method == "act" {
                Response::error(0, "nope")
            } else {
                Response::ok(0, "fine")
            }
        }
    }

    fn rpc(daemon: &mut Recorder, method: &str, params: Value) -> Value {
        let line = json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params});
        let reply: Value =
            serde_json::from_str(&handle(daemon, Profile::Full, &line.to_string()).unwrap())
                .unwrap();
        assert_eq!(reply["id"], 7);
        reply
    }

    #[test]
    fn both_protocol_eras_are_served() {
        let mut d = Recorder::default();
        let old = rpc(
            &mut d,
            "initialize",
            json!({"protocolVersion": "2025-06-18"}),
        );
        assert_eq!(old["result"]["protocolVersion"], "2025-06-18");
        assert!(old["result"]["resultType"].is_null());
        let unknown = rpc(
            &mut d,
            "initialize",
            json!({"protocolVersion": "1999-01-01"}),
        );
        assert_eq!(unknown["result"]["protocolVersion"], "2025-11-25");

        let meta = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28"});
        let found = rpc(&mut d, "server/discover", json!({"_meta": meta}));
        assert_eq!(found["result"]["resultType"], "complete");
        assert_eq!(found["result"]["supportedVersions"][0], "2026-07-28");
        let list = rpc(&mut d, "tools/list", json!({"_meta": meta}));
        assert_eq!(list["result"]["resultType"], "complete");
        assert!(list["result"]["ttlMs"].is_number());
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 9);

        let bad = json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "1900-01-01"}});
        assert_eq!(rpc(&mut d, "tools/list", bad)["error"]["code"], -32022);
    }

    #[test]
    fn the_small_profile_offers_two_tools_and_no_way_past_them() {
        let mut d = Recorder::default();
        let mut ask = |method: &str, params: Value| -> Value {
            let line = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
            let reply = handle(&mut d, Profile::Simple, &line.to_string()).unwrap();
            serde_json::from_str(&reply).unwrap()
        };
        let list = ask("tools/list", json!({}));
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 2);
        let done = ask(
            "tools/call",
            json!({"name": "do", "arguments": {"action": "wait"}}),
        );
        assert_eq!(done["result"]["isError"], false);
        // `act` would skip the question before a press that cannot be undone.
        assert_eq!(
            ask("tools/call", json!({"name": "act"}))["error"]["code"],
            -32602
        );
    }

    #[test]
    fn tool_calls_pass_through_and_errors_are_marked() {
        let mut d = Recorder::default();
        let ok = rpc(&mut d, "tools/call", json!({"name": "apps"}));
        assert_eq!(ok["result"]["isError"], false);
        assert_eq!(ok["result"]["content"][0]["text"], "fine");
        let failed = rpc(
            &mut d,
            "tools/call",
            json!({"name": "act", "arguments": {"w": 1}}),
        );
        assert_eq!(failed["result"]["isError"], true);
        assert_eq!(d.0[1], ("act".to_string(), json!({"w": 1})));
    }

    #[test]
    fn administration_is_not_a_tool_and_garbage_is_answered() {
        let mut d = Recorder::default();
        for name in ["shutdown", "desktop", "hello", "nope"] {
            let reply = rpc(&mut d, "tools/call", json!({"name": name}));
            assert_eq!(reply["error"]["code"], -32602, "{name}");
        }
        assert!(d.0.is_empty());
        let parse: Value =
            serde_json::from_str(&handle(&mut d, Profile::Full, "{not json").unwrap()).unwrap();
        assert_eq!(parse["error"]["code"], -32700);
        assert_eq!(rpc(&mut d, "no/such", json!({}))["error"]["code"], -32601);
        // A notification gets no reply.
        assert!(handle(
            &mut d,
            Profile::Full,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#
        )
        .is_none());
    }
}
