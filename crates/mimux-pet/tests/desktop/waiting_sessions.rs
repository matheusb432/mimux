//! Waiting and completed sessions: the hover card, done badges, and the clicks that open them
//! in mimux-gui.

use std::{
    fs, thread,
    time::{Duration, SystemTime},
};

use anyhow::Context;
use mimux_models::agents::{
    AgentCacheTtl, AgentContextTokens, AgentEvent, AgentPromptCache, AgentStatusLine, AgentTime,
};
use x11rb::protocol::xproto::{ConnectionExt as _, Window};

use super::{
    Desktop, GUI_STAND_IN_NAME, MENU_ROW_HEIGHT_PX, MENU_TEXT_PIXEL, ask, finish_turn,
    gui_launches::assert_announced, settle, wait_for,
};

/// The muted color a session row's project is written in, blue first.
const MUTED_TEXT_PIXEL: [u8; 3] = [0x94, 0x9d, 0xb2];
/// The card's first row at 100%, below the block's lit edge and its one-line heading.
const CARD_FIRST_ROW_TOP_PX: u16 = 41;
const CARD_TITLE: &[u8] = b"Clawd waiting sessions";
const DONE_BADGE_PIXEL: [u8; 4] = [0xa1, 0xe3, 0xa6, 255];

impl Desktop {
    fn has_done_badge(&self, pet: Window) -> anyhow::Result<bool> {
        Ok(self
            .pixels(pet)?
            .as_chunks::<4>()
            .0
            .contains(&DONE_BADGE_PIXEL))
    }

    /// The card of waiting sessions, once it shows its text.
    fn card_ready(&self) -> anyhow::Result<Option<Window>> {
        let Some(card) = self.window(CARD_TITLE)? else {
            return Ok(None);
        };
        let Some(pixels) = self.viewable_pixels(card)? else {
            return Ok(None);
        };
        Ok(pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[..3] == MENU_TEXT_PIXEL)
            .then_some(card))
    }

    /// Whether the card's `row` holds a pixel of `color`.
    fn card_row_shows(&self, card: Window, row: u16, color: [u8; 3]) -> anyhow::Result<bool> {
        let width = usize::from(self.conn.get_geometry(card)?.reply()?.width);
        let top = usize::from(CARD_FIRST_ROW_TOP_PX + row * MENU_ROW_HEIGHT_PX);
        let rows = top..top + usize::from(MENU_ROW_HEIGHT_PX);
        Ok(self
            .pixels(card)?
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .any(|(index, pixel)| rows.contains(&(index / width)) && pixel[..3] == color))
    }

    /// Where the pointer rests on the card's `row`.
    fn card_row_point(&self, card: Window, row: u16) -> anyhow::Result<(i32, i32)> {
        let geometry = self.conn.get_geometry(card)?.reply()?;
        Ok((
            i32::from(geometry.x) + 30,
            i32::from(geometry.y)
                + i32::from(CARD_FIRST_ROW_TOP_PX + row * MENU_ROW_HEIGHT_PX)
                + i32::from(MENU_ROW_HEIGHT_PX / 2),
        ))
    }
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn resting_on_clawd_while_sessions_wait_shows_the_card_and_a_row_opens_its_session_in_mimux_gui()
-> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    desktop.mimux.create_project("GH", "Greenhouse", "alpha")?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let plain_height = desktop.menu_height(pet)?;
    ask(&desktop, "alpha")?;
    ask(&desktop, "beta")?;
    desktop.wait_for_session_rows(pet, plain_height, 2)?;
    desktop.watch_startup_messages()?;

    // Closing the menu over Clawd holds the card back until the pointer leaves him.
    desktop.input(&["mousemove", "0", "0"])?;
    desktop.point_at_pet(pet)?;
    let card = wait_for("resting on Clawd shows the card", || desktop.card_ready())?;
    wait_for("the card names the project that owns alpha", || {
        Ok(desktop
            .card_row_shows(card, 0, MUTED_TEXT_PIXEL)?
            .then_some(()))
    })?;
    assert!(
        !desktop.card_row_shows(card, 1, MUTED_TEXT_PIXEL)?,
        "beta, outside every project, shows only its name"
    );
    let (x, y) = desktop.card_row_point(card, 1)?;
    desktop.input(&["mousemove", &x.to_string(), &y.to_string()])?;
    thread::sleep(Duration::from_millis(500));
    assert!(
        desktop.is_visible(card)?,
        "the card stays while the pointer is over it"
    );
    desktop.input(&["click", "1"])?;

    let launch = desktop.gui_launch(1)?;
    assert_eq!(launch.arguments, desktop.gui_open_arguments("beta"));
    wait_for("clicking a row closes the card", || {
        Ok(desktop.window(CARD_TITLE)?.is_none().then_some(()))
    })?;
    assert_announced(&launch, &desktop.startup_messages()?);

    desktop.point_at_pet(pet)?;
    wait_for("the card shows again", || desktop.card_ready())?;
    desktop.input(&["mousemove", "0", "0"])?;
    wait_for("leaving Clawd and the card closes it", || {
        Ok(desktop.window(CARD_TITLE)?.is_none().then_some(()))
    })?;
    assert_eq!(desktop.gui_launches()?.len(), 1, "leaving opens nothing");
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn a_click_opens_the_only_waiting_session_in_mimux_gui_and_the_menu_opens_any_waiting_one()
-> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let plain_height = desktop.menu_height(pet)?;
    ask(&desktop, "alpha")?;
    desktop.wait_for_session_rows(pet, plain_height, 1)?;
    desktop.watch_startup_messages()?;

    desktop.hold_next_gui_launch()?;
    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    let clicked = desktop.gui_launch(1)?;
    assert_eq!(clicked.arguments, desktop.gui_open_arguments("alpha"));
    assert_announced(&clicked, &desktop.startup_messages()?);
    let (process_group, session) = process_group_and_session(clicked.process_id)?;
    assert_eq!(
        process_group, clicked.process_id,
        "mimux-gui runs in a process group of its own"
    );

    ask(&desktop, "orchard")?;
    desktop.wait_for_session_rows(pet, plain_height, 2)?;
    desktop.open_menu(pet)?;
    desktop.input(&["key", "Home", "Down"])?;
    desktop.menu_key("Return")?;
    let chosen = desktop.gui_launch(2)?;
    assert_eq!(chosen.arguments, desktop.gui_open_arguments("orchard"));
    assert_announced(&chosen, &desktop.startup_messages()?);
    assert_ne!(chosen.startup_id, clicked.startup_id);

    settle(&desktop, "alpha")?;
    settle(&desktop, "orchard")?;
    wait_for("the menu drops the sessions once nothing waits", || {
        Ok((desktop.menu_height(pet)? == plain_height).then_some(()))
    })?;
    desktop.quit_through_the_menu(pet)?;
    assert_eq!(
        process_group_and_session(clicked.process_id)?,
        (clicked.process_id, session),
        "the launch that became mimux-gui's window outlives Clawd"
    );
    desktop.release_gui_launch(&clicked)
}

