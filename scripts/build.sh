#!/bin/sh
# build release binaries of all workspace crates for the host OS, install tc to ~/bin
set -e
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
cargo build --release --locked --workspace --bins
# honors CARGO_TARGET_DIR and .cargo/config.toml
target="$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
for f in "$target"/release/tc-*; do
  case "$f" in *.d) ;; *) [ -f "$f" ] && [ -x "$f" ] && echo "$f" ;; esac
done

cp "$target/release/tc" ~/bin/
