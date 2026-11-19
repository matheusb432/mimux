# Projects

A managed project connects a short ID and title to a repository directory. This lets you select
it from anywhere or run commands across your active projects.

## Creating

Register a project with an absolute repository path:

```bash
gtl project add '{"project_id":"APP","title":"my-app","source":{"kind":"directory","path":"/home/you/code/my-app"}}'
```

IDs contain two to four ASCII letters and are stored in uppercase. CLI selection is
case-insensitive, so `app` and `APP` select the same project.


## Listing and selecting

```bash
gtl project ls # active projects and their Git status
# ^ is aliased by:
gtl ls

gtl diff --id app # opens this project's diff, regardless of the current directory
gtl pull --id app
gtl push --id app
```

Use `--json` on `project ls` when a script needs structured output.

## Favorites

Click a project's star in the [git window](../gui/git.md#projects) to add or remove it from favorites.
The star is outlined for other projects and filled for favorites.
Favorites are saved across restarts and always appear first, with the selected column and direction sorting each group.
Changing a favorite returns to the first page.

## Pausing and resuming

```bash
gtl project pause app
gtl project resume app
```

Pausing keeps the project and its diff history, but leaves it out of active-project batches.
You can still select it with `--id` or open it in the git window. These commands leave repository
files unchanged.

The Projects dashboard shows Active projects by default. Change the filter to Paused or All to
find a paused project. Each row has pause/resume and edit actions; editing sets the comparison
branch and whether pushes from the git window ask to confirm.

## Working across projects

```bash
gtl project diff --all # diffs for active projects with committed changes to review
gtl project pull --all --dry # previews fast-forwards; still fetches from origin
gtl project pull --all
gtl project push --all --dry # previews pushes
gtl project push --all
```

Batch pushes use existing commits. They also leave out each project whose settings exclude it
from push-all; the git module keeps that setting, and each project's tag patterns, beside the
project in Mimux's database. The first start after they moved there imported them from the
`[[projects]]` entries of config.toml, which gtl now ignores.

See [diffs](diffs.md) for comparisons and [Git workflows](git-workflows.md) for push and pull
behavior.
