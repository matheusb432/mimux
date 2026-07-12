//! loom adapter: parse `loom repos list` TSV and expose it through the
//! application's `RepoSource` port.

use application::ports::RepoSource;
use domain::repos::Repo;

#[derive(Debug, Clone)]
pub struct LoomRepos {
    pub bin: String,
}

impl RepoSource for LoomRepos {
    fn list_repos(&self) -> Vec<Repo> {
        list_repos(&self.bin)
    }
}

pub fn parse_repos_tsv(raw: &str) -> Vec<Repo> {
    raw.lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let path = fields.next()?.trim();
            let code = fields.next()?.trim();
            let slug = fields.next()?.trim();
            if path.is_empty() || slug.is_empty() {
                return None;
            }
            Some(Repo {
                path: path.to_string(),
                code: (!code.is_empty()).then(|| code.to_string()),
                slug: slug.to_string(),
            })
        })
        .collect()
}

pub fn list_repos(loom: &str) -> Vec<Repo> {
    std::process::Command::new(loom)
        .args(["repos", "list"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| parse_repos_tsv(&String::from_utf8_lossy(&output.stdout)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TSV: &str = "\
/home/u/projects/loom\tCFG\tloom
/home/u/projects/study-notes\t\tstudy-notes
/home/u/projects/pwf\tPWF\tpwf";

    #[test]
    fn parses_rows_keeping_empty_code() {
        let got = parse_repos_tsv(TSV);
        assert_eq!(got.len(), 3);
        assert_eq!(
            got[0],
            Repo {
                path: "/home/u/projects/loom".into(),
                code: Some("CFG".into()),
                slug: "loom".into()
            }
        );
        assert_eq!(
            got[1],
            Repo {
                path: "/home/u/projects/study-notes".into(),
                code: None,
                slug: "study-notes".into()
            }
        );
    }

    #[test]
    fn skips_blank_and_malformed_lines() {
        let raw = "\n/home/u/a\tA\ta\n\tnope\nonlyonefield\n";
        let got = parse_repos_tsv(raw);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].slug, "a");
    }
}
