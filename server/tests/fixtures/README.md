# Adapter fixtures

Real, **synthetic-content** agent session captures used as golden inputs for the
per-agent adapter tests (R1). Captured by the R0 feasibility spike
(`docs/superpowers/plans/2026-06-05-r0-agent-structure-feasibility-spike.md`).

- `claude/` — slices of `~/.claude/projects/<cwd>/<uuid>.jsonl`
- `codex/`  — slices of `~/.codex/sessions/.../rollout-*.jsonl`

Rules:
- Only synthetic/benign content (toy scratch repo). Never commit real project
  conversation, secrets, absolute personal paths, or tokens.
- One file per scenario; name `<scenario>.ndjson` (one JSON object per line).
