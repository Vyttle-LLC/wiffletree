//! Which MCP servers a project agent's Codex loads: the workspace's and its sources, and none of
//! the others its configuration names. The human's own configuration stays in force for
//! everything else, and Codex merges `-c` into it, so each other server is turned off by name.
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
fn parsed(output: &[u8]) -> Option<Vec<Listed>> {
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

/// The settings that leave Codex the workspace's server and `sources`, each limited to its read
/// tools and none of them required. A server is turned off with a whole definition of its own
/// transport: Codex refuses `enabled=false` alone for one only a plugin defines. ChatGPT's apps
/// are one more server, which the list leaves out.
pub(super) fn settings(listed: &[Listed], sources: &SourceLaunch) -> Vec<String> {
    let off = (listed.iter())
        .filter(|server| {
            server.name != "agent_workspace" && !sources.servers.contains_key(&server.name)
        })
        .map(|server| {
            let transport = match server.by_url {
                true => "url=\"http://127.0.0.1\"",
                false => "command=\"true\"",
            };
            format!("{}={{{transport}, enabled=false}}", json!(server.name))
        });
    let on = (sources.servers.iter()).map(|(server, source)| {
        let offered: Vec<&String> = source.offered().collect();
        format!(
            "{}={{required=false, default_tools_approval_mode=\"approve\", enabled_tools={}}}",
            json!(server),
            json!(offered)
        )
    });
    let servers: Vec<String> = off.chain(on).collect();
    let servers = (!servers.is_empty()).then(|| format!("mcp_servers={{{}}}", servers.join(", ")));
    servers
        .into_iter()
        .chain(["features.apps=false".into()])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_server_but_the_sources_is_turned_off_and_they_are_limited_to_reads() {
        let listed = parsed(
            br#"[{"name":"agent_workspace","transport":{"type":"stdio","command":"x"}},
                {"name":"notes","transport":{"type":"stdio","command":"notes-mcp"}},
                {"name":"web notes","transport":{"type":"streamable_http","url":"https://notes.example"}},
                {"name":"mixpanel","transport":{"type":"streamable_http","url":"https://m.example"}}]"#,
        )
        .unwrap();
        let mut sources = SourceLaunch::default();
        let (reads, acts) = (
            ["get_events".into(), "both".into()],
            ["create_dashboard".into(), "both".into()],
        );
        sources.add("mixpanel", json!({}), &reads, &acts);
        let table = |settings: &[String]| settings[0].parse::<toml::Table>().unwrap();
        let with = settings(&listed, &sources);
        assert_eq!(with.last().unwrap(), "features.apps=false");
        let servers = &table(&with)["mcp_servers"];
        assert_eq!(servers.as_table().unwrap().len(), 3);
        assert_eq!(servers["notes"]["enabled"].as_bool(), Some(false));
        assert_eq!(servers["notes"]["command"].as_str(), Some("true"));
        assert_eq!(servers["web notes"]["enabled"].as_bool(), Some(false));
        assert!(servers["web notes"].get("command").is_none());
        let mixpanel = &servers["mixpanel"];
        assert_eq!(mixpanel["enabled_tools"].to_string(), r#"["get_events"]"#);
        assert_eq!(mixpanel["required"].as_bool(), Some(false));

        // An agent with no sources has that server off too.
        let without = table(&settings(&listed, &SourceLaunch::default()));
        let off = without["mcp_servers"]["mixpanel"]["enabled"].as_bool();
        assert_eq!(off, Some(false));
        assert_eq!(
            settings(&[], &SourceLaunch::default()),
            ["features.apps=false"]
        );
    }

    #[test]
    fn a_list_that_cannot_be_read_is_an_error() {
        assert_eq!(parsed(b"[]"), Some(vec![]));
        assert_eq!(parsed(b"No MCP servers"), None);
        assert_eq!(parsed(br#"[{"transport":{}}]"#), None);
        assert!(list(Path::new("/usr/bin/false"), Path::new("/")).is_err());
    }
}
