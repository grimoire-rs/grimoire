---
paths:
  - "src/oci/**"
  - "src/install/**"
  - "src/command/hook*"
  - "src/command/login.rs"
  - "src/command/logout.rs"
  - "src/command/publish*"
  - "src/command/release*"
  - "catalog/**"
  - "crates/**"
---

# Grimoire Threat Model

**The trust boundary, stated once.** Every security finding in this project is scoped by this
file. Without a written boundary, reviews churn: the same finding gets raised as a Block by one
reviewer and dismissed as a non-goal by the next, and neither is wrong because nobody said which
attacker we defend against.

> **Scope note:** `src/command/hook*` is now in `paths:` above — `src/command/hook.rs` and its
> runtime submodules exist, so the glob matches. It was deliberately absent until then, because a
> glob matching nothing is a rule that silently never fires and
> `test_all_rule_globs_match_files` enforces that. The glob covers the dispatcher runtime, whose
> whole design is this file's invariants: **I1** (nothing armable inside a repository), **I3** (grim
> never converts its own failure into a verdict), and **I6** (secrets never in argv or the environment).

Read this **before** filing or triaging a security finding, and before designing anything that
executes code, writes into a file grim does not own, or reads content from a registry.
Companion: [`quality-security.md`](./quality-security.md) (the OWASP/STRIDE checklist and attack
surfaces). This file says *whom* we defend against; that one says *how*.

## What grim is

A package manager that fetches artifacts from OCI registries and materializes them into
AI-agent config on a developer's machine. As of the hook kind it also **arms code that a client
executes automatically**, and, as of the mod kind, writes publisher code a client loads into its own process. So grim sits on a supply chain, and its risk class is the supply
chain's.

## In scope — attackers we defend against

| # | Attacker | Why it is in scope |
|---|---|---|
| **T1** | **A malicious or compromised artifact publisher.** Content arrives from a registry the user may not control; a legitimate package may be taken over. | This is grim's core exposure. Named incidents across eight ecosystems (npm, RubyGems, PyPI, Homebrew, VS Code, Cargo `build.rs`, GitHub Actions, Bun) are all this attacker. |
| **T2** | **A mutable-identity swap.** The same reference resolving to different bytes — a force-pushed tag, a re-pushed digest-less ref. | CVE-2025-30066 (tj-actions, 23,000+ repos), trivy-action (75 of 76 tags force-pushed), Bun's name-only trust (CVE-2026-24910). Content-digest resolution is grim's structural answer; anything that resolves outside it reopens the class. |
| **T3** | **An untrusted repository the user clones or opens.** Cloning a dependency, a fork, a contributor's branch, a sample repo, or opening any of them in an AI client. | The user is *not* vouching for a repo by cloning it. Cursor has 4+ CVEs of this exact shape in 18 months. Anything armable that travels in a repository is exposed to this attacker. A repository can also declare a `settings` package, so nothing applies before workspace consent and a record it delivers is discarded. |
| **T4** | **Prompt injection driving the agent.** Untrusted content in a file, a diff, a web page or a tool result steering the agent into authoring or modifying config. | PromptArmor's Claude Code marketplace attack is precisely this: an injected payload drove a hook that rewrote the permission store. The agent is a confused deputy holding the user's privilege. A `grim add` it runs is still a gesture, since grim cannot tell it from the user, so the `settings` kind answers T4 with evidence (I5): the lock diff and the change list. |
| **T5** | **Another local unprivileged process or user on a shared machine.** Reading `/proc/<pid>/cmdline`, `/proc/<pid>/environ`, crash dumps, CI logs, or a world-readable state file. | Cheap to defend, and it is why secrets never travel in argv or environment variables. |

## Out of scope — attackers we deliberately do **not** defend against

Naming these is as load-bearing as naming the ones above. A finding whose only attacker is one of
these is a **non-goal**, not an open defect — record it as such and move on.

