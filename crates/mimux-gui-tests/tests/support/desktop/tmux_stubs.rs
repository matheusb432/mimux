//! Stub tmux executables: the sessions beside the stub and the pane scans, typed keys, and listing
//! failures layered over them.

use std::path::Path;

use crate::support::{ATTACHED_PROGRAM, write_executable};

/// Runs the sessions named in `sessions` beside itself, initially `alpha`, `beta`, and `gamma`;
/// creating and killing a session edit that list. Attaching runs [`ATTACHED_PROGRAM`], which
/// reports `ATTACHED <session>`. Records every invocation in `calls`, and `systemd-run` runs the
/// command it scopes directly.
pub fn session_tmux(directory: &Path) {
    std::fs::write(directory.join("sessions"), "alpha\nbeta\ngamma\n").unwrap();
    write_executable(
        directory,
        "tmux",
        &format!(
            r#"#!/bin/bash
directory="$(dirname "$0")"
printf '%s\n' "$*" >> "$directory/calls"
running() {{
  grep -qxF -- "$1" "$directory/sessions"
}}
case "$*" in
  'list-sessions -F #{{session_name}}:#{{session_attached}}') sed 's/$/:0/' "$directory/sessions" ;;
  'has-session -t ='*) running "${{3#=}}" ;;
  'refresh-client '*) exit 0 ;;
  'new-session -d -s '*) printf '%s\n' "$4" >> "$directory/sessions" ;;
  'kill-session -t ='*)
    running "${{3#=}}" || exit 1
    grep -vxF -- "${{3#=}}" "$directory/sessions" > "$directory/sessions.next"
    mv "$directory/sessions.next" "$directory/sessions" ;;
  '-N -u -T sync set-option -w -t ='*)
    for argument in "$@"; do target="$argument"; done
    running "${{target#=}}" || exit 1
    ATTACHED="ATTACHED ${{target#=}}"
    {ATTACHED_PROGRAM} ;;
  *) exit 64 ;;
esac
"#
        ),
    );
    write_executable(
        directory,
        "systemd-run",
        r#"#!/bin/bash
while [[ $# -gt 0 && $1 != -- ]]; do shift; done
shift
exec "$@"
"#,
    );
}

/// Puts a tmux in front of [`session_tmux`]'s stub that answers `arms`, arms of a bash `case`
/// over the command line that may read the stubs' folder as `$directory`, and passes every other
/// command on to the stub.
fn overlay_tmux(directory: &Path, arms: &str) {
    std::fs::rename(directory.join("tmux"), directory.join("tmux-sessions")).unwrap();
    write_executable(
        directory,
        "tmux",
        &format!(
            r#"#!/bin/bash
directory="$(dirname "$0")"
case "$*" in
{arms}
  *) exec "$directory/tmux-sessions" "$@" ;;
esac
"#
        ),
    );
}

/// Answers this machine's pane scans with what the bash command `listing` prints, through
/// [`overlay_tmux`].
pub fn panes_listing(directory: &Path, listing: &str) {
    overlay_tmux(
        directory,
        &format!("  '-N -u list-panes -a -F '*)\n    {listing} ;;"),
    );
}

/// Lists one pane per running session, each standing in the folder the stubs' `pane-folder` file
/// names, or in `/` without it, as this machine's pane listings report it.
pub fn pane_folders(directory: &Path) {
    overlay_tmux(
        directory,
        r#"  '-N -u list-panes -a -F #{pane_id}'*'#{pane_current_path}')
    folder="$(cat "$directory/pane-folder" 2>/dev/null || printf /)"
    pane=0
    while read -r name; do
      pane=$((pane + 1))
      printf '%%%s\t%s\t0\t0\t1\t%s\tbash\t/bin/bash\t\t%s\n' "$pane" "$name" "$$" "$folder"
    done < "$directory/sessions" ;;"#,
    );
}

/// Fails to list this machine's sessions while
/// [`Fixture::refuse_listing`](super::Fixture::refuse_listing) holds, through [`overlay_tmux`].
pub fn refusable_listing(directory: &Path) {
    overlay_tmux(
        directory,
        r#"  'list-sessions '*)
    if [ -e "$directory/refuse-listing" ]; then exit 2; fi
    exec "$directory/tmux-sessions" "$@" ;;"#,
    );
}

