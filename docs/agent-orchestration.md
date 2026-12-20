# Coordinate two agents with Mimux and pwf

Have one agent own a release review and another check the numbers independently. You will see two terminal sessions and one finished task with the evidence behind the decision.

MCP (Model Context Protocol) lets an agent call tools provided by other programs. Here, **pwf** keeps the assignment and final report. **Mimux** starts the second agent in its own session and lets the lead read the reply. The agents share a checkout. Ask the reviewer to leave it unchanged. This instruction does not restrict its file permissions.

## Prepare the exercise

1. [Connect Claude Code or Codex](README.md#connect-claude-code-or-codex) on a computer running Mimux with tmux or herdr-core. Use a [pwf project](tasks/projects.md#creating) with a Git checkout and a task directory. The example uses Claude Code in both sessions. If Codex leads, the reviewer still needs Claude Code signed in and connected to both MCP servers. Both agents use model quota.
2. Create `rollout.csv` at the root of the practice checkout registered with Mimux. That is where the reviewer starts. Version 42 is a canary, a release receiving a small share of traffic before a wider rollout.

   ```csv
   version,requests,errors
   v41,400,0
   v42,100,8
   ```

3. Use your project ID in place of `ATL`. Create the review task and note the ID pwf prints. The example uses `ATL-0001`.

   ```sh
   pwf task add ATL 'Review the canary' --body 'Compare error rates in rollout.csv. Hold v42 if errors exceed 1%. Report only. No deploy.'
   ```

4. Open a project terminal in Mimux and start the lead agent. Ask it to call Mimux’s `status` and pwf’s `task_get` for your task. Check the project, title and rule before delegating. If a tool is missing, check the registration and restart the agent.

## Run the review

1. **Give the lead the assignment.** Replace the project, task and model with your own. The short request “Coordinate a review of ATL-0001. Get a second opinion.” assumes the lead already knows the workflow. For a fresh session, send the full instructions below.

   > Coordinate a review of ATL-0001 in project ATL. Get a second opinion. Use pwf to read and claim the task. Stop if someone else owns it. Use Mimux to dispatch one Claude reviewer with model claude-haiku-5-5 in a new project session. Give it the task ID and ask it to read the task and rollout.csv, calculate both error rates and recommend a decision. Tell it to report in its session without claiming the task, editing files, delegating or deploying. Find that agent and read its answer. Independently check the CSV. If the evidence agrees, close the review in pwf with the numbers and the decision. Otherwise leave it open and explain the disagreement. Do not change the checkout or deploy.

2. **Check ownership.** The lead calls pwf’s `task_get` and `task_claim` with `{"id":"ATL-0001"}`. A claim tells other agents who owns the work. The reviewer reads the task with `task_get` and leaves the claim with the lead.
3. **Inspect the handoff.** The lead calls Mimux’s `agent_dispatch`. This is an example of the tool arguments you can inspect in the agent transcript. In Claude Code, press **Ctrl + O** to toggle the detailed transcript. The JSON below shows what the lead sends to Mimux.

   ```json
   {
     "project": "ATL",
     "agent": "claude",
     "model": "claude-haiku-5-5",
     "prompt": "Review ATL-0001. Read the task and rollout.csv. Report error rates and a decision here. No edits, claims, delegation or deploys."
   }
   ```

   Look for the returned session, such as `atlas-1`, and pane, the terminal within it. Mimux normally adds the new session as a tab. Open it to see the reviewer work. The dispatch starts the agent. It does not transfer ownership or wait for a verdict.
4. **Follow the reviewer.** The lead calls `agent_find` with `{}` and matches the returned agent ID or session in the list. Use the [Agents panel](gui/agents.md) to see who needs attention.
5. **Read the reply.** The lead calls `session_read` with `{"session":"atlas-1"}`, substituting the actual session name. An initial idle state or a screen with just the prompt is not a result. If startup times out, inspect the returned session for a permission prompt or an error before attempting another dispatch.
6. **Verify the decision.** Compare the reply with the source rows. Version 41 had 0 errors in 400 requests. Version 42 had 8 in 100, or **8%**. That exceeds the task’s 1% limit, so the recommendation is **hold v42**. If the reviewer has no answer yet, leave the review open.
7. **Record the result.** Once the lead verifies the figures, it calls pwf’s `task_update` with a report. Finishing this task records the review decision. It does not trigger a deployment.

   ```json
   {
     "id": "ATL-0001",
     "status": "done",
     "report": "Hold v42. Its 8/100 errors (8%) exceed the 1% limit. v41 had 0/400. The independent review agrees. No deployment."
   }
   ```

   **Check what persisted.** Run `pwf task get ATL-0001` with your task ID. Look for the completion time and the report. A teammate can now read the decision without reopening either conversation.
