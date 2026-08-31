# Mimux

Mimux is a phone terminal and file viewer hosted on Linux, macOS, or Windows 11. The server stays bound to loopback, serves its embedded browser client, and can be exposed privately to a phone through an optional Tailscale Serve mapping.

## Install

Mimux requires Rust/Cargo. It uses a systemd user service on Linux, a LaunchAgent on macOS, and a current-user scheduled task on Windows 11. None of those paths requires administrator privileges for routine setup or lifecycle commands. `tmux` remains optional for persistent terminal sessions; new installations use direct shells by default. The eventual crates.io installation command is:

```sh
cargo install mimux --locked
```

The crates.io release is not published yet. From a source checkout, build the embedded browser client and install the same package with:

```sh
just cli update
```

The package installs matching `mimux` and `mimux-server` executables. Run setup once after installation:

```sh
mimux setup
mimux up
mimux status
```

`mimux setup` validates the installed server version, writes the TOML configuration, and registers a stopped user service. It validates `tmux` only when an existing database selects the persistent tmux lifecycle. The server creates and migrates the application database on startup. Setup does not start Mimux, enable autostart, install Tailscale, or change Tailscale configuration.

## Configuration

The configuration file uses the platform user-configuration directory. Common defaults are `~/.config/mimux/config.toml` on Linux, `~/Library/Application Support/mimux/config.toml` on macOS, and `%APPDATA%\mimux\config.toml` on Windows:

```toml
[server]
port = 7681
```

Set `MIMUX_CONFIG` to use another file. The server port resolves in this order:

1. `--port`
2. `MIMUX_PORT`
3. `server.port` in the TOML file
4. `7681`

Run `mimux setup` again after changing the installed version or service configuration. Setup is repeatable; fix any reported validation or registration failure and rerun it.

## Service lifecycle

Start and stop Mimux explicitly:

```sh
mimux up
mimux down
```

Autostart is disabled by default and is controlled separately:

```sh
mimux autostart enable
mimux autostart disable
```

The same autostart control is available under Settings > System. That screen also selects direct-shell or persistent tmux lifecycle for project terminals. Existing databases keep their current shell lifecycle during migration.

Upgrade an installed release with:

```sh
mimux down
cargo install mimux --locked
mimux setup
mimux up
```

Mimux relies on Cargo for binary replacement and SQLx for transactional migrations. It does not maintain a second binary store, self-update, or implement application-level database rollback.

See [Platform installation and lifecycle](docs/platform-installation.md) for native registration, data and log locations, and macOS/Windows smoke-test checklists.

## Phone access through Tailscale

Tailscale is optional and remains user-managed. After installing and authenticating your devices in the same tailnet, enable only the Mimux HTTPS mapping:

```sh
mimux tailscale enable
mimux tailscale status
```

Open the printed HTTPS URL on the phone. See [Private Mimux access with Tailscale](docs/tailscale-access.md) for tailnet prerequisites, safety boundaries, and troubleshooting.
