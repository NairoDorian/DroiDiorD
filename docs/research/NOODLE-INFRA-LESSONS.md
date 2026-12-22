# Noodle infrastructure lessons for DroiDiorD

Written 2026-12-22. This is a read-only study of the owner's Rust + GPUI app Noodle (NodeVibeCode),
done to find engineering infrastructure that DroiDiorD can reuse. The GPUI UI layer is out of
scope here. Nothing in Noodle was changed or built. Line numbers are as of 2026-12-22.

Path prefixes used in the citations:

| Prefix | Folder under `C:\Users\Z\Downloads\PROJECTS\` |
|---|---|
| `N/` | `NodeVibeCode-NdVbCd/Noodle/` (the Noodle workspace) |
| `NR/` | `NodeVibeCode-NdVbCd/` (Noodle's repository root: `docs/`, `.github/`) |
| `D/` | `SRCPY_GUI_OMEGA/DroiDiorD/` |
| `DR/` | `SRCPY_GUI_OMEGA/` (DroiDiorD's repository root: `.github/`) |

Both workspaces pin `gpui-kit = "=0.13.0"` and the same nightly, `nightly-2026-12-11`
(`N/rust-toolchain.toml:4`, `D/rust-toolchain.toml:4`).

---

## 1. Workspace layering and how Noodle enforces it

**The rules.** Dependencies point down. `noodle-abi` and `noodle-core` depend on no workspace
crate, and nothing below `apps/` depends on GPUI (`N/AGENTS.md:185-186`). OS-specific code lives
only in five allow-listed modules (`N/AGENTS.md:187-188`).

**Enforcement is a gate step, not prose.** `cargo xtask layers` is step 3 of the gate
(`N/xtask/src/gate.rs:416-426`):

- `LAYERS` lists 18 layers bottom-up (`N/xtask/src/layers.rs:40-83`).
- A workspace dependency on the same or a higher layer is an error. A crate placed on no layer is
  also an error (`N/xtask/src/layers.rs:226-255`).
- `APP_ONLY = ["noodle-build-info", "noodle-update"]`: only the apps may use these two leaves
  (`N/xtask/src/layers.rs:85-87`, `:244-249`).
- `OS_HOMES` is the allow-list for `cfg(target_os/windows/unix)` code, with a reason for each home
  (`N/xtask/src/layers.rs:89-111`).
- There is no explicit GPUI ban. GPUI stays confined because only the top-layer editor depends on
  `gpui-kit` (`N/Cargo.toml:155-156`).
- Dev-dependencies are exempt. Every crate must carry the core crate's version.

**Sibling checks in the same style:**

- `unsafe` is allowed only in `UNSAFE_HOMES` (`N/xtask/src/unsafe_code.rs:12-51`). Sites are
  counted with comments and strings skipped (`:57-88`).
- Node code must be deterministic. `N/nodes/clippy.toml` bans file reads and `HashMap`. An
  `#[allow(clippy::disallowed_*)]` is rejected: the code must say `#[expect(..., reason)]`
  (`N/xtask/src/determinism.rs:98-103`).
- `naming` bans vague local names (`dt`, `delta`, `rate`) and brand tokens
  (`N/xtask/src/naming.rs:1-62`).
- **Planted faults** prove that each static check still catches its fault. For example, an upward
  edge `noodle-core → noodle-gpu` must be rejected (`N/xtask/src/planted.rs:9-20`). This runs as a
  `#[test]`, so a check that silently stops working turns the gate red.

**Lints.** `N/Cargo.toml:162-178` sets:

- `clippy::all` at deny
- a reviewed pedantic subset: `cast_lossless`, `manual_let_else`, `semicolon_if_nothing_returned`
- `undocumented_unsafe_blocks = "deny"`
- `missing_errors_doc` and `missing_panics_doc` at deny
- `missing_docs` at warn

Per-directory `clippy.toml` files add `disallowed-methods`. `N/apps/cli/clippy.toml:5-8` bans
`print!`/`println!` outside the one stdout module.

**Supply chain.**

- `N/deny.toml:1-79` holds the licence allow-list. It also limits sources to crates.io plus named
  git forks (`:74-79`).
- CI runs cargo-deny as a non-blocking job (`NR/.github/workflows/ci.yml:57-96`).
- A daily dry-run bump posts a single rolling GitHub issue, "The daily dependency report"
  (`NR/.github/workflows/train-daily.yml:16`, `:65`, `:79-98`).

**DroiDiorD today**

- The layering is stated (`D/Cargo.toml:2`, `D/AGENTS.md:9-10`) and nothing checks it.
- The lints are `unsafe_op_in_unsafe_fn`, `dbg_macro` and `todo` (`D/Cargo.toml:65-75`). Every
  crate opts in with `[lints] workspace = true` (for example `D/crates/droidiord-core/Cargo.toml:30-31`).
- `unsafe` blocks exist, for example `D/crates/droidiord-core/src/dex_wm.rs:107`. No lint asks
  for a `// SAFETY:` note.
- There is no `deny.toml`.

## 2. xtask, the gate, CI parity and tests

**The gate has one mode and 18 steps** (`N/xtask/src/gate.rs:392-570`). The only flags are
`--no-prune` and `--hook`. The steps, in order:

1. format
2. retired names and baked paths
3. layers
4. unsafe
5. determinism
6. naming
7. kernels drift
8. icons
9. workflow PowerShell parse
10. docs
11. apart
12. agent-cards
13. clippy (`--workspace --all-targets --locked -- -D warnings`, `:14-22`)
14. clippy for the other OSes from the Windows host (`:42-238`)
15. build (`--locked`, `:242`)
16. test (`--locked --quiet --no-fail-fast`, `:246-252`)
17. Python SDK tests
18. prune the target folder

Each step is timed, and the gate ends with a timings table.

**Test-count floor.** Fewer than `MIN_WORKSPACE_TESTS = 2_500` passing tests fails the gate, so a
misconfigured filter cannot pass by running nothing (`N/xtask/src/gate.rs:573-601`). Running slower
than a per-test budget adds a non-fatal `[degraded]` note (`:583-608`). `--no-fail-fast` exists
because `cargo test` stops at the first failing test binary (`NR/docs/state/TRAPS.md:231-235`).
The same trap entry warns that a condensing wrapper (rtk) can hide a crashed test binary.

**A red gate never refuses a commit, but it marks it.** This is the hook mode
(`N/xtask/src/gate.rs:254-340`):

- On red, the hook writes a marker into `.git/` and keeps what failed in `target/gate-red.log`.
- The commit-msg hook then appends `Gate: red at <step> — not a valid commit; it reaches no lane`
  (`N/xtask/src/breaks.rs:192-205`).
- On green, it checks for paths left out of the commit. If any are found, it marks the commit
  `green on a working tree this commit differs from` (`N/xtask/src/gate.rs:321`).
