//! Warm application operations on migrated, file-backed databases with production WAL settings.

#[path = "application_sqlite/fixture.rs"]
mod fixture;

use std::{
    hint::black_box,
    time::{Duration, Instant},
};

use anyhow::Result;
use criterion::Criterion;
use fixture::Fixture;
use mimux_application::{
    connections::get_lan_configuration,
    profile_terminal_tabs::get_profile_terminal_tabs::{self, GetProfileTerminalTabs},
    profiles::{
        delete_profile::{self, DeleteProfile},
        delete_profile_project::{self, DeleteProfileProject},
        ensure_active_profile::{self, EnsureActiveProfile},
    },
    projects::{
        pause_project::{self, PauseProject},
        project_selection::ProjectSelection,
        resume_project::{self, ResumeProject},
    },
    push_notifications::{
        ensure_push_vapid_key::{self, EnsurePushVapidKey},
        list_push_targets::{self, ListPushTargets},
    },
    system_settings::{
        set_file_icon_theme::{self, SetFileIconTheme},
        set_terminal_shell_lifecycle::{self, SetTerminalShellLifecycle},
    },
    terminal_actions::{
        get_cmd_palette_menu_graph::{self, GetCmdPaletteMenuGraph},
        get_terminal_actions::{self, GetTerminalActions},
        get_terminal_keybar::{self, GetTerminalKeybar},
        replace_terminal_keybar::{self, ReplaceTerminalKeybar},
    },
    terminal_controls::{
        create_terminal_controls::{self, CreateTerminalControls},
        update_terminal_control_appearance::{self, UpdateTerminalControlAppearance},
    },
};
use mimux_infra::web_push::WebPushGateway;
use mimux_models::{
    CmdPaletteMenuId, FileIconTheme, ProfileId, ProjectId, SessionName, TerminalActionId,
    TerminalKeybarConfiguration, TerminalMultiplexer, TerminalShellLifecycle,
    terminal_controls::{
        TerminalControlAppearanceRevision, TerminalControlOpacityBehavior, TerminalControlTarget,
        TerminalControlVariants, TerminalControlWidget, TerminalControlsTitle,
    },
    terminal_keybar::TerminalKeybarId,
};
use sqlx::Acquire as _;
use tokio::runtime::Runtime;

const ACTION_COUNT_SMALL: i64 = 32;

#[allow(
    clippy::expect_used,
    reason = "a failed production operation must abort the measurement"
)]
fn bench_operation<P, O>(
    c: &mut Criterion,
    name: &str,
    runtime: &Runtime,
    mut fixture: Fixture,
    mut prepare: impl AsyncFnMut(&mut Fixture) -> Result<P>,
    mut operation: impl AsyncFnMut(P, &mut Fixture) -> Result<O>,
    validate: impl Fn(&O),
) -> Result<()> {
    runtime.block_on(measure_iterations(
        &mut fixture,
        1,
        &mut prepare,
        &mut operation,
        &validate,
    ))?;
    c.bench_function(name, |b| {
        b.iter_custom(|iterations| {
            runtime
                .block_on(measure_iterations(
                    &mut fixture,
                    iterations,
                    &mut prepare,
                    &mut operation,
                    &validate,
                ))
                .expect("SQLite application benchmark failed")
        });
    });
    runtime.block_on(fixture.finish())
}

async fn measure_iterations<P, O>(
    fixture: &mut Fixture,
    iterations: u64,
    prepare: &mut impl AsyncFnMut(&mut Fixture) -> Result<P>,
    operation: &mut impl AsyncFnMut(P, &mut Fixture) -> Result<O>,
    validate: &impl Fn(&O),
) -> Result<Duration> {
    let mut elapsed = Duration::ZERO;
    let mut last = None;
    for _ in 0..iterations {
        let request = prepare(fixture).await?;
        let started = Instant::now();
        let output = operation(request, fixture).await?;
        elapsed += started.elapsed();
        last = Some(black_box(output));
    }
    if let Some(output) = last {
        validate(&output);
    }
    Ok(elapsed)
}

