use clap::{Args, ValueEnum};
use mimux_client::{MimuxClient, request};
use mimux_models::{
    ProjectAffiliation, ProjectBuildDelivery, ProjectChanges, ProjectColor, ProjectFileIgnoreMode,
    ProjectIcon, ProjectId, ProjectPushNotifications,
    project::{
        quick_read::ProjectQuickReadMode,
        terminal_tab_title::ProjectTerminalTabTitle,
        upload_directory::{ProjectUploadDirectory, ProjectUploadDirectoryKind},
    },
};
use mimux_wire::pb;
use serde::Deserialize;

use crate::{
    error::Error,
    json::{DecodeJson, Field, Json},
    output::Outcome,
    rpc,
};

#[derive(Debug, Args)]
#[command(after_long_help = r#"Example:
  mimux project edit MUX '{"display_name":"Mimux","quick_read_mode":"include","viewable_extensions":["md"]}'

Omitted fields retain their value. color:null clears the override and git_remote:null the
remote; groups replaces every group, and [] clears them; affiliation is "personal" or "work";
include_in_full_export is true or false; build_delivery is "on" or "off";
terminal_layout:{"terminal_layout_id":null} follows the user default.
Directory or session renames require explicit --acknowledge values."#)]
pub(crate) struct Arguments {
    #[arg(value_parser = crate::cli::parse_project_id)]
    project_id: ProjectId,
    #[arg(value_name = "JSON_PAYLOAD")]
    changes: Json<pb::ProjectChanges>,
    /// Acknowledge the server's rename consequences; repeat or separate with commas.
    #[arg(long, value_enum, value_delimiter = ',')]
    acknowledge: Vec<Warning>,
    #[arg(long)]
    json: bool,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Warning {
    #[value(name = "mux_session_renamed")]
    MuxSessionRenamed,
    #[value(name = "directory_renamed")]
    DirectoryRenamed,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ChangesJson {
    display_name: Field<String>,
    directory: Field<String>,
    mux_session_name: Field<String>,
    color: Field<String>,
    viewable_extensions: Field<Vec<String>>,
    quick_read_mode: Field<String>,
    file_ignore_mode: Field<String>,
    upload_directory: Field<super::add::UploadDirectoryJson>,
    push_notifications: Field<String>,
    terminal_layout: Field<super::add::TerminalLayoutJson>,
    git_remote: Field<String>,
    affiliation: Field<String>,
    groups: Field<Vec<String>>,
    include_in_full_export: Field<bool>,
    build_delivery: Field<String>,
}

impl DecodeJson for pb::ProjectChanges {
    type Input = ChangesJson;

    fn decode(input: Self::Input) -> Result<Self, String> {
        let changes = Self {
            display_name: input.display_name.set("display_name")?,
            directory: input.directory.set("directory")?,
            mux_session_name: input.mux_session_name.set("mux_session_name")?,
            color: string_patch(input.color),
            git_remote: string_patch(input.git_remote),
            affiliation: input
                .affiliation
                .set("affiliation")?
                .map(|affiliation| {
                    ProjectAffiliation::try_from(affiliation.as_str())
                        .map(|affiliation| i32::from(pb::ProjectAffiliation::from(affiliation)))
                        .map_err(|error| error.to_string())
                })
                .transpose()?,
            groups: input
                .groups
                .set("groups")?
                .map(|groups| pb::ProjectGroups { groups }),
            include_in_full_export: input.include_in_full_export.set("include_in_full_export")?,
            build_delivery: input
                .build_delivery
                .set("build_delivery")?
                .map(|delivery| {
                    ProjectBuildDelivery::try_from(delivery.as_str())
                        .map(|delivery| i32::from(pb::ProjectBuildDelivery::from(delivery)))
                        .map_err(|error| error.to_string())
                })
                .transpose()?,
            viewable_extensions: input
                .viewable_extensions
                .set("viewable_extensions")?
                .map(|extensions| pb::ProjectViewableExtensions { extensions }),
            quick_read_mode: input
                .quick_read_mode
                .set("quick_read_mode")?
                .map(|mode| {
                    ProjectQuickReadMode::try_from(mode.as_str())
                        .map(|mode| i32::from(pb::ProjectQuickReadMode::from(mode)))
                        .map_err(|error| error.to_string())
                })
                .transpose()?,
            file_ignore_mode: input
                .file_ignore_mode
                .set("file_ignore_mode")?
                .map(|mode| {
                    ProjectFileIgnoreMode::try_from(mode.as_str())
                        .map(|mode| i32::from(pb::ProjectFileIgnoreMode::from(mode)))
                        .map_err(|error| error.to_string())
                })
                .transpose()?,
            upload_directory: input
                .upload_directory
                .set("upload_directory")?
                .map(|directory| {
                    let kind = ProjectUploadDirectoryKind::try_from(directory.kind.as_str())
                        .map_err(|error| error.to_string())?;
                    ProjectUploadDirectory::try_new(kind, directory.path)
                        .map(|directory| (&directory).into())
                        .map_err(|error| error.to_string())
                })
                .transpose()?,
            push_notifications: input
                .push_notifications
                .set("push_notifications")?
                .map(|setting| {
                    ProjectPushNotifications::try_from(setting.as_str())
                        .map(|setting| i32::from(pb::ProjectPushNotifications::from(setting)))
                        .map_err(|error| error.to_string())
                })
                .transpose()?,
            terminal_layout: input.terminal_layout.set("terminal_layout")?.map(|layout| {
                pb::ProjectTerminalLayout {
                    terminal_layout_id: layout.terminal_layout_id,
                }
            }),
        };
        let validated = ProjectChanges::try_from(changes).map_err(|error| error.to_string())?;
        if validated.is_unchanged() {
            return Err("project edit requires at least one changed field".into());
        }
        Ok((&validated).into())
    }
}

fn string_patch(field: Field<String>) -> Option<pb::StringPatchField> {
    match field {
        Field::Unchanged => None,
        Field::Clear => Some(pb::StringPatchField {
            operation: Some(pb::string_patch_field::Operation::Clear(pb::ClearField {})),
        }),
        Field::Set(value) => Some(pb::StringPatchField {
            operation: Some(pb::string_patch_field::Operation::Set(value)),
        }),
    }
}

pub(super) async fn run(client: &MimuxClient, arguments: Arguments) -> Result<Outcome, Error> {
    client
        .projects()
        .update_project(request(pb::UpdateProjectRequest {
            project_id: arguments.project_id.to_string(),
            changes: Some(arguments.changes.0),
            acknowledged_warnings: arguments
                .acknowledge
                .into_iter()
                .map(|warning| {
                    i32::from(match warning {
                        Warning::MuxSessionRenamed => pb::ProjectUpdateWarning::MuxSessionRenamed,
                        Warning::DirectoryRenamed => pb::ProjectUpdateWarning::DirectoryRenamed,
                    })
                })
                .collect(),
        }))
        .await
        .map_err(|status| rpc::error(&status))?;
    Outcome::mutation(
        "Updated project",
        arguments.project_id.to_string(),
        arguments.json,
    )
}

#[derive(Debug, Args)]
#[command(after_long_help = r#"Example:
  mimux project appearance MUX '{"icon":"terminal","color_override":null,"terminal_tab_title":"icon_project_name"}'"#)]
pub(crate) struct AppearanceArguments {
    #[arg(value_parser = crate::cli::parse_project_id)]
    project_id: ProjectId,
    #[arg(value_name = "JSON_PAYLOAD")]
    appearance: Json<pb::SetProjectAppearanceRequest>,
    #[arg(long)]
    json: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AppearanceJson {
    icon: String,
    color_override: Option<String>,
    terminal_tab_title: String,
}

impl DecodeJson for pb::SetProjectAppearanceRequest {
    type Input = AppearanceJson;

    fn decode(input: Self::Input) -> Result<Self, String> {
        let icon = ProjectIcon::try_new(input.icon).map_err(|error| error.to_string())?;
        let color_override = input
            .color_override
            .map(|value| ProjectColor::try_new(&value))
            .transpose()
            .map_err(|error| error.to_string())?;
        let title = ProjectTerminalTabTitle::try_from(input.terminal_tab_title.as_str())
            .map_err(|error| error.to_string())?;
        Ok(Self {
            project_id: String::new(),
            icon: icon.as_str().to_owned(),
            color_override: color_override.map(|color| color.to_string()),
            terminal_tab_title: i32::from(pb::ProjectTerminalTabTitle::from(title)),
        })
    }
}

pub(super) async fn appearance(
    client: &MimuxClient,
    arguments: AppearanceArguments,
) -> Result<Outcome, Error> {
    let mut request_value = arguments.appearance.0;
    request_value.project_id = arguments.project_id.to_string();
    client
        .projects()
        .set_project_appearance(request(request_value))
        .await
        .map_err(|status| rpc::error(&status))?;
    Outcome::mutation(
        "Updated project appearance",
        arguments.project_id.to_string(),
        arguments.json,
    )
}
