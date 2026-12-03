# Discussion: Hook parity loop

State: handed-off → loop · Updated: 2026-12-02
Ratified: 2026-12-02 → loop
Confidence: ratified by the owner at the restate; backed by three research files of 2026-12-02 (codebase recon, delivery shapes, batch history); vendor facts come from vendor documentation and are not confirmed by live runs

## Intent

The owner wants an unattended loop that fixes every hook-parity issue tracked
under grimoire-rs/grimoire#417 (children #418 to #434), working in parallel
where it can. The loop ends in one mergeable, release-ready pull request with a
linear commit history in which each commit fixes one of those issues.

Why now: a comparison of grim's `hook` kind with the native hook systems of
Claude Code, Codex, Copilot and Qoder found the gaps, and a user report showed
that a hook `deny` does not block on Codex (#418).

Direction the owner gave for the feature set: one common layer every client
understands, plus a passthrough for whatever a single vendor offers. Consent to
an artifact is trust in its author, so no capability limit is justified by
distrust of a consented publisher.

Out of scope:

- Merging the pull request, pushing to `main`, a version bump, a tag and the
  site changelog page. The release is a separate step of the owner.
- Project scope for Codex and Copilot (decided under #424 below).
- Clients whose hooks are plugin code (OpenCode, Kilo, Amp, OpenClaw, Cline).
- The Windows arming list; live verification on Windows stays with #247.
- Parity gaps the matrix finds that none of the 17 issues covers. They become
  new issues, not commits of this pull request.

## Requirements

- **Native parity by passthrough.** Owner, 2026-12-02: the security model
  changed, so everything a hook can do in a native client must be reachable
  through grim as well. Where grim has no common concept for a capability, the
  author reaches it through a vendor-specific passthrough. The loop must check
  this, not assume it: for each of Claude Code, Codex, Copilot and Qoder it
  produces a parity matrix of events, registration fields, response fields and
  handler types, and each row is either reachable through grim or carries a
  mechanical reason.
- **All 17 issues are addressed.** None is dropped from the batch.
- **No existing interface breaks, except through the bug fixes.** A hook
  manifest, handler envelope, handler response, CLI flag, JSON output and
  installed layout that work today keep working unchanged. New fields are
  optional with a default. The two defects (#418, #419) may change observable
  behaviour because the current behaviour is wrong.

## Decisions

- **Scope of the pull request: all 17 issues (#418 to #434) in one pull
  request.** Owner decision, 2026-12-02. The alternative on the table was to
  ship the two defects (#418, #419) first as a separate patch release; the
  owner chose one pull request.
- **Design decisions are the owner's, taken in this discussion before the loop
  starts.** This covers native-event dispatch (#421), project scope for Codex,
  Copilot and Qoder (#424), a mutator on shell-command tools (#427) and
  non-command handler types (#431). The loop makes no direction ruling of its
  own on these four.
- **Release ready means live proof where the host allows it.** The loop runs
  real client sessions for the clients installed on the host (`claude`, `codex`,
  and `qodercli` if its login works) and records the results. What it cannot run
  (Copilot, Windows) is listed in the pull request as steps for the owner before
  merge.
- **#421, vendor-native events: open passthrough.** Owner decision,
  2026-12-02. An event name the author writes for a client under
  `<vendor>.event` is registered with that client as written. The handler gets
  the client's raw payload and answers through the vendor response passthrough
  of #430. Grim keeps no per-event table, so a new vendor event needs no grim
  release. Known cost: a misspelled event name never fires, and grim can only
  warn. Alternatives not chosen: a curated per-client event table; passthrough
  plus new portable events (`UserPromptSubmit`, `SessionEnd`).
- **#427, mutator on shell-command tools: lift the refusal on every client
  that supports the rewrite.** Owner decision, 2026-12-02. The
  `MutatorOnShellCommandTool` decline in `src/install/vendor.rs` goes away and
  the record that introduced it (decision K in
  `.agents/adr/adr_hook_native_dispatcher.md`) is updated. On Copilot the
  transcript shows the original command while the rewritten one runs; that is
  documented, not blocked. Alternative not chosen: an author opt-in field.
- **#424, project scope: untracked file only.** Owner decision, 2026-12-02.
  Qoder gets project scope through `.qoder/settings.local.json`, which grim
  also adds to `.gitignore`. Codex and Copilot have no untracked project hook
  file, so they stay global-only and the docs state the reason per client.
  Grim never writes a machine-specific path into a tracked file. Alternative
  not chosen: a portable launcher reference committed for all three clients.

- **#431, handler types other than a command: native handler passthrough.**
  Derived by the assistant from the owner's parity requirement above and
  confirmed by the owner at the restate, 2026-12-02. A hook
  entry may declare a vendor-native handler (prompt, agent, HTTP, MCP tool)
  under its `[hooks.<client>]` table. Grim registers it as its own client entry
  beside the launcher, does not run it and does not compose its answer. A
  client without that handler type declines the entry with a named reason.

- **Work the loop cannot prove by a live run still lands and closes its
  issue.** Owner decision, 2026-12-02. The commit says `Fixes #N` on the
  strength of vendor documentation and tests. This applies to #433 (Copilot is
  not installed on the host) and to #434 (none of its six clients is
  installed). The pull request body still lists every item that had no live
  run. Alternative not chosen: `Refs #N` with the issue left open.
- **#434: all six clients (Droid, Cursor, Junie, Antigravity, Gemini CLI,
  Kiro) are built and listed as supported without a live run.** Owner
  decision, 2026-12-02. This drops, for these six, the current rule that a
  client is listed only after a live run; the loop updates the place that
  states the rule (`.claude/rules/subsystem-install-layout-hooks.md` and the
  roster in `docs/src/content/docs/clients.md`). Alternatives not chosen: mark
  them unverified; build Droid only.
- **Base branch: current `origin/main`.** The owner asked to merge
  `fix/hook-registration-ownership` first. It is already merged (pull request
  #412, 2026-12-01; its four commits are on `main` as 73b58141, a70ef6ad,
  b8386e80, 9ab3615c), so nothing waits.
- **Loop autonomy: push, pull request and the deep CI tier.** Owner decision,
  2026-12-02. The loop may push its own feature branch, open the one pull
  request, rerun and dispatch verification CI on that branch, and dispatch the
  deep verification tier (which includes Windows) before it reports done. It
  never merges and never pushes to `main`. This grant is for this loop only.
- **Release ready means pull request content only.** Owner decision,
  2026-12-02. Conventional Commits, one per issue, each with `Fixes #N`;
  updated docs, first-party catalog skills and decision records; no version
  bump and no changelog page.
- **Issue texts corrected.** On 2026-12-02 the wrong statements in #421, #423,
  #429 and #433 were corrected on GitHub, so the issue bodies match the recon.
- **Working method (the assistant's ruling, accepted by the owner at the
  restate, 2026-12-02).** The
  issues are cut into serial chains along the three conflict zones named under
  Research, with at most three worker worktrees, one shared build directory and
  one full gate at a time. The linear order of the 17 commits follows the
  dependencies: #418, #420, #419, #426, #422, #425, #430, #428, #423, #427,
  #429, #421, #431, #424, #432, #433, #434. The receiving planner may change
  the order where the dependencies allow it.

## Research

- `.agents/research/research_hook_parity_loop_delivery_shapes.md` (2026-12-02).
  A closing keyword in a commit message closes its issue when that commit
  reaches the default branch; a pull request description links at most 10
  issues; a squash merge collapses the series, so per-issue commits survive
  only a rebase merge or a fast-forward. Kernel practice suggests about 15
  patches per series. Pull requests from parallel agents conflict textually in
  about 28 to 42 percent of cases in two studies.

- `.agents/research/research_hook_parity_loop_recon.md` (2026-12-02). Per-issue
  file map. Three true conflict zones: the `ProjectionRow` struct and its 16
  rows in `crates/grimoire-hook-core/src/projection.rs` (#418, #420, #425,
  #428, #432, #433, #434); `assemble` in
  `crates/grimoire-hook-core/src/pipeline.rs` (#422, #425, #428, #430);
  `hook_registration` and `classify_matcher` in `src/install/vendor.rs` (#421,
  #423, #427, #429, #431). Dependencies: #420 after #418; #421 needs #430;
  #431 after #429; #427 after #423; #434 after the issues that add projection
  columns (#425, #428). Records that must change with the code sit in
  `.agents/adr/adr_hooks_support.md` (D3, D4, A1, Decision K, the client
  response table). `docs/src/content/docs/stability.md` lines 530 to 580 call hooks
  experimental and freeze the launcher argv, exit codes, the dispatch table
  read rule, the registration shape and the `schema = 1` wire format. The
  launcher may depend on `serde` and `serde_json` only and has a size budget
  (`task rust:hook:size`). Host clients: `claude` 2.1.334, `codex` 0.172.0,
  `qodercli` 1.1.102 (login unverified); no `copilot`.
- `.agents/research/research_hook_parity_loop_history.md` (2026-12-02). Earlier
  hook batches: pull requests #98, #176, #246, #412; the closest analogue to
  this batch is the issue sweep #345 (one commit per issue, 24 commits, a gate
  after each of four landings). Shared files forced serial order every time.
  Late defects were found by live client runs and end-to-end execution, not by
  unit checks. Recorded loop caps: two outer cycles, two inner fix rounds, then
  list the rest as open. Recorded host limits: about three worktrees, one
  shared build directory, one full gate at a time.

## Related

- Tracking issue grimoire-rs/grimoire#417 and its children #418 to #434.
- Earlier, still open: #169 (Qoder mutator), #247 (Windows live verification),
  #252 (exec form for Claude and Qoder hooks).
- Pull request #412 (`fix/hook-registration-ownership`, plan
  `.agents/plans/bugfix_plan_hook_registration_ownership.md`) is merged; the
  loop builds on it.
- Hook code: `crates/grimoire-hook-core/src/`, `crates/grim-hook/`,
  `src/install/vendor.rs`, `src/install/hook_registrar.rs`.
- Contracts: `docs/src/content/docs/hooks.md`,
  `catalog/skills/grim-authoring/references/hook-spec.md`.
- Records: `.agents/adr/adr_hook_native_dispatcher.md`,
  `.agents/adr/adr_hook_workspace_consent.md`,
  `.agents/adr/adr_artifact_trust_model.md`, `.agents/upstream-watchlist.md`.
- `.agents/adr/adr_hooks_support.md` (decisions D3, D4, A1, K and the client
  response table).
- `docs/src/content/docs/stability.md`, `docs/src/content/docs/clients.md`.

## Open questions

- [NEEDS CLARIFICATION: #421, #429 and #431 change the dispatch table key and
  the registration grim writes, and `docs/src/content/docs/stability.md` freezes
  the dispatch table read rule, the registration shape and the `schema = 1`
  wire format. How do the three land without breaking those?]
  Recommended: additive only. A new optional field carries the native event
  name, a hook without vendor fields produces a byte-identical registration and
  dispatch row, and an upgrade fixture from the last release proves it. The
  reason: the owner's rule that no existing interface breaks.
- [NEEDS CLARIFICATION: #423 asks for pattern matchers and gives a regular
  expression as its example. The launcher may not link a regex crate.]
  Recommended: keep the authored form a glob (`mcp__github__*` already builds
  and matches in the launcher) and translate it to each client's anchored
  regular expression at registration. The reason: the launcher dependency
  allowlist and size budget.
- [NEEDS CLARIFICATION: the #434 decision drops the live-run rule for six new
  clients. Does it also change the Windows arming list?]
  Recommended: no. Windows live verification stays with #247. The reason: the
  owner's answer named the six clients only; this reading is the assistant's.
- [NEEDS CLARIFICATION: #418 was reported on Codex 0.173.0 and the host has
  0.172.0.] Recommended: the loop's live Codex runs use the newest released
  Codex CLI, and the owner updates the host install before the loop starts.
- [NEEDS CLARIFICATION: the parity matrix will show native capabilities that
  no issue covers, for example more registration places (plugin and skill
  frontmatter, managed settings), client variables for a handler, a `defer`
  verdict and matchers on non-tool events.]
  Recommended: the loop files one issue per uncovered row and links it under
  #417. The reason: the owner's rule of one commit per existing issue.
- [NEEDS CLARIFICATION: `qodercli` 1.1.102 is installed and its login state is
  unknown.] Recommended: the loop tries one live Qoder run; without a login the
  Qoder items land as unproven work under the decision above.

## Verification

- `env -u OCX_GLOBAL task verify` passes on the final branch, with `TMPDIR`
  outside `/tmp` on this host. `task rust:verify`, `task rust:hook:size` and
  `task catalog:verify` are the dev-loop gates; `task docs:check` covers the
  docs pages.
- The pull request has 17 commits on top of `origin/main`, in a linear
  history. Each is a Conventional Commit with a DCO sign-off and names exactly
  one of #418 to #434 with `Fixes #N`. The pull request can be fast-forwarded
  or rebase-merged, never squashed.
- #418 has a regression test that fails before the fix, and a live Codex run
  that shows a denied command does not run.
- A parity matrix for Claude Code, Codex, Copilot and Qoder is part of the
  pull request. Each row (event, registration field, response field, handler
  type) is reachable through grim or carries a mechanical reason.
- An upgrade fixture built from the last release proves that a hook manifest,
  a registration and a dispatch row written by that release still work, and
  that a hook without new fields produces the same registration as before.
- Live runs are recorded for `claude` and `codex`, and for `qodercli` if its
  login works. The pull request body lists every item that had no live run.
- CI on the pull request is green, including one run of the deep
  verification tier.
- Each changed decision in `.agents/adr/adr_hooks_support.md` and
  `.agents/adr/adr_hook_native_dispatcher.md` is updated in the commit that
  changes the behaviour, and `docs/src/content/docs/hooks.md`,
  `docs/src/content/docs/clients.md` and
  `catalog/skills/grim-authoring/references/hook-spec.md` match the code.