fn bench_settings(c: &mut Criterion, runtime: &Runtime) -> Result<()> {
    let profile_id = ProfileId::try_new(1)?;
    let fixture = || runtime.block_on(Fixture::new(8, ACTION_COUNT_SMALL));

    let mut theme = FileIconTheme::CatppuccinLatte;
    bench_operation(
        c,
        "sqlite/settings/icon-theme",
        runtime,
        fixture()?,
        async |_| {
            theme = if theme == FileIconTheme::Material {
                FileIconTheme::CatppuccinLatte
            } else {
                FileIconTheme::Material
            };
            Ok(SetFileIconTheme {
                file_icon_theme: theme,
            })
        },
        async |request, fixture| {
            let expected = request.file_icon_theme;
            Ok((
                set_file_icon_theme::execute(request, &mut fixture.connection).await?,
                expected,
            ))
        },
        |(settings, expected)| {
            assert_eq!(settings.file_icon_theme(), *expected);
            assert!(!settings.autostart_enabled());
        },
    )?;
    let mut lifecycle = TerminalShellLifecycle::Shell;
    bench_operation(
        c,
        "sqlite/settings/shell-lifecycle",
        runtime,
        fixture()?,
        async |_| {
            lifecycle = if lifecycle == TerminalShellLifecycle::Shell {
                TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Tmux)
            } else {
                TerminalShellLifecycle::Shell
            };
            Ok(SetTerminalShellLifecycle {
                terminal_shell_lifecycle: lifecycle,
            })
        },
        async |request, fixture| {
            let expected = request.terminal_shell_lifecycle;
            Ok((
                set_terminal_shell_lifecycle::execute(request, &mut fixture.connection).await?,
                expected,
            ))
        },
        |(settings, expected)| {
            assert_eq!(settings.terminal_shell_lifecycle(), *expected);
            assert!(!settings.autostart_enabled());
        },
    )?;
    bench_operation(
        c,
        "sqlite/profiles/ensure-active",
        runtime,
        fixture()?,
        async |_| Ok(EnsureActiveProfile),
        async |request, fixture| {
            ensure_active_profile::execute(request, &mut fixture.connection).await
        },
        |selected| assert_eq!(*selected, profile_id),
    )?;
    Ok(())
}

fn bench_connections_push(c: &mut Criterion, runtime: &Runtime) -> Result<()> {
    let fixture = || runtime.block_on(Fixture::new(8, ACTION_COUNT_SMALL));
    bench_operation(
        c,
        "sqlite/connections/lan-existing",
        runtime,
        fixture()?,
        async |_| Ok(()),
        async |(), fixture| Ok(get_lan_configuration::execute(&fixture.pool).await?),
        |configuration| assert!(!configuration.enabled),
    )?;
    bench_operation(
        c,
        "sqlite/connections/lan-missing",
        runtime,
        fixture()?,
        async |fixture| {
            sqlx::query("DELETE FROM lan_configuration")
                .execute(&fixture.pool)
                .await?;
            Ok(())
        },
        async |(), fixture| Ok(get_lan_configuration::execute(&fixture.pool).await?),
        |configuration| assert!(!configuration.enabled),
    )?;
    let gateway = WebPushGateway::new(None)?;
    bench_operation(
        c,
        "sqlite/push/vapid-existing",
        runtime,
        fixture()?,
        async |_| Ok(EnsurePushVapidKey),
        async |request, fixture| {
            Ok(ensure_push_vapid_key::execute(request, &mut fixture.connection, &gateway).await?)
        },
        |key| assert_eq!(key.public_key()[0], 4),
    )?;
    let indexed_session = SessionName::try_new("project-00-7".to_owned())?;
    for subscribed in [false, true] {
        let mut fixture = fixture()?;
        if !subscribed {
            runtime.block_on(
                sqlx::query("DELETE FROM push_subscription").execute(&mut *fixture.connection),
            )?;
        }
        bench_operation(
            c,
            if subscribed {
                "sqlite/push/targets-subscribed"
            } else {
                "sqlite/push/targets-unsubscribed"
            },
            runtime,
            fixture,
            async |_| Ok(ListPushTargets),
            async |request, fixture| {
                Ok(list_push_targets::execute(request, &mut fixture.connection).await?)
            },
            |targets| {
                assert_eq!(targets.is_empty(), !subscribed);
                assert_eq!(
                    targets.project_for_session(&indexed_session).is_some(),
                    subscribed
                );
            },
        )?;
    }
    Ok(())
}

fn bench_action_reads(c: &mut Criterion, runtime: &Runtime) -> Result<()> {
    let fixture = || runtime.block_on(Fixture::new(8, ACTION_COUNT_SMALL));
    let keybar_id = TerminalKeybarId::try_new(1)?;
    for count in [ACTION_COUNT_SMALL, 256] {
        bench_operation(
            c,
            &format!("sqlite/actions/catalog-{count}"),
            runtime,
            runtime.block_on(Fixture::new(8, count))?,
            async |_| Ok(GetTerminalActions),
            async |request, fixture| {
                Ok(get_terminal_actions::execute(request, &mut fixture.connection).await?)
            },
            |actions| assert_eq!(i64::try_from(actions.len()).ok(), Some(count)),
        )?;
    }
    for empty in [false, true] {
        let mut fixture = fixture()?;
        if empty {
            runtime.block_on(
                sqlx::query("DELETE FROM terminal_keybar_action").execute(&mut *fixture.connection),
            )?;
        }
        bench_operation(
            c,
            if empty {
                "sqlite/keybar/read-empty"
            } else {
                "sqlite/keybar/read-12"
            },
            runtime,
            fixture,
            async |_| {
                Ok(GetTerminalKeybar {
                    terminal_keybar_id: keybar_id,
                })
            },
            async |request, fixture| {
                Ok(get_terminal_keybar::execute(request, &mut fixture.connection).await?)
            },
            |keybar| assert_eq!(keybar.placements().len(), if empty { 0 } else { 12 }),
        )?;
    }
    Ok(())
}

