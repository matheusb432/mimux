# Data export and import

gtl's projects and diff history live in Mimux's database, so Mimux's snapshot carries them:

```bash
mimux data export --to ~/mimux-snapshot
mimux data import --from ~/mimux-snapshot
```

The snapshot stores application data and saved project paths. The receiving machine needs its own copies of the Git repositories at those paths.

If the snapshot includes gtl's `config.toml`, importing it replaces the receiving machine's settings file. Otherwise the import keeps the local gtl settings.
