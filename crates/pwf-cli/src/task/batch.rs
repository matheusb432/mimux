use clap::{Args, FromArgMatches};
use pwf_models::task::TaskId;

#[derive(Args, Debug)]
#[group(required = true)]
struct TaskIdentifiersArguments {
    /// Task IDs as one comma-separated value; positional or --id.
    #[arg(value_name = "IDS")]
    task_id_positional: Option<String>,
    #[arg(value_name = "NUMBER", hide = true, requires = "task_id_positional")]
    task_id_number: Option<String>,
    #[arg(long = "id", value_name = "IDS", conflicts_with = "task_id_positional")]
    task_id_flag: Option<TaskIds>,
}

#[derive(Debug)]
pub(crate) struct Identifiers {
    task_id: TaskIds,
}

impl Identifiers {
    pub(super) fn ids(&self) -> &[TaskId] {
        &self.task_id.0
    }
}

impl TryFrom<TaskIdentifiersArguments> for Identifiers {
    type Error = clap::Error;

    fn try_from(arguments: TaskIdentifiersArguments) -> Result<Self, Self::Error> {
        super::parse_identifier_arguments(
            arguments.task_id_positional,
            arguments.task_id_number,
            arguments.task_id_flag,
        )
        .map(|task_id| Self { task_id })
    }
}

impl FromArgMatches for Identifiers {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        TaskIdentifiersArguments::from_arg_matches(matches)?.try_into()
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

impl Args for Identifiers {
    fn group_id() -> Option<clap::Id> {
        TaskIdentifiersArguments::group_id()
    }

    fn augment_args(command: clap::Command) -> clap::Command {
        TaskIdentifiersArguments::augment_args(command)
    }

    fn augment_args_for_update(command: clap::Command) -> clap::Command {
        TaskIdentifiersArguments::augment_args_for_update(command)
    }
}

#[derive(Clone, Debug)]
struct TaskIds(Vec<TaskId>);

impl std::str::FromStr for TaskIds {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let mut ids = Vec::new();
        for value in raw.split(',') {
            let id: TaskId = value
                .parse()
                .map_err(|error: pwf_models::task::TaskIdError| error.to_string())?;
            if ids.contains(&id) {
                return Err(format!("duplicate task ID {id}"));
            }
            ids.push(id);
        }
        Ok(Self(ids))
    }
}

pub(super) async fn run(
    ids: &[TaskId],
    mut operation: impl AsyncFnMut(&TaskId) -> anyhow::Result<String>,
) -> anyhow::Result<String> {
    let mut output = Vec::new();
    for id in ids {
        match operation(id).await {
            Ok(result) => output.push(result),
            Err(error) => {
                if ids.len() == 1 {
                    return Err(error);
                }
                if !output.is_empty() {
                    use std::io::Write as _;
                    // The failure matters more than reporting earlier successes to a closed pipe.
                    let _ = writeln!(std::io::stdout().lock(), "{}", output.join("\n"));
                }
                return Err(error.context(format!("task {id} failed; {} earlier task(s) completed; remaining tasks were not attempted", output.len())));
            }
        }
    }
    Ok(output.join("\n"))
}
