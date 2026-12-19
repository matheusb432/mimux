# Security

## Report a vulnerability

On the Mimux repository on GitHub, choose **Security and quality → Report a vulnerability** to send a [private vulnerability report](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/report-privately) to the maintainers. If the button is unavailable, open an issue asking for a private contact. Keep vulnerability details out of public discussions.

Include the affected version (`mimux --version`), operating system, how you connected, steps to reproduce and what access the problem allowed. Remove credentials, pairing codes and private files from examples and logs.

## Review access

- The [security model](docs/security-model.md) explains what pairing grants, which computers a device can reach and who can use the wake relay.
- [Pairing and revocation](docs/connections.md#addresses-and-trust) explains which clients can reach your workspace and how to disconnect them.
- [Device passcodes](docs/connections.md#devices-with-a-passcode) can protect a shared phone.
- [Outbound traffic](docs/outbound-traffic.md) describes which features contact other services and what they send.
