//! Registers the hooks that report a Claude Code home's agents in its `settings.json`, keeping
//! every other setting as written.

use std::{
    fmt,
    path::{Path, PathBuf},
};

use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{MapAccess, Visitor},
    ser::SerializeMap as _,
};
use serde_json::{Value, value::RawValue};

use crate::error::Error;

/// The hooks Claude Code runs `mimux agents report` for, which the agent status specification
/// maps to reports.
const REPORTED_HOOK_EVENTS: [&str; 13] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PermissionRequest",
    "PostToolUse",
    "PostToolUseFailure",
    "MessageDisplay",
    "SubagentStart",
    "SubagentStop",
    "Notification",
    "Stop",
    "StopFailure",
    "SessionEnd",
];
const REPORT_COMMAND: &str = "mimux agents report";
const STATUS_LINE_REPORT_COMMAND: &str = "mimux agents report --status-line";
const SETTINGS_FILE_NAME: &str = "settings.json";
const DEFAULT_HOME_NAME: &str = ".claude";

/// What installing changed in a home's settings.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Installed {
    pub(super) settings_path: PathBuf,
    pub(super) added_events: Vec<&'static str>,
    /// Whether the status line reports, which only its owner can change.
    pub(super) status_line_reports: bool,
}

impl fmt::Display for Installed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.settings_path.display();
        if self.added_events.is_empty() {
            writeln!(formatter, "{path} already reports every hook to mimux.")?;
        } else {
            writeln!(
                formatter,
                "Added mimux's {} hooks to {path}.",
                self.added_events.join(", ")
            )?;
        }
        if !self.status_line_reports {
            writeln!(
                formatter,
                "Its status line does not report to mimux: pipe the status line command's input to `{STATUS_LINE_REPORT_COMMAND}`."
            )?;
        }
        Ok(())
    }
}

/// The settings of `home`, else `CLAUDE_CONFIG_DIR`'s when absolute, else `~/.claude`'s.
pub(super) fn settings_path(home: Option<PathBuf>) -> Result<PathBuf, Error> {
    let home = match home {
        Some(home) => home,
        None => match std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .filter(|directory| directory.is_absolute())
        {
            Some(directory) => directory,
            None => std::env::home_dir()
                .ok_or_else(|| {
                    Error::Unavailable("no home directory is known; pass --home".to_owned())
                })?
                .join(DEFAULT_HOME_NAME),
        },
    };
    Ok(home.join(SETTINGS_FILE_NAME))
}

pub(super) fn install(settings_path: &Path) -> Result<Installed, Error> {
    let text = match std::fs::read_to_string(settings_path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => "{}".to_owned(),
        Err(error) => {
            return Err(Error::Unavailable(format!(
                "reading `{}` failed: {error}",
                settings_path.display()
            )));
        }
    };
    let invalid = |error: serde_json::Error| {
        Error::InvalidInvocation(format!(
            "`{}` is not a JSON object: {error}",
            settings_path.display()
        ))
    };
    let settings: OrderedObject<Box<RawValue>> = serde_json::from_str(&text).map_err(invalid)?;
    let hooks: OrderedObject<Box<RawValue>> = match settings.get("hooks") {
        Some(hooks) => serde_json::from_str(hooks.get()).map_err(invalid)?,
        None => OrderedObject::default(),
    };
    let mut hooks = hooks.map(Member::Raw);
    let mut added_events = Vec::new();
    for event in REPORTED_HOOK_EVENTS {
        let groups: Vec<Box<RawValue>> = match hooks.get(event) {
            Some(Member::Raw(groups)) => serde_json::from_str(groups.get()).map_err(invalid)?,
            Some(Member::Edited(_)) | None => Vec::new(),
        };
        if groups.iter().any(|group| {
            serde_json::from_str::<Value>(group.get()).is_ok_and(|group| reports_every_call(&group))
        }) {
            continue;
        }
        let mut groups: Vec<_> = groups.into_iter().map(Group::Raw).collect();
        groups.push(Group::Report(ReportGroup::default()));
        hooks.insert(event, Member::Edited(groups));
        added_events.push(event);
    }
    let status_line_reports = settings.get("statusLine").is_some_and(|status_line| {
        serde_json::from_str::<Value>(status_line.get())
            .ok()
            .and_then(|status_line| {
                status_line
                    .get("command")
                    .and_then(Value::as_str)
                    .map(|command| command.contains(STATUS_LINE_REPORT_COMMAND))
            })
            .unwrap_or(false)
    });
    if !added_events.is_empty() {
        let mut settings = settings.map(SettingsMember::Raw);
        settings.insert("hooks", SettingsMember::Hooks(hooks));
        let mut contents = serde_json::to_string_pretty(&settings)
            .map_err(|error| Error::Unexpected(error.to_string()))?;
        contents.push('\n');
        crate::config::persist(settings_path, &contents)?;
    }
    Ok(Installed {
        settings_path: settings_path.to_owned(),
        added_events,
        status_line_reports,
    })
}

/// Whether a hook group runs the report command for every call, with no matcher narrowing it.
fn reports_every_call(group: &Value) -> bool {
    let unmatched = group
        .get("matcher")
        .is_none_or(|matcher| matches!(matcher.as_str(), Some("" | "*")));
    unmatched
        && group
            .get("hooks")
            .and_then(Value::as_array)
            .is_some_and(|hooks| {
                hooks
                    .iter()
                    .any(|hook| hook.get("command").and_then(Value::as_str) == Some(REPORT_COMMAND))
            })
}

