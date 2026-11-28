//! How to hook up an agent. Nothing is changed for the person; they run what is
//! printed.

use clap::ValueEnum;
use serde_json::json;
use std::path::Path;

#[derive(Clone, Copy, ValueEnum)]
pub enum Agent {
    Claude,
    Codex,
    Gemini,
    /// Any other MCP client, or an agent that only runs commands
    Other,
}

pub fn instructions(agent: Agent, program: &Path) -> String {
    let path = program.display();
    let shell = format!(
        "Agent without MCP (it only needs to run commands): tell it\n  \
         Run \"{path}\" guide and follow it to use apps on this PC."
    );
    match agent {
        Agent::Claude => format!("claude mcp add --scope user comochi -- \"{path}\" mcp"),
        Agent::Codex => format!("codex mcp add comochi -- \"{path}\" mcp"),
        Agent::Gemini => format!("gemini mcp add --scope user comochi \"{path}\" mcp\n\n{shell}"),
        Agent::Other => {
            let config = json!({"mcpServers": {"comochi": {
                "command": program.to_string_lossy(),
                "args": ["mcp"]
            }}});
            let config = serde_json::to_string_pretty(&config).unwrap_or_default();
            format!("MCP client configuration:\n{config}\n\n{shell}")
        }
    }
}