fn bench_workspace_reads(c: &mut Criterion, runtime: &Runtime) -> Result<()> {
    let fixture = || runtime.block_on(Fixture::new(8, ACTION_COUNT_SMALL));
    let profile_id = ProfileId::try_new(1)?;
    let menu_id = CmdPaletteMenuId::try_new(1)?;
    bench_operation(
        c,
        "sqlite/menus/read-default",
        runtime,
        fixture()?,
        async |_| {
            Ok(GetCmdPaletteMenuGraph {
                root_cmd_palette_menu_id: menu_id,
            })
        },
        async |request, fixture| {
            Ok(get_cmd_palette_menu_graph::execute(request, &mut fixture.connection).await?)
        },
        |graph| assert_eq!(graph.root_menu_id(), menu_id),
    )?;
    for empty in [false, true] {
        let id = if empty {
            ProfileId::try_new(9)?
        } else {
            profile_id
        };
        bench_operation(
            c,
            if empty {
                "sqlite/tabs/read-empty"
            } else {
                "sqlite/tabs/read-16"
            },
            runtime,
            fixture()?,
            async |_| Ok(GetProfileTerminalTabs { profile_id: id }),
            async |request, fixture| {
                Ok(get_profile_terminal_tabs::execute(
                    request,
                    &mut fixture.connection,
                    &mimux_models::MachineName::try_new("tower".to_owned())?,
                )
                .await?)
            },
            |tabs| assert_eq!(tabs.tabs().len(), if empty { 0 } else { 16 }),
        )?;
    }
    Ok(())
}

fn bench_keybar_writes(c: &mut Criterion, runtime: &Runtime) -> Result<()> {
    let keybar_id = TerminalKeybarId::try_new(1)?;
    for count in [0, 12] {
        let configuration = TerminalKeybarConfiguration::try_new(
            (1..=count)
                .map(TerminalActionId::try_new)
                .collect::<Result<_, _>>()?,
        )?;
        bench_operation(
            c,
            &format!("sqlite/keybar/replace-{count}-catalog-256"),
            runtime,
            runtime.block_on(Fixture::new(8, 256))?,
            async |_| {
                Ok(ReplaceTerminalKeybar {
                    terminal_keybar_id: keybar_id,
                    configuration: configuration.clone(),
                    title: None,
                })
            },
            async |request, fixture| {
                Ok(replace_terminal_keybar::execute(request, &mut fixture.connection).await?)
            },
            |()| {},
        )?;
    }
    Ok(())
}

fn bench_control_writes(c: &mut Criterion, runtime: &Runtime) -> Result<()> {
    let fixture = || runtime.block_on(Fixture::new(8, ACTION_COUNT_SMALL));
    let title = TerminalControlsTitle::try_new("Benchmark".to_owned())?;
    let variants = TerminalControlVariants::default();
    bench_operation(
        c,
        "sqlite/controls/create-8-placements",
        runtime,
        fixture()?,
        async |fixture| {
            sqlx::query("DELETE FROM terminal_controls WHERE terminal_controls_id > 1")
                .execute(&mut *fixture.connection)
                .await?;
            Ok(CreateTerminalControls {
                title: title.clone(),
                variants: variants.clone(),
            })
        },
        async |request, fixture| {
            Ok(create_terminal_controls::execute(request, &mut fixture.connection).await?)
        },
        |id| assert!(*id.as_ref() > 1),
    )?;
    let mut revision = 1;
    bench_operation(
        c,
        "sqlite/controls/appearance",
        runtime,
        fixture()?,
        async |_| {
            let expected_revision = TerminalControlAppearanceRevision::try_new(revision)?;
            let opacity_behavior = if revision % 2 == 1 {
                TerminalControlOpacityBehavior::Opaque
            } else {
                TerminalControlOpacityBehavior::Translucent
            };
            revision += 1;
            Ok(UpdateTerminalControlAppearance {
                target: TerminalControlTarget::Widget(TerminalControlWidget::KeyboardJoystick),
                expected_revision,
                opacity_behavior,
            })
        },
        async |request, fixture| {
            Ok(
                update_terminal_control_appearance::execute(request, &mut fixture.connection)
                    .await?,
            )
        },
        |()| {},
    )?;
    Ok(())
}

