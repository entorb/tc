# IDEAS

- Properties/chmod/chown (Unix) + attributes column.

## Desktop packaging (Linux, macOS)

Releases are bare binaries named `tc`: no pretty name or icon in launcher / Dock.

- Linux: `tc.desktop` (`Name=Torben's Commander`, `Exec=tc`, `Icon=tc`, `StartupWMClass=tc`) plus PNG icon in `hicolor`. File name must match window `app_id` `tc` (`run_native` in `crates/tc-gui/src/main.rs`), else Wayland shows generic icon.
- macOS: `Torben's Commander.app` bundle: `Contents/Info.plist` (`CFBundleName`, `CFBundleExecutable=tc`, `CFBundleIdentifier`, `CFBundleIconFile`), `Contents/MacOS/tc`, `Contents/Resources/tc.icns`.
- Icon: generate PNG / `.icns` from `icon::floppy_rgba()` (`crates/tc-gui/src/icon.rs`), as `build.rs` does for `.ico`.
- Check: release workflow upload, self-update (replaces bare binary; inside a bundle it breaks the code signature), unsigned bundle triggers Gatekeeper.

## Git support

- if in git repo, show .gitignoreed files/dirs in lighter color

## Move Window Bug

- Known issue, Windows 11: the window cannot move to a screen with a different display scale % (mouse or Win+Shift+Arrow). Upstream winit 0.30 bug ([winit#4694](https://github.com/rust-windowing/winit/pull/4694)); fixed by a winit / eframe update. Workaround: same scale % on all screens.
winit 0.30.13 is the newest stable release and eframe 0.37 uses it
- Fixed on winit master in [#4341](https://github.com/rust-windowing/winit/pull/4341), but only for winit 0.31
- Fix for 0.30 still open: [#4694](https://github.com/rust-windowing/winit/pull/4694)
- TODO: update package when fix is available
