# Development

## Prerequisites

- Windows 11 x64.
- Rust stable (MSVC toolchain); the workspace's minimum Rust version is in `Cargo.toml`.
- Visual Studio Build Tools with the Desktop development with C++ workload and Windows SDK.
- Python >=3.14 for catalog checks/source packaging.

Public builds use only this repository and public registries. The local
`crates/spm-contracts` crate is version 0.2.0; no SPM checkout or private token
is required. Ordinary desktop fences work without the optional private backend;
live SPM data needs an authorized backend installation, not distributed here.
See [SPM_BOUNDARY.md](SPM_BOUNDARY.md) for the contract and verification boundary.

Local validation and source-packaging scripts use the standard library,
including `tomllib` (available since 3.11), and support Python 3.14 or newer.
Windows CI separately pins Python 3.14 for repeatable worker setup. If the system
`python` is older, use `uv` without replacing it:

```powershell
uv run --no-project --python ">=3.14" python scripts/checks/check-locales.py
```

The same prefix works for other Python scripts. `scripts/dev/setup-toolchain.ps1` resolves
a compatible Python through `uv` and updates Rust stable, rustfmt and Clippy.

## Build and run

```powershell
cargo build --locked
uv run --no-project --python ">=3.14" python scripts/packaging/stage-winappsdk-runtime.py `
  stage --target-dir target --profile debug
