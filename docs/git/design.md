# Design

I built git-tools to keep the overhead of reviewing and updating repositories low.

I wanted to review local changes and unpushed commits in one place, then use the same commands when working with nested repositories or a set of projects.

The app runs locally. Mimux's server keeps the project list, settings and diff history, so the CLI, the terminal UI and the [git window](../gui/git.md) show the same data. The [git module guide](../agents/git/README.md) describes how the crates fit together.
