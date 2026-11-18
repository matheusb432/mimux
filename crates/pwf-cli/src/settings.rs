//! Loads validated presentation settings through the resident server.

use anyhow::Context as _;
use pwf_client::{pb, settings::SettingsClient};
use pwf_models::{
    session::{Agent, SessionEffort},
    settings::{
        AgentAccounts, NoteStatusColors, ProjectStatusColors, RgbColor, SessionSettings,
        TaskBodyLinesMax, TaskHeaderFields, TaskQueryLimit, TaskSearchBackend, TaskStatusColors,
        TaskTitleSeparator, UserSettings,
    },
    task::{
        PriorityTier, TaskListLimit,
        order::{OrderDirection, OrderField, OrderSpec},
    },
};

/// Loads the latest complete user-settings snapshot.
pub async fn load(client: &SettingsClient) -> anyhow::Result<UserSettings> {
    let response = client.get_user_settings().await.map_err(crate::rpc_error)?;
    decode(response)
}

fn decode(response: pb::GetUserSettingsResponse) -> anyhow::Result<UserSettings> {
    let colors = response
        .task_status_colors
        .context("pwf-server returned user settings without task status colors")?;
    let project_colors = response
        .project_status_colors
        .context("pwf-server returned user settings without project status colors")?;
    let note_colors = response
        .note_status_colors
        .context("pwf-server returned user settings without note status colors")?;
    let default_priority = match pb::PriorityTier::try_from(response.default_priority).ok() {
        Some(pb::PriorityTier::Low) => PriorityTier::Low,
        Some(pb::PriorityTier::Medium) => PriorityTier::Medium,
        Some(pb::PriorityTier::High) => PriorityTier::High,
        Some(pb::PriorityTier::Highest) => PriorityTier::Highest,
        _ => anyhow::bail!("pwf-server returned invalid default priority"),
    };
    let default_sort_order = decode_order(
        response
            .default_sort_order
            .context("pwf-server returned user settings without default sort order")?,
    )?;
    Ok(UserSettings::new(
        TaskStatusColors::new(
            Some(decode_color("active", colors.active)?),
            Some(decode_color("done", colors.done)?),
            Some(decode_color("cancelled", colors.cancelled)?),
            Some(decode_color("backlog", colors.backlog)?),
        ),
        ProjectStatusColors::new(
            Some(decode_color("project.active", project_colors.active)?),
            Some(decode_color("project.paused", project_colors.paused)?),
        ),
        NoteStatusColors::new(
            Some(decode_color("note.active", note_colors.active)?),
            Some(decode_color("note.verified", note_colors.verified)?),
        ),
        default_priority,
        default_sort_order,
    )
    .with_task_running_color(match colors.running {
        Some(color) => decode_color("running", Some(color))?,
        None => TaskStatusColors::default().running(),
    })
    .with_session(decode_session(response.session.as_ref().context(
        "pwf-server returned user settings without session defaults",
    )?)?)
    .with_search_backend(response.search.map(decode_search).transpose()?)
    .with_grouping_model(
        response
            .grouping_model
            .parse()
            .context("pwf-server returned an invalid grouping model")?,
    )
    .with_task_header_fields(
        response
            .task_header_fields
            .map(|projection| {
                let fields = projection
                    .fields
                    .into_iter()
                    .map(|field| field.parse())
                    .collect::<Result<Vec<_>, _>>()?;
                TaskHeaderFields::try_new(fields).map_err(anyhow::Error::from)
            })
            .transpose()?
            .unwrap_or_default(),
    )
    .with_datetime_format(response.datetime_format.try_into()?)
    .with_task_title_separator(
        response
            .task_title_separator
            .map(TaskTitleSeparator::try_new)
            .transpose()?
            .unwrap_or_default(),
    )
    .with_default_list_page_size(TaskListLimit::try_new(usize::try_from(
        response.default_list_page_size,
    )?)?)
    .with_default_query_limit(
        response
            .default_query_limit
            .map(|value| {
                TaskQueryLimit::try_new(usize::try_from(value)?).map_err(anyhow::Error::from)
            })
            .transpose()?
            .unwrap_or_default(),
    )
    .with_task_body_lines_max(TaskBodyLinesMax::new(usize::try_from(
        response.task_body_lines_max.unwrap_or_default(),
    )?)))
}

