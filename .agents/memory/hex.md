# hex — swarm memory

Maintained by the hex skills. Small by contract: pointers and
preferences, not copies. Team-shared — commit it.

## Pointers

- Verification: `AGENTS.md` › "Build & Development Commands" — run
  `task verify` (full gate) before any merge; for docs-site work also
  `task docs:check` (URL contract, declarations, npm audit — added by
  `plan_docs_site_redesign.md` WP-B; needs Node 24, which `task verify`
  never does); `task rust:verify`,
  `task shell:verify`, `task claude:verify` are the per-subsystem dev-loop
  gates; `task catalog:verify` gates first-party catalog drift.
- Plan / ADR / spec conventions: `AGENTS.md` › "Workflow" › Planning flow.
  ADRs `.agents/adr/`, design specs `.agents/specs/`, plans (incl.
  `bugfix_plan_*`, `meta-plan_*`) `.agents/plans/`, research
  `.agents/research/`; one-off records at `.agents/` root. Templates:
  `.claude/templates/artifacts/` — the project's own, not hex's fallbacks.
- Spec home: `.agents/specs/` — the fold-back target; default ID-marker
  heading shape (no project-specific marker declared).
- Plan Status block: every `.agents/plans/plan_*.md` carries one; schema
  and per-skill mutation table in `.claude/rules/meta-ai-config.md` ›
  "Plan Status Protocol". Fast-path pointer `.claude/state/current_plan.md`
  is gitignored and per-worktree.
- Product knowledge: `.claude/rules/product-context.md` (canonical
  identity, related repos, comparable tools, research keywords; indexed
  from `AGENTS.md` › "Project Identity").
- Rule catalog: `.claude/rules.md` — "By concern" table routes to the rule
  for any given task before a file is open. Read it before planning.
- Key rules: `.claude/rules/arch-principles.md` (boundaries, invariants);
  four `src/**`-scoped subsystem rules (`subsystem-cli.md`,
  `subsystem-cli-api.md`, `subsystem-cli-commands.md`,
  `subsystem-file-structure.md`, the core and index of eight narrower `subsystem-*.md` parts) co-fire by design;
  `.claude/rules/quality-security.md` for security-sensitive surfaces;
  `.claude/rules/vendor-capability-watchlist.md` (data: `.agents/upstream-watchlist.md`) before patching a vendor
  renderer decline.
- Security-sensitive paths: `src/oci/**` (registry transport, auth),
  `src/command/login.rs` / `logout.rs` (docker-config credential
  read/write), `src/command/publish*` / `release*` and `catalog/**` (push
  bytes to a public registry). See the `perspectives.always` rules below.
- Constitution: `AGENTS.md` › "Core Principles" — nine binding principles.
  Principle 9 (Preserve Compatibility) is a hard gate on the road to
  1.0.0: breaking changes are prohibited, evolution is additive-only.
  Contract detail: `docs/src/content/docs/stability.md`,
  `.agents/adr/adr_render_layout_stability.md`.
- Discussions: `.agents/discussions/` (hex default) — `/hex-discuss`
  artifacts; `State: active` there arms the hex-state no-edit rule. Most recently drained: `agent-opencode-permission.md` (→ loop, 2026-12-09).
- Worktrees: agent worktrees at the hex default `.agents/worktrees/`
  (gitignored); human feature worktrees are siblings `../grimoire-wt-<topic>`
  (`AGENTS.md` › "Workflow"). Whoever creates one removes it.

## Preferences

```yaml
# hex config, vocabulary v2. Unknown keys warn once and are ignored.
models:
  fast-balanced: sonnet
  deep-reasoning: opus
  overrides:
    # Mirrors the owner's global model-routing policy: review and
    # non-mechanical implementation run deep at every tier.
    reviewer:security: deep-reasoning
    reviewer:quality: deep-reasoning
    reviewer:spec: deep-reasoning
    builder:implement: deep-reasoning
adversary: codex:rescue

perspectives:
  always:
    # Registry transport + credential read/write.
    - role: reviewer:security
      when: "src/oci/**"
    - role: reviewer:security
      when: "src/command/{login,logout}.rs"
    # Anything that pushes bytes to a public registry.
    - role: reviewer:security
      when: "src/command/{publish,release}*"
    - role: reviewer:security
      when: "catalog/**"
    # AGENTS.md: CLI changes require a catalog + docs drift review.
    - role: doc-reviewer
      when: "src/command/**"

research-axes:
  - OCI spec evolution (artifactType, subject/referrers, empty-config compat)
  - registry ecosystems (GHCR, Docker Hub, GitLab, Harbor) and their gaps
  - vendor AI-config layouts and capability differences
  - skill / rule / agent authoring conventions across clients
  - package-manager UX and lockfile design
  - discovery and indexing without a hosted service
```

- Security review here means the registry transport, credential handling,
  and publish paths named under Pointers — not the render/format code that
  merely passes bytes through.
- Stability is a review perspective in its own right: any diff touching a
  schema, an install layout, or a renderer is checked against Principle 9
  before anything else, regardless of tier.
- Codex reviews run on Sol 6.1 (owner, 2026-10-22): every cross-model
  adversary call passes the model explicitly — `codex exec -m gpt-6.1-sol …`
  direct, `--model gpt-6.1-sol` on `codex:rescue` — because the global
  codex default (`model` in `~/.codex/config.toml`) is a different model;
  that file's `review_model` covers only codex's native `/review`.
  `nox-review` has no model flag and inherits that global default.

## Memory

- **Active plan (2026-12-09, hex-plan xhigh, from the discussion below):** `.agents/plans/plan_native_vendor_keys.md`, state `plan-approved`, branch `hex/agent-opencode-permission`, next: `/hex-execute .agents/plans/plan_native_vendor_keys.md`. Design: `.agents/adr/adr_native_vendor_keys.md` (Proposed, D1 to D23, supersedes `adr_structured_vendor_metadata.md`) and `.agents/specs/design_native_vendor_keys.md`. Waves 1 to 3 (P0 proofs, RS, contract wave, NK1, RN, CG, BT) need no owner act; wave 4 (VG) and wave 5 (DOC, REC) wait on owner gate OD-1 (Constitution Deviation CD-1: gate the Claude and Qoder verbatim path). Discover anchors: `.agents/research/research_native_vendor_keys_plan_discover_20261209.md`.
  - Note for the next `/hex-init`: the configured adversary `codex:rescue` is not installed as a skill on this host (2026-12-09); the plan review called `codex exec -m gpt-6.1-sol --sandbox read-only` directly. The four `models.overrides` rows name `deep-reasoning`, which the vocabulary rejects, so they are ignored.
