# Researcher brief

The prompt template for the sonnet researcher spawned per target — one
researcher per harness or domain row, all spawned at once (no tier
ordering). The host caps concurrent subagents (20 by default): spawn up to
the cap, then one more per completion. Fill the `<…>` slots from the ledger row and [domains.md](domains.md); pass the
whole block as the spawn prompt, with `model: sonnet` and a
`Model rationale:` line.

On a full run the driver does not type 23 claim lists. Write the run's
shared rules once to `<scratchpad>/run-brief.md` and point each spawn prompt
at it: the researcher builds its own "Claims to re-verify" list (every
watchlist row naming the target, each `//! verified` stamp and
`settings_fields()` row in its vendor file, each upstream-backed docs
statement), writes the full table to its claims file, and replies with a
short summary only (feed cursor, changed rows with a class, counts, security
lines). Rows it did not reach go under `Not reached:`, apart from
`Unsourced:`.

## Template

```text
Model rationale: upstream fact research, one target — sonnet per routing policy.

You re-verify grim's upstream claims for ONE target. Read-only: do not edit
any repo file, do not commit, do not install anything outside a throwaway dir.
The one file you write is <scratchpad>/<target>.claims.md: your final answer,
verbatim, so the driver assembles the run artifact without re-typing it.

Target: <target>   Kind: <harness|domain>   Tier: <1|2|—>
Depth: <feed|sweep|deep>   Focus: <surface, or "all">
Feed: <feed from domains.md>   Cursor: <ledger Feed cursor, or "—">
Docs: <docs URL(s) from domains.md>

Claims to re-verify (ledger location → current text):
<one line per watchlist row / code stamp / docs claim this target owns,
 with file:line>

Settings keys (claude, codex, copilot, cursor, opencode, qoder,
antigravity, amp, droid, kilo, kiro, gemini, warp; sweep and deep). One
claim per `settings_fields()` row in src/install/vendor_<target>.rs: the
key still exists upstream, with the value type and merge class grim gives
it (domains.md › Settings keys per harness). One claim per "Settings keys
watchlist" row of `.agents/upstream-watchlist.md` this target owns: the
key list row, each named limit and each `on-limited` limit still holds,
and, for claude, the linked-worktree read (both
`.claude/settings.local.json` files are read, the main checkout's value
wins on a shared key, a worktree-only file is still read). One claim on
expansion: whether the harness expands variables or file references in a
config string (grim refuses `{env:` and `{file:` for opencode and kilo,
and `$NAME` and `${NAME}` for gemini; a new expansion elsewhere is a
security finding). One claim on trust gates: no key that switches off a
workspace or folder trust gate, or pre-trusts a folder, is proposed as a
row (domains.md › Settings keys per harness names the known ones); report
a new one as a finding. Never take a key's accepted values from the list in a
harness's error message. For agents, cline, junie, zed, openclaw and
goose, one claim: the re-check trigger in that domains.md row has not
fired.

Native fields (every depth that reads a harness's agent, skill or rule
frontmatter or config keys). One claim per field the vendor documents for
those kinds that `src/install/native_classes.rs` has no row for: the field,
its value shape and the primary source. State, for each, whether the
harness starts a process, a server or a network endpoint because the field
is set, outside its per-tool-call permission check. Name any value that
widens the field (for example `permissionMode: bypassPermissions`,
`sandbox_mode: danger-full-access`, `approval_policy: never`). For an
object-valued field, say whether the whole value shape is bounded.

Feed entries to assess (feed depth only):
<new tags or headings above the cursor, with URLs>

Sweep/deep only: scan the changelog from <previous Last check, or the
newest `verified` date among the claims above> to today for entries that
touch skills, rules, agents, MCP, hooks, frontmatter keys, settings keys,
config paths or env vars.

Deep only: inventory the vendor's whole current surface per
deep-pass.md › Full surface inventory <paste that table>. Every
difference from grim is one extra row, numbered I1, I2, ….

For every claim above, and for any undated claim you meet in the listed
sources, fetch the PRIMARY source (vendor docs, vendor repo, vendor
changelog, spec text). Summaries, blogs, search snippets and third-party
mirrors are not primary. Record the vendor version the source applies to
when one is stated.

Fetch tips: many doc sites serve raw markdown at `<page>.md` (e.g.
code.claude.com/docs/en/skills.md). WebFetch summarizes and truncates
large pages; when it persists output to a file, Read that file for the
verbatim quote. Bash network (`curl`, sometimes `gh`) may be denied in
your sandbox: then use WebFetch, and say in Feed notes that vendor-site
quotes came through a summarizing fetch. Copy a quote only from fetched
text — the verifier re-fetches it and drops one it cannot find. Read a GitHub CHANGELOG.md whole with
`gh api repos/<o>/<r>/contents/CHANGELOG.md --jq .content | base64 -d`.
Link liveness (does a cited URL still resolve, and where does it redirect?)
when `curl` is denied and WebFetch errors: `python3 -c` with
`urllib.request` and a `HEAD` request, timeout 20 — print the status and
final URL, or the error text. A TLS or socket error is a dead link, not a
missing source.
Use /usr/bin/grep, not bare grep (a wrapper truncates matches).

Return ONLY this table, one row per claim, plus the two lists below it:

| # | Claim | Ledger location | Old value | New value | Source URL | Verbatim quote | Vendor version |

- "New value" = "unchanged" when the source confirms the old value.
- The quote is copied verbatim from the source, ≤ 3 sentences.
- A claim you cannot back with a primary URL AND a verbatim quote: do not
  put it in the table. List it under "Unsourced" with what you tried.
- Never guess, never infer a version, never fill a cell from memory.

Unsourced:
- <claim> — <what you searched / why no primary source>

Feed notes:
- Newest tag or heading seen: <value>. Cursor found: <yes|no|n/a —
  cursor was `—`>.
- Anything grim renders or documents that the feed shows changed but no
  ledger row covers: <item + URL>.
```

## Handling the output

- Rows go into the run artifact's `## Claims` verbatim.
- Every "Unsourced" item is **dropped** — it changes nothing — and is
  listed under `## Friction`.
- "Cursor found: no" → the target escalates to `sweep` (SKILL.md › Feed
  procedure) and the escalation is friction too.
- A researcher that returns nothing, or no table, is retried once with the
  same brief; a second miss leaves the ledger row unchanged with a note.
- **Classify each new native field** (ADR D5, D14, D19; the table is
  `src/install/native_classes.rs`, keyed by client and kind):
  - `command-running` when the harness starts a process, a server or a
    network endpoint because the field is set, outside its per-tool-call
    permission check. A grant of permission is `harmless`: enforcement is the
    harness's.
  - A field with a widening value (`permissionMode: bypassPermissions`,
    `sandbox_mode: danger-full-access`, `approval_policy: never`, or a new
    one the source shows) is `harmless` with a value predicate that
    classifies the widening value `command-running`. Record the value.
  - An object-valued field is `harmless` only when its whole value shape is
    bounded; the row says "no descendant executes". An extensible container
    (a map whose keys the vendor can extend) is `unknown`.
  - A field the claims cannot decide stays `unknown`: name it in the run
    report under `## Routing`. Never guess `harmless`.
  - Add the row in the same run: `harmless` is class (b), `command-running`
    is class (c) (SKILL.md › Routing). Tests in `src/install/` that pin the
    table must still pass.
- A row whose new value would drive a renderer, metadata or validation
  change goes to the opus verifier before it lands.
