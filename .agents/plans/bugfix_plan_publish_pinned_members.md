# Bug Fix Plan: Pinned members of the same manifest in `grim publish`

## Status

- **Plan:** bugfix_publish_pinned_members
- **Active phase:** 5 — Verify
- **Step:** finalized
- **Last update:** 2026-12-01 (/hex-finalize: release gate green, series kept as three commits on main `9ab3615c`; the merge is the owner's)
- State:   review
- Tier:    high
- Tier-grammar: 5
- Updated: 2026-12-01
- Next:    merge the pull request (the owner's step)

---

## Overview

- **Issues:** [#414](https://github.com/grimoire-rs/grimoire/issues/414) (both bugs, fixed here). Related and out of scope: [#413](https://github.com/grimoire-rs/grimoire/issues/413), which release `--pin` freezes for a `requires` range tag.
- **Scope:** small, two-way door. No CLI flag, exit code, JSON field, schema or wire format changes.
- **One branch, one PR:** `fix/publish-pinned-members`.
- **Research:** none persisted. The evidence is the root cause analysis of 2026-12-01, summarised below, reproduced with the 0.17.0 binary against a scratch `registry:2`.
- **Severity:** medium. Bug 1 blocks a merge-request check for every new member of a pinned bundle. Bug 2 leaves a partial publish on the registry.

## Bug report

**Bug 1, dry run.** A `publish.toml` declares skills and a bundle with `pin = true` whose members are `../skills/<name>:latest`. One member, `foo`, has never been published.

```
$ grim publish --dry-run --version 2.1.0
error: 'foo': tag not found
skill   …/skills/bar:2.1.0   sha256:47b0…  2.1.0,2.1,2,latest  dry-run
skill   …/skills/foo:2.1.0   sha256:1bfa…  2.1.0,2.1,2,latest  dry-run
bundle  …/bundles/sdc:2.1.0  -                                 failed
exit 79
```

The real `grim publish --version 2.1.0` of the same manifest pushes all three and exits 0.

**Bug 1, silent form.** With `foo` already published and then edited, `publish --dry-run --version 2.2.0` exits 0 and reports bundle digest `sha256:4affa579…`. The real run right after reports `sha256:fcd3ae5c…`. The dry run pinned the old `foo`. `publishing.md:839` promises that a preview digest equals the digest a real push reports.

**Bug 2, real run.** The same manifest on fresh repositories with `--no-cascade`:

```
$ grim publish --version 2.1.0 --no-cascade
error: 'bar': tag not found
skill   …/skills/bar:2.1.0   sha256:9a71…  2.1.0  pushed
skill   …/skills/foo:2.1.0   sha256:8f35…  2.1.0  pushed
bundle  …/bundles/sdc:2.1.0  -                    failed
exit 79
```

The skills are live and the bundle is not. The same happens with a channel version, because neither writes the `latest` tag the members name.

**Expected.** A dry run pins a member that the same manifest publishes to the digest this run would push, so its rows and digests match the real run. A real run that cannot pin a member refuses before anything is pushed.

## Root cause

> A pinned entry resolves its members against the live registry, and `grim publish` gives it no knowledge of what earlier entries of the same run write. A dry run writes nothing, and a run without cascade never writes the tag the member names.

| File | Lines | Role |
|---|---|---|
| `src/command/release.rs` | 795-828 | `pin_members`: `access.resolve_digest` on the member's own tag, `None` becomes `TagNotFound` |
| `src/command/release.rs` | 315, 445, 543, 641 | the four call sites, each before its dry-run return (346, 479, 575, 669) |
| `src/command/publish.rs` | 1246-1323 | the entry loop: one `release::run` per entry, no state passed between entries, first push at the first entry |
| `src/command/publish.rs` | 2053-2108 | `order_by_requires`: orders a pinned entry after the entries it names, by kind and repository, so the real run usually finds the tag |

- Present since the ordering landed (`e51bad72`, first released in 0.16.0). No commit after `v0.17.0` touches either file.
- Ruled out: works as designed (no doc, ADR or test asserts the failure, and `publishing.md:839` promises the opposite); another error source (`TagNotFound` has one site under `src/command/`); user error (floating members of the same manifest are not forbidden).
- Pattern check: only pin reads another entry's repository. The skip-existing lookup and the float guard read the entry's own repository, which no earlier entry writes, so they are correct in a dry run today.
- No test combines `--dry-run` with `pin`.

## Design

### Decisions

1. **A planned-tags map, consulted by pin only.** A dry pass records, for each entry it would push, the tags it would write and the preview digest. `pin_members` looks a floating member up in that map before it asks the registry. Rejected: a decorator over `OciAccess` that simulates every write. It needs ten forwarded methods and a route into the memoized seam, and only pin crosses entries.
2. **The lookup is by the literal tag, as pin resolves today.** A member with no tag resolves `latest`, which is what the registry client does for a bare reference (`registry_client.rs:292`). The tags an entry "would write" are exactly its dry-run report's `tags`, which already exclude a float the guard keeps and are empty for an entry skip-existing would skip. So the dry pass predicts the real run and no real-run pin changes. Whether a `requires` edge should instead pin by its version claim is the first open question.
3. **A real publish with a pinned entry plans first.** When at least one planned entry has `pin = true`, a real run makes the dry pass first and pushes only if it succeeds. This reuses decision 1 and needs no second rule. Rejected: a pre-flight that computes tag sets by hand, which would have to mirror the float guard and skip-existing and drift from them. Cost per entry: one more pack, one more git provenance read, and the planning pass's own registry reads (the skip-existing lookup, the float reads when the entry cascades, and a lookup for each pinned member the plan does not hold). A warning the pass emits prints again in the real pass (decision 6). A manifest with no pinned entry makes no planning pass and behaves byte for byte as today.
4. **A refused real run keeps the report shape.** It prints the error to stderr, as a mid-batch failure does today, and returns the planning pass's report with its exit code: rows `dry-run` or `skipped` for entries that planned, `failed` for the one that did not. Exit 79 for a missing member tag is unchanged. Rejected: returning an error document, which changes what a consumer of the JSON report receives for this failure.
5. **The pin error names the resolved reference.** Today a relative member fails `Identifier::parse` inside `member_error`, so the message is `'foo': tag not found`. With the resolved reference the message contains `'foo' (<registry>/<repo>:<tag>): tag not found`, which says which tag this run did not write. A bare reference shows `latest`, the tag it resolves.
6. **The planning pass is not silenced.** A pack warning, a float notice or a float-read warning prints once in the planning pass and once in the real pass. Rejected: suppressing diagnostics for one pass, which needs a switch through pack, the float guard and release for a cosmetic gain on a run that had warnings anyway. The upgrading note states it.

### Component contracts

- **C-001 `PlannedTags`** (`src/command/release.rs`, `pub(crate)`, `Default` is empty). `record(&mut self, repo: &Identifier, tags: &[String], digest: Digest)` stores one entry per tag under the pull-named `repo.registry_repository()`. `get(&self, id: &Identifier) -> Option<&Digest>` reads by `id.registry_repository()` and `id.tag_or_latest()`. A repository on another registry never matches, because the registry is part of the key.
- **C-002 `release::run_with(ctx, args, planned: &PlannedTags)`** (`pub(crate)`). `run(ctx, args)` calls it with an empty map, so `grim release` is unchanged. Each of the four kind paths passes `planned` to `pin_members`.
- **C-003 `pin_members(access, members, repo, push, planned)`.** For a member without a digest, `planned.get(&mid)` is read with the pull-named reference, before any push rewrite. A hit is baked as `mid.clone_with_digest(digest)` and no registry request is made for that member. A miss resolves on the registry as today. A member that already carries a digest is skipped as today.
- **C-004 Pin failures name the reference.** `TagNotFound` and `RegistryUnreachable` from `pin_members` carry `ArtifactRef::registry(kind, name, mid.or_latest())`. The message contains `'<name>' (<registry>/<repository>:<tag>): tag not found`, where `<tag>` is the member's tag, or `latest` for a bare reference. Whatever precedes the name (the kind, as `ResolveError` prints it) is not part of this contract. The exit code stays 79.
- **C-005 One pass over the entries.** The loop at `publish.rs:1246-1323` becomes a function that takes the ordered entries, a `dry_run` flag and a `&mut PlannedTags`, and returns the rows plus the failure exit code if an entry failed. It stops at the first failure, as today. After a row with status `dry-run` it records the entry's repository, the report's `tags` and its `manifest_digest`. A `skipped` row records nothing.
- **C-006 `publish --dry-run`** is one dry pass with a fresh map.
- **C-007 A real publish** with at least one pinned entry runs the dry pass first. On failure it returns that pass's report and exit code and performs no push, no description companion push and no announce. On success it discards that report and runs the real pass as today, with an empty map. With no pinned entry it runs the real pass only. Diagnostics of the planning pass are not suppressed (decision 6); the dry-run-only hints stay tied to `--dry-run` and never print in a planning pass.
- **C-008 Parity.** For a pinned entry, the digest a dry run reports equals the digest the real publish reports, as long as the registry does not change in between. Testable against a real registry only: `MemoryRegistry::push_manifest` hashes its own `ManifestKey`, not the wire body the preview hashes (`memory_registry.rs:105-113`, `release.rs:1210-1216`).

### User-experience scenarios

- **S-001** A pinned bundle names a member of the same manifest that was never published. `publish --dry-run --version 2.1.0` reports every row `dry-run` and exits 0. Nothing is on the registry afterwards.
- **S-002** The member is published, then edited. `publish --dry-run --version 2.2.0` reports the same bundle digest as the real `publish --version 2.2.0` that follows, and the published bundle's member id ends with the member row's digest.
- **S-003** A skill with `pin = true` requires `./b` of the same manifest (a `requires` edge, not a bundle member). The dry run reports both rows `dry-run` and exits 0, and after the real run the baked requirement ends with `b`'s digest.
- **S-004** Fresh repositories and `--no-cascade`: `grim publish --version 2.1.0 --no-cascade` prints a message containing `'<member>' (<registry>/<repo>:latest): tag not found`, reports the member rows `dry-run` and the bundle `failed`, exits 79, and nothing is on the registry.
- **S-005** A member named by a tag this run does not write, but which the registry holds (`:1` while publishing 2.1.0, or `latest` under `--no-cascade` after an earlier release): the pin takes the registry's digest, as today, in the dry run and in the real run. The same holds for a backport: the member's `latest` stays on a newer release, the row's `tags` leave it out, and both runs pin the newer release.
- **S-006** With `--push-registry`, the dry run still finds the member in the plan, and the baked id keeps the pull name.
- **S-007** A second run of the same version of a manifest with a pinned entry, where every entry is skipped: exit 0, every row `skipped`, as today. A run that skips the member and publishes a new version of the pinned entry pins the member's registry digest.
- **S-008** A manifest with no pinned entry behaves as today under every flag: when a later entry fails, the entries before it are `pushed`, which shows that no planning pass ran. The existing publish tests pass without a change.

### Error taxonomy

| Failure | Where | Exit | Remedy the message leads to |
|---|---|---|---|
| A pinned member's tag is neither written by this run nor on the registry | planning pass, before any push | 79 | name a tag the run writes, drop `--no-cascade`, or publish the member first |
| The registry cannot be reached while pinning | planning pass | 69, 80 or 81 as today | unchanged |
| Any failure only a push can show (a rejected blob, a tag that exists with other content) | real pass, as today | unchanged | unchanged |

### Edge cases

- `--only` leaves the member out of the entry list, so it is read from the registry, in both passes.
- A float the guard keeps is not in the row's `tags`, so the pin reads the registry and gets the kept release, which is what the real run pins.
- A member on another registry is never in the map.
- Between the planning pass and the real pass another process may change the registry. The real pass then fails as it does today. No lock is added.
- Two entries may name one repository; nothing refuses that. A dry pass plans both and the later one overwrites the map, while a real pass skips the second because the first wrote the version tag. That dry-run inaccuracy predates this plan and stays. The gate still refuses nothing a real pass completes.
- A float read that fails in the planning pass warns and plans every float moving, as a dry run does today; the real pass then fails closed.

### Constitution check

- **Principle 9.** No flag, exit code, JSON field, schema or layout moves. `publish --dry-run` exits 0 where it exited 79 for S-001, which the owner ruled a bugfix on 2026-12-01. A refused real run reports rows `dry-run` and `failed` where it reported `pushed` and `failed`; the status literals already exist. No deviation row.
- **Threat model, I2.** A dry run takes a digest from the content this run would push and publishes nothing. A real run bakes the digest the registry returns, as today.

## Parallelization

| Pipeline | Scope | Expected Files | Wave | Depends on | Marks | Status |
|---|---|---|---|---|---|---|
| P1 fix | C-001 to C-008; S-001 to S-008 | `src/command/release.rs`, `src/command/publish.rs`, `test/tests/test_publish_requires.py` | 1 | — | | merged |
| P2 records | docs and records for what P1 shipped | `docs/src/content/docs/publishing.md`, `docs/src/content/docs/commands.md`, `docs/src/content/docs/upgrading.md`, `catalog/skills/grim-usage/references/publish.md`, `docs/src/content/docs/json-interface.md`, `.claude/rules/subsystem-cli-commands.md` | 2 | P1 | | merged |

```mermaid
graph TD
  subgraph W1[Wave 1]
    P1[P1 fix]
  end
  subgraph W2[Wave 2]
    P2[P2 records]
  end
  P1 --> P2
```

- **Critical path:** P1 → P2.
- **Shippable after wave: 1** — both bugs are fixed; P2 only describes them.
- **Serial by necessity:** C-005 to C-007 call C-002, and both files hold tests for each other's contracts, so the code is one pipeline. P2 describes the final code. No contract wave: step 1 of P1 is the contract test.
- **Worktree:** one, the branch's own.

## Implementation Steps

### P1 fix

1. **Red tests.** No production change. Every test in this step compiles on HEAD and fails there.
   - `src/command/publish.rs`, driven like `run_dry_run_pushes_nothing` (`MemoryRegistry`, `Context::with_access`, `make_publish_args`), with a manifest that gives each entry a `repository` (`t/skills/a`, `t/bundles/s`) and a bundle source whose members are `../skills/<name>:latest`:
     - `a_dry_run_pins_a_member_the_same_manifest_publishes` (S-001): empty registry, every row `DryRun`, exit `Success`, no tag resolves afterwards.
     - `a_pinned_publish_refuses_before_any_push` (S-004, C-007): empty registry, `no_cascade` set on the args after `make_publish_args` builds them (it has no such parameter), the result is a report with exit `NotFound`, the bundle row `Failed`, and no tag of any entry resolves.
   - No parity test here: C-008 cannot hold on `MemoryRegistry`. It is the acceptance test below.
   - `test/tests/test_publish_requires.py`, with the file's own `_skill`, `_manifest`, `_entry` and `_assert_absent`:
     - `test_dry_run_pins_a_new_same_manifest_requirement` (S-003): `a` with `pin = true` requires `./b`; `publish --dry-run` exits 0 with both rows `dry-run`; both repositories are absent.
     - `test_dry_run_digest_matches_the_publish_after_a_member_edit` (S-002, C-008): publish, rewrite the member with `_write` (`_skill` writes the same body again), dry run at the next version, publish at that version, the two digests of the pinned entry are equal.
     - `test_dry_run_digest_matches_the_publish_on_a_backport` (S-005, C-008): the member's `latest` sits on a newer release, the manifest publishes an older line, and the dry-run digest of the pinned entry equals the real one.
     - `test_pinned_publish_refuses_before_push_without_the_member_tag` (S-004): `--no-cascade`, exit 79, the message contains the resolved `:latest` reference, both repositories are absent. `_assert_absent` checks `VERSION` only, so publish at `VERSION` or check the tag the test used.
   - Show them red: `cargo test a_dry_run_pins_a_member`, `cargo test a_pinned_publish_refuses_before_any_push`, `task test:parallel --force -- tests/test_publish_requires.py`.
   - Guards that are green on HEAD and must stay green, written in this step too: `test_second_run_of_a_pinned_manifest_skips_every_entry` and `test_a_skipped_member_is_pinned_from_the_registry` (S-007, the skip rule of C-005) in `test_publish_requires.py`; `a_publish_without_pin_makes_no_planning_pass` (S-008, the no-pin branch of C-007) in `publish.rs`, with an unpinned manifest whose later entry fails inside release before its push (a bundle member that escapes the registry root is one such failure) and whose first row is `Pushed`.
2. **Plan lookup in release (C-001 to C-004).** Add `PlannedTags`, `run_with`, the `planned` parameter of `pin_members` at its four call sites, and the resolved reference in the two pin errors. Update the four existing `pin_members_*` tests for the new parameter. Add in `release.rs`: `pin_members_takes_a_planned_tag_before_the_registry` (the map holds `latest`, the registry is empty, the baked id ends with the planned digest), `pin_members_reads_the_registry_for_a_tag_the_plan_lacks` (S-005), `pin_members_reads_the_plan_by_the_pull_name` (S-006, with a `PushTarget`), and `a_missing_member_tag_names_the_resolved_reference` (C-004).
3. **Passes in publish (C-005 to C-007).** Move the loop at `publish.rs:1246-1323` into one function with the `dry_run` flag and the map, with no change to what a row contains. `run` calls it once for `--dry-run`, and for a real run with a pinned entry calls it dry first and returns that report on failure, before the description and announce stages. Keep the dry-run-only hints at 1218-1236 on `args.dry_run`, so a planning pass prints none of them.
4. **Green.** The step 1 and step 2 tests pass. Then `task rust:verify`, and `task test:parallel --force -- tests/test_publish_requires.py tests/test_publish.py tests/test_bundles.py tests/test_release_requires.py` (S-007, S-008).
5. **Commit.** `fix(publish): pin members of the same manifest from the run's own plan`, signed off. The body states both effects: a dry run no longer fails or previews a stale pin, and a publish with a pinned entry refuses before any push when a member's tag is missing. Body ends with `Fixes #414`.

### P2 records

One pass after the P1 commit.

1. `docs/src/content/docs/publishing.md`:
   - near `:839` and in `{#pin}`: a pinned member that the same manifest publishes is pinned to the digest this run pushes for the tag the member names, in a dry run too; a publish with a pinned entry plans every entry before it pushes, and exits 79 with nothing pushed when a member's tag is neither written by the run nor on the registry.
   - `:1591-1596`, the fail-fast paragraph: a run with a pinned entry that fails while planning has pushed nothing, and its rows read `dry-run`, `skipped` or `failed`.
   - `{#requires-publish-order}`, `:1033-1035`: the sentence "A relative reference counts as an edge only when it names the exact sibling version tag" is wrong. `order_by_requires` matches on kind and repository and ignores the tag. Replace it with the rule and with the advice that matters now: a member tag the run does not write must already be on the registry.
2. `docs/src/content/docs/commands.md`, `{#publish}`: the dry-run sentence and the exit-code paragraph (79 before any push for a missing pinned member tag).
3. `docs/src/content/docs/upgrading.md`: one short entry with a "What you will see" block: a publish with a pinned entry plans every entry before it pushes (one more pack, git read and set of registry reads per entry, and any warning printed twice), and a run that used to fail after pushing its members now pushes nothing and reports those rows as `dry-run`.
4. `catalog/skills/grim-usage/references/publish.md` (`:136`, `:224-227`): the same two facts in the skill's words. `catalog/README.md` puts lifecycle behaviour in tier 2, so no version bump.
5. `.claude/rules/subsystem-cli-commands.md`, the `grim publish` row: the planning pass and the refusal.
6. Gates and commits: `task docs:check`, `task catalog:verify`, `task claude:tests`; `docs(publish): …` for the site and catalog, `chore(agents): …` for the rule row. Final gate: `task verify`.

## Verification checklist

- [ ] The step 1 tests fail on HEAD for the stated reason.
- [ ] They pass after steps 2 and 3, with no existing publish, bundle or release test changed except the four `pin_members_*` signatures.
- [ ] The reporter's reproduction (bar published, foo new, `publish --dry-run --version 2.1.0`) exits 0 against a scratch registry.
- [ ] `task verify` passes on the final tree.
- [ ] No drive-by change: the four near-copies of the release tail are not merged here.

## Risks

| Risk | Mitigation |
|---|---|
| The planning pass refuses a publish the real pass would have completed | It runs the same code as the real pass and the map mirrors the pushes; S-005 and S-007 cover the registry fallbacks; a manifest without pin never runs it |
| A real publish with pin gets slower and repeats its warnings | One extra pack, git read and a few registry reads per entry; stated in the upgrading note |
| A consumer of the JSON report sees `dry-run` rows in a real run | Only in a run that exits 79 and pushed nothing; the literal already exists; recorded in the upgrading note |
| The preview digest of a member differs from its pushed digest in some path | That would break the existing documented promise independently; C-008's test would show it |

## Open questions

All three were accepted as recommended when the owner started `/hex-execute` on 2026-12-01: the literal tag, one issue ([#414](https://github.com/grimoire-rs/grimoire/issues/414)), and `dry-run` for planned rows.

- [NEEDS CLARIFICATION: on a `requires` edge to an entry of the same manifest, should pin follow the literal tag (decision 2) or the version claim, so that a run whose version satisfies the claim pins its own digest whatever tags it writes?] Recommended: the literal tag. It leaves every real-run pin as it is today and leaves the claim question to [#413](https://github.com/grimoire-rs/grimoire/issues/413) in one piece. The claim rule would change real runs in three cases: under `--no-cascade` (pins this run where today it pins the registry's `latest` or fails), on a backport whose `latest` stays on a newer release (pins this run's 1.4.1 where today it pins 2.5.0), and for a range tag such as `./b:2.1` while publishing 2.3.0 (pins 2.3.0 where today it pins the newest 2.1.x). On a `requires` edge a bare reference and `:latest` are the same claim (`version_claim.rs:83`), so there is no bare-versus-latest distinction to keep. An earlier brief in this session recorded the claim rule as the owner's decision; it was this plan's author's proposal.
- [NEEDS CLARIFICATION: should one issue be filed for the two bugs, so the commit carries `Fixes #<n>`?] Recommended: yes, type Bug, label `area/registry`.
- [NEEDS CLARIFICATION: in a real run the planning pass refused, should the rows that planned read `dry-run` (decision 4) or a new appended status literal such as `planned`?] Recommended: `dry-run`. Nothing was pushed, which is what the literal already means, and a new literal needs the JSON reference, the schema and each consumer (`grimoire-vscode`, `grimoire-components`) to learn it for a run that exits 79 anyway.

## Review record

One spec review, plan-artifact scope, 2026-12-01: approve with fixes. It confirmed against the code that a dry pass with the map predicts the real pass (same float judgement, skip-existing before pin in all four paths, pull-named key, no stale tag read between the passes) and that exit 79 is the right class. One Block, three Warn and four Suggest findings were applied above: the Rust parity test was dropped because `MemoryRegistry` hashes a different body than the preview (C-008 moved to acceptance tests only), the C-004 message contract was corrected and a bare reference shows `latest`, the repeated warnings are named (decision 6), guards were added for S-007, the skip rule and the no-pin branch, and the step 1 brief, the stale fail-fast paragraph and the cost statement were fixed. One finding is the owner's: the status literal for planned rows in a refused run (third open question).

Code review, one call, 2026-12-01, over the working tree: four native seats (spec and convergence, quality and tests, security, docs) and one cross-model pass (codex, `gpt-6.1-sol`, read-only). No native seat raised a Block or High in the code. The spec seat confirmed C-001 to C-008 and found every C- and S- ID delivered, with C-007 partial for want of a test that a refused run pushes no description companion. The security seat found nothing: no path gives a real pass a non-empty plan. The docs seat found one false sentence (a first release does write `latest`; the planner's brief had said otherwise).

| # | Source | Finding | Rating |
|---|---|---|---|
| 1 | quality | the `planned` parameter of `release_entries` is dead, and the early return appears three times | Warn, fixed (see Spec Deltas) |
| 2 | spec | no test that a refused run pushes no description companion | Warn, test added |
| 3 | docs | "on a first release, `latest` is neither" is false | High, fixed |
| 4 | docs | "another entry of the same manifest" ignores `--only` and skipped entries; no remedy for the 79; two sentences over 25 words; `json-interface.md` names only exit 65 for a fail-fast stop | Warn, fixed |
| 5 | codex | two entries that publish into one repository: the dry pass keeps the later digest for `latest`, the real pass the newer release's | codex Block; triaged as the recorded edge case (two entries, one repository), dry-run preview only |
| 6 | codex | a skill and a pinned bundle that both target one repository and version: the gate tries to pin where the real loop used to skip the second entry | codex Block; triaged as the same edge case, a manifest that publishes two artifacts under one name |
| 7 | codex | a float read that fails lets the gate pass, and the real pass then fails after a member is pushed | codex Block; triaged as recorded (Edge cases): today's behaviour for any failing float read, not a regression |

Recorded, not changed: findings 5 to 7; a reference or digest that fails to parse records nothing and the pin then reads the registry (cannot happen after a successful release, and the comment says so); the announce stage has no test of its own for a refused run, since the early return sits before both stages and the companion test covers that return.

A stricter gate for finding 7 (the planning pass failing closed on a float read) is a follow-up, not part of this fix.

## Spec Deltas

Target: this plan.

- MODIFIED C-005: `release_entries(batch, dry_run)` creates its own `PlannedTags`; it takes no map. Every caller passed a fresh one, and a real pass never records, so the parameter was dead.
- MODIFIED C-001: `PlannedTags::get` is private to `release.rs`; `record` stays `pub(crate)`.

## Schedule log

- 2026-12-01T17:16:40Z · step P1/1 · model standard · work 4m (red tests: six red, four guards green)
- 2026-12-01T17:16:40Z · step P1/2-3 · model standard · work 5m (plan lookup and planning pass; targeted tests and 106 acceptance tests green per the worker)
- 2026-12-01T17:23:32Z · step P2/1 · model standard · work 3m (docs and records pass)
- 2026-12-01T17:23:32Z · review call 1 · four seats and codex · fix pass 1 dispatched
- 2026-12-01T17:39:29Z · fix pass 1 applied · integration gate `task --force verify` green on the final tree
