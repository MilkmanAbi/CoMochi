//! The MCP server's connection to the daemon, remade if the daemon restarts.

use comochi_ipc::{connect_or_start, CallError, Client};
use comochi_proto::{method, Response};
use serde_json::{json, Value};
use std::path::PathBuf;

pub struct Link {
    home: PathBuf,
    daemon: PathBuf,
    session: String,
    only: Vec<String>,
    /// Not ephemeral: see `keeping`.
    keep: bool,
    client: Option<Client>,
}

impl Link {
    pub fn new(home: PathBuf, daemon: PathBuf, session: String, only: Vec<String>) -> Self {
        Link {
            home,
            daemon,
            session,
            only,
            keep: false,
            client: None,
        }
    }

    /// What the session holds open-ended outlasts it.
    pub fn keeping(mut self, keep: bool) -> Self {
        self.keep = keep;
        self
    }

    fn open(&self) -> Result<Client, String> {
        let mut client = connect_or_start(&self.home, &self.daemon, &self.session)
            .map_err(|e| format!("cannot reach the CoMochi daemon: {e}"))?;
        // Ephemeral: what this session holds open-ended is released with it.
        let mut hello = json!({"ephemeral": !self.keep});
        if !self.only.is_empty() {
            hello["only"] = json!(self.only);
        }
        let reply = client
            .call(method::HELLO, hello)
            .map_err(|e| e.to_string())?;
        if reply.ok {
            Ok(client)
        } else {
            Err(reply.joined_text())
        }
    }
}

impl comochi_mcp::Daemon for Link {
    fn call(&mut self, name: &str, params: Value) -> Response {
        let mut problem = String::new();
        // A second try covers a daemon that has gone since the last call.
        for _ in 0..2 {
            if self.client.is_none() {
                match self.open() {
                    Ok(client) => self.client = Some(client),
                    Err(e) => return Response::error(0, e),
                }
            }
            let Some(client) = &mut self.client else {
                break;
            };
            match client.call(name, params.clone()) {
                Ok(response) => return response,
                Err(e) => {
                    self.client = None;
                    problem = e.to_string();
                    // Repeating a call that may have happened is not safe.
                    if matches!(e, CallError::Lost(_)) {
                        break;
                    }
                }
            }
        }
        Response::error(0, problem)
    }
}
