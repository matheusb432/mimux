# Should we ship v42? A two-agent release review

[Watch the 57-second demo](demo/agents.mp4) · [Explore the architecture](architecture.md)

Version 42 is a canary release. It gets a small share of traffic while the team checks for problems. The rule is simple. Hold the rollout if more than 1% of v42 requests fail.

In the demo, a lead agent asks a second Claude Code session to check the numbers without telling it what answer to expect. You can open either terminal and watch the work. When the two agree, the lead records the evidence in one task that you can read after both sessions end.

## Follow the handoff

The agents use the Model Context Protocol (MCP) to call tools in two programs. **Mimux** manages the terminals. **pwf** keeps the assignment, its owner and the decision.

| In the video | What to look for |
| --- | --- |
| **00:05 · Request** | “Coordinate a review of ATL-0001. Get a second opinion.” The lead reads the task with `task_get` and takes responsibility with `task_claim`. |
| **00:20 · Delegation** | `agent_dispatch` starts Claude Code in a new project session, `atlas-1`. The reviewer gets the task ID and instructions. The lead keeps the claim. |
| **00:27 · Review** | In the second tab, the reviewer reads the task and calculates error rates from `rollout.csv`. It replies in its terminal. |
| **00:37 · Verification** | The lead reads that terminal with `session_read` and checks the original CSV independently. |
| **00:47 · Decision** | The lead saves the decision and supporting figures with `task_update`. This completes the review without deploying anything. |

## Try it in a practice project

[Connect Claude Code or Codex](README.md#connect-claude-code-or-codex) to Mimux and pwf on a computer with tmux or herdr-core and a POSIX shell. The video uses Claude Code for both sessions. Codex can lead, but the reviewer in this example needs Claude Code signed in and connected to both MCP servers. Both sessions use model quota.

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

The short prompt in the video assumes the lead knows the workflow. For a fresh session, use this prompt with your project ID, task ID and an available Claude model.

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
