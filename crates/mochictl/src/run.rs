//! `mochictl run`: a small loop that lets any model with an OpenAI-compatible
//! address do a task, through the same two simple tools MCP clients get. It is
//! an ordinary client of the daemon, so every rule still applies.
//!
//! Small models are helped along: the screen is sent without being asked for,
//! old screens are dropped, calls written as text are understood, and going
//! round in circles ends the run.

use comochi_proto::{method, tools, Response, SIMPLE_INSTRUCTIONS};
use comochi_win::http::{self, Address};
use serde_json::{json, Value};
use std::time::Duration;

/// Where local model servers usually listen.
const USUAL: [&str; 3] = [
    "http://127.0.0.1:11434/v1",
    "http://127.0.0.1:1234/v1",
    "http://127.0.0.1:8080/v1",
];
const KEY: &str = "COMOCHI_MODEL_KEY";
/// Calls taken from one reply.
const AT_ONCE: usize = 4;
/// The same call with the same result, this many times, ends the run.
const CIRCLES: usize = 3;
/// Results kept in full; older ones shrink to their first line.
const RECENT: usize = 2;
/// How long the person may take to answer a question, in tries of two seconds.
const PATIENCE: u32 = 60;

pub struct Server {
    address: Address,
    model: String,
    key: Option<String>,
}

impl Server {
    pub fn find(url: Option<&str>, model: Option<&str>, remote: bool) -> Result<Server, String> {
        let key = std::env::var(KEY).ok().filter(|k| !k.is_empty());
        let candidates: Vec<Address> = match url {
            Some(url) => vec![Address::parse(url)?],
            None => USUAL
                .iter()
                .filter_map(|u| Address::parse(u).ok())
                .collect(),
        };
        let mut problem = String::new();
        for address in candidates {
            if !address.is_here() && !remote {
                return Err(format!(
                    "{} is not this PC. What is on screen would be sent there; add --remote if \
                     that is all right",
                    address.host
                ));
            }
            if let (Some(model), true) = (model, url.is_some()) {
                return Ok(Server {
                    address,
                    model: model.into(),
                    key,
                });
            }
            match first_model(&address, key.as_deref()) {
                Ok(first) => {
                    return Ok(Server {
                        address,
                        model: model.map_or(first, str::to_string),
                        key,
                    })
                }
                Err(e) => problem = e,
            }
        }
        Err(if url.is_some() {
            problem
        } else {
            "no model server is running on this PC (looked for Ollama, LM Studio and llama.cpp); \
             start one, or give its address with --url"
                .into()
        })
    }

    pub fn describe(&self) -> String {
        format!(
            "{} at {}:{}",
            self.model, self.address.host, self.address.port
        )
    }

    pub fn chat(&mut self, mut body: Value) -> Result<Value, String> {
        body["model"] = json!(self.model);
        let ask = |body: &Value| {
            http::json(
                &self.address,
                "/chat/completions",
                Some(&body.to_string()),
                self.key.as_deref(),
            )
        };
        let (mut status, mut answer) = ask(&body)?;
        // Several newer models choose their own.
        if status == 400 && String::from_utf8_lossy(&answer).contains("temperature") {
            if let Some(body) = body.as_object_mut() {
                body.remove("temperature");
            }
            (status, answer) = ask(&body)?;
        }
        if status != 200 {
            let text: String = String::from_utf8_lossy(&answer).chars().take(300).collect();
            return Err(format!("the model server answered {status}: {text}"));
        }
        serde_json::from_slice(&answer).map_err(|e| format!("the model's answer is not JSON: {e}"))
    }
}

fn first_model(address: &Address, key: Option<&str>) -> Result<String, String> {
    let (status, answer) = http::json(address, "/models", None, key)?;
    let list: Value = serde_json::from_slice(&answer).unwrap_or_default();
    list["data"][0]["id"]
        .as_str()
        .filter(|_| status == 200)
        .map(str::to_string)
        .ok_or_else(|| {
            format!(
                "{}:{} lists no models ({status}); name one with --model",
                address.host, address.port
            )
        })
}

