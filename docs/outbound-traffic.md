# Outbound traffic

Mimux sends no usage statistics or crash reports.
The server rotates its logs locally and deletes the oldest segments. See [Files and logs](platform-installation.md#files-and-logs) for their paths.

Each of the server requests below requires the corresponding setting or action.
The server reads the settings below from Mimux's `config.toml` when it starts, and those of pwf's `config.toml` on each use.

## Server

### Push notifications

- **To:** the push service of each browser that subscribed to notifications.
- **Carries:** each notification encrypted for its device, so the service cannot read it: the project, session, and machine names, what needs attention, and the link the notification opens.
  The service sees the server's address and its signature, which names a contact.
- **Switch:** subscribing a device in System settings; each project can turn its pushes off in its settings.
  [Push services](terminal-notifications.md#push-services) names the services and the contact.

### Phone card

- **To:** PushWard, which shows the card as a Live Activity on the owner's iPhone.
- **Carries:** the PushWard key, Mimux's version, and the counts of agent threads to review, waiting, and failed; no names or agent text.
- **Switch:** a PushWard key file, then turning the card on with `mimux phone-card on` or the app's switch; without the key file nothing is contacted.
  [The phone card guide](phone-card.md) sets up the key file and lists each request PushWard receives, and [Phone card](cli-api.md#phone-card) lists the commands.

### Claude and Codex usage

- **To:** each Claude account's own `claude`, which asks Anthropic, and each Codex account's own `codex app-server`, which asks OpenAI.
- **Carries:** a request for the account's usage; each program sends it with the account's own login, which Mimux does not read.
- **Switch:** `[[usage.accounts]]` in `config.toml`; without a list the server starts neither program.
  [Claude and Codex usage](gui/agents.md#claude-and-codex-usage) describes the list.

### Questions in agents' turns

- **To:** Anthropic, through `claude -p` under the default Claude home.
- **Carries:** the final message of each agent turn that ends with an answer.
- **Switch:** `enabled = true` under `[agents.turn_questions]` in `config.toml`; detection is off without it.
  [Agents](agents/terminal/agents.md) describes the detection.

### Task search and grouping

- **To:** Anthropic through `claude -p`, or OpenAI's Decisions API.
- **Carries:** for a search, its text and the IDs and titles of the tasks in scope; for grouping proposals, one project's ungrouped open tasks with excerpts of their bodies, and its group tree.
- **Switch:** search asks a provider only with a `[search]` section in pwf's `config.toml`; grouping runs only when you ask for proposals, as `G` in pwf's task browser does.
  [pwf's settings](agents/tasks/settings.md#search-ranking) describe both.

### Git remotes

- **To:** each active project's `origin` remote, through `git fetch origin` on a fixed interval, when a Branches panel opens, and when a client asks for a refresh.
- **Carries:** what `git fetch` sends, with the remote URL and credentials the checkout's Git configuration gives.
- **Switch:** pausing the project.
  [Branch state](agents/git/project-status.md#branch-state) owns the intervals.

### Other machines

- **To:** each host listed in `[remote] hosts`, using your SSH configuration. If a host stops answering, the server also probes it with `tailscale ping` and a connection to its SSH port on the local network.
- **Carries:** the commands that list its sessions, follow their activity and agents, relay its terminals to your tabs, and probe and fetch the checkouts both machines hold; with a joined workspace, the workspace's records.
- **Switch:** `[remote] hosts` in `config.toml`; `mimux workspace join` and `mimux workspace leave` start and stop replication.
  [Open terminals on other computers](several-computers.md#open-terminals-on-other-computers) and [Share one workspace](several-computers.md#share-one-workspace) describe them.

### Waking machines

- **To:** the broadcast address of the host's home network, and the home phone's wake relay.
- **Carries:** a Wake-on-LAN packet holding the host's network card address, when you ask to wake it; a request for the relay's certificate list every few hours, repeated every few minutes while the relay does not answer.
- **Switch:** `[remote] wake` and Wake, or `mimux wake`; `wake_relay` under `[remote]`.
  [Wake a computer](waking-computers.md#wake-a-computer) and [Wake through a phone at home](waking-computers.md#wake-through-a-phone-at-home) describe them.

## Commands and buttons

These contact a remote only when you use them:

- `mimux update` requests checksums and archives for your platform from GitHub Releases, using `GITHUB_TOKEN` if set. With `--from`, the download comes from the specified URL without that token, or from local files without a download.
- `gtl push` and `gtl project push` push commits to the branch's upstream, and `gtl pull` and `gtl project pull` fetch from `origin`.
- `gtl tag --state` compares tags with `origin`, and `gtl tag push` and `gtl tag bump --push` push tags to it.
- Push and Push all in mimux-gui's Branches panel and in the Branches section of the browser app's Home, Push in the git window, and `p` in [gtl's terminal pager](git/diffs.md#terminal-pager) push commits to the branch's upstream.
- `gtl diff --remote` reads a comparison from GitHub's API through `gh` and its login.
- `mimux project clone` runs `git clone`.
- `mimux project deliver` copies a build to the configured machines over `ssh` and `rsync`.

## Apps

- The browser app and mimux-gui talk to the Mimux servers you connect them to.
- The browser app's Markdown preview loads remote images from their source sites. Those sites see the device's address and the requested image URL. Mimux provides no setting to disable these requests.
  mimux-gui shows such an image as a link instead.
- The Android app contacts the computers in its list, and its wake relay sends wake packets on the home Wi-Fi.
- On opening and periodically while in front, the Android app checks for [updates](android.md#updating-over-tailscale) over HTTPS at the `page_origins` in [the computer list](android.md#the-computer-list). The check sends neither a pairing credential nor the installed version. Once you tap **Update** and allow installs, the download request names the offered version code and the phone's CPU architecture.
- Claude Code, Codex, and the Ask window's conversations run the harness's own program, whose traffic follows that harness's settings.
