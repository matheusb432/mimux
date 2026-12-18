# Mimux

Mimux is a phone terminal and file viewer hosted on your computer. Start a build at your desk, check its output from your phone, and answer a Claude Code or Codex permission request without going back to your keyboard.

<p>
  <img src="docs/demo/home.png" width="280" alt="Mimux showing a request to run cargo test and two projects with agent activity">
  <img src="docs/demo/terminal.png" width="280" alt="A phone terminal showing the source and files of the same sample project">
</p>

The server runs under your account and serves the web app. Your phone needs a browser that supports WebTransport, the connection Mimux uses to stream terminals. You can add the app to your Home Screen.

## Choose what to install

| Component | Where it runs | What it does |
| --- | --- | --- |
| `mimux` and `mimux-server` | Linux and Windows 11, with a macOS source build | Host the web app, run terminals and serve files |
| [gtl](docs/git/installation-and-update.md) and [pwf](docs/tasks/installation-and-update.md) | Linux today, also planned for Windows 11 | Manage Git projects and Markdown tasks |
| [mimux-gui](docs/gui.md), [Mimux Shell](docs/gui/quake.md#mimux-shell) and [Mimo](docs/pet.md) | Linux | Use the native terminal, dock it on GNOME or show agent activity with a desktop pet |
| [Android app](docs/android.md) | Android 8.1 or 9, built from source | Wake computers from a phone on your home network |

For persistent sessions and agent activity, install tmux or herdr-core on Linux or macOS before setup. Windows uses plain shells. See [platform requirements](docs/platform-installation.md) for details.

## Install on your computer

The first installers will ship through GitHub Releases. For now, [build from source](docs/platform-installation.md#building-from-source) and run `just install cli` in the checkout.

When the installers are available, download the script for your computer from **Releases** in this repository. Run it from the download folder as your regular user.

| System | Planned installer command |
| --- | --- |
| Linux (x86-64 or ARM64) | `bash ./install.sh` |
| Windows 11 (x86-64), in PowerShell | `.\install.ps1` |

To try the web app with sample projects before connecting your phone, run `mimux demo`. Open the printed link in a private browser window on this computer. Press Ctrl+C in the terminal to stop the demo and discard its data.

## Pair your phone

1. [Set up Tailscale](docs/tailscale-access.md#prerequisites) on both devices. Sign in to the same private network and enable MagicDNS (automatic device names) and HTTPS certificates. Your computer needs permission to configure Tailscale Serve.

2. From your project folder, name the computer and start Mimux. Replace `desk` with the name you want to see on your phone.

   ```sh
   mimux setup --name desk
   mimux up
   ```

   If setup asks, choose how to run terminals and type `yes` to add your current folder as a project. With tmux or herdr-core, your sessions survive a server restart. Plain shells end when the server stops.

3. Give devices on your Tailscale network a private HTTPS address for Mimux and open Connections.

   ```sh
   mimux tailscale enable
   mimux connect
   ```

4. Scan the QR code with your phone. Copy the six-digit code, add Mimux to your Home Screen, then open it from the new icon and paste the code. The browser and Home Screen app pair separately. If you used the code in the browser, run `mimux pair` for a fresh one.

5. Check that your phone appears in Connections on the computer. Open a project on your phone and select a terminal. If the page loads but the terminal stalls, check [UDP port 7681](docs/connections.md#webtransport-streams) on the computer's Tailscale interface.

Run [`mimux doctor`](docs/platform-installation.md#checking-the-setup) if setup fails. For one computer on a trusted private network, you can also [use Caddy with your own HTTPS certificate](docs/connections.md#your-own-https-address).

## After pairing

- Run `mimux autostart enable` to start Mimux at login. Use `mimux down` and `mimux up` to stop and start it yourself.
- [Connect Claude Code or Codex](docs/README.md#connect-claude-code-or-codex) to see activity and give agents terminal and task tools through the Model Context Protocol (MCP).
- Browse the [guides](docs/README.md) for configuration, desktop features and troubleshooting.

## Security

**A paired device can run commands as you and read your files.** Keep pairing links, codes and QR codes private. Each code works once and expires after 15 minutes. Revoke a lost phone in **Settings → Connections**. See [security and reporting](SECURITY.md).

## Upgrade or uninstall

Release installs will support `mimux update`. For a source install, stop Mimux with `mimux down`, rebuild from the updated checkout with `just install cli`, then run `mimux setup` and `mimux up`.

Run `mimux uninstall --dry-run` to preview removal. [`mimux uninstall`](docs/platform-installation.md#uninstalling) removes the service, Mimux's Tailscale mapping and agent registrations. It keeps your data and prints the executable paths for you to delete.

## Contributing and license

See [CONTRIBUTING.md](CONTRIBUTING.md) for the build and test workflow. Mimux is available under the [MIT License](LICENSE).

Claude and Anthropic, OpenAI and Codex, and Ghostty are trademarks of their respective owners. Mimux is independent and unaffiliated with them.
