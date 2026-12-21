# Push a commit from your phone

![A phone running Claude Code: check the waiting commit in gtl, open a scratch shell, push with one tap and return to the agent](demo/videos/controls.webp)

[Download the video](demo/videos/controls.mp4) (MP4, 10 MB)

Review a commit, run Git commands without leaving an agent session, then return to the same conversation. The Atlas project has one commit waiting on `main`. The video uses the Mobile layout and one optional custom button for `git push`.

## Before you start

[Pair your phone](connections.md). On the computer, have Bash, Git 2.28 or later, Claude Code and [gtl](git/installation-and-update.md) available. Run `mimux settings get` and check that the running terminal backend is **herdr-core**. It provides the companion terminals that let you switch away from Claude Code and back.

If it isn't, install `hc` and [switch to herdr-core](platform-installation.md#change-what-runs-your-terminals). Sessions from the previous backend stay hidden until you switch back.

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

2. On the phone, choose **Home → Add project**, then **New project…** unless the form is already open. Enter the printed `Atlas` path and tap **Create project**. Keep the `atlas.git` folder beside it, since it is the remote.

## Set up the controls

Fresh installations set up with herdr-core start with **Mobile**. To use it for Atlas on an existing installation, open Atlas, tap the gear at the end of the tab row, choose **Project settings → Terminal layout → Mobile** and save the project.

With the keyboard hidden, look for the branch icon on the left, the purple notebook on the right and the green check at bottom right. Show the keyboard to see the arrow keys at bottom left and Tab above the keyboard.

### Optional push button

To follow the video with a single tap for `git push`, add a shared action. You can also type the command in the scratch shell. Editing a control arrangement changes it for the layouts that use it.

1. Open **Settings → Terminal → Shared actions → New shared action**. Name it **push**, choose **Direct text**, enter `git push` and select the blue Save icon. Turn on **Press Enter after text** to run the command immediately in the foreground program or leave it off to inspect the command first. Save the action.
2. Open the **Mobile** layout editor, then **Controls → Arrange controls → Keyboard hidden → Add control**. Choose **push**, place it above the branch icon and tap **Save both keyboard variants**.

## Review and push

Open the Atlas terminal. Run `claude` and ask **What is ready to push?** If it asks to run `git status`, approve it. Expect one commit.

1. **Inspect the commit.** Hide the keyboard. Tap the branch icon (**gtl**) and check the commit message and changed files. The controls switch to gtl's own layout. Tap **gtl**, the first key on the tool’s keybar, to return.
2. **Open a scratch shell.** Tap the purple notebook, the first key on the keybar. The agent keeps its conversation while you work at a separate prompt. Check the directory with `pwd` and the push destination with `git remote get-url --push origin`. Expect the printed Atlas directory and `../atlas.git`. Stop if either differs. The video skips these checks.
3. **Try Tab and Enter.** Type `git stat` and tap **Tab** on the keybar. If your shell offers several matches or lacks Git completion, finish typing `git status`. Type `-sb`, adding a space first if completion didn’t. Hide the keyboard and tap the green **Enter**. Expect `## main...origin/main [ahead 1]` with no changed files below it.
4. **Send the commit.** At an empty shell prompt, check `git push --dry-run` for the expected destination and branch. Stop if it shows unexpected updates or an error. Type `git push` and press Enter, or hide the keyboard and tap your blue save icon once, as the video does without the dry run. If automatic Enter is off, press Enter. Look for the successful update ending in `main -> main`.
5. **Use history.** Show the keyboard if it is hidden. Tap **↑** to recall `git push` without running it. Tap **↑** again, past the dry run if you made one, until you see `git status -sb`, then press Enter. Expect `## main...origin/main` without `[ahead 1]`.
6. **Return to the agent.** Tap the purple notebook on the keybar again. Ask **Did the push land?** If the agent asks to run `git status`, approve it. Expect it to say that `main` is level with `origin/main`.

When you finish practicing, remove the Atlas project from Mimux. If you want to discard the repositories, delete the specific `atlas-demo.…` folder containing the printed path and its sibling remote.
