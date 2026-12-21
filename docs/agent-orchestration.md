# Orchestrating agents across projects

![Two Claude Code agents in the Mimux window: one asks the other to fix an installer, you approve the edit, and the first checks the result](demo/videos/agents.webp)

[Download the video](demo/videos/agents.mp4) (MP4, 8 MB) · [Explore the architecture](architecture.md)

Orbit builds, but its installer fails, and the installer lives in another project, Forge. The video records two Claude Code sessions in the Mimux desktop window as one asks the other for the fix. It is trimmed for length, and both projects are samples.

## Follow the handoff

The agents use the Model Context Protocol (MCP) to call tools in two programs. **Mimux** manages the terminals. **pwf** keeps the assignment, its owner and the result.

1. **Find the mismatch.** The Orbit agent reads the task and checks the build output. The executable is in `dist/`.
2. **Delegate to Forge.** The lead calls Mimux’s `agent_dispatch` with the tooling project ID and a prompt to check the installer. The second agent starts in Forge’s checkout.
3. **Fix the installer.** The Forge agent reproduces the failure, changes the source path from `build/` to `dist/` and runs the installer again.
4. **Verify from Orbit.** The lead reads the Forge terminal with `session_read`, runs the installed program with `--version` and closes the task with the result.

To do this with your own projects, add both to Mimux with **Home → Add project**, then **New project…** unless the form is already open, and [connect your agents](README.md#connect-claude-code-or-codex). Give the lead the tooling project ID, the failing command and the check that should pass after the fix. You can inspect either session from the [Agents panel](gui/agents.md).

## Try a two-agent release review

You can practice the same handoff in a single disposable project. In this exercise the second agent reviews evidence without editing files.

Version 42 is a canary release. It gets a small share of traffic while the team checks for problems. The rule is simple. Hold the rollout if more than 1% of v42 requests fail.

[Connect Claude Code or Codex](README.md#connect-claude-code-or-codex) to Mimux and pwf on a computer with tmux or herdr-core and a POSIX shell. Codex can lead, but the reviewer in this example needs Claude Code signed in and connected to both MCP servers. Both sessions use model quota.

Use a [pwf project](tasks/projects.md#creating) with a disposable Git checkout and a task directory. The agents share the checkout. Asking them to leave files unchanged does not restrict their permissions.

### 1. Give both agents the same evidence

Save this sample as `rollout.csv` at the root of the checkout registered with Mimux.

```csv
version,requests,errors
v41,400,0
v42,100,8
```

Replace `ATL` with your project ID and note the task ID pwf prints.

```sh
pwf task add ATL 'Review the canary' --body 'Compare error rates in rollout.csv. Hold v42 if errors exceed 1%. Report only. No deploy.'
```

### 2. Start the lead in a Mimux project terminal

Ask it to call Mimux’s `status` and pwf’s `task_get` for your task. Check the project, title and rule. If a tool is missing, check the registration and restart the agent.

For a fresh session, use this prompt with your project ID, task ID and an available Claude model.

> Coordinate a review of ATL-0001 in project ATL. Read and claim the task through pwf. Stop if someone else owns it.
>
> Use Mimux’s agent_dispatch to start one Claude reviewer with model claude-haiku-5-5 in a new project session. Ask it to read ATL-0001 and rollout.csv, calculate both error rates and recommend a decision in its terminal. Tell it to leave the task claim with me and avoid edits, further delegation and deployments.
>
> Find the reviewer with agent_find and read its reply with session_read. Check the CSV yourself. If the figures and decisions agree, close the review in pwf with the numbers and the decision. If the reviewer has no answer or you disagree, leave the task open and explain why. Do not edit the checkout or deploy.

### 3. Inspect the second session

Look for a call like this in the lead’s transcript.

```json
{
  "project": "ATL",
  "agent": "claude",
  "model": "claude-haiku-5-5",
  "prompt": "Review ATL-0001. Read the task and rollout.csv. Report error rates and a decision here. No edits, claims, delegation or deploys."
}
```

Open the tab matching the returned session name. The dispatch can return before the reviewer starts working. If the tab looks idle, check the [Agents panel](gui/agents.md) and inspect the session for a permission prompt or startup error before retrying. The lead can inspect the same terminal with `session_read` using `{"session":"atlas-1"}` in the example.

### 4. Verify the saved decision

Run this with your task ID.

```sh
pwf task get ATL-0001
```

Look for the completion time and a report with the following evidence.

> **Hold v42.** Eight of 100 requests failed (8%), above the 1% limit. The previous version had zero failures in 400 requests (0%). Both reviewers agree.
