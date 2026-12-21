# Mimux

Mimux is a **terminal-based agentic development environment (ADE)**. Run Claude Code or Codex in project terminals, delegate work across repositories and inspect the resulting Git changes. Pick up the same sessions on your phone to follow a build or answer a permission request away from your desk.

[Install Mimux](#install-on-your-computer) · [Pair your phone](#pair-your-phone) · [Explore the architecture](docs/architecture.md) · [All guides](docs/README.md)

| [![Orchestrating agents across projects](docs/demo/agents.jpg)](docs/demo/agents.mp4) | [![Switch between phone and desktop](docs/demo/mimux.jpg)](docs/demo/mimux.mp4) | [![Push a commit from your phone](docs/demo/controls.jpg)](docs/demo/controls.mp4) |
| :---: | :---: | :---: |
| [▶ Across projects · 0:53](docs/demo/agents.mp4) | [▶ Switch devices · 0:38](docs/demo/mimux.mp4) | [▶ Git controls · 0:58](docs/demo/controls.mp4) |

## Coordinate agents across projects

Your app builds, but the installer fails. In the first demo, an agent in the app project asks an agent in the tooling project to fix the installer. The first agent reads the reply, runs the installed app and records the result in the task. You can open either terminal to see what happened.

[Follow the illustrated handoff](docs/agent-orchestration.md) or [see how agents use terminal and task tools](docs/architecture.md).

## Try it on your computer

With Mimux installed, run `mimux demo` and open the printed link in a private browser window on your computer. Explore the sample projects and terminals before pairing a phone. Press Ctrl+C in the terminal to stop the demo and discard its data.

<p>
  <img src="docs/demo/home.png" width="280" alt="Mimux showing a request to run cargo test and two projects with agent activity">
  <img src="docs/demo/terminal.png" width="280" alt="A phone terminal showing the source and files of the same sample project">
</p>

Mimux runs under your account and serves a web app you can add to your phone's Home Screen. Your browser needs WebTransport to stream terminals.

## Choose what to install

| Component | Where it runs | What it does |
| --- | --- | --- |
| `mimux` and `mimux-server` | Linux and Windows 11, with a macOS source build | Host the web app, run terminals and serve files |
| [gtl](docs/git/installation-and-update.md) and [pwf](docs/tasks/installation-and-update.md) | Linux and Windows 11 | Manage Git projects and Markdown tasks |
| [mimux-gui](docs/gui.md), [Mimux Shell](docs/gui/quake.md#mimux-shell) and [Mimo](docs/pet.md) | Linux | Use the native terminal, dock it on GNOME or show agent activity with a desktop pet |
| [Android app](docs/android.md) | Android 8.1 or 9, built from source | Wake computers from a phone on your home network |

For persistent sessions and agent activity, install tmux or herdr-core on Linux or macOS before setup. Windows uses plain shells. See [platform requirements](docs/platform-installation.md) for details.

## Install on your computer

Download the installer for your computer from [GitHub Releases](https://github.com/matheusb432/mimux/releases). Open a terminal in your project folder and run the script as your regular user. Adjust the path if you saved it elsewhere.

| System | Installer command |
| --- | --- |
| Linux (x86-64 or ARM64) | `bash ~/Downloads/install.sh` |
| Windows 11 (x86-64), in PowerShell | `& "$HOME\Downloads\install.ps1"` |

The installer runs `mimux setup` and names the computer after its hostname. On Linux, choose how to run terminals and type `yes` to add your current folder as a project. Add `~/.local/bin` to your `PATH` if needed. With tmux or herdr-core, sessions survive a server restart. Plain shells end when the server stops.

See the [installation guide](docs/release-installation.md) for the optional Linux desktop tools, unsigned Windows downloads and offline installs. You can also [build from source](docs/platform-installation.md#building-from-source).

## Pair your phone

1. [Set up Tailscale](docs/tailscale-access.md#prerequisites) on both devices. Sign in to the same private network and enable MagicDNS (automatic device names) and HTTPS certificates. Your computer needs permission to configure Tailscale Serve.

2. To rename the computer, run `mimux setup --name desk` from your project folder, replacing `desk` with the name you want. Start the server with `mimux up`. On Windows, follow the [firewall instructions](docs/platform-installation.md#platform-differences) for terminal traffic.

3. Give devices on your Tailscale network a private HTTPS address for Mimux and open Connections.

   ```sh
   mimux tailscale enable
   mimux connect
   ```

4. Scan the QR code with your phone. Copy the six-digit code, add Mimux to your Home Screen, then open it from the new icon and paste the code. The browser and Home Screen app pair separately. If you used the code in the browser, run `mimux pair` for a fresh one.

5. Check that your phone appears in Connections on the computer. If your project list is empty, choose **Add project → New project…** on the phone and enter the folder on your computer. Open the project and select a terminal. If the page loads but the terminal stalls, check [UDP port 7681](docs/connections.md#webtransport-streams) on the computer's Tailscale interface.

Run [`mimux doctor`](docs/platform-installation.md#checking-the-setup) if setup fails. For one computer on a trusted private network, you can also [use Caddy with your own HTTPS certificate](docs/connections.md#your-own-https-address).

## After pairing

- Run `mimux autostart enable` to start Mimux at login. Use `mimux down` and `mimux up` to stop and start it yourself.
- [Connect Claude Code or Codex](docs/README.md#connect-claude-code-or-codex) to see activity and give agents terminal and task tools through the Model Context Protocol (MCP).
- Browse the [guides](docs/README.md) for configuration, desktop features and troubleshooting.

## Security

**A paired device can run commands as you and read your files.** Keep pairing links, codes and QR codes private. Each code works once and expires after 15 minutes. Revoke a lost phone in **Settings → Connections**. See [security and reporting](SECURITY.md).

## Upgrade or uninstall

For a release install, run `mimux update`. It restarts the server, so save work in plain shells first. For a source install, stop Mimux with `mimux down`, rebuild from the updated checkout with `just install cli`, then run `mimux setup` and `mimux up`.

Run `mimux uninstall --dry-run` to preview removal. [`mimux uninstall`](docs/platform-installation.md#uninstalling) removes the service, Mimux's Tailscale mapping and agent registrations. It keeps your data and prints the executable paths for you to delete.

## Contributing and license

See [CONTRIBUTING.md](CONTRIBUTING.md) for the build and test workflow. Mimux is available under the [MIT License](LICENSE).

Claude and Anthropic, OpenAI and Codex, and Ghostty are trademarks of their respective owners. Mimux is independent and unaffiliated with them.