/// Lists one pane per running session, `alpha`'s running Claude Code and the others `zsh`, shows
/// a permission dialog on each pane's screen, and records typed keys in `calls`.
pub fn agent_panes(directory: &Path) {
    overlay_tmux(
        directory,
        r#"  '-N -u list-panes -a -F '*)
    pane=4
    while read -r name; do
      pane=$((pane + 1))
      command=zsh
      [ "$name" = alpha ] && command=claude
      printf '%%%s\t%s\t1\t%s\t\n' "$pane" "$name" "$command"
    done < "$directory/sessions" ;;
  '-u capture-pane -p -J -t '*) printf ' Bash command\n   just test\n Do you want to proceed?\n' ;;
  'send-keys '*) printf '%s\n' "$*" >> "$directory/calls" ;;"#,
    );
}

/// Lists one pane per running session from `%5`, `alpha`'s and `beta`'s running Claude Code
/// and the others `zsh`, to the agent registry's scans and to pane reads alike; each pane's
/// screen shows a pending Bash call, and typed keys go to `calls`.
pub fn two_agent_panes(directory: &Path) {
    overlay_tmux(
        directory,
        r#"  '-N -u list-panes -a -F #{pane_id}'*'#{pane_current_path}')
    pane=4
    while read -r name; do
      pane=$((pane + 1))
      printf '%%%s	%s	0	0	1	%s	claude	/bin/bash		/
' "$pane" "$name" "$$"
    done < "$directory/sessions" ;;
  '-N -u list-panes -a -F '*)
    pane=4
    while read -r name; do
      pane=$((pane + 1))
      command=zsh
      case "$name" in alpha|beta) command=claude ;; esac
      printf '%%%s	%s	1	%s	
' "$pane" "$name" "$command"
    done < "$directory/sessions" ;;
  '-u capture-pane -p -J -t '*) printf 'Bash(just test)
  Waiting for permission
' ;;
  'send-keys '*) printf '%s
' "$*" >> "$directory/calls" ;;"#,
    );
}

/// Lists one pane per running session, each waiting at bash with a prompt on its screen, and
/// records typed keys in `calls`. A session [`Fixture::set_busy`](super::Fixture::set_busy) names
/// runs `vim` instead.
pub fn shell_panes(directory: &Path) {
    panes_typing_with(directory, r#"printf '%s\n' "$*" >> "$directory/calls""#);
}

/// As [`shell_panes`], but refuses typed keys as tmux 3.7 does while its latest client is
/// read-only.
pub fn untypeable_panes(directory: &Path) {
    panes_typing_with(directory, "echo 'client is read-only' >&2; exit 1");
}

/// As [`shell_panes`], and answers the agent registry's pane scans too, where the pane of
/// session `ask-alpha`, `%`[`ASK_ALPHA_PANE`], runs `claude`, so an agent can report from it.
pub fn ask_agent_panes(directory: &Path) {
    overlay_tmux(
        directory,
        &format!(
            r#"{shell}
  '-N -u list-panes -a -F '*)
    pane=0
    while read -r name; do
      pane=$((pane + 1))
      if [ "$name" = ask-alpha ]; then printf '%%{ASK_ALPHA_PANE}\t%s\t1\tclaude\t\n' "$name"
      else printf '%%%s\t%s\t1\tzsh\t\n' "$pane" "$name"; fi
    done < "$directory/sessions" ;;"#,
            shell = shell_pane_arms(r#"printf '%s\n' "$*" >> "$directory/calls""#),
        ),
    );
}

/// The pane [`ask_agent_panes`] gives session `ask-alpha` in the agent registry's scans.
pub const ASK_ALPHA_PANE: u32 = 77;

/// The stub of [`shell_panes`], whose `send-keys` runs `typing`.
fn panes_typing_with(directory: &Path, typing: &str) {
    overlay_tmux(directory, &shell_pane_arms(typing));
}

/// The arms of [`shell_panes`]'s stub, whose `send-keys` runs `typing`.
fn shell_pane_arms(typing: &str) -> String {
    format!(
        r#"  '-N -u list-panes -a -F #{{pane_id}}'*'#{{pane_current_path}}')
    pane=0
    while read -r name; do
      pane=$((pane + 1))
      program=bash
      if grep -qxF -- "$name" "$directory/busy" 2>/dev/null; then program=vim; fi
      printf '%%%s\t%s\t0\t0\t1\t%s\t%s\t/bin/bash\t\t/\n' "$pane" "$name" "$$" "$program"
    done < "$directory/sessions" ;;
  '-u capture-pane -p -J -t '*) printf '$ \n' ;;
  'send-keys '*) {typing} ;;"#
    )
}
