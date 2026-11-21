# Data export and import

gtl's projects and diff history live in Mimux's database, so Mimux's snapshot carries them:

```bash
mimux data export --to ~/mimux-snapshot
mimux data import --from ~/mimux-snapshot
```

The snapshot contains application data, not your Git repositories. Project source paths stay
as saved; the receiving machine needs the repositories at those paths.

The snapshot also carries gtl's `config.toml`, and importing it replaces the receiving machine's
settings file; a snapshot taken without one leaves that machine's settings as they are.
