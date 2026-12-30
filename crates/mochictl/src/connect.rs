//! How to hook up an agent. Nothing is changed for the person; they run what is
//! printed.
//!
//! The command line is recommended: it adds no tool definitions to every
//! request, and batches, files and scripts cut the number of turns. MCP is the
//! fallback for agents without a shell, and the more dependable choice when
//! shell quoting gets in the way.

use clap::ValueEnum;
use serde_json::json;
use std::path::Path;

#[derive(Clone, Copy, ValueEnum)]
pub enum Agent {
    Claude,
    Codex,
    Gemini,
    /// GitHub Copilot, in VS Code or on the command line
    Copilot,
    /// A small model on this PC
    Local,
    /// Any other MCP client, or an agent that only runs commands
    Other,
}

/// PowerShell that saves the skill where an agent loads skills from.
fn save_skill(program: &str, folder: &str) -> String {
    format!(
        "  New-Item -ItemType Directory -Force \"{folder}\" | Out-Null\n  \
         & \"{program}\" skill | Set-Content -Encoding utf8 \"{folder}\\SKILL.md\""
    )
}

pub fn instructions(agent: Agent, program: &Path) -> String {
    let path = program.display().to_string();
    let why = "Two ways to connect. The command line costs less per call (no tool \
               definitions in every request, several commands per turn, screenshots as \
               files); MCP works in any MCP client without a shell and avoids shell quoting \
               trouble. Set up both if you like; the agent's skill says when to use which.";
    let cli = |folder: &str| {
        format!(
            "1. Command line (recommended): give the agent the CoMochi skill.\n{}",
            save_skill(&path, folder)
        )
    };
    let plain = format!(
        "Any agent that runs commands: tell it\n  \
         Run \"{path}\" skill, then use \"{path}\" to work with apps on this PC."
    );
    match agent {
        Agent::Claude => format!(
            "{why}\n\n{}\n\n2. MCP:\n  claude mcp add --scope user comochi -- \"{path}\" mcp",
            cli("$HOME\\.claude\\skills\\comochi")
        ),
        Agent::Codex => format!(
            "{why}\n\n{}\n\n2. MCP:\n  codex mcp add comochi -- \"{path}\" mcp",
            cli("$HOME\\.codex\\skills\\comochi")
        ),
        Agent::Gemini => format!(
            "{why}\n\n1. Command line (recommended): {plain}\n\n2. MCP:\n  \
             gemini mcp add --scope user comochi \"{path}\" mcp"
        ),
        Agent::Copilot => {
            let server = json!({
                "name": "comochi",
                "command": program.to_string_lossy(),
                "args": ["mcp"]
            });
            // PowerShell hands a program its arguments with inner quotes lost
            // unless they are escaped.
            let server = server.to_string().replace('"', "\\\"");
            format!(
                "{why}\n\n1. Command line (recommended): {plain}\n\n2. MCP:\n  \
                 Copilot in VS Code:\n    code --add-mcp '{server}'\n  \
                 Copilot CLI:\n    copilot mcp add comochi -- \"{path}\" mcp\n\n\
                 With a small model behind Copilot, use `mcp --simple`: two easy tools \
                 instead of nine."
            )
        }
        Agent::Local => format!(
            "A model running on this PC (Ollama, LM Studio, llama.cpp, or anything with an \
             OpenAI-compatible address):\n\n1. Command line (recommended): let CoMochi run \
             it.\n  & \"{path}\" run \"open notepad and type hello\"\n  \
             Add --url and --model to choose. Nothing leaves this PC.\n\n2. MCP, in a client \
             that runs local models: two simple tools instead of nine.\n  \"{path}\" mcp \
             --simple"
        ),
        Agent::Other => {
            let config = json!({"mcpServers": {"comochi": {
                "command": program.to_string_lossy(),
                "args": ["mcp"]
            }}});
            let config = serde_json::to_string_pretty(&config).unwrap_or_default();
            format!(
                "{why}\n\n1. Command line (recommended): {plain}\n\n2. MCP client \
                 configuration:\n{config}"
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_agent_is_offered_the_command_line_first_and_mcp_second() {
        let program = Path::new(r"C:\tools\mochictl.exe");
        for agent in [
            Agent::Claude,
            Agent::Codex,
            Agent::Gemini,
            Agent::Copilot,
            Agent::Local,
            Agent::Other,
        ] {
            let text = instructions(agent, program);
            let cli = text
                .find("Command line (recommended)")
                .expect("command line");
            let mcp = text.find("2. MCP").expect("mcp");
            assert!(cli < mcp, "{text}");
            // Either a command line ending in `mcp`, or JSON with it as the argument.
            assert!(
                text.contains("\" mcp") || text.contains("\"mcp\""),
                "{text}"
            );
        }
        let claude = instructions(Agent::Claude, program);
        assert!(
            claude.contains(r"\.claude\skills\comochi\SKILL.md"),
            "{claude}"
        );
        assert!(
            claude.contains(r#"& "C:\tools\mochictl.exe" skill"#),
            "{claude}"
        );
    }
}
