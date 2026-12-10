---
title: Hooks reference
description: The gates a hook clears before it arms, workspace consent, the handler contract, and each client's limits. Experimental pre-1.0.
---
<!-- doc_type: reference -->

**Experimental pre-1.0**. See [Stability][stability-unstable].

A hook is a program a client runs before or after an agent's tool call. A
`hook.toml` published once is translated into each client's own hook format,
matcher syntax and JSON response. This page lists the gates a hook clears
before it arms, the contract its handler follows, and the limits of each
client.

Hooks are workflow automation, not a policy control. A gatekeeper handler that
fails or times out is withheld, and the client's own policy then decides. A
removed or revoked hook is disarmed only at the next `grim install`. For
enforcement, use your client's managed settings.

[Control agent commands with hooks][guide] installs and writes one step by
step. [Artifact formats][artifacts-hooks] lists every manifest field. [When a
hook does not arm][troubleshooting] maps each warning to its fix.

## Arming gates {#why-gated}

A skill or a rule is text an agent reads. A hook executes, on every matching
tool call, on every client that armed it, with no confirmation step per call.
Grim's default for anything that executes is therefore to decline.

A declared hook arms only when all three gates pass:

| Gate | Passes when | `cause` when it holds the hook |
|---|---|---|
| Feature flag | `[options.experimental] hooks = true` in the scope's `grimoire.toml`. Off by default, with no environment variable to set it. | `feature-flag-off` |
| Workspace consent | This checkout has a consent record covering what it declares. See [Workspace consent][consent]. | `workspace-not-consented`, `consent-drifted` |
| Client capability | The client has a hook surface, accepts the hook's shape, and holds no file grim refuses to overwrite. | one per client, for example `surface-user-owned` |

A gate that holds a hook back declines to arm it at exit 0. Declaring a hook
the feature cannot run yet is never an error. `grim hook list` and
`grim status` report the gate as a `cause` token, listed in [Hook
arming][json-hook-arming].

Hooks arm for every hook-capable client on Linux and macOS. On Windows they
arm for Claude Code only. Windows also needs `GRIM_HOME` to be a local path
under `%USERPROFILE%` or `%LOCALAPPDATA%`. Any other home reports
`grim-home-shared`, and only on Windows.

Every other client, including Codex and Copilot, does not arm on Windows yet.
Grim arms a client there only after its own hook launch has been observed
working. Once the feature flag is on and the workspace has consented,
`grim hook list` reports the cause as `platform-unsupported`. Until then it
reports the gate that holds the hook back.

## Workspace consent {#consent}

A repository's `grimoire.toml` is written by whoever committed it, so a
declaration alone never arms a hook. Consent is a separate, machine-local
record that a clone never carries.

The same record also gates the experimental [settings][settings-consent] and
[mod][mods] kinds. Every entry has the form `<binding>@<registry>/<repository>`
with no kind prefix. The kinds are [unstable][stability-unstable] until 1.0.

