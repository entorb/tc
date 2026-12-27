#!/bin/sh
set -e

root="$(cd "$(dirname "$0")" >/dev/null 2>&1 && pwd)/.."
cd "$root"

echo "==> Confirming cooldown config is active:"
cargo -Vv 2>/dev/null || true
grep -A2 'global-min-publish-age' .cargo/config.toml &&
  echo "   ^ cooldown active from .cargo/config.toml"

# 1) Refresh stable and pin its version; Dependabot also offers pin updates.
echo "==> Updating Rust toolchain..."
rustup toolchain install stable --profile minimal -c rustfmt -c clippy --no-self-update
rust_version=$(rustup run stable rustc --version | awk '{print $2}')
tmp=$(mktemp .tc-tmp-rust-toolchain.XXXXXX)
trap 'rm -f "$tmp"' EXIT INT TERM
sed "s/^channel = \".*\"$/channel = \"$rust_version\"/" rust-toolchain.toml >"$tmp"
mv "$tmp" rust-toolchain.toml

# 2) Refresh the lockfile to the newest cooldown-safe versions.
# 'cargo upgrade' (cargo-edit) is not used: it ignores the cooldown.
echo "==> Updating Cargo.lock..."
cargo update

# 3) Major releases past cooldown: 'cargo update' keeps semver ranges, bump these
#    in crates/*/Cargo.toml by hand, then re-run.
echo "==> Direct deps with newer incompatible versions:"
deps=$(sed -n 's/^\([A-Za-z0-9_-]*\) *=.*/\1/p' crates/*/Cargo.toml | sort -u | tr '\n' ' ')
cargo update --dry-run --verbose 2>&1 |
  awk -v deps="$deps" 'BEGIN { n = split(deps, a); for (i = 1; i <= n; i++) d[a[i]] = 1 }
    /available:/ && !/published/ && ($2 in d) { print; found = 1 }
    END { if (!found) print "   none" }'

# 4) Sanity check.
echo "==> Building..."
cargo build

echo "DONE"
