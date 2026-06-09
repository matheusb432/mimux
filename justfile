# mimux — Phase 0 recipes. Run `just` for the list.
set shell := ["pwsh", "-NoProfile", "-Command"]

# list recipes
default:
    @just --list

# install pinned psmux (scoop) + build/install sapp-serve
install:
    & "scripts/install.ps1"

# build the sapp-serve release binary (server/)
build:
    cargo build --release --manifest-path server/Cargo.toml

# build the Leptos client (Trunk -> client/dist/, embedded by sapp-serve)
build-client:
    trunk --config client/Trunk.toml build --release

# build caddy from source (xcaddy + pinned ddns module) -> bin/caddy.exe
build-caddy:
    & "scripts/build-caddy.ps1"

# add the hardened codex -p phone profile to ~/.codex/config.toml
codex-profile:
    & "scripts/codex-phone-profile.ps1"

# patch Tabby shell/code profiles to launch inside psmux (close Tabby first)
patch-tabby:
    & "scripts/patch-tabby.ps1"

# revert Tabby shell/code profiles to their pre-patch state (close Tabby first)
[confirm("This overwrites your live Tabby config.yaml from the latest pre-patch backup. Close Tabby first. Continue?")]
restore-tabby:
    & "scripts/restore-tabby.ps1"

# add an opt-in Tabby `psmux` profile (picker, starts in ~/projects); leaves shell/code alone
add-psmux-profile:
    & "scripts/add-psmux-profile.ps1"

# start sapp-serve on 127.0.0.1 (picker, or mirror if PSMUX_SESSION set)
up:
    & "scripts/up.ps1"

# stop sapp-serve
down:
    & "scripts/down.ps1"

# rebuild client + sapp-serve (re-embeds client/dist) and restart; stops first
# since Windows locks the running exe
rebuild-serve:
    & "scripts/down.ps1"
    trunk --config client/Trunk.toml build --release
    cargo build --release --manifest-path server/Cargo.toml
    & "scripts/up.ps1"

# assert loopback-only binding + list psmux sessions (add -Json for machine output)
status *flags:
    & "scripts/status.ps1" {{flags}}

# point the DDNS A-record at an IP (default CADDY_LAN_IP from .env)
ddns-set *flags:
    & "scripts/ddns-set.ps1" {{flags}}

# render Caddyfile + obtain the real cert (staging by default; `just cert -Prod` for production)
cert *flags:
    & "scripts/cert.ps1" {{flags}}

# render the personal Phase 1 operator runbook (live .env secrets) into gitignored secrets/
operator-runbook:
    & "scripts/operator-runbook.ps1"

# run the fast unit tests (no processes; excludes Integration-tagged tests)
test:
    & "scripts/test.ps1"

# run the live flow tests (real psmux ptys + sapp-serve; needs psmux + sapp-serve)
test-flow:
    & "scripts/test.ps1" -Flow

# run everything (unit + integration)
test-all:
    & "scripts/test.ps1" -All

# run the Rust unit tests for sapp-serve
test-rust:
    cargo test --manifest-path server/Cargo.toml

# run the Playwright browser test: drives the REAL page (menu + keystroke + no crash)
test-browser:
    & "scripts/test-browser.ps1"

# Collapse UNPUSHED commits of the repo at cwd into one (soft reset onto @{upstream}; no force-push).
[group('git')]
squash-local message *flags:
    git-tools squash-local "{{message}}" --repo "{{invocation_directory()}}" {{flags}}

# HTML preview of UNPUSHED work of the repo at cwd: commit list + per-file colored diff, offline. Read-only.
[group('git')]
squash-preview:
    git-tools squash-preview --repo "{{invocation_directory()}}" --monorepo "{{justfile_directory()}}"

# HTML diff of a <hash> vs current code (omit hash -> all unpushed work). Read-only.
[group('git')]
diff hash="":
    git-tools diff --repo "{{invocation_directory()}}" --monorepo "{{justfile_directory()}}" --base "{{hash}}"
_linker := env('USERPROFILE', env('HOME', '')) / "agent-kit" / "repo-bootstrap" / "link-claude-skills.ps1"

# One-time repo setup: link .claude/skills -> .agents/skills so Claude Code sees cross-agent skills.
bootstrap *flags:
    if (Test-Path "{{_linker}}") { & "{{_linker}}" -Repo "{{justfile_directory()}}" {{flags}} } else { [Console]::Error.WriteLine("deploy the helper first: dotfiles 'just sync-agent-kit'"); exit 1 }
