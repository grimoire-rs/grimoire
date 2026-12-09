# Hook Spec

You loaded this file because you are authoring or fixing a grim **hook** —
a directory holding a `hook.toml` manifest plus the payload files its
handlers run — for `grim build` or `grim release`.

Contents: [Ships Disarmed](#ships-disarmed) · [File Shape](#file-shape) ·
[Top-Level Keys](#top-level-keys) · [The `[[hooks]]` Entry](#hooks-entry) ·
[Events](#events) · [Tiers](#tiers) · [Matchers](#matchers) ·
[The Handler](#the-handler) · [Writing the Handler](#writing-the-handler) ·
[The Payload-Not-Executable Trap](#payload-not-executable) ·
[Vendor Overrides](#vendor-overrides) · [Reserved Names](#reserved-names) ·
[Which Clients](#which-clients) · [Publishing](#publishing) ·
[Validation Pitfalls](#validation-pitfalls)

## Ships Disarmed

Read this before you author anything. A published hook is not a published
*running* thing:

- Hooks are behind an experimental flag, **off by default**:
  `options.experimental.hooks` (config-only, no environment override).
- Enabling the flag is not consent to run your hook: whether the consumer's
  *workspace* has consented is a second, independent question, answered by
  `grim consent allow`, by `grim add`, or by an accepted prompt — and never by
  anything that travels in the repository.
- A consumer who adds your hook today gets a declaration, a lock pin, and a
  materialized payload tree. Consumers see what they have with
  `grim hook list`.

So write the `description` for someone reading a catalog listing, not for
someone who just had their tool call blocked — and never tell consumers a
hook fires on install.

Everything below is the **manifest contract**: what `grim build` accepts and
refuses, all of it verifiable on your own machine with `grim build`. Where a
line describes what a *client* does with an entry (a tier declined, a matcher
translated, a timeout enforced), read it as the contract the format
specifies, and confirm the live behaviour against the binary before relying
on it — do not restate any of it to consumers as observed behaviour.

## File Shape

A hook is a **directory** artifact, like a skill:

```
hooks/shell-guard/
├── hook.toml       # the manifest — this file is what makes it a hook
└── guard.sh        # payload: whatever the handlers run
```

Kind inference reads the directory for `SKILL.md` **before** it looks for
`hook.toml`, so a directory carrying both is a skill — build it with
`--kind hook`. A directory with `hook.toml` and no `SKILL.md` needs no flag:

```
$ grim build ./hooks/shell-guard
Kind  Name         Path                    Layer Digest         Status
hook  shell-guard  ./hooks/shell-guard     sha256:bdbbc6cc…     built
```

The directory name is the artifact name, and `hook.toml`'s `name` must
equal it — same rule as a skill's `SKILL.md`.

## Top-Level Keys

`hook.toml` is a **strict** document (`deny_unknown_fields`) with exactly
four top-level keys:

| Key | Required | Notes |
|---|---|---|
| `schema` | yes | The manifest contract version. `1`, or `2` for a manifest with a native `handler` (see [Native handlers](#native-handlers)). `schema = 1` keeps its meaning. A different integer fails with an explanatory error, never a bare parse failure |
| `name` | yes | Must equal the directory stem |
| `description` | yes | Becomes `org.opencontainers.image.description` |
| `[[hooks]]` | array | The declared handlers. Each is one entry; see below |

**A hook has no catalog-metadata surface.** `summary`, `keywords`,
`repository`, `deprecated`, and `replaced-by` are each a hard parse error
here (exit 65) — the strict schema means they fail loudly rather than
being silently dropped, which is the opposite of the skill/rule/agent
asymmetry. `description` is the only catalog-facing field a hook has, so
write it to carry the whole blurb.

Author in the **TOML 1.0-compatible subset** — unquoted dotted keys and
single-line inline tables only. Grim's own parser accepts more, but
`hook.toml` is a published format that third-party TOML 1.0 parsers read.

## The `[[hooks]]` Entry {#hooks-entry}

`[[hooks]]` is an array of tables because a pre/post pair sharing one
payload tree is the common case. One approval and one payload tree cover
every entry in the artifact.

| Field | Required | Notes |
|---|---|---|
| `id` | yes | Stable, unique within the artifact. **ASCII letters, digits, `_`, `-` and `.` only, max 128 bytes** — it reaches the audit trail as `<artifact>/<id>`, so it has to stay a single readable token |
| `event` | see [Events](#events) | A canonical event name. Omit it only when a `<vendor>.event` override stands alone |
| `tier` | yes | `observer`, `gatekeeper`, or `mutator` |
| `matcher` | no | Grim's own glob dialect — never a regex. Absent means every tool |
| `argv` **or** `command` | yes, exactly one, unless a `[hooks.<client>] handler` stands alone | The program to run. See [The Handler](#the-handler) |
| `timeout` | no | Seconds; **default 30, range 1 to 3600** — `grim build` refuses a value outside it with exit 65. The format names *grim* as the enforcer rather than the vendor, so the value means the same thing on every client and a vendor's own timeout is only a backstop. Hooks sharing a matcher register as one client entry timed at the longest of their timeouts; one tool call runs under the shortest of those entries less 0.5 s, so an observer that shares a gatekeeper's matcher never starves it |
| `payload` | no | `stdin` (default) or `file` |
| `policy` | no | Reserved. Stored unparsed and round-tripped, so a future policy vocabulary lands without invalidating your artifact |
| `<client>.<field>` | no | Per-vendor override tables — see [Vendor Overrides](#vendor-overrides) |

`payload = "stdin"` puts one JSON envelope object on the handler's stdin
and is the default for a reason: it is the only transport that avoids the
always-on metadata leaks (`/proc/<pid>/cmdline`, `/proc/<pid>/environ`,
crash dumps, CI logs). `payload = "file"` writes the envelope to a file
whose path is exported as `GRIM_HOOK_PAYLOAD` — an explicit opt-in for
envelopes that would overflow `ARG_MAX`, never a default. Never put a
secret in `argv` or in an environment variable your handler reads.

## Events

Canonical breadth is exactly **four** events, spelled Claude Code's way
because the survey found that spelling to be the de facto standard:

| Event | Meaning |
|---|---|
| `PreToolUse` | Before a tool call runs. A `mutator` may rewrite the tool input here |
| `PostToolUse` | After a tool call has run. A `mutator` may rewrite the tool result here |
| `SessionStart` | At session start |
| `Stop` | When the agent's turn stops |

There is no fifth canonical event, and there never will be one by
addition: every other vendor moment is reached natively through a
`<vendor>.event` key inside the entry.

A native event name is a letter followed by up to 63 letters, digits or
underscores, or `grim build` refuses it with exit 65. Grim keeps no table of a
client's events, so an unknown name warns once and registers as written. A hook
with no canonical `event` runs only on the clients that name one, and the others
decline it. At a native event grim composes no verdict. It writes the invoking
client's merged `vendor` object, and the last hook in run order wins per field.
Canonical members are dropped with a warning, and a `mutator` is declined. A
hook that sets both a canonical `event` and `<vendor>.event` fires at the native
event for that client.

The one canonical member a native event keeps is `context`. With no `vendor`
object it prints as plain stdout text. That is how a `WorktreeCreate` hook hands
Claude Code a directory.

**Never substitute a moment.** Relocating a `PreToolUse` gatekeeper onto
`PostToolUse` because the target client's `PreToolUse` declines it runs the
handler *after* the damage. Accept the decline instead.

## Tiers

> **A grim hook is workflow automation, never a security boundary.** A
> `gatekeeper` that does not fire — because the client never registered it or
> the workspace was not revisited after an upgrade — gives no opinion, and the
> tool call proceeds. Write a
> `gatekeeper` to catch mistakes, and never as the control that has to hold.
> For enforcement, use the client's managed settings.
>
> Grim's own failures are different from a handler's. The launcher never
> forges a verdict: when grim cannot read its dispatch table or write a
> gatekeeper's audit record, it exits non-zero (never `2`) and the **client's
> own policy** decides, so Copilot denies a failing `preToolUse` call where
> Claude Code and Codex show an error and proceed. A `gatekeeper` handler that
> crashes with no answer, times out, prints unparsable output or cannot be
> spawned is withheld the same way: the launcher exits `1`. A composed `deny`
> or `ask` from another gatekeeper is still emitted. An observer's or a
> mutator's own failure stays no opinion.

The tier is a **capability declaration**, and it is resolved per client. A
client that cannot honour a tier declines the `(hook, client)` pair — it is
never silently degraded into a weaker tier, because degrading a gatekeeper
into a logger would report it as installed while it can only watch.

| Tier | May do | Valid at |
|---|---|---|
| `observer` | Read the event; add `context` and a `user_message`, never a verdict, rewrite or stop | every event |
| `gatekeeper` | Return a verdict that blocks the operation | only events where some client can express a verdict |
| `mutator` | Rewrite the tool input, or the tool result | only `PreToolUse` (input) and `PostToolUse` (result) |

Both restrictions are enforced at `grim build`, and the messages name the
pair:

```
$ grim build ./hooks/meta-guard --kind hook
tier 'mutator' is not valid at event 'Stop'

$ grim build ./hooks/meta-guard --kind hook
tier 'gatekeeper' is not valid at event 'SessionStart'
```

An entry whose *only* moment is a `<vendor>.event` override has no
canonical event, so the table above cannot judge it. Such an entry may
declare `observer` or `gatekeeper` — `mutator` is refused outright,
because the tier is valid only at `PreToolUse` and `PostToolUse`:

```
hook 'native-only' declares tier 'mutator' on a native-only event: 'mutator' requires event = "PreToolUse" or "PostToolUse"
```

## Matchers

A `matcher` is an exact tool name, an `A|B` alternation, or a glob in grim's
own dialect. `*` matches any run of characters and `?` matches one. Grim
translates it into each target client's dialect at registration time. It is
**not a regex**, and the charset is an allowlist — `[A-Za-z0-9_*?./-|]`,
at most 256 bytes:

```
$ grim build ./hooks/meta-guard --kind hook
invalid matcher '^Bash$': expected only [A-Za-z0-9_*?./-|]

$ grim build ./hooks/meta-guard --kind hook
matcher of 257 bytes exceeds the 256-byte limit
```

An allowlist rather than a denylist of quotes and control characters is
deliberate: a denylist still admits bidi and homoglyph characters that let
a matcher spoof what an approval prompt displays.

A glob such as `mcp__github__*` selects one MCP server's tools. Grim
registers it as the anchored regex `^(?:mcp__github__.*)$`: per `|` branch, `.`
becomes `\.`, `*` becomes `.*` and `?` becomes `.`. An exact name, an
alternation and the whole-string `*` register as before, byte for byte. Grim's
launcher matches the glob itself, so the client's regex and the launcher select
the same tools.

Claude Code 2.1.335 and Codex 0.173.0 fired a `mcp__alpha__*` hook for one MCP
server's tools only, in a run on 2026-12-03. Codex names such a tool
`mcp__alpha__grim_status`. The other clients get the same regex and were not
run. Kiro registers no matcher for any form, and the launcher filters instead.

An **empty** matcher is refused at build, because Claude reads it as match-all
while Copilot rejects it outright. So is an empty `|` branch (`a||b`, or a
leading or trailing `|`), because a regex client reads it as match-everything.
Omit the key instead of writing `matcher = ""`.

```
$ grim build ./hooks/meta-guard --kind hook
invalid matcher 'a||b': an empty '|' branch matches every tool on a regex client
```

A client whose matcher cannot take the regex form declines the pair with
`MatcherNotLossless`. No client does today.

## The Handler

Exactly one of `argv` or `command`, and prefer `argv`. A client-run handler is
the one exception: see [Native handlers](#native-handlers).

```toml
argv    = ["sh", "${GRIM_HOOK_DIR}/guard.sh"]   # preferred: no shell, no quoting
command = "sh guard.sh"                          # single string handed to /bin/sh -c
```

`${GRIM_HOOK_DIR}` is exported as the artifact's own installed payload
directory, so it is how a handler names a file it shipped with.

Supplying **both** keys is refused, and this refusal earns its place:
without it the entry would parse cleanly with `argv` winning silently,
while a human reading the file bottom-up would believe `command` runs — a
shadow handler.

```
$ grim build ./hooks/meta-guard --kind hook
hook 'obs' declares both 'argv' and 'command'; exactly one of them is required

$ grim build ./hooks/meta-guard --kind hook
hook 'obs' declares no handler: set exactly one of 'argv' or 'command'
```

### Native handlers {#native-handlers}

A client can run a hook that is not a command. Declare it in that client's
table, in a manifest with `schema = 2`:

```toml
schema = 2
name   = "stop-review"
description = "Review before stop"

[[hooks]]
id    = "review"
event = "Stop"
tier  = "observer"

[hooks.claude]
handler = { type = "prompt", prompt = "Check that the tests ran before you stop." }
```

`type` is `prompt`, `agent`, `http` or `mcp_tool`. The rest is the client's own
shape, written as given. The element sits beside the entry's command in the same
event group and never enters `dispatch.json`.

An entry that uses `handler` needs `schema = 2`, with or without a command. A
grim that reads only `schema = 1` then refuses it instead of running the command
alone. `grim build` refuses these with exit 65:

- `type = "command"`, because a client-run command gets no payload directory,
  consent check or arming. Use `argv` or `command`.
- A `type` outside the four.
- A `mutator` with a handler.
- A handler in a manifest with `schema = 1`.

Types per client: Claude `http`, `mcp_tool`, `prompt`, `agent`. Codex `mcp_tool`.
Copilot `http` and `prompt`, with `prompt` at `SessionStart` only. Qoder `http`,
`prompt`, `agent`. Other clients decline the hook with
`<client> has no <type> hook handler`.

Grim marks its element and records a hash of it in
`$GRIM_HOME/hooks/native_elements/`, because Claude drops the marker when it
rewrites its settings. Grim does not re-check a handler when the client runs it.
The handler is part of the artifact the user consented to.

Claude Code 2.1.335 ran a `schema = 2` prompt handler at `Stop` and passed its
block reason to the model on 2026-12-03. Codex, Copilot and Qoder handlers are
documented, not verified. A grim 0.17.0 leaves a `schema = 2` hook `not-armed`
on `install` and refuses it on `build`.

## Writing the Handler {#writing-the-handler}

The manifest says what runs. This is what the program sees and prints; the
tables are in [the handler contract][handler-contract], so link them for the
I/O shapes, and confirm arming with `grim hook list` after installing.

- **In.** One JSON envelope on stdin: `schema`, `event`, `native_event`,
  `client`, `scope`, `hook` (`<artifact>/<id>`), `tier`, `cwd`,
  `session_id`, `correlation_id`, `tool` (`{name, input}`, or null for an
  event without a tool), `raw`, then `tool_result`, `tool_call_id`,
  `transcript_path`, `permission_mode`, `last_assistant_message`,
  `stop_hook_active` and `session_source`. Each of the last seven is the
  client's own value, or `null` when the client sent none. A shell command is at
  `tool.input.command`. Parse the envelope; never substring-search the raw
  bytes.
- **Out.** One JSON object on stdout, every member optional, unknown ones
  ignored: `decision` (`allow`, `deny`, `ask`, `none`; default `none`),
  `reason`, `context`, `updated_input` (a mutator at `PreToolUse`
  only), `updated_result` (a mutator at `PostToolUse` only), `user_message`, `stop` and `stop_reason`. Claude Code takes
  `user_message` and `stop` at every event. Codex and Qoder take
  `user_message` at every event, and so does Droid, which also takes `stop` at
  every event. Codex takes `stop` except at `PreToolUse`, and Qoder except at
  `SessionStart`. Copilot, Cursor, Junie, Antigravity, Gemini CLI and Kiro take
  neither. Grim drops a member with no client field, with a warning. Kiro
  answers `SessionStart` with plain text, so the launcher prints `context` as it
  is, with no trailing newline, and prints nothing without one.
- **`vendor` passes a client's own fields through.** `{"vendor": {"claude":
  {"hookSpecificOutput": {"sessionTitle": "…"}}}}` writes those fields into
  Claude's answer and no other client's. Objects of several hooks merge in run
  order, and the later hook wins. A path grim writes itself is dropped with a
  warning. A value that is not an object of objects rejects the answer. Only
  observers run at `SessionStart`. See [the vendor rules][handler-vendor].
- **A gatekeeper may answer a client verdict token.** It writes the client's own
  verdict path inside `vendor`, such as Claude's
  `hookSpecificOutput.permissionDecision` set to `defer`. Grim passes it only
  while no hook set a `decision`. A `decision` from any hook wins. A mutator or
  observer cannot carry a verdict.
- **`updated_result` rewrites what the model sees.** A string is the simple
  form. Claude Code takes the result only in the tool's own shape. When its
  `tool_response` is an object with a string `stdout`, grim sends that object
  with `stdout` replaced. An object goes through verbatim. Copilot takes text, so
  a non-string is written as JSON text. Codex has no field for it, so a
  `PostToolUse` mutator is declined there. Cursor takes it as
  `updated_mcp_tool_output`, for MCP tools only. Gemini CLI merges a rewritten
  `tool_input` rather than replacing it, so grim declines `updated_input` there;
  write the keys to change through `vendor` at
  `gemini.hookSpecificOutput.tool_input`, and use
  `gemini.hookSpecificOutput.tailToolCallRequest` to ask for a follow-up tool
  call. Qoder's MCP-only `updatedMCPToolOutput` is likewise reached through
  `vendor`. All of these are documented by the clients, not verified by a live
  run. See [the result rewrite
  rules][handler-result-rewrite].
- **Codex `Stop` takes no `context`.** Codex fails a `Stop` hook whose answer has
  any `hookSpecificOutput`, and its context field lives there. Grim drops the
  `context` with a warning.
- **`{}` is not `{"decision":"allow"}`.** `{}` is no opinion and the
  client's own approval flow runs. An explicit `allow` approves, and on
  Claude and Copilot skips the approval prompt. Empty or unparseable
  stdout is no opinion. Stdout is read up to a documented cap (see
  [the response rules][handler-response]); stderr is discarded.
- **Where it runs.** The working directory is the hook's own payload
  directory. A `matcher` is an exact name, `A|B` or a glob, never a regex.
  `argv` is exec form with `${GRIM_HOOK_DIR}` expanded by grim; `command`
  goes through `/bin/sh -c` (`cmd /C` on Windows). Grim also sets `GRIM_HOOK_SCHEMA`, `_EVENT`,
  `_CLIENT`, `_NAME`, `_TIER`, `_TOOL`, `_CWD`, `_DIR` and `_PAYLOAD`.
  Tool input never travels in the environment.
- **Tiers at runtime.** Mutators run first, in declaration order, each
  seeing the previous rewrite (at `PostToolUse` it arrives in `tool_result`).
  Gatekeepers judge the final input and the strictest verdict wins
  (`none` < `allow` < `ask` < `deny`). A `deny` at `PreToolUse` discards the
  input rewrite. At `PostToolUse` it keeps the result rewrite. Observers run last. Their `context` and
  `user_message` count, and every other member is ignored. A verdict or
  stop from an observer, or a rewrite from a non-mutator, is ignored with
  a warning.
- **Exit code and time.** The handler's exit code is **ignored** (a JSON
  answer counts whatever the status; a failed handler with no answer is no
  opinion). `timeout` has a default and
  a bounded range, and every hook matched for one tool call shares one
  budget derived from the shortest registered entry timeout; the values are
  in [the exit and timeout rules][handler-exit].
- **Per-client response shapes** are translated by grim. See
  [client translation][handler-translation] instead of hand-writing any.

A complete worked gatekeeper (approve safe commands, deny the rest) is the
[Agent Hooks guide][agent-hooks].

## The Payload-Not-Executable Trap {#payload-not-executable}

**This is the mistake to internalize.** A handler whose first token names a
file inside your payload tree is rejected at `grim build`:

```
$ grim build ./hooks/bad-guard --kind hook
hook 'direct-exec' runs the payload file './guard.sh' directly; a payload delivered
through a registry is not executable — name an interpreter instead, e.g.
argv = ["sh", "${GRIM_HOOK_DIR}/./guard.sh"]
$ echo $?
65
```

The reason is structural, not a policy choice: a payload fetched through an
OCI registry arrives mode `0o644`. The exec bit is never load-bearing for a
grim-delivered file, so a shell asked to `execve` your script would get
`EACCES` — at hook-fire time, on a consumer's machine, which is the worst
possible place to discover it. Failing at build on the publisher's machine
is the whole point.

So: **name the interpreter.**

```toml
argv = ["sh", "${GRIM_HOOK_DIR}/guard.sh"]        # correct
argv = ["python3", "${GRIM_HOOK_DIR}/guard.py"]   # correct
command = "./guard.sh"                             # refused, exit 65
argv = ["${GRIM_HOOK_DIR}/guard.sh"]               # refused, exit 65
```

Do not try to defeat the check by shipping the file with an exec bit set,
and do not `chmod +x` from a `SessionStart` hook. The check fires on the
first token whether it is written bare, `./`-prefixed, or
`${GRIM_HOOK_DIR}`-prefixed. A token that is absolute, or carries a `..`
component, is not payload-relative by definition and passes — that is an
interpreter path as far as this rule is concerned.

## Vendor Overrides

Per-client override tables are named for the client and captured verbatim:

```toml
[[hooks]]
id      = "obs"
event   = "Stop"
tier    = "observer"
argv    = ["sh", "${GRIM_HOOK_DIR}/log.sh"]

[hooks.claude]
timeout = 10
statusMessage = "checking"

[hooks.codex]
event = "PermissionRequest"   # a native-only moment, reached natively
```

Every key of a `[hooks.<client>]` table except `event` and `handler` is written
into that client's registration element, and into no other client's. Grim does
not check a key's name or value against the client. The author can set any
field the client reads, and the client decides what to do with an unknown one.
`timeout` is a positive integer in seconds for every client, and replaces the
element's timeout. Hooks with no fields share one element per matcher. A hook
with fields gets its own element, so on Codex only that hook asks for approval
again.

A key that grim writes itself is refused at `grim build` with exit 65. These
keys point the client at grim's launcher or mark the element as grim's:
`type`, `command`, `args`, `exec`, `bash`, `powershell`, `command_windows`,
`commandWindows`, `shell`, `matcher` and `hooks`. Some clients add their own:
Gemini `name`, Antigravity `grimoire`, Kiro `name`, `trigger`, `action` and
`enabled`, and Cursor `failClosed` on a gatekeeper. `async` or `asyncRewake`
set to `true` on a `gatekeeper` or `mutator` is refused too, because a
background run's output is never read and the verdict cannot reach the client.
A `mutator` with any field is declined, because two client-merged input
rewrites have no defined order.

Unknown top-level entry keys are *not* denied — the format has to
round-trip a `<vendor>.<field>` table and the reserved `policy` key through
a grim that does not understand them. What closes the hole instead is
validation: every client name grim supports is a reserved key, and a key
that is not one fails the build. A typo'd table name would otherwise
install a hook with none of its overrides:

```
$ grim build ./hooks/meta-guard --kind hook
key 'clod' is not a per-client override table: expected '<client>.<field>' naming a client grim supports
```

A vendor override reaches that vendor's own structured field or nothing —
it is never interpolated into a generated command string.

## Reserved Names

A hook's binding name becomes a directory under `$GRIM_HOME`, so it must be
a **plain artifact name** — lowercase alphanumerics with `.` or `-`
separators, and nothing else. A name carrying a path separator, a `..`
segment, or a drive letter is refused before anything is written.

On top of that, grim refuses the names it keeps under `$GRIM_HOME/hooks/`
outright: `bin`, `consent`, `dispatch.json`, `dispatch.json.lock`, `grim-hook`,
`grim-hook.exe`, `payload`, and `root-key`. `grim-hook` and `grim-hook.exe`
are the native launcher, and a binding under either name is refused at install
with cause `binding-name-reserved`. Each name is part of grim's own launcher
namespace, and a payload materialized over one would arm or disarm the
dispatcher itself.
`root-key` is the sharpest: it holds the machine's HMAC key, and a directory in
its place means no dispatch table can be written at all, so every hook on the
machine reports installed while nothing fires. `dispatch.json.lock` — the table's
advisory-lock sidecar — is the same failure with a warning attached, and it is
recoverable by uninstalling the offending artifact.

**The name rules are re-checked at install, not only at build.** `grim build`
refuses an unusable manifest `name`, but a hook published *before* that gate
existed carries one anyway, so the installer re-validates the installed
`hook.toml` and declines to arm rather than trusting the publisher. The warning
names the artifact and the reason:

```
WARN hook 'shell-guard' is not armed: its installed hook.toml does not satisfy the
     rules `grim build` enforces, so it was published without them: hook artifact
     name 'my_hook' is not usable: …
```

If you built a hook against an early build of this feature and it stops arming
with no config change on your side, this is why — rename the manifest `name` to a
plain name and republish. Nothing about the binding name in your `grimoire.toml`
needs to change.

If you are adding a file under `$GRIM_HOME/hooks/` in grim itself, add its name
to `RESERVED_ARTIFACT_NAMES` in the same change — unless the name is
unrepresentable as a binding name, which an underscore achieves (`hook_audit.jsonl`
and the transient `payload_<pid>_<slot>.json` envelopes are safe that way, not by
being reserved). This list has silently fallen behind the layout twice.

`hook_dispatch`'s `every_grim_owned_name_under_hooks_is_a_reserved_binding_name`
enforces it from the other side by listing the real directory after provoking
install's writes, so it catches a new file **that install writes** whether or not
anyone tells it about one. Its reach stops there: a file written by the runtime
path (the audit trail, a payload envelope) is invisible to it. Those names are
covered by a companion test,
`every_runtime_written_name_at_the_hooks_root_is_unusable_as_a_binding`, which
lists them one by one — so if you add a **new** runtime-side writer, add a row to
it, because neither test will catch you.

```
$ grim build ./hooks/bin --kind hook
hook artifact name 'bin' is reserved: 'bin' names part of grim's own hook launcher under $GRIM_HOME/hooks/ — rename the artifact
$ echo $?
65
```

The `payload` entry joined the set when the payload tree moved to
`$GRIM_HOME/hooks/payload/<workspace-key>/<name>/`; `root-key` joined it in
round 2 of review, having been missed when that file was added; `grim-hook` and
`grim-hook.exe` joined with the native launcher.

The reserved check is exact string equality against that list. `Bin` is
refused as well, but by the plain-name rule above — a plain name is
lowercase — so the two rules together leave no spelling that reaches the
launcher namespace. (No count is restated here on purpose: a second, stale
count 46 lines below the first is how this section last went wrong.)

Both rules are enforced at `grim build`, not only at install: a name every
consumer would refuse should not be publishable in the first place.

## Which Clients

Hooks are the narrowest kind grim publishes. Ten of nineteen clients name a
hook registration surface: **Claude**, **Codex**, **Copilot**, **Qoder**,
**Droid**, **Cursor**, **Junie**, **Antigravity**, **Gemini CLI** and **Kiro**.
The last six arm at global scope only, and each is documented, not verified,
because none is installed on the test host. Antigravity's `Stop` keeps the agent
running on `decision: "continue"`, so a deny is written as `continue`. A
launcher failure at Gemini's `AfterAgent` can make the client retry in a loop,
and Kiro may block a tool when the launcher fails at `PreToolUse`. Only Claude and
Qoder host one at *project* scope, in a local file git ignores
(`.claude/settings.local.json`, `.qoder/settings.local.json`), and grim adds
that file to `.git/info/exclude`. Codex's and Copilot's project registration
files are tracked repository files, so grim writes those two at global scope
only. Qoder declines a `PreToolUse` `mutator` at every scope. Its hook schema
has no input rewrite field, so that entry is `declined`, never degraded. A
`PostToolUse` result rewrite follows its documentation and was not run.
Qoder's registration is unverified at both scopes: no Qoder hook has been seen
firing from a grim registration yet. A `gatekeeper` at `Stop` declines on Qoder, because its CLI and SDK
documentation disagree on the blocking token (`deny` or `block`) and no run has
settled it. Every
other client declines hooks. Hooks arm on Linux and macOS. On Windows they arm
for Claude only, and every other client reports `not-armed` with cause
`platform-unsupported`.

Copilot's hooks cover `PreToolUse`, `PostToolUse`, `SessionStart` and `Stop`.
Grim registers the PascalCase names, which Copilot documents as aliases. The
`Stop` verdict (`decision` `block` or `allow`) is documented too. Both are read
from CLI 1.0.119 and not run, because Copilot is not installed on the test
host. A Copilot hook fails closed at `PreToolUse` on a non-zero exit only. Its
documentation lets a timed-out hook proceed, even there. A `gatekeeper` at `PostToolUse` is declined there (no verdict channel). A
`mutator` on its shell tool registers, and Copilot's transcript still shows the
original command while the rewritten one runs. An input rewrite uses
`hookSpecificOutput.updatedInput`, and a `PostToolUse` result rewrite uses
`modifiedResult`. GitHub's Copilot **cloud agent** is
deliberately excluded: it reads `.github/hooks/*.json` from the pushed
branch, which would put an armable file in the repository, so no hook runs
there ([why][copilot-cloud]). Codex's arming is global-scope only
([global-only clients][global-only]). Run `grim hook list` (the JSON
`arming` array) to see per-client declines instead of guessing. Event
tables: [Copilot][gap-copilot], [Codex][gap-codex], [Qoder][gap-qoder].

Treat the [enforced matrix][clients] as authoritative. Design for the
decline: a hook whose value depends on firing everywhere is the wrong
artifact, and a skill reaches clients a hook never will.

## Publishing

- **A hook has no local-path source.** The config parser rejects a path
  value under `[hooks]`, and there is no dev-install for the kind — a
  dev-install's source is a working-tree path, and the natural "edit in
  the repo, re-install" loop would put something armable inside a
  repository. The loop is `grim build` → `grim release` (a local registry
  is fine for iterating) → `grim add` from that reference.
- **A hook can be a bundle member.** Add a `[hooks]` table to the bundle
  `.toml` alongside `[skills]`, `[rules]`, and `[agents]`:

  ```toml
  [hooks]
  shell-guard = "ghcr.io/acme/hooks/shell-guard:1"
  ```

  Members sort on the wire by kind, in the order skill, rule, agent, mcp,
  hook, settings, mod, then by name, so a mod member sorts last. Adding the
  table to an existing bundle places the hooks before any settings or mod
  member and after every other member, and leaves each other member's entry
  byte-identical. As with the other member tables, a value
  may be deployment-relative (`./hooks/shell-guard:1`) — that still names
  a registry reference, resolved against the bundle's own directory, not a
  local path.

  **Membership declares; it never arms.** A bundle-delivered hook lands in
  the lock with the bundle as its provenance and its *own* digest-pinned
  source, then faces the identical install-time gate a directly declared
  hook faces — the feature flag first, then the consumer's workspace
  consent. There is no per-hook approval anywhere in the design: consent is
  asked once per workspace and covers the hook set that workspace declares.
  `grim add <bundle>` records the **resolved** member set, ahead of its
  install, so a bundle that later gains a hook member drifts and re-asks
  rather than arming silently;
  packaging a hook inside a bundle is not a way around the gate.
- **`publish.toml` has a `[hooks]` table**, and its conventional source
  path is `hooks/<name>/` (a directory, matching the artifact shape).
  Batch publish releases hooks after `mcp` and before `bundles`.
- Everything else is ordinary: cascade tags, the immutability gate,
  `--git` provenance, and the description companion all behave exactly as
  they do for the other kinds — see
  [release-checklist.md](release-checklist.md).

## Requires

`hook.toml` can carry `[requires.<table>]` tables (`skills`, `rules`,
`agents`, `mcp`, `hooks`, `bundles`) that name artifacts the hook needs.
Installing the hook installs them; its arming gates are unchanged, and
`grim add <hook>` consents to that hook and the hooks it newly reaches, ahead
of the install and only through edges the run resolved. Offline an edge counts
only where the manifest the local store holds for its parent lists it. Needs
grim 0.16.0 or later; see
[Declaring Dependencies](../SKILL.md#declaring-dependencies).

## Validation Pitfalls

Every row below fails `grim build` with **exit 65**.

| Pitfall | Message you get |
|---|---|
| Handler names a file the ignore rules exclude (`*~`, `.venv/`, `node_modules/`, a `.grimignore` line) | `hook 'guard' references '.venv/lib/dep.py', which the ignore rules exclude (built-in defaults or .grimignore), so it would not be packed` |
| Handler's first token is a payload file | `runs the payload file … directly; a payload delivered through a registry is not executable` |
| `summary` / `keywords` / `repository` at top level | `unknown field 'summary', expected one of 'schema', 'name', 'description', 'hooks'` |
| `name` ≠ directory stem | `hook manifest name 'other-name' must equal the directory stem 'meta-guard'` |
| Artifact named `bin`, `consent`, `dispatch.json`, `dispatch.json.lock`, `grim-hook`, `grim-hook.exe`, `payload` or `root-key` | `hook artifact name 'bin' is reserved: 'bin' names part of grim's own hook launcher under $GRIM_HOME/hooks/ — rename the artifact` |
| Artifact name is not a plain name (`my_hook`, `MyHook`) | `hook artifact name 'my_hook' is not usable: skill name 'my_hook' must contain only lowercase letters, digits, hyphens, and periods` |
| `id` outside the charset, or over 128 bytes | `invalid hook id 'log:tool/call': expected only ASCII letters, digits, '_', '-' and '.'` |
| Two entries sharing an `id` | `duplicate hook id 'obs'` |
| Both `argv` and `command` | `declares both 'argv' and 'command'; exactly one of them is required` |
| Neither `argv` nor `command` | `declares no handler: set exactly one of 'argv' or 'command'` |
| `argv` or `command` of the wrong type | `sets 'argv' to the wrong type: 'argv' must be an array of strings` (or `'command' must be a string`), exit 65 |
| No `event` and no `<vendor>.event` | `declares no event: set 'event' or a single '<vendor>.event' override` |
| `mutator` at `SessionStart` or `Stop` | `tier 'mutator' is not valid at event 'Stop'` |
| `gatekeeper` on a verdictless event | `tier 'gatekeeper' is not valid at event 'SessionStart'` |
| `mutator` on a native-only moment | `declares tier 'mutator' on a native-only event: 'mutator' requires event = "PreToolUse" or "PostToolUse"` |
| An empty `\|` branch in `matcher` | `invalid matcher 'a||b': an empty '|' branch matches every tool on a regex client` |
| Regex or other stray characters in `matcher` | `invalid matcher '^Bash$': expected only [A-Za-z0-9_*?./-\|]` |
| `matcher` over 256 bytes | `matcher of 257 bytes exceeds the 256-byte limit` |
| `matcher = ""` | `an empty matcher is ambiguous across clients; omit 'matcher' to match every tool` |
| `timeout` outside 1 to 3600 seconds | `hook 'guard' declares timeout = 0; it must be between 1 and 3600 seconds` |
| Override table named for something that is not a client | `key 'clod' is not a per-client override table` |
| `schema` grim does not know | `hook manifest schema version 3 is not supported (this grim understands up to 2)` |

## Further Reading

- `grim schema --kind hook` — the authoritative `hook.toml` shape, carrying
  grim's own doc comments for every event, tier, and field. Bind it in your
  editor before writing the manifest.
- [Client Compatibility][clients] — the enforced per-client matrix.
- [Hooks: handler contract][handler-contract] — envelope, environment,
  response, tiers, exit code and per-client translation tables.
- [Agent Hooks guide][agent-hooks] — a worked approve-safe-commands
  gatekeeper, from authoring to publishing.
- [release-checklist.md](release-checklist.md) — pre-release gates and the
  exit-65 triage table.
- [../SKILL.md#hooks-ship-disarmed](../SKILL.md#hooks-ship-disarmed) — the
  gate model, stated once.

[clients]: https://grimoire.rs/clients.html
[handler-contract]: https://grimoire.rs/hooks.html#handler-contract
[handler-response]: https://grimoire.rs/hooks.html#handler-response
[handler-vendor]: https://grimoire.rs/hooks.html#handler-vendor
[handler-result-rewrite]: https://grimoire.rs/hooks.html#handler-result-rewrite
[handler-exit]: https://grimoire.rs/hooks.html#handler-exit
[handler-translation]: https://grimoire.rs/hooks.html#handler-translation
[agent-hooks]: https://grimoire.rs/guides/agent-hooks.html
[copilot-cloud]: https://grimoire.rs/hooks.html#copilot-cloud-agent
[global-only]: https://grimoire.rs/hooks.html#global-only
[gap-copilot]: https://grimoire.rs/clients.html#gap-copilot-hooks
[gap-codex]: https://grimoire.rs/clients.html#gap-codex-hooks
[gap-qoder]: https://grimoire.rs/clients.html#gap-qoder-hooks
