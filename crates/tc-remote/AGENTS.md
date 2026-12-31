# tc-remote

SFTP (`sftp.rs`), FTP / FTPS (`ftp.rs`) and container (`container.rs`: Docker, Podman, Kubernetes) backends behind `tc_core::vfs::Remote`; `update.rs` holds the shared HTTP agent. Root rules in [../../AGENTS.md](../../AGENTS.md) apply.

## Pitfalls

Each of these shipped as a bug once.

- FTP has no exclusive create: refuse writes when the target listing fails instead of risking an overwrite.
- Temp names `.tc-tmp-*`; remote overwrite never removes a temp file tc did not create.
- Child processes (`ssh`, `docker`, `kubectl`): wait or reap them; no zombies.
- Container discovery CLIs run through `output_timeout` (5s, then kill/reap); bare `.output()` can hang on an unreachable daemon.

## Tests

- Every new or changed operation gets an `#[ignore]` `live_*` E2E test in `src/lib.rs` (CI job `e2e`; locally `TC_TEST_SFTP` / `TC_TEST_FTP` / `TC_TEST_CONTAINER` / `TC_TEST_PASS`).
- Cover symlinks (file, dir, dangling, loop), non-UTF-8 and special names, empty and large files, permissions, overwrite, failure cleanup, dropped sessions.
- `tc_core` feature `mem` (in-memory `Remote`) is for dependent-crate logic only, not a stand-in for these.