fn decode_search(
    backend: pb::get_user_settings_response::Search,
) -> anyhow::Result<TaskSearchBackend> {
    Ok(match backend {
        pb::get_user_settings_response::Search::SearchModel(model) => TaskSearchBackend::Claude {
            model: model
                .parse()
                .context("pwf-server returned an invalid search model")?,
        },
        pb::get_user_settings_response::Search::SearchOpenaiApiKeyFile(path) => {
            TaskSearchBackend::OpenAiDecisions {
                api_key_file: path
                    .parse()
                    .context("pwf-server returned an invalid OpenAI API key path")?,
            }
        }
    })
}

fn decode_session(session: &pb::SessionSettings) -> anyhow::Result<SessionSettings> {
    let agent = Agent::try_from(pb::Agent::try_from(session.agent)?)
        .map_err(|_| anyhow::anyhow!("pwf-server returned an unspecified session agent"))?;
    let accounts = decode_agent_accounts(
        session
            .accounts
            .as_ref()
            .context("pwf-server returned session settings without agent accounts")?,
    )?;
    let account = session
        .account
        .as_deref()
        .map(|name| {
            accounts.get(agent, &name.parse()?).with_context(|| {
                format!(
                    "pwf-server returned a default {agent} account '{name}' missing from its accounts"
                )
            })
        })
        .transpose()?;
    Ok(SessionSettings::new(
        agent,
        session.model.as_deref().map(str::parse).transpose()?,
        decode_session_effort(session.effort)?,
    )
    .with_model_efforts(
        session
            .model_efforts
            .iter()
            .map(|(model, effort)| Ok((model.parse()?, decode_session_effort(*effort)?)))
            .collect::<anyhow::Result<_>>()?,
    )
    .with_snippets(
        session
            .snippets
            .iter()
            .map(|(id, text)| Ok((id.parse()?, text.parse()?)))
            .collect::<anyhow::Result<_>>()?,
    )
    .with_accounts(accounts, account))
}

fn decode_agent_accounts(accounts: &pb::AgentAccounts) -> anyhow::Result<AgentAccounts> {
    let programs = |programs: &std::collections::HashMap<String, String>| {
        programs
            .iter()
            .map(|(name, program)| Ok((name.parse()?, program.parse()?)))
            .collect::<anyhow::Result<_>>()
    };
    Ok(AgentAccounts::new(
        programs(&accounts.claude)?,
        programs(&accounts.codex)?,
    ))
}

fn decode_session_effort(effort: i32) -> anyhow::Result<SessionEffort> {
    SessionEffort::try_from(pb::SessionEffort::try_from(effort)?)
        .map_err(|_| anyhow::anyhow!("pwf-server returned an unspecified session effort"))
}

fn decode_order(order: pb::OrderSpec) -> anyhow::Result<OrderSpec> {
    let field = match pb::OrderField::try_from(order.field).ok() {
        Some(pb::OrderField::Created) => OrderField::Created,
        Some(pb::OrderField::Id) => OrderField::Id,
        Some(pb::OrderField::ProjectId) => OrderField::ProjectId,
        Some(pb::OrderField::Priority) => OrderField::Priority,
        Some(pb::OrderField::Effort) => OrderField::Effort,
        Some(pb::OrderField::Title) => OrderField::Title,
        _ => anyhow::bail!("pwf-server returned invalid default sort field"),
    };
    let direction = match pb::OrderDirection::try_from(order.direction).ok() {
        Some(pb::OrderDirection::Asc) => OrderDirection::Asc,
        Some(pb::OrderDirection::Desc) => OrderDirection::Desc,
        _ => anyhow::bail!("pwf-server returned invalid default sort direction"),
    };
    Ok(OrderSpec { field, direction })
}