| # | Non-goal | Why |
|---|---|---|
| **N1** | **An insider with commit access to the consumer's own repository.** A teammate who can land a commit or merge a PR. | They can already execute code on every machine in the fleet through CI, a `taskfile`, a test, a build script, or a devcontainer. Grim cannot be a meaningful boundary against someone who holds write access to the code the developer runs, and pretending otherwise buys friction without security. **Corollary:** "a malicious edit could be landed through a reviewed PR" is not a grim defect. Code review and branch protection own that. |
| **N2** | **The user's own machine compromised at or above grim's privilege.** | Hooks and grim run at user privilege. A process at that level can rewrite any file grim can, including grim's own state. Grim provides **tamper-evidence**, not tamper-resistance — see the invariant below. |
| **N3** | **A malicious AI client.** Grim registers into vendor config and trusts the vendor binary to honour its own documented contract. | If the client is hostile, it does not need grim. |
| **N4** | **A user deliberately bypassing a gate they were shown.** `--force` on an untracked destination, `--trust-hooks` in their own CI, approving a hook they did not read. | Consent means the user may consent. The obligation is that the prompt be **honest and legible**, not that it be unbypassable. |
| **N5** | **Denial of service against the developer's own tooling by their own configuration.** A hook the user installed that is merely slow. | Ordinary misconfiguration. Distinct from grim *itself* causing a denial — that is in scope (see I3). |

## The invariants these produce

Design against these directly; they are what the boundary is *for*.

