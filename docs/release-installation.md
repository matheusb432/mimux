# Install Mimux from a release

The [README](../README.md#install-on-your-computer) has the short version. This page covers what the installer changes, the Linux desktop apps, choosing a version, installing offline, and removing Mimux. Check that your computer is [supported](platform-installation.md#installing) first.

The downloads are unsigned. The installer checks each archive against the release's `SHA256SUMS` before it replaces anything. That catches a damaged download, but not one from someone who can replace both files, so download only from a source you trust.

## Linux

You need Bash, GNU coreutils, tar, gzip and curl. Download `install.sh` from [GitHub Releases](https://github.com/matheusb432/mimux/releases), read it, and run it as your regular user from the folder of your first project, which [setup](platform-installation.md#setup) offers to add.

```sh
bash ~/Downloads/install.sh
export PATH="$HOME/.local/bin:$PATH"
mimux up
mimux doctor
```

If `~/.local/bin` isn't usually on your `PATH`, add the `export` line to your shell's startup file. The programs go to `~/.local/bin`, and the [Neovim plugin](tasks/installation-and-update.md#neovim) to `~/.local/share/pwf/runtime`.

On a computer you only reach over SSH, also [keep Mimux running after you log out](platform-installation.md#keep-mimux-running-after-you-log-out).

### Linux desktop apps

To include the native terminal and Mimo, the desktop pet, check their [requirements](platform-installation.md#installing) and run:

```sh
bash ~/Downloads/install.sh --desktop
```

In a GNOME session this also installs [Mimux Shell](gui/quake.md#mimux-shell), the GNOME extension that docks the terminal.

## Windows 11

Download `install.ps1` from [GitHub Releases](https://github.com/matheusb432/mimux/releases) and read it. Windows blocks scripts by default. Allow them for this PowerShell window only, then run the installer from the folder you saved it in:

```powershell
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass
.\install.ps1
mimux up
mimux doctor
```

If your organization manages the script policy, that first command may have no effect. Ask whoever manages it.

The programs go to `%LOCALAPPDATA%\Programs\mimux`, which the installer adds to your `PATH`. Reopen other terminals to pick up the change. If `mimux doctor` says the server isn't running right after `mimux up`, run it again. Only one Windows account per computer can have Mimux installed. Phone terminals also need a [firewall rule](platform-installation.md#platform-differences).

## Choose a version

The installer uses the latest stable release. For another one, pass `--version X.Y.Z` on Linux or `-Version X.Y.Z` on Windows.

If `GITHUB_TOKEN` is set, the installer reads the release through GitHub's API, which on Linux also needs Python 3.

## Install offline

Put the installer, `SHA256SUMS`, the archive for your computer and, if you want it, the desktop archive in one folder. With the GitHub CLI, replace `vX.Y.Z` with the release tag and run one of these.

```sh
gh release download vX.Y.Z --repo matheusb432/mimux --dir release --pattern install.sh --pattern SHA256SUMS --pattern "mimux-*-$(uname -m)-unknown-linux-gnu.tar.gz"
bash release/install.sh --from release
```

```powershell
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass
gh release download vX.Y.Z --repo matheusb432/mimux --dir release --pattern install.ps1 --pattern SHA256SUMS --pattern 'mimux-*-x86_64-pc-windows-msvc.zip'
.\release\install.ps1 -From release
```

`--from` also takes an HTTPS address that serves the same files. Your GitHub token isn't sent there.

## Update

Save your work and run `mimux update` in a terminal outside Mimux. It checks the download, stops Mimux, replaces the programs and starts it again. Plain shells end when it stops. Use `mimux update X.Y.Z` for a specific release or `mimux update --from release` for a downloaded folder.

## Remove the programs

1. Run [`mimux uninstall`](platform-installation.md#uninstalling), which removes the service and integrations and can delete your data.
2. Close any Mimux programs still running.
3. Delete the programs.

   - On Linux, delete `mimux`, `mimux-server`, `git-tools`, `gtl`, `pwf`, `pwf-nvim`, `pwf-mcp` and, if installed, `mimux-gui` and `mimux-pet` from `~/.local/bin`. Delete `~/.local/share/pwf/runtime` and its Neovim configuration. For Mimux Shell, run `gnome-extensions uninstall mimux-shell@mimux.github.io`.
   - On Windows, delete `%LOCALAPPDATA%\Programs\mimux` and remove it from your user Path in **Edit environment variables for your account**.
