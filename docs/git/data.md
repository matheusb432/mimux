# Data export and import

gtl's projects and diff history live in Mimux's database, so Mimux's snapshot carries them:

```bash
mimux data export --to ~/mimux-snapshot
mimux data import --from ~/mimux-snapshot
```

The snapshot contains application data, not your Git repositories. Project source paths stay
as saved; the receiving machine needs the repositories at those paths.

The snapshot leaves out gtl's `config.toml` and this box's default project scope; copy
`~/.config/git-tools/config.toml` yourself to move settings.
