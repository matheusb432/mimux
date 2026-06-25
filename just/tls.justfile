set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

# build caddy from source (xcaddy + pinned ddns module)
build-caddy:
    cargo run --quiet -p xtask -- tls build-caddy

# start/reload Caddy as the LAN HTTPS reverse proxy for sapp-serve (platform dispatch is inside the verb)
up:
    cargo run --quiet -p xtask -- tls up

# stop the LAN HTTPS reverse proxy (platform dispatch is inside the verb)
down:
    cargo run --quiet -p xtask -- tls down

# check the LAN HTTPS reverse proxy listener; exits 3 when not listening (platform dispatch is inside the verb)
status:
    cargo run --quiet -p xtask -- tls status

# render Caddyfile + obtain the real cert (staging by default; `just tls cert --prod` for production)
cert *flags:
    cargo run --quiet -p xtask -- tls cert {{flags}}

# point the DDNS A-record at an IP (default CADDY_LAN_IP from .env)
ddns-set *flags:
    cargo run --quiet -p xtask -- tls ddns-set {{flags}}

# render the personal Phase 1 operator runbook (live .env secrets) into gitignored secrets/
operator-runbook:
    cargo run --quiet -p xtask -- tls operator-runbook

# run Rust unit tests for the tls domain and its foundations (env, caddy)
test:
    cargo test --quiet -p xtask commands::tls:: caddy:: env::
