---
paths:
  - .github/workflows/**
  - .github/actions/**
  - .github/dependabot.yml
---

# CI Subsystem

GitHub Actions workflows for Grimoire build, test, lint, license, release.

## Design Principles

### 1. Taskfile is the single source of truth

Every check dev run locally MUST be Taskfile task. CI call task, not raw command. Kill drift between local + CI.

```yaml
# CORRECT
- name: Clippy
  run: task rust:clippy:check

# WRONG — will drift from taskfile
- name: Clippy
  run: cargo clippy --workspace --locked -- -D warnings
```

Raw commands in CI OK only for CI-only glue (artifact paths, GitHub annotations, `${{ steps.*.outcome }}`).

**Merge rule**: CI + Taskfile diverge → adopt stricter flags in Taskfile, CI call task.

### 2. Minimize duplication via composite actions

| Scope | Mechanism | When |
|-------|-----------|------|
| Steps within a job | Taskfile task | Same steps used locally and in CI |
| Steps across jobs in one workflow | Composite action (`.github/actions/*/action.yml`) | Setup sequences (checkout + toolchain + cache) |
| Jobs across workflows | Reusable workflow (`workflow_call`) | Shared CI pipeline patterns |

### 3. Never let lint block test results

Test results > lint results. Pattern: `continue-on-error: true` on linters + final gate step.

```yaml
- name: Check formatting
  id: fmt
  run: task rust:format:check
  continue-on-error: true

- name: Clippy
  id: clippy
  run: task rust:clippy:check
  continue-on-error: true

- name: Build
  run: task rust:build

- name: Test
  run: task rust:test:unit -- --profile ci

- name: Publish Test Results
  if: ${{ !cancelled() }}
  uses: EnricoMi/publish-unit-test-result-action@SHA
  with:
    files: target/nextest/ci/junit.xml

- name: Check lint results
  if: ${{ !cancelled() }}
  run: |
    if [[ "${{ steps.fmt.outcome }}" == "failure" || "${{ steps.clippy.outcome }}" == "failure" ]]; then
      echo "::error::Lint checks failed"
      exit 1
    fi
```

### 4. Share artifacts, don't rebuild

Build binary **once** in smoke job, upload with `compression-level: 0` and `retention-days: 3`, so rerunning one failed shard days later still finds it. Downstream jobs `download-artifact` not rebuild.

### 5. Security

- **SHA-pin every action** — `uses: owner/action@<full-sha>  # vX.Y.Z`
- **Minimal permissions** — declare at workflow level, elevate per-job
- **No secrets in `run:` steps** — use `env:` intermediary to block script injection
- **OIDC for cloud auth** — not static credentials
- **No self-hosted runners for public repos**

Elevated `id-token: write` (keyless Sigstore signing) lives in two workflows only: `release-ocx.yml` (called from the dispatched `release.yml`, signing in the `release-ocx` composite action) and `backfill.yml`. Both refuse any ref but `refs/heads/main`, because the certificate identity names it; `backfill.yml` also sits behind the `release-backfill` environment. Add no third signer without a new, documented identity ([workflow-release.md](./workflow-release.md)). A canary is signed by `release-ocx.yml` in its canary mode, so it adds none.

`canary.yml` is the one `workflow_run` workflow. That trigger runs with a write token in the base repository even for a fork's run, so the file checks out nothing, uses no action and only dispatches; `.claude/tests/test_workflows.py` pins it.

### 6. Concurrency

Every workflow:

```yaml
concurrency:
  group: ${{ github.workflow }}-${{ github.ref }}
  cancel-in-progress: ${{ github.ref != 'refs/heads/main' }}
```

Exceptions: `canary.yml` groups per triggering run and `prune.yml`, `backfill.yml` and `release-ocx.yml` use a fixed group that never cancels (reasons in each file). A reusable workflow (`acceptance.yml`) declares none. Inside it `github.workflow` is the caller's name, so the same group collides with the caller's and GitHub cancels the run as a deadlock. The caller's block covers its jobs.

### 7. The embedded hook launcher is size-gated

The `grim-hook` launcher (`crates/grim-hook`) is embedded in grim and runs on every hook event, so its size is a CI gate (budget 524288 B, 655360 B on musl; the release build also const-asserts it). Each job calls `task rust:hook:size TARGET=… BUDGET=… [BUILD=…]`, which builds `-p grim-hook --profile hook` and fails when the file is over budget.