/// A member as written, or one this command rewrote.
#[derive(Serialize)]
#[serde(untagged)]
enum Member {
    Raw(Box<RawValue>),
    Edited(Vec<Group>),
}

/// A hook group as written, or the one this command adds.
#[derive(Serialize)]
#[serde(untagged)]
enum Group {
    Raw(Box<RawValue>),
    Report(ReportGroup),
}

#[derive(Default, Serialize)]
struct ReportGroup {
    hooks: [ReportHook; 1],
}

#[derive(Serialize)]
struct ReportHook {
    #[serde(rename = "type")]
    kind: &'static str,
    command: &'static str,
    #[serde(rename = "async")]
    runs_async: bool,
}

impl Default for ReportHook {
    fn default() -> Self {
        Self {
            kind: "command",
            command: REPORT_COMMAND,
            runs_async: true,
        }
    }
}

#[derive(Serialize)]
#[serde(untagged)]
enum SettingsMember {
    Raw(Box<RawValue>),
    Hooks(OrderedObject<Member>),
}

/// A JSON object whose members keep their order; raw members keep their text as written.
struct OrderedObject<V>(Vec<(String, V)>);

impl<V> Default for OrderedObject<V> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<V> OrderedObject<V> {
    fn get(&self, key: &str) -> Option<&V> {
        self.0
            .iter()
            .find(|(member, _)| member == key)
            .map(|(_, value)| value)
    }

    fn insert(&mut self, key: &str, value: V) {
        match self.0.iter_mut().find(|(member, _)| member == key) {
            Some((_, existing)) => *existing = value,
            None => self.0.push((key.to_owned(), value)),
        }
    }

    fn map<W>(self, convert: impl Fn(V) -> W) -> OrderedObject<W> {
        OrderedObject(
            self.0
                .into_iter()
                .map(|(key, value)| (key, convert(value)))
                .collect(),
        )
    }
}

impl<'de> Deserialize<'de> for OrderedObject<Box<RawValue>> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(ObjectVisitor)
    }
}

struct ObjectVisitor;

impl<'de> Visitor<'de> for ObjectVisitor {
    type Value = OrderedObject<Box<RawValue>>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
        let mut members = Vec::new();
        while let Some(member) = access.next_entry()? {
            members.push(member);
        }
        Ok(OrderedObject(members))
    }
}

impl<V: Serialize> Serialize for OrderedObject<V> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, value) in &self.0 {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: &str = r#"{
  "model": "opus",
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "mimux agents report",
            "async": true
          }
        ]
      }
    ],
    "PreToolUse": [
      {
        "matcher": "Bash",
        "hooks": [{ "type": "command", "command": "guard" }]
      },
      {
        "matcher": "Read",
        "hooks": [{ "type": "command", "command": "mimux agents report", "async": true }]
      }
    ]
  },
  "statusLine": { "type": "command", "command": "cat | mimux agents report --status-line" },
  "env": { "B": "2", "A": "1" }
}
"#;

    #[test]
    fn installing_adds_the_missing_report_hooks_once_and_keeps_every_other_setting() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(SETTINGS_FILE_NAME);
        std::fs::write(&path, SETTINGS).unwrap();

        let installed = install(&path).unwrap();
        assert!(!installed.added_events.contains(&"Stop"));
        assert!(installed.added_events.contains(&"PreToolUse"));
        assert_eq!(installed.added_events.len(), REPORTED_HOOK_EVENTS.len() - 1);
        assert!(installed.status_line_reports);
        let written = std::fs::read_to_string(&path).unwrap();
        let settings: Value = serde_json::from_str(&written).unwrap();
        assert!(
            written.contains(r#""hooks": [{ "type": "command", "command": "guard" }]"#),
            "{written}"
        );
        assert!(!reports_every_call(&settings["hooks"]["PreToolUse"][1]));
        assert!(reports_every_call(&settings["hooks"]["PreToolUse"][2]));
        assert!(reports_every_call(&settings["hooks"]["MessageDisplay"][0]));
        let order = [
            "\"model\"",
            "\"hooks\"",
            "\"statusLine\"",
            "\"env\"",
            "\"B\"",
            "\"A\"",
        ]
        .map(|key| written.find(key).unwrap());
        assert!(order.is_sorted(), "{written}");

        assert_eq!(install(&path).unwrap().added_events, Vec::<&str>::new());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), written);
    }

    #[test]
    fn a_missing_settings_file_gets_only_the_hooks_and_a_status_line_notice() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(SETTINGS_FILE_NAME);

        let installed = install(&path).unwrap();
        assert_eq!(installed.added_events, REPORTED_HOOK_EVENTS);
        assert!(!installed.status_line_reports);
        assert!(installed.to_string().contains(STATUS_LINE_REPORT_COMMAND));
        let settings: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(settings.as_object().unwrap().len(), 1);
    }

    #[test]
    fn settings_that_are_not_an_object_are_left_alone() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(SETTINGS_FILE_NAME);
        std::fs::write(&path, "[]").unwrap();

        assert!(matches!(install(&path), Err(Error::InvalidInvocation(_))));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]");
    }
}
