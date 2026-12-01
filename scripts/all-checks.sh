#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all --check

# By convention, production code lives in src/ and tests live in tests/.
for dir in src tests; do
  find "$dir" -name '*.rs' -type f -exec awk 'NF && $1 !~ /^\/\// {n++} END {print n+0}' {} + |
    awk -v dir="$dir" '{n+=$1} END {printf "%s: %d nonblank, non-comment Rust lines\n", dir, n}'
done

cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