/// The process group and session `/proc` shows for a running process.
fn process_group_and_session(process_id: u32) -> anyhow::Result<(u32, u32)> {
    let stat = fs::read_to_string(format!("/proc/{process_id}/stat"))?;
    let after_name = stat
        .rsplit_once(')')
        .context("a process stat names its command")?
        .1;
    let mut fields = after_name.split_whitespace().skip(2);
    let mut field = || -> anyhow::Result<u32> {
        Ok(fields
            .next()
            .context("a process stat lists its group")?
            .parse()?)
    };
    Ok((field()?, field()?))
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn clicks_open_the_gui_without_moving_the_pet_or_widget_and_drags_open_nothing()
-> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let widget = wait_for("usage appears", || desktop.window(b"Clawd usage"))?;
    desktop.watch_startup_messages()?;
    let before = desktop.settled_pet(pet)?;
    desktop.point_at_pet(pet)?;
    desktop.input(&[
        "mousedown",
        "1",
        "mousemove_relative",
        "--",
        "2",
        "1",
        "mouseup",
        "1",
    ])?;
    let launch = desktop.gui_launch(1)?;
    assert_eq!(launch.arguments, format!("--port {}", desktop.mimux.port()));
    assert_announced(&launch, &desktop.startup_messages()?);
    desktop.assert_bounds(pet, &before)?;
    desktop.point_at_widget(widget)?;
    desktop.drag_by(-100, -80)?;
    desktop.settled_line(widget)?;
    assert_eq!(desktop.gui_launches()?.len(), 1);
    desktop.point_at_widget(widget)?;
    desktop.input(&["click", "1"])?;
    let launch = desktop.gui_launch(2)?;
    assert_eq!(launch.arguments, format!("--port {}", desktop.mimux.port()));
    assert_announced(&launch, &desktop.startup_messages()?);
    Ok(())
}