/// The MCP tool definitions in the shape chat completions use.
fn functions() -> Value {
    let simple = tools::simple();
    let list: Vec<Value> = simple
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            json!({"type": "function", "function": {
                "name": t["name"],
                "description": t["description"],
                "parameters": t["inputSchema"]
            }})
        })
        .collect();
    Value::Array(list)
}

/// What a model said without its private thinking.
fn spoken(message: &Value) -> String {
    let mut text = message["content"].as_str().unwrap_or_default().to_string();
    while let Some(start) = text.find("<think>") {
        match text[start..].find("</think>") {
            Some(end) => text.replace_range(start..start + end + "</think>".len(), ""),
            None => text.truncate(start),
        }
    }
    text.trim().to_string()
}

/// The first complete JSON object in a text.
fn object_in(text: &str) -> Option<Value> {
    text.match_indices('{').find_map(|(at, _)| {
        serde_json::Deserializer::from_str(&text[at..])
            .into_iter::<Value>()
            .next()?
            .ok()
    })
}

/// A call as (tool, arguments), from the ways models write one.
fn call_from(value: &Value) -> Option<(String, Value)> {
    let f = if value["function"].is_object() {
        &value["function"]
    } else {
        value
    };
    if let Some(name) = f["name"].as_str() {
        let given = ["arguments", "parameters"]
            .iter()
            .map(|k| &f[*k])
            .find(|v| !v.is_null());
        let arguments = match given {
            Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(json!({})),
            Some(v @ Value::Object(_)) => v.clone(),
            _ => json!({}),
        };
        // The action used as the tool's name.
        if !method::SIMPLE.contains(&name) && arguments["action"].is_null() {
            let mut arguments = arguments;
            arguments["action"] = json!(name);
            return Some((method::DO.into(), arguments));
        }
        return Some((name.to_string(), arguments));
    }
    f["action"]
        .is_string()
        .then(|| (method::DO.to_string(), f.clone()))
}

fn calls_in(message: &Value) -> Vec<(Option<String>, String, Value)> {
    let proper: Vec<_> = message["tool_calls"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let (name, arguments) = call_from(c)?;
            Some((c["id"].as_str().map(str::to_string), name, arguments))
        })
        .take(AT_ONCE)
        .collect();
    if !proper.is_empty() {
        return proper;
    }
    object_in(&spoken(message))
        .and_then(|v| call_from(&v))
        .map(|(name, arguments)| (None, name, arguments))
        .into_iter()
        .collect()
}

/// Leaves only the first line of results that newer ones have replaced.
fn forget_old_screens(messages: &mut [Value], results: &[usize]) {
    for &at in results.iter().rev().skip(RECENT) {
        if let Some(text) = messages[at]["content"].as_str() {
            let first = text.lines().next().unwrap_or_default().to_string();
            messages[at]["content"] = json!(first);
        }
    }
}