It gates one more thing, which is not a kind. A skill, rule or agent whose
[native fields](./vendor-metadata.md#native-gate) run commands, or that grim has
not classified, needs the record too, together with
`[options.experimental] native_keys`. So does a top-level key of a Claude Code or
Qoder agent that [runs commands](./agents.md#verbatim-keys). Such a package adds
one entry, `<binding>@<registry>/<repository>#native:<client.field,...>`.
A version that adds a gated field changes the entry, and grim asks again.

A field that is harmless needs neither the flag nor the record. Withdrawing the record removes the unmodified file written for that client on
the next install.

Exactly three actions write a consent record:

- `grim consent allow`, run in the workspace. It records every hook and settings
  package the workspace declares, whatever the feature flags say.
  It also records each skill, rule and agent in the lock whose native fields are
  gated, read from the local store, and names any package the store lacks.
- `grim add`, because typing the reference is the declaration gesture. It
  records ahead of its install, so a failed install keeps its consent along with
  its declaration. It covers only
  [the hooks and settings packages that add brings][cmd-add], and, with
  `native_keys` on, the packages whose native fields are gated. An
  [Install in `grim tui`][cmd-tui] that declares a row counts as the same
  action for a hook.
- An accepted interactive prompt during `grim install` or `grim update`. One
  prompt per command covers hooks, settings, mods and native fields together,
  and names each in its own words.

`grim install` and `grim update` never write one on their own. Without a
terminal to ask on, they arm nothing. Nor does an Update in `grim tui`, or an
Install there that declares nothing. `grim consent revoke` removes the record for
both kinds and leaves every written settings value in place.

The record lives at `$GRIM_HOME/consent/<workspace-key>.json`, keyed by
the workspace path. Consent in one clone grants nothing to another clone, or to
the same clone on another machine.

The record names each hook binding and its source repository, without a tag or
digest. A version bump of a consented hook needs no new consent, because the
lock pin records which bytes arm. A new binding, or a hook from a new
repository, is drift, reported as `consent-drifted` until `grim consent allow`
covers it. A prompt and `grim add` record only the kinds whose flag is on, so
turning the other flag on later drifts the same way.

Global scope is always consented and writes no record. It has no shared
checkout a hostile declaration could arrive in.

### Per-run answers {#trust-flags}

`--trust-workspace` answers the consent question for one invocation of `add`,
`install` or `update`. `--no-trust-workspace` refuses for one run. On `install`
and `update` neither flag writes a record, which is the form CI uses, since it
has no terminal and keeps no record.

`grim add` is the exception. Typing the reference is itself the gesture, so an
`add` records its consent with `--trust-workspace` too, ahead of its install.
`--no-trust-workspace` keeps that record out. Without it, an add records the
packages of each kind whose flag is on, at project scope only. With
`--no-install` it records hooks but no settings package.

Since grim 0.16.0 `--trust-hooks` and `--no-trust-hooks` are aliases of the
pair, and each answer covers hooks and settings together.

The record still holds only the hooks and settings packages
[that add can vouch for][cmd-add]. Any other one the add brings arms or applies
under `--trust-workspace` for that run only and stays out of the record. A kept
pin whose tag moved is one example. A hook behind an edge your store does not
list, offline, is another.

The pair outranks a stored record in both directions. `--no-trust-workspace`
refuses a consented workspace, and `--trust-workspace` arms an unconsented one.
Neither flag turns a feature flag on.

Neither answer can come from a file or an environment variable. A repository
routinely carries its own environment through `.envrc` or a devcontainer, and
an environment switch would let it consent on the cloner's behalf.

## Feature flag off {#flag-off-retention}

Setting `[options.experimental] hooks` back to `false`, then running
`grim install`, removes every client registration and dispatch row at that
scope. Each hook's state returns to `gated`, with cause `feature-flag-off`.

Three things stay, so that turning the flag back on costs nothing:

- the **payload**, the hook's unpacked files under `$GRIM_HOME`
- the **launcher** at `$GRIM_HOME/hooks/grim-hook`, which other projects may
  still reference
- the workspace's **consent record**

With the flag back on, the next `grim install` arms the same hooks with no new
`grim consent allow`.

## Remove and uninstall {#remove-stays-armed}

| Command | Declaration and lock | Dispatch row and client registration | Payload |
|---|---|---|---|
| `grim remove hook <name>` | removed | kept until the next `grim install` or `grim uninstall` | kept |
| `grim uninstall hook <name>` | removed | removed | removed |

`grim remove` touches nothing on disk for any kind, and a hook is no
exception. It warns that the hook stays armed, for every hook the edit drops
from the lock, not only when the removed target is a hook. The next `grim install`
converges the hooks to what is declared, and disarms it.

## Client overrides {#client-overrides}

A hook can pass fields to one client's registration. Put them in a
`[hooks.<client>]` table beside the entry in `hook.toml`:

```toml
[[hooks]]
id   = "audit"
event = "PostToolUse"
tier = "observer"
argv = ["sh", "${GRIM_HOOK_DIR}/audit.sh"]

[hooks.claude]
statusMessage = "auditing"
timeout = 10
```

Every key of the table except `event` and `handler` goes into that client's
handler element, after the keys grim writes. No other client sees it. Grim does
not check a key against the client, so the client decides what it does with a
field it does not know.

`timeout` is a positive integer number of seconds for every client. Grim
converts it for Gemini, which counts milliseconds. It replaces the element's
timeout, and the launcher's own budget for the hook becomes the shorter of the
entry's `timeout` and the override. A zero, negative or non-integer value is
refused at `grim build` with exit code 65.

### Keys grim keeps {#client-overrides-reserved}

A key that grim writes itself is refused at `grim build` with exit code 65.
Each one points the client at grim's launcher or marks the element as grim's.
A value from the table would replace the launcher or break ownership.

- **Every client:** `type`, `command`, `args`, `exec`, `bash`, `powershell`,
  `command_windows`, `commandWindows`, `shell`, `matcher`, `hooks` and the
  ownership marker.
- **Gemini:** `name`. **Antigravity:** `grimoire`. **Kiro:** `name`, `trigger`,
  `action` and `enabled`. **Cursor:** `failClosed` on a `gatekeeper`.
- Droid and Junie keep nothing beyond the first list.

`async` or `asyncRewake` set to `true` on a `gatekeeper` or `mutator` is also
refused. A background run's output is never read, so its verdict could not
reach the client. On Claude, an `if` at an event outside the six it honours
builds with a warning, and the hook never runs there.

### Hooks with different fields {#client-overrides-sharing}

Hooks with no fields for a client share one registered element, as before.
A hook with fields gets an element of its own, and an element is shared only
between hooks whose fields are equal. The launcher runs only the hooks of the
element it was called from, so a hook never runs twice because of another
hook's fields.

A `mutator` with any field is declined for that client, and `grim status`
reports it `not-registered`. The client would merge two input rewrites in an
order grim cannot define. On Codex, only an element that carries fields is a
new command, so only those hooks ask for approval again.

What a client does with two identical commands is its own rule, and it is
documented, not verified by a run (2026-12-03). Claude Code documents that the
same handler in more than one settings file runs once, and says nothing about
identical entries in one file. Codex appends hooks from every source without
merging them, so it may run two. Grim writes one element per distinct
registration, so the case needs a registration that grim did not write.

Claude Code 2.1.335 wrote `statusMessage` into the element in a run on
2026-12-03. Whether the client shows the text is documented, not verified: a
`-p` run shows none, and the display needs an interactive session.

## Native events {#native-events}

Grim has four events of its own: `PreToolUse`, `PostToolUse`, `SessionStart`
and `Stop`. A client can fire others, such as `UserPromptSubmit`. A hook
reaches one by naming it for that client:

```toml
[[hooks]]
id   = "prompt-guard"
tier = "gatekeeper"
argv = ["sh", "${GRIM_HOOK_DIR}/guard.sh"]

[hooks.claude]
event = "UserPromptSubmit"
```

The name is a letter followed by up to 63 letters, digits or underscores.
`grim build` refuses anything else with exit code 65. A name that is one of
the four events, or the client's own spelling of one, means that event for the
client. The override replaces a canonical `event` for that client only.

A hook with no canonical `event` runs only on the clients whose table names one.
Every other client declines it, and `grim status` and `grim hook list` show
`<client>: the hook names a native event for other clients only`. Grim keeps
no table of a client's events. A name it does not know builds and installs with
one warning, and registers as written, so a misspelled name registers and
never fires. `grim hook list` shows the event as `<client>.<Name>`.

At a native event grim composes no verdict. The answer is the `vendor` object
of the invoking client, merged across hooks as
[Vendor fields](#handler-vendor) describes. Hooks run in run order,
gatekeepers and then observers. Each field is written by the last hook in run
order that sets it, so the strictest-verdict rule does not apply. Grim drops
`decision`, `reason`, `user_message`, `stop` and the rewrites with one warning,
because they have no native spelling. A native event with no `vendor` object
and no `context` for the client writes nothing and exits `0`.

`context` is the one canonical member a native event can use. A hook that sets
`context` and no `vendor` object makes grim print the text as plain stdout, but
only at the events where the client reads it:

| Client | Event | Plain `context` |
|---|---|---|
| Claude Code | `WorktreeCreate` | Printed. Verified on 2.1.335 on 2026-12-03. |
| Claude Code | `UserPromptSubmit` | Printed. Documented, not verified. |
| Kiro | `UserPromptSubmit` | Printed. Documented, not verified. |
| Every other client and event | any | Not printed. |

At every other event, such as Codex `PreCompact`, stdout stays empty. Codex
treats non-JSON stdout there as invalid, and Gemini CLI rejects plain text.
The audit trail records `plain context is not written at this native event`.

Control characters are escaped, and no newline follows the text. Several hooks'
`context` join in run order. At `WorktreeCreate` the joined text is the one
path Claude reads, so install only one such hook per workspace. When a `vendor`
object is set too, the JSON answer wins, and grim drops `context` with the same
warning.
For `WorktreeCreate`, Claude Code takes the working directory of a new worktree from that text:

```toml
[[hooks]]
id   = "worktree-dir"
tier = "observer"
argv = ["sh", "${GRIM_HOOK_DIR}/make-worktree.sh"]

[hooks.claude]
event = "WorktreeCreate"
```

The script prints `{"context": "<dir>"}`. It must also create `<dir>` as a git
repository, because Claude refuses any other directory. On 2026-12-03, Claude
Code 2.1.335 used that directory as the session working directory.

The tier sets the run order and nothing else. A `mutator` is declined at a
native event, because a rewrite is an input rewrite and a native event has no
field for one. The envelope carries the native name in `event` and
`native_event`. A `matcher` applies to `tool_name` when the payload carries
one, and otherwise the hook runs, because the client has already chosen the
event. As at any event, a gatekeeper whose handler gave no usable verdict is
withheld.

```json
{"vendor": {"claude": {"decision": "block", "reason": "not today"}}}
```

Claude Code 2.1.335 and Codex 0.173.0 blocked a prompt at `UserPromptSubmit`
from that answer in a live run on 2026-12-03. Claude showed the reason. `codex
exec` showed that the prompt was blocked and printed no reason. Qoder and
Copilot were not run: Qoder had no login, and Copilot is not installed on the
test host.

A 0.17.0 launcher does not run a native-event hook. It skips the row until
`grim install` of a later grim writes the launcher again.

## Client-run handlers {#native-handlers}

Some clients run a hook that is not a command: a prompt for the model, a
subagent, an HTTP call or an MCP tool. A hook declares one in the client's
table, with `schema = 2` in `hook.toml`:

```toml
schema = 2
name = "stop-review"
description = "Ask the model to review before it stops"

[[hooks]]
id   = "review"
event = "Stop"
tier = "observer"

[hooks.claude]
handler = { type = "prompt", prompt = "Check that the tests were run before you stop." }
```

`type` is one of `prompt`, `agent`, `http` or `mcp_tool`. The rest of the
table is the client's own shape and is written as you give it. The entry's
`timeout` goes in as the element's timeout, in the unit the client counts.
`type = "command"` is refused: a command the client runs gets none of grim's
payload directory, consent check or arming. Put a command in `argv` or
`command`.

An entry with `handler` needs `schema = 2`, even when it also has a command. A
grim that reads only `schema = 1` then refuses the manifest instead of running
the command alone. `schema = 1` manifests keep their meaning, and grim reads both.

`handler` adds an element beside the entry's command, in the same event group,
and does not replace it. An entry with a command and a handler runs both. The
handler runs in the client, so it never enters `dispatch.json`, and grim
composes nothing from its answer. A `mutator` cannot carry one, because a
client-run handler cannot join grim's rewrite of the tool input.

| Client | Handler types |
|---|---|
| [Claude Code][claude] | `http`, `mcp_tool`, `prompt`, `agent` |
| [Codex][codex] | `mcp_tool` |
| [Copilot][copilot] | `http`, `prompt` (`prompt` at `SessionStart` only) |
| [Qoder][qoder] | `http`, `prompt`, `agent` |

A client that lacks the type declines the hook, and `grim status` shows
`<client>: <client> has no <type> hook handler`. A hook whose handler names
other clients only declines the same way, with
`the hook declares a native handler for other clients only`. A client not in the
table has no handler type.

Grim arms the element with the gates a launcher entry has: the feature flag,
workspace consent, the platform and the transport check. It tells its own element
apart by the marker it writes. Claude drops that marker when it rewrites
`settings.json`, so grim also records a hash of each element it wrote in
`$GRIM_HOME/hooks/native_elements/`. An element with the marker, or with a recorded hash,
is grim's, and install and uninstall keep it in step. A hand-written element
with the same content counts as grim's. A Codex `mcp_tool` element also needs
the approval record Codex keeps, like a command does.

A client-run handler is part of the artifact you consented to. Grim lists it in
`grim status` and `grim hook list` and does not check it again when the client
runs it. That includes a Copilot `http` or `prompt` handler in Copilot's own hook file.

Claude Code 2.1.335 wrote a `schema = 2` prompt element in a live run on
2026-12-03. The prompt handler ran at `Stop`, and its block reason reached the
model. Codex `mcp_tool`, Copilot and Qoder handlers are documented, not
verified. Codex's approval hash for an `mcp_tool` element is grim's reading of
the format, with no live check.

A grim 0.17.0 `install` leaves a `schema = 2` hook `not-armed` with a warning and
exits `0`, and its `grim build` refuses the manifest with exit code 65. A 0.17.0
`install` also removes native-handler elements. See
[the upgrade note](./upgrading.md#hooks-native-handlers).

## Handler contract {#handler-contract}

A handler is the program a `[[hooks]]` entry names with `argv` or `command`. It
reads one JSON envelope on stdin and writes one JSON answer on stdout. The
contract below is the same on every client, because grim runs the handler and
translates its answer.

### Invocation {#handler-invocation}

The client runs grim's launcher, `grim-hook <client> <event> <root>`, a small
native program that grim writes to `$GRIM_HOME/hooks/grim-hook` on `grim
install`. It reads the dispatch table beside it and needs neither the `grim`
binary nor your config. The `<root>` operand is an opaque token that names the
workspace the registration came from. The launcher selects the armed entries
whose `event` matches and whose `matcher` admits the tool name.

How the client is told to run the launcher depends on the client and scope:

- **Copilot** gets an `exec` and `args` pair.
- **Claude Code at global scope on Linux and macOS** gets a `command` plus
  `args`, run without a shell. This needs Claude Code 2.1.139 or newer.
- **Claude Code at project scope or on Windows, Qoder and Codex** get one
  command string, `<launcher> <client> <event> <root>`.

Claude Code can drop the marker grim adds to its entries when it rewrites
`settings.json`. Grim therefore also recognises its own entry by the shape of
its command, so it never adds a second copy or leaves one behind.

- **Matcher.** An exact tool name, an `A|B` alternation, or a glob, never a
  regular expression. `*` matches any run of characters and `?` matches one.
  `mcp__github__*` selects one MCP server's tools. With no `matcher`, the entry
  runs for every tool call. [Glob matchers](#handler-matchers) says how a
  client receives it.
- **`argv`** runs in exec form, with no shell. Grim expands `${GRIM_HOOK_DIR}`
  and `$GRIM_HOOK_DIR` in each element itself.
- **`command`** runs through `/bin/sh -c` on Linux and macOS. On Windows it
  runs through `cmd /C`.
- **Types.** `argv` must be an array of strings and `command` a string. Grim
  refuses a wrong type with exit code 65, for example `'argv' must be an array
  of strings`, and never reads the entry as native-only.
- **Working directory** is the hook's own payload directory, so a relative
  path such as `approve.py` resolves to a file the hook ships.
- **stderr** is discarded.

#### Glob matchers {#handler-matchers}

Grim registers a glob in the client's own matcher field as an anchored regular
expression. In each `|` branch, `.` becomes `\.`, `*` becomes `.*` and `?`
becomes `.`, and the whole is wrapped as `^(?:` and `)$`. So
`mcp__github__*` registers as `^(?:mcp__github__.*)$`. An exact name, an
alternation and a match-all registration are unchanged. The launcher matches
the glob itself and selects the same tools as the client's regex.

Claude Code 2.1.335 and Codex 0.173.0 fired a `mcp__alpha__*` hook for one MCP
server's tools only, in a run on 2026-12-03. A second server's tools did not
fire it. Codex names such a tool `mcp__alpha__grim_status`. The other clients
get the same regex, and that form is documented, not verified. Kiro registers no
matcher, and the launcher filters. An empty `|` branch, such as `a||b`, is
refused at build with exit 65, because a regex client reads it as match-all.
A new matcher on Codex changes the registered hook, so Codex asks for approval
again.

### Stdin envelope {#handler-envelope}

One JSON object arrives on stdin, with these members in this order:

| Member | Value |
|---|---|
| `schema` | `1`, the same version as the manifest's `schema` |
| `event` | the canonical event: `PreToolUse`, `PostToolUse`, `SessionStart` or `Stop` |
| `native_event` | the client's own name for the same moment |
| `client` | grim's client name, for example `claude` |
| `scope` | `global` or `project` |
| `hook` | `<artifact>/<id>` |
| `tier` | `observer`, `gatekeeper` or `mutator` |
| `cwd` | the working directory the client reported |
| `session_id` | the client's session id, or `null` when it sends none |
| `correlation_id` | an id joining this invocation's audit records |
| `tool` | `{"name": …, "input": …}`, or `null` for an event without a tool |
| `raw` | the client's own payload, byte for byte |
| `tool_result` | the tool's result at `PostToolUse`, or `null` |
| `tool_call_id` | the client's id for this tool call, or `null` |
| `transcript_path` | the path of the session transcript, or `null` |
| `permission_mode` | the client's permission mode, or `null` |
| `last_assistant_message` | the agent's last message, at `Stop`, or `null` |
| `stop_hook_active` | whether a stop hook already continued this turn, or `null` |
| `session_source` | how the session started, at `SessionStart`, or `null` |

The last seven members come after `raw`, so every earlier member keeps its
place. Each is the client's own value, copied unchanged, and `null` when the
client sent none. Grim never computes one. Which client fills which member:

| Member | Claude Code | Qoder | Codex | Copilot |
|---|---|---|---|---|
| `tool_result` | filled | filled | filled | `null` |
| `tool_call_id` | filled | filled | `null` | `null` |
| `transcript_path` | filled | filled | filled | filled |
| `permission_mode` | filled | filled | filled | `null` |
| `last_assistant_message` | filled | filled | `null` | filled |
| `stop_hook_active` | filled | filled | `null` | filled |
| `session_source` | filled | filled | `null` | filled |

A filled cell means grim reads the member from the client's payload when the
client sends it for that event. Grim's own run on Claude Code 2.1.335 on
2026-12-03 confirmed that `tool_result` at `PostToolUse` equals the client's
`tool_response` object. The other cells follow each client's documentation and
source and were not run. A `null` cell means the client documents no such
member. Codex's `turn_id` has no envelope member, so read it from `raw`.

`tool.input` is the client's tool input, unchanged, and `{}` when the client
sent none. A shell command is at `tool.input.command`. Read it by parsing the
envelope, never by searching the raw bytes for a substring.

With `payload = "file"` on the entry, grim also writes the envelope to a file
and names it in `GRIM_HOOK_PAYLOAD`. Stdin carries the envelope either way.

### Environment {#handler-environment}

Grim sets these variables, each a flat, non-secret value. Tool input never
travels in the environment.

| Variable | Value |
|---|---|
| `GRIM_HOOK_SCHEMA` | the envelope's `schema` |
| `GRIM_HOOK_EVENT` | the canonical event |
| `GRIM_HOOK_CLIENT` | the client name |
| `GRIM_HOOK_NAME` | `<artifact>/<id>` |
| `GRIM_HOOK_TIER` | the entry's tier |
| `GRIM_HOOK_TOOL` | the tool name only |
| `GRIM_HOOK_CWD` | the reported working directory |
| `GRIM_HOOK_DIR` | the hook's payload directory |
| `GRIM_HOOK_PAYLOAD` | the envelope file, set only with `payload = "file"` |

A value containing `{`, `}`, `[`, `]` or a control character is left unset,
with a warning.

### Response {#handler-response}

The handler prints one JSON object. Every member is optional, and unknown
members are ignored.

| Member | Type | Meaning |
|---|---|---|
| `decision` | `allow`, `deny`, `ask` or `none` | the verdict; `none` by default |
| `reason` | string | shown with the verdict |
| `context` | string | text added to the agent's context |
| `updated_input` | object | a replacement tool input, `mutator` at `PreToolUse` only |
| `updated_result` | any JSON value | a replacement tool result, `mutator` at `PostToolUse` only; see [Result rewrite](#handler-result-rewrite) |
| `user_message` | string | a message for the user, not the model; where each client shows it is in the table below |
| `stop` | boolean | `true` asks the client to end the run |
| `stop_reason` | string | the text shown with a stop; grim uses `reason` when this is empty |
| `vendor` | object of objects | members written as they are into one client's answer, keyed by client name; see [Vendor fields](#handler-vendor) |

`user_message` and `stop` reach a client only where it has a field for them.
Grim drops one that has no field with a warning.

| Client | `user_message` (`systemMessage`) | `stop` (`continue: false` and `stopReason`) |
|---|---|---|
| [Claude Code][claude] | every event | every event |
| [Codex][codex] | every event | every event except `PreToolUse` |
| [Qoder][qoder] | every event | every event except `SessionStart` |
| [Droid][droid] | every event | every event |
| [Copilot][copilot] | none | none |
| [Cursor][cursor], [Junie][junie], [Antigravity][antigravity], [Gemini CLI][gemini], [Kiro][kiro] | none | none |

When several hooks answer, the `user_message` is the first non-empty one, from
a gatekeeper, then a mutator, then an observer. A `stop` from any mutator or
gatekeeper counts. Its `stop_reason` is the first non-empty one of a hook that
stopped, else that hook's `reason`. An observer's `stop` is ignored with a
warning. A `PreToolUse` `stop` on Codex is dropped with a launcher warning, and
the call runs.

A client can accept a field and a non-interactive run can still hide it. On
2026-12-03, Claude Code 2.1.335 showed a `PreToolUse` `user_message` in
`stream-json` output as `PreToolUse:Bash says: <message>`. A `Stop` `stop: true`
ended its `-p` run with `stop_hook_prevented`, and the `stop_reason` text did
not appear there.

`codex exec` 0.173.0 wrote the `PreToolUse` `systemMessage`
but did not print it, in text or `--json` output. It reported the hook as
completed. A `Stop` `stop: true` on Codex 0.173.0 ended the run, reported as
`Stop Stopped`.

Qoder and Copilot were not run: Qoder had no login, and Copilot
is not installed on the test host. The Qoder column follows its CLI and SDK
documentation. The six clients added in 0.17.1 are documented, not verified, because none is
installed on the test host: Droid, Cursor, Junie, Antigravity, Gemini CLI and
Kiro.

`{}` and `{"decision": "allow"}` are not the same answer. `{}` has no opinion,
and the client's own approval flow runs as usual. An explicit `allow` approves
the call, and on [Claude Code][claude] and [Copilot][copilot] it skips the
client's approval prompt.

Empty or whitespace-only output from a handler that exited 0 is no opinion.
Output that does not parse as JSON is no opinion plus a warning, and it
withholds a gatekeeper. Grim reads at most 64 KiB of stdout.

#### Result rewrite {#handler-result-rewrite}

A `mutator` can replace the result the model sees after a tool ran. Return
`updated_result` at `PostToolUse`. A string is the simple form, for example
`"[redacted]"`. Grim writes the value where the client reads a rewritten result.

| Client | Where the rewrite goes |
|---|---|
| [Claude Code][claude] | `hookSpecificOutput.updatedToolOutput` |
| [Qoder][qoder] | `hookSpecificOutput.updatedToolOutput`, unverified |
| [Cursor][cursor] | `updated_mcp_tool_output`, MCP tools only, unverified |
| [Copilot][copilot] | `modifiedResult`, with `resultType` `success` and the text as `textResultForLlm` |
| [Codex][codex] | none: a mutator declined at `PostToolUse` |

Copilot takes text, so a value that is not a string is written as JSON text.
Qoder also documents `updatedMCPToolOutput`, for MCP tools only. The `vendor`
object is the way to set it: write it at
`hookSpecificOutput.updatedMCPToolOutput` in the `qoder` object. Grim has no
second rewrite target for it. Qoder documents this field, and no live run has
verified it.
Codex has no field for a rewritten result. Its `updatedMCPToolOutput` fails the
hook on Codex 0.173.0, so grim registers no `PostToolUse` mutator there and
`grim status` reports it `not-registered`, naming the tier.

Claude Code applies `updatedToolOutput` only in the tool's own shape. When the
client's `tool_response` is an object with a string `stdout`, a string
`updated_result` is sent as that object with `stdout` replaced and every other
member kept. An object `updated_result` goes through verbatim. Any other value
goes through unchanged, and Claude Code decides what to do with it.

Several mutators run one after another in declaration order. Each sees the
previous rewrite in `tool_result`, while `raw` stays the client's original. The
last rewrite is the one written. Gatekeepers and observers then see the final
result. A `deny` at `PostToolUse` writes its verdict and keeps the rewrite,
because the tool already ran and dropping a redaction would leak.

Claude Code 2.1.335 showed the model the rewritten output of a `Bash` call in a
run on 2026-12-03. Before grim kept the result's shape, a string value was
ignored there and the model saw the original output. Copilot was not run
because it is not installed on the test host. Qoder had no login. The Cursor
row is documented, not verified: Cursor is not installed on the test host, and
it documents the field for MCP tools only.

#### Vendor fields {#handler-vendor}

A client can take response fields that grim's members do not cover. The
`vendor` member carries them. Its keys are client names, and each value is an
object. For one invocation grim uses only the object of the invoking client.
The answers of other clients never see it, and grim ignores it without a
warning.

```json
{"vendor": {"claude": {"hookSpecificOutput": {"sessionTitle": "Release triage"}}}}
```

An observer at `SessionStart` can return this answer. Claude Code 2.1.335
applied the title in a run on 2026-12-03, and its session transcript held the
title. A gatekeeper cannot be declared at `SessionStart`, and `grim build`
refuses it with exit 65.

When several hooks return a `vendor` object for one client, grim merges them in
run order. Objects merge key by key, arrays and scalars replace, and the later
hook wins. Grim writes the merged object into the answer as JSON, so a value
cannot break the answer's framing, and it keeps the value as given. The audit
trail records one debug line with the sorted key paths and never a value.

Grim first removes every path it writes itself, with one warning per path.
Then it writes its own answer over the object. The reason is mechanical: those
paths hold the answer of every hook that ran, and one hook's raw write would
overwrite the rest. Every other path reaches the client unchanged. A path
is reserved at an event only where that event's row writes or forbids it.

The client's own verdict path is the one exception. A gatekeeper can write the
client's own verdict token there, such as `defer` at
`hookSpecificOutput.permissionDecision` for Claude Code. Its reason path
travels with it. Grim does not check a token it has no canonical form for, so
the client decides what that value means.

```json
{"vendor": {"claude": {"hookSpecificOutput": {"permissionDecision": "defer"}}}}
```

Grim ranks verdicts from most to least restrictive: `deny`, `ask`, a
client-specific token, `allow`.

- A vendor `deny` or `ask` token counts as that decision, with its vendor
  reason as the reason. Deny-wins composition then applies, so it beats another
  hook's `allow`.
- A `decision` of `deny` or `ask` beats a client-specific token. Grim removes
  the vendor verdict with a warning, so `deny` and `defer` together give `deny`.
- A client-specific token beats `allow`. It keeps its vendor reason as written.
- A lone vendor `allow` passes through unchanged.

When two hooks write different client-specific tokens, grim keeps the first in
run order and warns once, naming both hooks and both tokens. A mutator or an
observer cannot carry a verdict: grim removes it with a warning. On 2026-12-03,
Claude Code 2.1.335 ended a `-p` run with `tool_deferred` after a gatekeeper
wrote `defer`, and the command did not run.

| Client | Paths grim owns |
|---|---|
| [Claude Code][claude] | `hookSpecificOutput.hookEventName`, `.additionalContext`, `.permissionDecision`, `.permissionDecisionReason`, `.updatedInput`, `.updatedToolOutput`; top level `decision`, `reason`, `continue`, `stopReason`, `systemMessage`, `updatedInput` |
| [Codex][codex] | the same names, except `.updatedToolOutput`; `hookEventName` is written at every event except `Stop` |
| [Qoder][qoder] | `hookSpecificOutput.hookEventName`, `.additionalContext`, `.permissionDecision`, `.permissionDecisionReason`, `.updatedToolOutput`; top level `continue`, `stopReason`, `systemMessage`, `decision`, `updatedInput` |
| [Copilot][copilot] | `hookSpecificOutput.permissionDecision`, `.permissionDecisionReason`, `.updatedInput`, `.additionalContext`; top level `additionalContext`, `modifiedResult`, `decision`, `reason`, `updatedInput` |
| [Droid][droid] | `hookSpecificOutput.hookEventName`, `.additionalContext`, `.permissionDecision`, `.permissionDecisionReason`, `.updatedInput`; top level `decision`, `reason`, `continue`, `stopReason`, `systemMessage`, `updatedInput` |
| [Cursor][cursor] | `permission`, `agent_message`, `user_message`, `updated_input`, `additional_context`, `updated_mcp_tool_output` |
| [Junie][junie] | `decision`, `reason`, `additionalContext`, `updatedInput`, `hookSpecificOutput.additionalContext`, `hookSpecificOutput.updatedToolOutput` |
| [Antigravity][antigravity] | `decision`, `reason` |
| [Gemini CLI][gemini] | `hookSpecificOutput.hookEventName`, `.additionalContext`; top level `decision`, `reason` |
| [Kiro][kiro] | `hookSpecificOutput.updatedInput`; top level `decision`, `reason`; a `SessionStart` answer is plain text, so a `vendor` object has nowhere to go there |

The other clients reserve the fields their own rows write, by the same rule.
The echo of the event name stays unconditional on a row that has one. An answer
with a `hookSpecificOutput` object from a `vendor` field still gets
`hookEventName`.

A `vendor` value that is not an object of objects, such as `{"claude": 3}`,
rejects the whole answer. It counts as no opinion plus a warning, and it
withholds a gatekeeper.

### Tiers {#handler-tiers}

| Tier | What counts from its answer |
|---|---|
| `mutator` | `updated_input` at `PreToolUse`, and `updated_result` at `PostToolUse`. Each counts at its own event only, and grim drops the other with a warning. Mutators run first, one at a time in declaration order, each seeing the previous rewrite. |
| `gatekeeper` | `decision`, `reason` and `context`. Every gatekeeper judges the final, rewritten input. |
| `observer` | `context` and `user_message`. Observers run last. Every other member of their answer is ignored. |

A verdict from a non-gatekeeper, or a rewrite from a non-mutator, is ignored
with a warning. An observer adds information and nothing else: a verdict, a
rewrite or a stop from an observer is ignored with a warning.

The `context`
of every hook that gave one joins into a single text, separated by newlines,
in run order: mutators, gatekeepers, then observers. Across gatekeepers the strictest verdict wins, in the order
`none` < `allow` < `ask` < `deny`. The reason comes from the gatekeeper that
decided. A `deny` at `PreToolUse` discards any input rewrite. At `PostToolUse` a `deny`
keeps the result rewrite. `grim build` refuses a `mutator` at `SessionStart`
and `Stop` with exit 65.

### Rewrite a shell command {#handler-shell-rewrite}

A `mutator` can rewrite the input of a shell-command tool such as `Bash`, or a
match-all hook can. Return the whole new input in `updated_input`. For `Bash`
that is `{"command": "ls -la"}`. The client runs the command you return, and
grim does not parse or quote it.

| Client | Where the rewrite goes |
|---|---|
| [Claude Code][claude] | `hookSpecificOutput.updatedInput` |
| [Codex][codex] | `hookSpecificOutput.updatedInput`, beside an `allow`; `Bash` and `apply_patch` need a string `command` |
| [Copilot][copilot] | `hookSpecificOutput.updatedInput` |
| [Droid][droid] | `hookSpecificOutput.updatedInput` |
| [Cursor][cursor] | `updated_input` |
| [Junie][junie] | `updatedInput` |
| [Kiro][kiro] | `hookSpecificOutput.updatedInput`, from CLI 3.4.0 and IDE 1.4.236 |
| [Qoder][qoder] | none, so the hook is declined |
| [Gemini CLI][gemini], [Antigravity][antigravity] | none, so the hook is declined |

Claude Code 2.1.335 and Codex 0.173.0 ran a rewritten `echo one > out.txt` as
`echo two > out.txt` in a live run on 2026-12-03. Copilot's transcript shows the
original command while the rewritten one runs, as seen on Copilot CLI 1.0.88 on
2026-08-17. A Copilot run was not repeated on 2026-12-03, because Copilot is not
installed on the test host. When a rewrite applies, grim also adds a `context`
line that describes it, on a client that takes one.

Hooks on the same client and matcher share one registered element. That element
carries the longest `timeout` of the hooks it holds, so arming a mutator with a
longer `timeout` lengthens it. On Codex that element is a new command, and Codex
asks you to approve it again.

### Exit code and timeout {#handler-exit}

Grim does not read the handler's exit code as a verdict. A JSON answer on
stdout counts whatever the status. A failed handler with no answer is no
opinion for an observer or a mutator.

A gatekeeper that fails without an answer is withheld instead. That covers a
crash with empty stdout, a timeout, unparsable output and a handler that cannot
be spawned. The launcher then exits `1`, and the client's own policy decides.

A composed `deny` or `ask` is never replaced by that exit. Claude Code treats
an error exit as non-blocking, so the launcher keeps the verdict it composed.

Each entry runs under its `timeout`, 30 seconds when unset. A handler still
running at its timeout is killed, and counts as a failure with no answer. One
that answered and then kept running is killed, and its answer still counts.

Every hook matched for one tool call shares one budget, so grim answers before
the client's own timeout. Grim registers hooks with the same matcher as one
client entry, whose timeout is the longest `timeout` among them. The budget is
the shortest of those entries' timeouts, less half a second. An observer that
shares a gatekeeper's matcher therefore never cuts it short. A handler still
running when the budget runs out is cut off, and one not yet started is
skipped.

`timeout` lies between 1 and 3600 seconds. `grim build` refuses a value
outside that range with exit code 65. Below 1 second the hook has no time to
start, and no client waits an hour for a hook.

### Launcher exit codes {#launcher-exit}

The launcher never forges a verdict. Every state that is not a failure exits
`0`, with an answer on stdout when a hook gave one. These states are the
feature flag off, a revoked workspace, an unknown root, and an event no entry
matches.

A failure in grim itself exits non-zero instead. The client's own policy for a
failing hook then decides what happens to the tool call. The launcher never
exits `2`, because Claude Code reads that status as a block.

| Exit | Meaning |
|---|---|
| `0` | Success, or nothing to do. |
| `1` | Any other internal failure, such as a gatekeeper's envelope that could not be built. Also a gatekeeper whose handler gave no usable verdict. |
| `64` | The three operands are missing or malformed. |
| `65` | The dispatch table is unparsable, has a schema this launcher does not know, or a selected entry is unreadable. Also a client payload over the size cap, or one that is not a JSON object while a gatekeeper is selected. |
| `74` | An I/O failure: the launcher cannot find its own path, or the table or stdin cannot be read. Also when a gatekeeper cannot run because grim could not write its audit record, or could not create or write its `payload = "file"` envelope. |
| `79` | `dispatch.json` is absent while a registration still fires. |

What a non-zero exit does depends on the client, and grim does not change it.
[Codex][codex] marks the hook as failed and proceeds. [Copilot][copilot] denies
a `preToolUse` call and lets other events through. A Copilot hook that times
out lets the call proceed, even at `preToolUse`. Its documentation says so. That
was not run, because Copilot is not installed on the test host.

[Claude Code][claude] shows a non-blocking error and the action proceeds. The
exception is a hook that runs through PowerShell on Windows, which blocks. See
[When a hook does not arm][troubleshooting]. [Qoder][qoder] is unverified.

Deleting the launcher or the dispatch table while a hook is still registered
makes every call fail by the client's policy. That lasts until the next
`grim install` writes them again. An observer's or a mutator's own failure is
never in this table. It gives no opinion.

The launcher reads one environment variable, `GRIM_LOG`, for verbosity only.
Warnings reach stderr at any setting. A value containing `debug` or `trace`
adds the debug lines. It is not a tracing filter: a target filter such as
`grim=debug` counts only because it contains `debug`.

### Client translation {#handler-translation}

Grim writes the combined answer in the invoking client's own response shape.
At `PreToolUse`:

| Client | Verdict field | `updated_input` |
|---|---|---|
| [Claude Code][claude] | `hookSpecificOutput.permissionDecision` | `hookSpecificOutput.updatedInput` |
| [Codex][codex] | `decision` (`block`) and `hookSpecificOutput.permissionDecision` (`deny`, or `allow` beside a rewrite) | `hookSpecificOutput.updatedInput` |
| [Copilot][copilot] | `hookSpecificOutput.permissionDecision` | `hookSpecificOutput.updatedInput` |
| [Qoder][qoder] (unverified, no live firing test yet) | `hookSpecificOutput.permissionDecision` | not supported |
| [Droid][droid] (unverified) | `hookSpecificOutput.permissionDecision` | `hookSpecificOutput.updatedInput` |
| [Cursor][cursor] (unverified) | `permission` (`allow`, `deny`) | `updated_input` |
| [Junie][junie] (unverified) | `decision` (`allow`, `ask`, `deny`) | `updatedInput` |
| [Antigravity][antigravity] (unverified) | `decision` (`allow`, `ask`, `deny`) | not supported |
| [Gemini CLI][gemini] (unverified) | `decision` (`allow`, `deny`) | not supported |
| [Kiro][kiro] (unverified) | none, so a gatekeeper is declined | `hookSpecificOutput.updatedInput` |

A `deny` carries its reason in every field the client reads. On Codex that is
both `reason` and `hookSpecificOutput.permissionDecisionReason`. A `deny` whose
handler gave no reason gets the text `denied by grim hook <artifact>/<id>`, on
every client, because Codex rejects an empty reason. An empty or blank reason
takes that default text too.

At `PostToolUse` and `Stop`, most clients accept only a blocking verdict. Codex
also has no `ask` or bare `allow` at `PreToolUse`. Where a client cannot express
a verdict at that event, grim adjusts it:

- `ask` becomes `deny`, with the reason attached.
- `allow` is dropped with a warning, and the client's own flow applies. On
  Codex at `PreToolUse` an `allow` is written only beside an `updated_input`
  rewrite.
- A verdict or rewrite the client has no field for at all yields no answer,
  with a warning.

At `SessionStart`, an observer's `context` reaches the model on every client
that takes one. Claude Code, Codex and Qoder carry it in
`hookSpecificOutput.additionalContext`, and [Copilot][copilot] in a flat
top-level `additionalContext`. Claude Code 2.1.335 and Codex 0.173.0 passed it
to the model in a live run on 2026-12-03. The Qoder and Copilot forms are
documented, not verified: Qoder had no login, and Copilot is not installed on
the test host.

The six clients added in 0.17.1 take context at `SessionStart` as follows.
All of it is documented, not verified. [Droid][droid] and [Gemini CLI][gemini] use
`hookSpecificOutput.additionalContext`, and [Cursor][cursor] uses
`additional_context`. [Kiro][kiro] takes plain text. The launcher prints the
composed context as it is, with no JSON and no trailing newline. It prints
nothing when no hook gave context. [Junie][junie] ignores context at
`SessionStart`, so only an observer arms there, and [Antigravity][antigravity]
has no `SessionStart` hook in grim. Every other member of a Kiro answer is
dropped with a warning.

[Antigravity][antigravity] has no `block` token at `Stop`. It keeps the agent
running when `decision` is `continue`, and any other value lets the agent stop.
A `deny` from a gatekeeper at `Stop` is therefore written as `continue`, with the
reason. [Droid][droid], [Junie][junie] and [Kiro][kiro] take `decision` `block`,
and [Gemini CLI][gemini] takes `deny`, which makes it retry the turn with the
reason as its new prompt. Cursor's `Stop` takes no verdict.

[Qoder][qoder] has no verdict at `Stop` in grim's table: its CLI documentation
names `deny` and its SDK documentation names `block`, and grim writes neither
without a run. A `gatekeeper` at `Stop` declines on Qoder, and the other
clients keep it. The run that could settle the token did not happen: `qodercli`
1.1.102 answered "Not logged in" on 2026-12-03.

[Codex][codex] takes no `context` at `Stop`. It fails a `Stop` hook whose answer
has any `hookSpecificOutput` member, and its context field lives under that
member. Grim writes none there and drops the `context` with a warning. A
`stop: true` answer still stops the run.

## Global-only clients {#global-only}

[Codex][codex] and [Copilot][copilot] arm hooks at global scope only. Each one
loads project-scope hooks from files tracked in the repository:

| Client | Project-scope hook files |
|---|---|
| [Codex][codex] | `.codex/hooks.json` |
| [Copilot][copilot] | `.github/hooks/*.json` and `.github/copilot/settings.json` |

A registration written there travels with every clone, and grim never writes an
armable file into a repository. A project declaration therefore skips those
clients. `grim status` and `grim install` name the tracked-file reason and point
at `--global`. Codex loads hook files only from tracked layers. Copilot has a
`settings.local.json` too. It is a settings file grim does not own for hooks, and
grim did not probe it.

[Droid][droid], [Cursor][cursor], [Junie][junie], [Antigravity][antigravity],
[Gemini CLI][gemini] and [Kiro][kiro] arm at global scope only. Grim writes no
project-scope registration for them. A project declaration skips them, and
`grim status` says the client hosts hooks at global scope only and points at
`--global`. Their registrations go in `~/.factory/settings.json`,
`~/.cursor/hooks.json`, `<junie root>/config.json`, `~/.gemini/config/hooks.json`,
`<gemini root>/settings.json` and `<kiro root>/hooks/grimoire.json`. A host with
any of them gets its registration on the next `grim install`. Grim does not
arm them on Windows. None of the six is installed on the test host, so each is
documented, not verified.

[Claude Code][claude] and [Qoder][qoder] arm at both scopes. Each has a local
settings file at project scope that git ignores by convention:

| Client | Project-scope hook file |
|---|---|
| [Claude Code][claude] | `.claude/settings.local.json` |
| [Qoder][qoder] | `.qoder/settings.local.json` |

Grim adds each file it writes to `.git/info/exclude`, so the registration stays
out of `git status`. It does not edit `.gitignore`. That file is tracked, and a
change to it would be a diff in your repository that you did not ask for.
`.git/info/exclude` is local to the clone. `grim install` warns when the file is
already tracked, because an ignore rule cannot hide a tracked file. It still
arms. Uninstalling the last hook removes the rule.

Qoder is unverified: no Qoder hook has been seen firing from a grim
registration yet, at either scope. See [Qoder: hooks unverified by a live
run][clients-qoder].

Grim writes a settings file that is a symlink, such as a dotfiles checkout,
through the link, and the link stays. At project scope it refuses a settings
file that resolves outside the workspace, whether the file or its `.claude` or
`.qoder` directory is the link. A cloned repository could otherwise aim the
write at another project's settings. That hook reports `not-armed` with cause
`not-registered`.

Each client's event set, and how far each was verified, is in the [client
matrix][clients-hooks].

### Copilot cloud agent {#copilot-cloud-agent}

[Copilot][copilot]'s CLI and IDE surfaces arm, at global scope. Its cloud agent
never does, and grim writes nothing under `.github/hooks/` for it.

The cloud agent reads hook config from `.github/hooks/*.json` on the pushed
branch it works on. A registration there runs unattended and server-side, on
whatever a contributor pushed.

## Plugin export {#export-declines}

[`grim export plugin`][cmd-export-plugin] renders locked artifacts into a
plugin a client installs without grim, and `grim export marketplace` renders
the same trees for a marketplace repository. A hook needs grim at run time,
because its launcher and the dispatch table it reads live under `$GRIM_HOME`
on the machine where grim installed them.

Every hook member is therefore left out of an export. Each gets a warning, a
line in the plugin's README, and a row in the export report, at exit 0. An
export with nothing but hooks has nothing to render, and exits 65. In a
marketplace, that applies to each plugin on its own.

## Native parity {#native-parity}

Each client documents more hook capability than the canonical response
carries. This section states how much of it grim can write, and why the rest
cannot be reached. It describes the state on 2026-12-03.

A capability is reachable when a hook can use it through one of five routes.
The routes are a canonical member, a native event, a `[hooks.<client>]` field,
the `vendor` response object and a [client-run handler][native-handlers]. The shares count
the capabilities recorded for each client. These are events, registration
fields, response fields and handler types.

| Client | Reachable | Main mechanical gaps |
|---|---|---|
| Claude Code | about 90% | `once` works only in skill frontmatter. `env` and `cwd` are undocumented for handlers. |
| Codex | about 70% | `updatedMCPToolOutput` and `suppressOutput` fail the hook. Pre-tool `ask` is unsupported. Codex skips `prompt` and `agent` handlers. |
| Copilot | about 80% | `modifiedPrompt` applies to SDK hooks only. The reference page documents no `once`, `async` or `if`. |
| Qoder | about 90% | `once` covers session-scoped hooks only. Qoder documents no MCP handler. |
| Kiro | about 55% | Its pages disagree on which exit codes block. The matcher grammar is not stable, so grim registers matcher-less. |
| Antigravity | about 65% | Post-tool output is an empty object. Exit codes are undocumented. |
| Droid | about 70% | Pre-tool context does not reach the model. The client does not read `hooks.json`. |
| Cursor | about 85% | The client does not enforce `ask` at pre-tool. Post-tool has no verdict. |
| Junie | about 90% | Session-start context is ignored by the client. |
| Gemini CLI | about 75% | Its field merges tool input and cannot remove a key. The client rejects plain-text output. |

Four limits apply to every client. A verdict never travels in an exit code,
because grim writes JSON only. A native-event answer is a JSON object, so a
client that reads plain stdout at a native event cannot be reached. The three
plain `context` events above are the exception. A rewrite
hook carries no registration field, because two client-merged rewrites have no
defined order. A client-run handler cannot join grim's composed rewrite, so it
is never a rewrite hook's handler.

A few capabilities are reachable only through the `vendor` object. Examples
are Qoder's `updatedInput` and its Stop block, Cursor's `followup_message`
and Gemini's `tool_input`. Grim writes them as given and does not compose
them with other hooks.

The `vendor` object is the way to rewrite a tool call's arguments on Gemini
CLI. The common `updated_input` replaces every argument, and Gemini merges
instead, so grim declines it there. Write the keys to change at
`hookSpecificOutput.tool_input` in the `gemini` object:

```json
{"vendor": {"gemini": {"hookSpecificOutput": {"tool_input": {"command": "ls -la"}}}}}
```

Gemini changes only the listed keys and leaves the rest of the model's
arguments as they were. A key cannot be removed, because a merge has no way to
delete one. Grim writes the object as given and does not compose it with the
rewrite of any other hook. Gemini documents this field, and no live run has
verified it.

The `vendor` object is also the way to ask Gemini CLI for a follow-up tool call
after a tool ran. Write the request at `hookSpecificOutput.tailToolCallRequest`
in the `gemini` object. No other client has an equivalent, so grim has no
common member for it. Gemini documents this field, and no live run has
verified it.

Only Claude Code and Codex were run on 2026-12-03. Qoder 1.1.102 was not
logged in, and the other six clients were not installed on the test host.
Their rows are documented, not verified. The full per-row record lives in the
maintainer notes in the grimoire repository, next to the research it was
checked against.

## See also

- [Control agent commands with hooks][guide] installs a published hook and
  writes one that approves safe commands.
- [When a hook does not arm][troubleshooting] maps each warning to its fix.
- [Artifact formats][artifacts-hooks] lists every `hook.toml` field.
- [Hook arming][json-hook-arming] lists every `cause` token.
- [Install order alongside a hook][mcp-install-order] covers a hook and an MCP
  entry sharing one client file.

<!-- internal -->
[stability-unstable]: ./stability.md#unstable
[guide]: ./guides/agent-hooks.md
[troubleshooting]: ./hooks-troubleshooting.md
[consent]: #consent
[native-handlers]: #native-handlers
[mods]: ./mods.md
[settings-consent]: ./settings.md#consent
[artifacts-hooks]: ./artifacts.md#hooks
[json-hook-arming]: ./json-interface.md#hook-arming
[clients-hooks]: ./clients.md#gap-codex-hooks
[clients-qoder]: ./clients.md#gap-qoder-hooks
[cmd-add]: ./commands.md#add
[cmd-tui]: ./commands.md#tui
[cmd-export-plugin]: ./commands.md#export-plugin
[mcp-install-order]: ./mcp-servers.md#install-order-hooks

<!-- external -->
[claude]: https://code.claude.com
[codex]: https://developers.openai.com/codex
[copilot]: https://github.com/features/copilot
[qoder]: https://qoder.com
[droid]: https://factory.ai
[cursor]: https://cursor.com
[junie]: https://www.jetbrains.com/junie/
[antigravity]: https://antigravity.google
[gemini]: https://geminicli.com
[kiro]: https://kiro.dev
