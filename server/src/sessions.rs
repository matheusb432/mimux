//! The `/sessions` listing transform. The `SessionInfo` payload type lives in
//! the shared `wire` crate; this module turns discovered `*.ndjson` filenames
//! into rich `SessionInfo`s. Agent is assumed Claude (the only R1 adapter).

use crate::event::{Mode, SessionInfo};

/// Turn a directory's filenames into rich `SessionInfo`s (one per `*.ndjson`),
/// preserving input order.
pub fn rich_sessions_from_filenames(names: &[String]) -> Vec<SessionInfo> {
    names
        .iter()
        .filter_map(|n| n.strip_suffix(".ndjson"))
        .map(|stem| SessionInfo {
            name: stem.to_string(),
            mode: Mode::Rich,
            agent: Some("claude".into()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ndjson_files_become_rich_sessions_named_by_stem() {
        let names = vec![
            "self.ndjson".to_string(),
            "build.log".to_string(),
            "code.ndjson".to_string(),
        ];
        let got = rich_sessions_from_filenames(&names);
        assert_eq!(
            got,
            vec![
                SessionInfo {
                    name: "self".into(),
                    mode: Mode::Rich,
                    agent: Some("claude".into())
                },
                SessionInfo {
                    name: "code".into(),
                    mode: Mode::Rich,
                    agent: Some("claude".into())
                },
            ]
        );
    }

    #[test]
    fn serializes_to_expected_json() {
        let s = SessionInfo {
            name: "self".into(),
            mode: Mode::Rich,
            agent: Some("claude".into()),
        };
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"name":"self","mode":"rich","agent":"claude"})
        );
    }
}
