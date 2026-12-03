//! Which MCP servers a project agent's Codex loads: the workspace's, and none of the others its
//! configuration names. The human's own configuration stays in force for everything else, and
//! Codex merges `-c` into it, so each other server is turned off by name.
use super::*;

/// How long Codex may take to list its servers. It asks each server reached by URL about its
/// sign-in, and gives one that does not answer five seconds.
const LIST_LIMIT: Duration = Duration::from_secs(20);

/// An MCP server Codex would load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Listed {
    name: String,
    by_url: bool,
}

/// Every MCP server Codex would load in `cwd`: the human's, a trusted repository's and the
/// plugins'. A list that cannot be read is an error, since a turn would start with servers
/// nothing turned off.
pub(super) fn list(codex: &Path, cwd: &Path) -> Result<Vec<Listed>> {
    let mut command = ProcessCommand::new(codex);
    command.args(["mcp", "list", "--json"]).current_dir(cwd);
    (crate::runtime::bounded_output(command, LIST_LIMIT, None).ok())
        .filter(|(status, ..)| status.success())
        .and_then(|(_, output, _)| parsed(&output))
        .context(
            "Codex could not list its MCP servers, so Wiffletree could not turn off the ones this agent is not given. Run codex mcp list to see why.",
        )
}
pub(super) fn parsed(output: &[u8]) -> Option<Vec<Listed>> {
    let servers: Vec<Value> = serde_json::from_slice(output).ok()?;
    (servers.iter())
        .map(|server| {
            Some(Listed {
                name: server["name"].as_str()?.into(),
                by_url: server["transport"]["url"].is_string(),
            })
        })
        .collect()
}

/// The settings that leave Codex the workspace's server alone. Another is turned off with a whole
/// definition of its own transport: Codex refuses `enabled=false` alone for one only a plugin
/// defines. ChatGPT's apps are one more server, which the list leaves out.
pub(super) fn settings(listed: &[Listed]) -> Vec<String> {
    let off: Vec<String> = (listed.iter())
        .filter(|server| server.name != "agent_workspace")
        .map(|server| {
            let transport = match server.by_url {
                true => "url=\"http://127.0.0.1\"",
                false => "command=\"true\"",
            };
            format!("{}={{{transport}, enabled=false}}", json!(server.name))
        })
        .collect();
    let off = (!off.is_empty()).then(|| format!("mcp_servers={{{}}}", off.join(", ")));
    off.into_iter()
        .chain(["features.apps=false".into()])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_server_but_the_workspaces_is_turned_off() {
        let listed = parsed(
            br#"[{"name":"agent_workspace","transport":{"type":"stdio","command":"x"}},
                {"name":"notes","transport":{"type":"stdio","command":"notes-mcp"}},
                {"name":"web notes","transport":{"type":"streamable_http","url":"https://notes.example"}}]"#,
        )
        .unwrap();
        let with = settings(&listed);
        assert_eq!(with.last().unwrap(), "features.apps=false");
        let servers = &with[0].parse::<toml::Table>().unwrap()["mcp_servers"];
        assert_eq!(servers.as_table().unwrap().len(), 2);
        assert_eq!(servers["notes"]["enabled"].as_bool(), Some(false));
        assert_eq!(servers["notes"]["command"].as_str(), Some("true"));
        assert_eq!(servers["web notes"]["enabled"].as_bool(), Some(false));
        assert!(servers["web notes"].get("command").is_none());
        assert_eq!(settings(&[]), ["features.apps=false"]);
    }

    #[test]
    fn a_list_that_cannot_be_read_is_an_error() {
        assert_eq!(parsed(b"[]"), Some(vec![]));
        assert_eq!(parsed(b"No MCP servers"), None);
        assert_eq!(parsed(br#"[{"transport":{}}]"#), None);
        assert!(list(Path::new("/usr/bin/false"), Path::new("/")).is_err());
    }
}