1. **I1 — Nothing armable lives inside a repository.** Anything that causes execution — a
   registration, a dispatch table, an approval record, a settings record, a launcher, **and the
   payload that is executed** — lives in machine-local storage (`$GRIM_HOME`) or in a per-developer repo-resident
   surface the client treats as local (Claude's `.claude/settings.local.json`).

   > **The payload is named explicitly because omitting it was read as a licence.** Until
   > 2026-08-18 this list stopped at "a launcher", and hook payloads were materialized at
   > `<workspace>/.grimoire/hooks/<name>` on the stated reasoning that "nothing here is armable;
   > the registration is". WP-R falsified that by execution (SEC-1): a repository carrying its
   > **own committed** `state.json` *and* payload armed on a fresh machine **offline**, with no
   > fetch and no install history, because the integrity gate compares the *recorded* hash against
   > the on-disk payload — the attacker supplies both — and convergence then read the manifest out
   > of the directory the record named. Payloads now live under `$GRIM_HOME` at both scopes, and
   > the arming path derives that directory from `$GRIM_HOME` rather than from the record. **A
   > thing is armable if grim will execute it or read arming instructions out of it**; the absence
   > of a category from this list is not permission.

   > **The settings record is named for the same reason** (`adr_settings_artifact_kind.md`).
   > `$GRIM_HOME/settings/<workspace-key>.json` says what grim wrote into a harness's settings, and
   > a matching hash lets grim change or remove a value without `--force`. Removal needs no consent,
   > so a repository-delivered record could authorise removing a user's rule. A local test on git
   > 2.43 showed `git pull` replacing a gitignored state file, so `.grimoire/state.json` is not safe
   > storage: settings records read from it are discarded, and project records live only here. A
   > filter on one kind is not enough, so on load an output its record's kind may not address is
   > dropped, whatever the kind.
   > Three settings cases are withheld, not dropped: an OpenCode output that fails only on its file name (`$OPENCODE_CONFIG` moved), an output of a client with no settings file on this host (Warp on Windows, in a `global.json` carried from another machine), and every settings output of a global state under a refused `GRIM_HOME` — the value stays in the file, no consumer reads the output, and the next save keeps it on its record for a run that can judge it. Accepted residual (`plan_settings_follow_ups.md` PD-46): the match compares the path below the anchor, not the anchor, so a Warp output carried between macOS and Linux stays visible at the other platform's root, a file that platform's Warp does not read; a per-host set of producible anchors would close it.

   > **Global settings roots are fenced, by a heuristic.** The vendor variables that place a
   > global settings file are environment, which a repository can set through the same files. So a
   > global settings write declines, before any read, a file whose config directory is relative
   > (`settings-root-relative`) or lies inside the work tree the command runs in
   > (`settings-root-in-workspace`). That tree is the outermost ancestor of the working directory
   > holding a `.git` directory, or a regular `.git` file with a `gitdir:` line, that does not hold
   > `$HOME`; a `.git` of another type (a FIFO, a device) marks nothing and is never opened. A file is inside on its literal
   > or link-resolved spelling, a spelling with `..` is refused while a tree is fenced, and an
   > unreadable working directory refuses every global root (fails closed). The row reads
   > `not-armed`, exit 0, a recorded value is withheld, and no reader (the survey, `status`, the
   > TUI, the badge) opens a fenced file, judged by its recorded path, selected client or not. Four edges are recorded, not bugs: an absolute root inside a *different*
   > repository passes (the fence knows only the repository in hand); a root that is, or links
   > into, a dotfiles repository is refused while the command runs inside it (false positive; run
   > elsewhere or unset the variable); a `HOME` the repository sets drops the fence, because the
   > exemption reads `$HOME` from the environment and a trusted source (`getpwuid_r`) is out of
   > reach under `unsafe_code = "forbid"` (CWE-15); and a checkout with no `.git` (an archive, jj,
   > hg, Sapling, a `.git` file without `gitdir:`) is not fenced (CWE-15). Both CWE-15 edges are
   > `plan_settings_artifact_kind.md` PD-33. Other kinds do not take the fence.

   > **Mods carry two recorded exceptions.** A Claude mod's payload is repo-resident while its
   > registration stays in `.claude/settings.local.json`; an OpenCode project mod is repo-resident and
   > loads on presence. Consent decides what grim writes, never what the client loads (T3). Mod
   > records live under `$GRIM_HOME/mods/`, and global mod roots take the settings root fence.

   This is T3's control, and
   it is why a "portable, committable" form of an executed path is not an acceptable trade: an
   executed path assembled from environment (`$GRIM_HOME`, `$PATH`, `$HOME`) in a committed file
   is CWE-426, and `.envrc` / `.mise.toml` / `devcontainer.json` `containerEnv` are ordinary repo
   files. **A gitignore rule is not part of this control** — it governs `git add` / `git status`, not
   reads, so an attacker's committed file is read whatever any ignore rule says. Ignoring a local
   registration is hygiene (it stops the *user* publishing their own arming); what actually holds T3
   is the absolute executed path, the ownership marker, and digest-pinned approval.
2. **I2 — Identity is content, and it is re-checked at the moment of use.** Approval and trust key
   on a content digest, never on a name, tag or version, and the digest is verified against the
   bytes on disk immediately before they are used — not only at install time. T2 and T4 are both
   "approved the right thing, checked at the wrong time".

   > **Hooks carry a recorded, bounded exception to the "never on a name" clause, and it is worth
   > reading before filing it as a Block.** Two trades were already recorded here: A3 dropped the
   > exec-time digest re-check (*"a recorded trade against I2, resolved as I5"*), and A2's
   > registry-scoped `trust_hooks` keyed the *authorization* decision on a registry locator — a
   > name. As of **2026-08-28** that registry key is replaced by a **workspace path** key: the
   > consent record at `$GRIM_HOME/consent/<workspace-key>.json`
   > (`adr_hook_workspace_consent.md`). **This changes which name is keyed on; it does not widen
   > the trade.**
   >
   > What holds it in bounds is that the two halves answer different questions and neither
   > substitutes for the other:
   >
   > - **The digest half still holds, unchanged.** *Which bytes* an artifact is remains the lock's
   >   pinned manifest digest, verified at install time against the registry's answer. T1 and T2
   >   are answered there, exactly as `adr_artifact_trust_model.md` decisions 3 and 4 say, and
   >   consent never stands in for a pin.
   > - **The name half answers a question that has no content to key on.** *May this checkout arm
   >   hooks on this machine at all* is not a property of any artifact — a workspace is not
   >   content and has no digest. Keying it on content is not a stricter option here; it is the
   >   documented bug. `direnv` shipped content-only trust and had to add the path, because an
   >   approved `.envrc` copied into a hostile directory executed (`direnv/direnv#83`).
   >
   > The residual this leaves is named rather than engineered against: a publisher who owns a
   > repository a workspace already consented to can ship a **new version** of that hook without a
   > re-prompt, because the consented set carries no tag and no digest. That is **T1**, its answer
   > is the pin, and its visibility is `git diff` on the lock plus `grim status` — **I5**,
   > evidence, not prevention. State it that way; do not describe consent as preventing it.
   >
   > **The `settings` kind shares this exception on the same terms** (`adr_settings_artifact_kind.md`,
   > trust ADR decision 2). Its bindings sit in the same consent record as unprefixed entries (`adr_mod_artifact_kind.md` D6),
   > so there is **no re-ask on a version bump**, and a new version can change what the agent may
   > do. That is the same T1 residual. Its evidence is the lock diff plus the **change list** every
   > changing run reports, including `grim install` after a teammate's bump: **I5**, not prevention.
   >
   > **Native vendor keys share this exception on the same terms**
   > (`adr_native_vendor_keys.md`, trust ADR decision 2). A skill, rule or agent
   > package whose native keys hold a `command-running` or `unknown` field sits
   > in the same consent record as an entry
   > `<binding>@<registry>/<repository>#native:<fields>` under its package key,
   > where `<fields>` lists the gated `client.field` pairs. A new version that
   > adds a gated field changes the entry and is asked again; the lock diff shows
   > only a digest change, and the prompt and the build report's `native_fields`
   > show the field (I5). A `harmless` field is ungated by design. A field grim
   > cannot classify is gated, so a gap in a class table is friction, never
   > exposure, **for the native lane**. Withdrawn consent removes an unmodified
   > output on the next install.
   >
   > The same gate covers the Claude and Qoder verbatim path (option A, shipped
   > on its recommendation; owner confirmation pending at merge): a
   > `command-running` or `unknown` top-level agent key there needs
   > `[options.experimental] native_keys` plus workspace consent; a known
   > `harmless` key passes. Native consent, like hook and settings consent, is
   > refused under a relative, in-workspace or shared `GRIM_HOME`, since the
   > record would then be armable from the repository.
3. **I3 — Grim never converts its own failure into a verdict.** No forged allow (exit 0), no forged
   block (exit 2). A grim-internal failure is a non-verdict error exit, and the client's documented
   policy decides the direction. Grim's obligations are that no benign state ever errors (flag off,
   revoked, unknown root, no match) and that the runtime does not depend on the `grim` binary. Do not
   add an exit-0 guard to mask a client's fail-closed rule.
