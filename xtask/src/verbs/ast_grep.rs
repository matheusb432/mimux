//! ast-grep source-policy gate, active only when the repository carries `sgconfig.yml`.

use std::path::Path;

use crate::task::Step;

const CONFIG_FILE: &str = "sgconfig.yml";
const RULE_TESTS_DIR: &str = "rule-tests";

pub(super) fn check_steps(root: &Path) -> Vec<Step> {
    check_steps_for(&root.join(CONFIG_FILE))
}

fn check_steps_for(config: &Path) -> Vec<Step> {
    if !config.is_file() {
        return Vec::new();
    }

    let mut steps = vec![Step::new("check-ast-grep-rules", "ast-grep", ["scan"])];
    let root = config.parent().unwrap_or(Path::new("."));
    if root.join(RULE_TESTS_DIR).is_dir() {
        steps.push(Step::new(
            "test-ast-grep-rules",
            "ast-grep",
            [
                "test",
                "--test-dir",
                RULE_TESTS_DIR,
                "--skip-snapshot-tests",
            ],
        ));
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_rule_tests_follow_the_policy_scan() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join(CONFIG_FILE);
        std::fs::write(&config, "ruleDirs:\n  - rules\n").unwrap();
        std::fs::create_dir(temp.path().join(RULE_TESTS_DIR)).unwrap();

        let steps = check_steps_for(&config);

        assert_eq!(
            steps
                .iter()
                .map(|step| step.label.as_str())
                .collect::<Vec<_>>(),
            ["check-ast-grep-rules", "test-ast-grep-rules"]
        );
        assert_eq!(
            steps[1].args,
            ["test", "--test-dir", "rule-tests", "--skip-snapshot-tests"]
        );
    }
}