pub fn carry_out(
    task: &str,
    window: Option<&str>,
    turns: u32,
    chat: &mut dyn FnMut(Value) -> Result<Value, String>,
    call: &mut dyn FnMut(&str, Value) -> Response,
    say: &mut dyn FnMut(&str),
) -> Result<String, String> {
    let start = window.map_or_else(|| json!({}), |w| json!({ "window": w }));
    let first = call(method::SCREEN, start);
    if window.is_some() && !first.ok {
        return Err(first.joined_text());
    }
    let first = first.joined_text();
    let mut messages = vec![
        json!({"role": "system", "content": format!(
            "{SIMPLE_INSTRUCTIONS} When the task is done, or cannot be, answer with one short \
             sentence and no call."
        )}),
        json!({"role": "user", "content": format!("Task: {task}\n\nThe screen now:\n{first}")}),
    ];
    let mut results: Vec<usize> = Vec::new();
    let mut seen: Vec<(String, String)> = Vec::new();
    for _ in 0..turns {
        let reply = chat(json!({
            "messages": messages,
            "tools": functions(),
            "temperature": 0,
            "stream": false
        }))?;
        let message = &reply["choices"][0]["message"];
        if !message.is_object() {
            return Err("the model server's answer has no message in it".into());
        }
        let calls = calls_in(message);
        if calls.is_empty() {
            let said = spoken(message);
            return Ok(if said.is_empty() {
                "The model stopped without saying anything.".into()
            } else {
                said
            });
        }
        let mut kept = json!({"role": "assistant", "content": spoken(message)});
        if calls[0].0.is_some() {
            let list = message["tool_calls"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            // Every call listed has to get an answer.
            let answered = list
                .into_iter()
                .filter(|c| {
                    calls
                        .iter()
                        .any(|(id, ..)| id.as_deref() == c["id"].as_str())
                })
                .collect::<Vec<_>>();
            kept["tool_calls"] = json!(answered);
        }
        messages.push(kept);
        for (id, name, arguments) in calls {
            say(&format!("> {name} {arguments}"));
            let text = if method::SIMPLE.contains(&name.as_str()) {
                let mut response = call(&name, arguments.clone());
                // While the person decides, the model has nothing to add.
                let mut tries = 0;
                while !response.ok
                    && response.joined_text().contains("waiting:")
                    && tries < PATIENCE
                {
                    if tries == 0 {
                        say("  waiting for you to answer the question on screen");
                    }
                    tries += 1;
                    std::thread::sleep(Duration::from_secs(2));
                    response = call(&name, arguments.clone());
                }
                let text = response.joined_text();
                if response.ok {
                    text
                } else {
                    format!("Failed: {text}")
                }
            } else {
                format!("Failed: there is no tool {name}\nNext: use screen or do")
            };
            say(&format!("  {}", text.lines().next().unwrap_or_default()));
            let mark = (format!("{name} {arguments}"), text.clone());
            seen.push(mark.clone());
            if seen.iter().filter(|s| **s == mark).count() >= CIRCLES {
                return Err(format!(
                    "the model keeps repeating `{}` with nothing changing, so it was stopped",
                    mark.0
                ));
            }
            results.push(messages.len());
            messages.push(match id {
                Some(id) => json!({"role": "tool", "tool_call_id": id, "content": text}),
                None => json!({"role": "user", "content": format!("Result: {text}")}),
            });
        }
        forget_old_screens(&mut messages, &results);
    }
    Err(format!("not finished after {turns} turns"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn said(text: &str) -> Value {
        json!({"choices": [{"message": {"role": "assistant", "content": text}}]})
    }

    fn called(arguments: &str) -> Value {
        json!({"choices": [{"message": {"content": null, "tool_calls": [
            {"id": "c1", "type": "function",
             "function": {"name": "do", "arguments": arguments}}]}}]})
    }

    /// Runs a script of replies; returns the outcome, the calls and the bodies.
    fn play(replies: Vec<Value>) -> (Result<String, String>, Vec<String>, Vec<Value>) {
        let mut replies = replies.into_iter();
        let (mut calls, mut bodies) = (Vec::new(), Vec::new());
        let outcome = carry_out(
            "say hi",
            None,
            10,
            &mut |body| {
                bodies.push(body);
                replies.next().ok_or_else(|| "script ended".to_string())
            },
            &mut |name, params| {
                calls.push(format!("{name} {params}"));
                if params["target"] == "nope" {
                    Response::error(0, "Nothing is called \"nope\"")
                } else {
                    Response::ok(0, "Did it.\n[1] button \"A\"")
                }
            },
            &mut |_| {},
        );
        (outcome, calls, bodies)
    }

    #[test]
    fn calls_are_made_answered_and_old_screens_dropped() {
        let step = |t: &str| called(&json!({"action": "click", "target": t}).to_string());
        let (outcome, calls, bodies) = play(vec![
            step("1"),
            step("nope"),
            step("2"),
            step("3"),
            said("Done."),
        ]);
        assert_eq!(outcome.as_deref(), Ok("Done."));
        assert_eq!(calls.len(), 5, "{calls:?}");
        let last = bodies.last().unwrap()["messages"].as_array().unwrap();
        let results: Vec<&str> = last
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| m["content"].as_str().unwrap())
            .collect();
        assert_eq!(results[0], "Did it.");
        assert_eq!(results[1], "Failed: Nothing is called \"nope\"");
        assert!(results[3].contains("[1] button"));
        assert!(last[1]["content"]
            .as_str()
            .unwrap()
            .contains("Task: say hi"));
    }

    #[test]
    fn calls_written_as_text_are_understood() {
        for text in [
            r#"{"action": "click", "target": "7"}"#,
            "<think>{hm}</think>Sure!\n```json\n{\"name\": \"do\", \"arguments\": {\"action\": \"click\", \"target\": \"7\"}}\n```",
            r#"<tool_call>{"name": "click", "parameters": {"target": "7"}}</tool_call>"#,
        ] {
            let (outcome, calls, _) = play(vec![said(text), said("ok")]);
            assert_eq!(outcome.as_deref(), Ok("ok"), "{text}");
            assert!(
                calls[1].starts_with("do ") && calls[1].contains("click") && calls[1].contains('7'),
                "{calls:?}"
            );
        }
    }

    #[test]
    fn going_round_in_circles_ends_and_other_tools_are_refused() {
        let again = called(r#"{"action":"click","target":"1"}"#);
        let (outcome, calls, _) = play(vec![again; 9]);
        assert!(outcome.unwrap_err().contains("repeating"));
        assert_eq!(calls.len(), 1 + CIRCLES);

        let other = r#"{"name": "act", "arguments": {"action": "x", "w": 1}}"#;
        let (_, calls, _) = play(vec![said(other), said("ok")]);
        assert_eq!(calls.len(), 1, "{calls:?}");
    }

    #[test]
    fn a_server_on_this_pc_is_asked_over_http() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let serve = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for answer in [json!({"data": [{"id": "tiny"}]}), said("hello")] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut text = Vec::new();
                let mut buffer = [0u8; 4096];
                loop {
                    let n = stream.read(&mut buffer).unwrap();
                    text.extend_from_slice(&buffer[..n]);
                    let so_far = String::from_utf8_lossy(&text).to_string();
                    let Some((head, body)) = so_far.split_once("\r\n\r\n") else {
                        continue;
                    };
                    let length = head
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length: ")?
                                .parse()
                                .ok()
                        })
                        .unwrap_or(0usize);
                    if body.len() >= length {
                        break;
                    }
                }
                let body = answer.to_string();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                asked.push(String::from_utf8(text).unwrap());
            }
            asked
        });
        let mut server = Server::find(Some(&url), None, false).unwrap();
        assert!(server.describe().starts_with("tiny at 127.0.0.1"));
        let reply = server.chat(json!({"messages": []})).unwrap();
        assert_eq!(reply["choices"][0]["message"]["content"], "hello");
        let asked = serve.join().unwrap();
        assert!(asked[0].starts_with("GET /v1/models "), "{}", asked[0]);
        assert!(asked[1].starts_with("POST /v1/chat/completions "));
        assert!(asked[1].contains(r#""model":"tiny""#));
    }

    #[test]
    fn an_address_elsewhere_needs_a_clear_yes() {
        let e = Server::find(Some("https://models.example/v1"), Some("m"), false);
        assert!(e.err().unwrap().contains("--remote"));
        assert!(Server::find(Some("https://models.example/v1"), Some("m"), true).is_ok());
    }
}