- `pre-merge-commit` reuses the pre-commit hook (`N/.githooks/pre-merge-commit:7`).
- `install-dev` skips any commit whose message carries such a mark (`N/xtask/src/install_dev.rs:55-62`).
- The only refusal is a retired name (exit code 3).

**CI parity.** CI runs the exact same command, `cargo xtask gate`
(`NR/.github/workflows/gate.yml:70-77`). Pushes queue instead of cancelling: "the check that is
running finishes, and the newest commit waits behind it" (`NR/.github/workflows/ci.yml:30-40`).
Third-party actions are pinned to commit SHAs (`NR/.github/workflows/gate.yml:66`).

**Other xtask tools worth knowing:**

- `brief` packs the rules, map, handoff, tests and traps into one file for an agent's first read,
  within a token budget (`N/xtask/src/brief.rs:29-73`, `N/AGENTS.md:11-14`).
- `map` regenerates every number and tree listing in the docs (`N/xtask/src/map.rs:32-40`).
- `each-crate` checks every member alone with `selected` feature unification
  (`N/xtask/src/each_crate.rs:1-40`).
- `checkpoint` appends dated, measured figures (`N/xtask/src/checkpoint.rs:1-39`).
- `cost` fails when allocations rise more than 5% (`N/xtask/src/cost.rs:1-21`).
- `prune` deletes dead build units (`N/xtask/src/prune.rs:1-29`).
- `version cut|tag` and `release-keygen|release-sign` handle releases (section 3, section 7).

**Test organisation**

- Integration tests use one binary per crate: `tests/<name>_suite/main.rs` holding modules.
  Allocation and timing tests are kept as separate binaries
  (`N/crates/noodle-exec/tests/exec_suite/main.rs:1-8`).
- Property tests use `proptest` (`N/Cargo.toml:60`), with case counts set per test
  (`N/crates/noodle-expr/src/property_tests.rs:448`, `:470`).
- "Golden" tests are deterministic output hashes (`N/crates/noodle-node-testkit/src/lib.rs:90-91`, `:214`, `:249`).
- Measurements are `#[ignore = "a measurement …"]`, with the result written in the commit message
  (`N/AGENTS.md:135`).
- There is no fuzzing, no criterion and no nextest.

**The rules around tests** (`N/AGENTS.md:124-145`):

- Tests come in the same commit as the change.
- A bug fix starts with the test that fails without it.
- A good test is deterministic: stepped clocks, seeded noise, waits on a condition, medians for timing.

**DroiDiorD today**

- The gate is 3 steps: `fmt --check`, clippy `-D warnings`, `test --workspace`
  (`D/xtask/src/main.rs:121-139`). It has no `--locked` and no `--no-fail-fast`.
- The hook prints "gate red" to the terminal and exits 0 (`D/.githooks/pre-commit:1-10`). Nothing
  records the red gate in the commit, so nothing later can skip it.
- CI parity already matches Noodle (`DR/.github/workflows/droidiord-ci.yml:28`), and so does the
  non-cancelling concurrency (`:11-13`).
- Actions are referenced by moving tags: `actions/checkout@v4` and `Swatinem/rust-cache@v2`
  (`DR/.github/workflows/droidiord-ci.yml:22`, `:25`).

## 3. Versioning, build scripts, profiles and the binary

**The version is the commit number, `0.0.N`.**

- `VERSION = concat!("0.0.", env!("NOODLE_COMMIT_NUMBER"))` (`N/crates/noodle-build-info/src/lib.rs:9`).
- N is `git rev-list --count HEAD` (`N/crates/noodle-build-info/src/commit_number.rs:55`). An
  env override is accepted only if it is numeric (`:30-48`, `:78-94`).
- The build script reruns when HEAD, `packed-refs` or the branch ref changes. It watches the
  nearest existing parent folder, because naming a missing path makes cargo rerun the script on
  every build (`:96-120`, `:101-102`).
- Cargo's own version is a `0.0.0` placeholder, so a commit does not touch every manifest and the
  lock (`N/Cargo.toml:9-13`).
- Build facts live in a leaf crate that only the binaries use, so a new commit relinks only them
  (`N/crates/noodle-build-info/build.rs:1-2`).
- The editor prints `version_line()` and an aligned `diagnostics()` block
  (`N/crates/noodle-build-info/src/lib.rs:42-70`).
- **Trap:** a comment says a shallow clone yields 0 (`N/crates/noodle-build-info/build.rs:17-20`),
  but nothing checks for one. A depth-1 clone counts 1. Noodle's CI avoids this by fetching full
  history with its own `git init` and `fetch` (`NR/.github/workflows/publish-lane.yml:72-77`).

**A release names its own number.**

- A release commit's subject must be `chore(release): 0.0.N`, with N equal to its commit count. An
  official release is never republished (`NR/.github/workflows/release.yml:97-115`).
- `cargo xtask version cut --owner` writes the CHANGELOG section from the commits since the last
  release (`N/xtask/src/version.rs:12-17`, `:56`, `:115-176`).

**Windows resources.** `N/assets/icons/embed.rs:15-64` writes an `.rc` file containing:

- a UTF-8 code page line
- the icon
- `VERSIONINFO` (`FILEVERSION 0,0,N,0`, ProductName, FileDescription)

It compiles the file with `embed-resource`. Without a Windows SDK it prints a warning instead of
failing. Version parts are parsed as `u16` (`:27`), so a commit count above 65 535 silently writes
0. Noodle ships no application manifest (no DPI or long-path entries).

The CLI also exports `NvOptimusEnablement` and `AmdPowerXpressRequestHighPerformance`, which ask
Optimus laptops for the discrete GPU (`N/apps/cli/build.rs:13-16`).

**Profiles** (`N/Cargo.toml:180-219`):

| Profile | Settings |
|---|---|
| `dev` | own crates `opt-level = 1` with line tables; every dependency `opt-level = 3`, no debug info (`[profile.dev.package."*"]`) |
| `release` | fat LTO, 1 codegen unit, `panic = "unwind"`, `debug = "line-tables-only"`, `split-debuginfo = "packed"`; no `strip` |
| `profiling` and `dev-release` | thin LTO, 16 codegen units, `incremental = false`; fast local installs |

**`.cargo/config.toml`**

