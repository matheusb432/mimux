//! The MCP servers in the top-level `mcpServers` member of a Claude home's `.claude.json`, where
//! `claude mcp add --scope user` registers them.

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::{
    McpServersEdit,
    ordered_object::{self, OrderedObject},
    registered::{InstalledPrograms, MCP_SERVERS, McpServer, McpServerEntry, mcp_server},
};

const SERVERS_MEMBER: &str = "mcpServers";

/// Adds each MCP server no entry runs yet and `programs` has, under its name unless another entry
/// holds it, keeping the rest of `text` as written.
pub(super) fn install(
    text: Option<&str>,
    programs: InstalledPrograms,
) -> Result<McpServersEdit, serde_json::Error> {
    let file = ordered_object::parse(text.unwrap_or("{}"))?;
    let servers = match file.get(SERVERS_MEMBER) {
        Some(servers) => ordered_object::parse(servers.get())?,
        None => OrderedObject::default(),
    };
    let registered: Vec<(String, Option<McpServer>)> = servers
        .iter()
        .map(|(name, entry)| (name.to_owned(), entry_server(entry)))
        .collect();
    let mut edit = McpServersEdit::default();
    let mut servers = servers.map(ServerMember::Raw);
    for entry in &MCP_SERVERS {
        if let Some((name, _)) = registered
            .iter()
            .find(|(_, server)| *server == Some(entry.server))
        {
            edit.present.push(name.clone());
        } else if !programs.has(entry.server) {
            edit.not_installed.push(entry);
        } else if servers.get(entry.name).is_some() {
            edit.taken.push(entry.name);
        } else {
            servers.insert(entry.name, ServerMember::Added(StdioServer::from(entry)));
            edit.changed.push(entry.name.to_owned());
        }
    }
    if !edit.changed.is_empty() {
        let mut file = file.map(FileMember::Raw);
        file.insert(SERVERS_MEMBER, FileMember::Servers(servers));
        edit.contents = Some(ordered_object::render(&file)?);
    }
    Ok(edit)
}

/// Removes every entry that runs one of the MCP servers, under any name, keeping the rest of
/// `text` as written.
pub(super) fn uninstall(text: Option<&str>) -> Result<McpServersEdit, serde_json::Error> {
    let mut edit = McpServersEdit::default();
    let Some(text) = text else {
        return Ok(edit);
    };
    let file = ordered_object::parse(text)?;
    let Some(servers) = file.get(SERVERS_MEMBER) else {
        return Ok(edit);
    };
    let servers = ordered_object::parse(servers.get())?.filter_map(|name, entry| {
        if entry_server(&entry).is_some() {
            edit.changed.push(name.to_owned());
            None
        } else {
            Some(entry)
        }
    });
    if !edit.changed.is_empty() {
        let mut file = file.map(FileMember::Raw);
        file.insert(
            SERVERS_MEMBER,
            FileMember::Servers(servers.map(ServerMember::Raw)),
        );
        edit.contents = Some(ordered_object::render(&file)?);
    }
    Ok(edit)
}

fn entry_server(entry: &RawValue) -> Option<McpServer> {
    #[derive(Deserialize)]
    struct Entry {
        command: String,
        #[serde(default)]
        args: Vec<String>,
    }
    let entry: Entry = serde_json::from_str(entry.get()).ok()?;
    let arguments: Vec<&str> = entry.args.iter().map(String::as_str).collect();
    mcp_server(&entry.command, &arguments)
}

#[derive(Serialize)]
#[serde(untagged)]
enum FileMember {
    Raw(Box<RawValue>),
    Servers(OrderedObject<ServerMember>),
}

#[derive(Serialize)]
#[serde(untagged)]
enum ServerMember {
    Raw(Box<RawValue>),
    Added(StdioServer),
}

/// An entry as `claude mcp add --scope user` writes it.
#[derive(Serialize)]
struct StdioServer {
    #[serde(rename = "type")]
    kind: &'static str,
    command: &'static str,
    args: &'static [&'static str],
    env: Empty,
}

