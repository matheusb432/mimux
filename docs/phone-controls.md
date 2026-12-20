# Push a commit from your phone

Review a commit, run Git commands without leaving an agent session, then return to the same conversation. The example uses an Atlas project with one commit waiting on `main`. The colored buttons below are custom shortcuts.

## Before you start

[Pair your phone](connections.md). On the computer, have Bash, Git 2.28 or later, Claude Code and [gtl](git/installation-and-update.md) available. Run `mimux settings get` and check that the running terminal backend is **herdr-core**. It provides the companion terminals that let you switch away from Claude Code and back.

If you need to [switch to herdr-core](platform-installation.md#switching-lifecycles), install `hc` first. This setting applies to the computer. Restarting Mimux Server on another backend hides sessions from the previous one until you switch back.

## Prepare a practice project

1. On the computer running Mimux, run this block in a new Bash shell. It creates two repositories in a fresh directory under your home folder. The remote is a local directory, so you can practice without publishing anything.

   ```bash
   (
   set -eu
   root=$(mktemp -d "$HOME/atlas-demo.XXXXXX")
   git init -q --bare -b main "$root/atlas.git"
   git init -q -b main "$root/Atlas"
   cd "$root/Atlas"
   git config user.name "Atlas Demo"
   git config user.email "demo@example.invalid"
   git remote add origin ../atlas.git
   printf 'timeout = 2\n' > server.toml
   git add server.toml
   git commit -qm 'Set request timeout'
   git push -qu origin main
   printf 'timeout = 5\n' > server.toml
   git commit -qam 'Raise request timeout'
   pwd
   )
   ```

2. On the phone, use **Home → Add project** and choose the printed `Atlas` directory. Keep the sibling `atlas.git` directory in place as its remote.

## Set up the controls

1. Open **Settings → Terminal → Shared actions**. Use **New shared action** for each entry below. Save each action. Edits to an existing action affect the layouts that share it.

   | Shortcut | Input | Icon |
   | --- | --- | --- |
   | Alt + W | Key combination, Alt and W | Violet Notebook Pen |
   | Ctrl + J | Key combination, Ctrl and J | Arrow Right to Line |
   | Enter | Key combination, Special keys → Enter, no modifier | Green Badge Check |
   | push | Direct text, `git push`, **Press Enter after text** | Blue Save |

   With **Press Enter after text** on, the button immediately submits the command to the foreground program. Leave it off if you want to inspect the command before pressing Enter.
2. Open Atlas. Tap the gear at the end of the tab row and open **Project settings → Terminal layout → New layout**. Give it a name such as **Atlas**. Choose an existing **Command palette menu** and **Keybar**, then tap **Save** to open the layout editor.
3. In **Keybar**, choose **Change keybar → New keybar**. Add these actions from left to right, then tap **Save keybar**.

   `Alt + W` · `gtl` · `push` · `Ctrl + J` · `Escape` · `Tab` · `Control` · `Alt` · `Home` · `End` · `Paste clipboard`
4. Open **Controls → Change controls → New arrangement → Arrange controls**. Use **Add control** to place each item and drag it into position.

   | Keyboard state | Placement |
   | --- | --- |
   | Keyboard hidden | Blue push above gtl on the left, violet Alt + W on the right, green Enter at bottom right |
   | Keyboard shown | **Arrow keys** at bottom left |

5. Tap **Save both keyboard variants**. Go back to the project settings, confirm the new layout is selected and save the project. Open its terminal. With the keyboard shown, check the keybar above it and the row of arrows. Hide the keyboard and look for the blue save and green check buttons.
6. Run `claude` in Atlas. Ask it to run `git status -sb` and tell you how many commits are ready to push. Expect one.

## Review and push

1. **Inspect the commit.** Hide the keyboard. Tap the branch icon (**gtl**) and check the commit message and changed files. The controls switch to gtl's own layout. Tap **gtl**, the first key on the tool’s keybar, to return.
2. **Open a scratch shell.** Tap the purple notebook. The agent keeps its conversation while you work at a separate prompt. Check the directory with `pwd` and the push destination with `git remote get-url --push origin`. Expect the printed Atlas directory and `../atlas.git`. Stop if either differs.
3. **Try Tab and Enter.** Type `git stat` and tap **Tab** on the keybar. If your shell offers several matches or lacks Git completion, finish typing `git status`. Type `-sb`, adding a space first if completion didn’t. Hide the keyboard and tap the green **Enter**. Expect `## main...origin/main [ahead 1]` with no changed files below it.
4. **Send the commit.** At an empty shell prompt, check `git push --dry-run` for the expected destination and branch. Stop if it shows unexpected updates or an error. Hide the keyboard and tap the blue save icon once. If automatic Enter is off, press Enter. Look for the successful update ending in `main -> main`.
5. **Use history.** Show the keyboard. Tap **↑** to recall `git push` without running it. Continue tapping **↑** past the dry run until you see `git status -sb`, then press Enter. Expect `## main...origin/main` without `[ahead 1]`.
6. **Return to the agent.** Tap **Alt + W** on the keybar. Ask the agent to run `git status -sb` again and report whether the branch matches its upstream. If prompted, approve that read. Expect `main` to be up to date with `origin/main`.

When you finish practicing, remove the Atlas project from Mimux. If you want to discard the repositories, delete the specific `atlas-demo.…` folder containing the printed path and its sibling remote.
