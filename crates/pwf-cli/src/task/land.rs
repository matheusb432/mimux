use clap::Args;
use pwf_client::{project::ProjectClient, task::TaskClient};
use pwf_land::{LandError, LandRequest};
use pwf_models::{
    session::{SessionTaskIds, SessionTaskIdsError},
    task::TaskReport,
};

use super::batch::Identifiers;

#[derive(Args, Debug)]
pub struct Arguments {
    #[command(flatten)]
    identifier: Identifiers,
    /// Completion report recorded on each task.
    #[arg(short = 'r', long)]
    report: TaskReport,
}

impl Arguments {
    /// The IDs of the one session whose tasks land together.
    fn task_ids(&self) -> Result<SessionTaskIds, SessionTaskIdsError> {
        SessionTaskIds::try_new(self.identifier.ids().iter().cloned())
    }
}

pub(super) async fn run(
    arguments: &Arguments,
    tasks: &TaskClient,
    projects: &ProjectClient,
) -> anyhow::Result<String> {
    let task_ids = arguments
        .task_ids()
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let request = LandRequest {
        task_ids,
        report: arguments.report.clone(),
        directory: std::env::current_dir()?,
    };
    match pwf_land::land_tasks(tasks, projects, request).await {
        Ok(outcome) => Ok(outcome.to_string()),
        Err(LandError::Client { context, source }) => {
            Err(crate::rpc_error(source).context(context))
        }
        Err(error) => Err(anyhow::anyhow!("{error}")),
    }
}

#[cfg(test)]
mod tests {
    use pwf_models::session::SessionTaskIdsError;

    use super::Arguments;
    use crate::{
        command::{RootCommand, parse_argv},
        task::{Command, TaskCommand},
    };

    fn land_arguments(ids: &str) -> Arguments {
        let cli = parse_argv(
            ["task", "land", ids, "--report", "Shipped."]
                .map(str::to_string)
                .to_vec(),
        )
        .unwrap();
        match cli.command {
            RootCommand::Task(Command::Task(task)) => match task.command {
                TaskCommand::Land(arguments) => Some(arguments),
                _ => None,
            },
            _ => None,
        }
        .unwrap()
    }

    #[test]
    fn land_takes_up_to_eight_task_ids_of_one_session() {
        let eight = land_arguments("foo1,foo2,foo3,foo4,foo5,foo6,foo7,foo8");
        assert_eq!(eight.task_ids().map(|ids| ids.iter().len()), Ok(8));

        let nine = land_arguments("foo1,foo2,foo3,foo4,foo5,foo6,foo7,foo8,foo9");
        assert_eq!(
            nine.task_ids(),
            Err(SessionTaskIdsError::TooMany { count: 9, max: 8 })
        );
    }
}
