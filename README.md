# Mimux

Mimux is a Linux phone terminal and file viewer. The server stays bound to loopback, serves its embedded browser client, and can be exposed privately to a phone through an optional Tailscale Serve mapping.

## Install

Mimux currently supports Linux and requires Rust/Cargo, `tmux`, and a supported native user-service manager. The eventual crates.io installation command is:

```sh
cargo install mimux --locked
```

The crates.io release is not published yet. From a source checkout, build the embedded browser client and install the same package with:

```sh
just install
```

The package installs matching `mimux`, `mimux-server`, and `mimux-migrator` executables. Run setup once after installation:

```sh
mimux setup
mimux up
mimux status
```

`mimux setup` validates the installed executable versions and `tmux`, migrates the application database, writes the TOML configuration, and registers a stopped user service. It does not start Mimux, enable autostart, install Tailscale, or change Tailscale configuration.

## Configuration

The Linux configuration file is `~/.config/mimux/config.toml` by default:

```toml
[server]
port = 7681
```

Set `MIMUX_CONFIG` to use another file. The server port resolves in this order:

1. `--port`
2. `MIMUX_PORT`
3. `server.port` in the TOML file
4. `7681`

Run `mimux setup` again after changing the installed version or service configuration. Setup is repeatable and leaves the service stopped if migration or registration fails; fix the reported cause and rerun it.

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

Upgrade an installed release with:

```sh
mimux down
cargo install mimux --locked
mimux setup
mimux up
```

Mimux relies on Cargo for binary replacement and SQLx for transactional migrations. It does not maintain a second binary store, self-update, or implement application-level database rollback.

## Phone access through Tailscale

Tailscale is optional and remains user-managed. After installing and authenticating your devices in the same tailnet, enable only the Mimux HTTPS mapping:

```sh
mimux tailscale enable
mimux tailscale status
```

Open the printed HTTPS URL on the phone. See [Private Mimux access with Tailscale](docs/tailscale-access.md) for tailnet prerequisites, safety boundaries, and troubleshooting.
