#![cfg(all(target_os = "linux", feature = "ghostty"))]

use std::{env, fmt::Write as _, fs, path::Path, process::Stdio, time::Duration};

use anyhow::{Context as _, Result, ensure};
use mimux_infra::ghostty::control::GhosttyProxy;
use tokio::{
    io::{AsyncBufReadExt as _, BufReader},
    process::{Child, Command},
    time::{sleep, timeout},
};

const NAME: &str = "io.github.mimux.TabRegression";
const DEADLINE: Duration = Duration::from_secs(10);

#[tokio::test]
#[ignore = "requires a built renderer, Xvfb, and dbus-daemon; run just ghostty test BINARY"]
async fn tab_batches_validate_before_mutating_and_preserve_keys_on_replay() -> Result<()> {
    let mut desktop = Desktop::start().await?;
    let result = timeout(Duration::from_secs(30), async {
        exercise_batch_requests(&desktop).await?;
        ensure!(timeout(DEADLINE, desktop.renderer.wait()).await??.success());
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("native batch request regression timed out")
    .and_then(std::convert::identity);
    desktop.finish(result).await
}

async fn exercise_batch_requests(desktop: &Desktop) -> Result<()> {
    let renderer = GhosttyProxy::builder(&desktop.bus)
        .destination(NAME)?
        .build()
        .await?;
    let (_, initial) = renderer.list_tabs().await?;
    let arguments = vec!["/bin/cat".to_owned()];
    let keeper = renderer
        .create_tab("keeper", &arguments, "Keeper", true)
        .await?;
    for (id, _, _) in initial {
        ensure!(renderer.close_tab(id).await?);
    }
    let (_, before) = renderer.list_tabs().await?;
    let creation = (
        "replacement".to_owned(),
        arguments.clone(),
        "Replacement".to_owned(),
        false,
    );
    let invalid_requests = [
        vec![(String::new(), arguments.clone(), String::new(), false)],
        vec![("new".to_owned(), Vec::new(), String::new(), false)],
        vec![("new".to_owned(), arguments.clone(), "x".repeat(1025), false)],
        vec![(
            "new".to_owned(),
            vec!["x".repeat(65_537)],
            String::new(),
            false,
        )],
        vec![creation.clone(), creation.clone()],
        vec![creation.clone(); 65],
    ];
    for create in invalid_requests {
        ensure!(renderer.update_tabs(&[keeper], &create, &[]).await.is_err());
        ensure!(renderer.list_tabs().await?.1 == before);
    }
    ensure!(
        renderer
            .update_tabs(
                &[keeper],
                std::slice::from_ref(&creation),
                &["replacement".to_owned(), "replacement".to_owned()],
            )
            .await
            .is_err()
    );
    ensure!(renderer.list_tabs().await?.1 == before);
    renderer
        .update_tabs(
            &[keeper],
            std::slice::from_ref(&creation),
            &["replacement".to_owned()],
        )
        .await?;
    let (_, replaced) = renderer.list_tabs().await?;
    ensure!(replaced.len() == 1 && replaced[0].1 == "replacement");
    renderer
        .update_tabs(
            &[keeper],
            std::slice::from_ref(&creation),
            &["replacement".to_owned()],
        )
        .await?;
    ensure!(renderer.list_tabs().await?.1 == replaced);
    ensure!(
        renderer
            .create_tab("replacement", &arguments, "Ignored on replay", false)
            .await?
            == replaced[0].0
    );
    renderer.quit().await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires a built renderer, Xvfb, dbus-daemon, xdotool, and xwd; run just ghostty test BINARY"]
async fn departing_terminals_do_not_block_the_window_while_their_children_exit() -> Result<()> {
    let mut desktop = Desktop::start().await?;
    let result = timeout(Duration::from_secs(30), async {
        exercise_departing_terminals(&desktop).await?;
        ensure!(
            timeout(DEADLINE, desktop.renderer.wait()).await??.success(),
            "renderer failed while draining departing terminals"
        );
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("native terminal shutdown regression timed out")
    .and_then(std::convert::identity);
    desktop.finish(result).await
}

async fn exercise_departing_terminals(desktop: &Desktop) -> Result<()> {
    let renderer = GhosttyProxy::builder(&desktop.bus)
        .destination(NAME)?
        .build()
        .await?;
    let (_, initial) = renderer.list_tabs().await?;
    let (keeper, color) = create_colored_tab(&renderer, 1).await?;
    ensure!(renderer.focus_tab(keeper).await?);
    desktop.wait_for_shader(color, color).await?;
    ensure!(renderer.close_tab(initial[0].0).await?);
    let ready = desktop.directory.path().join("child-ready");
    let ended = desktop.directory.path().join("child-ended");
    let child = renderer
        .create_tab(
            "departing",
            &[
                "/bin/sh".to_owned(),
                "-c".to_owned(),
                "trap 'trap \"\" HUP; sleep 3; printf done >\"$2\"; exit' HUP; \
                 printf '\\033[48;2;32;64;112m\\033[2J\\033_Ga=T,f=24,s=1,v=1,q=2;AAAA\\033\\\\'; \
                 printf ready >\"$1\"; while :; do sleep .05; done"
                    .to_owned(),
                "shutdown-probe".to_owned(),
                ready.display().to_string(),
                ended.display().to_string(),
            ],
            "Departing",
            true,
        )
        .await?;
    timeout(DEADLINE, async {
        while !ready.exists() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .context("terminal child did not start")?;
    desktop
        .wait_for_shader([32, 64, 112], [32, 64, 112])
        .await?;
    timeout(Duration::from_millis(500), async {
        renderer.update_tabs(&[child], &[], &[]).await?;
        let (_, tabs) = renderer.list_tabs().await?;
        ensure!(tabs.len() == 1 && tabs[0].0 == keeper);
        ensure!(renderer.focus_tab(keeper).await?);
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("departing terminal blocked the GTK event loop")??;
    ensure!(!ended.exists(), "the child must still be shutting down");
    let (replacement, identity) = create_colored_tab(&renderer, 0).await?;
    ensure!(renderer.focus_tab(replacement).await?);
    timeout(
        Duration::from_secs(1),
        desktop.wait_for_shader(identity, identity),
    )
    .await
    .context("a replacement terminal did not render while the old child exited")??;
    ensure!(!ended.exists(), "replacement waited for the old child");
    timeout(Duration::from_millis(500), renderer.reload())
        .await
        .context("appearance reload waited for a departing terminal")??;
    timeout(DEADLINE, async {
        while !ended.exists() {
            timeout(Duration::from_millis(500), renderer.list_tabs())
                .await
                .context("window froze during delayed terminal cleanup")??;
            sleep(Duration::from_millis(20)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("departing terminal did not finish")??;
    timeout(Duration::from_secs(1), async {
        ensure!(renderer.focus_tab(keeper).await?);
        desktop.wait_for_shader(color, color).await?;
        let (_, tabs) = renderer.list_tabs().await?;
        ensure!(tabs.len() == 2 && tabs.iter().all(|tab| tab.0 != child));
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("window stopped responding after the terminal child exited")??;
    renderer.quit().await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires a built renderer, Xvfb, dbus-daemon, and xdotool; run just ghostty test BINARY"]
async fn tabs_survive_reorder_and_immediate_close_under_the_pointer() -> Result<()> {
    let mut desktop = Desktop::start().await?;
    let result = timeout(Duration::from_secs(120), async {
        exercise_tabs(&desktop).await?;
        ensure!(
            timeout(DEADLINE, desktop.renderer.wait()).await??.success(),
            "renderer failed while quitting"
        );
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("native tab regression timed out")
    .and_then(std::convert::identity);
    desktop.finish(result).await
}

async fn exercise_tabs(desktop: &Desktop) -> Result<()> {
    let renderer = GhosttyProxy::builder(&desktop.bus)
        .destination(NAME)?
        .build()
        .await?;
    let (_, initial) = renderer.list_tabs().await?;
    let mut current = initial[0].0;
    let arguments = vec!["/bin/cat".to_owned()];
    for cycle in 0..40 {
        let mut created = Vec::new();
        for index in 0..6 {
            let key = format!("session-{cycle}-{index}");
            let id = renderer
                .create_tab(&key, &arguments, &key, index == 0)
                .await?;
            created.push((id, key));
        }
        desktop.pointer_over_tabs().await?;
        let (_, inventory) = renderer.list_tabs().await?;
        let position = inventory
            .iter()
            .position(|tab| tab.0 == current)
            .context("previous tab disappeared")?;
        let neighbor = inventory[position + 1].0;
        // Closing the predecessor while its neighbor animates used a freed
        // libadwaita list link. Keeping the pointer over the bar is essential.
        ensure!(renderer.move_tab(neighbor, 6).await?);
        ensure!(renderer.close_tab(current).await?);

        for (id, _) in &created {
            ensure!(renderer.focus_tab(*id).await?);
        }
        let order: Vec<_> = created.iter().rev().map(|(_, key)| key.clone()).collect();
        renderer.update_tabs(&[], &[], &order).await?;
        renderer.update_tabs(&[], &[], &order).await?;
        let (_, reordered) = renderer.list_tabs().await?;
        ensure!(reordered.iter().map(|tab| &tab.1).eq(&order));
        for (id, _) in &created[..5] {
            ensure!(renderer.close_tab(*id).await?);
        }
        current = created[5].0;
        let (_, remaining) = renderer.list_tabs().await?;
        ensure!(remaining.len() == 1 && remaining[0].0 == current);
    }
    renderer.quit().await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires a built renderer, Xvfb, dbus-daemon, xdotool, and xwd; run just ghostty test BINARY"]
async fn shader_changes_reach_visible_hidden_unopened_and_new_tabs() -> Result<()> {
    let mut desktop = Desktop::start().await?;
    let result = timeout(Duration::from_secs(120), async {
        exercise_shader_changes(&desktop).await?;
        ensure!(timeout(DEADLINE, desktop.renderer.wait()).await??.success());
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("native shader regression timed out")
    .and_then(std::convert::identity);
    desktop.finish(result).await
}

async fn exercise_shader_changes(desktop: &Desktop) -> Result<()> {
    let renderer = GhosttyProxy::builder(&desktop.bus)
        .destination(NAME)?
        .build()
        .await?;
    let configuration = desktop.directory.path().join("ghostty.conf");
    let base = fs::read_to_string(&configuration)?;
    for (name, color) in [("red", "1,0,0"), ("green", "0,1,0"), ("blue", "0,0,1")] {
        fs::write(
            desktop.directory.path().join(format!("{name}.glsl")),
            format!(
                "void mainImage(out vec4 color, in vec2 coord) {{\n\
                 color = coord.x < iResolution.x / 2.0\n\
                 ? texture(iChannel0, coord / iResolution.xy) : vec4({color},1);\n}}\n"
            ),
        )?;
    }
    let mut tabs = Vec::new();
    for (stack, color) in [
        (vec!["red"], Some([255, 0, 0])),
        (vec!["green"], Some([0, 255, 0])),
        (vec!["blue"], Some([0, 0, 255])),
        (vec![], None),
        (vec!["green", "red"], Some([255, 0, 0])),
        (vec!["red", "green"], Some([0, 255, 0])),
    ] {
        let selected = tabs.last().copied();
        // This tab must remain unopened until after the configuration changes.
        tabs.push(create_colored_tab(&renderer, tabs.len()).await?);
        let mut contents = format!("{base}custom-shader-animation = false\ncustom-shader =\n");
        for shader in &stack {
            writeln!(
                contents,
                "custom-shader = {}",
                desktop
                    .directory
                    .path()
                    .join(format!("{shader}.glsl"))
                    .display()
            )?;
        }
        fs::write(&configuration, contents)?;
        renderer.reload().await?;
        if let Some((_, identity)) = selected {
            desktop
                .wait_for_shader(identity, color.unwrap_or(identity))
                .await
                .with_context(|| format!("selected tab after choosing shader stack {stack:?}"))?;
        }
        for (id, identity) in &tabs {
            ensure!(renderer.focus_tab(*id).await?);
            desktop
                .wait_for_shader(*identity, color.unwrap_or(*identity))
                .await
                .with_context(|| format!("tab {id} after selecting shader stack {stack:?}"))?;
        }
        let (id, identity) = create_colored_tab(&renderer, tabs.len()).await?;
        ensure!(renderer.focus_tab(id).await?);
        desktop
            .wait_for_shader(identity, color.unwrap_or(identity))
            .await?;
        tabs.push((id, identity));
    }
    renderer.quit().await?;
    Ok(())
}

async fn create_colored_tab(renderer: &GhosttyProxy<'_>, index: usize) -> Result<(u64, [u8; 3])> {
    let identity = [32, 64, u8::try_from(96 + index * 8)?];
    let key = format!("shader-{index}");
    let id = renderer
        .create_tab(
            &key,
            &[
                "/bin/sh".to_owned(),
                "-c".to_owned(),
                format!(
                    "printf '\\033[48;2;{};{};{}m\\033[2J'; exec /bin/cat",
                    identity[0], identity[1], identity[2]
                ),
            ],
            &key,
            false,
        )
        .await?;
    Ok((id, identity))
}

struct Desktop {
    renderer: Child,
    display: Child,
    daemon: Child,
    directory: tempfile::TempDir,
    display_name: String,
    bus: zbus::Connection,
}

impl Desktop {
    async fn start() -> Result<Self> {
        let binary = env::var_os("MIMUX_GHOSTTY_TEST_BINARY")
            .context("pass the renderer executable to just ghostty test BINARY")?;
        let binary = Path::new(&binary).canonicalize()?;
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        fs::write(
            root.join("bus.conf"),
            "<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen>\
             <policy context=\"default\"><allow send_destination=\"*\"/>\
             <allow receive_sender=\"*\"/><allow own=\"*\"/></policy></busconfig>",
        )?;
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", root.join("bus.conf").display()))
            .args(["--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .stderr(fs::File::create(root.join("bus.log"))?)
            .kill_on_drop(true)
            .spawn()?;
        let address = startup_line(&mut daemon).await?;
        let mut display = Command::new("Xvfb")
            .args([
                "-displayfd",
                "1",
                "-screen",
                "0",
                "1280x800x24",
                "-nolisten",
                "tcp",
                "-ac",
            ])
            .stdout(Stdio::piped())
            .stderr(fs::File::create(root.join("xvfb.log"))?)
            .kill_on_drop(true)
            .spawn()?;
        let display_name = format!(":{}", startup_line(&mut display).await?);
        let configuration = root.join("ghostty.conf");
        fs::write(
            &configuration,
            format!(
                "class = {NAME}\ngtk-single-instance = true\ncommand = direct:/bin/cat\n\
                 confirm-close-surface = false\nlinux-cgroup = never\n\
                 quit-after-last-window-closed = false\nshell-integration = none\n\
                 window-width = 90\nwindow-height = 28\ngtk-titlebar-style = native\n"
            ),
        )?;
        let mut command = Command::new(&binary);
        for variable in [
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_CACHE_HOME",
            "XDG_STATE_HOME",
            "XDG_RUNTIME_DIR",
        ] {
            let path = root.join(variable);
            fs::create_dir(&path)?;
            command.env(variable, path);
        }
        let mut renderer = command
            .arg("--config-default-files=false")
            .arg(format!("--config-file={}", configuration.display()))
            .env("DISPLAY", &display_name)
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env("GHOSTTY_CONTROL", "1")
            .env("GDK_BACKEND", "x11")
            .env("LIBGL_ALWAYS_SOFTWARE", "true")
            .env("GTK_A11Y", "none")
            .env("GIO_USE_VFS", "local")
            .env("SHELL", "/bin/sh")
            .env_remove("GHOSTTY_CONTROL_OWNER")
            .env_remove("GHOSTTY_RESOURCES_DIR")
            .env(
                "LD_LIBRARY_PATH",
                binary
                    .parent()
                    .and_then(Path::parent)
                    .context("renderer has no bundle directory")?
                    .join("lib"),
            )
            .current_dir(root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(fs::File::create(root.join("ghostty.log"))?)
            .kill_on_drop(true)
            .spawn()?;
        let bus = zbus::connection::Builder::address(address.as_str())?
            .method_timeout(DEADLINE)
            .build()
            .await?;
        timeout(DEADLINE, wait_for_renderer(&bus, &mut renderer)).await??;
        Ok(Self {
            renderer,
            display,
            daemon,
            directory,
            display_name,
            bus,
        })
    }

    async fn pointer_over_tabs(&self) -> Result<()> {
        let mut command = Command::new("xdotool");
        command
            .env("DISPLAY", &self.display_name)
            .args([
                "search",
                "--onlyvisible",
                "--class",
                NAME,
                "mousemove",
                "--window",
                "%1",
                "140",
                "62",
            ])
            .kill_on_drop(true);
        let output = timeout(DEADLINE, command.output()).await??;
        ensure!(
            output.status.success(),
            "moving pointer to native tabs: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }

    async fn wait_for_shader(&self, identity: [u8; 3], shader: [u8; 3]) -> Result<()> {
        let window = timeout(
            DEADLINE,
            Command::new("xdotool")
                .env("DISPLAY", &self.display_name)
                .args(["search", "--onlyvisible", "--class", NAME])
                .kill_on_drop(true)
                .output(),
        )
        .await??;
        ensure!(window.status.success(), "finding test renderer window");
        let window = String::from_utf8(window.stdout)?;
        let window = window
            .lines()
            .next()
            .context("test renderer window missing")?;
        let deadline = tokio::time::Instant::now() + DEADLINE;
        let mut observed = None;
        loop {
            let mut command = Command::new("xwd");
            command
                .env("DISPLAY", &self.display_name)
                .args(["-silent", "-id", window])
                .kill_on_drop(true);
            let output = tokio::time::timeout_at(deadline, command.output())
                .await
                .context("tab did not render the selected shader")??;
            ensure!(
                output.status.success(),
                "capturing test renderer: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let pixels = shader_pixels(&output.stdout)?;
            if observed != Some(pixels) {
                eprintln!("shader pixels: {pixels:?}; expected ({identity:?}, {shader:?})");
                observed = Some(pixels);
            }
            // The unshaded half identifies the tab, preventing a previous
            // tab's frame from satisfying the shader assertion after focus.
            if pixels == (identity, shader) {
                return Ok(());
            }
            ensure!(
                tokio::time::Instant::now() < deadline,
                "tab did not render the selected shader: got {pixels:?}, expected ({identity:?}, {shader:?})"
            );
            sleep(Duration::from_millis(50)).await;
        }
    }

    async fn stop(&mut self) -> Result<()> {
        self.display.start_kill()?;
        self.daemon.start_kill()?;
        if self.renderer.try_wait()?.is_none() {
            self.renderer.start_kill()?;
        }
        timeout(DEADLINE, self.renderer.wait()).await??;
        timeout(DEADLINE, self.display.wait()).await??;
        timeout(DEADLINE, self.daemon.wait()).await??;
        Ok(())
    }

    async fn finish(&mut self, result: Result<()>) -> Result<()> {
        if result.is_err()
            && let Ok(log) = fs::read_to_string(self.directory.path().join("ghostty.log"))
        {
            eprintln!("{log}");
        }
        let cleanup = self.stop().await;
        result.and(cleanup)
    }
}

fn shader_pixels(bytes: &[u8]) -> Result<([u8; 3], [u8; 3])> {
    ensure!(bytes.len() >= 100, "incomplete XWD header");
    let header: Vec<_> = bytes[..100]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_be_bytes(*word) as usize)
        .collect();
    ensure!(
        header[1] == 7
            && header[2] == 2
            && [24, 32].contains(&header[3])
            && header[6] == 0
            && header[7] <= 1
            && header[11] == 32
            && header[14..17] == [0x00ff_0000, 0xff00, 0xff],
        "unexpected Xvfb pixel format: {header:?}"
    );
    let start = header[0] + header[19] * 12;
    let row = start + header[5] / 2 * header[12];
    let pixel = |x: usize| -> Result<[u8; 3]> {
        let offset = row + x * 4;
        let value: [u8; 4] = bytes
            .get(offset..offset + 4)
            .context("incomplete XWD pixels")?
            .try_into()?;
        Ok(if header[7] == 0 {
            [value[2], value[1], value[0]]
        } else {
            [value[1], value[2], value[3]]
        })
    };
    Ok((pixel(header[4] / 4)?, pixel(header[4] * 3 / 4)?))
}

async fn startup_line(child: &mut Child) -> Result<String> {
    let stdout = child.stdout.take().context("missing startup pipe")?;
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    timeout(DEADLINE, reader.read_line(&mut line)).await??;
    ensure!(!line.trim().is_empty(), "missing process startup response");
    Ok(line.trim().to_owned())
}

async fn wait_for_renderer(bus: &zbus::Connection, renderer: &mut Child) -> Result<()> {
    let proxy = GhosttyProxy::builder(bus)
        .destination(NAME)?
        .build()
        .await?;
    loop {
        ensure!(
            renderer.try_wait()?.is_none(),
            "renderer exited during startup"
        );
        if let Ok((_, tabs)) = proxy.list_tabs().await
            && !tabs.is_empty()
        {
            return Ok(());
        }
        sleep(Duration::from_millis(50)).await;
    }
}
