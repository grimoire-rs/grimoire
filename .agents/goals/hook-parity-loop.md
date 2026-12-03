# Goal: Hook parity loop

Source: .agents/discussions/hook-parity-loop.md · Written: 2026-12-02 by /hex-loop

## Definition of done

- [x] "Native parity by passthrough" — evidence: the commit, PR comment or
  artifact that satisfies it; the parity matrix for Claude Code, Codex,
  Copilot and Qoder in the PR, each row reachable through grim or carrying a
  mechanical reason.
- [x] "All 17 issues are addressed" — evidence: the commit, PR comment or
  artifact that satisfies it; one commit per issue #418 to #434 on the PR
  branch, in a linear history.
- [x] "No existing interface breaks, except through the bug fixes" — evidence:
  the commit, PR comment or artifact that satisfies it; the upgrade fixture
  built from the last release.
- [ ] PR merge-ready (DONE block only) — evidence: the PR URL, and the
  PR is not a draft.
- [ ] CI green per job (DONE block only) — evidence: every check run on
  the PR head SHA with its conclusion; every skipped job states its
  skip reason (its `if:` or path filter).
  A skip with no reason is not green.
- [ ] Deep verify passed (DONE block only) — evidence: the full documented
  verification result.

## Autonomy

- Prompting: never — no question waits for a human; a doubt runs
  § Issue resolution.
- Granted acts (authority: the pasted prompt): The loop may push its feature
  branch, open one pull request, and dispatch verification CI including the
  deep tier on that branch; It never merges and never pushes to main
- Forbidden or narrowed acts: It never merges and never pushes to main.

## Issue resolution

Every doubt — an ambiguous requirement, a design question, a failure
with an unclear cause — runs this protocol:

1. Delegate the research to a sub-orchestrator.
2. Record question → research → decision in this file or in the PR.
3. Defer to a GitHub issue only in hard cases — the research ends with no
   decision, or the decision needs an act outside the grants; the issue
   link is the recorded decision.
4. Every doubt not deferred ends in an action.
5. A pre-existing failure that blocks done is in scope and runs this
   protocol.
6. Findings outside this goal's scope become follow-up issues.
7. Secrets and credential-bearing logs are never written to any committed
   file, commit message, PR text, PR comment or review comment, or issue.
   Security findings are never filed as issues:
   this file records them by reference only — location and class, no
   secret value or exploit detail — and only the DONE block reports them
   in full.

## Loop shape

- Entry point: Run the /hex-plan skill on "Hook parity loop, per .agents/discussions/hook-parity-loop.md".
- Refinement rounds: 2 — counts outer cycles: each review ⇄ execute
  pass is one, and so is every failed repair or retry cycle — a red
  gate's fix pass, an execute or finalize retry, a post-finalize CI fix ⇄
  re-finalize pass. Inner review-fix rounds do not count, and their limit
  is untouched.
  Past 2, the DONE block reports every remaining criterion `not met`
  and the run stops.
- Ticks: /hex-loop commits nothing. The session creates or switches to
  the branch the pasted prompt's I9 names and commits this file first on
  it. A box is ticked only between hex-mode runs, never during one, and
  each tick is committed at once; every tick lands before the final
  /hex-finalize, none after it. The `(DONE block only)` criteria are
  evidenced only in the closing DONE block, never ticked.

## Rules

None.

## Emphasis

What the source stresses, as quoted echoes of its text:

- "No existing interface breaks, except through the bug fixes."
- "Each is a Conventional Commit with a DCO sign-off and names exactly one of #418 to #434 with `Fixes #N`."
- "`ProjectionRow` (seven issues), `assemble` (four) and `hook_registration` (five)" are the source's three conflict zones.
- "Late defects were found by live client runs and end-to-end execution, not by unit checks."

## Context

- Source discussion: `.agents/discussions/hook-parity-loop.md` — owner
  decisions, the commit order, five open questions with recommendations, and
  the verification list.
- Research: `.agents/research/research_hook_parity_loop_recon.md`,
  `.agents/research/research_hook_parity_loop_delivery_shapes.md`,
  `.agents/research/research_hook_parity_loop_history.md`.
- Issues: https://github.com/grimoire-rs/grimoire/issues/417 and its children
  #418 to #434.
- Records the source names: `.agents/adr/adr_hooks_support.md`,
  `.agents/adr/adr_hook_native_dispatcher.md`,
  `docs/src/content/docs/stability.md`, `docs/src/content/docs/hooks.md`.
