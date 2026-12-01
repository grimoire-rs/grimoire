# Research: Hook handler forms and entry ownership (Claude Code, Copilot CLI, Qoder CLI)

## Metadata

**Date:** 2026-11-30
**Domain:** cli, packaging
**Triggered by:** two open decisions on the hook dispatcher registration: (A) exec form for Claude Code and Qoder, (B) how to find our own entry again when an unknown ownership member is dropped.
**Expires:** 2027-05-30 (client hook surfaces move monthly; re-verify with `/upstream-refresh`)

Local grounding read: `.claude/rules/vendor-capability-watchlist.md`, `.agents/upstream-watchlist.md` rows 247-264, `.agents/adr/adr_hook_native_dispatcher.md` (C-N13, PD-9).

## Direct Answer

**A. Exec form.** Both Claude Code and Qoder now document an exec form. The Copilot objection is real but narrow. Verdict: **keep shell form in any file Copilot reads; switch only where Copilot cannot see the row, and only behind a client-version floor.** The saving is one `sh` per call. It does not justify a fail-closed risk on Copilot.

**B. Ownership.** **Confirmed.** Claude Code strips unknown keys inside hook groups and hook items on any `settings.json` write. Do not use an unknown member. Own the entry by its command (launcher path plus token) and keep a sidecar record as the audit trail.

## Findings per question

### 1. Claude Code handler schema

