# Branches panel

The Branches panel shows the branch state of every git module project checked out on this machine, whatever the active profile, live from the git module's [branch state watch](../agents/git/project-status.md#branch-state), which the window asks for every project.
It opens in the right-side panel slot beside the terminal, in place of the Appearance panel, and can show together with the [Agents sidebar](agents.md#agents-panel).
The header's Branches button, beside the command palette button, opens and closes it, as does the `inspector:toggle` [keybinding](input.md#keybindings), Ctrl+Shift+I by default, and its own close button; the window remembers whether it is open.
Each opening, including a launch with it open, asks the server to [fetch from GitHub](../agents/git/project-status.md#branch-state), so its GitHub counts refresh shortly after it opens.
The quake and Ask windows have none.

Its heading counts the projects with something to see among all it lists.
Each project checked out here whose checkout has uncommitted changes, commits ahead of or behind GitHub or another box, a detached or unreadable head, or a linked worktree with work in it, such as an agent's task branch, gets a card, by name; beneath the cards, under a heading that counts them, the rest show as small dimmed chips with their icon, name, and sync state, flowing onto as few lines as fit.
A card shows the project's icon, name, and branch, then a chip for each fact, with a tooltip saying it in words: amber `●` and the count of uncommitted files; for GitHub (`origin`) and each other box's remote, as of their last fetch, `↑` commits the remote lacks and `↓` commits the branch lacks, such as `↑2 GitHub` or `↑2 ↓1 gus`, violet while the branch lacks any and blue while it only has more; a dashed `not on GitHub` for a remote with no branch of that name; coral `held` and the box's name, such as `held tower`, after that box's chip while box sync holds the checkout back from it; and coral `detached` for a detached head, `unreadable` for a head that could not be read, and `?` in place of a count that could not be read.
The card is lit behind its icon in its most pressing chip's color.
Its linked worktrees with uncommitted changes, unpushed commits, or commits the primary checkout's branch lacks follow nested within it, one line each with chips in the same form for their commits against that branch, such as `↑1 ↓3 main`, for their commits against their upstream, such as `↑2 GitHub`, or, without one, a dashed `gone` for an upstream branch that no longer exists and `↑4 local` for commits on no remote, and for their changes.
Push on a card pushes that branch to GitHub at once, never forcing, and shows while GitHub lacks commits the branch has and has none it lacks, or lacks the branch; the card then says how the push ended for a few seconds, and stays a card meanwhile once the project is up to date.
Push all on the heading first lists the branches it would push across every project, as chips, and the projects gtl's push-all exclusions leave out, and pushes them once you confirm, as `gtl push --all` does; the panel then sums up what it pushed and what failed.
[The panel's model](../../crates/mimux-gui/src/window_shell/agents/branches.rs) builds its rows from [the branch state's rules](../../crates/gtl-models/src/projects/branches.rs) for which projects need a look and when Push shows, beside the Agents panel's model, whose requests and notices it shares; [its view](../../crates/mimux-gui/src/branches_panel.rs) and [stylesheet](../../crates/mimux-gui/src/branches_panel.css) draw it.

## Box sync

Click **Sync on** or **Sync off** on a card, or click an up-to-date project's chip.
The menu previews [what syncing Git checkouts changes](../connections.md#syncing-git-checkouts) before you choose, including peer remotes, Git configuration, branch tracking, and fast-forwards that run `post-merge` hooks.
Press Esc to leave the setting alone.

**On** and **Off** override `[git] box_sync` for this project on this box.
**Server default** clears the override and shows whether the project will sync under the current default.
The check mark shows the saved choice. The card or chip shows whether sync is in effect.
Turning sync off leaves existing Git settings in place. The panel still compares manually configured peer remotes and stops showing `held` for this project.
