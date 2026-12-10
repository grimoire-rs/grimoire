# Goal: Vendor passthrough block and per-agent OpenCode permission

Source: .agents/discussions/agent-opencode-permission.md · Written: 2026-12-09 by /hex-loop

## Definition of done

- [x] "One general mechanism for harness-specific configuration, object-valued fields included, checked for how it integrates with the existing typed `<vendor>.<field>` metadata keys and stays consistent with them." — evidence: the commit, PR comment or
  artifact that satisfies it.
- [x] "A new upstream key must not block adoption until grim learns it." — evidence: the commit, PR comment or
  artifact that satisfies it.
- [x] "No harness-agnostic permission representation exists to adopt." — evidence: the commit, PR comment or
  artifact that satisfies it.
- [x] "No per-key allowlist decides what may pass through." — evidence: the commit, PR comment or
  artifact that satisfies it.
- [x] "The `upstream-refresh` skill (`.claude/skills/upstream-refresh/`) gains a step that classifies newly found harness agent fields as harmless or command-running" — evidence: the commit, PR comment or
  artifact that satisfies it.
- [x] "The loss of an author's tool limits is checked on every supported client, for skills and agents, and the ADR covers what the audit found, not OpenCode alone." — evidence: the commit, PR comment or
  artifact that satisfies it.
- [x] "A consumer can opt out of the derived OpenCode permission block through a grim configuration key." — evidence: the commit, PR comment or
  artifact that satisfies it.
- [x] "Native keys are built for agents, skills and rules in the same piece of work, with one shape, one merge rule and one consent gate across the three." — evidence: the commit, PR comment or
  artifact that satisfies it.
- [x] "An artifact that carries a native key stamps a feature token (`src/oci/features.rs`), so a grim that predates the mechanism answers \"update grim\"" — evidence: the commit, PR comment or
  artifact that satisfies it.
- [x] "`grim build` and `grim release` parse every native value and fail with exit 65 when it is not valid YAML" — evidence: the commit, PR comment or
  artifact that satisfies it.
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
- Granted acts (authority: the pasted prompt): only inside /hex-finalize
  run in this session, force-push with lease to
  "hex/agent-opencode-permission"; create or update that branch's one PR;
  flip it draft → ready; dispatch documented release-grade workflows.
  Opening issues on this repository. CI changes allowed at
  .github/workflows/, as the human chose. Every default one-way door is
  pre-authorised, per the recorded answer.
- Forbidden or narrowed acts: None.

## Issue resolution

Every doubt — an ambiguous requirement, a design question, a failure
with an unclear cause — runs this protocol:

1. Delegate the research to a sub-orchestrator.
2. Record question → research → decision in this file or in the PR.
3. Defer only in hard cases — the research ends with no decision, or the
   decision needs an act outside the grants. Defer to an issue when I9
   grants opening issues, else to a § Would-be issues entry; the issue
   link or the entry is the recorded decision.
4. Every doubt not deferred ends in an action.
5. A pre-existing failure that blocks done is in scope and runs this
   protocol.
6. Findings outside this goal's scope become follow-up issues when I9
   grants opening issues, else § Would-be issues entries.
7. Secrets and credential-bearing logs are never written to any committed
   file, commit message, PR text, PR comment or review comment, or issue.
   Security findings are never filed as issues or would-be issues:
   this file records them by reference only — location and class, no
   secret value or exploit detail — and only the DONE block reports them
   in full.

Open questions: the ten `[NEEDS CLARIFICATION: …]` entries under
`## Open questions` in the source, each with a `Recommended:` line. None is
a tagged `open` item; each runs this protocol when the plan reaches it.

### Would-be issues

None.

## Loop shape

- Entry point: Run the /hex-plan skill on "Vendor passthrough block and per-agent OpenCode permission, per .agents/discussions/agent-opencode-permission.md".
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

What the source stresses, as quoted echoes of its settled `## Decisions`:

- "`native.<client>.<path>`, where `<path>` uses the harness's own field names. Everything under `<client>.` is grim-typed and validated; everything under `native.` is passed through."
- "An unmarked unknown `<client>.<field>` key keeps today's behaviour: a typo warning and a drop"
- "each key replaces the node at its path and nothing else."
- "`native.opencode` with no field is not supported"
- "a value grim generates or renders from a common frontmatter field is replaced by a typed key for that client, and that in turn by a native key."
- "Fields grim lists as harmless pass ungated. Fields grim lists as command-running (Claude `hooks`, `mcpServers`) need workspace consent"
- "grim derives an OpenCode permission block from the common `tools` list by default"
- "grim writes OpenCode's V1 form now"
- "grim keeps installing and warns at `grim build` and at install, for skills as well as agents."

## Context

- Source discussion: `.agents/discussions/agent-opencode-permission.md` —
  41 settled items, the non-goals, ten open questions with recommendations,
  and the verification list. Its title predates the final shape: the
  mechanism is `native.` metadata keys, not a block.
- Research: `.agents/research/research_agent_opencode_permission_recon_20261209.md`,
  `.agents/research/research_agent_opencode_permission_prior_art_20261209.md`,
  `.agents/research/research_agent_vendor_passthrough_archaeology_20261209.md`,
  `.agents/research/research_agent_vendor_passthrough_competitive_20261209.md`,
  `.agents/research/research_agent_vendor_passthrough_community_20261209.md`,
  `.agents/research/research_agent_vendor_passthrough_harness_formats_20261209.md`,
  `.agents/research/research_tool_restriction_cross_client_audit_20261209.md`.
- Issues: https://github.com/grimoire-rs/grimoire/issues/464 (the request),
  https://github.com/grimoire-rs/grimoire/issues/289 (OpenCode V2 in the
  settings kind, not changed here).
- Records the source names: `.agents/adr/adr_structured_vendor_metadata.md`
  (superseded by this work), `.agents/adr/adr_tool_namespaced_metadata_rendering.md`,
  `.agents/adr/adr_agent_artifact_kind.md`, `.agents/adr/adr_artifact_trust_model.md`,
  `.agents/adr/adr_render_layout_stability.md`, `docs/src/content/docs/agents.md`,
  `docs/src/content/docs/stability.md`.
- The source, its seven research files and the `.agents/memory/hex.md`
  hand-off record are uncommitted in this worktree. A worktree created
  later does not contain them until they are committed on the goal branch.
Checked: 2026-12-10T03:35Z DONE by ocx package exec ocx.sh/arcana/hex:0.7.2 -- hex goal check (ci: unverified)