./target/debug/pecofence.exe
```

The staging command downloads the pinned public Windows App SDK NuGet once,
verifies its hashes and places the audited runtime beside the executable.
Settings use native Win32 controls; no WebView2 loader or Edge WebView2 Runtime is
required. The watchdog should also be packaged beside the app.

For an isolated test instance, use a separate directory, `--portable`,
`--no-hide-icons` and a unique `PECOFENCE_INSTANCE`. Keep autostart disabled in its
configuration. Portable startup leaves the Windows autostart entry alone.
`--exit-after <milliseconds>` closes a smoke-test instance automatically.

### Build disk usage

Development and test builds disable debug symbols and incremental compilation
to keep `target/` smaller. Debug assertions and overflow checks remain enabled;
the tradeoffs are less detailed debugger/backtrace information and slower rebuilds.
Release builds retain line-table symbols for crash diagnosis. Six workspace crates
(`pecofence-core`, `pecofence-plugin-widgets`, `pecofence-mermaid`, `pecofence-plugin-spm`,
`spm-contracts`, and `pecofence-spm-transport`) use size optimization (`opt-level = "s"`);
renderer/platform/application keep performance optimization. The `pecofence.exe`
gate is 13 MiB (13,631,488 bytes);
the 59,158,503-byte SDK runtime inventory is measured and bounded separately.

For a debugger session, temporarily set `CARGO_PROFILE_DEV_DEBUG=2` (or
`CARGO_PROFILE_TEST_DEBUG=2` for tests). Incremental compilation can likewise be
enabled with `CARGO_PROFILE_DEV_INCREMENTAL=true` or
`CARGO_PROFILE_TEST_INCREMENTAL=true`. Unset the overrides afterward to return
to the low-disk defaults.

Changing profiles does not remove old symbols or incremental caches. To reclaim
existing development/test artifacts, run `cargo clean --profile dev`; the next
build/test will rebuild them. For cross-target builds, add
`--target x86_64-pc-windows-msvc`.

Runtime logging is separate from build artifacts. The app defaults to `info`;
set `RUST_LOG=warn` to reduce log output, or `RUST_LOG=debug` when diagnosing issues.

## Verification

```powershell
./scripts/packaging/build-and-verify.ps1 -Mode SourceOnly
./scripts/packaging/build-and-verify.ps1 -Mode Quick
./scripts/packaging/build-and-verify.ps1 -Mode Quick -TestPackage "PACKAGE_NAME"
./scripts/packaging/build-and-verify.ps1 -Mode Full
```

Replace `PACKAGE_NAME` with an exact Cargo workspace package name. It narrows
Quick's ordinary workspace tests only; the Reactor shutdown and workspace
validator suites remain mandatory. SourceOnly performs Python source-policy
checks only, with no dependency/runtime downloads, Rust/Cargo or GUI. Quick adds
formatting, resolved public-dependency policy, strict Clippy, debug runtime
staging and executed tests. Full runs all existing gates, including generated
binding consistency, release build and size checks, and real portable-ZIP
validation. Full is the default when `-Mode` is omitted; Quick or a narrowed
Quick test selection never reduces Full or release acceptance.

The entry point requires PowerShell 7+, Python 3.14+ and Git; SourceOnly needs
no Rust or Windows SDK. Add `-ReportPath target/verification-report.json` for a schema-version-1 aggregate JSON
report, or `-TimeoutSeconds 0` for an unlimited global time budget. A nonzero
timeout applies across the entire invocation. The console prints each check with
`[PASS]`, `[FAIL]`, `[ERROR]`, `[TIMEOUT]` or `[NOT_RUN]`, followed by `RESULT`,
`MODE`, any failed check and a next action. Exit 0 means the requested scope
passed; 1 is a gate failure; 2 indicates invalid arguments, a missing tool or
configuration, or a report error; 124 indicates timeout. Partial reports are
written on failure when possible. A report records only checks actually run in
that invocation as passed. Raw stdout remains in terminal logs; report JSON
contains no secret environment variables or credentials.

The legacy `-SourceOnly` and `-SkipSourceChecks` switches remain accepted for
older callers; prefer `-Mode` for new commands. See
[VERIFICATION_GATES.md](VERIFICATION_GATES.md) for the complete check matrix,
report fields and scope boundaries. See [RELEASING.md](RELEASING.md#ci-and-deployment-flow)
for authentication, cache boundaries and deployment triggers.

Quick and Full run as independent CI jobs. Full remains the build job and
produces portable artifacts. SourceOnly still takes about five seconds; the
previously measured 11m6s CI run is a historical reference. Do not claim an
optimization benefit until the updated tests and CI have rerun; separate runners
can increase total compute even when Quick provides earlier feedback.
Required source and headless/synthetic protocol tests cannot silently skip
failures behind feature gates. Live private-daemon integration is a separate
authorized private workflow; public test success does not prove it was run.
Packaging/immutable installation and build receipts are covered in
[RELEASING.md](RELEASING.md).

Some platform tests use real Windows APIs and a desktop session. They are not a
substitute for testing native menus, multiple monitors and supported Windows builds.

`powershell -File scripts/tests/test-display-layout.ps1` runs an isolated debug instance
and switches monitor-specific layouts through the display-change handler without
changing the OS displays. It checks recreated clock/note windows, a retained
collection window, retained-window recovery, per-layout quick-hide exclusions,
windows created during Peek and restoring current visibility policy afterwards. Logs and
the passing report are written under `.cache/display-layout-audit/`. This is a
native window regression check, not physical monitor hot-plug coverage.

After building the package binaries, `python scripts/tests/test-language-smoke.py`
opens an isolated portable Settings window, changes the configured languages
through the typed Settings application handler, and checks saved preferences and
preservation of names/autostart. It requires an interactive Windows desktop and
may briefly open a window; it keeps generated configuration and reports under
`.cache/`. The script checks the current user's autostart entries before and after
the run and expects them to be unchanged.

## Architecture

| Directory | Responsibility |
|---|---|
| `crates/core` | Platform-independent models, configuration, rules, geometry and translation |
| `crates/work-calendar` | Regional holiday and workday data |
| `crates/mermaid` | Dependency-free Mermaid parser and Sugiyama flowchart/Gantt layout engine |
| `crates/cli` | `pecofence-cli.exe` read-only queries, organizing suggestions, status and quit |
| `crates/spm-contracts` | Public shared SPM wire contracts (`0.2.0`), not the private daemon |
| `crates/spm-transport` | Named-pipe SPM transport actor and host IPC capability adapter |
| `crates/plugin-api` | Public plugin traits, scene/canvas commands and design tokens |
| `crates/plugin-kernel` | Plugin scope tree, capability registry and task supervisor |
| `crates/plugin-spm` | Live SPM panels (`board`, `ci_watch`, `issues`, `planning`) |
| `crates/plugin-widgets` | Clock, calendar, note, to-do and Mermaid diagram widgets |
| `crates/shell-contract` | Shared Win32 shell command wire contract |
| `crates/shell-extension` | Explorer context-menu COM DLL (`cdylib`) |
| `crates/platform` | Win32, shell, desktop integration and display-language detection |
| `crates/render` | Direct2D/Composition drawing, motion and glass |
| `crates/canvas-test` | Platform-free headless canvas and CPU rasterizer for plugin layout and snapshot tests |
| `crates/settings-ui` | Native WinUI 3 / Reactor Settings UI extracted from `crates/app` |
| `crates/app` | Native windows, input, application state and Settings UI |
| `crates/watchdog` | Records a crash in the session record and restores desktop icons after an abnormal app exit |
| `tools/bindgen` | Regenerates Win32/WinRT bindings into `platform`, `render` and `shell-extension` |
| `vendor/windows-reactor` | Patched WinUI 3 Reactor host framework for native Settings (excluded sub-workspace) |
| `vendor/windows-composition` | Patched `windows-composition` wrapper exposing raw Visual/Compositor accessors |
| `locales` | Shared native and settings messages |

Regenerate Win32 bindings with `cargo run -p tool_bindgen`. The definitions in
`tools/bindgen` generate platform, UIA, shell-extension, Composition and
GPU-glass bindings.

`vendor/windows-composition` carries the small upstream wrapper patch needed by
the renderer. Preserve its license files when changing or distributing it.

## Python verification tooling

The Python helpers require Python 3.14+ (including `tomllib`). Use `uv sync --locked`
and `uv run --locked ruff check scripts` to reproduce the declared development
tooling. The root pyproject is a virtual tools project; it is not the native
application and must not be uploaded to PyPI. Existing script diagnostics are
tracked separately from the configuration of this environment.