#[derive(Serialize)]
struct Empty {}

impl From<&McpServerEntry> for StdioServer {
    fn from(entry: &McpServerEntry) -> Self {
        Self {
            kind: "stdio",
            command: entry.command,
            args: entry.arguments,
            env: Empty {},
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const WITH_PWF: InstalledPrograms = InstalledPrograms { pwf_mcp: true };

    /// A user's own registration of pwf under another name, beside a server mimux does not run.
    const STATE: &str = r#"{
  "numStartups": 3,
  "mcpServers": {
    "tasks": {
      "type": "stdio",
      "command": "pwf-mcp",
      "args": [],
      "env": {}
    },
    "docs": { "type": "http", "url": "https://example.com/mcp" }
  },
  "projects": {}
}"#;

    fn json(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn installing_adds_only_the_servers_no_entry_runs_and_keeps_the_rest_as_written() {
        let edit = install(Some(STATE), WITH_PWF).unwrap();
        assert_eq!(edit.present, ["tasks"]);
        assert_eq!(edit.changed, ["mimux"]);
        let written = edit.contents.unwrap();
        assert!(
            written.starts_with("{\n  \"numStartups\": 3,\n"),
            "{written}"
        );
        assert!(
            written.contains(r#""docs": { "type": "http", "url": "https://example.com/mcp" }"#),
            "{written}"
        );
        assert_eq!(
            json(&written)["mcpServers"]["mimux"],
            json!({"type": "stdio", "command": "mimux", "args": ["mcp"], "env": {}})
        );
        assert!(
            install(Some(&written), WITH_PWF)
                .unwrap()
                .contents
                .is_none()
        );

        let fresh = install(None, WITH_PWF).unwrap();
        assert_eq!(fresh.changed, ["mimux", "pwf"]);
        assert_eq!(
            json(&fresh.contents.unwrap())["mcpServers"]["pwf"],
            json!({"type": "stdio", "command": "pwf-mcp", "args": [], "env": {}})
        );
    }

    #[test]
    fn pwf_is_added_only_where_it_is_installed_and_its_own_entry_stays() {
        let without_pwf = InstalledPrograms { pwf_mcp: false };
        let fresh = install(None, without_pwf).unwrap();
        assert_eq!(fresh.changed, ["mimux"]);
        assert_eq!(fresh.not_installed.len(), 1);
        assert!(json(&fresh.contents.unwrap())["mcpServers"]["pwf"].is_null());

        let registered = install(Some(STATE), without_pwf).unwrap();
        assert_eq!(registered.present, ["tasks"]);
        assert!(registered.not_installed.is_empty());
    }

    #[test]
    fn a_name_another_command_holds_is_left_to_it() {
        let edit = install(
            Some(r#"{"mcpServers": {"pwf": {"command": "other-pwf"}}}"#),
            WITH_PWF,
        )
        .unwrap();
        assert_eq!(edit.taken, ["pwf"]);
        assert_eq!(edit.changed, ["mimux"]);
        assert_eq!(
            json(&edit.contents.unwrap())["mcpServers"]["pwf"],
            json!({"command": "other-pwf"})
        );
    }

    #[test]
    fn uninstalling_removes_the_servers_under_any_name_and_keeps_the_rest() {
        let installed = install(Some(STATE), WITH_PWF).unwrap().contents.unwrap();
        let edit = uninstall(Some(&installed)).unwrap();
        assert_eq!(edit.changed, ["tasks", "mimux"]);
        let state = json(&edit.contents.unwrap());
        assert_eq!(
            state["mcpServers"],
            json!({"docs": {"type": "http", "url": "https://example.com/mcp"}})
        );
        assert_eq!(state["numStartups"], 3);
        assert!(
            uninstall(Some(r#"{"projects": {}}"#))
                .unwrap()
                .contents
                .is_none()
        );
        assert!(uninstall(None).unwrap().contents.is_none());
    }
}
