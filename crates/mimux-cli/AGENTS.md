# CLI boundaries

Parse all arguments before taking any action. Read configuration and connection settings in the CLI shell.
Use `mimux-client` for authenticated resource RPCs and `mimux-native-service` for service lifecycle.
Resource API commands use RPCs without starting the service or reading database rows directly.
Close and drain one-shot streams before the runtime exits, including failed reads and cancellation.

## Configuration and requests

- Use `directories::BaseDirs` consistently with the server's data root; `ProjectDirs` adds unwanted nesting on Windows.
- Validate TOML before configuration-dependent actions; keep `up` and `down` usable through the registered service when configuration is broken.
- Preserve port precedence: flag, environment, configuration, default; installed commands do not load dotenv files.
- Decode resource JSON and local domain values before reading configuration, loading credentials or connecting. Reject unknown fields.
- Use structured `ErrorReason` details for RPC failures and preserve callers' observed values and revisions under [the concurrency contract](../../docs/cli-api.md#concurrency-and-verification).

## Effects and output

- Keep setup/startup independent of Tailscale inspection and mutation; enabling Serve does not start the server.
- Keep Tailscale enable/status/disable explicit; do not install or authenticate Tailscale, invoke `sudo`, create auth keys, change tailnet policy, or enable Funnel.
- Change the Mimux-owned HTTPS root handler without resetting Serve or changing unrelated handlers, ports, or named Services; preserve [ownership checks](src/tailscale.rs).
- Write status reports to stdout, including JSON for expected inactive, conflict and unavailable states. Send diagnostics for failed actions and unexpected errors to stderr.
- Return the resulting typed Tailscale status for JSON actions, including conflict and unavailable outcomes.
- Keep portable-data stdout empty and progress on stderr; preserve report schema versions and exit classifications from source and tests.
- Keep health and Serve classification tests effect-free; run lifecycle smoke checks on disposable hosts as [Verification](../../docs/agents/verification.md#native-platforms) describes.

[CLI work](../../docs/agents/cli.md) maps commands and describes lifecycle, settings, and portable-data contracts.