- `rust-lld` (`N/.cargo/config.toml:16-18`).
- `[resolver] feature-unification = "workspace"` (`:31-41`). With it, `cargo xtask …` and
  `cargo build -p app` stop rebuilding shared dependencies for each other ("Measured: without it,
  every `cargo xtask` rebuilt serde_json").
- `future-incompat-report` (`:26-29`).

**DroiDiorD today**

- The version is a fixed `0.1.0` (`D/Cargo.toml:16`).
- The lane, commit and commit time are stamped by `D/apps/droidiord/build.rs:13-31`. It watches
  `HEAD` and `logs/HEAD` (`:42-46`).
- A 16 MiB main stack is linked because debug render frames overflowed 1 MiB
  (`D/apps/droidiord/build.rs:32-40`, `D/AGENTS.md:13-15`).
- The dev profile lists 15 dependency packages one by one (`D/Cargo.toml:83-98`). DroiDiorD's own
  crates stay at `opt-level = 0`.
- Release uses thin LTO, `strip = "symbols"` and `panic = "abort"` (`D/Cargo.toml:100-105`).
- `rust-lld` and `future-incompat-report` match Noodle (`D/.cargo/config.toml:1-10`).
- There is no feature unification.
- No icon or VERSIONINFO is embedded.

## 4. Logging, crashes, diagnostics and errors

**noodle-log** is built on the `log` facade, not `tracing`, because GPUI and most dependencies log
through `log` (`N/crates/noodle-log/src/lib.rs:4`).

**Format** (`N/crates/noodle-log/src/record.rs:3-5`, `:26-30`):

- Each record is a text header line with continuation lines indented.
- Control bytes are escaped as `\xNN`, which blocks log injection.

**Session files** (`N/crates/noodle-log/src/session.rs`):

| Topic | Behaviour |
|---|---|
| Defaults (`:85-99`) | `%LOCALAPPDATA%\Noodle\logs` (`N/crates/noodle-platform/src/app_dirs.rs:19-24`, `:97-103`); 10 MiB per file; keep 20 sessions |
| Writing (`:129-176`) | one `{process}-{stamp}.log` per run, written by a thread fed through a channel; every record is captured at Trace, and the level only filters the terminal echo (`:166-167`) |
| Flush (`:184-196`) | waits at most 2 s |
| Header lines (`:198-219`, `:413-427`) | version, OS and GPU lines, written again after each rotation and into crash dumps |
| Flight recorder (`:17-18`, `:283-324`) | a 256 KiB in-memory ring of every record, dumped to `flight-recorder-<reason>-<pid>.log` without the writer thread, so it works during a panic |
| Level counters (`:329-337`) | relaxed atomics read by the editor's error/warning badges |
| Rotation (`:490-503`) | rename to `.1.log`, with retry |
| Retention (`:505-553`) | by session stamp, own process only |

The log is opened without the DELETE share flag, so no other process can delete or rename a live
log (`N/crates/noodle-platform/src/append_file.rs:1-27`). `noodle logs` filters and summarises
sessions (`N/apps/cli/src/logs.rs:87-108`).

**The panic hook** (`N/crates/noodle-log/src/session.rs:555-570`) does four things, then calls the
previous hook:

1. Captures a backtrace (`Backtrace::force_capture`).
2. Logs an ERROR record with the thread name.
3. Dumps the flight recorder.
4. Flushes the log.

There is no native crash capture (no minidump, no WER LocalDumps).

**Recovery after a panic.** Release keeps `panic = "unwind"` (`N/Cargo.toml:193`), so
`catch_unwind` isolates node cooks and worker threads. A poisoned lock is reported once, by name,
and its data is recovered (`N/crates/noodle-core/src/lock.rs:1-26`).

**Startup order** (`N/apps/editor/src/main.rs:207-271`):

1. Harden the DLL search path.
2. Stamp the version.
3. Start the session log and pin its header line.
4. Reap orphaned helper processes.
5. Open the project.

If startup cannot go on, the editor logs the error, flushes, and exits with code 2 (`:262-268`).

**Errors.** Noodle has one structured type: a stable dotted code, a message, an optional
suggestion and a location (`N/crates/noodle-core/src/error.rs:1-40`). The agent protocol adds the
next verb to call and a retry hint (`N/crates/noodle-protocol/src/errors.rs:1-2`, `:29-59`).

**"No silent states"** (D-73, `NR/docs/decisions/D-73.md:1-14`; `N/AGENTS.md:225`): a behaviour,
error or option shows where the person looks, not only in a log. The About panel has a "Copy
diagnostics" action that copies version, update status, GPUs, log path and data path
(`N/apps/editor/src/node_editor/panels.rs:386-402`, `:466`, `:512`).

**DroiDiorD today**

- `init_logging` installs a `tracing_subscriber::fmt` subscriber on stdout
  (`D/crates/droidiord-core/src/lib.rs:148-155`).
- Release builds use the GUI subsystem (`D/apps/droidiord/src/main.rs:8`). Started from the Start
  menu or Explorer, they have no stdout, so **every log record is lost**. Fatal startup errors use
  `eprintln!` and are lost the same way (`D/apps/droidiord/src/main.rs:34`, `:57`, `:71`).
- The panic hook appends one line, with no backtrace and no recent context, to `crash.log`
  (`D/crates/droidiord-core/src/panic_log.rs:26-43`).
- The log dock keeps a 5 000-line ring in memory only (`D/crates/droidiord-core/src/logbook.rs:1-6`).
- Errors are a `thiserror` enum ("io error: {0}", …) (`D/crates/droidiord-core/src/error.rs:3-24`).
  A good classifier turns scrcpy output into a sentence with a next step
  (`D/crates/droidiord-core/src/friendly.rs:1-4`, `:32`).
- Already a good "no silent state": when the database is unavailable, an in-memory store is used
  and the error is shown (`D/apps/droidiord/src/main.rs:77-83`).

## 5. Platform layer (noodle-platform)

**Paths.** One module owns every path, with an env override for each
(`N/crates/noodle-platform/src/app_dirs.rs:11-39`, `:97-103`). DroiDiorD is ahead here:

- a portable marker (`D/crates/droidiord-core/src/portable.rs:7-42`)
- adoption of the data folder after a rename (`D/crates/droidiord-core/src/paths.rs:35-46`)

It lacks only a logs folder.

**Atomic writes** (`N/crates/noodle-platform/src/atomic_file.rs:80-128`):

- write to a unique temp file in the same folder (`create_new`)
- optional `sync_all`
- rename over the target
- best-effort sync of the parent folder

`rename_with_retry` backs off for 5 to 80 ms on antivirus or indexer locks (`:40-56`). Fault
injection points test each crash window (`:26-36`, `:101-112`).

**Private files.** For secrets, the temp file is created with a DACL that holds only the current
user (`N/crates/noodle-platform/src/private_file.rs:22-31`, `:170-209`).

**Child processes** (`N/crates/noodle-platform/src/process_guard.rs`):

- `ProcessGroup` is a Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` (`:75-90`, `:426-452`).
  The children die with the app even when the app crashes.
- `ProcessLease` files record each child (`:111-174`).
- The next start reaps orphans whose parent is gone (`:260-308`; called at
  `N/apps/editor/src/main.rs:236-246`).
- A process is identified by its PID plus its start time, which defeats PID reuse (`:24-42`).

**Per-user install, no UAC** (`N/crates/noodle-platform/src/install_os.rs`):

- Everything lives under HKCU (`:1-8`).
- The shortcut is created through `IShellLinkW` (`:82`).
- The uninstall entry includes `EstimatedSize` (`:90`).
- Spawn helpers: `detach` and `hide_console` (`:124`, `:136`).
- `delete_folder_after_exit` refuses an empty, relative or root path before any recursive delete
  (`:146-162`).

**Small helpers worth knowing:**

- `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS)`, called first in every `main`
  (`N/crates/noodle-platform/src/dll_search.rs:16-30`, `N/apps/editor/src/main.rs:208-209`).
- `keep_awake` holds `SetThreadExecutionState` from a dedicated thread
  (`N/crates/noodle-platform/src/keep_awake.rs:37-80`).
- `window_visibility`: no `ShowWindow` inside a GPUI update, and windows are sized from the
  monitor's physical pixels (`N/crates/noodle-platform/src/window_visibility.rs:1-10`, `:55-63`).
  DroiDiorD already has the first rule (`D/AGENTS.md:16-17`).
- Tray (`N/crates/noodle-platform/src/tray.rs:63-105`).
- MMCSS for a media thread (`N/crates/noodle-platform/src/process_priority.rs:643-670`).

**Absent from Noodle too.** A study of the platform crate found no single-instance guard, no toast
notifications, no elevation, and no file association or URL protocol. DroiDiorD needs its own
design for any of these. A single-instance guard matters most, because two instances would both
track devices.

**DroiDiorD today**

- Spawned tools get `CREATE_NO_WINDOW` (`D/crates/droidiord-core/src/process.rs:22-34`).
- Sessions are killed in `Core::shutdown` (`D/crates/droidiord-core/src/lib.rs:130-141`), which
  only runs on a clean quit (`D/apps/droidiord/src/main.rs:109`). After a crash, an abort or a
  Task Manager kill, scrcpy children keep running.
- Several sites still call `Command::new` directly instead of the helper
  (`D/crates/droidiord-update/src/install.rs:121`, `:142`, `:148`, `:170`;
  `D/crates/droidiord-update/src/platform.rs:47`, `:73`).

## 6. Persistence and formats

**Versioned files refuse what they cannot read.**

- A graph file must say `version = 1` (`N/crates/noodle-format/src/node_graph_file.rs:36-37`, `:542-559`).
- A node newer than the build is refused with "nothing of this file is opened or written" (`:796-805`).
- A project states the oldest engine that can open it (`N/crates/noodle-format/src/project_file/mod.rs:457-491`).
- The lock file refuses another `format_version` (`N/crates/noodle-format/src/lockfile.rs:182`).

**Migrations go one version at a time.** The steps are declared next to the type they migrate
(`N/crates/noodle-format/src/migrate.rs:149-207`). They act on raw TOML before parsing, and a missing
step is an error. The tests keep a frozen v1 corpus and cover rename collisions and missing steps
(`N/crates/noodle-format/tests/format_suite/migrations.rs:15`, `:57`, `:161`, `:331`, `:444`).

**"Lose nothing"** (D-75, `N/AGENTS.md:226-227`). Unknown or untyped values are kept and written
back (`N/crates/noodle-format/src/node_graph_file.rs:912-915`). Settings keep keys they do not know
(`N/crates/noodle-settings/src/lib.rs:5-6`, `:694-695`, `:1687-1689`).

**Settings never fail to load.**

- A missing file, a missing key or a wrong type gives the default, and **the reason is logged**
  (`N/crates/noodle-settings/src/lib.rs:3-4`, `:722-751`).
- Save re-reads the file and writes only the keys this process changed (`:696-713`, `:1984-2013`).
- An unparseable file is copied to `.corrupt` before it is overwritten (`:2104-2118`).

**Undo** uses inverse patches with one stack per client (editor, file watcher, agent), so an
agent's undo never undoes the user's edit (`N/crates/noodle-doc/src/lib.rs:4-17`).

**DroiDiorD today**

- SQLite migrations use `user_version`, one transaction each. This is solid
  (`D/crates/droidiord-core/src/db/mod.rs:7-31`).
- **A database newer than the build is opened without a word**: a higher `user_version` simply
  skips every step (`:17-31`). This happens after an updater rollback or a lane switch to an older
  build.
- A setting with the wrong type silently becomes the default (`D/crates/droidiord-core/src/store.rs:406-416`).
- The backup file declares `FORMAT_VERSION = "0.3.0"` (`D/crates/droidiord-core/src/backup.rs:12`),
  and import never checks it (`:60-66`).
- The corrupt-database check reads the whole file to compare 16 bytes
  (`D/crates/droidiord-core/src/db/repair.rs:12-13`).

## 7. Update, install and release: only what Noodle does newer or differently

DroiDiorD already ported these pieces:

- lanes and manifests
- a minisign trusted comment that binds file, lane, commit and time
  (`D/crates/droidiord-update/src/verify.rs:24-115`)
- staged swap with health watch and rollback (`D/crates/droidiord-update/src/apply.rs:7`, `:146-232`)
- per-user install
- HTTPS-only downloads
- a 404 retry for the manifest (`D/crates/droidiord-update/src/lib.rs:263-290`)
- the `release` environment in CI (`DR/.github/workflows/droidiord-lanes.yml:34`)

What Noodle does beyond that:

**Trust**

1. **Key rotation.** Noodle compiles in the primary and the previous public key, with key ids
   (`N/crates/noodle-update/src/lib.rs:69-81`).
   - DroiDiorD's file allows several keys but **holds none yet**
     (`D/crates/droidiord-update/release-keys.pub:1-6`). Every install is refused today
     (`D/crates/droidiord-update/src/verify.rs:58-60`).
2. **A self-test of the release key.** A fixture signed with the real key must verify through the
   shipped entry point. Rotating the key means re-signing the fixture in the same change
   (`N/crates/noodle-update/tests/release_key.rs:1-41`).
3. **No unsigned bypass.** DroiDiorD accepts an unsigned build when `ALLOW_UNSIGNED=1`, but only
   while the key list is empty (`D/crates/droidiord-update/src/verify.rs:15-18`, `:99-102`).
4. **The update check trusts the signed time, and the installer refuses a downgrade.**
   - DroiDiorD decides Newer or Older from the unsigned `manifest.time`
     (`D/crates/droidiord-update/src/lib.rs:212`). It binds the time to the signature only at
     install (`D/crates/droidiord-update/src/verify.rs:111`).

**Manifest and network**

5. **The signature travels inside the manifest** (`N/crates/noodle-update/src/lane.rs:26-27`).
   DroiDiorD fetches a separate `.minisig` and treats any failed fetch as no signature
   (`D/crates/droidiord-update/src/stage.rs:59-63`). A network error then reads as "the release has
   no signature" (`D/crates/droidiord-update/src/verify.rs:103`).
6. **The stable asset URL is pinned to `v{version}`.** A release published between the manifest
   and the download cannot swap the file (`N/crates/noodle-update/src/lane.rs:273-282`).
   DroiDiorD reads stable from `releases/latest/download/` (`D/crates/droidiord-update/src/lib.rs:238-239`).
7. **Old tag names still resolve** after a lane is renamed (`N/crates/noodle-update/src/lane.rs:41-44`,
   `:215-221`, `:430-455`). This matters for DroiDiorD's planned rename, since
   `brand::REPO` will change (`D/crates/brand/src/lib.rs:15`, `D/docs/RENAME.md`).
8. **Overall timeouts** of 60 s for the manifest and 30 min for an asset, and a 404 retry for
   assets too (`N/crates/noodle-update/src/lane.rs:293-309`). DroiDiorD sets only a 15 s connect
   timeout and does not retry the asset (`D/crates/droidiord-update/src/lib.rs:255-261`,
   `D/crates/droidiord-update/src/stage.rs:33-64`).

**Install**

9. **Whole-folder swap and rollback at any time.**
   - Noodle renames with `rename_with_retry`, falls back to `.previous-<ts>` when the old folder
     will not go, and keeps a failed build aside (`N/crates/noodle-update/src/install.rs:266-368`).
   - DroiDiorD ignores rename errors during rollback (`D/crates/droidiord-update/src/apply.rs:177-185`).
10. **Waiting for the old app to exit survives PID reuse**, because it checks the PID plus the start
    time (`N/crates/noodle-platform/src/install_os.rs:102-118`).
11. **Records are written atomically**: `install.toml` (`N/crates/noodle-update/src/install.rs:29`,
    `:125`). DroiDiorD uses plain `std::fs::write` for its records
    (`D/crates/droidiord-update/src/install.rs:92`, `D/crates/droidiord-update/src/stage.rs:84`,
    `D/crates/droidiord-update/src/apply.rs:105`).
12. **Uninstall targets the fixed install folder and refuses to run unless the install record is
    there** (`N/apps/cli/src/install.rs:140-148`). The recursive delete also refuses root, relative
    and empty paths (`N/crates/noodle-platform/src/install_os.rs:146-162`).
    - **DroiDiorD deletes whatever folder the running exe sits in**
      (`D/apps/droidiord/src/main.rs:39-41`) with `Remove-Item -Recurse -Force` and no check
      (`D/crates/droidiord-update/src/install.rs:174-181`).
    - Started from `Downloads` or from a portable folder with `--uninstall`, it deletes that folder,
      user data included.
13. **A setup exe** embeds the signed zip and its `.minisig`, and verifies both before installing
    (`N/apps/setup/build.rs:13-41`, `N/apps/setup/src/main.rs:20-25`, `:88-118`). DroiDiorD's
    `--install` copies the running exe (`D/apps/droidiord/src/main.rs:46-60`).

**CI and publishing**

14. **Build and sign in separate steps.**
    - Noodle builds with no secret (`NR/.github/workflows/publish-lane.yml:88-91`).
    - It then signs in a step where the key is only in that step's environment
      (`NR/.github/workflows/publish-lane.yml:107-111`), parsed in memory and never written to disk
      (`N/xtask/src/release.rs:55-60`).
    - DroiDiorD writes the key to `$RUNNER_TEMP/release.key` and exports its path for the step that
      runs `cargo xtask release` (`DR/.github/workflows/droidiord-lanes.yml:57-64`). That step runs
      the full `cargo build --release` (`D/xtask/src/main.rs:156-164`).
    - **So every dependency's build script and proc macro runs while the key is readable.** The
      `if: always()` cleanup (`DR/.github/workflows/droidiord-lanes.yml:81-83`) only shortens the
      window after the build.
15. **Pinned actions, provenance, own checkout.**
    - Every third-party action is pinned to a commit SHA, and builds are attested with
      `attest-build-provenance` (`NR/.github/workflows/publish-lane.yml:83`, `:115-119`).
    - The checkout is a plain `git fetch` with the token in a header, never in a file (`:66-77`).
    - DroiDiorD uses `actions/checkout@v4` with `fetch-depth: 1` (`DR/.github/workflows/droidiord-lanes.yml:43-45`).
16. **Only CI-green commits reach a lane.**
    - The Dev lane publishes only after `ci` succeeded on a push
      (`NR/.github/workflows/latest-valid-commit.yml:29`).
    - Nightly and Weekly republish the Dev lane's commit, and only when it changed
      (`NR/.github/workflows/nightly.yml:30-58`).
    - A release checks the CI result and its own number (`NR/.github/workflows/release.yml:97-115`).
    - DroiDiorD's schedule and tag triggers build whatever `main` or the tag holds, with no CI check
      (`DR/.github/workflows/droidiord-lanes.yml:18-22`, `:32`). They also rebuild an unchanged
      commit every night.
17. **Stable tags cannot collide.**
    - DroiDiorD tags a stable release `v` + the manifest's version
      (`DR/.github/workflows/droidiord-lanes.yml:72-74`). That version is `CARGO_PKG_VERSION`
      (`D/xtask/src/main.rs:202`), a fixed `0.1.0` (`D/Cargo.toml:16`).
    - So the second stable publish fails unless someone edits `Cargo.toml` first.
    - The pushed `droidiord-v*` tag is unrelated to that version (`:21-22`).
18. **Rolling lanes are swapped through a draft**, never deleted first
    (`N/scripts/release/Publish-Post.ps1:4`, `:109`, `:143`). A smoke test then checks the
    published result (`NR/.github/workflows/publish-lane.yml:275`). DroiDiorD deletes and then
    recreates the release (`DR/.github/workflows/droidiord-lanes.yml:76-79`). In between, apps can
    read a manifest whose zip is not uploaded yet.

**Managed third-party binaries.** Noodle's `engines.rs` uses:

- a tool enum
- a GitHub-only host allow-list for downloads (`N/crates/noodle-update/src/engines.rs:271-278`)
- `.part` files renamed when complete
- an `installed.json` record per tool

Its integrity check is only an FNV hash, so do not copy that part. DroiDiorD's scrcpy installer is
stronger, because it checks `SHA256SUMS` (`D/crates/droidiord-core/src/binaries.rs:142-156`). But
**it fails open**: when the release has no `SHA256SUMS.txt`, the archive is installed unverified
(`:155`, `:181-189`). Its download URLs are also not checked against a host list (`:145`, `:160`).

## 8. Docs and process discipline

**What Noodle keeps:**

| Document | Content |
|---|---|
| `docs/ARCHITECTURE.md` | normative; decisions D-01 to D-85, one file each; the gate checks that the numbers have no gap (`NR/docs/ARCHITECTURE.md:3-16`) |
| a decision file | a title, a Status/Where-it-lives table, then the decision in prose (`NR/docs/decisions/D-73.md:1-14`) |
| `docs/state/RULES.md` | the owner's messages, distilled into numbered rules and rewritten in place, never quoted (`NR/docs/state/RULES.md:1-20`; `N/AGENTS.md:32`) |
| `docs/state/HANDOFF.md` | rewritten, never appended, at each session end (`N/AGENTS.md:116-120`) |
| `docs/state/TRAPS.md` | traps by area, read before touching that area (`N/AGENTS.md:18-19`, `:238-239`) |
| `BREAKS.md` | every break from staying on the newest dependency: fix rather than hold, report upstream, an entry table with First seen / Affects / A-B runs / Status (`N/BREAKS.md:1-25`, `:34-52`); every commit message ends with `Open-breaks:` (`N/xtask/src/breaks.rs:69-82`) |
| `CHANGELOG.md` | official releases only, generated by `version cut` (`N/CHANGELOG.md:3-10`) |
| `docs/state/CHECKPOINTS.md` | dated, measured figures written by `cargo xtask checkpoint` (`NR/docs/state/CHECKPOINTS.md:3-4`, `:11`) |
| `docs/state/PENDING-DECISIONS.md` | open questions in three tiers (`:28`, `:148`, `:196`) |

**How agents are kept honest** (from `N/AGENTS.md`):

- "Done means" a list of checks (`:89-93`). "Gates, not vibes" (`:170`). "Dated facts, no promises" (`:167-169`).
- **"A number in a document is generated or measured, never typed"** (`:222`), held by `cargo xtask map`.
- A false statement is corrected where it stands, at once. A check a tool can make becomes a gate
  step (`:290-292`).
- No history in code comments after the file header, enforced by the `apart` step. Its ceilings
  "only go down" (`N/xtask/src/apart.rs:28-36`).
- No TODO markers: unfinished work gets a home in the roadmap or `BREAKS.md`
  (`N/xtask/src/docs.rs:141-150`; `N/AGENTS.md:260`).
- Another agent may share the working tree: commit only your own paths (`:15-17`).
- **Read cargo's own last lines, because a condensing wrapper can hide a failed test**
  (`:172-175`; `NR/docs/state/TRAPS.md:231-235`). This applies on this machine, which uses rtk.
- Protected paths need the owner's word: workflows, `deny.toml`, the toolchain, expected test
  values (`:264-268`).
- One heavy cargo job at a time (`:160-165`).

Noodle carries a lot of process weight: `AGENTS.md` is 330 lines, `docs/TREE.md` 2 111 lines and
`TRAPS.md` 705 lines. DroiDiorD should take the mechanisms, not the volume.

**DroiDiorD today**

- `AGENTS.md` has 11 rules (`D/AGENTS.md:1-27`).
- Plan and status live in one file (`D/AGENTS.md:24`). There is `docs/RENAME.md`.
- There is no handoff, traps, breaks or changelog file, and no decision log.
- Examples of drift Noodle's rules would catch:
  - a typed test count (`D/docs/PLAN.md:42`)
  - `cargo xtask update` named in `D/rust-toolchain.toml:2` and `D/.cargo/config.toml:5`, though
    the command is `bump` (`D/xtask/src/main.rs:11`, `:63`)
  - the brand rule (`D/AGENTS.md:25-27`) broken by 14 string literals that contain "DroiDiorD"
    (one is test data), for example `D/apps/droidiord/src/ui/settings.rs:203`,
    `D/apps/droidiord/src/updates.rs:210` and `D/xtask/src/main.rs:223`; messages also spell out
    `DROIDIORD_*` names (`D/xtask/src/main.rs:263`, `D/crates/droidiord-update/src/verify.rs:100`)

## 9. Plugin, extension and agent surface (for a future DroiDiorD automation story)

**Noodle's pieces**

- **`noodle-abi`** is a versioned C ABI in CLAP style. A plugin is compatible when its major
  version matches and its minor is at most the host's (`N/crates/noodle-abi/src/lib.rs:21-25`,
  `:82-86`, `:374-385`). **No host loader exists**, so it is a declaration only.
- **`noodle-sdk`** provides a `noodle-package.toml` manifest with capabilities such as
  `FileRead`, and a compatibility check (`N/crates/noodle-sdk/src/manifest.rs:1-59`, `:136-165`).
- **`noodle-protocol`** (the "door") holds verbs as pure functions over the catalogue. The schema is
  generated from the running build (`N/crates/noodle-protocol/src/lib.rs:1-11`;
  `N/crates/noodle-protocol/src/schema.rs:8`, `:23`). Errors carry a stable code, a next verb and a
  retry hint.
- **`noodle-mcp`** is an rmcp server over stdio.
  - The tools call the same functions as the CLI.
  - A refusal comes back as the door's error JSON, so the model can correct itself.
  - Each tool carries read-only, destructive and open-world hints.
  - It serves one client and one call at a time.
  - Resources and prompts are exposed (`N/crates/noodle-mcp/src/lib.rs:6-17`, `:251-502`, `:553-616`).
  - stdout carries only the protocol; logs go to stderr (`N/apps/cli/src/mcp.rs:1-3`).
- **The CLI's `apply`** is all or nothing:
  - JSON on stdout
  - exit 1 for a refusal, exit 2 for a usage error
  - `--check` for a dry run
  - an atomic write, so a running editor picks the change up (`N/apps/cli/src/apply.rs:1-8`)
- **"Three faces"** (D-74, `N/AGENTS.md:225`): every feature has a visual face, a text face and an
  agent face.

**What fits DroiDiorD.** Its core is already UI-free (`D/crates/droidiord-core/src/lib.rs:1`).
`schema::GROUPS` already describes every scrcpy flag (`D/AGENTS.md:20-22`). A thin
`droidiord-protocol` layer of pure verbs could serve both a `--json` CLI and an MCP server:

- `devices`
- `schema`, generated from `GROUPS`
- `query`
- `apply <config patch> [--check]`
- `mirror start|stop`
- `screenshot`

Mark install, uninstall, shell and push as destructive. Serve one call at a time. Never stop the
shared adb server (`D/AGENTS.md:18-19`). Skip a C ABI until a plugin actually needs one.

---

## 10. Apply to DroiDiorD (ranked)

Ranked by risk removed first, then by value for the effort. Effort: S is under a day, M is a few
days, L is larger.

1. **Guard `--uninstall`** (S). Delete only the recorded install folder, refuse unless its install
   record is present, and refuse root, relative and empty paths.
   - Noodle: `N/apps/cli/src/install.rs:140-148`; `N/crates/noodle-platform/src/install_os.rs:146-162`.
   - DroiDiorD: `D/apps/droidiord/src/main.rs:39-41`; `D/crates/droidiord-update/src/install.rs:160-187`.
2. **Never build with the release key present** (S). Build with no secret. Sign in a separate step
   with the key only in that step's environment, parsed in memory. Pin every action to a commit SHA.
   - Noodle: `NR/.github/workflows/publish-lane.yml:83`, `:88-111`; `N/xtask/src/release.rs:55-60`.
   - DroiDiorD: `DR/.github/workflows/droidiord-lanes.yml:43`, `:57-64`;
     `D/xtask/src/main.rs:156-164`, `:190-193`; `DR/.github/workflows/droidiord-ci.yml:22`, `:25`.
3. **Only CI-green commits reach any lane** (M). Dev publishes after `droidiord-ci` succeeds on a
   push. Nightly and Weekly republish Dev's commit when it changed. Stable checks the CI result.
   - Noodle: `NR/.github/workflows/latest-valid-commit.yml:29`; `NR/.github/workflows/nightly.yml:30-58`;
     `NR/.github/workflows/release.yml:97-115`.
   - DroiDiorD: `DR/.github/workflows/droidiord-lanes.yml:18-22`, `:32`.
4. **Version from the commit count, `0.0.N`** (S). Check out full history. Tag stable from the
   version, and require the release commit to name its own number. This also removes the `v0.1.0`
   tag collision. If adopted, set `fetch-depth: 0`.
   - Noodle: `N/crates/noodle-build-info/src/lib.rs:9`; `N/crates/noodle-build-info/src/commit_number.rs:30-120`;
     `N/Cargo.toml:9-13`; `NR/.github/workflows/release.yml:97-103`.
   - DroiDiorD: `D/Cargo.toml:16`; `D/xtask/src/main.rs:202`; `D/apps/droidiord/build.rs:13-31`;
     `DR/.github/workflows/droidiord-lanes.yml:44-45`, `:72-74`.
5. **A session log that survives release builds** (M). Add per-session files under
   `data_dir/logs` with 10 MiB rotation and keep 20, a pinned build header, and a flight-recorder
   dump with a backtrace on panic. Fatal startup errors go into the log, flushed, before the exit.
   `tracing_subscriber`'s `fmt` layer can write to such a file through `MakeWriter`; no new crate is
   needed.
   - Noodle: `N/crates/noodle-log/src/session.rs:85-99`, `:129-219`, `:283-324`, `:555-570`;
     `N/apps/editor/src/main.rs:207-271`.
   - DroiDiorD: `D/crates/droidiord-core/src/lib.rs:148-155`; `D/apps/droidiord/src/main.rs:8`,
     `:57`, `:71`; `D/crates/droidiord-core/src/panic_log.rs:26-43`.
6. **`panic = "unwind"` and keep debug info** (S). With unwind, a panic inside one device's tokio
   task becomes a `JoinError` instead of aborting every mirror. Keep line tables and the PDB as a CI
   artifact, not in the zip (Noodle archives none either). Report poisoned locks once and recover,
   instead of failing every later database call. Measure the binary size before and after.
   - Noodle: `N/Cargo.toml:190-195`; `N/crates/noodle-core/src/lock.rs:1-26`.
   - DroiDiorD: `D/Cargo.toml:100-105`; `D/crates/droidiord-core/src/store.rs:75`.
7. **A Job Object for scrcpy children, and orphan reaping at start** (M). Children then die even
   when the app crashes.
   - **Caveat:** start the adb server outside the job, for example `adb start-server` spawned by
     the app before any assigned child runs. Otherwise a scrcpy in the job that starts the server
     kills the shared server on exit, which breaks rule 7.
   - Noodle: `N/crates/noodle-platform/src/process_guard.rs:75-90`, `:260-308`, `:426-452`;
     `N/apps/editor/src/main.rs:236-246`.
   - DroiDiorD: `D/crates/droidiord-core/src/lib.rs:130-141`;
     `D/crates/droidiord-core/src/process.rs:22-34`; `D/AGENTS.md:18-19`.
8. **Harden the gate** (S).
   - Add `--locked` to clippy, build and test, and add `--no-fail-fast` to test.
   - Add a test-count floor.
   - Mark a red gate in the commit message with a commit-msg hook (`Gate: red at <step>`) and
     detect a green gate on a different tree.
   - Add a pre-merge-commit hook, and make `install-dev` skip marked commits.
   - Noodle: `N/xtask/src/gate.rs:14-22`, `:242-340`, `:573-601`; `N/xtask/src/breaks.rs:192-205`;
     `N/xtask/src/install_dev.rs:55-62`.
   - DroiDiorD: `D/xtask/src/main.rs:121-139`; `D/.githooks/pre-commit:1-10`.
9. **Turn the prose rules into gate steps, each with a planted fault** (S).
   - Layers from `cargo metadata`: `brand` < `droidiord-core` < `droidiord-update` and
     `droidiord-mirror` < `apps/droidiord`, with `gpui-kit` only in the app.
   - The literal product name only inside `crates/brand`.
   - `cfg(windows)` code only in named homes.
   - Noodle: `N/xtask/src/layers.rs:40-111`, `:226-255`; `N/xtask/src/gate.rs:408-426`;
     `N/xtask/src/planted.rs:9-20`.
   - DroiDiorD: `D/AGENTS.md:9-10`, `:25-27`; name literals such as
     `D/apps/droidiord/src/ui/settings.rs:203`.
10. **Refuse a newer database schema, and say so** (S).
    - When `user_version` is above the last migration, reuse the existing in-memory fallback and its
      visible error.
    - Copy the database aside before migrating.
    - Log setting decode failures.
    - Check the backup's format version.
    - Noodle: `N/crates/noodle-format/src/node_graph_file.rs:796-805`;
      `N/crates/noodle-format/src/lockfile.rs:182`; `N/crates/noodle-settings/src/lib.rs:722-751`, `:2104-2118`.
    - DroiDiorD: `D/crates/droidiord-core/src/db/mod.rs:17-31`; `D/apps/droidiord/src/main.rs:77-83`;
      `D/crates/droidiord-core/src/store.rs:406-416`; `D/crates/droidiord-core/src/backup.rs:12`, `:60-66`.
11. **Ship a first key, plus a release-key self-test** (S). Commit a fixture signed by the real key
    that must verify through the shipped entry point. Keep a "previous key" slot with key ids.
    - Noodle: `N/crates/noodle-update/tests/release_key.rs:1-41`; `N/crates/noodle-update/src/lib.rs:69-81`.
    - DroiDiorD: `D/crates/droidiord-update/release-keys.pub:1-6`;
      `D/crates/droidiord-update/src/verify.rs:58-60`, `:99-102`.
12. **Make the updater's network robust** (M).
    - Overall timeouts, and a 404 retry for assets.
    - Pin the stable asset to `v{version}`.
    - Put the signature in the manifest.
    - Publish rolling lanes through a draft swap instead of delete-then-create.
    - Keep the old lane tags resolvable for the rename.
    - Noodle: `N/crates/noodle-update/src/lane.rs:26-27`, `:41-44`, `:273-309`;
      `N/scripts/release/Publish-Post.ps1:4`.
    - DroiDiorD: `D/crates/droidiord-update/src/lib.rs:238-239`, `:255-261`;
      `D/crates/droidiord-update/src/stage.rs:33-64`; `DR/.github/workflows/droidiord-lanes.yml:76-79`.
13. **Give the exe an identity and harden DLL loading** (S). Embed the icon and VERSIONINFO with
    `embed-resource`, and watch the u16 limit. Call `SetDefaultDllDirectories` first in `main`; the
    app may run from `Downloads`.
    - Noodle: `N/assets/icons/embed.rs:15-64`; `N/crates/noodle-platform/src/dll_search.rs:16-30`;
      `N/apps/editor/src/main.rs:208-209`.
    - DroiDiorD: `D/apps/droidiord/build.rs:1-47`; `D/apps/droidiord/src/main.rs:24-66`.
14. **A small docs kit** (S).
    - Take `HANDOFF.md` (rewritten each session), `TRAPS.md` (move `D/AGENTS.md` rules 4 to 6 there),
      `BREAKS.md` with the `Open-breaks:` trailer (this fits the always-latest dependency policy),
      short D-nn decision files, a generated CHANGELOG, and a protected-paths list.
    - Add the rules "read cargo's own last lines" and "another agent may share the tree".
    - Generate numbers in docs, or drop them.
    - Fix the `cargo xtask update` references.
    - Noodle: `N/AGENTS.md:15-17`, `:116-120`, `:172-175`, `:222`, `:264-268`; `N/BREAKS.md:1-25`;
      `NR/docs/ARCHITECTURE.md:13-16`; `N/CHANGELOG.md:3-10`.
    - DroiDiorD: `D/AGENTS.md:1-27`; `D/docs/PLAN.md:42`; `D/rust-toolchain.toml:2`; `D/.cargo/config.toml:5`.
15. **Cargo build settings** (S).
    - `[resolver] feature-unification = "workspace"`, since `xtask` shares crates with the app.
    - `[profile.dev.package."*"] opt-level = 3` instead of the 15-entry list.
    - Own crates at `opt-level = 1`. This may shrink the render frames that forced the 16 MiB
      stack; measure before removing it.
    - A `dev-release` profile (thin LTO, 16 codegen units) for `install-dev`.
    - Noodle: `N/.cargo/config.toml:31-41`; `N/Cargo.toml:180-188`, `:206-215`.
    - DroiDiorD: `D/.cargo/config.toml:1-10`; `D/Cargo.toml:77-98`; `D/apps/droidiord/build.rs:32-40`.
16. **One obvious way, enforced by lints** (S).
    - Add `undocumented_unsafe_blocks = "deny"`.
    - In a root `clippy.toml`, `disallowed-methods` for `std::process::Command::new` and
      `tokio::process::Command::new`, so `process::std_command` / `tokio_command` (with
      `CREATE_NO_WINDOW`) is the only spawn path. Allowed sites use `#[expect(…, reason)]`.
    - Ban `std::fs::write` for state files once an atomic helper exists.
    - Noodle: `N/Cargo.toml:162-178`; `N/apps/cli/clippy.toml:5-8`; `N/xtask/src/determinism.rs:98-103`.
    - DroiDiorD: `D/Cargo.toml:65-75`; `D/crates/droidiord-update/src/install.rs:121`, `:142`, `:148`,
      `:170`; `D/crates/droidiord-update/src/platform.rs:47`, `:73`.
