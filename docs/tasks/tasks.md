# Tasks

pwf stores tasks as Markdown with goals and optional sections for context, constraints, and done-when criteria.

> [!NOTE]
> **On structure**
>
> The goals, context, constraints and done-when structure comes from [OpenAI's best practices](https://learn.chatgpt.com/guides/best-practices) for prompting
> agents, but I've found it intuitive enough to use in work I do manually, too.

## Creating

```bash
# shorthand, where `app` is the project ID
pwf add app 'my title / my goal1 / my goal2 /c some context /n some constraint /d some done when'

pwf task sections app # markers and layout of the project's preset
```

The command writes a Markdown file in the project's task directory.

```md
---
id: APP-0001
status: active
title: "my title"
project: "my-app"
..
---

## Goals

- my goal1
- my goal2

...
```

Section markers, titles, heading levels and item styles come from `task_body` presets in the [user settings](../../config/tasks/config.example.toml).

## Editing

```bash
pwf task edit app1 -a 'my goal3 /c more context' # appends to each section
pwf task edit app1 --replace-body 'new title / new goal' # replaces the title and body
```

## Reading and listing

Use the `app1` form or `APP-0001` for the ID:

```bash
pwf task get app1 # gets task
# ^ is aliased by:
pwf get app1

pwf task list --project app # list tasks from project with id="app"
# ^ is aliased by:
pwf app
```

> [!TIP]
> all `pwf task {verb}` commands can be aliased as `pwf {verb}`

## Lifecycle and copies

Complete, cancel or activate a task through its note:

```bash
pwf task done app1
pwf task cancel app2 --report "reason for stopping"
pwf task activate app1
```

Creation and completion timestamps retain the machine's numeric UTC offset.

Clone a task:

```bash
pwf task clone app1 # creates in same project as 'app'
pwf task clone app1 --project foo # creates in project with id="foo"
```

## Blockers

Link a new task to direct blockers with `--blocked-by`:

```bash
pwf task add app "ship feature" --blocked-by app1
# Directed Acyclic Graph (DAG) view of the task's blockers and what it blocks:
pwf task dag app2
# The same graph as an Excalidraw scene:
pwf task dag artifact app2 -o app2.excalidraw
```