- An exec form exists. `args` is an array of strings. `command` stays a string. Docs, "Command hook fields": `args` — "Argument list. When present, `command` is resolved as an executable and spawned directly with `args` as the argument vector, with no shell involved." [hooks reference](https://code.claude.com/docs/en/hooks)
- Docs, "Exec form and shell form": "A command hook runs as exec form when `args` is set, and shell form when `args` is omitted." Shell form passes `command` to "`sh -c` on macOS and Linux, Git Bash on Windows, or PowerShell when Git Bash isn't installed." Same page.
- `shell` member: "Accepts `"bash"` or `"powershell"`. Defaults to `"bash"`, or to `"powershell"` on Windows when Git Bash isn't installed. ... Ignored when `args` is set." Same page.
- Introduced in **v2.1.139** (May 2026). The changelog line, as quoted in the issue: "Added hook `args: string[]` field (exec form) that spawns the command directly without a shell, so path placeholders never need quoting". [anthropics/claude-code#58119](https://github.com/anthropics/claude-code/issues/58119). The reference page itself states no version for `args`. I could not read the official changelog entry directly (page truncated).
- Gap: the same-version `/doctor` schema validator once rejected exec rows ([mirror of #58441](https://claudeissues.com/issue/58441-bug-doctor-schema-validator-rejects-exec-form-args-hooks-added-in-2-1-139), closed). A report of `args` being dropped on 2.1.229, Windows, exists ([#88563](https://github.com/anthropics/claude-code/issues/88563), closed stale, no Anthropic reply). It contradicts the docs and a conhost wrapper may explain it. Treat as unresolved; probe locally before switching.

### 2. Claude Code deduplication

- Docs: "If you define the same handler in more than one settings file, it runs once. A plugin's or skill's copy of the same handler stays separate." [hooks reference](https://code.claude.com/docs/en/hooks)
- The page does not define "same". It speaks of settings files only. Identical commands in several entries of one file: not documented. Do not rely on it. Matching hooks "run in parallel" (same page).

### 3. Unknown keys dropped on write

- Documented only as a bug, not as a contract. [anthropics/claude-code#88113](https://github.com/anthropics/claude-code/issues/88113): "Any write to `settings.json` deletes unknown keys inside hook group objects and hook item objects. Unknown keys at the root are kept." Reported on 2.1.227 (Aug 2026), confirmed on 2.1.311 (Nov 2026). Open, no Anthropic reply, only bot activity. Triggers seen: `claude plugin marketplace add`, `claude plugin install`.
- The issue records that other tools hit the same loss and **switched to matching hooks by command string** (it names gstack and one other hook manager). Same source.
- Related, same family: top-level keys stripped on permission grant ([#66279 mirror](https://claudeissues.com/issue/66279-project-scope-permission-grant-strips-unknown-top-level-keys-from-claude-setting)); a running session rewriting `hooks` from memory ([#44631 mirror](https://claudeissues.com/issue/44631-hooks-config-in-settings-json-silently-stripped-by-active-sessions)). Mirror pages; the `claudeissues.com` host was unreachable when I tried to open them, so these two rest on search snippets.
- No statement on forward-compatible or passthrough keys. The published schema sets `additionalProperties: false` on hook definitions (comment in #88113). Plugin `hooks.json` files warn and ignore unknown keys instead (comment in #88113). Our local repro on 2.1.332 matches.

### 4. GitHub Copilot CLI

- Native format: JSON files in `.github/hooks/*.json` (repo), `~/.copilot/hooks/` (user), the `hooks` field of `.github/copilot/settings*.json` and `~/.copilot/settings.json`, policy dir, plugin `hooks.json`. Members: `bash`, `powershell`, `command` ("Copied to both `bash` and `powershell` when those fields are absent"), `exec` ("Runs the executable directly without a shell"), `args` ("Arguments passed directly to `exec`"), `cwd`, `env`, `timeoutSec` (default 30). "Do not combine `exec` with `bash`, `powershell`, or `command`." [hooks reference](https://docs.github.com/en/copilot/reference/hooks-reference)
- Claude files: "Cross-tool `.claude/settings.json` and `.claude/settings.local.json` files in the repository are also read." Same page. The doc lists repository files only. A user-level `~/.claude/settings.json` is not listed. Verify before assuming it is unread.
- Mapping of a Claude `command` + `args` row: **not documented.** The page defines `args` only as the argument list of `exec`. So a `command` row is a shell string, and a stray `args` has no stated meaning.
- Evidence of dropping: a third-party spike on Copilot CLI 1.0.109 (2026-11-11) reports "Copilot loads `hooks/hooks.json` but ignores `args`. The bare `command` ran." [mnsami/hermy#33](https://github.com/mnsami/hermy/issues/33). That was a plugin `hooks.json` in Claude shape, not `settings.json`. The same thread measured Copilot-native `exec` + `args` working on 1.0.114/1.0.115. Our own WP-0 probe agrees (watchlist row 249: "argc 0"). No Copilot changelog entry or issue about it found, so **not fixed, not filed**.
- Separate Copilot bug on Claude rows: on Windows the `command` goes to PowerShell. [github/copilot-cli#4001](https://github.com/github/copilot-cli/issues/4001), open, 1.0.67 to 1.0.103.
- Strictness: "Hooks defined inline in `settings.json` remain strict: any item-level validation error rejects the whole `hooks` field." Same hooks reference. Our own `.github/hooks` style files drop only the bad item.
- VS Code Copilot agent: the page mentions a "VS Code compatible format" for event payloads (snake_case) only. It does not say VS Code reads Claude settings files. **Not found.**

### 5. Qoder CLI

- Hooks live in `~/.qoder/settings.json`, `.qoder/settings.json`, `.qoder/settings.local.json`; merged. [hooks](https://docs.qoder.com/cli/hooks)
- Command handler fields: `command`, `timeout` (default 600), `shell`, `env`, `args`, plus `if`, `async`, `asyncRewake`, `once`, `statusMessage`. `args`: "Optional argv array. When set, the hook runs in exec form (no shell)." "The `shell` field is ignored when `args` is set." Same page. No version stated for exec form.
- Dedup: not documented. Rewrite behaviour of `settings.json`: not documented.
- Our own earlier probe (qodercli 1.1.64, `.agents/upstream-watchlist.md` row 258) found a passthrough schema that tolerates unknown keys. That is a source-reading result from 2026-09-28, not a write test. The installed CLI is now 1.1.102. Re-test the write path if a marker is kept.

### 6. How others find their entry again

- By command string: ast-bro matches a command prefix ("ast-bro hook") with a legacy prefix for old names ([ast-bro source](https://docs.rs/crate/ast-bro/2.4.3/source/src/installers/json_hook.rs)); agent-hooks-bridge treats an entry whose command equals or starts with its script path as managed ([docs](https://pivanov.github.io/agent-hooks-bridge/install/cli.html)); gstack per #88113.
- By sidecar record: the claude-hooks crate keeps a separate registry file and removes only what it lists ([source](https://docs.rs/crate/claude-hooks/0.1.2/source/src/lib.rs)).
- By marker key: pixtuoid and openlatch-client. This is the shape #88113 breaks ([pixtuoid](https://docs.rs/crate/pixtuoid/0.4.1/source/src/install/merge.rs), [openlatch](https://docs.rs/crate/openlatch-client/0.0.0/source/src/hooks/jsonc.rs)).
- These search-snippet sources were not read in full.

## Recommendation

1. **Decision B first: drop the marker member as the ownership key.** An entry is ours when its `command` equals the launcher path (exec form) or begins with the launcher path (shell form), and the next word is the client name. The `<token>` already in the command is the proof of our write. This survives every rewrite Claude does, in both forms. Keep the marker key only as a hint, never as the test. Optionally add a sidecar record under `$GRIM_HOME/hooks/` for uninstall and drift reports. Match legacy rows by the same rule so an upgrade adopts them.
2. **Decision A: keep shell form for Claude project files and every file Copilot reads.** A Claude row read by Copilot with `args` dropped runs the launcher with no arguments. Copilot fails closed on `preToolUse` (watchlist row 249). That is a tool-blocking outage, traded for roughly one `sh` of latency.
3. **Where Copilot cannot read the row** (user-level Claude settings if the docs listing is complete; Qoder always): exec form is allowed, but only behind a version floor. Claude `>= 2.1.139`. Qoder: floor unknown, find it from its changelog first. Below the floor `args` is an unknown key and the bare launcher would run. Without a cheap client-version check, stay on shell form everywhere and revisit after the next latency measurement.
4. If exec form ships, the ownership test above must match both shapes, because `command` changes meaning between them.
5. Probe before shipping: (a) Copilot 1.0.115+ against a `.claude/settings.local.json` row with `command` + `args`; (b) the 2.1.332 write path with an exec row, to confirm `args` survives a plugin install; (c) whether Copilot reads `~/.claude/settings.json`.

## Not found / unverified

- Official Claude Code changelog text for 2.1.139 (read via the issue quote only).
- Whether Claude runs two entries with identical commands in one file once or twice.
- Whether Copilot reads user-level `~/.claude/settings.json`; whether VS Code Copilot reads Claude-format hook files.
- A Copilot changelog entry or issue on dropped `args` for Claude-format rows. Only the third-party spike and our WP-0 probe.
- The Qoder version that added `args`; whether qodercli rewrites `settings.json` and strips unknown keys.
- Age flag: every source above is under 7 months old, except Qoder's 1.1.64 probe (2 months).

## Sources

| Source | Type | Date | Relevance |
|--------|------|------|-----------|
| https://code.claude.com/docs/en/hooks | Docs | live 2026-11-30 | Exec/shell form, `shell`, dedup sentence |
| https://github.com/anthropics/claude-code/issues/58119 | Issue | 2026-05 | `args` added in v2.1.139 |
| https://github.com/anthropics/claude-code/issues/88113 | Issue | 2026-08 to 2026-11 | Unknown keys stripped in hook groups and items; workaround by command string |
| https://github.com/anthropics/claude-code/issues/88563 | Issue | 2026-08, closed stale | `args` dropped report on 2.1.229 (conflicts with docs) |
| https://docs.github.com/en/copilot/reference/hooks-reference | Docs | live 2026-11-30 | Copilot formats, `exec`/`args`, Claude files read |
| https://github.com/mnsami/hermy/issues/33 | Issue | 2026-11 | Copilot 1.0.109 ignores `args` in Claude-shape row; native exec works 1.0.114+ |
| https://github.com/github/copilot-cli/issues/4001 | Issue | 2026-07 | Claude rows run via PowerShell on Windows |
| https://docs.qoder.com/cli/hooks | Docs | live 2026-11-30 | Qoder handler fields, exec form |
| https://docs.rs/crate/ast-bro/2.4.3/source/src/installers/json_hook.rs | Source | 2026 | Ownership by command prefix |
| https://docs.rs/crate/claude-hooks/0.1.2/source/src/lib.rs | Source | 2026 | Ownership by sidecar registry |
| https://pivanov.github.io/agent-hooks-bridge/install/cli.html | Docs | 2026 | Ownership by script path |

## Probe results, 2026-11-30 (host: x86_64 Linux)

### E-1 — Claude Code 2.1.332 runs an exec-form row: GREEN

Method: scratch `settings.json` passed with `claude -p … --settings <file> --allowedTools Bash --model haiku`, run from an empty scratch directory. Three rows (`SessionStart`, `UserPromptSubmit`, `PreToolUse` matcher `Bash`), each `{"type":"command","command":"<scratch>/probe.sh","args":["claude","<Event>","0123456789abcdef0123456789abcdef"],"timeout":5}`. `probe.sh` appends `argc` and `argv` to a log.

Log:

```
argc=3 argv=[claude SessionStart 0123456789abcdef0123456789abcdef]
argc=3 argv=[claude UserPromptSubmit 0123456789abcdef0123456789abcdef]
argc=3 argv=[claude PreToolUse 0123456789abcdef0123456789abcdef]
```

### E-2 — Copilot CLI 1.0.117 and Claude-format rows: GREEN for Claude global scope

Method: `@github/copilot` 1.0.117 installed with npm into a scratch prefix. One session, `copilot -p … --allow-all-tools`, `COPILOT_ALLOW_ALL=true`, `HOME=<scratch home>`, login through `GH_TOKEN`. The scratch home held `.claude/settings.json`; the working directory (a fresh `git init`) held `.claude/settings.local.json`. Each file carried, per event (`SessionStart`, `UserPromptSubmit`, `PreToolUse` matcher `Bash`), one shell-form row (`"command": "<probe> <source>-shell <Event> <token>"`) and one exec-form row (`"command": "<probe>", "args": ["<source>-exec", "<Event>", "<token>"]`), with source `global` or `project-local`.

Log (complete):

```
argc=3 argv=[project-local-shell SessionStart 0123456789abcdef0123456789abcdef]
argc=0 argv=[]
argc=3 argv=[project-local-shell UserPromptSubmit 0123456789abcdef0123456789abcdef]
argc=0 argv=[]
argc=3 argv=[project-local-shell PreToolUse 0123456789abcdef0123456789abcdef]
argc=0 argv=[]
```

Findings:

- No `global-*` row fired, shell or exec: Copilot CLI 1.0.117 does not read the user-level `~/.claude/settings.json`. The scratch `HOME` was honoured (Copilot created `<scratch home>/.copilot/` with `config.json`, `session-state`, logs).
- The project `.claude/settings.local.json` is still read, on all three events.
- `args` on a Claude-format row is still dropped: the exec row ran with `argc=0`. Same as CLI 1.0.91 (earlier probe) and 1.0.109 (third-party report).

### E-3 — qodercli exec-form row: NOT RUN

`qodercli status` reports "Not logged in" on this host. Counts as not green.

### Outcome (plan § Probes outcome rule)

- Claude, global scope: E-1 and E-2 green → exec form.
- Claude, project scope: stays shell form (Copilot reads the file and drops `args`).
- Qoder: stays shell form.
- Not covered: VS Code Copilot; Windows; a Claude Code older than 2.1.139 (does not know `args`).