17. **Atomic writes for small state files** (S): temp file, sync, rename with retry.
    - Noodle: `N/crates/noodle-platform/src/atomic_file.rs:40-128`.
    - DroiDiorD: `D/crates/droidiord-update/src/install.rs:92`; `D/crates/droidiord-update/src/stage.rs:84`;
      `D/crates/droidiord-update/src/apply.rs:105`.
18. **Make the scrcpy installer fail closed** (S). Refuse an install when `SHA256SUMS.txt` is
    missing, and check download hosts against an allow-list.
    - Noodle: `N/crates/noodle-update/src/engines.rs:271-278`.
    - DroiDiorD: `D/crates/droidiord-core/src/binaries.rs:142-164`, `:181-189`.
19. **Errors with stable codes and a suggestion** (M). Later add a next verb and a retry hint for
    the CLI and MCP. Fold `friendly::classify` into it.
    - Noodle: `N/crates/noodle-core/src/error.rs:1-40`; `N/crates/noodle-protocol/src/errors.rs:29-59`.
    - DroiDiorD: `D/crates/droidiord-core/src/error.rs:3-24`; `D/crates/droidiord-core/src/friendly.rs:32`.
20. **Supply chain** (S).
    - A `deny.toml` (licences, advisories, sources) as a non-blocking CI job.
    - A daily dry-run dependency report posted to a single issue.
    - Build provenance attestation.
    - A smoke test of the published lane.
    - Noodle: `N/deny.toml:1-79`; `NR/.github/workflows/ci.yml:57-96`;
      `NR/.github/workflows/train-daily.yml:65-98`; `NR/.github/workflows/publish-lane.yml:115-119`, `:275`.
    - DroiDiorD: no equivalent; `bump` runs `cargo update` only (`D/xtask/src/main.rs:325-329`).
