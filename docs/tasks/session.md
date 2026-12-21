# Sessions

pwf can start an agent with one or more task notes in the initial prompt. Preview the exact launch first:

```bash
pwf session app1 --dry-run
pwf session app1
```

> [!IMPORTANT]
> Sessions require a source directory. Set one with `pwf project edit app --source ~/code/my-app`.

Sessions run in the current terminal. The default agent is Codex, and `--agent claude` selects Claude. The selected agent must already be installed.

One session can include up to eight tasks from the same project. Supply them as one comma-separated value:

```bash
pwf session app1,app2
```

Run `pwf session` without task IDs to pick open tasks from the current project or default scope. Type to search, press Tab to mark tasks for one session, and press Enter to start the agent with your session settings. The picker shows the launch command and any blocker or claim warnings before launch. Press Esc to exit the picker.

`pwf session` launches the selected agent's CLI locally without making network requests itself.
