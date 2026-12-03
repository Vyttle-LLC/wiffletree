//! The Assistant conversation's launch: YOLO, as a coordinator's, in its workspace folder, with
//! the Assistant's tools and every Space's MCP sources offered for their read tools alone (see
//! `sources`). An act tool is never offered: the host calls it itself, after the human's Run
//! (see `conversation_actions`).
use super::*;

/// YOLO, as a coordinator runs, with the Assistant's tools and the sources' servers. Codex runs
/// with no user configuration, so no MCP server of the human's own reaches the Assistant with
/// its act tools.
pub(super) fn configure(cmd: &mut ProcessCommand, turn: &Turn, launch: &SourceLaunch) {
    let workspace = json!({"command":turn.helper,"args":["assistant-mcp"]});
    match turn.session.provider {
        Provider::Claude => {
            let mut servers = serde_json::Map::new();
            servers.insert("agent_workspace".into(), workspace);
            for (server, filtered) in launch.claude_servers(&turn.helper) {
                servers.insert(server.into(), filtered);
            }
            cmd.args([
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
                "--no-chrome",
            ]);
            match launch.loads_connectors() {
                true => cmd.env("MCP_CONNECTION_NONBLOCKING", "false"),
                false => cmd.arg("--strict-mcp-config"),
            };
            cmd.args([
                "--model",
                &turn.profile.model,
                "--effort",
                &turn.profile.effort,
            ])
            .args(["--append-system-prompt", &turn.instructions])
            .args(["--system-prompt-snapshot", "off"])
            .args(["--mcp-config", &json!({"mcpServers":servers}).to_string()])
            .args(["--allowedTools", "mcp__agent_workspace__*"])
            .args(["--disallowedTools", &launch.claude_denied().join(",")])
            .args(["--dangerously-skip-permissions", "--tools", "default"]);
            if images(turn).next().is_some() {
                cmd.args(["--input-format", "stream-json"]);
            }
            if let Some(id) = &turn.provider_session {
                cmd.args(["--resume", id]);
            }
        }
        Provider::Codex => {
            cmd.args([
                "exec",
                "--json",
                "--skip-git-repo-check",
                "--color",
                "never",
            ])
            .arg("--dangerously-bypass-approvals-and-sandbox")
            .arg("--ignore-user-config")
            .args(["-m", &turn.profile.model]);
            for setting in [
                format!("model_reasoning_effort={}", json!(turn.profile.effort)),
                format!("developer_instructions={}", json!(turn.instructions)),
                format!(
                    "mcp_servers.agent_workspace={{required=true, default_tools_approval_mode=\"approve\", command={}, args=[\"assistant-mcp\"], env_vars=[\"WORKSPACE_SOCKET\",\"WORKSPACE_TOKEN\"] }}",
                    json!(turn.helper)
                ),
                // A login shell rebuilds PATH, which would put the guard's folder behind others.
                "allow_login_shell=false".into(),
            ] {
                cmd.arg("-c").arg(setting);
            }
            for (server, source) in &launch.servers {
                let offered: Vec<&String> = source.offered().collect();
                cmd.arg("-c").arg(format!(
                    "mcp_servers.{server}={}",
                    restricted::toml_inline(&source.definition)
                ));
                cmd.arg("-c").arg(format!(
                    "mcp_servers.{server}.enabled_tools={}",
                    json!(offered)
                ));
                cmd.arg("-c").arg(format!(
                    "mcp_servers.{server}.default_tools_approval_mode=\"approve\""
                ));
            }
            for path in codex_images(turn) {
                let mut image = std::ffi::OsString::from("--image=");
                image.push(path);
                cmd.arg(image);
            }
            if let Some(id) = &turn.provider_session {
                cmd.args(["resume", id]);
            }
            cmd.arg("-");
        }
    }
}
