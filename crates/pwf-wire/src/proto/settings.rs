//! Explicit protobuf mappings for user-settings operations.

use pwf_models::{
    session::Agent,
    settings::{AgentAccounts, RgbColor, TaskSearchBackend, UserSettings},
    task::{
        PriorityTier,
        order::{OrderDirection, OrderField, OrderSpec},
    },
};

use crate::pb;

#[must_use]
pub fn get_user_settings_response(settings: &UserSettings) -> pb::GetUserSettingsResponse {
    let colors = settings.task_status_colors();
    let project_colors = settings.project_status_colors();
    let note_colors = settings.note_status_colors();
    pb::GetUserSettingsResponse {
        search: settings.search_backend().map(|backend| match backend {
            TaskSearchBackend::Claude { model } => {
                pb::get_user_settings_response::Search::SearchModel(model.to_string())
            }
            TaskSearchBackend::OpenAiDecisions { api_key_file } => {
                pb::get_user_settings_response::Search::SearchOpenaiApiKeyFile(
                    api_key_file.to_string(),
                )
            }
        }),
        grouping_model: settings.grouping_model().to_string(),
        session: Some(pb::SessionSettings {
            snippets: settings
                .session()
                .snippets()
                .iter()
                .map(|(id, text)| (id.to_string(), text.to_string()))
                .collect(),
            agent: super::session::agent_value(settings.session().agent()),
            model: settings.session().model().map(ToString::to_string),
            effort: super::session::effort_value(settings.session().effort()),
            model_efforts: settings
                .session()
                .model_efforts()
                .iter()
                .map(|(model, effort)| (model.to_string(), super::session::effort_value(*effort)))
                .collect(),
            account: settings
                .session()
                .account()
                .map(|account| account.name.to_string()),
            accounts: Some(agent_accounts(settings.session().accounts())),
        }),
        task_header_fields: Some(pb::TaskHeaderFields {
            fields: settings
                .task_header_fields()
                .as_slice()
                .iter()
                .map(|field| field.as_str().to_string())
                .collect(),
        }),
        task_title_separator: Some(settings.task_title_separator().to_string()),
        datetime_format: settings.datetime_format().as_ref().to_string(),
        default_list_page_size: settings.default_list_page_size().get() as u64,
        default_query_limit: Some(settings.default_query_limit().into_inner() as u64),
        task_body_lines_max: Some(settings.task_body_lines_max().into_inner() as u64),
        project_status_colors: Some(pb::ProjectStatusColors {
            active: Some(rgb_color(project_colors.active())),
            paused: Some(rgb_color(project_colors.paused())),
        }),
        note_status_colors: Some(pb::NoteStatusColors {
            active: Some(rgb_color(note_colors.active())),
            verified: Some(rgb_color(note_colors.verified())),
        }),
        default_priority: match settings.default_priority() {
            PriorityTier::Low => pb::PriorityTier::Low,
            PriorityTier::Medium => pb::PriorityTier::Medium,
            PriorityTier::High => pb::PriorityTier::High,
            PriorityTier::Highest => pb::PriorityTier::Highest,
        } as i32,
        default_sort_order: Some(order_spec(settings.default_sort_order())),
        task_status_colors: Some(pb::TaskStatusColors {
            active: Some(rgb_color(colors.active())),
            done: Some(rgb_color(colors.done())),
            cancelled: Some(rgb_color(colors.cancelled())),
            backlog: Some(rgb_color(colors.backlog())),
            running: Some(rgb_color(colors.running())),
        }),
    }
}

fn agent_accounts(accounts: &AgentAccounts) -> pb::AgentAccounts {
    let programs = |agent| {
        accounts
            .programs(agent)
            .map(|(name, program)| (name.to_string(), program.to_string()))
            .collect()
    };
    pb::AgentAccounts {
        claude: programs(Agent::Claude),
        codex: programs(Agent::Codex),
    }
}

fn rgb_color(color: RgbColor) -> pb::RgbColor {
    pb::RgbColor {
        red: u32::from(color.red()),
        green: u32::from(color.green()),
        blue: u32::from(color.blue()),
    }
}

fn order_spec(order: OrderSpec) -> pb::OrderSpec {
    pb::OrderSpec {
        field: match order.field {
            OrderField::Created => pb::OrderField::Created,
            OrderField::Id => pb::OrderField::Id,
            OrderField::ProjectId => pb::OrderField::ProjectId,
            OrderField::Priority => pb::OrderField::Priority,
            OrderField::Effort => pb::OrderField::Effort,
            OrderField::Title => pb::OrderField::Title,
        } as i32,
        direction: match order.direction {
            OrderDirection::Asc => pb::OrderDirection::Asc,
            OrderDirection::Desc => pb::OrderDirection::Desc,
        } as i32,
    }
}