fn decode_color(field: &'static str, color: Option<pb::RgbColor>) -> anyhow::Result<RgbColor> {
    let color = color
        .with_context(|| format!("pwf-server returned user settings without {field} color"))?;
    Ok(RgbColor::new(
        decode_component(field, "red", color.red)?,
        decode_component(field, "green", color.green)?,
        decode_component(field, "blue", color.blue)?,
    ))
}

fn decode_component(field: &str, component: &str, value: u32) -> anyhow::Result<u8> {
    u8::try_from(value).with_context(|| {
        format!("pwf-server returned out-of-range {field} {component} color component {value}")
    })
}

#[cfg(test)]
mod tests {
    use pwf_client::pb;

    use super::{UserSettings, decode};

    fn valid_response() -> pb::GetUserSettingsResponse {
        pb::GetUserSettingsResponse {
            search: None,
            grouping_model: "claude-haiku-5-5".to_string(),
            session: Some(pb::SessionSettings {
                snippets: std::collections::HashMap::new(),
                agent: pb::Agent::Codex as i32,
                model: None,
                effort: pb::SessionEffort::High as i32,
                model_efforts: std::collections::HashMap::new(),
                account: None,
                accounts: Some(pb::AgentAccounts::default()),
            }),
            task_header_fields: None,
            task_title_separator: Some(" :: ".to_string()),
            task_status_colors: Some(pb::TaskStatusColors {
                active: Some(pb::RgbColor {
                    red: 100,
                    green: 149,
                    blue: 237,
                }),
                done: Some(pb::RgbColor {
                    red: 163,
                    green: 230,
                    blue: 53,
                }),
                cancelled: Some(pb::RgbColor {
                    red: 255,
                    green: 107,
                    blue: 138,
                }),
                backlog: Some(pb::RgbColor {
                    red: 234,
                    green: 179,
                    blue: 8,
                }),
                running: None,
            }),
            project_status_colors: Some(pb::ProjectStatusColors {
                active: Some(pb::RgbColor {
                    red: 100,
                    green: 149,
                    blue: 237,
                }),
                paused: Some(pb::RgbColor {
                    red: 255,
                    green: 107,
                    blue: 138,
                }),
            }),
            note_status_colors: Some(pb::NoteStatusColors {
                active: Some(pb::RgbColor {
                    red: 100,
                    green: 149,
                    blue: 237,
                }),
                verified: Some(pb::RgbColor {
                    red: 163,
                    green: 230,
                    blue: 53,
                }),
            }),
            datetime_format: pwf_models::settings::DateTimeFormat::default()
                .as_ref()
                .to_string(),
            default_list_page_size: 10,
            default_query_limit: None,
            task_body_lines_max: None,
            default_priority: pb::PriorityTier::Medium as i32,
            default_sort_order: Some(pb::OrderSpec {
                field: pb::OrderField::Id as i32,
                direction: pb::OrderDirection::Desc as i32,
            }),
        }
    }

    #[test]
    fn search_backends_decode_and_reject_invalid_provider_values() {
        use pb::get_user_settings_response::Search;
        use pwf_models::settings::TaskSearchBackend;

        let key_file = std::env::temp_dir()
            .join("synthetic-openai-key")
            .display()
            .to_string();
        for (wire, expected) in [
            (
                Search::SearchModel("test-model".into()),
                TaskSearchBackend::Claude {
                    model: "test-model".parse().unwrap(),
                },
            ),
            (
                Search::SearchOpenaiApiKeyFile(key_file.clone()),
                TaskSearchBackend::OpenAiDecisions {
                    api_key_file: key_file.parse().unwrap(),
                },
            ),
        ] {
            let response = pb::GetUserSettingsResponse {
                search: Some(wire),
                ..valid_response()
            };
            assert_eq!(decode(response).unwrap().search_backend(), Some(&expected));
        }
        for wire in [
            Search::SearchModel("default".into()),
            Search::SearchOpenaiApiKeyFile("relative".into()),
        ] {
            let response = pb::GetUserSettingsResponse {
                search: Some(wire),
                ..valid_response()
            };
            assert!(decode(response).is_err());
        }
    }