| Job | Workflow | Covers |
|---|---|---|
| `hook-size` | `verify-basic.yml` | Linux gnu (with `cargo auditable build`, then `task rust:hook:audit` → `cargo audit bin`) and Linux musl |
| `hook-size-windows` | `verify-basic.yml` | `x86_64-pc-windows-msvc` through `cargo xwin build` in the `messense/cargo-xwin` container |
| `hook-size-macos` | `verify-deep.yml` | `aarch64-apple-darwin`, native build |

A new target adds a matrix row, never an inline `wc -c`.

Launcher execution is gated in `verify-deep.yml`, not `verify-basic.yml`:

| Job | Covers |
|---|---|
| `hook-size-macos` | codesign verification and exec-after-replace of the launcher, besides the size budget |
| `hooks-windows` ("Hook Acceptance (Windows)") | runs the Windows hook files `test_hooks_windows_launch.py`, `test_hooks_windows_replace.py` and `test_hooks_fixes_windows.py` against the cross-compiled `grim.exe` on `windows-latest`; needs a registry, so it runs only those files, not the whole suite |

Reproduce `hooks-windows` locally with the grim-wintest `run.sh` before dispatching.

### 8. The acceptance suite is sharded

`acceptance.yml` is the one reusable workflow that runs the suite: four shards, one merge, one published check. The floor is a property of the whole suite, so the merge judges it, never a shard.

| Job | Token | Does |
|---|---|---|
| `plan` | none | Lists the shard indices from the `shard-count` input (default 4) |
| `shards` | `contents: read` | `fail-fast: false` matrix on the caller's runner, so every shard reports: downloads the caller's binary, moves it to `test/bin/grim`, runs `task test:shard`, uploads `accept-junit-<os>-shard-<i>` (3 days, `overwrite: true`) |
| `merge` | `contents: read` | On `ubuntu-latest`, also after a failed shard: runs `task test:floor` over `accept-junit-<os>-shard-*`, uploads the merged `junit.xml` under the caller's artifact name |
| `publish` | `contents: read`, `checks: write`, `pull-requests: write` | The one write-scoped job, with no checkout, so no repository code runs beside the token |

| Caller | Runs | Check | Merged artifact |
|---|---|---|---|
| `acceptance-tests` in `verify-basic.yml` | `ubuntu-latest`, binary `grim-binary` | `Acceptance Test Results` | `acceptance-junit` |
| `acceptance-tests` in `verify-deep.yml` | one matrix leg each for Linux and macOS, binary `grim-<target>` | `Acceptance Test Results (<leg>)` | `deep-tests-<leg>`, which `test-results` reads as `artifacts/**/junit.xml` |

`platform-check-windows` in `verify-deep.yml` stays one job outside the floor: it runs the full suite unsharded against a native zot registry, and its Windows-only platform skips are not counted by `SKIP_CEILING`.
`principle-9` in `verify-deep.yml` runs `task test:old-grim` against the v0.15.1 release binary, checked against the SHA-256 pinned in its fetch step; a skip fails there, while the ordinary suite counts those skips under `SKIP_CEILING`.

`test/SUITE_FLOOR`, `test/SKIP_CEILING` and `test/XFAIL_CEILING` are one set for every leg (CI enforces them; the local `task test:parallel` only warns), so `SKIP_CEILING` holds the macOS count, which is the Linux count plus 4: three `test_broken_pipe.py` cases need Linux's `F_SETPIPE_SZ`, and one `test_export_marketplace.py` case needs a case-sensitive filesystem. A leg that adds a platform skip raises it in the same commit. The case count is the same on both legs, because a platform skip here skips each test, never a whole module at collection.

## Cost Factors

| Factor | Impact | Guidance |
|--------|--------|----------|
| **Job count** | 1 min minimum per job + ~8s startup | Combine short steps; split only when parallelism saves wall-clock |
| **Runner OS** | Linux $0.006, Windows $0.010, macOS $0.062 per min | Linux default; gate macOS/Windows behind Linux passing |
| **Artifact retention** | $0.008/GB/day; default 90 days | `retention-days: 1` inter-job, `3` where a rerun must find it, `7` debugging |
| **Cache** | 10 GB free, $0.07/GiB/month overage | `Swatinem/rust-cache` + `save-if: github.ref == 'refs/heads/main'` |
| **Duplicate builds** | A full Rust release build = 5-15 min | Share binaries via upload/download-artifact |
| **Matrix breadth** | N entries = N x job cost | `fail-fast: true` default |

Rust env to cut build time:

```yaml
env:
  CARGO_INCREMENTAL: "0"
  CARGO_PROFILE_TEST_DEBUG: "0"
```

## Recommended Actions (2026)

### Core

