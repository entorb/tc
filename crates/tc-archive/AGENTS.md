# tc-archive

Archive browsing, extraction, packing and age encryption (`archive.rs` + `archive/`). No internal tc crate dependencies: `tc-core` depends on this crate and re-exports it as `tc_core::archive` (never depend on `tc-core`, which would cycle via `Panel`). Root rules in [../../AGENTS.md](../../AGENTS.md) apply.

## Layering

- No UI deps (no egui). Typed errors (`thiserror`); no `anyhow` here.
- `tc_archive::Error` maps 1:1 into `tc_core::Error`: keep `PasswordRequired`, `BadPassword` and `Cancelled` distinct (wrong-password retry prompts and cancel handling match on them).

## Performance

- Stream entry data out on demand; never read whole archives into memory. Slow operations expose progress and cancel so callers can run them in a worker.
- Release profile needs `[profile.release.package.tc-archive] opt-level = 3` in root `Cargo.toml` (workspace release default is `opt-level = "s"`, which slows codecs).

## File-op safety

- Archive entries: the header size comes from the scan; a file that changed since must fail the write, never produce a corrupt archive (tar `append_data` does not check the length).

## Archive readers

- `lz4_flex` `FrameDecoder` returns `Ok(0)` at each frame EndMark before starting the next concatenated frame: bridge inter-frame `Ok(0)` by reading the next header (`archive/lz4.rs`), never treat it as EOF. Never measure header length from one `fill_buf()` slice (short before EOF): read exact header bytes into `Count`'s replay buffer so `bytes` still counts what `FrameDecoder` consumes.
- CAB `CFFILE` zero-size files share their folder offset with the next file: sort by `(offset, size)` before overlap checks (`archive/cab.rs`), and stream cabinets in folder offset order without skipping zero-size entries.
- `.deb` data tar and control tar ordinals overlap: namespace control items (`CONTROL_INDEX_BASE`) before keying maps by item `index` (`archive/deb.rs`).
- Solid RAR unselected non-dir/non-link members must be drained to `io::sink()` (`ExtractionDecision::Extract`), not `Skip` (`CannotSkipSolidMember`); `ArchivePassword` wipes memory on `Drop` and redacts `Debug`.
- `lz4_flex` 0.14 `FrameDecoder` turns some header EOFs into `Ok(0)` (magic-only suffix after a complete frame, partial block-size header): accept `Ok(0)` only when the exact bytes of a clean EndMark or legacy block-boundary EOF were consumed (`archive/lz4.rs`).
- `write_file`/`copy_capped` treat reader `Ok(0)` as end of entry: readers must return `Err` on early EOF (`remaining > 0`) and CRC/checksum mismatch so `write_file` removes the partial target (`archive/rpm.rs` `CpioReader`). Drain unselected 7z entries with bounded cancel-checked reads (`archive/sevenz.rs`) and stop RAR selection once all wanted members are verified.
- `rars` `max_member_output_bytes` admits on declared `unp_size` before decoding: `LimitKind::MemberOutput` proves nothing about the password. `Undetermined` password probes (RAR 4 data-only encryption) must decode an encrypted member to EOF/CRC into `io::sink()` with cancel token, never stop at an output cap.

## Tests

- Temp dirs via `tempfile`, never real user paths.
- Cover non-UTF-8 names, symlinks and permission errors where relevant.
- Prove streaming with large or synthetic input (sparse file via `set_len`).
