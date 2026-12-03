# Research: History of hook batches and large multi-agent batches

<!--
Filename: .agents/research/research_hook_parity_loop_history.md
Owner: Researcher (repo archaeology lane)
Handoff to: Architect (/hex-architect), /hex-plan
Scope: findings only; no recommendation (owner request).
-->

## Metadata

**Date:** 2026-12-02
**Domain:** ci-cd / process (repository history)
**Triggered by:** planning a batch of about 17 hook-parity changes (tracking issue [#417](https://github.com/grimoire-rs/grimoire/issues/417), children #418 to #434; `.agents/discussions/hook-parity-loop.md`)
**Expires:** 2027-06-02 (history is stable; re-check only the open-issue states)

## Direct Answer

No earlier hook batch had 17 items. The closest analogues are the 19-WP original hooks plan, the 16-issue sweep on one branch, and the settings and mod kinds. Findings below are grouped by the six questions. Nothing here recommends an organisation.

Method limits: `gh` commit dates on a squashed or rebased PR are finalize-time, not work-time, so durations come from plan Status blocks and ADR change logs. Retro ledger rows carry titles and severities only; their bodies sit in the inbox, much of it not in the checkout. Review-round counts are only as good as each plan's own record.

---

## 1. Earlier batches: size, split, parallel versus serial

| Batch | Vehicle | Size | Split |
|---|---|---|---|
| Hooks kind, original | PR #98, closed unmerged 2026-09-28 | 11 commits, +70302/-750, 251 files, 0 reviews (`gh pr view 98`) | `.agents/plans/plan_hooks_artifact_kind.md`: planned 17 WPs in 7 waves, ran 18+1 WPs in 8 waves (lines 44-50), 5 WPs added during execution (WP-R, S, T, U, V; lines 31-43). Squashed to 4 commits at finalize (line 9) |
| Hooks revival | PR [#176](https://github.com/grimoire-rs/grimoire/pull/176), merged 2026-10-04 | 14 commits, +72434/-788, 283 files | `.agents/plans/plan_hooks_pr98_revival.md`: WP-00 to WP-09 in 5 waves (lines 212-223). WP-01 is one XL serial "port base" (37 conflicts, lines 266-272). Wave 3 had three parallel WPs (02, 03, 04), wave 4 three (05, 06, 07) |
| Native dispatcher | PR [#246](https://github.com/grimoire-rs/grimoire/pull/246), merged 2026-10-26 | 8 commits, +15491/-5672, 161 files | `.agents/plans/plan_hook_native_dispatcher.md` lines 189-203: P0, P1, P2 strictly serial (spike gate, then Hat 1 structure before Hat 2 behaviour), then a contract wave CW, then P3 and P4 parallel, then P3b, P5, P6 parallel. Plus a review-row R1 pass |
| Gatekeeper follow-up | PR [#255](https://github.com/grimoire-rs/grimoire/pull/255), merged 2026-10-27 | 3 commits, +227/-67, 10 files; closes #248, #250 | single fix, no plan file |
| Registration ownership | PR [#412](https://github.com/grimoire-rs/grimoire/pull/412), merged 2026-12-01 | 4 commits, +1785/-524, 26 files | `.agents/plans/bugfix_plan_hook_registration_ownership.md` lines 185-211: P1 fix, P2 exec form (probe-gated), P3 records, all serial, one worktree "by necessity" |
| Issue sweep (16 issues, one commit each) | PR [#345](https://github.com/grimoire-rs/grimoire/pull/345), merged 2026-11-10 | 24 commits, +7926/-425, 88 files | `.agents/plans/plan_issue_sweep.md` line 416 and `.agents/goals/issue-sweep.md`: P1 (five serial steps), P2, P3 wave 1; P4 and P5 wave 2; P6 wave 3; P7 docs wave 4; four "landings" with a gate after each |
| Settings kind + 10 follow-ups | PR [#318](https://github.com/grimoire-rs/grimoire/pull/318), merged 2026-11-06 | 23 commits, +66143/-3879 | `.agents/plans/plan_settings_artifact_kind.md` (ten pipelines) and `.agents/plans/plan_settings_follow_ups.md` (#270, #274 to #283, five waves) run as two plans against one branch |
| Mod kind | PR [#385](https://github.com/grimoire-rs/grimoire/pull/385), merged 2026-11-23 | 6 commits, +30178/-1353 | `.agents/plans/plan_mod_artifact_kind.md`: 11 pipelines in 7 waves (`.agents/memory/hex.md` line 125), critical path 7 deep |
| Lock pin stability | PR [#339](https://github.com/grimoire-rs/grimoire/pull/339), merged 2026-11-09 | 9 commits, +79969/-10467 | `.agents/goals/lock-pin-stability.md`; three goal-loop runs, ten reviews, RF1 to RF14 |

What ran in parallel and what fell back to serial, with the stated reason:
- Original hooks plan: waves 1 to 3 had file-disjoint WPs; merge order was serialised (`E → F → G → H`) because `src/command/add.rs` sat in both WP-E and WP-H's file sets (`.agents/plans/plan_hooks_artifact_kind.md` lines 1350, 2172, 2175). The plan states "never share a wave with its dependency" and moved WP-O 5 to 6 when WP-R appeared (line 2184).
- Revival: WP-01 is "one XL serial unit" because adding `ArtifactKind::Hook` breaks every exhaustive match crate-wide, so no slice compiles alone; a cargo-feature gate was rejected as YAGNI (`plan_hooks_pr98_revival.md` lines 266-272). WP-00 sits alone in wave 1 so the Principle 9 diff tool exists before WP-01's gates (line 257).
- Dispatcher: P0 to P2 serial by design; P3 and P4 parallel "once CW fixes their shared core surface" (`plan_hook_native_dispatcher.md` line 204). The launcher acceptance suite was split off as P3b to remove a hidden P3 to P4 edge (PD-10, line 75).
- Registration ownership: serial because P1 and P2 share `hook_command.rs`, `hook_registrar.rs` and both acceptance files (`bugfix_plan_hook_registration_ownership.md` line 210).
- Mod plan: "two wave-one pipelines that each edit `status.rs` forced a serial start" (`.agents/memory/hex.md` line 129; plan PD-32 and line 446). Host allowed three live worker trees, so a ready set of four launched three first (plan line 446).
- Settings follow-ups: workers could not be spawned in the foreground; every spawn returned async (PD-30, `plan_settings_follow_ups.md` line 86).
- The three PR-sized hook plans after #98 (dispatcher, ownership, gatekeeper) were all authored and merged inside one to two days each.

## 2. Shared files that caused conflicts or ordering

Named in the records:
- `src/install/installer.rs`: rewritten by both PR #98 and main; the reason WP-01 of the revival could not be split (`plan_hooks_pr98_revival.md` line 268).
- `src/install/vendor.rs` (2867 lines), `vendor_claude.rs`, `vendor_codex.rs`, `vendor_qoder.rs`: parallel rewrites on main versus the PR; "auto-merged vendor files carry a stale PR hunk" is a listed risk (revival Risks, line 475). Also P2 of the ownership plan touches all four vendor files plus `hook_command.rs`.
- `src/install/hook_registrar.rs` (6884 lines): in P1 and P2 of #412, in dispatcher P4 and P5, and the most-touched file in hook commits since 2026-10-26 (9 commits by `git log --since=2026-10-26 --grep=hook`). Then `src/command/status.rs` and `src/command/add.rs` (6 each), `src/install/vendor_claude.rs` (5).
- `src/command/add.rs`: in both WP-E and WP-H of the original plan (serialised merge order), also the hand-rolled serializer at `add.rs:999-1030` (plan lines 975, 2172).
- `src/command/status.rs`: forced the mod plan's P0 to P1 serial start; hook status/api files `src/api/{artifact_status,hook_report,status_report}.rs` were unowned by any WP in the original plan and discovered at Stub gate (plan lines 2296-2314, "standing lesson": file-set cells scoped by subject, not by where code must live; four instances).
- `crates/grimoire-hook-core/src/pipeline.rs` (2463 lines), `projection.rs`, `projector.rs`: owned by P1 and P2 serially, then P3 and P4 after CW; #418 names `projection.rs` and `projector.rs` (`gh issue view 418`).
- Test files with one owner per wave: `test_hook_arming.py`, `test_hooks_qoder.py`, `test_hooks_boundary.py`, `test_hooks_flag_off.py` (dispatcher plan P4 row; ownership plan P1 and P2).
- Cross-wave files: `.github/workflows/verify-deep.yml`, `taskfile.yml`, `test/tests/test_docs.py`, `docs/src/content/docs/clients.md`, `src/export/family.rs`, installer test modules (revival line 262-265).
- Docs and records hit by every hook commit: `docs/src/content/docs/{hooks,hooks-troubleshooting,commands,stability}.md`, `catalog/hooks/README.md`, `catalog/skills/grim-usage/references/{consume,troubleshooting}.md`, `.claude/rules/subsystem-cli-commands.md`, `.agents/adr/adr_hook_native_dispatcher.md` (4 commits each since 2026-10-26).
- Rebase hazards from the sweep goal flow: a rebase onto a moving `origin/main` conflicted on an unmoved base (retro report `.agents/retro/reports/2026-10-26.md` P-2, P-3).
- Contract wave (CW) was used in dispatcher, mod, dependency-claims, install-record-cache plans to fix shared surfaces before parallel pipelines; the original hooks plan and the sweep had none, and the ownership plan had none ("one code pipeline at a time", line 210).

## 3. Defects found only after merge or by a live client run

- #98 (before merge, by execution): nothing armed. `grep -rn 'unimplemented!(' src/` returned zero yet the convergence body returned `Err(unsupported_kind())`; WP-J2 proved it by execution; new WP-R (`plan_hooks_artifact_kind.md` lines 44-50). `prune_orphans` deleted every installed hook on the next `grim update`; `grim uninstall hook X` parsed as a rule and would delete rule X's files; a cloned repo's committed `.grimoire/` armed a hook offline (WP-R, "WP-T SEC-1", lines 31-56). Check type implied by the records: an execution-level end-to-end run in a wave, not a stub-presence grep.
- #98 review round 1 (8 reviewers, Blocks): `A|B` matcher armed everywhere and fired nowhere; hook binding name from a repo file overwrote arbitrary files; documented preferred `${GRIM_HOOK_DIR}` argv form never fired; dispatch table unbounded, at 1 MiB every hook disarmed (plan lines 10-20).
- Revival: security review B1, a user's own `~/.codex/hooks.json` deleted or overwritten even with the flag off (D-16, revival line 456); review B1, a malformed global config turned hook-free install into exit 78, a Principle 9 regression (D-17, line 457); Windows branch-only vs main failure compare in D-25 (line 465).
- #246: `verify-deep` Principle 9 red after the first push, the new root `[workspace]` listed `"."` and cargo claimed the p9 checkout (`plan_hook_native_dispatcher.md` Progress Log, last row; retro P-24). `/hex-review xhigh`: 4 Blocks (nested rustflags dropped, forged exit 0 for a gatekeeper on non-object stdin and thread-spawn failure, a `cmd.exe` shadow) (row R1, line 482). Windows Copilot and Codex admission reverted because only emulated launches ran and Copilot denies a failing `preToolUse` (line 481). Plan states "verify-deep (Windows, macOS size and codesign) never dispatched" at the time of the PR.
- Post-merge of #246: gatekeeper whose handler gives no verdict treated as "no opinion" and the call proceeded (#248, #250, fixed by [#255](https://github.com/grimoire-rs/grimoire/pull/255) next day); open follow-ups [#247](https://github.com/grimoire-rs/grimoire/issues/247) (live Windows run of Copilot and Codex) and [#249](https://github.com/grimoire-rs/grimoire/issues/249) (clean Windows 11 first run) because no Windows host ran them.
- Post-merge of #176: `grim build` did not pass publish.toml metadata defaults to hook packages (PR [#191](https://github.com/grimoire-rs/grimoire/pull/191), merged the same day as #176, 2026-10-04); flag-off remedy named the project flag at global scope (commit `33d7312a`, closes #278, 2026-11-06); `grim add` armed hooks before consent was declared (commit `b25518d3`, 2026-11-18).
- Live-client defects after releases: [#409](https://github.com/grimoire-rs/grimoire/issues/409) (Claude Code rewrites `settings.json` through its schema, drops the `com.grimoire.managed` marker, grim then appends duplicates; `hook_registrar.rs` module docs already named it "an unverified risk"; created 2026-11-30, fixed in #412 2026-12-01); [#418](https://github.com/grimoire-rs/grimoire/issues/418) (Codex 0.173.0 rejects the answer for `permissionDecision:deny` without `permissionDecisionReason`, so a deny does not block; user report on grim 0.17.0). #418 is the batch's own opening defect.
- Never observed live: Qoder hooks. `qodercli` 1.1.64 not logged in; D-19 shipped Qoder armed on source evidence (revival line 459); E-3 "NOT RUN" on 2026-11-30 (`.agents/research/research_hook_exec_form_and_ownership.md` line 132); follow-up [#169](https://github.com/grimoire-rs/grimoire/issues/169) still open.
- Probes that changed an answer: PD-9 (2026-10-26) falsified Claude exec form because Copilot 1.0.91 fires Claude rows with argc=0; the 2026-11-30 probes (E-1 and E-2 green on Claude 2.1.332 and Copilot 1.0.117) re-opened it for Claude at global scope only (a70ef6ad, 2026-12-01); Copilot 1.0.117 does not read `~/.claude/settings.json` (research line 128). Copilot's `modifiedArgs` was never emitted; live probe showed `updatedInput` applies (`.agents/adr/adr_hooks_support.md` line 1751, 2026-09-28).
- Test defect class: "a regression test for a lost marker passes on HEAD when the run under test re-adds a marked element first" (`.agents/memory/hex.md` line 121).
- Windows is a recurring late failure class: the local harness replaced multi-minute CI round-trips (retro inbox `20260927T080012Z-9eb1e54f`; revival D-25 compared branch vs main). Herdr host has no Windows (owner memory note `herdr-host-has-no-windows`, outside the repository), so Windows proof there needs a CI deep run.
- Open hook issues that came out of earlier batches, still open: #85, #86, #87, #91, #95, #96 (from #98), #168, #169, #170, #171, #173, #174, #175 (from the revival's Deferrals, lines 482-497), #247, #249, #252.

## 4. Decisions made and later withdrawn or reversed

| Date | Decision | Reversal and stated reason | Evidence |
|---|---|---|---|
| 2026-08-14 to acceptance | D5 per-hook digest-pinned approval | A2: registry-scoped trust, "no one wants to review every hook" | `.agents/adr/adr_hooks_support.md` lines 324, 356-357 |
| 2026-08-28 | A2 registry-scoped `trust_hooks` | Partly reversed: per-workspace consent replaces the registry half; threat T3 uncovered otherwise; contract C-022 superseded | `adr_hooks_support.md` line 370; `.agents/adr/adr_hook_workspace_consent.md` lines 156-168 |
| 2026-08-16 and 2026-08-17 | C-008 launcher as shell string, amended twice (WP-B evidence, then WP-P0 audit) | Single-quoted assignment, `[ -f ]`, no `exec`, `--table`, opaque root token; `$PATH` fallback deleted | `plan_hooks_artifact_kind.md` line 712 |
| 2026-08-17 | Env vars `GRIM_EXPERIMENTAL_HOOKS` and `GRIM_ALLOW_HOOKS` | Deleted by owner ("a feature flag, not an opt-in", YAGNI); commit `24a14bb`, C-026 withdrawn; AGENTS.md records it must not be re-added | `plan_hooks_artifact_kind.md` lines 81-89; `AGENTS.md` environment table |
| 2026-09-28 | Revival vehicle: "PR #98 stays the vehicle" | Lead instruction: the revival branch supersedes #98 (D-1); #98 closed, #176 opened | `.agents/discussions/hooks-pr-98-revival.md` line 21; revival line 427 |
| 2026-09-28 | D-4: Qoder ships declined | D-19: ships armed global-only on source evidence, mutator declined | revival lines 432-433 vs 459 |
| 2026-09-28 | Copilot mutator planned as `modifiedArgs` | Live probe: `updatedInput` applies, `modifiedArgs` never emitted | `adr_hooks_support.md` line 1751 |
| 2026-10-25 | D9 "no second binary"; Decision D sh shim; A5; Decision G (never signal failure through exit code) | Reversed by `.agents/adr/adr_hook_native_dispatcher.md`: embedded `grim-hook`, error exit never forged | `adr_hooks_support.md` lines 19-40 |
| 2026-10-25 | O6, H3, PD-5, C-005, S-004, S-011 (backwards-compat machinery) | Withdrawn by owner the same day: hooks are experimental | `adr_hook_native_dispatcher.md` lines 5, 60, 79, 744; plan Progress Log row 2 |
| 2026-10-26 | Copilot and Codex in `HOOKS_WINDOWS_VERIFIED` | Admissions reverted; Claude only; live verification deferred to #247 | `plan_hook_native_dispatcher.md` Progress Log (P5 row) |
| 2026-10-26 to 2026-10-27 | D2 payload failure = fail-open | Gatekeeper with no usable verdict is now withheld (exit 1); ADR D2 amended | PR #255 body; commit `456858fb` |
| 2026-11-19 / 2026-11-22 | Hook-named consent record; per-kind prefix | Moved to one kind-free record at `"v": 2`, no migration (mods ADR D6); commit `24415c17` (`feat(consent)!`) | `adr_hook_workspace_consent.md` lines 217, 577; `.agents/memory/hex.md` line 135 |
| 2026-11-19 | Equal-trust ADR for shipped kinds | Owner-authorised refusal on one shipped kind, found in conflict only after the owner ruled "first" in discussion and architect review contested it | `.agents/adr/adr_artifact_trust_model.md` lines 68, 126; `.agents/memory/hex.md` lines 136, 150, 154 |
| 2026-10-26 vs 2026-11-30 | PD-9: Claude and Qoder ship shell form | Claude exec form at global scope after probes E-1 and E-2 | research file lines 97-141; commit `a70ef6ad` |
| 2026-11-06 | "Never reaped" shim (O6) text | Amended: old shim outlives runs scoped to a closure (C-N12) | `adr_hook_native_dispatcher.md` line 741 |

No `revert` commit touches hook code since 2026-08-01 (`git log --since=2026-08-01 --grep='^revert' -i` returned nothing). Reversal happened in ADR text and replanning, not in git history.

## 5. Duration and review rounds

- Original hooks: ADR round 2 re-validation 2026-08-14 (`adr_hooks_support.md` line 1831); execution gate decisions 2026-08-16; waves merged by 2026-08-17; squashed to four commits 2026-08-18; PR #98 created 2026-08-19. It then sat 40 days unmerged with 0 reviews and was `CONFLICTING` on 36 files after main moved 90 commits / 732 files (`.agents/discussions/hooks-pr-98-revival.md` line 8; `gh pr view 98`). Review: bounded Review-Fix Loop, 8-reviewer panel round 1, 2-reviewer fix-scoped round 2, all Blocks closed (plan lines 10-22); the adversary `codex:rescue` absent for the 7th run, a same-model substitute used (line 98).
- Revival: goal and plan 2026-09-28; PR #176 created 2026-09-28, merged 2026-10-04 (about 6 days, owner merge). Plan Status: "L3 approved after one fix round" (revival line 6); retro report `.agents/retro/reports/2026-09-29.md` records the harness friction of the run (parallel WP gates exhausted host memory and killed the orchestrator mid-WP-08; ledger `hex-execute-parallel-gate-oom`, severity high, status open).
- Dispatcher: plan written 2026-10-25, executed and merged 2026-10-26 (PR created 14:19Z, merged 18:36Z). Review: one `/hex-review xhigh` (4 Blocks, about 26 Warns), one fix pass with six parallel fixers plus a follow-up, then a convergence review (no new Block), a second small fix pass; three `task --force verify` gates; finalize ran twice (a remote P9 red between) (Progress Log last two rows).
- #412: plan 2026-11-30, reviewed once at plan scope (no Block, 2 High, 6 Warn), one code review call with 3 native seats plus codex, one fix pass (`4b025f33`), no second review call on the fix diff; merged 2026-12-01 about 6.5 hours after PR creation (`bugfix_plan_hook_registration_ownership.md` lines 269-284).
- Issue sweep: 16 issues, planned and executed 2026-11-10; one spec review, execute with four landings, review call 1 (native 0 Block / 18 Warn / about 30 Suggest, cross-model 4 Block), two inner fix rounds, one cross-model read of the delta; one #341 item left open by cap (PD-41); PR #345 created and merged the same day, 24 commits (`plan_issue_sweep.md` lines 592-626).
- Settings: ADR accepted 2026-11-04, PR #318 merged 2026-11-06; four outer cycles, three review calls spent, a refinement budget "2 of 4" (`plan_settings_artifact_kind.md` lines 6-7, `plan_settings_follow_ups.md` line 10).
- Mod: ADR drafted 2026-11-18 with 12 Blocks in round one and one new Block on re-validation; plan 2026-11-19; PR #385 merged 2026-11-23; pull request re-finalized after a follow-up #386 was folded in (`.agents/memory/hex.md` lines 123-142; plan Status).
- Lock pin stability: first run stopped 2026-11-05, second 2026-11-07, third extended by owner to review 10 plus RF10; three post-finalize CI passes (RF11, RF13, RF14); merged 2026-11-09; Windows failures 372 down to 11 (owner memory note `lock-pin-stability-stopped`, outside the repository).
- Install record cache: reviews 1 to 3, two RF passes, review call 3 of 3 approved 2026-11-16 (`.agents/memory/hex.md` line 158).

## 6. Recorded rules and pitfalls about loop behaviour

From `.agents/memory/hex.md` (Memory section):
- Line 141: a fix pass adds text, the new text carried the only Block of round two; re-validate the delta, not the old findings.
- Line 159: two review calls found the same defect class at a different line each, because each fix closed only the cited line; inventory every site of the class first.
- Line 160: before splitting a fix across pipelines, grep for the tests the fix breaks; one conflicting test lived in another pipeline's `app.rs`.
- Line 162: a shared cargo target needs a hard cap per run; one hung unit test held the build lock 24 minutes (`lane.sh` now wraps each run in `timeout 900`).
- Line 129: check hot-file overlap before promising a parallel first wave.
- Line 130: an upgrade fixture named after a feature-branch commit dies at `/hex-finalize`; generate it from a release binary.
- Line 198: the pre-commit hook denies any Bash command whose text holds the git commit subcommand, heredocs included.
- Line 202: after one rewrite a fix came back with a new Block; no second fix pass; remedy left to the owner.
- Line 121: a test can pass on HEAD for a lost-marker regression unless the element sits in a held group.

From `.agents/retro/ledger/` (titles; all `status` open or deferred):
- `hex-execute-parallel-gate-oom` (high): parallel heavy gates OOM the host and kill the orchestrator (`.agents/retro/reports/2026-09-29.md` P-1).
- `hex-execute-shared-target-stale-binary` (high): two trees on one `CARGO_TARGET_DIR` ran the other tree's test binary, so known-red units passed (inbox `20260927T081002Z-c7d5990f`).
- `hex-execute-narrow-inner-check`: a step's narrow check misses non-test compile, clippy and repo-wide unit tests, so only the gate finds them.
- `hex-execute-sibling-pipeline-dependency`: a step's contract read a sibling pipeline's tables that landed after its worktree was cut.
- `hex-execute-excerpt-fidelity`, `hex-execute-docs-step-unverified` (a broken taskfile surfaced only at the gate), `hex-execute-real-binary-claim-evidence` (a claim inferred from another value's error text spread into docs).
- `hex-execute-idle-suborchestrator` and inbox `20260927T063214Z-929c9f76`: a pass-driver sat idle about 50 minutes; async children do not reliably wake a stopped subagent. `hex-execute-stalled-worker-liveness`, `hex-execute-return-before-background-done`.
- `hex-loop-brief-inner-round-cap`: a brief with no round cap ran four inner rounds against a cap of 2. `hex-loop-stop-hook`: the goal stop hook re-fires repeatedly while legitimately paused. `hex-loop-branch-binding`: the goal cannot bind `{branch}` to an existing owner-chosen branch.
- `hex-finalize-preflight-halts` (high), `hex-finalize-rebase-linearizes-merges`, `hex-finalize-shared-origin-main`, `hex-finalize-zsh-refspec`.
- `hex-review-stalled-seat`, `hex-review-seat-probe-full-suite`, `hex-review-codex-stdin`.

From plans and goal files:
- Cap rules: refinement rounds 2 outer cycles in the hook goals (`.agents/goals/hooks-pr-98-revival.md` lines 50-56; `.agents/goals/plan-hook-native-dispatcher.md` lines 49-55); inner rounds do not count; a red landing gate spends a cycle in the settings follow-ups (PD-3, `plan_settings_follow_ups.md` line 59); sweep PD-5 and PD-41: after two inner rounds what the cross-model read finds is listed open, not fixed again (`plan_issue_sweep.md` lines 54, 90).
- Settings plan PD-26 and PD-3: only the orchestrator presses the full gate; at most two gates at once.
- Goal-file hygiene: DONE-block-only boxes; a client goal check refused DONE twice, causing three post-finalize CI passes in the lock-pin run (owner memory `lock-pin-stability-stopped`).

From owner feedback notes (outside the repository, `~/.claude/projects/.../memory/`):
- `feedback-review-loops-diverge` (2026-11-08, restated 2026-11-16): owner said loops "diverge from the real goal and cause more hallucination and regression". Evidence: reviews 6, 7, 8 of lock-pin each found new Highs as sibling shapes; records drifted from code. Rules: track convergence per area; lead with the functional verdict; doc inaccuracy is a Warn; hardening against a hostile repo is a Warn unless it deletes, overwrites or leaks; do not answer a hardening finding with a wider audit.
- `feedback-docs-after-implementation`: one sonnet docs pass after the last code fix lands.
- `feedback-few-worktrees-one-build`: shared `CARGO_TARGET_DIR`, at most about 3 edit-only worker worktrees, full gate only in one merged worktree; 10 leftover worktrees held about 73 GB; for small follow-up batches one full gate per merged batch, "six issues should take less than an hour".
- `feedback-one-pr-per-plan`: one branch, one PR for related phases.
- `feedback-heartbeat-for-long-subagents`: arm a background watcher (new commit, stall, ceiling).
- `commit-guard-fires-in-sibling-repos`, `ocx-global-breaks-task-verify`, `herdr-host-stray-tmp-git`: `task verify` environment traps on this host.

---

## Negative findings and dead ends

- No revert commits for hook work exist; "reversal" evidence is only in ADR and plan text.
- Commit dates on PRs #98, #176, #246, #345 are finalize-time (all within minutes), so per-PR work duration cannot be read from `gh`.
- The retro inbox and ledger bodies hold titles and counts only in the checkout; per-run timings were not recoverable for the hook runs beyond what plan Progress Logs state.
- `bugfix_plan_hook_registration_ownership.md` has an empty `## Schedule log`; its worker-level timings are not recorded.
- The 2026-11-05 retro reports (`.agents/retro/reports/2026-11-05*.md`) were not read in full; they cover the settings and lock-pin runs, not hooks.
- The `hex-loop`/goal-loop skill text itself was not read; only its recorded friction.
- The ADR files confirm "withdrawn" dates only for the items in section 4; no further reversals were found by grep in `adr_artifact_trust_model.md`.

## Leads

- Read `.agents/plans/plan_hooks_artifact_kind.md` lines 2296-2480 and the WP-J2 and WP-R sections: the strongest record of how a wave plan broke on file-set cells and a false "unimplemented zero" gate.
- Read `.agents/plans/plan_lock_pin_stability.md` and `plan_lock_pin_followups.md`: the largest loop with ten reviews; best source on per-area convergence data.
- Read `.agents/retro/reports/2026-11-05.md` and `2026-11-05-2.md` for loop friction in the settings and follow-up runs.
- Read `.agents/research/research_hook_exec_form_and_ownership.md` lines 97-141 for the probe method that avoided a login (Claude `-p`, scratch HOME).
- Check issues #418 to #434 bodies for which share files named in section 2 (not read here beyond #417 and #418).
- Check `.agents/research/research_hooks_pr98_drift.md` for the 36-file conflict list of the stale PR (not read in full).
