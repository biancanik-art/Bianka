#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --locked
cargo test --locked --all-targets
printf '%s\n' 'Build and tests complete: target/release/bianka'