/// Leaves `orchard`'s agent done with an hour-long prompt cache of 150k tokens that goes cold in
/// `minutes_left` minutes.
fn idle_with_cache(desktop: &Desktop, minutes_left: u64) -> anyhow::Result<()> {
    let expires_at = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?
        + Duration::from_secs(minutes_left * 60);
    desktop
        .mimux
        .report("orchard", AgentEvent::PromptSubmitted)?;
    desktop.mimux.report(
        "orchard",
        AgentEvent::TurnStopped {
            background_subagents: None,
            message: None,
        },
    )?;
    desktop.mimux.report(
        "orchard",
        AgentEvent::StatusMeasured(AgentStatusLine {
            context_tokens: Some(AgentContextTokens::new(150_000)),
            prompt_cache: Some(AgentPromptCache {
                ttl: AgentCacheTtl::OneHour,
                expires_at: AgentTime::from_unix_micros(i64::try_from(expires_at.as_micros())?),
            }),
            ..AgentStatusLine::default()
        }),
    )
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn a_session_done_while_clawd_watches_badges_him_until_a_click_opens_it_in_mimux_gui()
-> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    let plain_height = desktop.menu_height(pet)?;
    settle(&desktop, "orchard")?;
    thread::sleep(Duration::from_millis(500));
    assert!(
        !desktop.has_done_badge(pet)?,
        "a working session wears no badge"
    );
    desktop.watch_startup_messages()?;

    finish_turn(&desktop, "orchard")?;
    wait_for("the finished session badges Clawd", || {
        Ok(desktop.has_done_badge(pet)?.then_some(()))
    })?;

    ask(&desktop, "alpha")?;
    desktop.wait_for_session_rows(pet, plain_height, 1)?;
    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    let waiting = desktop.gui_launch(1)?;
    assert_eq!(waiting.arguments, desktop.gui_open_arguments("alpha"));
    settle(&desktop, "alpha")?;
    wait_for("nothing waits any more", || {
        Ok((desktop.menu_height(pet)? == plain_height).then_some(()))
    })?;
    assert!(
        desktop.has_done_badge(pet)?,
        "opening a waiting session leaves the done one counted"
    );

    let stand_in = desktop.directory.path().join(GUI_STAND_IN_NAME);
    let stand_in_aside = stand_in.with_extension("aside");
    fs::rename(&stand_in, &stand_in_aside)?;
    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    thread::sleep(Duration::from_millis(500));
    assert!(
        desktop.has_done_badge(pet)?,
        "a launch that never began leaves the done session counted"
    );
    fs::rename(&stand_in_aside, &stand_in)?;

    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    let done = desktop.gui_launch(2)?;
    assert_eq!(done.arguments, desktop.gui_open_arguments("orchard"));
    assert_announced(&done, &desktop.startup_messages()?);
    wait_for("opening the done session clears the badge", || {
        Ok((!desktop.has_done_badge(pet)?).then_some(()))
    })?;
    desktop.quit_through_the_menu(pet)
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn clicks_open_completed_sessions_one_at_a_time_and_keep_the_others_badged() -> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    settle(&desktop, "orchard")?;
    settle(&desktop, "alpha")?;
    thread::sleep(Duration::from_millis(500));
    finish_turn(&desktop, "orchard")?;
    finish_turn(&desktop, "alpha")?;
    wait_for("completion badge", || {
        Ok(desktop.has_done_badge(pet)?.then_some(()))
    })?;
    thread::sleep(Duration::from_millis(500));
    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    assert_eq!(
        desktop.gui_launch(1)?.arguments,
        desktop.gui_open_arguments("alpha")
    );
    assert!(desktop.has_done_badge(pet)?);
    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    assert_eq!(
        desktop.gui_launch(2)?.arguments,
        desktop.gui_open_arguments("orchard")
    );
    wait_for("both sessions acknowledged", || {
        Ok((!desktop.has_done_badge(pet)?).then_some(()))
    })?;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn a_click_opens_the_done_session_and_then_its_cooling_cache_in_the_gui() -> anyhow::Result<()> {
    let desktop = Desktop::new()?;
    let pet = wait_for("pet appears", || desktop.window(b"Clawd"))?;
    settle(&desktop, "orchard")?;
    thread::sleep(Duration::from_millis(500));
    idle_with_cache(&desktop, 8)?;
    wait_for("the finished session badges Clawd", || {
        Ok(desktop.has_done_badge(pet)?.then_some(()))
    })?;

    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    let launch = desktop.gui_launch(1)?;
    assert_eq!(launch.arguments, desktop.gui_open_arguments("orchard"));
    wait_for("opening the done session clears the badge", || {
        Ok((!desktop.has_done_badge(pet)?).then_some(()))
    })?;
    desktop.point_at_pet(pet)?;
    desktop.input(&["click", "1"])?;
    assert_eq!(
        desktop.gui_launch(2)?.arguments,
        desktop.gui_open_arguments("orchard")
    );
    desktop.quit_through_the_menu(pet)
}
