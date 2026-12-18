# Security

## Report a vulnerability

Use GitHub's [private vulnerability reporting](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/report-privately) for this repository. If the reporting button is unavailable, ask for a private contact in an issue and keep the vulnerability details out of the public discussion.

Include the affected version (`mimux --version`), operating system, how you connected, steps to reproduce and what access the problem allowed. Remove credentials, pairing codes and private files from examples and logs.

## Review access

- [Pairing and revocation](docs/connections.md#addresses-and-trust) explains which clients can reach your workspace and how to disconnect them.
- [Device passcodes](docs/connections.md#devices-with-a-passcode) can protect a shared phone.
- [Outbound traffic](docs/outbound-traffic.md) describes which features contact other services and what they send.
