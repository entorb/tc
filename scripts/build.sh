#!/bin/sh
# build release binaries of all workspace crates for the host OS, install tc to ~/bin
# macOS: also copies tc.app to /Applications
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

# macOS: build tc.app bundle
if [ "$(uname)" = "Darwin" ]; then
  app_dir="$target/tc.app"
  macos_dir="$app_dir/Contents/MacOS"
  plist_dir="$app_dir/Contents"
  mkdir -p "$macos_dir"
  cp "$target/release/tc" "$macos_dir/tc"
  chmod +x "$macos_dir/tc"
  defaults write "$plist_dir/Info" CFBundleName "tc"
  defaults write "$plist_dir/Info" CFBundleDisplayName "Torben's Commander"
  defaults write "$plist_dir/Info" CFBundleIdentifier "com.torberntc.tc"
  defaults write "$plist_dir/Info" CFBundleVersion "$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"version":"\([^"]*\)".*/\1/p')"
  defaults write "$plist_dir/Info" CFBundleShortVersionString "0.1.0"
  defaults write "$plist_dir/Info" CFBundleExecutable "tc"
  cp -R "$app_dir" /Applications/
fi