    #[test]
    fn settings_response_requires_valid_session_preferences() {
        let mut response = valid_response();
        response.session = None;
        assert!(decode(response).is_err());
        for (agent, model, effort) in [
            (0, "opus", 4),
            (99, "opus", 4),
            (1, "", 4),
            (1, "default", 4),
            (1, "opus", 0),
            (1, "opus", 99),
        ] {
            let mut response = valid_response();
            response.session = Some(pb::SessionSettings {
                snippets: std::collections::HashMap::new(),
                agent,
                model: Some(model.to_string()),
                effort,
                model_efforts: std::collections::HashMap::new(),
                account: None,
                accounts: Some(pb::AgentAccounts::default()),
            });
            assert!(decode(response).is_err());
        }
        for (model, effort) in [("default", 3), ("fable", 0), ("fable", 99)] {
            let mut response = valid_response();
            response.session.as_mut().unwrap().model_efforts =
                std::collections::HashMap::from([(model.to_string(), effort)]);
            assert!(decode(response).is_err(), "{model} = {effort}");
        }
    }

    #[test]
    fn session_accounts_decode_and_the_default_account_must_belong_to_the_agent() {
        use pwf_models::session::Agent;

        let with_accounts = |account: Option<&str>, codex_account: &str| {
            let mut response = valid_response();
            let session = response.session.as_mut().unwrap();
            session.agent = pb::Agent::Claude as i32;
            session.account = account.map(str::to_string);
            session.accounts = Some(pb::AgentAccounts {
                claude: std::collections::HashMap::from([
                    ("work".to_string(), "/opt/bin/claude-work".to_string()),
                    ("alt".to_string(), "claude-alt".to_string()),
                ]),
                codex: std::collections::HashMap::from([(
                    codex_account.to_string(),
                    "codex-other".to_string(),
                )]),
            });
            decode(response)
        };

        let settings = with_accounts(Some("alt"), "other").unwrap();
        let session = settings.session();
        assert_eq!(
            session.account().map(|account| account.executable.as_ref()),
            Some("claude-alt")
        );
        assert_eq!(
            session
                .accounts()
                .names(Agent::Claude)
                .map(AsRef::as_ref)
                .collect::<Vec<_>>(),
            ["alt", "work"]
        );
        assert_eq!(
            session
                .accounts()
                .names(Agent::Codex)
                .map(AsRef::as_ref)
                .collect::<Vec<_>>(),
            ["other"]
        );
        assert!(
            with_accounts(None, "other")
                .unwrap()
                .session()
                .account()
                .is_none()
        );
        for (account, codex_account) in [
            (Some("other"), "other"),
            (Some("missing"), "other"),
            (None, "a b"),
        ] {
            assert!(
                with_accounts(account, codex_account).is_err(),
                "{account:?} with codex {codex_account}"
            );
        }
        let mut response = valid_response();
        response.session.as_mut().unwrap().accounts = None;
        assert!(decode(response).is_err());
    }

    #[test]
    fn settings_response_preserves_empty_headers_and_rejects_invalid_fields() {
        let mut response = valid_response();
        response.task_header_fields = Some(pb::TaskHeaderFields { fields: vec![] });
        assert_eq!(
            decode(response).unwrap().task_header_fields().as_slice(),
            []
        );
        for fields in [vec!["title", "title"], vec!["unknown"]] {
            let mut response = valid_response();
            response.task_header_fields = Some(pb::TaskHeaderFields {
                fields: fields.into_iter().map(str::to_string).collect(),
            });
            assert!(decode(response).is_err());
        }
    }

