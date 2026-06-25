set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

# add the hardened codex -p phone profile to ~/.codex/config.toml
codex-profile:
    cargo run --quiet -p xtask -- agent codex-profile

# One-time repo setup: link .claude/skills -> .agents/skills so Claude Code sees cross-agent skills.
bootstrap:
    mkdir -p .claude
    if [ -e .claude/skills ] && [ ! -L .claude/skills ]; then echo ".claude/skills exists and is not a symlink" >&2; exit 1; fi
    rm -f .claude/skills
    ln -s ../.agents/skills .claude/skills
    echo "linked .claude/skills -> .agents/skills"

# run Rust unit tests for the agent domain
test:
    cargo test --quiet -p xtask agent::
