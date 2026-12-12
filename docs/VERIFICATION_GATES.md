# Verification gates

The gates answer different questions. Cheap source checks protect pull requests
before native compilation; Windows CI verifies the executable and portable
package; release acceptance verifies the real desktop experience. Manual hardware
checks are release criteria, not a requirement to repeat on every commit.

## Verification modes

| Gate | Required checks | What a pass means | What it does not mean |
| --- | --- | --- | --- |
| **SourceOnly** | Python source-policy and fixture checks, including public-dependency and action-pin policy, locale/README integrity, and package-safety checks. It must not invoke Rust/Cargo, download dependencies or the Windows App SDK runtime, launch a GUI, check out private SPM code, or request private credentials. | Source-level policy and fixture checks passed without downloads or a native build. | Rust compiles, native tests pass, a package is built, or the application works on Windows. |
| **Quick** | Formatting; resolved public-dependency policy; strict Clippy; debug staging of the pinned public Windows App SDK Runtime 2.5.1; and executed workspace tests, including the mandatory Reactor shutdown and workspace-validator suites. `-TestPackage` may narrow the workspace test packages, but never those two mandatory suites; the report records the requested package scope. Quick skips bindgen regeneration, release compilation and size validation, and real portable-ZIP creation/validation. | The selected fast native checks and executed tests passed on the CI Windows image. | Generated bindings are current, release binaries meet the size budget, a portable ZIP passes validation, or manual/release acceptance passed. |
| **Full** | Every existing full gate: source checks; formatting; strict Clippy; locked workspace tests that execute (including the workspace validator and Reactor shutdown tests); generated-binding consistency; one locked release build; staging the public Windows App SDK Runtime 2.5.1 package after SHA-512/SHA-256 verification and checking its exact file/PE inventory; safe portable-package creation and validation using those same release binaries; and the executable-size budget of **13 MiB (13,631,488 bytes)**. | The checked source builds and tests on the CI Windows image, the pinned local runtime and safe portable package pass automated checks, and the EXE fits the agreed CI budget. | Manual desktop behavior, feature parity, accessibility, every display/language combination, or clean-machine acceptance. |
| **Release acceptance** | A clean source checkout at the intended stable version tag, with build provenance tying the artifact to that tag/commit, plus actual desktop workflows on Windows. Exercise Settings and representative desktop operations; verify keyboard and focus order, UI Automation, Narrator, high contrast, text scaling, all ten locales at 100%/150%/200% DPI, and the self-contained package on a clean supported Windows machine. Confirm the pinned runtime loads from the application package and no WebView2 runtime, loader, helper, UI assets, browser modules or child processes are present in the inspected release paths. Record the Windows version, package identity/hash, exact steps, results and exceptions. | The named release candidate has passed the recorded real-machine acceptance cases. | Untested Windows versions, hardware, workflows or paths; do not generalize beyond the recorded matrix. |

`scripts/packaging/build-and-verify.ps1` accepts `-Mode SourceOnly`, `-Mode Quick`, or
`-Mode Full`; omitting `-Mode` means **Full**. The entry point requires PowerShell
7+, Python 3.14+ and Git for local provenance and cache fixtures. SourceOnly
does not require Rust, the Windows SDK, runtime downloads or private credentials.
Quick is the faster native feedback path, not a replacement for Full. Full retains
every existing compile, generated-binding, size and real-package gate; neither a
Quick test-package filter nor an optional timeout reduces Full or release
acceptance. `-SourceOnly` and `-SkipSourceChecks` remain available for legacy
callers; use `-Mode` for new commands.

Quick and Full run as independent CI jobs. Full remains the build job and produces
the portable artifacts. Release acceptance is required before claiming the
release candidate is fully accepted; it must not be silently treated as a check
that ran on every commit.

### Commands and results

```powershell
./scripts/packaging/build-and-verify.ps1 -Mode SourceOnly
./scripts/packaging/build-and-verify.ps1 -Mode Quick
./scripts/packaging/build-and-verify.ps1 -Mode Quick -TestPackage "PACKAGE_NAME"
./scripts/packaging/build-and-verify.ps1 -Mode Full
./scripts/packaging/build-and-verify.ps1 -Mode Quick -ReportPath target/quick-report.json `
  -TimeoutSeconds 0
```

Replace `PACKAGE_NAME` with an exact Cargo workspace package name. That option
narrows only Quick's ordinary workspace-test selection; the mandatory Reactor
shutdown and validator suites still execute. `-ReportPath` writes the aggregate
JSON report; `-TimeoutSeconds 0` means no global timeout. If a time budget is
specified, it applies across the whole invocation, not separately to each check.

The console reports each check as `[PASS]`, `[FAIL]`, `[ERROR]`, `[TIMEOUT]` or
`[NOT_RUN]`, then prints `RESULT`, `MODE`, a failed check when applicable, and a
next action. Exit codes are 0 when the requested scope passes, 1 for a gate
failure, 2 for invalid arguments or a missing tool/configuration/report error,
and 124 for a timeout. A partial report is written on failure when possible.
The schema-version-1 JSON fields are `schema_version`, `run_id`, `started_at`, `mode`, `result`,
`exit_code`, `duration_seconds`, `source` (`commit` and `dirty` when applicable),
`requested_test_packages`, `source_checks_skipped`, `validated_scope`, and `checks`.
Narrowed Quick tests use `selected-package-tests`, never `workspace-tests`, in
the validated scope. Each check has `id`, `name`, `status`,
`duration_seconds`, `exit_code`, `reason` and `command`; check statuses are
`pass`, `fail`, `error`, `timeout` or `not_run` in a completed report. While a
command runs, the partial report has `result: running`, a `running` check, and
no final exit code. Only checks run in that
invocation can be reported as passed; `not_run` checks and results from an
earlier SourceOnly invocation are never presented as fresh passes. Raw command
stdout stays in terminal logs; the aggregate JSON does not include secret
environment variables or credentials.

The previous source checks took about five seconds. The previously measured 11m6s CI run
is a historical reference, not a prediction for these modes. The feedback-time
benefit is not measured until the updated tests and CI have rerun; separate Quick
and Full runners can increase total compute even if Quick reports sooner.