| Action | Version | Purpose |
|--------|---------|---------|
| `actions/checkout` | v4 | Repository checkout |
| `actions/upload-artifact` | v4 | Share files between jobs |
| `actions/download-artifact` | v4 | Receive shared files |
| `actions/cache` | v4 | Dependency caching |

### Rust

| Action | Version | Purpose |
|--------|---------|---------|
| `actions-rust-lang/setup-rust-toolchain` | v1 | Toolchain + cache + matchers |
| `Swatinem/rust-cache` | v2 | Cargo/target caching (standalone) |
| `taiki-e/install-action` | v2 | Install cargo tools (nextest, llvm-cov) |

### Quality + Infra + Security

| Action | Purpose |
|--------|---------|
| `EnricoMi/publish-unit-test-result-action@v2` | JUnit → PR annotations |
| `github/codeql-action/upload-sarif@v3` | SARIF → Security tab |
| `codecov/codecov-action@v5` | Coverage reporting |
| `go-task/setup-task@v1` | Install Taskfile runner |
| `astral-sh/setup-uv@v6` | Install uv (Python) |
| `softprops/action-gh-release@v2` | Create GitHub Releases |
| `aquasecurity/trivy-action@v0.33` | Vulnerability scanning |
| `actions/attest-build-provenance@v1` | SLSA Build Level 2 attestation |

No deprecated v3 artifact/cache actions. No `actions-rs/*`. Require Node 24+ runtime.

## Review Checklist

- [ ] Taskfile wrapping — every check callable via `task <name>`
- [ ] No command duplication — CI calls tasks, not raw commands
- [ ] Composite actions — repeated setup sequences extracted
- [ ] SHA pinning — every `uses:` has full commit SHA + version comment
- [ ] Permissions — explicit, minimal, at workflow and/or job level
- [ ] Concurrency — group + `cancel-in-progress` on non-main
- [ ] Cost check — no unnecessary `--release`; short artifact retention
- [ ] Annotations — problem matchers on; test results with `if: !cancelled()`
- [ ] Lint doesn't block tests — `continue-on-error` + final gate
- [ ] Artifact sharing — binary built once; downstream jobs skip rebuild
- [ ] Caching — `Swatinem/rust-cache` or equivalent; `CARGO_INCREMENTAL=0`
- [ ] No deprecated actions

## Authoring Workflow

Creating, modifying, auditing GitHub Actions workflow → follow sequence:

1. **Research** — Glob `.github/workflows/*.yml`, read existing structure. Read Taskfile to find which checks already have task definitions. Check action versions for deprecation; verify Node 24+ runtime.
2. **Cost analysis** — Estimate per-run cost via Cost Factors table above. Document estimate in PR description.
3. **Design** — Apply Design Principles (Taskfile wrapping, composite actions, lint doesn't block tests, artifact sharing, SHA pinning, minimal permissions, concurrency).
4. **Review** — Walk Review Checklist before merge.

### Tool Preferences

- **GitHub MCP** — `mcp__github__list_workflow_runs`, `get_workflow_run`, `get_workflow_run_logs` for structured run inspection. Fallback: `gh run list`, `gh run view`, `gh run view --log`.
- **`gh workflow run <name>`** — manual dispatch (no MCP parity yet).
- **WebFetch** — GitHub Actions changelog and deprecation notices.

### Handoffs

- To Builder — Taskfile changes needed by CI (Taskfile = source of truth)
- To Security Auditor — supply chain or permission review on new workflows

## Anti-Patterns

| Anti-Pattern | Fix |
|--------------|-----|
| Raw `cargo` in CI duplicating Taskfile | Call `task <name>` |
| Repeated setup across jobs | Composite action in `.github/actions/` |
| `@v4` tag without SHA | Pin by full commit SHA |
| Lint failure blocks test execution | `continue-on-error` + final gate |
| Binary rebuilt in every job | `upload-artifact` + `download-artifact` |
| Default 90-day artifact retention | `retention-days: 1` inter-job, `3` where a rerun must find it |
| No concurrency control | Add `concurrency:` block |
| `fetch-depth: 0` when not needed | Default `fetch-depth: 1` |
| `pull_request_target` + checkout of PR head | Use `pull_request` trigger for untrusted code |
| `cargo test` instead of `cargo nextest` | nextest is ~40% faster in CI |
| `--release` for unit tests | Debug; reserve release for published binaries |
| Saving cache on failed builds | `cache-on-failure: false` |
| Editing generated workflows directly | Edit the config (`dist-workspace.toml`) and re-run `dist generate-ci`. `release.yml` is generated by cargo-dist — manual edits get overwritten. Hand-written workflows (`verify-version.yml`) can be edited directly. |