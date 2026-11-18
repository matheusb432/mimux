set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

# Check that gtl-parser's diff parsing builds for wasm32 without its Tree-sitter grammars.
[group('git')]
check-wasm:
    @cargo check --locked -p gtl-parser --no-default-features --target wasm32-unknown-unknown