fn bench_profile_deletes(c: &mut Criterion, runtime: &Runtime) -> Result<()> {
    let fixture = || runtime.block_on(Fixture::new(8, ACTION_COUNT_SMALL));
    let profile_id = ProfileId::try_new(1)?;
    let deleted_profile = ProfileId::try_new(9)?;
    bench_operation(
        c,
        "sqlite/profiles/delete-empty",
        runtime,
        fixture()?,
        async |fixture| {
            sqlx::query("INSERT INTO profile (profile_id, name, position) VALUES (9, 'Profile 09', 8) ON CONFLICT(profile_id) DO NOTHING").execute(&mut *fixture.connection).await?;
            Ok(DeleteProfile {
                profile_id: deleted_profile,
            })
        },
        async |request, fixture| {
            Ok(delete_profile::execute(request, &mut fixture.connection).await?)
        },
        |()| {},
    )?;
    let deleted_project = ProjectId::try_new("AA".to_owned())?;
    bench_operation(
        c,
        "sqlite/profiles/delete-first-membership-30",
        runtime,
        fixture()?,
        async |fixture| {
            let mut transaction = fixture.connection.begin().await?;
            sqlx::query("DELETE FROM profile_project WHERE profile_id = 1")
                .execute(&mut *transaction)
                .await?;
            sqlx::query("INSERT INTO profile_project (profile_id, project_id, position) SELECT 1, project_id, ROW_NUMBER() OVER (ORDER BY project_id) - 1 FROM project").execute(&mut *transaction).await?;
            transaction.commit().await?;
            Ok(DeleteProfileProject {
                profile_id,
                project_id: deleted_project.clone(),
            })
        },
        async |request, fixture| {
            Ok(delete_profile_project::execute(request, &mut fixture.connection).await?)
        },
        |()| {},
    )?;
    Ok(())
}

fn bench_project_resume(c: &mut Criterion, runtime: &Runtime) -> Result<()> {
    let resumed_project = ProjectId::try_new("ZZ".to_owned())?;
    for profiles in [1, 8, 32] {
        bench_operation(
            c,
            &format!("sqlite/projects/resume-{profiles}-profiles"),
            runtime,
            runtime.block_on(Fixture::new(profiles, ACTION_COUNT_SMALL))?,
            async |fixture| {
                pause_project::execute(
                    PauseProject {
                        selection: ProjectSelection::Id(resumed_project.clone()),
                    },
                    &fixture.db,
                )
                .await?;
                Ok(ResumeProject {
                    selection: ProjectSelection::Id(resumed_project.clone()),
                })
            },
            async |request, fixture| Ok(resume_project::execute(request, &fixture.db).await?),
            |outcomes| assert_eq!(outcomes.len(), 1),
        )?;
    }
    Ok(())
}

fn bench_quick_read_policy(c: &mut Criterion, runtime: &Runtime) -> Result<()> {
    use mimux_application::terminal::quick_read::get_terminal_quick_read_policy::{
        self, GetTerminalQuickReadPolicy,
    };
    let session_name = mimux_models::SessionName::try_new("project-28-2".to_owned())?;
    bench_operation(
        c,
        "sqlite/quick-read/cached-policy-30-projects",
        runtime,
        runtime.block_on(Fixture::new(8, ACTION_COUNT_SMALL))?,
        async |_| {
            Ok(GetTerminalQuickReadPolicy {
                session_name: session_name.clone(),
            })
        },
        async |query, fixture| get_terminal_quick_read_policy::execute(query, &fixture.db).await,
        |policy| assert!(policy.allows(std::path::Path::new("note.txt"))),
    )
}

fn main() -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let _runtime_context = runtime.enter();
    let mut criterion = Criterion::default()
        .sample_size(50)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3))
        .configure_from_args();
    bench_settings(&mut criterion, &runtime)?;
    bench_connections_push(&mut criterion, &runtime)?;
    bench_action_reads(&mut criterion, &runtime)?;
    bench_workspace_reads(&mut criterion, &runtime)?;
    bench_keybar_writes(&mut criterion, &runtime)?;
    bench_control_writes(&mut criterion, &runtime)?;
    bench_profile_deletes(&mut criterion, &runtime)?;
    bench_project_resume(&mut criterion, &runtime)?;
    bench_quick_read_policy(&mut criterion, &runtime)?;
    criterion.final_summary();
    Ok(())
}
