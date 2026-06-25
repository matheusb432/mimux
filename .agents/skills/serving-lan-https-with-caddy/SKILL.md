---
name: serving-lan-https-with-caddy
description: Use in mimux when debugging or changing Caddy/DDNS LAN HTTPS serving, ACME DNS-01 certs, caddy-up/caddy-down, UFW/firewall access, or the phone URL not loading despite a valid certificate.
---

# Serving LAN HTTPS With Caddy

## Overview

This repo's Caddy layer has two separate jobs: obtain/check a DDNS DNS-01 certificate, and keep a persistent LAN HTTPS reverse proxy running for the phone. A valid cert does not mean the page is being served.

Core rule: prove the whole path, not just the certificate.

## When To Use

Use when touching `just cert`, `just caddy-up`, `just up`, `config/Caddyfile.tmpl`, DDNS, Caddy storage under `secrets/caddy-data`, UFW/firewall rules, or the public phone URL.

Do not use this for the loopback-only `sapp-serve` internals unless the issue crosses the Caddy boundary.

## Checks

| Claim | Check |
|---|---|
| DNS points at this box | `getent hosts "$DDNS_DOMAIN.ddns.example"` matches `CADDY_LAN_IP` |
| cert exists | `just cert --prod` ends with `present and unexpired` |
| Caddy is serving | `just caddy-status` sees `CADDY_LAN_IP:CADDY_PORT` |
| app is reachable locally | `curl -fsS -I "https://$host:$CADDY_PORT/"` returns `HTTP/2 200` |
| phone can reach it | UFW allows TCP `CADDY_PORT` from the LAN subnet |

## Known Failure Modes

- `just cert --prod` starts Caddy only long enough to obtain/check the certificate, then stops it.
- DNS-01 does not require port 80, but Caddy can still try an HTTP redirect listener unless the global Caddyfile has `auto_https disable_redirects`.
- `caddy start` may not survive an agent/harness command session; prefer the repo's `just caddy-up`, which runs Caddy durably and waits for the listener.
- Local `curl` can pass while the phone fails if UFW blocks LAN ingress. Check `sudo ufw status verbose`.
- `sapp-serve` must remain loopback-only; Caddy is the only LAN-facing process.

## Workflow

1. Read `.env` values with `scripts/_env.sh`; never print `DDNS_TOKEN`.
2. Run `just up` for the full path: tests, Caddy build, DDNS, cert, `sapp-serve`, Caddy, smoke.
3. If debugging manually, keep lower-level commands in order: `just ddns-set`, `just cert --prod`, `just serve rebuild`, `just caddy-up`, `just caddy-status`.
4. Verify listener and response with `ss -ltnp` and `curl -fsS -I`.
5. If the phone still fails after local HTTPS works, check UFW, phone Wi-Fi subnet, guest/client isolation, VPN, and private relay.

## Common Mistakes

- Treating harmless Caddy storage-cleaning logs as failure.
- Declaring success after cert acquisition without checking persistent serving.
- Opening broad firewall rules instead of limiting to the LAN subnet where possible.
- Exposing `sapp-serve` directly on the LAN instead of keeping it behind Caddy.