    #[test]
    fn settings_response_validates_query_limits_and_preserves_unlimited_bodies() {
        let defaults = decode(valid_response()).unwrap();
        assert_eq!(defaults.default_query_limit().into_inner(), 5);
        assert_eq!(defaults.task_body_lines_max().into_inner(), 0);
        let mut response = valid_response();
        response.default_query_limit = Some(3);
        response.task_body_lines_max = Some(15);
        let settings = decode(response).unwrap();
        assert_eq!(settings.default_query_limit().into_inner(), 3);
        assert_eq!(settings.task_body_lines_max().into_inner(), 15);
        for limit in [0, 100_001, u64::MAX] {
            let mut response = valid_response();
            response.default_query_limit = Some(limit);
            assert!(decode(response).is_err());
        }
    }

    #[test]
    fn settings_response_validates_list_defaults() {
        assert_eq!(decode(valid_response()).unwrap(), UserSettings::default());
        let mut response = valid_response();
        response.default_list_page_size = 20;
        assert_eq!(decode(response).unwrap().default_list_page_size().get(), 20);
        for size in [0, 100_001, u64::MAX] {
            let mut response = valid_response();
            response.default_list_page_size = size;
            assert!(decode(response).is_err());
        }
        let mut response = valid_response();
        response.datetime_format = "%J".to_string();
        assert!(decode(response).is_err());
        let mut response = valid_response();
        response.default_priority = 999;
        assert!(decode(response).is_err());
        let mut response = valid_response();
        response.default_sort_order = None;
        assert!(decode(response).is_err());
        for order in [
            pb::OrderSpec {
                field: 999,
                direction: 1,
            },
            pb::OrderSpec {
                field: 1,
                direction: 999,
            },
        ] {
            let mut response = valid_response();
            response.default_sort_order = Some(order);
            assert!(decode(response).is_err());
        }
    }

    #[test]
    fn settings_response_preserves_empty_separators_and_defaults_absence() {
        let mut response = valid_response();
        response.task_title_separator = None;
        assert_eq!(
            decode(response).unwrap().task_title_separator().as_ref(),
            " :: "
        );
        for separator in ["", " ", " → "] {
            let mut response = valid_response();
            response.task_title_separator = Some(separator.to_string());
            assert_eq!(
                decode(response).unwrap().task_title_separator().as_ref(),
                separator
            );
        }
        let mut response = valid_response();
        response.task_title_separator = Some("\u{1b}[31m".to_string());
        assert!(decode(response).is_err());
    }

    #[test]
    fn settings_response_requires_the_color_aggregate() {
        let error = decode(pb::GetUserSettingsResponse {
            task_status_colors: None,
            ..valid_response()
        })
        .unwrap_err();

        assert!(error.to_string().contains("without task status colors"));
    }

    #[test]
    fn settings_response_validates_running_color_and_defaults_when_absent() {
        let mut response = valid_response();
        assert_eq!(
            decode(response.clone())
                .unwrap()
                .task_status_colors()
                .running(),
            pwf_models::settings::RgbColor::new(242, 133, 0)
        );
        response.task_status_colors.as_mut().unwrap().running = Some(pb::RgbColor {
            red: 18,
            green: 52,
            blue: 86,
        });
        assert_eq!(
            decode(response.clone())
                .unwrap()
                .task_status_colors()
                .running(),
            pwf_models::settings::RgbColor::new(18, 52, 86)
        );
        response
            .task_status_colors
            .as_mut()
            .unwrap()
            .running
            .as_mut()
            .unwrap()
            .green = 256;
        assert!(
            decode(response)
                .unwrap_err()
                .to_string()
                .contains("out-of-range running green")
        );
    }

    #[test]
    fn settings_response_rejects_out_of_range_color_components() {
        let error = decode(pb::GetUserSettingsResponse {
            task_status_colors: Some(pb::TaskStatusColors {
                active: Some(pb::RgbColor {
                    red: 256,
                    green: 0,
                    blue: 0,
                }),
                done: None,
                cancelled: None,
                backlog: None,
                running: None,
            }),
            ..valid_response()
        })
        .unwrap_err();

        assert!(
            error
                .to_string()
                .contains("out-of-range active red color component 256")
        );
    }
}