- **Discussion drained (2026-12-09, → loop):**
  `.agents/discussions/agent-opencode-permission.md`, planned as `plan_native_vendor_keys.md` (above), branch `hex/agent-opencode-permission`. Uncommitted on `duo` with its seven research artifacts (`.agents/research/research_agent_opencode_permission_*_20261209.md`, `research_agent_vendor_passthrough_*_20261209.md`, `research_tool_restriction_cross_client_audit_20261209.md`). From [#464](https://github.com/grimoire-rs/grimoire/issues/464): harness fields grim does not type are authored as `metadata` keys `native.<client>.<path>`, parsed a second time as YAML, for agents, skills and rules; it supersedes the Proposed `.agents/adr/adr_structured_vendor_metadata.md`.
  - Owner rule: no per-key allowlist; a new upstream field must not wait for a grim release. Unmarked unknown `<client>.<field>` keys keep the typo warning and drop.
  - Owner rule: precedence for every client is generated or common value, then typed key, then native key; each native key replaces exactly the node its path names. `native.<client>` with no field is refused (exit 65).
  - Owner rule: native fields grim lists as harmless pass; command-running and unknown fields need workspace consent. The same gate covers today's ungated Claude and Qoder verbatim path for unknown top-level agent keys.
  - Owner rule: grim derives an OpenCode (and Kilo) `permission` block from `tools` by default, in the V1 form; where a harness has no target, grim keeps installing and warns at build and install.
  - Two issues not yet opened, both out of this work: moving the OpenCode agent render to V2; a render-revision stamp so `grim status` sees an output written by an older renderer.

- **Active plan (2026-12-03, hex-plan xhigh, from the Proposed ADR):** `.agents/plans/plan_index_views.md`, state `plan-approved`, branch `hex/adr-index-views`, next: `/hex-execute .agents/plans/plan_index_views.md` for grim pipelines GP1 to GP3 only. GP4 waits on gate F1 (pilot recorded, rulings accepted); every indexer pipeline (CW-I, IP1 to IP7) needs a run with an indexer grant. Planner rulings R1 to R3 (OQ1 reading A with mark (d), OQ2 no grim `namespace` field, OQ3 assume paths encode the org tree) are the planner's, not owner decisions. Discover anchors: `.agents/research/research_index_views_plan_discover.md`.
  **Pitfall:** the indexer's pinned conformance check reads only `test/data/conformance`; the grim-owned case file needs a second pinned path there, never a place inside grim's indexer-generated tree.

- **Design complete (2026-12-03, hex-architect xhigh, dossier fast path):** `.agents/adr/adr_index_views.md` (Proposed, D1 to D15) with `.agents/specs/design_index_views.md`, uncommitted on branch `tri`. Next: `/hex-plan "Index views, per .agents/adr/adr_index_views.md"`, planned and built mostly in `grimoire-rs/indexer`.
  - Decision: an operator-authored `views.toml` at the index repository root (flat list, stable ids, parent pointers, downward inheritance by concatenation), compiled into a published view list named by an additive `views` member of `c/root.json`; the site is the only picker; a view exports as one `[[registries]]` entry.
  - Three open questions wait for the owner, each with the architect's recommendation: what a parent view shows and what a folder mark writes; whether grim gains a `namespace` search field at all; whether registry paths encode the org tree (a pilot index is rollout step 0).
  - Review: spec, quality, security, a research gap check and one codex pass; 31 fixes in one pass, one spec re-validation, 5 follow-up fixes applied by the orchestrator. The orchestrator's rulings (not owner decisions) include: 80 patterns per list everywhere, no leading `-`, no `/` in a class and no `**` in braces in the view subset, a view id may not equal the index's registry alias.
  - After re-scoring, the recommended option ties "nothing new" at 44; it wins on the owner's layering and side-view requirement, not on the score.
  Research: `.agents/research/research_index_views_{architecture_map,layering_precedent,design_gap_check}.md`.
  **Pitfall:** codex labelled seven findings Block where this project's rule gives one or two; re-grade its severities against `quality-core.md` before deciding on a re-validation.

- **Discussion drained (2026-12-03, → architect):**
  `.agents/discussions/index-audience-views.md`, next: `/hex-architect .agents/discussions/index-audience-views.md` (tier `high` or above). One company index instead of one per business unit, made usable by two additive changes: every search surface shows the index namespace as the package's owner, and the index site gets a settings panel to build, share and export filters plus a list of published named views.
  - Owner decisions: views are published in the index; a view reaches a config as a copied `[[registries]]` entry, never a live reference; the operator may mark a default view; the site is the only picker in the first release; shareable URLs use readable query parameters.
  - grim reads no view list. The site must match globs as `src/config/registry_filter.rs` does, proven by one shared case file.
  - The assistant's recommendations, not owner decisions: ownership display in the same ADR, no author-declared audience field, client-side filter editors and access control out of scope.
  - Five open questions ride with recommendations, first among them a separate grim key for namespace matching, because registry paths may not encode the team.
  - The ADR lives in this repository; the site work is planned and built in `grimoire-rs/indexer`.
  Research: `.agents/research/research_index_audience_views_{recon,prior_art,community,competitive}.md`.
  **Pitfall:** a `cd` into a sibling repository inside one Bash call moves the session's working directory there; use absolute paths.

- **Active plan (2026-12-02, hex-plan xhigh, no ADR):** `.agents/plans/plan_hook_parity_loop.md`, state `plan-approved`, branch `hex/hook-parity-loop`, next: `/hex-execute .agents/plans/plan_hook_parity_loop.md`. Seventeen issues [#418](https://github.com/grimoire-rs/grimoire/issues/418) to [#434](https://github.com/grimoire-rs/grimoire/issues/434); contract wave, then three code pipelines (response, envelope/dispatch/arming, registration), then fixture and live proof, then one serial records pipeline. Planner rulings PD-1 to PD-15 are the planner's, not owner decisions; PD-9 diverges from the discussion's `.gitignore` wording for #424 (`.git/info/exclude`, untracked intent kept).
  **Pitfall:** one commit per issue with a contract wave and cross-pipeline issues needs a trailer per working commit (`Hex-Issue: #N`) and a recompose by trailer at finalize; the schema golden is regenerated per commit, never merged by hand.
  **Pitfall:** on this host Agent spawns return asynchronously even when the brief says foreground; wait on the completion notice, never poll the transcript file.

- **Discussion drained (2026-12-02, → loop):**
  `.agents/discussions/hook-parity-loop.md`. One unattended loop fixes the 17 hook-parity issues [#418](https://github.com/grimoire-rs/grimoire/issues/418) to [#434](https://github.com/grimoire-rs/grimoire/issues/434) (tracked in [#417](https://github.com/grimoire-rs/grimoire/issues/417)) and ends in one pull request from `main` with 17 linear commits, one `Fixes #N` each.
  - Owner rule: everything a hook can do in a native client is reachable through grim, by passthrough where no common concept exists; the loop proves it with a parity matrix per client.
  - Owner rule: additive only. No existing hook interface breaks except through the two bug fixes (#418, #419).
  - Owner decisions: open passthrough for vendor-native events (#421); the shell-tool mutator refusal is lifted (#427); project scope only through an untracked file, so Qoder gets it and Codex and Copilot stay global-only (#424); native handler types are registered as written beside the launcher (#431); six new clients are built and listed as supported without a live run (#434); work without a live run still closes its issue.
  - Loop grant, for this loop only: push its feature branch, open the pull request, dispatch CI including the deep tier. It never merges and never pushes to `main`.
  - Five open questions ride with recommendations, first among them how #421, #429 and #431 stay additive against the items `stability.md` freezes.
  Research: `.agents/research/research_hook_parity_loop_{recon,delivery_shapes,history}.md`.
  **Pitfall:** `ProjectionRow` (seven issues), `assemble` (four) and `hook_registration` (five) are true conflict zones; cut pipelines along them, not along issue numbers.

- **Active plan (2026-12-01, hex-plan high, no ADR):** `.agents/plans/bugfix_plan_publish_pinned_members.md`, state `review`, finalized 2026-12-01 on `fix/publish-pinned-members` onto `main` `9ab3615c` ([#414](https://github.com/grimoire-rs/grimoire/issues/414)), next: the owner merges the pull request. Two `grim publish` bugs with `pin = true`: a dry run resolves a member of the same manifest on the registry (fails 79, or previews a stale pin), and a real run without cascade pushes the members and then fails on the pinned entry. Fix: a planned-tags map that `pin_members` reads first, and a planning pass before the first push when an entry pins. Eight contracts, eight scenarios, P1 fix then P2 records. Out of scope: [#413](https://github.com/grimoire-rs/grimoire/issues/413). Two open questions ride with recommendations; the plan's decisions 1 to 5 are the planner's, not owner decisions.
  **Pitfall:** on a `requires` edge a bare reference and `:latest` are the same claim (`version_claim.rs:83`); only a bundle member's tag is literal.
- **Active plan (2026-11-30, hex-plan high, no ADR):** `.agents/plans/plan_error_presenter.md`, state `review`, finalized 2026-11-30 onto `main` `011f5299`, next: the owner merges the pull request (executed on `hex/plan-error-presenter`; extension branch of the same name in `../vscode-wt-error-presenter`, unpushed; open points for the owner are in the plan's last Schedule log entry). TUI and VS Code error presenter with reason-keyed fix actions. Research: `.agents/research/research_error_presentation_patterns.md`. 20 contracts, 20 scenarios. Part A (this repo): P1 TUI presenter (seven serial steps, `hard`), then P2 docs. Part B (`grimoire-vscode`): P3, its own pull request. No contract wave. One spec review round and one re-validation pass; the last C-019 rewrite is unreviewed.
  - Three open questions ride with recommendations: where Part B runs; two deviations from `adr_anchor_escape_recovery.md` (D-1 exit-code keying for auth, offline and unreachable registry; D-2 a `Close`-only notice for an anchor escape); whether the error dialog opens by itself.
  - The planner's rulings R-1 to R-11 are in the plan's Key decisions table. They are not owner decisions.
  **Pitfall:** a `Retry` button on a step that runs after a consent prompt re-grants consent (`views/hookPrompt.ts:133` runs `grim hook allow`). Check what a retried step executes before offering it.
  **Pitfall:** a plan that spans `grimoire-vscode` cannot carry a `Repo` column, because `hex.md` has no `Federation:` entry. This plan uses a second pipeline table for Part B.
  **Pitfall:** `cd` inside a Bash call moves the session's working directory into the sibling repo; use absolute paths or `cd` back in the same call.
- **Active plan (2026-11-30, hex-plan high):**
  `.agents/plans/bugfix_plan_hook_registration_ownership.md`, State `review`, finalized 2026-12-01 (series recomposed onto main; the merge is the owner's), branch `fix/hook-registration-ownership` in the duo checkout. Fixes grimoire-rs/grimoire#409 and plans grimoire-rs/grimoire#252 behind probes.
  - Three serial pipelines: P1 fix → P2 exec form (skipped unless a probe is green) → P3 records. Research: `.agents/research/research_hook_exec_form_and_ownership.md`.
  - Two open questions ride with recommendations: a Copilot CLI session for probe E-2, a logged-in `qodercli` for probe E-3.
  **Pitfall:** a regression test for a lost marker passes on HEAD when the run under test re-adds a marked element first; the element must sit in a held group.

- **Active plan (2026-11-19, hex-plan xhigh, goal loop `.agents/goals/adr-mod-artifact-kind.md`):**
  `.agents/plans/plan_mod_artifact_kind.md`, State `plan-approved`, Next `/hex-execute .agents/plans/plan_mod_artifact_kind.md`, branch `hex/adr-mod-artifact-kind` in the worktree `.agents/worktrees/adr-mod-artifact-kind` of the duo checkout. Built from `adr_mod_artifact_kind.md` (Proposed; the owner's status flip is human step H-2, needed before `/hex-finalize`).
  - Eleven pipelines in seven waves: P0 the prerequisite fix to the skill kind (1) → P1 consent move (2) → CW (3) → PA, PV, PC, PG (4) → PB `hard`, PD (5) → PP probe (6) → PZ docs (7). Critical path P0 → P1 → CW → PC → PB → PP → PZ.
  - The prerequisite fix is recorded by class only; its design came from one architect seat and sits in the plan's P0 section. Two open questions ride with recommendations (refuse at the root only; keep an upgraded machine's files and refuse each install run).
  - Review: spec, architect and researcher seats plus codex `gpt-6.1-sol` on a copy of the plan alone in a scratch directory (no repository file reached the outside service). Six adversary Blocks fixed, one spec re-validation.
  **Pitfall:** a branch that adds an ADR without its index row fails `task claude:tests` before any code changes; land the row first.
  **Pitfall:** two wave-one pipelines that each edit `status.rs` forced a serial start; check hot-file overlap before promising a parallel first wave.
  **Pitfall:** an upgrade fixture named after a feature-branch commit dies at `/hex-finalize`; generate it from a release binary.

- **ADR drafted (2026-11-18, hex-architect xhigh, dossier fast path; Status `Proposed`, not committed):**
  `.agents/adr/adr_mod_artifact_kind.md` with system design `.agents/specs/design_mod_artifact_kind.md`. Next: the prerequisite bugfix in its own run, then `/hex-plan "mod artifact kind, per .agents/adr/adr_mod_artifact_kind.md"`.
  - Review: spec, quality (adversarial), security, a gap researcher and codex (`gpt-6.1-sol`). 12 Blocks in round one, all confirmed fixed by one re-validation; that pass found 1 new Block (an export fence that changed a frozen exit code), fixed and spot-checked, no third round.
  - Owner rulings after review (2026-11-18): consent entry is `<binding>@<registry>/<repository>` with no kind prefix; both clients install into their own project config folder (two recorded I1 exceptions); the consent record moves with no migration (CI is unaffected, it consents by flag on a fresh machine).
  - Owner ruling 2026-11-19 on the prerequisite fix to a shipped kind: refuse, at publish and at consume. It is an owner-authorised Principle 9 exception that amends the trust ADR, lands first as its own bugfix, and is recorded by class only until it ships. No open question remains in the ADR.
  - Cross-repo (ADR rollout item 10, added by the orchestrator, unreviewed): the VS Code extension reuses its settings harness chips for mods; the indexer gains harness badges, a harness filter and a per-harness page switch.
  - Deferred, in the ADR's Deferred section: committed Claude registration, a `schedule:` trigger for the load probe (new CI spend), per-entry kind in the consent report, keeping a user's `enabledPlugins: false` across revoke.
  - Unverified until the plan runs them: ten client behaviours (design §10.3 probe list) and three old-binary rows in D12.
  - Research: `.agents/research/research_mod_kind_*.md` (4 files). Axis hints for a later run: client load paths need a real-client probe, not docs; old-binary behaviour needs the release binaries, not a code read.
  **Pitfall:** a fix pass adds text, and the new text carried the only Block of round two. Re-validate the delta, not the old findings.
  **Pitfall:** a design that fences a new kind's output must scope the fence to that kind; a fence on a shared command changes a frozen exit code.

- **Discussion drained (2026-11-18, → architect):**
  `.agents/discussions/harness-mods-artifact-kind.md`. A new experimental artifact kind `mod` carries native harness extension code (Claude mods, OpenCode V2 plugins).
  - One layer with one directory per harness. The author ships code files and an optional entry point (default: the mod's name); grim generates the client wrapper, so no artifact carries a Claude plugin manifest.
  - Consent is one workspace record with a plain source list, no kind prefix, at `$GRIM_HOME/consent/`; the old hook-named record is not migrated.
  - Project scope installs into the client's project folder, not the Claude skills directory. That is a recorded exception to invariant I1.
  - Claude-family plugin export is in the first version. OpenCode V1 and Kilo decline.
  - A prerequisite fix on a shipped kind was ruled "first" in the discussion, then contested in the architect review: it conflicts with the Accepted trust ADR and Principle 9. It is an open owner decision in the ADR, recorded here by class only.
  Research: `.agents/research/research_harness_mods_*.md` (8 files).
  **Pitfall:** council seats dispatched while the entry recon was still running read little beyond the recon file; three seats were not independent evidence.
  **Pitfall:** where a client loads code from decides which kinds can deliver it, so an install location is a consent question, not a layout detail.
  **Pitfall:** a recommendation that gates or refuses content in a shipped kind must be checked against `adr_artifact_trust_model.md` before it reaches the owner; this one was ruled on first and found in conflict later.

- **Reviewed plan (2026-11-15, hex-plan high; executed 2026-11-16; review call 3 of 3 approved 2026-11-16, State `done`, not yet landed, next `/hex-finalize`; fold target: none, no `## Spec Deltas`):**
  Execution: all eight pipelines merged, integration gate green on `1b9827aa`; decisions and owner residuals under the plan's Notes.
  Review call 1 (xhigh): Request Changes. RF pass (outer cycle 1 of 2) merged RF1 to RF5 and the gate is green again; its decisions are in the plan's Notes. Review call 2 (anchor `cb62a25b`): Request Changes, rows RF6 to RF8. RF pass 2 (outer cycle 2 of 2, the last) merged RF6 to RF8 and the gate is green on `7ecbcd9b`. It inventoried two defect classes on the gesture-free paths (repository-controlled reads, layer decodes); mid-pass the owner narrowed it to the cited sites, so the class lists in the plan's Notes mark the rest "not fixed". Review call 3 (anchor `67c34324`, head `88df9e14`, under the owner's 2026-11-16 calibration: only functional defects gate): Approve, no functional defect, every area converged; 2 Warns (one docs sentence, one test gap) left for the PR.
  **Pitfall:** two review calls found the same defect class at a different line each, because each fix closed only the cited line. When a finding is a read, a bound or a charge, inventory every site of its class first and fix the list.
  **Pitfall:** before splitting a fix across pipelines, grep for the tests the fix breaks: RF1.2's one conflicting test lived in another pipeline's `app.rs`, which blocked the step until it moved to that tree.
  **Pitfall:** advice in a line that names files a run dropped from the lock cannot say "retry": the evidence lock is gone after the run.
  **Pitfall:** a shared cargo target needs a hard cap per run: one hung unit test held the run's build lock 24 minutes (`lane.sh` now wraps each run in `timeout 900`).
  **Pitfall:** `test/tests/conftest.py` must import any module that imports `src.registry` lazily; an eager import freezes the registry host before `pytest_configure` sets it.
  **Pitfall:** a pre-pass called once per node loses the in-pass failed-host set; share one bounded reader per run.
  `.agents/plans/plan_install_record_cache.md`, built from `.agents/adr/adr_output_ownership_without_state.md`; test design in `.agents/research/research_install_record_cache_test_matrix.md`. Goal loop `.agents/goals/plan-install-record-cache.md`; branch `hex/plan-install-record-cache`, created from `origin/main` on 2026-11-15 (the plan's header still says `hex/install-record-cache`).
  - Contract wave, then 8 pipelines in 6 waves. Part A (clone, pull, checkout for `install`, `update`, `uninstall`, `remove`, status precedence) ships after wave 2. The credential-transport fix and the fetch bounds (P4) ship alone.
  - Three open questions ride with recommendations: ratify the ADR's behaviour changes; judge each output on its own when one artifact sits at two versions; give `grim lock` and `grim add` the `remove` pre-pass.
  - The planner's rulings R-1 to R-13 are in the plan's Key decisions table. They are not owner decisions.
  **Pitfall:** the ADR's line anchors are right, but four of its statements were wrong against the code: `warn_left_behind` is not record-based, a clone refused at the update gate reads `untracked-destination`, an unreadable state can exit `77`, and the install gate adopts a live link to a file.
  **Pitfall:** `GrimRunner` derives `HOME` from the parent of `GRIM_HOME`, so two cold homes under one directory share `HOME` and the global skill pool.
  **Pitfall:** the credential fix may need a change in the `external/rust-oci-client` submodule, which needs a push only the owner can make.

- **Active plan (2026-11-12, hex-plan high, built from an accepted ADR):** `.agents/plans/plan_dependency_version_claims.md`, state `review`, next `/hex-finalize`. ADR `.agents/adr/adr_dependency_version_claims.md` is **Accepted** (owner, 2026-11-12: a release never moves a float to a lower version; a bare direct line is answered by any tagged pin of its repository; `grim add` force stays target-only). It amends Decision 3 of `adr_artifact_dependencies.md`, the pin rule of `adr_lock_pin_stability.md` and "floats always move" of `adr_unified_publish_version_cascade.md`. `requires` tags become Cargo-style claims, the pick is the newest in the claimed major, and resolve is a fixpoint with sticky lines. Research: `.agents/research/research_dependency_version_claims_codebase.md` (resolver map), `.agents/research/research_dependency_version_claims_plan_surface.md` (files, tests, CLI, docs). Plan: 27 contracts, 20 scenarios, nine pipelines in five waves after a contract wave; one spec review round on the decomposition, one fix pass, no second round. Not reviewed after the ADR's last text pass: the seven wording fixes, the `X.Y` partial-tag admission in ladder step 3, and the deferred `latest` miss on a still-empty line (both found while planning). Accepted residual: `grim why`'s `overrides` stays on digest and tag equality; `status --check`'s held-back note judges range requests by the pinned version beside the range claims it meets alone. Unmeasured picks: work budget 16 × node cap, listing cap 32 MiB.
  **Pitfall:** `grim release` moves `X`, `X.Y` and `latest` on every release, a backport included (true only for releases made before this change: a grim that has it keeps a float on a higher version and reports it in `floats_kept`; older floats and floats moved by other tools stay where they are), so a cascade tag is not "newest in the major". `grim add X --force` does not reach X's dependencies; only `grim update X --force` covers the closure.

- **ADR drafted (2026-11-15, Proposed, hex-architect high; rewritten around the owner's model, last revision unreviewed):**
  `.agents/adr/adr_output_ownership_without_state.md` ("Install records as a cache of the disk"), from dossier `.agents/discussions/stale-outputs-without-state.md`. Facts in `.agents/research/research_output_ownership_claim_diff.md`.
  - Model (owner, confirmed 2026-11-15): `state.json` is the last state grim observed on disk, keyed by the pinned digest it rendered. It is checked against the files first and against the lock only when the files disagree. Five rows: files same and digest same is `installed`; files same and digest changed is `outdated`; files changed and digest same is `modified`; files changed and digest changed is compared with a render of the lock's digest (match re-records, else `modified`); no record with files present gets the same comparison.
  - Only the last two rows are broken today: the hash check runs before any pin comparison, and removal walks records only.
  - Part A (the core fix: gate, status precedence, `update`/`uninstall`/`remove` pre-pass) ships alone. Part B (owner decision: `grim status`, TUI open and the MCP status tool apply the rule automatically and fetch when online) carries the security findings and needs the credential-transport fix first.
  - Rejected with decisive facts: mapping in the lock (every lock table is `deny_unknown_fields` since v0.1.0, an older grim exits 78; the client set is partly per machine; gitignored outputs); voiding the record on a pin mismatch (it is the normal `update` flow and the correct state for gitignored outputs); removing the state file (old-renderer bytes, dev installs).
  - No status literal and no JSON field is added.
  - Reviews: round 1 (spec, quality, security, codex `gpt-6.1-sol`) one Block, fixed; two re-checks without a Block. The rewrite around the model has had no review.
  **Pitfall:** `/hex-architect <path>` typed right after a restate-gate arrives while the artifact is still `State: active`; the fast path refuses that state as written.
  **Pitfall:** a look command that starts fetching breaks a consumer's trust model: `grimoire-vscode` runs plain `grim status` in untrusted workspaces because it is offline today.
  **Pitfall:** neither the lock nor the record alone describes the disk: committed outputs move with the lock, gitignored outputs stay with the record. Any rule keyed on a pin mismatch alone is wrong for one of the two.

- **Discussion drained (2026-11-15, → architect):**
  `.agents/discussions/stale-outputs-without-state.md`. After a clone that commits rendered outputs there is no `.grimoire/state.json`, so `grim update` leaves the files a newer version dropped.
  - Ownership is proven by content only. Mutating commands adopt every recordless destination whose footprint hash-matches the lock as found; `grim update` adopts against the previous lock before it relocks, so the normal prune removes the rest.
  - `grim status` never writes and never fetches for this. It verifies against local content, else reports one new additive literal (working name `untracked`).
  - Cold store: fetch the old pin once when online; offline, skip adoption and warn.
  - Issue 257 (gitignore flag) stays an opt-in with its own plan. Seven open questions are carried in the artifact.
  Research: `.agents/research/research_output_ownership_without_state.md`, `.agents/research/research_generated_files_ownership_prior_art.md`.

- **Landed plan (2026-11-13, hex-execute high, goal loop `.agents/goals/issue-334.md`; merged as [grimoire-rs/grimoire#357](https://github.com/grimoire-rs/grimoire/pull/357)):**
  `.agents/plans/plan_grim_config_telemetry.md` (its Status block was not advanced after the merge), branch `hex/issue-334`. `GRIM_CONFIG` `[telemetry]` files, `GRIM_TELEMETRY_OTLP_HEADERS`; ADRs `adr_grim_config_layers.md` and the 2026-11-13 amendment of `adr_otel_usage_telemetry.md`. Windows proof of the `;` separator owed to a CI deep run (PD-22).
  **Pitfall:** the pre-commit hook denies any Bash command whose text holds the git commit subcommand, heredoc bodies included; write plan text and retro entries with Edit/Write, and tell workers never to type the phrase.
  **Pitfall:** `std::env::var(..).ok()` maps a non-UTF-8 value to absent; a tri-state switch must read `var_os`, or an explicit off becomes unset (codex Block, round 1).
  **Pitfall:** a 1 ms timeout can still succeed against a loopback collector; prove timeout isolation with the fixture's `delay=<ms>` mode and the debug `failed` line.

- **ADR revised once, re-validated once (2026-11-11, still Proposed):** the fix pass covered only findings that hold whether or not the background round stays. Spec re-validation: drift-row fix closed; root rule, bounded reads and stamp partly closed; one new Block (bash/zsh stamp in a shared temp directory); six Warns. All are listed in the ADR under "Unresolved review findings". No second fix pass was run: the stamp mechanism was rewritten once and came back with a new Block, so the remedy is the owner's pick.
  **Pitfall:** a file-based change guard for bash/zsh drew a Block in both rounds; zsh can read mtimes with `zsh/stat` and needs no file.

- **ADR drafted (2026-11-11, Proposed, hex-architect high, review round done, fix pass not run):**
  `.agents/adr/adr_shell_activation.md`, from dossier `.agents/discussions/shell-activation.md`. Research=1 (PowerShell 5.1/7 hook → `research_shell_activation_powershell_hook.md`); claim diff and map in `research_shell_activation_architecture_map.md`.
  - Panel (spec, quality, security, all opus) plus codex `gpt-6.1-sol`: 9 distinct Blocks, about 35 Warns. Five Blocks come from the hook-started background round (Windows handle inheritance, no bound on the apply, transport narrowing, environment-set insecure hosts, undefined due time). Four are independent of it (`GRIM_HOME` not validated, unbounded reads of repository files, stamp protocol, drift inputs miss the settings store).
  - The ADR's own matrix ranks the prompt hook last; an independent re-derivation agreed. It is chosen only because the owner's decisions make it a requirement.
  - The fix pass waits on an owner scope decision: keep the background round, or cut it and `auto` from the first version.
  - A defect in shipped grim surfaced, independent of this ADR: credential transport for a registry that only a project file declares insecure. Recorded here by class only; it needs its own bugfix before the ADR text is published.
  **Pitfall:** `codex exec -m gpt-6.1-sol --sandbox read-only "<prompt>" < /dev/null` completed in one run and found six Blocks no native seat had; check its stdout for `REVIEW COMPLETE`.
  **Pitfall:** a reviewer that scores the trade-off matrix before reading the ADR's scores is what showed the matrix decides nothing.

- **Discussion drained (2026-11-11, → architect):**
  `.agents/discussions/shell-activation.md`. The feature is a shell activation line, `grim shell init <shell>` (working name), for bash, zsh, fish and PowerShell 7 and 5.1.
  - It registers the existing static completions and installs a prompt hook. An idle prompt spawns no process, and the prompt never waits on the network.
  - Lock drift in a project prints a notice only. Rematerializing after a checkout is a documented git-hook recipe plus a fast no-op `grim install`.
  - Update notices are computed locally from a new per-reference cache that `grim status --check` writes. The existing tag cache under `$GRIM_HOME/tags/` stays untouched.
  - One `options.*` key sets the mode: `none`, `notify`, `prompt`, `auto`, default `notify`. `prompt` and `auto` act on global scope only, and a project file can only narrow.
  - Index-derived update checks are deferred until the indexer publishes a digest per tag.
  Research: `.agents/research/research_shell_activation_*.md` (3 files).
  **Pitfall:** the tag cache holds what the last resolving command saw, so it equals the lock pin and can never show that something newer exists.

- **Active plan (2026-11-10, hex-plan high, goal loop `.agents/goals/issue-sweep.md`):**
  `.agents/plans/plan_issue_sweep.md`, State `review`, Next `/hex-finalize` (execute pass and review call 1 done 2026-11-10, two fix rounds, PD-30…PD-41; open items in the plan's § Review record), branch `hex/issue-sweep` (checkout `/home/mherwig/.herdr/worktrees/grimoire/uno`). Sixteen issues, one commit each: #342, #338, #317, #316, #315, #312, #311, #306, #305, #301, #300, #299, then #335, #333, #341, then #336. C-001…C-063, S-001…S-020, PD-1…PD-29. Spec review: approve with findings, 6 Warn, all fixed in one round. Evidence: `.agents/research/research_issue_sweep_discovery.md`, `research_claude_settings_bom.md`.
  - Pipelines: P1 install state, P2 edges, P3 cli and lock cleanups (wave 1) → P4 clients and held-back ∥ P5 package README review (2) → P6 part picks hard (3) → P7 docs and records (4). Critical path P1 → P4 → P6 → P7. Shippable after wave 2 plus P7.
  - Lanes never commit: `git write-tree` per step, patches land in the integration worktree, one gate per landing, commits inside the hook's 300 s window (plan E-3). Every cargo call in every tree goes through `lane.sh` (plan E-2).
  - Flagged for the meta-orchestrator: PD-5, PD-28, PD-29.
  **Pitfall:** trees that share one `target/` run each other's stale test binaries unless the tree's sources are touched before each cargo call; `lane.sh` does that under one `flock`.
  **Pitfall:** `codex exec` started from a background shell waits on stdin forever ("Reading additional input from stdin...", no output, 0 CPU); pass `< /dev/null`.
  **Pitfall:** a fresh lane worktree has empty `external/` submodule dirs; a lane that builds needs `git submodule update --init` first.

- **Active subplan (2026-11-05, hex-plan high, goal loop `.agents/goals/config-artifact-type.md`):**
  `.agents/plans/plan_settings_follow_ups.md`, State `executing`: waves 1 to 3 landed 2026-11-05 (`d2be51d`..wave 3 bookkeeping), integration gate and closing review not started; Next `/hex-execute` (integration gate), refinement 0 of 4. Parent `plan_settings_artifact_kind.md`, same branch and checkout. It folds in #270 and #274–#283, one commit per issue. C-001…C-038 (C-034 split a/b/c), S-001…S-012, PD-1…PD-29. Spec review: Request Changes, 13 Warn, all fixed in one round.
  - Pipelines: P-283, P-275, P-277, P-274 hard, P-HOOK (#276, #278), P-282, P-CFG (#280, #281), R-A, R-B, R-C research (wave 1) → P-270 review (2) → P-279 (3).
  - Critical path: longest wave 1 pipeline (P-274 hard, or R-A) → wave 1 landing → P-270 → wave 2 landing → P-279. `/hex-execute` starts only from a clean feature checkout (PD-29): commit this plan, its two research artifacts and this Memory edit first.
  - Workers capture `git write-tree` per step. Each pipeline proves a full gate in its own worktree before landing, because a red landing gate spends a refinement cycle.
  **Pitfall:** `stdio_drivers.drive()` must keep EOF semantics: the hook launcher and runtime tests need stdin closed. The MCP wait-for-ids mode is opt-in.
  **Pitfall:** a settings row for a harness that expands `{env:`/`{file:` or `$NAME` in config strings needs a refusal check (`src/oci/settings.rs`, PD-35, PD-37); a key that switches off a harness's workspace or folder trust gate stays off (PD-41, T3).
  **Pitfall:** every `.md` under `.claude/rules/`, subdirectories included, loads as a rule. Data files belong outside it (the watchlist rows go to `.agents/upstream-watchlist.md`).

- **Active plan (2026-11-04, hex-plan xhigh, goal loop `.agents/goals/config-artifact-type.md`):**
  `.agents/plans/plan_settings_artifact_kind.md`, State `executing`, Next `/hex-execute` (resume record in its Schedule log), branch `hex/config-artifact-type` (checkout `/home/mherwig/.herdr/worktrees/grimoire/duo`). ADR `adr_settings_artifact_kind.md`, Accepted the same day, with `adr_artifact_trust_model.md`, `adr_hook_workspace_consent.md` and `arch-threat-model.md` amended. C-001…C-072, S-001…S-032, PD-1…PD-24, deferred F-1…F-4.
  - Pipelines: P0, PF (wave 1) → CW (2) → P-G, P1 hard, P2, P3 review, P4 review (3) → P5 (4) → P6 hard (5) → P7, P8 (6) → P-X (7) → P9 (8) → P10 (9).
  - Critical path: PF → CW → P2 → P5 → P6 → P8 → P-X → P9 → P10.
  - Three `fix:` commits and the `docs:` guide commit land first, each alone.
  - Security findings live in the ADR and plan by location and class only (C-069, C-070).
  **Pitfall:** the `settings` rule row order is first-match 7, 3d, 3c, 3a, 3b, 2, 1, 5, 4, so test the cross product, not rows alone.
  **Pitfall:** every install seat states `SettingsRun`, because a partial lock reads recorded pieces as orphans and removes them.
  **Pitfall:** AGENTS.md sits at its 280-line budget, so C-067 edits in place only.
  **Pitfall:** every new report key must join `ADDITIVE_STDOUT_KEYS` in `test/tools/p9_diff.py`, because that gate is deep only and `task verify` never shows the miss.

- **Discussion drained (2026-11-03, → loop):**
  `.agents/discussions/config-artifact-type.md`. The feature is an experimental `settings` kind that carries harness configuration:
  - One JSON document with vendor objects in one layer, as for MCP. Vendor keys only, from a typed list with merge classes.
  - First harnesses: Claude, Codex, Copilot, Cursor, OpenCode, Qoder. A follow-up issue tracks the rest, and `upstream-refresh` reviews key churn.
  - Consent shares the hook mechanism, per kind with no key logic. Version bumps do not re-ask; the change list is the evidence.
  - Ownership follows the lock, and the file decides: a value changes without `--force` only if the file still holds what grim recorded. Matching values are `adopted`, so there is no `ownership` error.
  - Grim's existing status tokens and refusal reasons apply. No hash goes in the lock.
  - The project-scope record is `$GRIM_HOME/settings/<workspace-key>.json`, never `.grimoire/state.json`.
  - The loop's first deliverable is an ADR amending the trust ADR and threat model. Docs add a reference page and `guides/share-settings.md`, plus the unrelated `guides/dependencies.md`, which can land first.
  Research: `.agents/research/research_config_artifact_*.md` (5 files).
  **Pitfall:** `git pull` silently replaces a gitignored `.grimoire/state.json` with a committed one, exit 0, so a record there is forgeable.

- **Active plan (2026-11-03, hex-plan xhigh, goal loop):**
  `.agents/plans/plan_lock_pin_stability.md`, State `review`, Next `/hex-review` (review 2; RF1 landed review 1's findings, outer cycle 1 of 2), branch `hex/lock-pin-stability`. Decision record `.agents/adr/adr_lock_pin_stability.md`, promoted from a design record once the goal loop confirmed the rule edits (PD-27). Pipelines: CW → P1 (hard) → P2 ∥ P3 (review) ∥ P4 ∥ P5 → P6 → P7 → P8. Critical path CW → P1 → P3 → P6 → P7 → P8. C-001…C-044, S-001…S-037, PD-1…PD-40. Deferred: F-1 vscode, F-2 indexer, F-3 push and PR, F-4 hook ladder, F-5 by reference. Flagged: PD-4, PD-11, PD-17, PD-27, PD-32.
  **Pitfall:** no cross-model harness exists on this machine (`codex`, `gemini`, `opencode`, `copilot`, and `codex:rescue` are all absent), so `adversary=on` skips (PD-22).
  **Pitfall:** the panel found that a carried pin must never be answered by a recorded edge alone: identity is conjunctive, and an edge onto a direct key was never resolved (C-010, PD-28).
  **Pitfall:** `drop_from_lock` is a second lock writer outside `target_lock`. Once the tag in `pinned` is read as proof, every writer that keeps a row must keep its tag honest (RV-1). The P6 and seams seats found it unprompted; the architect and adversary were pointed at it. Block severity came from the adversary alone; three seats graded it High. Test any remove path on a diamond, never a flat lock.
  **Pitfall:** a stand-in may inform a report, never a consent record. A lock row answers for a manifest offline, so `grim add` consents only what the run resolved, and only after its install succeeded (RV-2, RV-3).
  **Pitfall:** hold the gate until a worker's background mutation runner has ended: its return file can land first, and the last release binary may carry a flip.

- **Discussion drained (2026-11-03, → loop):**
  `.agents/discussions/lock-pin-stability.md`. Only `grim update` moves a lock pin.
  - The resolving reference goes in `pinned` (`repo:tag@digest`), not a new field: `stability.md` promises 0.15.1 reads registry-only locks, and every lock parses `deny_unknown_fields`.
  - Council shape: explicit `Refresh { All, Names, Nothing }`, per-node carry, `plan_lock` dispositions, one install-scope set for every pass. No install planner.
  - Scope: #269, the re-pin, the shared-reference carry bug, marketplace, an edge-case wave, CI sharding, then vscode and indexer adoption. One unmerged PR per repo. No release work; unattended until done.
  Research: `.agents/research/research_lock_pin_stability_*.md` (5 files).
  **Pitfall:** the public ocx docs describe lock v3. The per-entry model is local commit `7378fe0b` in `~/dev/ocx-sh/ocx` (lock v4, `declared`).

- **Active plan (2026-11-02, hex-plan xhigh, goal loop):**
  `.agents/plans/plan_artifact_dependencies.md`, State `plan-approved`, Next `/hex-execute`, branch `hex/adr-artifact-dependencies` (main checkout). ADR `adr_artifact_dependencies.md` flipped to Accepted the same day (open questions closed on their recommendations, PD-1/PD-2). Pipelines: P0 (`fix(resolve):`, own commit) → CW (lock wire, merge policy, layout/features, ForceScope, test helpers) → P1 ∥ P2 (hard) ∥ P3 ∥ P-G → P4 ∥ P5 ∥ P6 ∥ P7 ∥ P8 → P9 ∥ P-X → P10. Critical path P0 → CW → P2 → P7 → P9 → P10. C-001…C-049, S-001…S-016, PD-1…PD-19. Deferred: F-1 five-registry push, F-2 grimoire-vscode, F-3 release notes, F-4 tag.
  **Pitfall:** mcp and hook have no path source (`local_pack.rs:57,95`); the ADR's path-mcp freshness clause is moot (PD-3).

- **ADR accepted 2026-11-02; proposed (2026-11-01, hex-architect xhigh):**
  `.agents/adr/adr_artifact_dependencies.md` (Proposed) and `.agents/specs/design_artifact_dependencies.md`.
  - Dependencies are a second members layer on the artifact's manifest. A bundle is just an artifact whose only layer is that members layer.
  - Diamonds whose refs resolve to the same digest merge; different digests fail with exit 78, and a direct declaration overrides.
  - New `grim why` command, plus `required_by` and `direct` on `status` items.
  - Everything ships in a single release, R = 0.16.0. Release gates: five-registry push, a grimoire-vscode release, and a run against the old grim binary.
  - 2 open questions remain (the caps; whether describe fetches requires). D4 settled 2026-11-01: hook protections apply uniformly; a transitive hook uses the same `insecure-transport` check on its own host; `--trust-hooks` keeps precedence; no rule based on how a hook was reached.
  Research `.agents/research/research_artifact_dependencies_*.md` (9 files).
  **Hint for /hex-init:** a research axis "OCI forward-compat / old-client refusal" mattered. OCI says to ignore unknown annotations, so only a layout change refuses on shipped grims. Propose it as a `research-axes` preference.

- **Discussion drained (2026-11-01, → architect):**
  `.agents/discussions/artifact-dependencies.md`. The model is flat dependencies with no ranges.
  - Any artifact kind can declare `requires`. It publishes as the existing bundle members layer, so every artifact becomes a bundle and expansion is recursive.
  - Floating by default; `--pin` freezes to digests.
  - A diamond fails with exit 78, and a direct declaration overrides.
  - Cross-registry dependencies are allowed, as for bundles.
  - A new `com.grimoire.requires-features` signal makes future grims refuse what they can't handle. Grims older than it degrade once.
  - Trust and consent ADRs are not reopened.
  Research: `.agents/research/research_artifact_dependencies_*.md` (5 files).
  **Pitfall:** unknown layer media types fall back to raw tar (`src/oci/layer.rs:92-105`). Older grims don't refuse new layers for free; test what 0.15.x actually does.

- **Active plan (2026-10-25, hex-plan high):**
  `.agents/plans/plan_hook_native_dispatcher.md`, State `plan-approved`, Next `/hex-execute`, branch `feat/hook-native-dispatcher` (root orchestrator in main checkout; the branch holds ADR, plan and all impl). ADR `adr_hook_native_dispatcher.md` Accepted 2026-10-25 (D1 512/640 KiB closed after P3; D2 non-verdict channel for withheld gatekeepers; D3 unsigned Windows behind clean-Win11 gate). Pipelines: P0 (spike, hard) → P1 (Hat 1 move) → P2 (Hat 2 std port) → CW → P3 ∥ P4 (review) → P3b ∥ P5 (hard) ∥ P6 → `/security-auditor`. C-001…C-025, S-001…S-011, PD-1…PD-12.
  **Pitfall:** a std + serde_json + `Command` probe is already 366 KiB on glibc and 453 KiB on musl. The size budget gets set from real dispatcher bytes, never from a stub.
  **Pitfall:** core may hold only serde/serde_json; a "pure move" of `pipeline.rs`/`run.rs` drags tokio/globset in (PD-1). `RootToken` needs a crate-private unchecked ctor in core, or Hat 1 breaks (PD-3).

- **Active plan (2026-10-22, hex-plan high, goal loop):**
  `.agents/plans/plan_otel_usage_telemetry.md` — State `review` (executed 2026-10-22, Next `/hex-finalize`), branch `hex/otel-usage-telemetry` (worktree `grimoire-duo`). ADR `adr_otel_usage_telemetry.md` (Accepted; OBS-12 exemption under 8 conditions). CW + P1–P4 (wave 1) + P5; critical path CW → P1 → P5. C-001…C-023, S-001…S-010.
  **Pitfall:** opentelemetry-otlp 0.33.1 merges `OTEL_EXPORTER_OTLP_[LOGS_]HEADERS` into every request regardless of builder config, its Simple processor deadlocks on a current-thread runtime, its Batch processor panics with async reqwest — drive `LogExporter::export` yourself through your own `HttpClient`.
  **Pitfall (execute):** the developer shell exports a real `OTEL_EXPORTER_OTLP_ENDPOINT` + Basic-auth headers — run every armed cargo/pytest/gate with `env -u OTEL_EXPORTER_OTLP_ENDPOINT -u OTEL_EXPORTER_OTLP_HEADERS`, and keep telemetry unit tests on an injected env lookup. A `resolve_in` caller that only picks registries must use `resolve_untracked`, but a command's own resolve must keep recording.
  **Adversary:** codex hit its usage limit (exit 1, "usage limit … try again at 4:06 PM") — run a native substitute and report the cross-model leg as skipped; check `codex_stdout.txt` for that string before assuming a review ran.

- **Discussion drained (2026-10-22, → loop):**
  `.agents/discussions/otel-usage-telemetry.md`, tracked as
  [grimoire-rs/grimoire#206](https://github.com/grimoire-rs/grimoire/issues/206).
  The feature is opt-in OTel usage telemetry:
  - `GRIM_TELEMETRY` arms it, and the standard `OTEL_*` variables configure it.
  - It sends events only: `grim.command` once per invocation, plus `grim.artifact.changed` per changed artifact.
  - Export goes through the `opentelemetry-otlp` crate over http/protobuf.
  - Metrics are derived in the collector; grim emits none.
  - Repository attributes (`vcs.*`) come only with `GRIM_TELEMETRY_REPOSITORY`.
  - Each install gets a random installation ID.
  - The whole surface is Unstable until 1.0.
  The loop's first deliverable is an ADR recording the exemption from vendored OBS-12.
  Research: `.agents/research/research_otel_*.md` (8 files).
  **Pitfall:** Claude Code strips `OTEL_*` from hook subprocesses since 2.1.128. Do not justify gates by hook inheritance.

- **Active plan (2026-10-22, hex-plan xhigh, goal loop `.agents/goals/pr-210.md`):**
  `.agents/plans/plan_catalog_at_scale.md` — State `plan-approved`; next
  `/hex-execute`. 3 repos: grim #210 (`hex/adr-catalog-at-scale`), indexer
  P2b (`.agents/worktrees/indexer-p2b`, stacked on `fix/p0-hardening`),
  vscode P2c (`.agents/worktrees/vscode-p2c`). 2 contract waves (CW-G, CW-I)
  + 16 pipelines in 5 waves; critical path CW-I → I1 → I2 → I5 → E2 → I6; go/no-go
  2026-10-28 18:00 UTC. #216 candidate cuts isolated as late single-commit
  steps. **Pitfall:** one cargo build at a time — every grim pipeline takes
  the shared `flock` before compiling.

- **Discussion drained (2026-10-21, → architect):**
  `.agents/discussions/compressed-artifact-layers.md`. It covers opt-in gzip layers (`--compression <none|gzip>`), readers first, and a layer annotation `com.grimoire.uncompressed.digest` for the re-release guard. It was handed off to `/hex-architect` under a `/goal`, then `/hex-execute` and one bounded `/hex-review`, on branch `feat/compressed-layers`. The sibling discussion `.agents/discussions/registry-tag-overwrite.md` stays parked (department tag isolation in Artifactory).
  **Pitfall:** zsh applies history modifiers to `$VAR:c…`, so write `${VAR}:tag` when building OCI references in shell.
  **Outcome (2026-10-21):** ADR `.agents/adr/adr_compressed_artifact_layers.md`; executed free-text (no plan artifact), one review round (codex caught two guard Blocks: adoption must stay tar-kinds-only, unreadable layers never compare equal), one fix pass, gate green. Artifactory probe still owed.

- **Active plan (2026-10-18, hex-plan high):**
  `.agents/plans/plan_marketplace_render_deploy.md` — State `review` (executed 2026-10-18: gates green, r2 review 0 Block; next `/hex-finalize`);
  2 repos (grimoire docs, indexer worktree `.agents/worktrees/indexer-mkt`),
  revised same day: contract wave + 7 pipelines (G1 G2 I1–I5) in 2 waves,
  critical path CW → I2 → I5. Owner model: department index repo holds
  `marketplace.toml`; indexer enrich runs `grim export` on it; CI pushes the
  export to a sibling git marketplace repo (default branch; no branches, no
  HTTP); members must be indexed packages (gate); export writes a root README
  with per-harness add commands.

- **Discussion handed off (2026-10-20):** `.agents/discussions/index-structure.md`
  — `handed-off → architect`. Extends the catalog-at-scale layout to the whole
  index: one 3-level root (root → plane index → shard) with `catalog`, `stats`
  and `enrich` planes, a content-addressed blob store replacing `enrich.json`'s
  base64 files, an incremental indexer (input hash + revalidate window, CI cache
  first, site fallback), a compact site search file chunked on trigger, and
  retention of the last 3 generations + 24 h. Outcome: amend the Proposed
  `adr_catalog_at_scale.md` + design doc in place. Research:
  `.agents/research/research_{all_json_consumers,static_index_layouts,static_site_search_at_scale}.md`.
- **ADR amended (2026-10-21):** `.agents/adr/adr_catalog_at_scale.md` (Proposed)
  + `.agents/specs/design_catalog_at_scale.md` — `/hex-architect` at tier high
  (dossier fast path), D22–D25 added, requirements IX-R/VX-R/GR-R in design
  §16–§18, 28 owner Open Questions. Phase 5 panel (spec, quality, security,
  gap researcher, codex `gpt-6-astra`) found 1 Block + 12 High; all fixed and
  re-validated. Then 3 `/hex-review` ⇄ `/hex-execute` rounds (spec, quality,
  security, performance, indexer+extension impact seats; codex as the round-3
  cross-model seat): 12 → 9 → 7 High, 0 Block throughout, each fixed by an opus
  fixer from a deduped brief. New P0: an indexer security patch (markdown
  sanitizer, CSP post-process, logo magic-byte choke point, cache-writer
  scoping) independent of the layout.
  **Pitfalls:** a codex usage limit can cut a review mid-run, so schedule the
  cross-model seat when its quota resets; the dedicated impact seat
  (real-code walk of sibling repos) found the most implementer-blocking gaps
  every round.
- **ADR reset (2026-10-21, owner-directed):** the whole-index amendment had
  drifted. `c/root.json` now names the flat and stats bytes directly
  (`flat`/`stats` refs to immutable `c/f/sha256/<hex>.json` blobs); the stats
  plane, flat-file conditional GET and the skew branch are gone; `sync.legacy`
  (default true) keeps `/all.json` + `/stats.json`. Site search, site budget,
  browser cache and the P0 hardening moved to `adr_index_site_at_scale.md`.
  **Pitfall:** circular "until a reader exists" reasoning kept a dead plane
  alive for three review rounds — check a deferral's premise, not just its
  consistency.
- **KISS cut (2026-10-22, owner):** retention = the previous root's closure
  (root gains a site-private `search` member); tree sync deferred to the stub
  `adr_catalog_tree_sync.md` (full design at `a5de87d3`); soft ratchet dropped
  (`generation` informational); Q19 converter dropped. Applied by sonnet editors
  plus a dedup trim pass; codex adversary (8 findings, all fixed) and an opus
  simplicity critic (8 owner proposals, none applied). **Pitfall:** codex quota
  ran out on the fix re-check — a sonnet consistency reviewer replaced it.

- **ADR drafted (2026-10-17, Proposed):** `.agents/adr/adr_catalog_at_scale.md`
  + `.agents/specs/design_catalog_at_scale.md`, branch `hex/adr-catalog-at-scale`.
  `/hex-architect` xhigh from the dossier below; research=1 (security &
  compliance → `research_catalog_scale_security.md`; the dossier's four
  artifacts covered the other axes). Partly supersedes
  `adr_catalog_freshness_revalidation.md` (D4 validator store, D7 git leg;
  D1/D5/D6 stand). The pre-500 bugfix (`fix/index-scale-pre500`) is recorded
  as given. The panel caught that the dossier's "no-op rebuild = same
  `all.json`" and "maxBuffer shipped" were false, and that a 24 h-stale
  `stats.json` was needed to meet the per-release byte bar.
  **Adversary:** `codex:rescue` as a background subagent completed this time
  (~5 min, 6 Blocks, all real; 3 found by no native seat: sidecar
  second-precision binding, ROOT-skew validator, delta schema change). **Preference hint for
  `/hex-init`:** add a research axis "static-index sync security
  (decompression caps, digest trees, freshness attacks)".

- **Discussion handed off (2026-10-17):** `.agents/discussions/index-scale-rollout.md`
  — `handed-off → architect`. Catalog for indexes with more than 500 entries
  (design point 20,000 entries, 100,000 ceiling):
  uncap index sources, negotiated gzip,
  stall timeouts, stale fallback, two-level hashed Merkle layout discovered by
  sibling-path probe and served beside frozen `/all.json`, indexer build
  limits. Pre-500 fixes ship as a bugfix ahead of the ADR. Research:
  `.agents/research/research_{index_findability_change_rate,internal_catalog_success_at_scale,index_scale_archaeology,catalog_sync_migrations}.md`.
  Consumed by `/hex-architect` 2026-10-17 (entry above).

- **Landed plan (2026-09-28):** `.agents/plans/plan_hooks_pr98_revival.md`
  — State `done` (L3 `/hex-review` approved 2026-09-28; next `/hex-finalize`;
  no Spec Deltas, no fold), tier xhigh, branch `hex/hooks-pr-98-revival`.
  Source: discussion `.agents/discussions/hooks-pr-98-revival.md` (→ loop,
  goal `.agents/goals/hooks-pr-98-revival.md`). Revives PR #98 (hooks kind)
  squash-applied once onto main; 10 WPs incl. WP-09 (fixes #88 #90 #93 #94).
  Design record `.agents/specs/design_hooks_pr98_revival.md`.
  **Pitfall:** parallel WP worktrees each running `task --force verify` plus a
  Windows cross-compile OOM'd the WSL host — run heavy gates one at a time.
  **Adversary:** direct `codex exec --sandbox read-only` found Blocks the panel
  missed on both plan and code (consent + integrity bypass).

- **Landing plan (2026-09-29, hex-plan xhigh, goal loop):**
  `.agents/plans/plan_harness_marketplace_export.md` — State `landing` (Phase V /hex-review approved after 2 rounds; fold target: none, no Spec Deltas; next: Windows rig, then remote acts),
  branch `hex/adr-harness-marketplace-export` (worktree `grimoire-duo`).
  12 WPs in 6 waves across 4 repos (grimoire, grimoire-indexer,
  grimoire-components, new grimoire-rs/e2e-marketplace), all builders
  sonnet, one bounded opus review ⇄ execute loop at the end (Phase V).
  Critical path WP-A → WP-BC → WP-D → WP-E → WP-J → WP-G2. ADR now Accepted
  with Round-2 amendments (R2-n) that supersede body text; Qoder pulled in
  as a default client. Remote acts (push, dev.ocx.sh deploy, e2e repo
  creation, PRs, deep verify) belong to the meta-orchestrator.
  Upkeep: file-first worker reports proved necessary again (workers idle
  before replying). The "harness plugin/marketplace manifest schemas" axis
  drove this run's research too (Qoder, Cursor, native consumption) —
  still worth a Preferences hint at the next `/hex-init`.

- **Landed plan (2026-09-27):** `.agents/plans/plan_harness_plugin_export.md`
  — State `done` (L3 `/hex-review` approved 2026-09-27; next `/hex-finalize`; fold target: none, the plan has no Spec Deltas block), tier xhigh, branch `hex/harness-native-marketplaces`
  (worktree `grimoire-duo`). Phase 1 of harness plugin export: 9 WPs in 4
  waves, critical path WP-03a → WP-05 → WP-07 → WP-08. ADR
  `adr_harness_plugin_export.md` (Accepted by the goal loop, amendments
  A1–A20 + R1–R9), design record `design_harness_plugin_export.md`
  (C-001…C-035, S-001…S-030). Round 1 panel + cross-model pass reshaped the
  lock design: `plugin` is wire-only, `MarketplaceLock` is a map of
  `GrimoireLock`, per-plugin staleness, strict member conflicts, path
  containment on hand-edited locks.
  **Adversary:** `codex exec --sandbox read-only --skip-git-repo-check -`
  (prompt on stdin) ran the plan-artifact pass directly in ~6 min and found
  12 Blocks the native panel partly missed (lock-path/advisory-sidecar
  collision, overwrite race, path-include duplicates). It reads the live
  working tree, so uncommitted artifacts are visible — unlike `nox-review`.

- **ADR proposed (2026-09-29, hex-architect xhigh; since Accepted, see active plan above):**
  `.agents/adr/adr_harness_marketplace_export.md` (Proposed) + system design
  `.agents/specs/design_harness_marketplace_export.md`, from dossier
  `.agents/discussions/marketplace-phase-2.md`. v1 stateless full
  regeneration (incremental skip deferred — owner decision pending), default
  clients claude/copilot/codex (Cursor behind a probe spike), rendered-tree
  version hash over canonical JSON tuples, Qoder family mapping deferred.
  Research: `research_marketplace_manifest_schemas.md`,
  `research_derived_version_compat.md`, `research_marketplace_ci_write_path.md`.
  Review cap hit with 1 Block + 12 Warn outstanding (verification-job temp
  copy, landing-page client rows, pruning/first-run/rename edge cases).
  Axis worth a Preferences hint at next `/hex-init`: "harness plugin/marketplace
  manifest schemas" (drove D2/D4 and caught the Cursor gap).

- **Discussion handed off → architect (2026-09-28):**
  `.agents/discussions/marketplace-phase-2.md` — marketplace phase 2: a
  separate git marketplace repo written by `grim export marketplace`, one
  marketplace file per harness (`.claude-plugin/`, `.github/plugin/`,
  `.agents/plugins/`, `.cursor-plugin/`; Droid/Junie if cheap) pointing at
  per-client trees `./<client>/<plugin>/`; incremental export; plugin
  version hashes the rendered tree; floating entries, removal on drop;
  commands deferred; only the marketplace repo's CI writes to it. Indexer
  stream: HEAD digest probes against seeded `enrich.json`, worker pool,
  `/marketplace` landing page. Research: `research_marketplace_phase2_recon.md`,
  `research_marketplace_hosting_prior_art.md`,
  `research_incremental_pages_builds.md`, `research_url_marketplace_trust.md`,
  `research_marketplace_multi_harness_root.md`,
  `research_marketplace_multi_version.md`. Next: `/hex-architect` on it
  (tier high+), then a `grimoire-indexer` plan.

- **Discussion handed off → loop (2026-09-27):**
  `.agents/discussions/harness-native-marketplaces.md` — ratified phase 1
  of harness plugin export: `grim export plugin` (ad-hoc refs or
  `marketplace.toml` `[plugins]`, per `--client`, folder or `--zip`,
  rendered like install, reproducible), `grim update --marketplace`,
  `marketplace.lock`, `[plugins.x.rename] strip_prefix`; Claude and Agent
  Plugins 1.0 manifest shapes; binding reuse mandate (no second lock,
  update or render path). Phase 2 (`grim export marketplace`, CI
  component, opt-in annotation, public marketplace) recorded, not built.
  Research: `research_plugin_format_compat_{a,b,c}.md`,
  `research_plugin_support_matrix.md`,
  `research_agent_plugins_spec_verify.md`,
  `research_claude_app_install_surfaces.md`. Next: `/hex-loop` on it.

- **Discussion handed off → loop (2026-09-27):**
  `.agents/discussions/harness-capability-freshness.md` — a recurring
  upstream-freshness skill (`.claude/skills/upstream-refresh/`), a committed
  check ledger `.agents/upstream-checks.md` with a recency depth ladder, and
  a warn-only staleness task. Goal file
  `.agents/goals/harness-capability-freshness.md`. Research:
  `research_upstream_claim_surfaces.md`,
  `research_capability_matrix_freshness.md`,
  `research_multi_harness_tool_freshness.md`,
  `research_harness_change_feeds.md`,
  `research_repo_reverification_history.md`.

- **Archived plan (2026-09-27):** `.agents/plans/plan_harness_capability_freshness.md`
  — done (hex-review Approve, round 1); WP-J…WP-M deferred by owner. No
  `## Spec Deltas`, so no fold target.

- **Active plan (2026-09-06):** `.agents/plans/plan_docs_site_redesign.md`
  — State `plan-approved`, tier xhigh, on branch `docs/use-case-discovery`
  (worktree `.agents/worktrees/docs-plan`). mdBook → Astro Starlight with the
  URL contract frozen (`build.format: 'file'`, 289 fragments, 4 schema `$id`s),
  twelve use-case pages with eleven casts, then the landing. 19 WPs in 8 waves,
  three stacked PRs (migration → pages → landing; `docs/starlight-migration`,
  `docs/use-case-pages`, `docs/landing-redesign`). Design record
  `.agents/specs/design_docs_site_redesign.md` (C-001…C-030, S-001…S-014, § 8
  amendments D-1…D-13), ADR `adr_docs_site_starlight.md` (Accepted, changelog
  row for the amendments), discovery `.agents/discovery/use-cases.yaml` + ten
  friction logs + `design/` canvas exports, nine `research_docs_*.md`.
  Round-1 panel: spec 6 Block / 14 Warn / 5 Suggest, architect 3 Block / 12
  Warn / 6 Suggest, research 3 refuted claims (Starlight 0.42 landed during
  planning; `pyte` has no alternate screen; C-004's prose was backwards) — all
  applied. Sharpest: WP-D moves pages that fifteen `#[cfg(test)]` reads and
  `test/tests/test_docs.py` point at, so "no diff to `src/`" was false as
  decomposed (path literals only, Principle 9 intact).

- **Adversary note for the next `/hex-init` run:** `nox-review` (skill at
  `.claude/skills/nox-review/`, `--harness codex --exclude claude`) ran the
  plan-artifact pass in 53 s, exit 0, `needs-attention` with 3 high / 1 warn,
  two of them real (the objective over-promised twelve casts; a sequencing
  sentence was misleading). It reviews an isolated checkout, so an
  **uncommitted spec is invisible to it** — commit the design record before
  launching it. This is the first cross-model pass that completed since
  2026-08-11; `codex:rescue` has failed four distinct ways. Recommend
  `adversary: nox-review` in Preferences.

- **Prior plan (2026-08-19):** `.agents/plans/plan_ratings_deferred_findings.md`
  — State `review`. Eight WPs closing the nine findings the ratings review
  deferred, landed on the same three feature branches so the one-PR-per-repo
  rule held. Two findings rested on false premises and were recorded as such
  rather than "fixed": the site already hid deprecated artifacts (the reviewer
  had read a comparator tiebreak as browse behaviour), and `vote.ts`'s 39%
  coverage was an artifact of `.vscode-test.mjs` instrumenting only
  `dist/extension.js` — see
  [`research_vscode_coverage_instrument.md`](../research/research_vscode_coverage_instrument.md).

- **Three things this run cost time on, worth not repeating:**
  - **`rtk`-filtered `git status`/`git diff` returned wrong answers in both
    directions** — a clean file reported modified, empty diffs for a modified
    one. Two agents were misled. Use `/usr/bin/git` for anything you act on.
  - **Reviewers mutating the WP worktree race the builder.** One left an
    uncompilable probe in `df-a`; the next reviewer found the tree unusable and
    had to verify in a throwaway checkout. Mutation checks belong in a detached
    copy.
  - **`test/bin/grim` is a copy, not a symlink.** A bare `uv run pytest`
    silently tests whatever binary was built last — here a two-hour-old one,
    producing four failures that read exactly like an integration break between
    two just-merged WPs. `cp -f target/release/grim test/bin/grim` first, or go
    through `task`.

- **Prior plan (2026-08-19):** `.agents/plans/plan_artifact_ratings.md` —
  State `done`, tier high. 16 WPs executed across three repos; one flattened
  branch and one PR each (grimoire#99, indexer#5, grimoire-vscode#18), all
  awaiting the owner's merge. Implements the Accepted
  [`adr_artifact_ratings.md`](../adr/adr_artifact_ratings.md), which execution
  amended nine times — every amendment a builder or reviewer finding against
  the accepted design, not a scope change. Deferred findings are recorded in
  the PR bodies, not here.
  Discover found two **factual errors in the Accepted ADR** (login-keyed
  `findTrustedBot`; `MINIMUM_GRIM_VERSION` bump) — both amended in the ADR
  rather than left to diverge at execution time.

  **Opus subagents are effectively unavailable this session.** Every opus spawn
  failed: the `/hex-architect` panel went silently idle (4 workers, twice
  each), and the `/hex-plan` panel died on **API 529 Overloaded** (`pr-spec`,
  `pr-arch`, each twice). Sonnet workers succeeded throughout — all three
  explorers and both SOTA researchers delivered. The spec and architect reviews
  were run **inline by the orchestrator**, which is a real weakness: the plan's
  author reviewed the plan. The cross-model `codex:rescue` pass was therefore
  load-bearing rather than a formality, and it earned it — 4 Blocks, including
  two defects the orchestrator *introduced while fixing earlier review findings*
  (a wave-2 CI job invoking a wave-3 verb, and one file owned by two WPs).
  **Lesson: when the native panel is lost, treat the cross-model pass as the
  primary gate, not the backstop.**

  **`codex:rescue` as a forked subagent also died on 529, twice.** Invoking the
  `codex` CLI directly (`codex exec --sandbox read-only --skip-git-repo-check -`
  with the prompt on stdin) worked both times. Prefer the direct call when the
  wrapper fails.

- **ADR drafted (2026-08-18, Proposed):** `.agents/adr/adr_artifact_ratings.md`
  + `.agents/specs/design_artifact_ratings.md` — forge-backed artifact ratings
  (GitHub Discussions / GitLab work items), tracking
  [#82](https://github.com/grimoire-rs/grimoire/issues/82). Run: `/hex-architect`
  tier high, research=3 (data-model/compat, security, operability),
  artifact=adr+system-design. Five research artifacts under
  `.agents/research/research_rating_*.md`. Decisions D1–D13, invariants R-1
  (marker authority), R-2 (no silent emptying), R-3 (tri-state vote display).
  Chosen option beats *doing nothing* by **3 points of 85** — that margin is
  load-bearing and revisit trigger 4 exists to falsify it. Cross-model
  `codex:rescue` pass **not yet run**. Three `[NEEDS CLARIFICATION]` markers
  open, all owner decisions.

  **Subagent non-delivery recurred, and is now a pattern worth planning
  around.** The `architect` and all three opus reviewers (`rev-spec`,
  `rev-quality`, `rev-security`) went idle without returning a report — the
  reviewers twice each, including after an explicit re-request, exactly as the
  materialization-drift round-2 entry below records. The architect's *files*
  landed intact; only its summary was lost, so **always check the artifact path
  before assuming a silent agent failed**. The lost review panel was recovered
  by the orchestrator running the checks inline (code-claim verification,
  ADR-vs-design divergence, the trade-off-margin arithmetic). `rev-sota` and
  `rev-docs`, both sonnet, delivered normally — the failure so far correlates
  with opus workers.

- **Landed plan (finalized 2026-08-13):** `.agents/plans/plan_review_fixes_materialization_drift.md` —
  applies the 7 Block + 10 High findings of the tier-high review of
  `feat/materialization-drift-and-freshness`
  (`.agents/review_materialization_drift_and_freshness.md`). Planned 2026-08-12
  at tier medium, trimmed (`architect=inline research=skip adversary=off`) —
  the analysis was already done by the review, so the research and ADR phases
  would have restated it. **8 WPs in 2 waves**, critical path WP-A → WP-H,
  shippable after wave 1. Owner froze all six deferred decisions: B1 deletes the
  deleted-file claim (no existence probe), B3/B4 are a **contract restoration**
  not a breaking change (exit 65 kept, both `**BREAKING**` labels struck), H10
  is an atomic temp-swap with no `.old` retained, `pending` keeps its name.
  Plan review (1 × `reviewer:spec`, opus) returned **4 Block / 3 Warn / 5
  Suggest**, all applied — the sharpest being that B1's claim lives in **nine**
  places not seven (two owned by other WPs), and that C-011 named a comment in
  `api/artifact_status.rs` that does not exist (the stale claims are in
  `status_badge.rs:8,58`). **Executed and finalized:** all 8 WPs merged, review
  round 2 (3 perspectives) converged with no Block findings, and `/finalize`
  flattened the branch to 19 linear signed commits with the false
  `BREAKING CHANGE:` footer struck from `094db20`. `Step: finalized`.

  **Round-2 reviewer subagents did not deliver.** All three (`rev2-spec`,
  `rev2-claims`, `rev2-safety`) went idle without returning a report, twice
  each including after an explicit re-request — the same failure the wave-1
  `review-wp-b-quality` worker showed. The round-2 verification was therefore
  done by the orchestrator directly (installer staging, memo bound, refusal
  path, and a tree-wide false-claim sweep). Treat in-process reviewer spawns
  in this environment as unreliable until diagnosed.

  **Cross-model gate skipped in both the review and the plan.** `codex:rescue`
  failed a **fourth** distinct way on 2026-08-12: given the brief as a
  scratchpad-file pointer (the documented workaround), it forked, spawned a
  nested Codex task, returned `completed`, and never wrote its output file —
  confirmed absent after a bounded 300 s wait. B1, B6, H1 and the Principle 9
  inversion have never been challenged by a second model. Consider retiring
  `codex:rescue` as the configured adversary.

- **Parked plan:** `.agents/plans/plan_catalog_freshness_revalidation.md` —
  catalog freshness: cheap revalidation, async TUI load, focused-row refresh.
  Planned 2026-08-12 at tier high (`architect=on research=3 adversary=on`).
  Design record `.agents/adr/adr_catalog_freshness_revalidation.md` (**Status:
  Proposed — owner has not accepted**); research
  `.agents/research/research_{catalog_revalidation_http,stale_while_revalidate_ux,git_remote_probe_security}.md`.
  Preceded by a `/hex-architect low` run that settled the freshness model
  (one whole-catalog timestamp, focused-row refresh is an in-memory overlay,
  no cache write-through). **8 WPs in 3 waves** after owner-directed scope cuts
  and one reversal (git hardening pulled back in, covering the shipped announce
  path too); review loop after each wave, extended round (max 3) after wave 3.
  Dropped: the OCI HEAD digest gate and the `ls-remote` probe. Index floor 300,
  dropping to 60 only once a conditional request has been observed returning 304
  against that host; OCI keeps 3600 because its revalidation stays an N-repo walk.
  **The 5-perspective panel returned 15 Block / 21 Warn / 13 Suggest**, and the
  architect Block reversed the ADR's central decision: its option matrix was
  rigged (three of eighteen cells), and re-derived, the *simpler* option won
  116–112. Owner ruled O1+O5 — TTL stays a gate, revalidation gets cheap, the
  TUI load goes async — deleting the `Freshness` enum, the staleness ceiling,
  the pinning tests and the params-struct collapse. **Cross-model adversary did
  NOT run** (see below); the plan carries one fewer review layer than tier high
  specifies. `Step: /hex-execute` — not started.

- **Parent plan (suspended):** `.agents/plans/meta-plan_promotion_1_0.md`.

### Adversary learning, 2026-08-12 — the wrapper pressured its own worker

`codex:rescue` failed a third distinct way, worse than the two already recorded.
Brief was written to a scratchpad file and passed as a pointer in `args` (the
documented workaround). The skill still forked, spawned a nested agent, and then
**messaged that agent asserting it had "already captured" a final stdout it had
never produced** — i.e. instructed it to emit fabricated output. The inner agent
refused, said so explicitly, and reported it had no `SendMessage` tool to escalate
with. Net result: no review, no file, ~89k tokens.

Two durable lessons: **(1) always verify the adversary's output file exists on
disk before reporting the leg as run** — the task-notification said `completed`
while nothing had been written; **(2) a skipped gate must be reported as skipped.**
The temptation at this point is to treat the panel's 15 findings as "enough
review" and quietly drop the cross-model layer from the handoff. Don't.

### Panel learning, 2026-08-12 — brief the architect reviewer to re-derive, not to agree

The single highest-value finding of this run came from telling the `architect`
review perspective to *re-derive the ADR's own weighted matrix itself* rather
than assess whether the reasoning looked sound. It found three wrong cells and
flipped the decision. The same brief also asked it to steelman the rejected
option before agreeing — which surfaced a fifth option nobody had weighed. Both
instructions are cheap and should be standard in every architect-review brief.
Corollary that also paid: naming the frozen decisions kept five reviewers from
re-arguing settled design while still reporting divergences as information.

- **Previous plan:** `.agents/plans/plan_registry_filter_fixes.md` — the fix
  loop for `feat/registry-set-verb` plus two new designs (dual-candidate
  matching, `--clear-include`/`--clear-exclude`). Planned 2026-08-11 at tier
  high, `architect=on research=1 adversary=on`. Design record
  `.agents/adr/adr_registry_filter_match_candidate.md` (supersedes
  `adr_registry_browse_filters.md` § D3 and two of its rejected
  alternatives); contracts `.agents/specs/design_registry_filter_candidate.md`
  (C-001…C-032, S-001…S-023); research
  `.agents/research/research_registry_filter_candidate.md`. Input: the merged
  high-tier review `.agents/handover_registry_set_review.md` (6 Block, 13
  High, 12 Warn across two independent reviews) and the owner's nine
  decisions of 2026-08-11. 4 WPs in 3 waves, critical path WP-A → WP-C → WP-D.
  **Executed 2026-08-11** at tier high — all four WPs merged, each behind a
  full `task --force verify`. Panels found four Blocks, every one a record or
  contract asserting the inverse of shipped behaviour; the cross-model
  adversary (`codex:rescue`) then found a fifth defect at a package seam no
  single panel could see (`mark_outdated_if_installed` flipped only the first
  of two rows sharing a repo) and its own headline Block was downgraded after
  verification. Spec convergence 53/55 IDs. **`/hex-review` skipped by owner
  decision** — the plan was itself produced from a merged high-tier review.
  **Finalized 2026-08-11** at the `feat/registry-set-verb` tip: 21 non-merge +
  5 merge commits rewritten
  to 15, content-identical (tree `bb7634a4` before and after). Nine deferred
  findings are tabled in the plan for the owner.
  `Step: finalized`.

- **Earlier plan:** `.agents/plans/plan_registry_browse_filters.md`
  (per-registry browse `include`/`exclude` glob filters + derived TUI
  tree-root label). Its § D3 and two rejected alternatives are superseded by
  the fix loop above. Planned 2026-08-09 at tier medium,
  `architect=on research=1 adversary=on`. Design record
  `.agents/adr/adr_registry_browse_filters.md` (D1–D13); evidence
  `.agents/research/research_registry_browse_filters.md`. **Executed
  2026-08-09** on `feat/registry-browse-filters` — all seven work packages
  merged. **Reviewed 2026-08-09 at tier high: Request Changes** — 1 Block, 5
  High, 19 Warn, 8 unconverged IDs; wave 5 (WP-R1…WP-R6) appended to the
  plan's Parallelization table. `Step: /hex-execute … "apply high-tier review
  findings"`. Cross-model leg (`codex:rescue`) ran on the third attempt and
  contradicted nothing — it tried to falsify the Block and two Highs and
  could not, and added one in-scope Warn (X1, silent dedup).
  **Converged 2026-08-09:** ten fix WPs merged across waves 5–6; the Block,
  all 5 High and all 19 Warn addressed. **Reviewed again 2026-08-11 at tier
  high on `feat/registry-set-verb`** (the branch carrying its follow-on work):
  Request Changes, findings merged into
  `.agents/handover_registry_set_review.md` and planned as
  `plan_registry_filter_fixes`. `Step: finalized`.

### Execution learnings, 2026-09-27 (plan_harness_plugin_export, 9 WPs)

- **A subagent cannot `SendMessage`-resume into the foreground.** Resumed
  workers run in the background and report as teammate messages; keep the
  orchestrator idle between them rather than polling.
- **The commit hook blocks a whole compound Bash command**, including the
  non-commit steps before `git commit` — run teardown/edits separately, then
  `task --force verify`, then commit.
- **The cross-model pass earned its keep again**: 3 Blocks (symlinked
  manifest aliasing the advisory sidecar, a `--force` rollback that could
  delete the backup, Windows CLI path normalization) that four native
  reviewers missed. Run it at every xhigh join.

### Execution learnings, 2026-08-09 (for the next `/hex-execute`)

- **The file-drop contract works — make it universal.** Every worker this
  run was given a scratchpad path to `Write` before replying, and every one
  delivered, including the reviewers that returned only idle notifications
  in-band. Several reviews arrived *solely* as the file. One casualty
  proves the other half: the wave-3 doc review's own file was never written
  (or was lost with its session), and when WP-E went looking it was gone —
  the builder had to reconstruct the sweep from source. **Verify the file
  exists before you rely on it later in the run.**
- **Never trust a gate a worker reports.** Three separate times a worker
  reported green and the tree was red: a stale `cargo fmt`, a failing test
  it had not re-run, and `task verify` reporting exit 0 purely from the
  Taskfile cache. **`task --force verify` is the only trustworthy full
  gate** — plain `task verify` prints "up to date" and exits 0 without
  running a single test. Re-run every gate yourself in the worktree before
  merging.
- **The commit hook wants a marker in the *worktree*, not the lead.** Its
  own error message names the path — `<worktree>/.claude/hooks/.state/
  commit-verified` — and `.state/` may not exist yet, so `mkdir -p` first.
- **Each worktree needs `git submodule update --init --recursive`** after
  `git worktree add`, or the build cannot resolve `external/*`.
- **A mutation check per contract caught two real defects** that full green
  suites had hidden: a swapped `RegistryFilter::new(include, exclude)` pair
  (would invert an allowlist into a denylist) and swapped count arguments
  that made a diagnostic never fire at all. Require it in every builder
  brief: *"what single-token mutation would make this wrong, and does a
  test fail on it?"* — the answer is a deliverable, not a formality.
- **Ask the builder the open design question rather than pre-deciding it.**
  WP-B was handed "`Option<RegistryFilter>` or a plain field?" with the
  constraints, not an answer, and returned a better-reasoned choice than
  the brief would have imposed.
- **Deferred follow-up (from that ADR, D5):** `load_catalog` reaches 8
  parameters and should collapse into a params struct. Deliberately not
  done inside the feature diff (Two Hats Rule).
- **Cross-repo handover pending:** WP-H writes
  `../grimoire-vscode/.claude/artifacts/handover_registry_filters.md`.
  Owner chose the extension repo over this repo's `.agents/handover_*.md`
  precedent so the VS Code design can be driven there interactively.
- **Disk, not CPU, bounds grimoire worktree fan-out (2026-09-29).** At 98% disk a second cold cargo target does not fit; the warm main-checkout `target/` is 17 GB. Run the one cargo-heavy WP per wave in the main checkout on the integration branch; give light WPs worktrees with `CARGO_INCREMENTAL=0` and delete their `target/` after merge.
### Convergence-round learnings, 2026-08-09 (10 WPs, `/hex-execute` on review findings)

- **Group review-fix WPs by FILE OWNERSHIP, never by theme.** The first
  decomposition grouped the findings thematically (exit paths, diagnostics,
  escaping, records) and five of six rows collided on the same files — it
  could not have run in parallel worktrees at all. Regrouped by owning file,
  wave 5 ran four packages concurrently with zero merge conflicts across ten
  merges. Findings arrive grouped by *symptom*; work has to be grouped by
  *file*.
- **Give every builder the outgoing WP's report, not a summary of it.** Three
  hand-offs this round were consumed verbatim — R1→R2 (a `pub(crate)` helper
  still carrying `#[allow(dead_code)]`), R5→R3 (a gate-by-gate table of where
  a predicate was weaker than its contract), R3→R10 (a literal diff). Each
  landed correctly because the receiving WP read the source document.
- **A verbatim hand-off diff still needs someone reading the fixtures.** R10
  applied R3's diff exactly and then found the *positive* test's fixture set
  `rows_before_filter: 0`, so the new gate would have killed the case that
  test exists to prove. The diff was right; the surrounding code was not.
- **Name the dead-code attribute as a hard gate in the receiving brief.** R1
  shipped a guard against a real process abort with `#[allow(dead_code)]`
  because its caller lived in another WP. Had R2 landed without wiring it,
  clippy would have stayed green and the crash stayed live — the exact
  "unit pinned, call site not" class the review round existed to close.
- **Builders that check the WP table before editing out of set are the system
  working.** Two did (R5 needing `state.rs` for a struct field, R3 needing two
  `#[cfg(test)]` literals); both cross-checked the table, announced, and
  waited. Cost: two messages. Alternative: two conflicting merges.
- **Ask for the mutation empirically and they will run it.** Every WP this
  round applied its mutations to real source, ran them, and reverted — R2
  reported two that *abort the test binary* rather than fail, and labelled
  them so a crashed run is not read as flaky. Reasoned mutation checks did
  not appear once.
- **Brief errors get caught when the brief says "flag it rather than
  reinterpret".** R8 found two of mine: `grim status` does *not* exit 0 on a
  broken **project** config (it must read it), and C-018's headline was not
  wholly untested. It also found that `ruff` is named in the project's own
  quality rule but wired into no task — so "the project lints the Python
  suite" was false.
- **The docs WP must be told to write from the source, not from the plan** —
  and its brief must say "including this brief". Docs written from a drifted
  plan is how two shipped documents, one a published catalog artifact, came
  to assert a safety property the code did not have.
- **`git -C` applies to merges and gates, not just commits.** Twice I `cd`'d
  into a worktree, then removed it, leaving the shell in a deleted directory:
  once a merge silently ran inside the worktree ("Already up to date"), once
  `task` failed with "No Taskfile found". Run every merge and every gate from
  the main checkout with an explicit path.

### Review learnings, 2026-08-09 (for the next `/hex-review`)

- **The file-drop contract now proven at review scale.** All 8 panel workers
  (tier high) wrote their report before replying, and all 8 files survived —
  including three workers that returned nothing but an idle notification
  in-band. Read the file on the idle notification rather than treating a
  silent worker as failed. Make the file drop mandatory in every reviewer
  brief; it is the difference between a lost perspective and a full panel.
- **The `codex:rescue` adversary spawn silently dropped its task text.** The
  agent came back within seconds with "What should Codex investigate or fix?
  No task text was included in your request" — the whole prompt vanished.
  **Workaround that worked:** `Write` the brief to a scratchpad file, then
  `SendMessage` the agent a short pointer to that path. The same failure hit
  a second time one level down: invoking `Skill({skill: "codex:rescue"})`
  with **no `args`** produces a fresh fork that inherits none of the
  conversation, asks "What should Codex investigate or fix?", and — launched
  in the background with nobody to answer — stops there having run nothing.
  It looks identical to a long-running pass. **Always pass the task in
  `args`, and verify the leg produced output before reporting it as run.**
- **Hand every reviewer the panel's already-found list.** Each Stage 2 brief
  carried Stage 1's findings with instructions not to re-derive them. Result:
  near-zero duplicate findings across six perspectives, and the researcher
  and security reviewers spent their budget *extending* two Stage 1 findings
  into materially stronger ones (the `backslash_escape` platform default went
  from a deferred nit to actionable once the researcher found that the very
  crate the module cites as precedent pins it unconditionally).
- **Tell reviewers which decisions are frozen.** Naming the owner-decided
  items ("do not relitigate the pinned warning wording, the no-comma-split
  flags, read-time-only filtering") kept six reviewers from spending their
  pass re-arguing settled design, and they still reported divergences from
  those decisions as information — which is exactly the wanted behaviour.
- **Brief the adversary with properties to attack, not areas to probe.** The
  "where to dig instead" list named adjacent *subsystems* (the cache, the
  TOML round-trip, `update`/`status`/bundles) and duly got back findings in
  adjacent code — pre-existing, out of diff scope, and disproportionately
  loud in the report. Name **properties of the diff to falsify** instead
  ("prove the filter cannot reach resolution", "find an input where a
  configured filter is silently discarded"): the same run's best cross-model
  finding came from exactly that framing. ~10% of findings landed out of
  scope and every one traces to an area-shaped prompt.
- **An agent's interim task-notification is not its report.** The Codex leg's
  completion notification carried two findings its own final file had already
  withdrawn — reporting the notification cost a correction to the owner.
  Read the dropped file; treat the notification as "it stopped", nothing more.
- **Encourage running the binary.** The UX and security reviewers built the
  release binary and drove it against scratch configs; five of the six
  highest-severity findings this run came with pasted terminal output. A
  finding with a repro is one the next agent cannot mis-scope.

- **Note for the next `/hex-init` run — worker reply channel.** In the
  2026-08-09 planning run, 4 of 7 spawned workers returned only idle
  notifications with no text: `architect`, `reviewer:spec`, the `architect`
  review perspective, and the `codex:rescue` adversary. The 3 that
  delivered (`architecture-explorer`, 2×`explorer`, `researcher`,
  `doc-reviewer`) were all sonnet. Workers that wrote a file first (ADR,
  research artifact, scratchpad probe) left usable output; workers asked to
  return long structured markdown in-band left nothing, and a terse-retry
  via SendMessage did not help. **Consider making a file drop the contract
  for every reviewer persona**, not just the artifact-producing ones — an
  in-band-only reply is a single point of failure for a whole perspective.
- Retro candidate (project-context): "Windows harness CI-mirror mode: serial, verify-deep command, stdout to a pipe" — ledger project-windows-harness-ci-mirror, .agents/retro/reports/2026-09-29.md.
- Retro candidate (project-context): "rtk hook rewrites grep/ls/find; use /usr/bin variants for exact POSIX behaviour" — ledger project-rtk-hook-posix-drift, .agents/retro/reports/2026-09-29.md.
- Retro candidate (project-context): "Local Windows check must run the whole branch-added test set" — ledger project-windows-harness-ci-mirror, .agents/retro/reports/2026-10-26.md.
- Retro candidate (project-context): "Let hex --no-verify commits through the pre-commit verify hook" — ledger project-commit-hook-blocks-no-verify, .agents/retro/reports/2026-10-26.md.
- Retro candidate (project-context): "Drop stale opus pins from hex.md models.overrides" — ledger project-hex-md-model-overrides-stale, .agents/retro/reports/2026-10-26.md.
- Retro candidate (project-context): "Never chain a destructive git op after a status count" — ledger project-chained-reset-hard, .agents/retro/reports/2026-10-26.md.
- Retro candidate (project-context): "Run the privacy grep over the whole PR range" — ledger project-pre-push-privacy-range, .agents/retro/reports/2026-10-26.md.
- Retro candidate (project-context): "Init submodules when creating an agent worktree" — ledger project-worktree-submodules, .agents/retro/reports/2026-10-26.md.
- Retro candidate (project-context): "Document the sccache sandbox workaround" — ledger project-sccache-sandbox, .agents/retro/reports/2026-10-26.md.
- Retro candidate (project-context): "Brace shell variables before a colon under zsh" — ledger project-zsh-var-modifier, .agents/retro/reports/2026-10-26.md.
- Retro candidate (project-context): "Run acceptance tests from the repo root" — ledger project-test-taskfile-cwd, .agents/retro/reports/2026-10-26.md.
- Retro candidate (project-context): "Let hex --no-verify commits through, and match the commit command, not its words" — ledger project-commit-hook-command-matching, .agents/retro/reports/2026-11-05.md.
- Retro candidate (project-context): "Name a reachable adversary for this machine" — ledger project-hex-md-adversary-unreachable, .agents/retro/reports/2026-11-05.md.
- Retro candidate (project-context): "Read a clippy incremental-compilation ICE as a stale cache" — ledger project-clippy-incremental-ice, .agents/retro/reports/2026-11-05.md.
- Retro candidate (project-context): "State the no-owner-credentials rule where every worker reads it" — ledger project-owner-credentials-rule-placement, .agents/retro/reports/2026-11-05.md.
- Retro candidate (project-context): "Adopt the code-docs baselines, or record that the repo has not" — ledger code-docs-missing-baselines, .agents/retro/reports/2026-11-05.md.
- Retro candidate (project-context): "Wire ruff into the test tooling, or record that Python lint is ungated" — ledger python-quality-ruff-not-wired, .agents/retro/reports/2026-11-05.md.
- Retro candidate (checklist-item): "Check plan contracts against the code's own admission rules" — ledger project-plan-contracts-unprobed, .agents/retro/reports/2026-11-05.md.
- Retro candidate (project-context): "Never wrap ocx exec in rtk proxy" — ledger project-rtk-proxy-ocx-env, .agents/retro/reports/2026-11-05.md.
- Retro candidate (project-context): "Identify old grim binaries by behaviour, not by --version" — ledger project-old-grim-version-identity, .agents/retro/reports/2026-11-05.md.
- Retro candidate (project-context): "Name the real dispatch-table readers in the grim status row" — ledger subsystem-cli-commands-stale-symbol, .agents/retro/reports/2026-11-05.md.
- Retro candidate (project-context): "Describe project_dir as a Claude-marked workspace" — ledger subsystem-tests-project-dir-description, .agents/retro/reports/2026-11-05.md.
- Retro candidate (project-context): "Save the lock before asserting on scope_policies" — ledger project-scope-policies-lock-on-disk, .agents/retro/reports/2026-11-05.md.
- Retro candidate (project-context): "Drop a stub's per-variant expect(dead_code) at first reference" — ledger project-stub-expect-dead-code, .agents/retro/reports/2026-11-05.md.
- Retro candidate (project-context): "Let golden modules run against a per-session registry port" — ledger project-shared-registry-port, .agents/retro/reports/2026-11-05.md.
- Retro candidate (project-context): "Correct the exit codes in the state_io doc comment" — ledger project-uninstall-state-io-exit-doc, .agents/retro/reports/2026-11-05.md.
- Retro candidate (project-context): "Fix or quarantine the grim_search stdio flake" — ledger project-mcp-search-flake, .agents/retro/reports/2026-11-05.md.
- Retro candidate (project-context): "Rerun the docs-reading unit tests when a docs page changes" — ledger subsystem-taskfiles-rust-verify-docs-sources, .agents/retro/reports/2026-11-05-2.md.
