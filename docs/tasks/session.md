# Sessions

PWF can start an agent with one or more task notes in the initial prompt. Preview the exact launch first:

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

Run `pwf session` without task IDs to pick them in the terminal instead. It lists the open tasks of the project you are in, or of your default scope: type to search, press Tab to mark the tasks for one session, and Enter to start them with your session settings. The screen shows the command it runs and any blocker or claim warnings first; Esc leaves without starting anything.

`pwf` makes no network requests, this command forwards command to your selected harness' CLI.
