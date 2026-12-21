//! The MCP servers in a Codex home's `config.toml`, where `codex mcp add` registers them, and
//! whether it turns Codex's hooks off.

use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, TableLike, Value, value};

use super::{
    McpServersEdit,
    registered::{InstalledPrograms, MCP_SERVERS, McpServer, McpServerEntry, mcp_server},
};

const SERVERS_TABLE: &str = "mcp_servers";
const FEATURES_TABLE: &str = "features";
const HOOKS_FEATURE: &str = "hooks";

#[derive(Debug, thiserror::Error)]
pub(super) enum CodexConfigError {
    #[error(transparent)]
    Toml(#[from] toml_edit::TomlError),
    #[error("its `{SERVERS_TABLE}` is not a table")]
    ServersNotATable,
}

/// Adds each MCP server no entry runs yet and `programs` has, under its name unless another entry
/// holds it, keeping the rest of `text` as written.
pub(super) fn install(
    text: Option<&str>,
    programs: InstalledPrograms,
) -> Result<McpServersEdit, CodexConfigError> {
    let mut document: DocumentMut = text.unwrap_or_default().parse()?;
    let registered: Vec<(String, Option<McpServer>)> = match document.get(SERVERS_TABLE) {
        Some(servers) => servers
            .as_table_like()
            .ok_or(CodexConfigError::ServersNotATable)?
            .iter()
            .map(|(name, entry)| (name.to_owned(), entry_server(entry)))
            .collect(),
        None => Vec::new(),
    };
    let mut edit = McpServersEdit::default();
    let mut added = Vec::new();
    for entry in &MCP_SERVERS {
        if let Some((name, _)) = registered
            .iter()
            .find(|(_, server)| *server == Some(entry.server))
        {
            edit.present.push(name.clone());
        } else if !programs.has(entry.server) {
            edit.not_installed.push(entry);
        } else if registered.iter().any(|(name, _)| name == entry.name) {
            edit.taken.push(entry.name);
        } else {
            added.push(entry);
            edit.changed.push(entry.name.to_owned());
        }
    }
    if added.is_empty() {
        return Ok(edit);
    }
    let mut separated = !document.to_string().trim().is_empty();
    let servers = document.entry(SERVERS_TABLE).or_insert_with(|| {
        let mut servers = Table::new();
        servers.set_implicit(true);
        Item::Table(servers)
    });
    if let Some(servers) = servers.as_inline_table_mut() {
        append_inline(servers, &added);
    } else {
        let servers = servers
            .as_table_mut()
            .ok_or(CodexConfigError::ServersNotATable)?;
        for entry in added {
            let mut table = server_table(entry);
            if separated {
                table.decor_mut().set_prefix("\n");
            }
            separated = true;
            servers.insert(entry.name, Item::Table(table));
        }
    }
    edit.contents = Some(document.to_string());
    Ok(edit)
}

/// Removes every entry that runs one of the MCP servers, under any name, keeping the rest of
/// `text` as written.
pub(super) fn uninstall(text: Option<&str>) -> Result<McpServersEdit, CodexConfigError> {
    let mut edit = McpServersEdit::default();
    let Some(text) = text else {
        return Ok(edit);
    };
    let mut document: DocumentMut = text.parse()?;
    let Some(servers) = document.get_mut(SERVERS_TABLE) else {
        return Ok(edit);
    };
    let servers = servers
        .as_table_like_mut()
        .ok_or(CodexConfigError::ServersNotATable)?;
    let names: Vec<String> = servers
        .iter()
        .filter(|(_, entry)| entry_server(entry).is_some())
        .map(|(name, _)| name.to_owned())
        .collect();
    for name in &names {
        servers.remove(name);
    }
    if !names.is_empty() {
        edit.changed = names;
        edit.contents = Some(document.to_string());
    }
    Ok(edit)
}

/// Whether `text` turns Codex's hooks feature off, so Codex runs no hook.
pub(super) fn hooks_disabled(text: Option<&str>) -> bool {
    text.and_then(|text| text.parse::<DocumentMut>().ok())
        .and_then(|document| {
            document
                .get(FEATURES_TABLE)?
                .as_table_like()?
                .get(HOOKS_FEATURE)?
                .as_bool()
        })
        == Some(false)
}

fn entry_server(entry: &Item) -> Option<McpServer> {
    let entry: &dyn TableLike = entry.as_table_like()?;
    let command = entry.get("command")?.as_str()?;
    let arguments: Vec<&str> = match entry.get("args") {
        Some(arguments) => arguments
            .as_array()?
            .iter()
            .map(Value::as_str)
            .collect::<Option<_>>()?,
        None => Vec::new(),
    };
    mcp_server(command, &arguments)
}

/// A `[mcp_servers.<name>]` table for `entry`, its forwarded variables one to a line.
fn server_table(entry: &McpServerEntry) -> Table {
    let mut table = Table::new();
    table.insert("command", value(entry.command));
    if !entry.arguments.is_empty() {
        table.insert(
            "args",
            value(entry.arguments.iter().copied().collect::<Array>()),
        );
    }
    let mut variables: Array = entry.codex_environment.iter().copied().collect();
    for variable in variables.iter_mut() {
        variable.decor_mut().set_prefix("\n  ");
    }
    variables.set_trailing_comma(true);
    variables.set_trailing("\n");
    table.insert("env_vars", value(variables));
    table
}

/// Appends `added` to an inline `mcp_servers` table, keeping the space its last entry left before
/// the closing brace at the end.
fn append_inline(servers: &mut InlineTable, added: &[&McpServerEntry]) {
    let closing_space = servers.iter_mut().last().and_then(|(_, last)| {
        let space = last.decor().suffix().cloned();
        last.decor_mut().set_suffix("");
        space
    });
    for entry in added {
        servers.insert(entry.name, Value::InlineTable(server_inline_table(entry)));
    }
    if let (Some(space), Some((_, last))) = (closing_space, servers.iter_mut().last()) {
        last.decor_mut().set_suffix(space);
    }
}

/// `entry`'s table on one line, for an inline `mcp_servers` table.
fn server_inline_table(entry: &McpServerEntry) -> InlineTable {
    let mut table = server_table(entry).into_inline_table();
    if let Some(variables) = table.get_mut("env_vars").and_then(Value::as_array_mut) {
        variables.fmt();
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    const WITH_PWF: InstalledPrograms = InstalledPrograms { pwf_mcp: true };

    /// A user's own registration of pwf under another name, beside a server mimux does not run.
    const CONFIG: &str = r#"model = "gpt-5"

[features]
hooks = true

[mcp_servers.tasks]
command = "/opt/bin/pwf-mcp"
env_vars = ["PWF_SESSION"]

[mcp_servers.docs]
url = "https://example.com/mcp"
"#;

    #[test]
    fn installing_adds_only_the_servers_no_entry_runs_and_keeps_the_rest_as_written() {
        let edit = install(Some(CONFIG), WITH_PWF).unwrap();
        assert_eq!(edit.present, ["tasks"]);
        assert_eq!(edit.changed, ["mimux"]);
        let written = edit.contents.unwrap();
        assert!(written.starts_with(CONFIG), "{written}");
        assert!(
            written.contains(
                "[mcp_servers.mimux]\ncommand = \"mimux\"\nargs = [\"mcp\"]\nenv_vars = [\n  \"MIMUX_PORT\",\n"
            ),
            "{written}"
        );
        assert!(
            install(Some(&written), WITH_PWF)
                .unwrap()
                .contents
                .is_none()
        );

        let fresh = install(None, WITH_PWF).unwrap().contents.unwrap();
        assert!(!fresh.contains("[mcp_servers]"), "{fresh}");
        assert!(
            fresh.contains("[mcp_servers.pwf]\ncommand = \"pwf-mcp\"\nenv_vars = [\n"),
            "{fresh}"
        );
    }

    #[test]
    fn pwf_is_added_only_where_it_is_installed_and_its_own_entry_stays() {
        let without_pwf = InstalledPrograms { pwf_mcp: false };
        let fresh = install(None, without_pwf).unwrap();
        assert_eq!(fresh.changed, ["mimux"]);
        assert_eq!(fresh.not_installed.len(), 1);
        assert!(!fresh.contents.unwrap().contains("pwf-mcp"));

        let registered = install(Some(CONFIG), without_pwf).unwrap();
        assert_eq!(registered.present, ["tasks"]);
        assert!(registered.not_installed.is_empty());
    }

    #[test]
    fn an_inline_or_dotted_mcp_servers_table_takes_the_servers_in_its_own_form() {
        let inline = "mcp_servers = { docs = { url = \"https://example.com/mcp\" } }\n";
        let dotted = "mcp_servers.docs.url = \"https://example.com/mcp\"\n";
        for text in [inline, dotted] {
            let edit = install(Some(text), WITH_PWF).unwrap();
            assert_eq!(edit.changed, ["mimux", "pwf"], "{text}");
            let written = edit.contents.unwrap();
            let again = install(Some(&written), WITH_PWF).unwrap();
            assert_eq!(again.present, ["mimux", "pwf"], "{written}");
            assert!(again.contents.is_none(), "{written}");
            let uninstalled = uninstall(Some(&written)).unwrap();
            assert_eq!(uninstalled.changed, ["mimux", "pwf"], "{written}");
            assert!(
                uninstalled
                    .contents
                    .unwrap()
                    .contains("https://example.com/mcp"),
                "{written}"
            );
        }
        let inline_written = install(Some(inline), WITH_PWF).unwrap().contents.unwrap();
        assert!(
            inline_written.starts_with(
                "mcp_servers = { docs = { url = \"https://example.com/mcp\" }, mimux = { command = \"mimux\", args = [\"mcp\"], env_vars = [\"MIMUX_PORT\", "
            ),
            "{inline_written}"
        );
        assert!(
            inline_written.ends_with("\"XDG_CONFIG_HOME\"] } }\n"),
            "{inline_written}"
        );
        let dotted_written = install(Some(dotted), WITH_PWF).unwrap().contents.unwrap();
        assert!(
            dotted_written.starts_with(&format!("{dotted}\n[mcp_servers.mimux]\n")),
            "{dotted_written}"
        );
    }

    #[test]
    fn a_name_another_command_holds_is_left_to_it() {
        let edit = install(
            Some("[mcp_servers.mimux]\ncommand = \"mimux-dev\"\n"),
            WITH_PWF,
        )
        .unwrap();
        assert_eq!(edit.taken, ["mimux"]);
        assert_eq!(edit.changed, ["pwf"]);
        assert!(
            edit.contents
                .unwrap()
                .starts_with("[mcp_servers.mimux]\ncommand = \"mimux-dev\"\n")
        );
    }

    #[test]
    fn uninstalling_removes_the_servers_under_any_name_and_keeps_the_rest() {
        let installed = install(Some(CONFIG), WITH_PWF).unwrap().contents.unwrap();
        let edit = uninstall(Some(&installed)).unwrap();
        assert_eq!(edit.changed, ["tasks", "mimux"]);
        assert_eq!(
            edit.contents.unwrap(),
            "model = \"gpt-5\"\n\n[features]\nhooks = true\n\n[mcp_servers.docs]\nurl = \"https://example.com/mcp\"\n"
        );
        assert!(
            uninstall(Some("model = \"gpt-5\"\n"))
                .unwrap()
                .contents
                .is_none()
        );
        assert!(uninstall(None).unwrap().contents.is_none());
    }

    #[test]
    fn a_file_that_is_not_toml_or_whose_servers_are_not_a_table_is_refused() {
        for text in ["model = ", "mcp_servers = 1"] {
            assert!(install(Some(text), WITH_PWF).is_err(), "{text}");
            assert!(uninstall(Some(text)).is_err(), "{text}");
        }
    }

    #[test]
    fn only_a_false_hooks_feature_turns_hooks_off() {
        assert!(hooks_disabled(Some("[features]\nhooks = false\n")));
        assert!(!hooks_disabled(Some(CONFIG)));
        assert!(!hooks_disabled(None));
    }
}
