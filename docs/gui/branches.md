# Branches panel

The Branches panel answers one question for every Git project checked out on this computer: does anything need a commit, a push, or a pull?
Click **Branches** at the right of the header or press Ctrl+Shift+I to show or hide it. It covers the projects [registered with `gtl project add`](../git/projects.md), whatever profile you use, and exists only in the session window. Opening it fetches from GitHub, so the counts are current.

## Reading the panel

The heading counts the projects that need attention, such as "3 of 10 to look at". Each of those has a card. The rest are small chips at the bottom.

| Chip | Meaning |
| -- | -- |
| Amber `●` | Uncommitted files |
| `↑2 GitHub` | Two commits to push |
| `↓1 GitHub` | One commit to pull |
| `↑2 ↓1 gus` | The same, compared with the checkout on another of your computers, here `gus` |
| `↑4 local` | Commits that no remote has |
| `not on GitHub` | The remote has no branch by that name |
| `gone` | The branch's upstream was deleted |
| `held tower` | [Syncing between computers](#box-sync) is holding back the checkout on `tower` |
| `detached` | No branch is checked out |
| `unreadable`, `?` | The state or a count could not be read |

Hover over a chip for the explanation in words.
A card also lists the project's linked worktrees that hold work, such as an agent's task branch, with their changes and how they compare with the main branch.

## Pushing

**Push** sends that branch to GitHub at once, without forcing. It appears when the branch is only ahead, or is not on GitHub yet. The card shows the result.
**Push all** lists the branches it would push and any projects [gtl's settings](../git/git-workflows.md) leave out, then pushes when you confirm.

## Box sync

Box sync keeps clean checkouts of a project up to date between your computers. Click **Sync on** or **Sync off** on a card, or an up-to-date project's chip, to change it for that project on this computer.
The menu says [what syncing changes](../git/syncing-checkouts.md#what-it-changes) before you choose, including Git remotes and fast-forwards that can run a `post-merge` hook. Esc leaves the setting alone.

- **On** and **Off** override `box_sync` under `[git]` in Mimux's `config.toml`.
- **Server default** follows that setting again.

The check mark shows your choice, and the card shows whether syncing is in effect. Turning it off leaves the Git remotes already added in place.
