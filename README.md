# Mimux

**English** · [Português (Brasil)](README.pt-BR.md)

Mimux is a **terminal-based agentic development environment (ADE)**. Run Claude Code or Codex in project terminals on your computer, then open the same sessions on your phone to follow a build, answer a permission request or push a commit.

It runs on your own machine under your account, and there is no Mimux account to create.

[Install](#install-on-your-computer) · [Pair your phone](#pair-your-phone) · [How it works](docs/architecture.md) · [All guides](docs/README.md)

![A Claude Code session on a phone asks to roll back a release, gets approval from Home and continues on the desktop](docs/demo/videos/mimux.webp)

[Download the video](docs/demo/videos/mimux.mp4) · More demos: [push a commit from your phone](docs/phone-controls.md) · [an agent asks another project's agent for a fix](docs/agent-orchestration.md)

## Compared with tmux over SSH

You can keep tmux. If you choose it during setup, Mimux uses your normal tmux server: the sessions you already have show up in the app, and the ones you start in Mimux show up in `tmux ls`. On top of that:

- Home shows which agents are working, waiting for you or done, across all your projects. You can allow or deny a Claude Code permission request there without opening its terminal.
- Your phone gets a notification when a session needs you and nobody is looking at it.
- The phone terminal has a row of keys for Esc, Tab, Ctrl and arrows, plus buttons you can place yourself, such as one for `git push`. You can also browse, preview and upload files.
- Agents can start other agents. An agent in your app project can ask one in your tooling project to fix the installer, read its reply and check the result. [Follow that handoff](docs/agent-orchestration.md).

<p>
  <img src="docs/demo/home.png" width="280" alt="Mimux showing a request to run cargo test and two projects with agent activity">
  <img src="docs/demo/terminal.png" width="280" alt="A phone terminal showing the source and files of the same sample project">
</p>

## Install on your computer

You need Linux (x86-64 or ARM64) with systemd, or Windows 11 (x86-64). On macOS, [build from source](docs/platform-installation.md#building-from-source).

On Linux, install a session manager first. It keeps your terminals running when Mimux restarts and lets Mimux see what your agents are doing. Setup recommends [herdr-core](docs/platform-installation.md#phone-and-desktop-prerequisites), which also opens Git, tasks and a scratch shell inside the same tab, as in the videos. If you already live in tmux, use that. On Windows, terminals are plain shells that end when Mimux stops, without agent activity or notifications.

Run the installer from a project folder, as your regular user.

**Linux**

```sh
curl -fsSL https://github.com/matheusb432/mimux/releases/latest/download/install.sh -o /tmp/mimux-install.sh
bash /tmp/mimux-install.sh
```

**Windows 11**, in PowerShell

```powershell
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass
curl.exe -fsSL https://github.com/matheusb432/mimux/releases/latest/download/install.ps1 -o "$env:TEMP\mimux-install.ps1"
& "$env:TEMP\mimux-install.ps1"
```

On Linux, the installer asks how to run your terminals and whether to add the current folder as your first project. If it says `~/.local/bin` is not on your `PATH`, add it. Then start Mimux and open it in your browser:

```sh
mimux connect
```

To look around with sample projects instead, run `mimux demo` and open the link it prints. Ctrl+C stops the demo and deletes its data. The demo doesn't run on Windows yet.

If the computer is a server you only reach over SSH, run `loginctl enable-linger` once so Mimux and its terminals keep running after you log out.

The [installation guide](docs/release-installation.md) covers checksums, offline installs and the optional Linux desktop apps.

## Pair your phone

The phone reaches your computer through [Tailscale](https://tailscale.com/download), a private network between your own devices. Mimux never opens a public address. Use Chrome on Android or an up-to-date iPhone.

1. Install Tailscale on both devices and sign in to the same network. In Tailscale's DNS settings, enable [MagicDNS and HTTPS certificates](docs/tailscale-access.md#prerequisites). On Linux, let your user manage Tailscale:

   ```sh
   sudo tailscale set --operator=$USER
   ```

2. Give Mimux a private HTTPS address, then print a pairing code.

   ```sh
   mimux tailscale enable
   mimux connect
   ```

3. Scan the QR code with your phone. Tap **Copy code**, add Mimux to your Home Screen, open it from the new icon and tap **Paste code**. The browser and the Home Screen app pair separately, so if you continue in the browser, run `mimux pair` for another code.

4. Tap your project to open its terminal. If the list is empty, choose **Add project** and enter the folder on your computer.

If the page loads but the terminal stays empty, the computer's firewall is probably blocking UDP port 7681. With ufw, run `sudo ufw allow in on tailscale0 to any port 7681 proto udp`. On Windows, use the [firewall rule](docs/platform-installation.md#platform-differences) the installer prints. For anything else, `mimux doctor` checks the setup and says how to fix each problem.

You can also use [your own HTTPS address](docs/connections.md#your-own-https-address) instead of Tailscale.

## Connect your agents

```sh
mimux agents install
```

This lets Mimux show what Claude Code and Codex are doing, and gives them tools to work with terminals and tasks. It adds hooks and MCP servers to their settings; add `--dry-run` to see the changes first. Restart any running agents afterwards. Codex asks you to trust the new hooks.

For notifications, open **Settings → System** in the Home Screen app and turn on **Push notifications on this device**.

## The other parts

| Part | What it does |
| --- | --- |
| [gtl](docs/git/git-workflows.md) | Shows, commits and pushes Git changes across your projects |
| [pwf](docs/tasks/tasks.md) | Keeps tasks as Markdown files that you and your agents can read and update |
| [mimux-gui](docs/gui.md) | A native Linux terminal for the same sessions, with an optional drop-down window on [GNOME](docs/gui/quake.md#mimux-shell) |
| [Mimo](docs/pet.md) | A Linux desktop pet that reacts to your agents |
| [Wake app](docs/android.md) | Turns an old Android 8.1 or 9 phone at home into a switch that wakes your computers |

gtl and pwf come with Mimux. The Linux desktop apps need `--desktop` when you run the installer. The wake app is built from source.

## Security

**A paired device can run commands as you and read your files.** Keep pairing links, codes and QR codes private. Each code works once and expires after 15 minutes. Revoke a lost phone in **Settings → Connections**. See the [security model](docs/security-model.md), [what Mimux sends off your computer](docs/outbound-traffic.md) and [how to report a problem](SECURITY.md).

## Start at login, update or uninstall

- `mimux autostart enable` starts Mimux when you log in. `mimux down` and `mimux up` stop and start it.
- `mimux update` installs the latest release and restarts the server. Plain shells end, so save your work first. For a source build, run `mimux down`, `just install cli`, `mimux setup` and `mimux up` from the updated checkout.
- `mimux uninstall --dry-run` shows what would be removed. [`mimux uninstall`](docs/platform-installation.md#uninstalling) removes the service, the Tailscale address and the agent hooks. It keeps your data and prints which program files to delete.

## Contributing and license

See [CONTRIBUTING.md](CONTRIBUTING.md) to build and test Mimux. It is available under the [MIT License](LICENSE).

Claude and Anthropic, OpenAI and Codex, and Ghostty are trademarks of their respective owners. Mimux is independent and unaffiliated with them.
