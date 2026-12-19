# Install Mimux from a release

Use a regular account on a [supported host](platform-installation.md#installing). Save the installer from the [GitHub Release](https://github.com/matheusb432/mimux/releases) and review it before running it. The downloads are unsigned. The installer checks the archive against the release's `SHA256SUMS` before replacing programs. A checksum catches corruption, but anyone who can replace both files can supply a matching checksum. Use a source you trust.

## Linux

Use Bash, GNU coreutils, tar, gzip and curl. Run the script from your first project's folder so [setup](platform-installation.md#setup) can offer to add it.

```sh
bash ~/Downloads/install.sh
export PATH="$HOME/.local/bin:$PATH"
mimux up
mimux doctor
```

Add that export to your shell startup file if the directory is missing from your usual path. The installer writes programs to `~/.local/bin` and the [Neovim plugin](agents/tasks/nvim.md) to `$XDG_DATA_HOME/pwf/runtime` (normally `~/.local/share/pwf/runtime`).

For the native terminal and Mimo, use `bash ~/Downloads/install.sh --desktop` in place of the first command. In a GNOME session this also runs `gnome-extensions install --force` for [Mimux Shell](gui/quake.md#mimux-shell). Check the [desktop prerequisites](platform-installation.md#installing) first.

## Windows 11

Run the downloaded script in PowerShell. If Windows marks it as downloaded from the internet, review the file before using `Unblock-File .\install.ps1`. Follow your organization's script execution policy.

```powershell
.\install.ps1
mimux up
mimux doctor
```

The installer writes to `%LOCALAPPDATA%\Programs\mimux` and adds that folder to the current PowerShell session and user PATH. Reopen other terminals to pick up the change. For phone terminals the installer prints an example firewall rule. Check the port and network profile with `mimux doctor` before running that rule in administrator PowerShell.

## Choose a release or use local files

By default both scripts fetch the latest stable release. Use `--version X.Y.Z` or `-Version X.Y.Z` for a specific version. With `GITHUB_TOKEN` set, they read the release through GitHub's API. This mode also requires Python 3 on Linux.

For a draft or offline install, download the installer, `SHA256SUMS`, the core archive for your host and the desktop archive if desired into the same folder. For example, with an authenticated GitHub CLI, replace `vX.Y.Z` with the selected tag and run one of the following.

```sh
gh release download vX.Y.Z --repo matheusb432/mimux --dir release --pattern install.sh --pattern SHA256SUMS --pattern "mimux-*-$(uname -m)-unknown-linux-gnu.tar.gz"
bash release/install.sh --from release
```

```powershell
gh release download vX.Y.Z --repo matheusb432/mimux --dir release --pattern install.ps1 --pattern SHA256SUMS --pattern 'mimux-*-x86_64-pc-windows-msvc.zip'
.\release\install.ps1 -From release
```

The source can also be a trusted HTTPS directory containing those files. These explicit sources receive no GitHub token.

## Upgrade

Save your work and run `mimux update` from a terminal outside Mimux. It checks the downloads, stops the server, replaces the programs, runs setup and starts the server again. Plain shell sessions end when the server stops. Use `mimux update X.Y.Z` for a specific release or `mimux update --from release` for the downloaded folder above. Check `mimux --version` and `mimux status` afterward.

## Remove the programs

Run [`mimux uninstall`](platform-installation.md#uninstalling) first to remove service registration and integrations. That guide covers optional data removal and remaining files, including firewall rules. Close running Mimux programs. Check that the files below belong to this installation before deleting them.

- On Linux, remove `mimux`, `mimux-server`, `git-tools`, `gtl`, `pwf`, `pwf-nvim`, `pwf-mcp` and any installed `mimux-gui` and `mimux-pet` from `~/.local/bin`. Remove the plugin runtime directory above and its Neovim configuration. If you installed Mimux Shell, use `gnome-extensions uninstall mimux-shell@mimux.github.io`.
- On Windows, delete `%LOCALAPPDATA%\Programs\mimux` and remove that entry from your user Path in **Edit environment variables for your account**.
