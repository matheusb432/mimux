# Branches panel

Open **Branches** next to the command palette button, or press Ctrl+Shift+I (the default [`inspector:toggle` binding](input.md#keybindings)). The same controls and the panel's close button hide it. The window remembers whether you left it open.

The panel shows [live branch status](../agents/git/project-status.md#branch-state) for every Git project checked out on this computer, regardless of the active profile. Each time it opens, including at launch, the panel asks the server to [fetch from GitHub](../agents/git/project-status.md#branch-state) so the counts refresh.
It takes the place of Appearance to the right of the terminal. The [Agents sidebar](agents.md#agents-panel) can stay open alongside it. Branches is available in the session window and absent from the quake and Ask windows.

The heading shows how many projects need attention out of the total, for example “3 of 10 to look at”.
Projects get a card if they have uncommitted changes, commits ahead of or behind GitHub or another box, a detached or unreadable HEAD, or a linked worktree with pending work, such as an agent's task branch. The cards are sorted by name. The remaining projects appear below, under a heading with their count, as dim chips with their icon, name, and sync state. The chips wrap as needed.
A card shows the project's icon, name, and branch. Each status chip has a tooltip that explains it in words.

- Amber `●` counts uncommitted files.
- For GitHub (`origin`) and each peer remote, `↑` counts commits missing from the remote and `↓` counts commits missing locally, as of the last fetch. For example, `↑2 GitHub` and `↑2 ↓1 gus`. The chip is violet when the branch is behind and blue when it is only ahead.
- A dashed chip such as `not on GitHub` means the remote has no branch by that name.
- A coral chip such as `held tower` follows the peer's chip when box sync holds back that checkout.
- Coral `detached` marks a detached HEAD, `unreadable` marks a HEAD that could not be read, and `?` marks a missing count.

The glow behind the project icon matches the color of its highest-priority status chip.
The card lists linked worktrees with uncommitted changes, unpushed commits, or commits missing from the primary checkout's branch. Each gets a row with chips for its changes, its comparison with the primary branch (such as `↑1 ↓3 main`), and its upstream comparison (such as `↑2 GitHub`). A dashed `gone` means the configured upstream branch has disappeared. A chip such as `↑4 local` counts commits missing from all remotes.
Push sends that branch to GitHub immediately without forcing. The button appears when the branch is ahead of GitHub with no commits behind, or when the branch has no counterpart on GitHub. The card shows the result for a few seconds, even if the project is now up to date.
**Push all** in the heading previews the branches to push and lists any projects excluded by gtl's push-all settings. Confirm to push the branches as `gtl push --all` would. The panel reports which pushes succeeded and which failed.

[The panel model](../../crates/mimux-gui/src/window_shell/agents/branches.rs) shares requests and notices with the Agents panel. It uses the [branch status rules](../../crates/gtl-models/src/projects/branches.rs) to decide which projects get cards and when to show Push. See the [view](../../crates/mimux-gui/src/branches_panel.rs) and [stylesheet](../../crates/mimux-gui/src/branches_panel.css) for the layout.

## Box sync

Click **Sync on** or **Sync off** on a card, or click an up-to-date project's chip.
The menu previews [what syncing Git checkouts changes](../connections.md#syncing-git-checkouts) before you choose, including peer remotes, Git configuration, branch tracking, and fast-forwards that run `post-merge` hooks.
Press Esc to leave the setting alone.

**On** and **Off** override `[git] box_sync` for this project on this box.
**Server default** clears the override and shows whether the project will sync under the current default.
The check mark shows the saved choice. The card or chip shows whether sync is in effect.
Turning sync off leaves existing Git settings in place. The panel still compares manually configured peer remotes and stops showing `held` for this project.