21. **Property tests for parsers** (S): the scrcpy `--list-*` parsers, `friendly::classify`, the
    mirror protocol byte layouts. Mark timing tests `#[ignore = "reason"]`.
    - Noodle: `N/Cargo.toml:60`; `N/crates/noodle-expr/src/property_tests.rs:448`; `N/AGENTS.md:135`, `:142-145`.
    - DroiDiorD: `D/crates/droidiord-core/src/friendly.rs:32`; `D/crates/droidiord-core/src/scrcpy/parse.rs`.
22. **An agent surface** (L, first step M). A `droidiord-protocol` layer of pure verbs, then a JSON
    CLI, then an rmcp stdio server, as in section 9.
    - Noodle: `N/crates/noodle-protocol/src/lib.rs:1-11`; `N/crates/noodle-mcp/src/lib.rs:6-17`;
      `N/apps/cli/src/apply.rs:1-8`.
    - DroiDiorD: `D/crates/droidiord-core/src/lib.rs:1`; `D/AGENTS.md:20-22`.
23. **Keep the PC awake while mirroring** (S), as an option.
    - Noodle: `N/crates/noodle-platform/src/keep_awake.rs:37-80`.

## Not checked

- GPUI's own DPI and manifest handling.
- Noodle's tray and editor update UI.
- The full text of the MCP instructions and the LLM evaluations.
- The middle of the `bump` and `forks` modules.
- Whether DroiDiorD's release size changes under `panic = "unwind"`. This needs a measurement.
