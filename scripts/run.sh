#!/bin/sh
# build and run tc for the host OS; no cd, so tc opens in the caller's directory
set -e
root="$(dirname "$0")/.."
# keep target/ small: drop build files not touched for 7 days, then empty dirs (cargo rebuilds what is missing)
if [ -d "$root/target" ]; then
  find "$root/target" -type f -mtime +7 -not -path "*/*build/*" -delete
  find "$root/target" -mindepth 1 -type d -empty -not -path "*/*build/*" -delete
fi
cargo build --profile fast --manifest-path "$root/Cargo.toml" -p tc-gui
cp "$root/target/fast/tc" ~/bin/
exec "$root/target/fast/tc" "$@"
