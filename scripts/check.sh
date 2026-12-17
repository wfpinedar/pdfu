#!/usr/bin/env bash
# Ejecuta en local las mismas comprobaciones que la CI.
# Uso: scripts/check.sh            (rápido: fmt, clippy, tests, docs)
#      scripts/check.sh --full     (además cargo-deny)
set -euo pipefail
cd "$(dirname "$0")/.."

export RUSTFLAGS="${RUSTFLAGS:--D warnings}"
export RUSTDOCFLAGS="${RUSTDOCFLAGS:--D warnings}"

step() { printf '\n\033[1;34m==> %s\033[0m\n' "$*"; }

step "rustfmt";  cargo fmt --all --check
step "clippy";   cargo clippy --workspace --all-targets --locked
step "tests";    cargo test --workspace --locked
step "docs";     cargo doc --workspace --no-deps --locked

if [[ "${1:-}" == "--full" ]]; then
  step "cargo-deny"; cargo deny check
fi

printf '\n\033[1;32mTodo en orden.\033[0m\n'