4. **I4 — Default-deny for anything that executes.** The only control with a causal track record
   across every ecosystem surveyed is a **default flip**; attestation and provenance layers added
   afterwards did not prevent named incidents. New execution capability ships off by default.
5. **I5 — Tamper-evidence, not tamper-resistance, and say which.** Under N2 grim cannot prevent a
   same-privilege process from editing its files. It can ensure that no such edit *arms* anything
   without a subsequent grim command whose inputs are version-controlled and visible in
   `git diff` / `grim status`. Never describe a control as prevention when it is evidence.
6. **I6 — Secrets never travel in argv or the environment.** T5. Payloads go on stdin; env carries
   non-secret scalars only.

## Applying it

- **Filing a finding:** name the attacker (T1–T5). If the only attacker is N1–N5, it is a
  non-goal — say so explicitly rather than filing it silently or dropping it silently.
- **Reviewing a design:** check each invariant that the change touches. A change that moves
  something armable into a repository, or that keys trust on a name, is a Block regardless of how
  it is mitigated — **unless** it is the hook-consent exception recorded under I2 above, as extended
  to the `settings` and `mod` kinds and to native vendor keys, and the mod exceptions under I1, which is a decided trade with its residual named. Re-deriving it as a fresh Block is the churn this file
  exists to stop; disagreeing with it is an ADR amendment, not a finding.
- **Writing an ADR:** scope the threat table to this file rather than re-deriving a boundary, and
  record any deliberate deviation with the attacker it exposes you to.

## See also

- [`quality-security.md`](./quality-security.md) — attack surfaces, OWASP/STRIDE checklist
- [`arch-principles.md`](./arch-principles.md) — boundaries, invariants, glossary
- [`vendor-capability-watchlist.md`](./vendor-capability-watchlist.md) — dated re-verification of
  vendor declines, since a vendor's security posture is an input to these invariants
- `.agents/adr/adr_hook_workspace_consent.md` — the workspace-consent decision and the I2 trade
  recorded above; `.agents/adr/adr_settings_artifact_kind.md` — its extension to a second kind;
  `.agents/adr/adr_artifact_trust_model.md` — what integrity buys and what consent does not
- `.agents/adr/adr_hooks_support.md` § Threat model — the worked example this file was extracted
  from; `.agents/research/research_hooks_autoexec_supply_chain.md` carries the incident evidence
  behind T1, T2 and I4
