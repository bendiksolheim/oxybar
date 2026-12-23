set shell := ["bash", "-euo", "pipefail", "-c"]

# Everything but main.rs and the FFI crate, which only runs in a GUI session (see CLAUDE.md)
cov_scope := "--workspace --all-features --exclude oxybar-macos --exclude oxybar --ignore-filename-regex 'src/main\\.rs$'"

default: check

# Everything CI checks
check: check-core check-macos

# fmt check, then clippy, tests and the 100 % line-coverage gate for the core. Runs on Linux too
check-core:
    cargo fmt --all --check
    cargo clippy -p oxybar-core --all-targets --all-features -- -D warnings
    cargo test -p oxybar-core --all-features
    just cov

# clippy for the crates that need macOS. They have no tests (see CLAUDE.md)
check-macos:
    cargo clippy -p oxybar-macos -p oxybar --all-targets --all-features -- -D warnings

fmt:
    cargo fmt --all

test:
    cargo test --workspace --all-features

# The 100 % line-coverage gate
cov:
    cargo llvm-cov {{cov_scope}} --fail-under-lines 100 --show-missing-lines

# HTML coverage report in target/llvm-cov/html
cov-html:
    cargo llvm-cov {{cov_scope}} --html

# Run the bar (needs a GUI session)
run config="examples/config/init.lua":
    cargo run -p oxybar -- --config {{config}}

# The release binary in target/release/oxybar
build:
    cargo build --release --locked -p oxybar

# Cut a release: patch, minor, major or an exact X.Y.Z (see CLAUDE.md, Releases)
release version:
    scripts/release.sh {{version}}

# Commits on HEAD since the latest release
unreleased:
    #!/usr/bin/env bash
    set -euo pipefail
    git fetch -q origin --tags
    last="$(git tag -l 'v*' | { grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' || true; } | sort -V | tail -1)"
    if [[ -z "$last" ]]; then git log --oneline; exit; fi
    n="$(git rev-list --count "$last..HEAD")"
    echo "$n commit(s) since $last:"
    git log --oneline --no-decorate "$last..HEAD"
