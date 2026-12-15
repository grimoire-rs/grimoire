---
title: "Upgrading"
description: "CHANGELOG.md lists every change, one line per commit — this page covers upgrading grim itself version to version."
---
<!-- doc_type: troubleshooting -->

[`CHANGELOG.md`][changelog] lists every change, one line per commit. This page
carries the ones that need more than a line: a behaviour you will notice on
the first command after an upgrade, and what to do about it.

Almost nothing here is a breaking change. Grimoire is [stabilizing toward
1.0][stability] and evolution is additive-only — but "additive" is a statement
about contracts, not about what you *see*, and every one of these is visible
enough to look like a bug if you meet it cold. The one exception is
[`GRIM_RATING_HOST`](#rating-host), removed before the 1.0 freeze takes
effect and called out as breaking where it appears. Three more are what grim
0.16.0 packs for a [rule][ref-rule-support-dir] and an [agent][ref-agent-companions],
and which [logo][ref-logo-svg] a package publishes.
Two more arrived in 0.17.0: the [consent record is asked again](#consent-reask),
and [a skill can no longer carry a Claude plugin manifest](#skill-plugin-manifest).
Four more arrived in 0.17.2. [Consent moved to `grim consent`](#hooks-consent-command),
and [a top-level agent key that runs commands needs consent](#upgrade-agent-keys)
on Claude Code and Qoder, a security tightening. [Native keys and OpenCode
permissions](#upgrade-native-keys) add a derived `permission` block, and
[the TUI shows a bundle's update on the bundle row](#tui-bundle-row).
After 0.17.2, [OpenCode agents install in the V2 format](#upgrade-opencode-v2-agents)
by default, which OpenCode 1.x ignores.

## OpenCode agents install in the V2 format {#upgrade-opencode-v2-agents}

After 0.17.2, grim writes OpenCode agents in OpenCode's V2 frontmatter format
by default. Before, it wrote the V1 format. OpenCode 1.x ignores the V2 format,
so on 1.x an agent that installs with the new default runs without its
permissions: a derived `permissions` key reaches 1.x as a model option and
restricts nothing. OpenCode 2.x reads it. Kilo is unchanged and still gets the
`permission` block.

If you run OpenCode 1.x, pin the earlier format:

```sh
grim config set options.vendors.opencode.format v1
```

`v1` keeps the previous output byte for byte. `v2` keeps the new format and
silences the warning below. Leave the key unset to follow the newest format grim
renders, which a later release may move again. See [the `format`
key](./configuration.md#options-vendors).

### It acts at the next materialization {#upgrade-opencode-v2-materialization}

An installed agent keeps its bytes, and `grim status` reads it `installed`,
until grim next writes it. That is `grim update <name>` after the publisher
releases a new version, or removing the file and running `grim install`, as for
the [derived block](#upgrade-derived-permission). Set `format` before that
happens if you run 1.x.

### One warning per run {#upgrade-opencode-v2-warning}

While `format` is unset, a run that writes an OpenCode agent with a
`permissions` list prints this once:

```text
OpenCode agents are written in the V2 format, which OpenCode 1.x ignores: on 1.x they run without their permissions. Set options.vendors.opencode.format to "v1" for a 1.x client, or to "v2" to silence this warning
```

It changes no exit code. Setting `format` to either value ends it.

### Fields the V2 format leaves out {#upgrade-opencode-v2-fields}

- `opencode.disable` is written as `disabled`.
- `opencode.temperature`, `opencode.top-p` and `opencode.prompt` are left out,
  each with a warning.
- An `opencode.color` that is not `#RRGGBB` is dropped with a warning.
- The V2 list has no `list`, `lsp` or `doom_loop` action. A listed `LSP` tool
  warns, and so does `LS` without `Read`.

An agent with a native key under a V1-only field (`permission`, `tools`,
`temperature`, `top_p`, `prompt`, `disable`, `maxSteps` or `options`) is written
in the V1 format, with a warning, so `native.opencode.permission.<key>` keeps
working as before. The [agents page](./agents.md#derived-permission-v2) has the
full mapping. An older grim exits `78` on a `format` key, so set it in the
global config only once no older grim runs.

One more arrived in 0.17.3: [work grim could never do no longer shows as
missing or pending](#unwritable-pending).

## Work grim could never do no longer shows as missing or pending {#unwritable-pending}

Since 0.17.3, three status values stop reporting work that `grim install`
cannot do. Nothing else changes: no JSON key, no new value, no exit code.

- A row an install already ran for reads `installed` in `grim status` when its
  record holds zero outputs, because no selected client can host its kind. It
  read `missing` before. A rule in a project with no detected client is one
  case, and a rule in a Codex-only project is another. `outputs` stays `[]`. A
  row with no install record, or whose recorded file is gone, still reads
  `missing`.
- `outputs_pending` on a hook row leaves out a client while the install gate
  refuses the hook: `feature-flag-off`, `workspace-not-consented`,
  `consent-drifted`, `insecure-transport` or `binding-name-reserved`. The
  client is listed again once the gate clears, until `grim install` runs.
- A bundle badge in `grim search --format json`, the MCP `grim_search` tool and
  the TUI no longer reads `pending` for three kinds of member. They are a
  member no selected client can host, a hook member the install gate refuses,
  and a settings member that reads `gated` or `not-armed`. Such a bundle reads
  `installed`.

A script that matched `missing` or `pending` on these rows sees
`installed`, or an empty `outputs_pending`, from 0.17.3. A gated hook member keeps its own
`not-installed` badge in search and the TUI, and `grim status` names the gate.

## The TUI shows a bundle's update on the bundle row {#tui-bundle-row}

Since 0.17.2, in `grim tui`, a member that only a bundle provides keeps `via-bundle` when a
newer pin exists, and the declared bundle row reads `outdated` instead. The
bundle row also reads `outdated` when the bundle's own tag moved. A member
that is also declared directly still reads `outdated` itself.

`u` on a bundle row now updates the bundle and its own members, like
`grim update <bundle> <member>…`. It does not move a dependency a member
requires. The CLI is unchanged.

## Hooks since 0.17.1 {#hooks-after-0-17}

Hook behaviour that you may notice after upgrading from grim 0.17.0. The
[consent move](#hooks-consent-command) arrived in 0.17.2 and covers settings and
mods too. Hooks are [experimental](./stability.md#unstable), so these can still
move.

### A Codex deny blocks the tool call {#hooks-codex-deny-blocks}

Codex ran a tool call that a hook denied, because grim wrote the deny reason
only to the top-level `reason` member. Grim also writes it to
`hookSpecificOutput.permissionDecisionReason`, and Codex blocks the call.

A hook that denied calls on Codex and never took effect starts to take
effect after the next `grim install`, which rewrites the launcher. Check that a
deny gatekeeper blocks only what you meant it to. Downgrading to 0.17.0
brings the old behaviour back.

A deny with a blank reason (empty or only whitespace) let the command run on
Codex. Since 0.17.1 it blocks, with the reason `denied by grim hook <id>`.

### Codex allow, ask and Stop answers changed {#hooks-codex-answers}

Codex 0.173.0 rejects part of what grim 0.17.0 wrote, and grim writes
different answers after upgrading.

- An `allow` with no `updated_input` writes no verdict and one warning. It no
  longer writes `approve`, which Codex rejected. The call then follows Codex's
  own approval flow.
- An `ask` is written as a deny with the reason. Before, the hook failed and the
  call ran.
- A `Stop` answer carries no `hookSpecificOutput`, because Codex fails the hook
  on any member of it. A `Stop` `context` for Codex is dropped with a warning.

A gatekeeper that asked on Codex blocks the call after the upgrade. Change it
to `deny` or `allow` if you meant one of those. A new cause, `client-hooks-disabled`, shows
when Codex's `config.toml` sets `[features] hooks = false`.

### An approved Codex hook reads as armed {#hooks-codex-approval-read}

`grim hook list` and `grim status` showed every Codex hook as `untrusted` with
cause `client-trust-pending`, even after you approved it in `/hooks`. Grim
reads Codex's approval record in `$CODEX_HOME/config.toml` and shows no cause
for a hook Codex approved.

A hook you approved before upgrading changes its report on the first command
after the upgrade. A hook whose command changed since the approval still reads
`client-trust-pending`. If grim cannot read the record, the cause stays and one
warning prints per run. Grim never writes the record.

### An observer's context reaches the model {#hooks-observer-context}

Grim used to discard everything an `observer` hook answered. An observer's
`context` and `user_message` reach the client, in run order after the
mutators and gatekeepers. At `SessionStart` that puts the context into the
model's prompt.

An observer that printed a `context` or `user_message` all along, and never
saw it used, starts to have it used after the next `grim install`. Check what
your observers print. The first-party `tool-call-logger` prints `{}` and does
not change. Downgrading to 0.17.0 brings the old behaviour back.

### A vendor field needs this launcher {#hooks-vendor-field}

A handler can return a `vendor` member, and grim writes it into one client's
answer. Only a launcher from this version reads it. A launcher from 0.17.0
ignores the member, and the client gets the answer without those fields.

`grim install` replaces the launcher with the version of the grim that runs it.
Run one grim version per `GRIM_HOME`, and check `launcher.state` in
`grim hook list` after a downgrade.

### A result rewrite needs this launcher {#hooks-result-rewrite-launcher}

A `mutator` hook can rewrite a tool result at `PostToolUse` with
`updated_result`. A launcher from 0.17.0 runs such a hook and ignores the
member, so the redaction does not apply and nothing reports it.

`grim install` writes the launcher of the grim that runs it. A 0.17.0 install on
the same `GRIM_HOME` puts the old launcher back. Run one grim version per
`GRIM_HOME`, and check `launcher.state` in `grim hook list` and `grim status`
after a downgrade.

On Codex, a `PostToolUse` mutator is not registered, because Codex has no field
for a rewritten result. `grim status` reports it `not-registered`.

### Glob matchers register, and an empty branch is refused {#hooks-glob-matchers}

A `matcher` with `*` or `?`, such as `mcp__github__*`, used to decline the hook
on every client. Since 0.17.1 it registers, as an anchored regular expression in the
client's matcher field. A hook that declared one starts to arm on the next
`grim install`. On Codex, the new matcher is a new registered hook, so Codex
asks for approval again.

Since 0.17.1, `grim build` refuses a matcher with an empty `|` branch (`a||b`, or a
leading or trailing `|`) with exit code 65. A regex client reads that branch as
match-everything. Remove the empty branch.

A 0.17.0 grim built such a matcher
with exit 0 but never armed it: install declined that entry on every client and
armed its sibling entries. A published artifact that carries one keeps declining
that entry per client. A 0.17.0 grim declines a glob matcher, so after a
downgrade the hook reads `not-registered`.

### A mutator on a shell command registers {#hooks-shell-mutator}

A `mutator` hook whose matcher selects `Bash`, or matches every tool, used to
decline on every client. Since 0.17.1 it registers on Claude Code, Codex and
Copilot, and its `updated_input` rewrites the shell command the client runs.
Qoder still declines it. A hook that declined all along starts to arm on the
next `grim install`.

A newly armed mutator with a longer `timeout` lengthens the registered element
it shares with other hooks on the same matcher. On Codex that element is a new
command, so Codex asks you to approve it again. A 0.17.0 grim still declines
such a hook, so after a downgrade it reads `not-registered`.

### A client override reaches the client {#hooks-client-overrides}

A `[hooks.<client>]` table in an existing `hook.toml`, such as `timeout = 10`,
was read and never written to the client. Since 0.17.1 grim writes every key of
the table except `event` and `handler` into that client's registration. A hook
that declared an override starts to use it on the next `grim install`.

Check the tables of the hooks you publish and install. A key grim writes itself,
such as `command`, fails `grim build` with exit code 65. On Codex, an
element that carries fields is a new command, so Codex asks for approval again
for those hooks and no others. Hooks with no override are unchanged. See
[client overrides](./hooks.md#client-overrides).

### A downgrade runs a hook with fields twice {#hooks-downgrade-partition}

After a downgrade to 0.17.0, an `install` keeps the element and rows of a hook
that carries fields, and also folds that hook into the base root. The hook then
runs twice for each event, until the grim you downgraded from runs `grim install`
again and converges.

Run one grim version per `GRIM_HOME`. The 0.17.0 launcher handles the extra root
as any other root, so no hook runs wrongly. It runs twice.

### A hook can run at a client's own event {#hooks-native-events}

A `[hooks.<client>]` table with an `event` key names the event the hook fires at
for that client. In 0.17.0, a manifest with a canonical `event` and such a key
armed that client at the canonical event. Since 0.17.1 it arms at the native
event on the next `grim install`. A hook that declared
`event = "PermissionRequest"` for Codex starts to fire there, and no longer at
its canonical event. Check the `event` keys in the hooks you publish. See
[native events](./hooks.md#native-events).

Mixed versions differ. A 0.17.0 `install` drops the native-event rows it
converges, so such a hook runs at its canonical event. A 0.17.0 launcher skips a
native-event row and exits `0` until a grim at 0.17.1 or above runs `grim install` and
writes its launcher. Run one grim version per `GRIM_HOME`.

A hook at a native event that sets only `context` printed nothing in 0.17.0. After
0.17.0 grim prints the text to stdout, so check such a hook before you upgrade.

### A hook can declare a client-run handler {#hooks-native-handlers}

A hook can declare a handler the client runs itself, such as a prompt, in a
manifest with `schema = 2`. A hook with `schema = 1` reads as before. See
[client-run handlers](./hooks.md#native-handlers).

Mixed versions differ. A 0.17.0 `grim install` of a `schema = 2` manifest exits
`0` with a warning and leaves the hook `not-armed`. A 0.17.0 `grim build` refuses
it with exit code `65`. A 0.17.0 `install` also removes the native-handler
elements a later grim wrote, so the handler stops running until that grim
installs again. Run one grim version per `GRIM_HOME`.

Grim keeps a record of those elements in `$GRIM_HOME/hooks/native_elements/`, so
it still recognises an element after Claude drops grim's marker.

### Hooks arm on six more clients {#hooks-six-clients}

A host with Droid, Cursor, Junie, Antigravity, Gemini CLI or Kiro gets hook
registrations on the next `grim install`, at global scope. Before, grim declined
hooks for these clients. A hook you already declared and consented to now arms
there, and `grim status` and `grim hook list` report the new outputs. These
clients are documented, not verified: none was installed on the test host. A
project install writes nothing for them and says the client hosts hooks at
global scope only. To keep a hook off one of them, leave that client out of
`[options].clients`.

A downgrade to 0.17.0 leaves those registrations in place. The 0.17.0 launcher
exits `0` and prints nothing for these six clients, so a gatekeeper on them is
not enforced while it is installed. Run one grim version per `GRIM_HOME`.

### A hook's message and stop request reach the client {#hooks-message-stop}

A hook can return `user_message` and `stop`. Grim 0.17.0 dropped both with a
warning. Later versions write `user_message` as `systemMessage`. A `stop` from a
gatekeeper or a mutator ends the client's run, and `stop_reason` is its text.
The client must have a field for the answer, as the [response
members](./hooks.md#handler-response) list.

A hook that already returned these members takes effect after the next
`grim install`, which rewrites the launcher. Check that none of them stops a run
you did not mean to stop. An observer's `stop` stays ignored, with a warning.
Downgrading to 0.17.0 brings the drop back.

### The Codex Hook cell reads degraded {#hooks-codex-cell}

The Codex Hook cell in the [clients matrix](./clients.md) moves from native to
degraded. Codex has no field for a rewritten tool result, so a `PostToolUse`
mutator is declined there. Hooks that rewrite only a tool's input are not
affected.

### Consent moved to `grim consent` {#hooks-consent-command}

Since 0.17.2, `grim hook allow` and `grim hook revoke` are
[`grim consent allow` and `grim consent revoke`][commands-consent], and
`grim hook` keeps only `grim hook list`. The verbs cover the hooks, settings and
mods the workspace declares. The consent record, the report JSON and the exit codes did
not change, and `grim consent` no longer works as an alias of `grim hook`.

**What you will see.** `grim hook allow`, `grim hook revoke`, `grim hook deny`
and `grim consent list` do nothing and exit **64**. The error names the new
command, `` `grim hook allow` moved to `grim consent allow` `` for one, and
`` `grim consent list` moved to `grim hook list` `` for the listing. They are
hidden from `--help` and go away with 1.0.0.

A script or a CI step that calls the old spelling fails until you switch it.
Downgrading brings the old spelling back.

## Native keys and OpenCode permissions {#upgrade-native-keys}

Since 0.17.2, authors can set any harness field with a [native
key](./vendor-metadata.md#native-keys). OpenCode and Kilo agents get a
`permission` block derived from `tools`. Almost none of it changes what you have
installed. Three things you may notice are below. [Stability](./stability.md#unstable-native-keys)
lists the surface that stays Unstable.

### The derived block appears at the next materialization {#upgrade-derived-permission}

An OpenCode or Kilo agent that sets `tools` used to install without any limit,
because both clients ignore `tools`. It now installs with a
[derived `permission` block](./agents.md#derived-permission) that denies every
tool you did not list. An agent that relied on the missing limit loses the tools
it never named.

Grim does not rewrite an intact file on `grim install`. The block reaches an
installed agent at its next materialization, which is one of these:

- `grim update <name>` after the publisher releases a new version,
- removing the installed file and running `grim install`, which rewrites it from
  the current grim, and `grim status` then reads it as installed.

There is no single command that re-materializes every intact output. `--force`
rewrites only files that drifted. The route works per output file, so refresh the
OpenCode file and the Kilo file separately.

To keep an agent as it was, turn the derivation off before that happens:

```sh
grim config set options.vendors.opencode.derive_permission false
grim config set options.vendors.kilo.derive_permission false
```

The opt-out acts at the same materialization. The block also sets
`question: allow`, which widens OpenCode's default for an agent run as the
primary. The [agents page](./agents.md#derived-permission) says why.

Agents with `tools` also draw new build and install warnings on clients that
cannot enforce the list. They change no exit code. See [Tool limits per
client](./agents.md#tool-limits).

### Two build and upgrade residuals {#upgrade-native-residuals}

Both follow from adding the native lane to a grammar that was free text.

- `grim build`, `grim release` and `grim publish` now exit `65` on a source with
  an invalid `native.<client>` key, for example `native.opencode: x`, which has no
  field. A key that was plain metadata before can now fail the build. Rename it or
  write it with a field after `native.<client>.`.
- A locked path source, or a dev install, whose `metadata` holds plain
  `native.<client>.<path>` keys has no feature token to say they are plain. On
  upgrade grim reads them as native keys, so they render into the client file or
  fail the build with the exit above. A registry package keeps its keys plain until
  its publisher rebuilds it.

A grim older than 0.17.2 refuses a registry package that carries the
`native-keys` token, with exit `65` and a message to update grim. Packages
without a native key are unaffected.

## A top-level agent key that runs commands needs consent {#upgrade-agent-keys}

Claude Code and Qoder agents install any top-level frontmatter key grim does not
model, as written. A `hooks:` or `mcpServers:` mapping in an agent therefore ran
commands in your client the moment the file landed. Since 0.17.2 grim
**gates** that: this is a security tightening, and an agent that installed before
may now be skipped for those two clients.

Which keys are affected:

- `hooks` and `mcpServers`, and any key that runs commands,
- `permissionMode: bypassPermissions`,
- any key grim has not classified.

A known harmless key such as `color` or `effort` installs as before, and so does
every agent for any other client. The next `grim install` skips an affected agent
for Claude Code and Qoder with a warning, and removes the file it wrote earlier
unless you edited it. The row stays `installed` for the other clients, and the
skip shows in [`clients_skipped`](./json-interface.md#clients-skipped).

Pick one step to restore it:

1. Turn the flag on and consent to the workspace:

   ```sh
   grim config set options.experimental.native_keys true
   grim consent allow
   ```

2. In CI, where there is no record, pass the answer for one run, after turning
   the flag on: `grim install --trust-workspace`.
3. Remove the key from the agent source, release it again, and update.

To catch the skip in a pipeline, assert that no row of `grim install --format json`
carries a non-empty `clients_skipped`. The CI answer is [`--trust-workspace`](./hooks.md#trust-flags).
A grim older than 0.17.2 still installs such an agent unchanged, because a
verbatim key carries no feature token.

## A publish with a pinned entry plans first {#publish-pinned-plan}

Since 0.17.1, a `grim publish` run with at least one `pin = true` entry plans
every entry without pushing, then pushes only when every entry planned. A
pinned entry pins a member of the same manifest to the digest the run
pushes for it.

**What you will see.** A run that used to push its members and then fail on the
pinned entry pushes nothing. Its report reads `dry-run` or `skipped` for
the entries that planned and `failed` for the one that did not. A `--dry-run`
that exited `79` for a new member of the same manifest exits `0`.

The extra pass costs one more pack, git provenance read and set of registry
reads per entry, and a warning that planning emits prints twice. A manifest
with no pinned entry is unchanged. A pinned entry whose member tag is neither
written by the run nor on the registry still exits `79`, before any push.
See [pinned members](./publishing.md#pin).

## A pinned range tag freezes the release `grim lock` picks {#pin-range-claim}

Since 0.17.1, `grim release --pin` (or `pin = true`) resolves a
[`requires`](./artifacts.md#requires) tag shaped like a version, such as
`shared:2.1`, through its [claim](./artifacts.md#what-the-tag-claims) and
freezes the release [`grim lock`](./commands.md#lock) selects for it. Before, it
froze the manifest the literal tag `2.1` named.

**What you will see.** A re-release of an artifact pinned from a range tag can
freeze a different digest than before: the newest release the claim allows,
where it froze the older one the literal tag named. A claim that no release
meets now exits `79`, as `grim lock` does, instead of freezing the literal tag.
Bundle members, a tag that is not a version (a channel such as `stable`) and an
entry already pinned by digest are unchanged. See
[publishing dependencies](./publishing.md#requires).

## Global Claude hooks need Claude Code 2.1.139 {#claude-hooks-exec-form}

Since 0.17.1, grim registers Claude Code's global hooks on Linux and macOS
with a `command` and `args` instead of one command string. Claude Code knows
`args` since 2.1.139. An older Claude Code runs the launcher with no operands,
so the hooks do not run, gatekeepers included, until you update Claude Code.
Project-scope hooks are unaffected. The same release also reduces duplicate
`grim-hook` entries in Claude's `settings.json` to one on the next `grim
install`, `grim update` or `grim uninstall`.

## Consent is asked again once per workspace {#consent-reask}

The workspace consent record moved from `$GRIM_HOME/hooks/consent/` to
`$GRIM_HOME/consent/`, one record for every gated kind. Its entries lose their
kind prefix. A hook entry stays `<binding>@<registry>/<repository>`, and a
settings entry loses its `settings:` prefix.

**What you will see.** The first `grim install` in each workspace after the
upgrade asks for consent again, because grim never reads the old record. With
no terminal, hooks and settings read `gated` with the cause
`workspace-not-consented`.

A persistent machine that runs grim non-interactively loses the grant it held.
Pass `--trust-workspace` on that run, or run `grim consent allow` once. A fresh
CI environment held no stored record, so it is unaffected.

On every write and every revoke, grim deletes the old record when its
`workspace` field names the current workspace. A revoke therefore reaches an
older grim too. The reverse does not hold: an older grim's `grim hook revoke`
never removes the new record. Revoke with the grim that granted.

## Mods need grim 0.17.0 {#upgrade-mods}

The experimental [`mod` kind][mods] ships in grim 0.17.0 behind
`[options.experimental] mods`. A project that declares no mod is unchanged,
apart from `serves: null` on every `status`, `describe` and `search` item. An
older grim fails closed on a mod project, as the
[forward compatibility table][stability-forward-compat] lists.

Two rules keep a mixed team working:

- Add the `[options.vendors.opencode] plugin_api` key to a project
  config freely. That config already exits `78` on an older grim, because of
  the `mods` flag beside it.
- Set `plugin_api` in the global config only once no older grim runs on the
  machine. On grim 0.15.1 and 0.16.0, project commands ignore an unusable
  global option and exit `0`, and 0.16.0 warns. Every `--global` command
  exits `78`.

Where `grimoire.toml` has no `[mods]` table, a mod is reached only through a
`requires` edge or a stale row. There grim 0.15.1's `lock`, `update` and `add`
drop every `[[mod]]` row with exit `0`. The mod's files stay and keep loading
until a newer grim converges.

A skill whose root carries a Claude plugin manifest directory is refused from
this release. See [the skill note](#skill-plugin-manifest). Client-loaded code
ships as a mod.

## Adding a client changes what autodetect targets {#autodetect}

grim installs into every AI client it detects, unless you pin the set with
[`--client`][install] or `[options].clients`. Supporting a new client
therefore changes what an existing project installs into, the moment that
client's marker is already on disk.

**What you will see.** An install that reported `already-installed` now
reports `installed` or `updated`, because the recorded install no longer
covers every target. No schema or status literal changed — those values
already existed. The alternative would be a newly supported client staying
invisible until you intervened, which is worse.

**The markers that newly trigger detection**, by scope:

| Scope | Marker |
|---|---|
| Project | `.cline` or `.clinerules` (Cline) |
| Project | `.factory` (Droid) |
| Project | `.goose` (Goose) |
| Project | `.warp` (Warp) |
| Project | `.kilo` or `.kilocode` (Kilo — `.kilocode` is accepted for detection only, never written) |
| Global | `~/.cline`, `~/.factory`, `~/.warp`, `~/.kilo` or `$XDG_CONFIG_HOME/kilo`, `~/.openclaw` |
| Global | Goose's config roots — `$XDG_CONFIG_HOME/goose` and `~/Library/Application Support/goose`, or `$GOOSE_PATH_ROOT` alone when that variable is set, which **replaces** the candidate list rather than extending it |
| Global | `~/.gemini/config` (Antigravity) |
| Global | `~/.gemini/antigravity-cli`, the Antigravity CLI's settings directory, since 0.16.0 (Antigravity) |
| Global | `$XDG_CONFIG_HOME/warp-terminal` on Linux, Warp's settings directory, since 0.16.0 (Warp) |
| Project | `.qoder` (Qoder) |
| Global | `~/.qoder`, or `$QODER_CONFIG_DIR` when that variable is set (Qoder) |

`.clinerules` and `.kilocode` are project markers only; they never fire from
your home directory. Antigravity has no project marker at all — all of its
project surfaces live under the shared `.agents/` directory, and detecting on
that would install Antigravity into every workspace that ever used a pool
client.

**One knock-on worth knowing.** Antigravity's global root `~/.gemini/config`
sits *inside* Gemini CLI's own `~/.gemini` marker, so a global Antigravity
install makes **gemini** detected too — and uninstalling does not undo it,
because grim removes the files it wrote, not the directories they lived in.
Pass `--client` if you want only one of them. The reverse never happens: a
Gemini install creates `~/.gemini/agents`, never `config/` or
`antigravity-cli/`.

Pin `[options].clients` (or pass `--client`) for a deterministic target set.

## Every client name reserves a metadata namespace {#reserved-namespaces}

A `<client>.<field>` key inside an artifact's `metadata` map is a **tool key**:
grim looks it up in that client's registry, projects it into native
frontmatter when it is known, and **drops it with a warning** when it is not.
The set of reserved prefixes is derived from the client list, so **every new
client reserves its own name automatically** — see [Vendor
metadata][vendor-metadata] for the full projection table.

**What you will see.** A published skill carrying `metadata.goose.foo`
previously took the verbatim fast path and installed byte-identically. That
key is now stripped, and the warning names both the key and the client.

**The counter-intuitive part, because it reads like a bug.** Most reserved
namespaces carry an **empty** field registry — only Claude has a *skill*
registry at all. So a `goose.foo` key on a skill is dropped **even when Goose
is the target**, not only for other clients. That is the typo guard working
as designed: an unknown key in a reserved namespace is far more often a
misspelling than deliberate data.

**What to do.** Move client-specific data out of a client-named prefix, or
rename the prefix. Any prefix outside the reserved set — `vendor.foo`,
`internal.foo` — still passes through untouched. `grim build` and `grim
publish` surface an affected key through the same warning, so you find it at
your desk rather than at a consumer's.

Reservation is retroactive by design and has happened before: `codex.*`
became a tool namespace when Codex support landed, and the wave-1 clients
(`cursor`, `kiro`, `junie`, `gemini`, `zed`, `amp`) took theirs together. It
will happen again with the next client. **Do not use a client name as a plain
metadata prefix.**

The drop always warns. Some clients previously dropped keys in their *own*
namespace silently, which contradicted grim's own documented projection
table; that is now consistent across every namespace-owning client.

## A vendor directory override can move an existing install {#relocated-roots}

grim honors each client's own directory-override environment variable, so
global-scope installs land where that client actually reads. When a release
*starts* honoring one, the render root moves for everyone who had already set
it — a [layout move][unstable], which the compatibility promise covers
explicitly.

Three roots moved most recently:

| Variable | Shape |
|---|---|
| `$KIRO_HOME` | Replaces `~/.kiro` **outright** — no `.kiro` segment appended. The `$CODEX_HOME` shape |
| `$GEMINI_CLI_HOME` | Replaces the **home directory**, so Gemini's root becomes `$GEMINI_CLI_HOME/.gemini` — the segment **is** still appended. The opposite shape to the other two |
| `$XDG_CONFIG_HOME` (Zed, macOS only) | No longer consulted for Zed on macOS, which now uses a hardcoded `~/.config/zed`. Upstream never read the variable there. Linux and FreeBSD are unchanged |

The two shapes are opposites. Getting them the wrong way round is the easiest
mistake to make here.

Three more moved on 2026-09-27, with the same reaper and the same promises:

| Variable | Shape |
|---|---|
| `$JUNIE_HOME` | Replaces `~/.junie` **outright** — the `$KIRO_HOME` shape. Junie skills, agents, and `mcp/mcp.json` follow it |
| `$OPENCLAW_STATE_DIR`, `$OPENCLAW_HOME` | `$OPENCLAW_STATE_DIR` names OpenClaw's state root itself and wins; else `$OPENCLAW_HOME` replaces the **home directory**, so the root is `$OPENCLAW_HOME/.openclaw` — the `$GEMINI_CLI_HOME` shape. A leading `~` expands to your home directory; any other relative value is ignored |
| `CLAUDE_CONFIG_DIR` in Claude's own settings | grim now reads the `env` block of Claude's managed settings file and of your user `settings.json`, as Claude does. A value set there wins over the shell export, so Claude skills, rules, agents, `.claude.json` and the `settings.json` grim writes for `claudeMdExcludes` move to it. Only a value that differs from what the shell export alone resolved counts as a move |

The `claudeMdExcludes` element grim wrote into the **old** `settings.json`
stays behind: it names a directory the reaper removed, so it excludes
nothing. Remove it by hand if you want the file tidy.

**What you will see** if you had already set one of these variables: artifacts installed before the upgrade sit at a root grim
no longer resolves — which is to say, where your CLI was never reading them
anyway. Until you run a mutating command, [`grim status`][status] reports the
artifact's `state` as `missing` even though the file is on disk.

**What grim does about it.** The next `install`, `update`, or `uninstall`
reaps the stranded copy automatically, including an MCP entry spliced into
the old settings file — the case no file delete could recover. A copy you
edited yourself is **preserved, never deleted**, and grim warns naming both
paths. On the `uninstall` path it is additionally listed in `retained`, or in
`abandoned_entries` for a stranded MCP entry. `grim update --global` lists a
stranded MCP entry it left in `abandoned_entries` too, and a stranded file you
edited in the row's `retained`. The `install` and `add` reports carry a top-level `abandoned_entries` too,
always present and `[]` when empty.

**One deliberate exception.** The shared `$HOME/.agents/skills` pool does not
follow `$GEMINI_CLI_HOME`. One physical tree serves every pool client under a
single refcount, and a client-private root would fork it. Gemini upstream
*does* derive its pool from the overridden home directory, so a user who sets
that variable gets pool skills at `$HOME/.agents/skills` while Gemini reads
`$GEMINI_CLI_HOME/.agents/skills`. That gap is known and open.

## An install no longer clobbers a hand-authored file {#untracked-destination}

grim [does not overwrite files it did not create][no-clobber]. One path
escaped that: when a release moved a destination, the migration wrote over
whatever was already there.

**What you will see.** That install now exits **65** with `reason:
"untracked-destination"` and `forceable: true`, and touches nothing. Exactly
one released path reached it — global Copilot rules migrating from
`grim-home/.github/instructions/<name>` to `copilot-root/instructions/<name>`,
shipped in 0.10.0.

**What to do.** Re-run with `--force` to complete the migration and overwrite
the file. No exit code was added or repurposed; this narrows one path back to
the documented behaviour.

## grim update no longer overwrites an edit you made {#update-integrity}

[`grim install`][install] has always refused to overwrite an artifact whose
bytes drifted from the hash grim recorded when it wrote them. [`grim
update`][update] did not: it passed force to the installer unconditionally, so
a roll-forward silently replaced a file you had edited in place. Since 0.13.0
both commands go through the same gate.

**What you will see.** An update over a locally-modified artifact exits **65**
and leaves the file untouched. The rest of the pass still reconciles — one
refused artifact does not abandon the others — and the report is still printed,
because this is a refusal, not an error document. Under `--format json` the
refused row carries `refused: true`; the field is always present and `false` on
every other row, which is how a consumer tells this exit 65 from any other.
`action` keeps reporting the lock diff: the pin *did* roll forward, only the
materialization was refused. In [`grim tui`][tui], `u` on such a row opens the
Overwrite dialog instead of failing.

A changed pin still re-materializes with no force at all. The gate compares
against the **recorded** hash, so rolling a floating tag forward over an
untouched file is unaffected — the rolling-release path is exactly as it was.

A render that a `git pull` or checkout brought is not an edit. See
[install records follow the files](#records-follow-disk).

**What to do.** Re-run with `--force` to overwrite your edit, or answer the
TUI's Overwrite dialog. To keep the edit instead, stop tracking the artifact:
[`grim remove`][remove] undeclares it and leaves the file on disk.

## Install records follow the files on disk {#records-follow-disk}

The install record says what grim wrote. A `git pull` or branch checkout can
change committed outputs and the lock while the record stays behind. grim 0.15.1
read that as a local edit. It refused the install with exit `65` and read the row
as `modified`. The record is now a cache of the disk, and grim proves it against
a render of the locked pin.

**What you will see.**

- `grim install` over a pulled render exits `0` where it exited `65`. The row
  reads `unchanged`, and no client file changes.
- One artifact present at two versions reads `outdated` in
  [`grim status`][status], and `install` rolls it forward as `updated`.
- `grim update` and `grim uninstall` prove their files first. A state file they
  cannot read now exits `74` before the lock or config is written. It used to
  fail after.
- `grim status` and the [TUI][tui] write records they prove, and online they
  may fetch a missing pin within fixed bounds. See
  [Records that follow the disk][status-adoption]. The `--format json` report
  gains no key. Under `grim mcp`, `grim_status` writes only with `--allow-writes`.
- A real local edit still refuses with `65`.
- grim 0.15.1 reads the records new grim writes.

**What to do.** Nothing. Scripts that treated the old `65` after a pull as a
signal should stop doing so. For the two checkout models, see
[One directory every agent reads][checkout-models].

## A stored credential no longer reaches a host only a project file marks insecure {#credential-project-insecure}

A project `grimoire.toml` can mark a registry `insecure = true`, which makes grim
use plain HTTP for it. A repository you clone carries that file. grim no longer
sends a stored credential to such a host. It sends the credential only to a host
that `GRIM_INSECURE_REGISTRIES` or your global config also declares insecure.

**What you will see.** A pull, a push (`release`, `publish`) or a catalog browse
that lists repositories from that host runs anonymously. One stderr warning per
host names the cause. A registry that needs a credential then answers with an
authentication failure. A pull or a push then exits `80`. A catalog browse
warns and lists that source with `ok: false`, and exits `0`.

**What to do.** If you trust the host, opt in one of three ways. Set
`GRIM_INSECURE_REGISTRIES`, set `insecure = true` on a global `[[registries]]`
entry, or run `grim config registry set <alias> --insecure --global`. See
[plain-HTTP registries][plain-http].

## A broken global config now fails more commands the same way {#global-config-strict}

An unreadable or invalid `$GRIM_HOME/grimoire.toml` used to fail cleanly
only for a global-scope run or a project run that explicitly resolved
`[[registries]]`. Every command that resolves a registry now does the same
check, including several that previously degraded silently instead.

**What you will see.** `grim context`, `grim add`, `grim login`, `grim
fetch`, `grim describe`, and a default `grim search` now exit **78**
(`EX_CONFIG`) when the global config is unreadable or fails registry
validation — a parse error, or something as easy to miss as two
`[[registries]]` entries both setting `default = true`, which is invalid
even though it is well-formed TOML. Some of these previously exited `0` and
quietly dropped the global registry tier instead. `grim status --check` and
the MCP `grim_fetch`, `grim_describe`, and `grim_render` tools resolve the
same way and are affected identically.

**What stays exit `0`.** `grim search --registry <ref>` collapses the browse
set from the flag before any config is consulted; `grim status` without
`--check` resolves no registries at all; and `grim logout` degrades to a
warning and carries on, because erasing a credential is the direction
where refusing to act is the worse failure mode — `grim login` keeps the
hard failure, since storing one is the direction that can send a secret to
the wrong host.

**What to do.** Fix or remove the offending entry in
`$GRIM_HOME/grimoire.toml` — the error names both the file and the rule it
violates. See [Multiple registries][multi-registry] for the full
affected-command list and the reasoning.

## Nothing detected no longer installs into every client {#autodetect-fallback}

With no `--client`, no `[options].clients`, and no client marker present,
earlier versions targeted *every* known client. That wrote one directory per
vendor into a workspace that had asked for none of them — and those
directories were exactly what made the next run "detect" all of them, so the
footprint was self-perpetuating and there was no way to tell a real client set
apart from grim's own leftovers.

**What you will see.** That fallback is now a single vendor-neutral `agents`
client, which writes one copy into the cross-vendor `.agents/skills` pool. It
is never *detected* — only selected — so writing the pool changes nothing about
what the next run resolves.

**The one case that now fails.** If the fallback is active **and** the declared
set holds nothing that client can install — only rules, agents and/or MCP
servers, all of which it declines — `grim install` and `grim add` exit **78**
instead of succeeding. This is an exit-code change on a path that previously
returned **0**: before, the same command installed rules into every known
client's rule directory.

**What to do.** Pass `--client <name>` or set `[options].clients` — the error
names both. `grim add` still records the declaration and the lock entry before
it exits, so a follow-up `grim install --client <name>` completes without
re-adding anything. If you *want* the old behaviour, name the clients
explicitly; nothing else recovers it, and that is deliberate.

## `GRIM_RATING_HOST` is gone; the index declares its rating host {#rating-host}

**This one is breaking**, and it is deliberate: it lands before the 1.0
freeze that makes the documented `GRIM_*` set a semver contract.

`grim rate` used to resolve its forge host from a built-in per-provider
default plus `GRIM_RATING_HOST`, an environment variable each voter set on
each machine. That made every self-hosted deployment misconfigured by
default and silently — one team, one index, N machines, and a vote that
went to gitlab.com until somebody exported the variable. The host is a
property of the index that holds the threads, so the index now states it:
`providers.rating_host` in [`stats.json`](./package-index.md#spec-stats).

**What you will see.** `GRIM_RATING_HOST` is no longer read. If you export
it, nothing happens; if you relied on it, the vote resolves to the
provider default until the index declares a host.

**What to do**, in one of two roles:

- **Index operator** — add `providers.rating_host` to your published
  sidecar (the [indexer][indexer] derives it from the CI-provided GraphQL
  endpoint). Every consumer then votes against your instance with no
  per-machine setup at all.
- **Voter** — unset the variable. If your index does not declare a host
  yet, ask its operator to; there is no per-machine override any more, and
  that is the point.

**One new refusal comes with it.** Because the host now arrives in fetched
content, the two credentials grim does *not* look up itself are bound to
it: against an index-declared host, `--token-stdin` and `GRIM_RATE_TOKEN`
must be accompanied by `--token-host <host>` naming it, or the run exits
`80` before the credential is read. A CI token or a `gh`/`glab` stored
credential is unaffected — grim only ever resolves those for the host it is
about to contact. `--token-host` no longer requires `--token-stdin`, which
retires the `64` that combination used to produce.

Background: [Voting against a private instance](./ratings.md#voting-host).

## Downgrading to 0.13 or 0.14 after browsing {#catalog-cache-downgrade}

[Artifact ratings][ratings] add one field to the catalog cache
(`$GRIM_HOME/catalog/<hash>.json`). So does the tree placement a
[package index](./package-index.md) gives each row. Since 0.16.0 so does the
`kind_read` marker on a directly browsed row that names no kind, such as a
container image.

Through 0.14.x the cache parses strictly: a cache written by a newer grim is
refused wholesale by an older one. That is a deliberate, cheap trade — a
cache is not a contract, and a refusal should cost exactly one network
rebuild. From 0.15.0 grim reads past a field it does not know, so only a
downgrade to 0.13 or 0.14 meets the refusal.

**It did not cost one rebuild in 0.13.0 and earlier.** The parse error was
raised above the rebuild decision, so a refused cache degraded that
registry to an **empty browse** without overwriting the file — on every
later run, `--refresh` included, until someone deleted it by hand. This
release fixes it going forward: a cache the loader refuses now reads as
cold while online, so the next browse simply rewrites it. That fix cannot
reach a binary that already shipped.

**What to do.** Delete the cache once if you *downgrade* to 0.13 after a
browse that wrote one of those fields. Three browses do: an index that
publishes ratings (from 0.14), any index (after 0.14.2), and a registry
holding a repository with no grimoire kind (since 0.16.0).

```console
$ rm -rf "${GRIM_HOME:-$HOME/.grimoire}/catalog"
```

After a downgrade, 0.14 refuses the cache that registry browse wrote too,
and 0.14.0 to 0.14.2 also refuse one any index browse wrote. Online, 0.14
rebuilds the cache once. Offline, it fails until an online run or the
deletion above.

Upgrading needs nothing — the newer binary rebuilds an older cache
normally. A cache whose entries carry no rating, no index placement and no
`kind_read` marker still reads in 0.13.

## Publishing stamps provenance without `--git` {#default-provenance}

Through 0.13.0, `grim build` / `release` / `publish` wrote **no** build
provenance unless you passed `--git`. Since 0.14.0 they derive
`org.opencontainers.image.revision` and `…created` on every run, and fill the
descriptive `vendor`, `url` and `documentation` keys wherever a `repository`
(authored, or from `[metadata]`) makes them derivable — see [build
provenance][git-provenance].

Two things change for an existing publisher:

- **Manifests carry annotations you did not author.** Consumers that
  enumerate the annotation map see more keys; the curated readers
  (`grim describe`, `grim search --format json`, the TUI detail pane) simply
  stop reporting `null` for fields they already had. Nothing was renamed or
  retyped.
- **Re-releasing an exact version from a *different* commit now needs
  `--force`.** The revision is part of the manifest, so identical content
  built from a new commit is a new digest, and the immutability gate refuses
  to move the tag. A re-release from the **same** commit stays byte-identical
  and idempotent, because no derived value is read from the clock — `created`
  is the commit's own date, or a `SOURCE_DATE_EPOCH` instant outside a
  repository.

Nothing new is disclosed by default: the `origin` remote and the commit
author's name — the two values that name infrastructure and a person rather
than the artifact — remain behind `--git`. `--no-git` suppresses every derived
annotation and restores the 0.13.0 manifest shape exactly.

## A plugin's version now hashes the rendered tree {#plugin-version-move}

[`grim export plugin`][export-plugin] appends `+<12 hex>` to every plugin
version. Through 0.14 that suffix hashed each member's kind, emitted name and
digest. From 0.15.0 it hashes the plugin tree grim renders for that client:
every file's path, executable bit and SHA-256, with the manifests written at
the base version. The `<base>+<12 hex>` grammar and the report shape are
unchanged.

**What you will see.** Every plugin you exported before gets a new suffix
the first time you export it again, even when its members are the same. After
that, edits that never moved the suffix now do. They are a change to a
plugin's `description`, a new logo, and a grim release that renders a skill
differently. One plugin can also carry a different suffix for each client.
Each client's tree has its own manifest path and README.

**What to do.** Nothing needs migrating. Hand out the re-exported plugin as
usual. Compare exported versions for equality, never for order, since the
suffix is build metadata. A script that pinned an old suffix needs the new
one. To change the base a consumer sees, set `--version` or the declared
`version`. What feeds the hash is [not frozen][unstable].

## Qoder plugins export, and change a default {#qoder-plugin-export}

[`grim export plugin`][export-plugin] now knows Qoder. A `qoder` plugin is a
Claude-family plugin with its manifest at `.qoder-plugin/plugin.json`. Two
behaviours change:

- **`--client qoder` succeeds.** It used to exit `78` (`NoPluginFormat`). It
  now writes `<plugin>.qoder`, or `<plugin>.qoder.zip` with `--zip`.
- **A configured `qoder` is no longer skipped.** With no `--client`, export
  reads `[options].clients`. A list naming `qoder` used to skip it with a
  warning, and a list naming only `qoder` fell back to `agents`. Now
  `<plugin>.qoder` is written beside the other clients' output, or alone.

**What you will see.** A new `<plugin>.qoder` output next to your existing
ones. It is a new path, so it replaces nothing. If a file or directory of that
name already exists, export refuses it at exit `65` as it always does, and
`--force` replaces it.

**What to do.** To keep the old output, pass `--client` with the clients you
want, or take `qoder` out of `[options].clients`. A script that treated exit
`78` for `--client qoder` as expected needs updating.

## `[marketplace]` needs grim 0.15.0 {#marketplace-table-needs-new-grim}

[`grim export marketplace`][export-marketplace] reads a new
[`[marketplace]` table][marketplace-table] from `marketplace.toml`. A manifest
without it works everywhere, exactly as before. A manifest with it works only
from 0.15.0.

**What you will see.** An older grim rejects the file with an unknown-field
error, exit `65`, on every command that reads it. That includes `grim export
plugin` and `grim update --marketplace`, which never needed the table. Adding
the table changes no lock bytes and re-pins nothing.

**What to do.** Upgrade every machine and CI job that reads the manifest
before you add the table. Nothing else changes: a lock written by an older
grim is read as is.

## Plugin metadata keys need grim 0.15.0 {#plugin-metadata-needs-new-grim}

[`marketplace.toml` plugins and `grimoire.toml`'s `[plugin]` table][plugin-metadata]
accept optional `author`, `homepage`, `repository`, `documentation`,
`support`, `license`, `keywords`, `tags` and `category` keys, and
`[marketplace.owner]` accepts `url`. A manifest without them works
everywhere and renders the same files as before. One that sets them works
only from 0.15.0.

**What you will see.** An older grim rejects the file with an unknown-field
error, exit `65` for `marketplace.toml` and `78` for `grimoire.toml`. The new
keys change no lock bytes and re-pin nothing. They do change the files grim
renders, so a plugin's `<base>+<12-hex>` version changes once after you add
them. An ad-hoc `grim export plugin <ref>` now also reads the pinned
manifest's annotations, so its `plugin.json` and version suffix change once for
annotated references.

**What to do.** Upgrade every machine and CI job that reads the file before
you add the keys.

## Compressed layers need grim 0.15.0 {#compressed-layers-need-new-grim}

[`grim release` and `grim publish`][compression] can publish a skill,
rule, agent or hook as a gzip-compressed layer with `--compression gzip`.
Nothing changes unless a publisher opts in. Default output is byte-identical,
and every artifact published without the flag installs on every grim.

**What you will see.** From 0.15.0 grim reads gzip layers everywhere it
reads a layer, and `grim describe` reports a new
[`compression`][describe-compression] field. A grim before 0.15.0 cannot read a
gzip layer, and `grim fetch` fails with exit `65` (verified on 0.14.3).

**What to do.** Upgrade every machine and CI job that installs an artifact
before its publisher opts in to compression. As a publisher, compress new
versions only, and never `--force` an existing version, because that changes
its digest and breaks the locks that pin it. Re-releasing equal content under a
different manifest digest, for example after a compression flip, adopts the
existing version from 0.15.0 instead of refusing. That holds for skill, rule, agent and
hook releases, while bundle and MCP releases still refuse.

## Declared dependencies need grim 0.16.0 {#dependencies-need-new-grim}

A skill, rule, agent, MCP server or hook can now
[declare the artifacts it needs](./artifacts.md#requires), and a bundle can
hold other bundles. Nothing changes unless a publisher opts in. An artifact
without declarations publishes and installs byte-identical to before, and the
lock format version stays `1`.

**What you will see.** A project that installs a dependent artifact gets the
dependencies too, and [`grim status`][status] gains `direct` and `required_by`
on every row. Ask [`grim why`][why] why something is installed.
[`grim remove`][remove] and [`grim uninstall`][uninstall] now take the
dependencies that only the removed artifact needed. Uninstall reports an
artifact another one still needs as `kept-by-dependency`.

**What an older grim does.** Observed on 0.15.1:

| Met by 0.15.1 | Result |
|---|---|
| a dependent artifact, installed with `grim add` | exit `65`, `expected a single-layer artifact`; no files are installed. On a lock it wrote, that includes `grim add` of a bundle member whose moved tag names such an artifact, beside a dependent, after it moved the pin. Where that artifact's dependencies conflict or form a cycle, this grim keeps the pin and exits `0` |
| a dependent artifact, met by `grim lock`, `grim update` or `grim add --no-install` | succeeds and writes a lock **without the dependencies**, with no warning |
| a bundle that lists a nested bundle | exit `65`, `nested bundle member … is not supported` |
| a lock that records a nested bundle | exit `78` on `status` and `install`. `lock`, `add` and `update` overwrite it |

The second row is the one to watch. A lock written that way is wrong until a
newer grim re-locks it. A newer grim that installs from it exits `65` with
reason `stale-lock`, and asks for `grim lock`.

**What to do.** Upgrade every machine and CI job that installs from a project
before a publisher adds declarations to an artifact it uses. Never run
`grim lock` or `grim update` on an old grim in a project that already depends
on a dependent artifact. If a lock was written that way, run
[`grim lock`][lock] with 0.16.0 or later and commit the result. A newer grim
warns once, the first time it writes dependency rows into a lock that had none.
The warning means that lock now needs grim 0.16.0 or newer. As a
publisher, put the first dependency-bearing version under a
[new major tag](./publishing.md#requires-consumers) so floating consumers stay
on a version their grim can read.

Two read paths also changed. [`grim describe`][describe] and
[`grim fetch`][fetch] on a digest-pinned manifest that is already in the local
store now succeed offline, where they exited `81` before. The reason
`unsupported-artifact-feature` is new, and a bundle manifest that does not have
exactly one layer now carries it instead of a reason-less `65`.

**How claims behave in 0.16.0.** A tag in a `requires` value is a
[version claim](./artifacts.md#what-the-tag-claims), not a literal tag. Eight
things differ from what you may expect:

- A `requires` diamond within one major resolves. `B:2` beside `B:2.1` gives the
  release the tag `2` names, the highest in major 2, where released builds
  refused it.
- A direct declaration without a tag yields to the major a dependency claims. A
  declaration with a tag still wins. grim says so on stderr and names the
  requesters.
- A moved pin may record a cascade tag, such as `x:2@sha256:…`, where a
  requester wrote `2.1`. Only `grimoire.lock` carries it.
- An edit from `x:2` to `x` keeps the pin until `grim update`.
- `grim add`, `grim update` and `grim lock` take `--allow-downgrade`. Without
  it, a claim that would move a pin to a lower major refuses with exit `78` and
  reason `major-downgrade`.
- `grim add` of a bare reference keeps any tagged pin of the same repository,
  where 0.15.1 re-pinned to `latest`. The report still says `added`. Run
  `grim update <name>` to move the pin.
- Two majors of one artifact exit `78`, in every arrival order, and so does a
  claim from a version the resolve dropped. The error names a tag that exists to
  declare in `grimoire.toml`, and asks you to declare the artifact with a tag to
  choose one. A claim no release satisfies exits `79`, unless a claim in another
  major arrives later in the walk, which exits `78`. A missing tag or manifest
  below a dependency exits `79` only when the resolve keeps the release that
  requires it.
- A pin with no tag and no version annotation keeps the version its recorded
  edges show.

**Hooks are consented per target.** `grim add <bundle>` used to consent every
hook member of the bundle, including one that was already present and had never
been consented. It now consents only the target and the hooks it newly pulls
in. Hooks are experimental, so this ships without a shim. Re-run
`grim install --trust-hooks` for a hook you had relied on `add` to arm.

That consent is recorded ahead of the install, and only for hooks `add` read
from a manifest this run resolved, behind edges this run resolved. An offline
`grim add` of a bundle or skill consents to no hook it brings in, so run
`grim consent allow`. A failed `add` keeps its declaration, its lock and that
consent, so the next `grim install` arms the hook and disarms nothing. Retrying a
hook you typed consents to a kept pin once its repository confirms it, which
needs the network.

Two other paths record consent as well. `grim add --no-install` records what
`grim add` records, where it wrote nothing before. An Install in `grim tui` that
declares a row does too, and every install path there arms on the record as it
stands. It used to read a hook the record lacked as drift and disarm every hook.

## Install fixes in 0.16.0 {#install-fixes-0-16}

grim 0.16.0 fixes four install paths that wrote, removed or refused the wrong
thing. None of them changes a flag or a JSON key, and only the byte-order mark
fix changes an exit code. Each can still change what you see on the first run
after the upgrade.

**The worktree ignore rule moves to the shared exclude file.** grim adds
`.claude/settings.local.json` to git's `info/exclude` when it writes that
file for a hook. In a linked worktree, grim used to write that line to the
worktree's own git directory. Git reads `info/exclude` only from the common
directory, so the rule did nothing. Since 0.16.0 grim writes the common
`info/exclude`, which every checkout of the repository shares.

A linked worktree never removes that line, because a sibling checkout may
still rely on it. A line written to the per-worktree file before 0.16.0
stays there and stays inert. The next `grim install` writes the line git reads.

**An adopted MCP entry stays when its client is dropped.** grim adopts an
entry it finds already holding the value it would write. Before 0.16.0,
[`grim update`][update] spliced that entry out when it reaped a client that
`[options].clients` no longer names. Since 0.16.0 it leaves an adopted entry
in the file and drops only the record. The
update row names it in [`abandoned_entries`][json-update], and grim logs a
warning naming the file. An entry grim wrote itself is removed as before, and
`--force` removes an adopted one too.

The same holds when that update also moves the server's pin. `grim install`,
`grim add` and an install from `grim tui` read `[options].clients` too. On
every run, whether the pin moved or not, they leave the adopted entry of a
client outside that list alone.

When a new pin is one a client can no longer represent, `update`, `install`
and `add` all leave that client's adopted entry in place. `--force` removes
it. They also leave an entry grim cannot read, and warn about it. An entry you
edited refuses the server's row until you pass `--force`, and then stays in
place with a warning too. Only the `update` row names these entries.

**A JSON file that starts with a byte-order mark is edited.** Some editors
write a byte-order mark at the start of a JSON file. In 0.15.1 grim refused to
edit such a client config file and exited `74`, whether the file held MCP
servers, hooks or the `claudeMdExcludes` list. Since 0.16.0 grim reads past the
mark, keeps it first in the file, and reads and edits the rest as usual. The
new settings kind edits such a file the same way.

**A state load drops an output its kind may not address.** An install-state
file can arrive with a `git clone`. Since 0.16.0 every load checks each
recorded output against the surfaces its artifact kind may write. An output
outside them leaves the record, and grim warns once per output with
`dropped a recorded output of <kind> '<name>'`.

The file at that path is not touched. A state file grim wrote itself loads
unchanged.

**`grim search settings` filters by kind.** 0.16.0 adds the
experimental [`settings`][settings] kind, behind
`[options.experimental] settings` and listed under [Unstable][unstable].
`settings` and `setting` became kind keywords like `skill` and `rule`, so
[`grim search settings`][search] lists settings packages only. A skill named
`vscode-settings` no longer answers the bare word. Search for
`vscode-settings` to find it again. `grim search --kind skill settings`
([`--kind`][search]) also finds it, because `--kind` makes every query word text.

## Index refreshes add a root probe and a sync sidecar {#index-sync}

A refresh of an HTTP [package index](./package-index.md) starts with a
request for the index root, `c/root.json`. An index that publishes a usable
root is read through it. Every other index is read through `all.json`, exactly
as before. Beside the probe, grim keeps a small state file for each source and
backs off from a source that keeps failing. No flag, exit code or cache byte
shape changes.

**What you will see.**

- A flat index answers the probe with a `404`, or with a root whose `flat` is
  `null`. Either way it costs one extra small request per refresh. Every other
  answer is listed under [Discovery][index-discovery].
- A file named `<hash>.sync.json` appears beside each
  `$GRIM_HOME/catalog/<hash>.json`. It is the sync sidecar. It holds digests,
  the adopted root's generation and a failure count, and it never holds a URL. See
  [Data layout][data-layout].
- After a failed refresh, grim makes no request to that source until a
  recorded time, one hour at most. `grim search` serves the cache and reports
  `refresh deferred until <timestamp>` in `sources[].error`. Before, every
  command retried while the cache stayed expired. See
  [Failures and backoff][index-backoff].
- On an index with a root, grim fetches the stats blob once per advertised
  digest and no longer on every refresh. A blob that changes a rating rewrites
  the cached listing once. See [The stats rule][index-stats-rule].
- `grim context --format json` gains `registries[].catalog`, always present.
  It reports the source's last sync from the sidecar alone, with no request,
  or `null` when no readable sidecar exists. See [`grim context`][commands-context].

**One fresh sync after a mixed-version rewrite.** The sidecar binds to the
exact bytes of the cache file. A grim without the sidecar that shares
`$GRIM_HOME` reads the cache as it always did. If it rewrites the cache, the
binding breaks, and the next refresh by this grim downloads the catalog once.

That grim may also refresh sooner than this one, because it sees only the
cache's own build time. It ignores the sidecar, so downgrading needs no
cleanup.

**What to do.** Nothing. `grim search --refresh` forces a sync and ignores a
backoff. Deleting a `<hash>.sync.json` file costs the same one fresh sync.

## `grim lock` keeps pins {#lock-keeps-pins}

A lock exists so that next month's install writes the bytes you tested today.
Up to 0.15.1 that held only until someone ran [`grim lock`][lock]. It resolved
every tag again, so a moved tag changed the lock with no update requested.
[`grim add`][add] did the same, and so did each "run `grim lock`" recovery.

From 0.16.0 [`grim update`][update] is the command that moves an existing pin.
Everything else keeps it, even when its tag moved, apart from the
[few cases][lock-pins] listed with `grim lock`. The lock format version stays `1` and the
lock gains no field. What changes is `pinned`: it records the tag that resolved
it, so a later run can compare it with the request.

**What you will see in the lock.**

- The first `grim lock`, `grim add` or `grim update` after the upgrade adds the
  tag to every tagged `pinned` line. `registry/repo@sha256:…` becomes
  `registry/repo:tag@sha256:…`. With `grim lock` no digest changes, no tag is
  resolved, the report reads `unchanged`, and `generated_at` stays. `grim add`
  stamps the tags with its own write, and `grim update` moves pins as it always
  does.
- A reference requested by digest alone stays tagless, and `[[bundle]]` keeps its
  own `tag` key. `grim install` leaves a tagless pin as it is. So does
  `grim remove`, unless it ends the lock's proof. Then it stamps kept tagless pins
  first, since nothing after it can show what they answered.
- A pin nothing vouches for resolves once, and one warning names it and the
  cause. That happens when `grimoire.toml` changed after the lock was written,
  or when a moved parent or a new key asks for something else. Later writes
  keep what that run pinned.
- A matching hash keeps a pin the lock records no edge onto when a bundle with no
  `[[bundle]]` row lists it. That costs one tag read, and the next write stamps
  the tag the bundle lists. If that bundle's tag moved, the stamp can pair the
  member's new tag with its old digest. `grim status --check` reports it as an
  update, and `grim update` repairs it. Only a lock grim 0.3 or earlier wrote,
  or one whose entries were cut by hand, has such a bundle.
- Where the parent has an entry in the lock, an edge counts only if that entry
  records it. A lock 0.15.1 wrote records no dependent's edges. `grim lock`
  settles those as a fresh resolve does: the pin can move, or the run exits `78`
  on a conflict.
- `grim add` of a bundle member's own reference reads that reference's tag
  first when such an unrecorded edge asks for another tag. It then reads what
  the manifest that tag names asks for. If the tag you typed is gone, the add
  refuses too. A gone tag below that manifest does not refuse it, and `grim lock`
  keeps the pin there as well. Otherwise the add keeps the
  member's pin only where `grim lock` keeps it, and records that tag.
- That manifest's dependencies can conflict or form a cycle, back at the member's
  pinned digest or at another one. The add then keeps the member's pin, as
  `grim lock` does, and installs it at exit `0`. An unreachable registry, a refused
  credential, a timeout or a graph cap below the manifest keeps its exit. 0.15.1
  moves the pin there. Its `grim add --no-install` exits `0`, and its `grim add`
  exits `65` with `expected a single-layer artifact`, since that manifest
  carries a dependency layer. Offline, `grim add --no-install` there exits `0`
  on an empty store and on one an online add filled, where 0.15.1 exited `69`.
- A script that splits `pinned` on `@sha256:` keeps working. A report's `pinned`
  stays as it was, because the tag lives only in the lock file.

**What changes for a moved tag.**

- `grim lock` no longer rolls a moved tag forward. A job that ran it to pick up
  new digests gets the same lock back.
- To roll, run `grim update` for every pin or `grim update <name>` for one. Both
  install what changed, and neither has a lock-only form.
- Re-running `grim add` on a reference already declared keeps its pin. An add
  also keeps a pin the lock already holds when that pin answers the reference, as
  a dependency or a bundle member does. The report still says `added`, and one
  stderr note names `grim update -- <name>` with the run's `--global` or
  `--config`. That command moves the pin to the digest its tag names today, or says why it
  cannot.
- [`grim status --check --format json`][status-check] shows what a moved tag
  would do. `update_available` reads `true` when a row's reference names another
  digest than its pin, on declared rows and on dependency rows alike. The plain
  table has no such column, so stderr names each row with an update.
- A dependency row answers for the tag its pin records while an edge names it,
  and otherwise for the smallest edge the lock holds. It cannot predict a moved
  parent that switches or drops the edge. When every edge is a range
  [claim](./artifacts.md#what-the-tag-claims) of one repository, the row
  compares the line's cascade tag with the pin instead.
- A pin that still lies within every claim stays, even when its tag differs from
  the claim's tag. A moved tag that stays inside the claimed major changes
  nothing until `grim update`.
- `grim lock` no longer re-checks an existing pin, so a hand-edited digest under
  the same repository and tag survives it. For a checkout you do not trust, run
  `grim update` or delete the lock. `grim status --check` reports a pin that
  differs from its tag.

**What changes for `grim update <name>`.**

- A named run stops at a closure: the named bindings, a named bundle's members,
  and everything they require. Install and the integrity gate stop there.
  `--force` reaches the closure and what the run prunes.
- An unnamed artifact is left alone. A deleted file stays deleted, and a local
  edit no longer fails the run. A modified dependency inside the closure still
  exits `65`.
- Prune removes only what the closure held and the lock has dropped. A dropped
  client's outputs wait for a bare `grim update`, because a named run never
  reaps.
- A name moves that binding's pin alone. `grim update <parent>` leaves a
  dependency's pin where it is though its tag moved, unless the new parent
  changed the edge.
- A bundle name is accepted, where 0.15.1 exited `79`. It moves the
  bundle's own pin. Members keep their pins unless the new manifest changes
  them. TUI Update on a bundle row also moves its members, see
  [the TUI bundle row](#tui-bundle-row).
- `grim update <member>` exits `79` for a member that exists only under the
  bundle's moved tag, where it exited `0` and moved the bundle's pin. The
  unselected bundle keeps its pin. Run `grim update <bundle>` instead.
- A stale lock still exits `65`. From 0.16.0 the message says to run
  `grim lock`, then the same update.
- The report covers the closure and any lock change outside it. An unnamed
  artifact whose pin did not move has no row. See
  [the `update` rows][json-update-rows].
- Hook consent covers the workspace, not the closure. A named update that brings
  in a new hook gates every hook there, and one warning names those it disarmed.
- Managed vendor config entries follow the closure. A named run writes a
  `claudeMdExcludes` element or OpenCode's `instructions` glob only for a rule
  it names or reaches. An entry you removed by hand for another rule stays
  removed until `grim install`, `grim add` or a bare `grim update`.
  `grim uninstall` and the TUI delete write none back.
- Hook arming follows the closure. A named run writes the client registration
  and dispatch row of a hook it names or reaches, and leaves other hooks' as they
  stand. `grim uninstall` and a TUI delete remove their own hook and write no
  other. To arm a hook you only just allowed, or to restore one you disarmed by
  hand, run `grim install`.
- A registration grim 0.15.0 wrote still runs the retired `bin/grim-hook`
  script, which cannot enforce a gatekeeper's verdict. A named run,
  `grim uninstall` and a TUI delete rewrite it anyway while the hook keeps its
  dispatch row, and a warning names the hook.

**What refuses from 0.16.0.**

- `grim lock`, `grim add` and `grim update` exit `78` on a lock they cannot
  parse, before anything is written. They used to read it as no lock, exit `0`
  and overwrite it, which moved every pin.
- Deleting the file moves every pin too. Restore it from git, or resolve the
  conflict markers by hand.
- A lock only a later grim reads exits `78` as well, and the message says to
  upgrade grim. Restoring it from git only returns the same file.
- A `grimoire.lock` that links to a file that is not a lock refuses the same
  way, and the link and that file stay as they were. Up to 0.15.1 grim
  overwrote that file through the link. A link to a real lock keeps working.
- `grim remove` and `grim uninstall` still run on an unreadable lock. They warn
  once and exit `0`, and the lock stays as it is.
- `grim remove --no-relock` of a bundle that hid a nested include leaves the lock
  stale until `grim lock`, and it says so on stderr. `grim install` exits `65`
  until then. A plain `remove` relocks in the same run instead.
- `grim remove` and `grim uninstall` relock in the same run, as `grim add` does.
  They carry the existing pins and leave no lock stale. Where 0.15.1 exited `0`,
  they exit with the relock's code when it fails, for example `78`, `69` or
  `79`. They change nothing then, and `uninstall` deletes no file. The error
  names `--no-relock`, which restores 0.15.1's in-place edit and its stale lock.
  Add the flag to a script that must keep exit `0`.
- `grim install` exits `65` after `grim remove` or `grim uninstall` on a stale
  lock that no longer answers its declarations. A stale lock that answers every
  declaration restamps, and `install` keeps exit `0` there. A pin with no tag
  cannot show what it answers, so a lock 0.15.1 wrote stays stale after such an
  edit.
- `grim uninstall` keeps the files of an artifact a bundle with no member list
  provides. The local store or the bundle's stamp on its entry shows it.
  0.15.1 deleted them and the next `grim install` after `grim lock` brought them
  back. An artifact with no direct declaration reports `kept-by-bundle`, not
  `uninstalled`, and the exit stays `0`.
- A lock write exits `79` when neither the registry nor the local store holds a
  carried pin's manifest. The message names `grim update <name>` and bare
  `grim update`, or the `--marketplace` command for a marketplace plugin. When
  the tag is gone too, or a digest names the pin, it names a reference that
  exists plus `grim lock`. `grim install` on a cold clone names the same remedy.
  This reaches a tagless pin on a lock with no member list too, which 0.15.1
  resolved afresh at exit `0`.
- `grim update --marketplace <manifest> <plugin>:<member>` exits `79` for a
  member only a moved bundle tag would bring, on a plugin that records that
  bundle's digest. 0.15.1 added the row at exit `0`, and c5e3824 exited `78` where
  the moved tag brings a conflict. Over a part this grim wrote with dependencies,
  0.15.1 exits `78`, since it cannot parse the `requires` field. Select `<plugin>`,
  which moves the bundle and brings the member.
- A `grim update --marketplace` pick of a member or bundle exits `78` and writes
  nothing in one case. The pick would keep a dependent at its pin beside another
  version of a row it requires. The dependent's own tag moved onto that version.
  0.15.1 exited `0`, or `79` on a bundle selector. The row it requires can be a
  bundle too, or a bundle nested in one at any depth. Where the republished list
  nests that bundle, 0.15.1 exited `65` on a part it wrote instead, since it
  refuses the nested bundle. The refusal needs proof, from the lock's records or
  from a manifest or tag read that succeeded. A failed read refuses nothing by
  itself. Select `<plugin>` to move both.
- `grim update --marketplace <manifest> <plugin>` (or `<plugin>:<member>`) relocks
  every other plugin whose part of `marketplace.lock` no longer matches its
  declaration, and warns once on stderr naming it. Each pin still answering its
  include stays, and nothing else refreshes. 0.15.1 copied that part stale and
  exited `0`. A relock that fails exits with its own code, for example `69`,
  `78`, `79`, `80` or `81`, and writes nothing. A `grim export plugin --plugin`
  that saves `marketplace.lock` relocks stale parts the same way. Both also lock
  a declared plugin with no part yet, which 0.15.1 left out of the lock, and warn
  once on stderr naming it.
- The same refusal also covers four more shapes of that pick, which exited `0`
  before. They arise on a part c5e3824 wrote, and the first two also on a part
  0.15.1 wrote. The last one also arises on a part this grim wrote, when the pick
  is a whole bundle such as `team:pack`. Each needs proof, as above, and writes
  nothing.
  - A nested list names the moved bundle under two bindings.
  - The dependent requires the moved bundle under another binding than the
    pick's. Grim matches it by repository where the pick reaches exactly one
    bundle of it.
  - The dependent requires a bundle that lists a row the pick moves to another
    version.
  - The dependent's requirement tag was republished onto the digest the pick
    moves to.

  A pick that leaves the dependent beside the same version exits `0` as before.
  A dependent's version-range requirement such as `x:2.1` accepts any version
  inside its range, so a pick that keeps `x` inside it refuses nothing.
  So does one that reaches several bundles of the held repository. The refusal
  text says that the whole-plugin update it offers moves every pin of the plugin
  whose tag moved.

**What stops failing.** A job that read one of these failures as a signal loses
it.

- `grim lock` and `grim add` exit `0` on a diamond whose edges parted after a tag
  moved, where they exited `78`. Bare `grim update` still exits `78`.
- `grim add` of a bundle member beside a dependent whose entry records no edges,
  with the install, exits `0` and keeps the pin. That holds where the member's
  moved tag names a manifest whose dependencies conflict or form a cycle back at
  the pinned digest or another. Grim 0.15.1 exited `65` there. c5e3824 exited `78`
  on a conflict and `65` on a cycle. Online, a gone tag below the moved manifest keeps the pin too. There c5e3824 exited `79`, and 0.15.1 exited `0` with `--no-install` and `65` with the install. Offline that add still exits `69`, as both did.
- `grim update <names>` exits `0` beside bundles whose moved tags conflict, where
  0.15.1 exited `78`. So does a `<plugin>:<member>` or `<plugin>:<bundle>` pick on
  a plugin that records the other bundle's digest. For `grim lock` that is the
  diamond above. The conflict there comes from a moved tag the run never reads,
  since a pick reads that bundle at its recorded digest. The owner ratified this
  on 2026-11-08 for a pick beside a pinned sibling whose moved tag conflicts. That
  pick exits `0` and keeps the sibling at its recorded digest, where c5e3824
  exited `78`. Grim 0.15.1 exited `78`, or `65` on a plugin with a nested bundle.
  A whole-plugin update still refuses.
- A `<plugin>:<bundle>` pick keeps a bundle nested in it at the digest the plugin
  records, and keeps the bundle's members at their pins, and exits `0`. The
  unreleased c5e3824 followed the moved tag of the nested bundle or member and
  exited `78` on the conflict it brought. Grim 0.15.1 exited `65` on the nested
  bundle and `78` on the member. The owner ratified this on 2026-11-08. A pick
  that names the nested bundle or the member, and a whole-plugin update, still
  move it.
- Offline, a `<plugin>:<bundle>` pick exits `0` on a home the same pick warmed
  online, where 0.15.1 and c5e3824 exited `81`. Their online pick refused with `79`
  and cached nothing.
- On a plugin grim 0.15.1 last resolved, a `<plugin>:<member>` pick of a member
  its bundle dropped exits `0` when a kept row still requires it. The pick keeps
  the member for that row, as c5e3824 does. Grim 0.15.1 exited `79`, since the
  name was unknown. The owner ratified this on 2026-11-08.
- Bare `grim update` and a run on the whole plugin still exit `78` on that
  conflict. So does a name or pick that selects a
  moved bundle, unless the other bundle names the shared entry only
  under its own moved tag. For a pick, that exception holds only on a plugin that
  records the other bundle's digest. A `<plugin>:<bundle>` pick exits `78` too
  where the bundle it names newly nests one whose moved list conflicts with a
  direct include. That holds on a plugin that records no digest for it, where
  0.15.1 refused the nested bundle at `65`. A `<plugin>:<bundle>` pick of a bundle
  that nests nothing meets the same conflict there too. It exits `78` where 0.15.1
  and c5e3824 exited `79`, since the pick is no longer refused as a selector.
- A `<plugin>:<member>` or `<plugin>:<bundle>` pick exits `0` when the tag of a
  bundle it does not select is withdrawn, where 0.15.1 exited `79`. That holds on
  a plugin that records that bundle's digest, while the registry still serves
  that digest. A run on the whole plugin still exits `79`.
- `grim lock` exits `0` after `grim remove` of a direct declaration that held a
  version conflict off, and keeps that key's pin, where it exited `78`. That
  holds for literal tags only. With numeric tags the two claims are two majors,
  and the run exits `78` whatever was removed. `grim update` still exits `78` on
  that conflict.
- A declared artifact's tag, or a bundle member's, can be withdrawn while the
  registry still serves its digest. `grim lock` then keeps the pin at exit `0`,
  where 0.15.1 exited `79`. `grim add` of the same reference keeps it too, where
  0.15.1 exited `79`, and for a member also offline, where it exited `69`. Both
  hold on a clean lock 0.15.1 wrote, and for a member on one with no member list
  for its bundle. On a clean lock 0.15.1 wrote, any other `grim add` keeps the pin
  too, where 0.15.1 exited `79`, and so does TUI Install. Where another artifact
  asks for the member at another tag, the add still reads the member's tag and
  exits `79` when it is gone.
- Offline on an empty `GRIM_HOME`, `grim add --no-install` of a reference the
  lock pins keeps that pin at exit `0`, where 0.15.1 exited `69`. Without
  `--no-install` the add saves `grimoire.toml` and the lock, then exits `81`
  where it exited `69`, as the empty store holds no files to install. Both hold
  on a lock 0.15.1 wrote over one skill, its tag moved or not, and for a bundle
  member, its tag unchanged, moved or withdrawn. A bundle member's
  `--no-install` add keeps its pin at `0` on a store an online add filled too,
  where 0.15.1 exited `69`. That holds beside a dependent where the member's moved
  tag names a manifest whose dependencies conflict. It holds too where they form a
  cycle, back at the pinned digest or at another.
- `grim install` exits `0` after `grim remove` of a direct declaration that a
  bundle still lists at a reference its pin's digest answers, where it exited
  `65`.
- `grim lock --offline` exits `0` when the lock pins everything the
  declarations reach: on a clean lock, after `grim remove`, or after you delete
  a line by hand. It exited `69` there whenever a bundle was declared, or when
  its tag cache lacked a tag. A lock whose pins carry no tag yet, as 0.15.1
  writes them, still exits `69` after a deleted line without that cache.
  After a deleted line the entry leaves the lock,
  so the next `grim install` exits `0` where it exited `65`. Beside a dependent
  whose dependency list the store lacks, the entry leaves too, and `grim
  install` refuses the dependent with `65` online, as before. Offline it exits
  `81`. Where 0.15.1's offline lock exited `69` and left the lock stale, its
  install gave `65` there.
- Offline, `grim update <names>` exits `0` when an artifact outside its names has
  no content in the local store, where 0.15.1 exited `81`. Bare `grim update` and
  `grim install` still exit `81` there.
- `grim update <member>` exits `0` for a member its bundle's moved tag no longer
  lists, where 0.15.1 exited `79`. So does a `<plugin>:<member>` pick on a plugin
  that records the bundle's digest. The bundle keeps its pin. The member resolves
  the reference that pin lists for it, so its own pin moves only if that tag moved.
- `grim update --marketplace <manifest> <plugin>:<bundle>` exits `0` and moves the
  bundle, where 0.15.1 exited `79`. Each row that carries the bundle's stamp
  records its new digest. It still exits `79` on a plugin with no lock entry yet. It also still
  exits `79` for a bundle only a `requires` edge reaches, when 0.15.1 last wrote
  the plugin and its `include` lists no bundle. Select `<plugin>` in both cases.
- Offline over a `marketplace.lock` 0.15.1 wrote, `grim export plugin`,
  `grim export marketplace` and `grim update --marketplace`, whole or with a
  selector, exit `0` where 0.15.1 exited `81`. That holds while the tag cache
  answers every tag the run reads, each included bundle's among them. Otherwise
  they still exit `81`, and so does an export whose pinned content the store
  lacks. An export follows those cached tags and warns what that moved.

**Other paths.**

- `grim add` and TUI Install re-pack every path source, as `grim lock` does.
- `grim remove` and `grim uninstall` beside a bundle with no member list keep an
  artifact the local store or the bundle's stamp shows it provides. Such a lock
  was written by grim 0.3 or earlier, or had its `[[bundle]]` rows cut by hand.
  The entry takes that bundle's stamp, so `grim install` keeps exit `0`. Any
  other artifact drops as on 0.15.1, and the next `grim lock` may resolve a real
  member afresh: run `grim lock` once before such an edit to keep the pins.
- Under `--no-relock`, on a lock 0.15.1 wrote, `grim remove` and `grim uninstall`
  read a dependent as requiring nothing, as 0.15.1 does. An artifact only that
  dependent requires leaves the lock. The next `grim lock` resolves it afresh, so
  its pin moves if its tag moved. Where the local store holds the dependent's
  manifest, a note names both, unless the store shows that the dependent's
  dependency list never reaches that artifact through entries the lock pins.
- Under `--no-relock`, after upgrading, run one online `grim lock` before
  `grim remove` or `grim uninstall`. The lock then records each dependent's
  edges, and the edit keeps the pins they reach. The first `grim install` on a
  lock that holds such a dependent already exits `65` and names that
  `grim lock`. If that `grim lock` exits `78`, settle the conflict it names
  first. If the edit came first, restore the edited config and `grimoire.lock`, run
  that `grim lock`, then repeat the edit to keep the pins. The config is
  `grimoire.toml`, the file `--config` names, or with `--global` the one in
  `$GRIM_HOME`. Where that pair is not in the working directory, as under
  `--config` or from a subdirectory, the note names both by absolute path.
  A lock a hand edit already made stale resolves every tagless pin once, so a pin
  whose tag moved can still move.
- `grim remove` and `grim uninstall` keep the digest of every row they keep and
  write no tag on a tagged pin. A kept pin keeps the tag that resolved it, beside
  the request that survives.
- A key whose declaration left, with surviving edges its pin names only in part,
  keeps its row and leaves the lock stale. The next `grim lock` keeps that pin. If
  its pin names none of them, the row is dropped and the lock stays stale, so the
  next `grim lock` resolves those edges. If every surviving edge is a version
  claim the pin's tag does not rule out, the row stays instead, and the next
  `grim lock` keeps the pin when its version answers.
- An edit that changes the rows of a lock it leaves stale writes a hash no
  declaration produces. Restoring `grimoire.toml` by hand then does not make it
  read fresh. See [`grim remove`][remove].
- When two repositories agree on one digest, a recorded edge in either one answers
  the pin. No tag resolves, and a moved tag moves nothing.
- `marketplace.lock` follows the same rule. `grim update --marketplace` moves its
  pins and an export keeps them. A bundle a plugin reaches, by include, by
  `requires` or through another bundle, keeps its pin in the rows below it, where
  `bundle_tag` reads `<tag>@<digest>`. A run on the whole plugin moves it, and so
  does a `<plugin>:<bundle>` pick of that bundle. A pick of a bundle that nests it
  moves it only where the plugin records no digest for it. Every other write keeps
  it, whichever parent reaches it, and so does `grim export`.
- A plugin 0.15.1 wrote records no digest. Its first write that covers the whole
  plugin follows each bundle's tag and records the digest: an export of the changed
  plugin, or `grim update --marketplace` on it. The export warns once, naming the
  bundle and every row below it that changed. That includes rows below a nested
  bundle that was swapped or let go.
- A `<plugin>:<member>` update keeps every row outside its selection as the lock
  holds it and records no digest, as 0.15.1's member update did. A kept row with no
  tag in a plugin that records a digest was rewritten by 0.15.1 since. A warning
  names `grim update --marketplace` on the plugin, which records its tag.
- `grim lock --offline` on a clean lock with a bundle succeeds from the lock's
  own rows. It warns when the store no longer holds the bundle's manifest.
- An offline run warns about each pin it moved through the tag cache, which can
  predate the lock. It also warns about each row a tag read added or dropped.
  That covers an export and a `[[bundle]]` row's own pin. A marketplace warning
  names the plugin.
- An offline export or member update whose recorded bundle digest the store
  lacks exits `81` and writes nothing. A plugin 0.15.1 wrote records no digest,
  so these runs exit `0` there, as listed above.

**If part of the team stays on 0.15.1.** Observed on a 0.15.1 build:

- It reads a lock with tags. `status`, `install` and `lock` exit `0`, and
  `install` writes the pinned bytes even after the tag moved. A project with a
  settings package is the exception, because 0.15.1 refuses the settings kind.
  See [Forward compatibility][stability-forward-compat].
- A project with [declared dependencies][dependencies-new-grim] is an exception
  too. 0.15.1 refuses the lock's dependency rows, so its `status` and `install`
  exit `78`. Its `lock`, `add` and `update` read that lock as absent and exit
  `0`. They move every pin whose tag moved and drop the dependency rows.
  `update` also deletes the files of those dependencies.
- A plain `grim remove` or `grim uninstall` relocks like `grim add`. In a project
  with declared dependencies it writes the dependent's edges, and 0.15.1 then
  refuses that lock, as above. A team that keeps 0.15.1 passes `--no-relock`,
  and the edit then drops what only a dependent requires, as 0.15.1 does. The
  TUI delete always relocks.
- Its writes strip the tags, and its `grim lock` and `grim add` still roll every
  moved tag. When the lock's hash matches `grimoire.toml`, the next write by
  0.16.0 or later reads it as clean, keeps those pins and adds the tags back.
- While both versions write, every `pinned` line changes at each hand-over. No
  digest changes unless a tag moved under 0.15.1.
- A `grim remove --no-relock` by 0.16.0 that leaves the lock stale can keep a row 0.15.1's
  `remove` drops. When it also changes the lock's rows, it writes a hash no
  declaration produces. 0.15.1 reads that lock as stale.
- On such a lock 0.15.1's `status` reads `stale` on every row and `install`
  exits `65`. Its own `grim lock` resolves from scratch and exits `0`, or `78`
  where the sources disagree. Offline it exits `69`, unless no bundle is
  declared and its tag cache holds every tag.
- It reads a `marketplace.lock` whose `bundle_tag` holds a digest, and a fresh export
  leaves the file alone. Its member update writes the value back. A row it resolves
  again loses the digest, and a whole update or a stale export does that to every
  row. Where no row records a digest, the next write by 0.16.0 or later follows the
  bundle's tag and records one.
- It exits `0` when a recorded bundle's manifest is gone, because it reads no digest.
  0.16.0 exits `79` on that lock until a run on the whole plugin moves the bundle.

**If 0.15.1 ran `grim remove` on a stale lock.** It restamps such a lock, so
after an edit from `a:1` to `a:2` the lock reads as clean. The pin keeps the old
digest under the new tag: `a:2@<digest of a:1>`. Any 0.15.1 `remove` or
`uninstall` does this, of any artifact. That includes a lock this grim left
stale.

Only a resolve can tell this from a clean lock, and a resolve at upgrade would
move every moved tag. To find such a pin, run
`grim status --check --format json`, whose row reads `update_available: true`.
Then run `grim update <name>`.

**If a script reads the JSON.** The [report shapes][json-shapes-items] gain
these:

| Report | New | Meaning |
|---|---|---|
| `lock` | `disposition` on every row | `added`, `carried`, `moved` or `dropped`, against the previous lock |
| `lock` | `action: "dropped"` on a new row | A pin no longer in the lock, named in `pinned` |
| `add` | `moved` | The pins this add moved, the target included when it moved, `[]` when none |
| `add` | `dropped` | The pins this add took out of the lock, `[]` when none |
| `status` | `moved_nested_bundles` | The moved nested bundles a row reaches, `null` unless `--check` ran |
| `update` | `action: "restored"` | Files this run wrote at an unchanged pin, `old` equal to `new` |

A consumer that treats `action` as a closed enum meets two new literals, `dropped`
on `lock` and `restored` on `update`. `dropped` arrives on a new row for a pin no
longer in the lock. On a fresh runner with no install record, `update` rows read
`restored` where they used to read `unchanged`.

`grim install` rows read `unchanged` where they read `updated` for an output this
pass does not write, such as one of a client outside the target.

**What to do.**

1. Run `grim lock` once with the new grim before you hand-edit `grimoire.toml`,
   then commit its diff. That diff only adds tags unless the project uses
   [declared dependencies][dependencies-new-grim]. Then it also records their
   edges, settling each as a fresh resolve does, and 0.15.1 refuses that lock.
   An edit first makes the next write resolve every tagless pin once. One
   warning names those pins and says which moved.
2. Replace `grim lock` with `grim update` in any job that relied on it to roll
   tags forward.
3. Upgrade the team and CI together if you can, which avoids the churn above.

The compatibility contract behind this note is in
[Additive fields][stability-additive].

**A held-back request is reported.** A direct declaration's pin has always won
over what a dependency asks for, and that is unchanged. `grim add`,
`grim update` and `grim lock` also warn once per artifact when a new or moved
parent asks for a reference that resolves to another digest than the held pin.
A path parent counts when it is new or its content changed.

The warning names the requester, the requested reference and the pin. It offers
`grim update -- <name>` to re-read the declared tag, or declaring the requested
reference. A declaration pinned by digest is offered only the second. Exit
codes, JSON and the written lock are the same as before.

The probe reads at most 64 distinct references and stops after 60 seconds per
run, dropping the remaining warnings without a message.
[`grim status --check`][status-check] lists the cases that still stand, a
declared bundle's included. An offline run and a marketplace part run print
none. See [a pin that holds back a request][lock-held-back].

## A pool reader joins the pool beside a pool writer {#shared-pool-auto-join}

Some clients read the cross-vendor `.agents/skills` pool but install into a
directory of their own: [OpenCode][gap-shared-pool], Cursor, Copilot, Warp,
Droid, Kilo and Cline. Select one of them beside a client that writes the
pool, such as Codex or Gemini, and earlier versions installed each skill
twice. OpenCode then logged `duplicate skill name` on every start and kept
whichever copy it read last.

**What you will see.** Such a reader now installs its skills into the pool
whenever a pool writer is in the set, so each skill exists once. An existing
two-copy install moves on the next `grim install`, bare `grim update`, or
`grim update` that names or reaches the skill. That run removes the reader's own
copy, and [`grim status`][status] reads `installed` afterwards. A named update
that leaves the skill out leaves its copies too. `status` lists the pool path
under `outputs_pending` until one of those runs. `grim update` reports the move
as `restored`, and `grim install` as `updated`. A copy you
edited by hand is never deleted. grim keeps it and warns, naming both paths,
so you can merge your edit and delete the extra copy yourself.

**`shared_skills = false` now persists.** The
[`[options.vendors.<name>].shared_skills`][options-vendors] key used to accept
only `true` as a stored value. Setting `false` removed the entry, because
`false` was the default. It is now a third answer, "always use the client's
own directory", so [`grim config set`][config] stores it, `get` prints it, and
`config list` shows the row. `grim config list --all` reports the key's default
as `null`, meaning automatic, where it used to report `false`. Unsetting the
key returns the client to the automatic choice.

**What to do.** Nothing, in most cases. To keep the old layout for one client,
set its `shared_skills` to `false`. A downgrade to an earlier grim writes the
reader's own copy again beside the pool copy: two copies, but nothing is lost.

## A project install now adds your global clients {#global-clients-join}

In a project with no `--client` and no project `[options].clients`, grim used to
install into the detected clients alone. It now installs into the detected
clients plus the clients in your *global* `[options].clients`.

**What you will see.** A global `options.clients = ["claude"]` now installs
Claude's output into every such project, marker or not, and creates its
directory. `grim install` reports the new outputs as `installed`, and
[`grim status`][status] lists them as pending until then. `--client` and a
project list still decide alone, and a run with an empty global list behaves as
before. `grim update` reaps no client under the union, because the set is not an
explicit one.

`grim install` prints one stderr line, `clients: claude (global), opencode
(detected)`, except under `--progress json` or `--progress none`. `grim status`
prints it as a note. Stdout and `--format json` are the same as before. A global
config that does not load is warned about and read as an empty list, so a
project keeps its exit code. A project that names its own clients does not read
the global list, so it draws no such warning. To opt out, set a project
`[options].clients` or pass `--client`. See [the client
matrix](./clients.md#matrix).

## A rule can no longer ship a support directory {#rule-support-dir}

**Breaking.** From grim 0.16.0 a rule packs to its `.md` file alone. A
directory beside it that shares its stem (`rules/<name>/`) may hold only
`README.md`, `logo.png` and `logo.svg`. None of them is packed. Any other file
refuses the build with exit `65`.

This covers `grim build`, `grim release` and `grim publish`. A rule declared
by local path is refused the same way by `grim lock`, `grim update`,
`grim add <path>` and `grim install <path>`. `grim status` on an already-locked
path rule that gained a file exits `0`, reports it `outdated` and prints the
refusal as a warning.

**Why.** Clients that read `rules/` recursively load every file in a support
directory as a rule. grim's repair was a `claudeMdExcludes` entry in one Claude
`settings.json`. Claude ignores it when the repository is loaded from another
directory. Qoder has no usable exclude key, and the other clients were never
audited. Dependencies replace the support directory.

**Who is affected.** A publisher whose rule has a `rules/<name>/` directory
with files other than the three above. A rule with no such directory publishes
as before. A rule republished unchanged from a tree with `rules/<name>/README.md`
gets a new digest, because the README no longer rides the package.

No `.grimignore` is read in the directory, so one there is a stray file too.
Only grim's built-in junk defaults, such as `.DS_Store`, are skipped.

**The fix.** Move the depth files into a skill, require the skill from the
rule, and name it in the rule body:

```markdown
---
metadata:
  grim.requires.skills.architecture-guide: "ghcr.io/acme/skills/architecture-guide:1"
---

Load the `architecture-guide` skill for the worked patterns.
```

The skill must stay model-invocable. For Claude Code, never set
`claude.disable-model-invocation: "true"` on it. It may set
`claude.user-invocable: "false"` to hide it from the `/` menu. The
[worked example][rule-with-lookup-data] has the full files, and the
[requires grammar][requires] has the reference syntax.

**What consumers of an old package see.** A rule published with a support
directory installs as before. Its files land under `rules/<name>/`. Claude gets
its `claudeMdExcludes` entry. grim prints one warning per such rule when it
writes files, and none on a no-op install:

```text
rule '<name>' ships a support directory, which is deprecated: its files load as extra rules in some clients. Ask the publisher of <registry>/<repository> to move them into a skill the rule requires; grim 0.16.0 and later no longer publish such a rule (https://grimoire.rs/upgrading.html#rule-support-dir)
```

Updating to a single-file version removes the directory and the
`claudeMdExcludes` entry, and the key itself when it empties. See [the Claude
exclusion][claude-md-excludes].

## An agent's directory may hold only catalog files {#agent-companions}

**Breaking.** From grim 0.16.0 an agent packs to its `.md` file alone. The
directory beside it sharing its stem (`agents/<name>/`) may hold only
`README.md`, `logo.png` and `logo.svg`, and none of them is packed. Any other
file refuses the build with exit `65`, on every source listed under [the rule
change][ref-rule-support-dir]. A stray file there used to be ignored silently.

**What you will see.** Before 0.16.0 the three files rode the package, and
`grim fetch <ref> --path <name>/README.md` returned the README. Since 0.16.0
that fetch exits `1` with `no file '<name>/README.md' in this artifact`. An agent
republished unchanged from a tree with companions gets a new digest. Catalog
UIs read the README and logo from the [description lookup][entry-readme]
instead.

**The fix.** Delete the stray files or move them out of `agents/<name>/`. Files
the agent needs at run time belong in a skill it requires, which
[`requires`][requires] declares the same way as for a rule.

## A skill can no longer carry a Claude plugin manifest {#skill-plugin-manifest}

**Breaking.** From grim 0.17.0 a skill whose root holds a Claude plugin
manifest directory, `.claude-plugin`, is refused. Name matching is
case-insensitive and also catches the spellings a filesystem folds onto that
name, such as a trailing dot or space. Any entry type at the skill root counts,
a directory or a file. The same name below the root is still allowed.

This covers `grim build`, `grim release` and `grim publish`. The check runs on
the files that would ship, so an entry [`.grimignore`](./artifacts.md#grimignore)
excludes is not refused. A batch `grim publish` checks every skill before its
first push, so a refused skill leaves nothing published, `--dry-run` included.

A skill declared by local path is refused the same way by `grim lock`,
`grim update`, `grim add <path>` and `grim install <path>`. `grim install`,
`grim add` and `grim update` refuse a registry skill that carries the entry, as
do the [TUI][tui] and `grim export plugin` and `grim export marketplace`. The
MCP `grim_render` tool returns a tool error for it. Every refusal exits `65`
with the reason `skill-plugin-manifest`, and the message reads:

```text
a skill can no longer ship a Claude plugin manifest (since grim 0.17.0)
  found in <dir>/: <entry>
  why: a skill package must not carry code a client loads; that code ships as the consent-gated `mod` kind
  fix: publish it as a mod, ship the plugin through a marketplace, or list <entry> in .grimignore
  see https://grimoire.rs/upgrading.html#skill-plugin-manifest
```

**Why.** A skill package carries instructions, not code a client loads. Code a
client loads belongs to the `mod` kind, which asks for your consent first.

**Who is affected.** A publisher whose skill root holds the entry, and anyone
who installs such a skill, from a registry or from a local path. A skill with
no such entry at its root builds to the same digest and installs the same bytes
as before.

**The fix.** As a publisher, pick one:

- ship the client-loaded code as the consent-gated `mod` kind,
- ship the plugin through a marketplace, with
  [`grim export marketplace`][export-marketplace],
- list the entry in `.grimignore`, when it was never meant to ship.

As a consumer, install a version without the entry, or run
`grim remove skill <name>` to drop the declaration. A fresh refusal writes
nothing for any client, and every other declared row still installs.
`--force` does not lift it.

**Already installed.** grim does not delete what an earlier version wrote.
Every install-type run fails with exit `65` for a skill whose installed
files hold the entry. That covers `grim install`, `grim add <other>`,
`grim update` with no clean version, and the TUI. The run leaves its files, `state.json` and `grimoire.lock`
byte-unchanged. `--offline` and `--force` give the same result.

Two residuals stay until you act. The files remain on that machine until
`grim update` moves the skill to a version without the entry, or
`grim uninstall skill <name>` removes it. [`grim status`][status] still reads
the skill `installed`, exits `0` and keeps its JSON as before. It adds one
line on stderr that names the skill.

**Reach.** The refusal also fires for an installed record whose output sits
under a client outside `--client`, because every recorded output is checked. A
dev install (`grim install ./path`) that carries the entry makes `grim install`
and `grim update` exit `65` with the reason `skill-plugin-manifest`.
`grim status` keeps exit `0` with its stderr line, and
`grim uninstall skill <name>` succeeds. A dev install of a different directory
is not refused by a stale dev record elsewhere.

**Grims before 0.17.0.** They still build and install such a skill, and this
change cannot reach them. Upgrade every machine and CI job that builds or
installs skills. Run on a machine where `grim uninstall` removed the files, such
a grim reinstalls the skill.

## Each package's own README and logo become its description {#package-readme-companion}

`grim publish` used to give every entry the repository-level README and logo.
Since 0.16.0 it looks for each entry's own first. For a skill or hook that is
`<path>/README.md` and `<path>/logo.svg` or `logo.png`, then `<stem>.README.md`,
`<stem>.svg` and `<stem>.png` beside the directory.

A rule or agent looks in `<path without .md>/`, then beside the file. An mcp,
bundle or settings entry looks only beside its `.toml` file. README and logo
each fall back to the top level on their own.

**What you will see.** A repository with per-package READMEs or logos publishes
a different companion on its next run, even at an unchanged version. The
artifacts are skipped and each companion is re-pointed, so
`grim fetch --description` returns the package README. The changelog still
comes from the top level, and no artifact's digest changes. A repository
without per-package files publishes as before.

**Breaking.** From 0.16.0 an SVG wins over a PNG at every level, including the
top-level lookup. A repository with both `logo.png` and `logo.svg` in the same
place publishes the SVG on its next run, where earlier releases published the
PNG. To keep the PNG, delete the SVG or set `logo = "logo.png"` in
`[description]`.

To turn the README lookup off, set `[description] entry_readme = false`. The
logo lookup has no toggle. Give an entry a `[<kind>.<name>.description]` table
to pin everything for it. A top-level `[description]` table that sets files but
no `readme`, next to a root `README.md`, now warns that the README is not
published. See [the lookup and its precedence][entry-readme].

## Releases stop moving a float to a lower version {#release-floats}

From 0.16.0 `grim release` and `grim publish` with the cascade on leave `X.Y`,
`X` and `latest` on a higher version. After 2.9.0, a release of 2.3.7 moves `2.3`
and keeps `2` and `latest` on 2.9.0. grim names each kept float on stderr and in
`floats_kept` in the JSON report. `tags` lists only the tags that point at
the release.

A real cascading release reads each float first and fails closed with `69`, `80`
or `81` before any tag moves. A cascading `release --dry-run` and
`publish --dry-run` read the floats too, but never fail on it. When a read fails,
or offline, the dry run warns once on stderr and plans every float moving, as
0.15.1 did, with `floats_kept` `[]`. `--no-cascade`, a prerelease and a non-semver tag read nothing. Floats a backport
already moved down stay where they are. Publish a newer release to move them, or
retag with another OCI tool.

A float whose current version is a prerelease is the exception: it always moves
to the new release, whatever the precedence. `latest` on 2.0.0-rc.1 moves when
you release 1.9.0. `grim release` never cascades a prerelease, so a float sits on
one only when someone pushed the tag by hand.

## A dev-install that meets a bundle member or dependency is refused {#dev-install-collision}

A dev-install and an artifact the lock brings in share one install record and
one destination. The lock brings one in through a bundle or a dependency. grim
0.15.1 let either side replace the other's files. It exited `0` with no message.

**What you will see.** Since 0.16.0 the run exits `64` and writes nothing.
Three cases refuse:

- A `grim install <path>` whose name the lock already installs.
- A [`grim add`][add] whose bundle members or dependencies include a
  dev-installed name. It leaves `grimoire.toml` as it was.
- A [`grim install`][install] that would write a locked artifact over a dev
  record.

**What to do.** Rename the local skill, rule or agent, or
[`grim uninstall`][uninstall] the other copy first. To replace a dev copy with
the locked artifact, rerun `grim install --force`. See
[Dev-install a local path][install-dev].

## A non-regular file at one of grim's own paths exits 74 {#non-regular-file}

A named pipe at a path grim derives itself used to block the open forever.
Three cases show it:

- A pipe at `$GRIM_HOME/grimoire.toml` hung every command that loads the global
  config.
- A pipe at the install state hung `grim status`.
- A pipe at `$GRIM_HOME/hooks/dispatch.json` hung the `grim-hook` launcher on
  every client tool call.

**What you will see.** Since 0.16.0 grim refuses anything that is neither a
regular file nor a directory. The message is `not a regular file` and the exit
is `74`. It covers the global config, the locks and the install state. It also
covers the hook, settings, catalog, tag and blob files under `$GRIM_HOME`, and
the client files grim edits.

A missing file is still absent, and a symlink is still followed. A path you name
yourself, such as `--config`, `publish.toml` or `marketplace.toml`, still
accepts a pipe. See [Non-regular files][json-error-document].

**What to do.** Remove the pipe or device.

## Smaller notes {#smaller-notes}

- **A Claude marketplace entry no longer carries `documentationUrl` or
  `supportUrl`.** Claude defines them only in `plugin.json`, and
  `claude plugin validate` reports them as unknown fields in an entry. Since
  0.16.0 [`grim export marketplace`][export-marketplace] writes them to the
  plugin's `plugin.json` and leaves them out of the entry. Qoder entries are
  unchanged. Export again to move them. A Claude plugin that sets a
  `documentation` or `support` link gets a new version suffix on the next
  `grim export`, with no source change. The suffix hashes the rendered tree,
  and `plugin.json` now carries the two links.
- **A Copilot MCP server with `client_id` and `scopes` is written.** grim
  used to skip a server whose `[server.oauth]` block set scopes. Since 0.16.0 it
  writes `oauthScopes` beside `oauthClientId` in `.github/mcp.json` and in the
  global `mcp-config.json`, and not in `.vscode/mcp.json`. A same-named `mcpServers.<name>` entry you added by hand
  makes `grim install` exit `65` until you delete it or pass `--force`.
- **Junie receives an MCP server's `timeout`.** grim used to drop it. Since
  0.16.0 a value from 1000 to 3600000 milliseconds is written as `timeout`. Any
  other value is not written, and grim warns.
- **A Kilo global agent with an expansion token is skipped.** Kilo substitutes
  `{env:NAME}` and `{file:path}` in the body of a global agent. Since 0.16.0
  `grim install --global` skips such an agent for Kilo and warns with the
  token. Project scope is unchanged ([agent limitations][agents-limitations]).
  An agent an earlier grim installed stays in place while its pin holds.
  `grim update --global` to a version that holds a token removes the Kilo copy,
  and `grim status` then reports the agent as `missing`.
- **An unusable `KIRO_HOME` falls back to `~/.kiro`.** Kiro ignores a
  `KIRO_HOME` that names a filesystem root, your home directory or an ancestor
  of it. grim used to write there. Since 0.16.0 grim writes to `~/.kiro`
  instead, as Kiro reads it. The next `grim install --global` moves what an
  earlier grim wrote under the old value and leaves your own files alone. A
  relative value is still followed.
- **Settings accept more values.** 0.16.0 accepts Codex
  `/tui/notification_method` `osc777`, Copilot `/effortLevel` `none`, `minimal`
  and `max`, Antigravity `/agentMode` `""`, and Kiro `/chat.showThinking`
  `expanded`, `collapsed` and `off`. A project Claude `/permissions/defaultMode`
  takes `dontAsk` and `manual`. Cursor `/network/useHttp1ForAgent` and Kilo
  `/memory_model` are new rows. See [settings][settings].
- **`grim uninstall` keeps an emptied JSON container that holds a comment.**
  Before 0.16.0, removing the last entry of an `mcpServers`-style object, an
  `instructions` array or a hook list removed the container too. That deleted a
  comment inside it, in a JSONC file such as OpenCode's `opencode.json`.

  Since 0.16.0 the container stays, empty, with the comment. A container with no
  comment is removed whole as before. The same holds when a hook's registration
  is removed.
- **`--log-level` is applied.** Before 0.16.0 the flag was parsed and ignored.
  Since 0.16.0 it sets the level (`off`, `error`, `warn`, `info`, `debug` or
  `trace`) and wins over `GRIM_LOG`. An invalid value prints one line and the
  run continues. So does a `GRIM_LOG` value that does not parse or is a bare
  word that is not a level. A script that passed a level and saw no change will now see
  that output.

- **The `--dry-run` preview digest equals the real push digest from 0.15.0.**
  Before that, the preview of `grim release` and `grim publish` printed a
  non-authoritative hash, bundles and MCP servers included. From 0.15.0 it
  hashes the exact bytes a real push sends.
- **A live symlink at an install destination now exits 65, not 74.** A
  symlink-to-directory at a destination grim was about to write used to abort
  the whole install with an I/O error, because the footprint hash followed the
  link and read a directory as a file. It is now refused as an untracked
  destination — same `forceable: true`, so `--force` completes it. A symlink to
  a *file* still adopts exactly as before.
- **`grim fetch --format json` and the MCP `grim_fetch` tool** now populate
  the existing optional `warnings` array for `codex`, `gemini`, `zed`, `amp`
  and `antigravity`, where they previously emitted none. The field already
  documented "projection typo guards" as its content; nothing was added,
  removed, or retyped.
- **`grim config registry fields` and `grim config list --format json` emit
  two more rows.** The addressable per-registry field set grew from three
  (`oci`, `index`, `default`) to five with the [browse
  filters][browse-filters] — `include` and `exclude` joined it. Rows are
  **appended** to the existing `{"items": […]}` list and nothing was removed,
  renamed or retyped, so a consumer indexing the first three positionally is
  unaffected; one that assumed the list had exactly three entries will see
  five. Field positions are frozen and the list is append-only.
- **`grim search`, `--format json`, and the MCP `grim_search` tool drop weak
  hits by default now.** A hit below `options.search_min_relevance` percent
  of the best score is hidden. A stderr notice says how many. Run
  `grim config set options.search_min_relevance 0` to list every match
  again, or add `--global` outside a project. Prose fields (summary,
  description, and the namespace) now match by word prefix, not by fuzzy
  subsequence.
- **`grim config list --all` gains one more row.** The new
  `options.search_min_relevance` key is appended at the end, with the usual
  type, title, description, and default metadata. Existing rows keep their
  positions.
- **An `index` source with more than 500 entries lists every entry.** The
  500-repository cap used to window index sources as well. A query, a
  [browse filter][browse-filters], `grim rate` and `grim status --check`
  reached only the first 500 rows, so `grim search` over a large index returns
  more rows. An index past 100,000 entries or 128 MiB decoded fails its fetch.
- **An `oci` source lists every repository.** The `_catalog` walk follows the
  registry's own paging to the end and no longer stops at 500. The first
  browse of a large registry takes longer. While it builds, other `grim`
  commands serve the rows built so far, and the source reads `capped: true`
  until the build finishes. An interrupted build resumes on the next command,
  and a refresh downloads a manifest again only when its digest changed. An
  `oci` cache an earlier grim capped at 500 rebuilds on first use, reusing the
  rows it already has.
- **The `oci` cap warning has one new wording.** A source whose listing is
  incomplete now warns `catalog for source '<name>' is incomplete: its listing
  has not finished, so results and the total are a lower bound; the next online grim search retries it`. The JSON `capped` and `truncated` fields keep their
  meaning, a lower bound on `total`, and no field is added or removed.
- **An older grim shows a build in progress with its 500 wording.** Run
  against the same `$GRIM_HOME`, 0.12 through 0.14 read a cache that is still
  being built as capped and warn `capped at 500 repositories` until the
  cache's one-hour lifetime expires. Nothing breaks. If it rebuilds the cache
  itself, it writes a 500-row cache that this grim then continues.
- **A cached index listing capped at 500 rebuilds on first use.** An earlier
  grim cached such a listing with `truncated: true`. This grim rebuilds it on
  the next command instead of serving it until the one-hour TTL expires. If
  that rebuild fails, it serves the capped rows with the incomplete-listing
  warning. `grim search --refresh` forces the rebuild.
- **`grim search` gains `total`, `truncated`, `--limit` and `--offset`.** The
  search document carries `total` and `truncated` beside `items` and
  `sources`. The `--limit` flag cuts the printed rows and `--offset` skips
  rows first, so a script can read every page. The MCP `grim_search` tool
  takes the same `limit` and `offset`. All four are additive.
- **A failed refresh serves the cached catalog.** A source that was
  unreachable, answered `5xx`, sent a body over the size cap or sent an
  unparsable file used to return an empty group. When a cached catalog
  exists, grim serves its rows and warns with the error and the time the
  cache was built. `grim rate` resolves against those cached rows instead of
  exiting `79`.
- **`ok: false` no longer means no rows.** A consumer that read it that way
  will see rows beside it, because the `sources` array still reports the
  failure while `items` carries the cached rows. `grim status --check` uses
  the cached rows too, and reads `null` only when no cache exists. With no
  cache the source degrades to an empty group, and the exit code stays `0`
  either way.
- **Codex MCP servers pick up a shorter startup wait.** A descriptor's
  `timeout` (milliseconds) now renders as `startup_timeout_ms` in Codex's
  `config.toml`, so a short `timeout` actually shortens Codex's startup
  wait — before it had no effect there. An artifact installed before this
  release keeps its old bytes until the pin changes (`grim update`).
  `--force` alone does not rewrite it: delete the server's
  `[mcp_servers.<name>]` table from `config.toml`, then run `grim install`.
- **Two more Claude keys render instead of warning.** `claude.background`
  (skill) and `claude.omit-claude-md` (agent) are now known keys that
  render natively — an unknown key used to warn and drop. Values must be
  `true` or `false`; any other literal now fails `grim build` (exit 65)
  and a fresh install. Same rule as above: an artifact installed before
  this release keeps its old bytes until the pin changes (`grim update`).
  `--force` alone does not rewrite it: delete the rendered skill or agent
  file, then run `grim install`.
- **A global MCP server with a `${VAR}` reference registers for Copilot
  CLI.** grim used to skip it, because Copilot CLI did not expand
  references in `mcp-config.json`. Current releases do (verified against
  CLI 1.0.88), so grim writes the reference as authored.
  `grim status` lists the missing registration under `outputs_pending`, and
  the next `grim install` adds it without touching the other clients'
  entries. If you worked around the old skip by hand-adding a same-named
  `mcpServers.<name>` entry directly in `~/.copilot/mcp-config.json`, grim
  now refuses to install over it as untracked — delete your hand-added
  entry, or run `grim install --global --force` to replace it with the
  `${VAR}` form. Copilot CLI releases older than about April 2026 pass an
  `env` reference through unexpanded rather than expanding it. See
  [Environment references][env-refs].
- **Rules install for Antigravity.** grim used to skip every rule for
  `antigravity`. It writes `.agents/rules/<name>.md` in a workspace and
  `~/.gemini/config/rules/<name>.md` globally. A scoped rule gets
  `trigger: glob`, any other rule `trigger: always_on`. An existing Antigravity
  install shows the new file under `outputs_pending` in `grim status`, and the
  next `grim install` writes it without touching other clients. A
  hand-written file already at that path is refused (exit `65`) until you
  remove it or pass `--force` ([Antigravity][gap-antigravity]).
- **A project MCP server reaches Copilot CLI.** grim writes a Copilot
  server into `.github/mcp.json` as well as `.vscode/mcp.json`, because the
  CLI does not read the VS Code file. An install from an earlier release
  lists `.github/mcp.json` under `outputs_pending`, and the next
  `grim install` writes it without touching the VS Code entry. If you
  hand-added a same-named `mcpServers.<name>` entry to `.github/mcp.json`,
  grim refuses to install over it as untracked (exit 65). Delete yours, or
  run `grim install --force`. A workspace `.mcp.json` takes precedence over
  `.github/mcp.json` in the CLI, as [MCP limitations][mcp-limitations]
  explains.
- **An MCP server whose `[server.oauth]` block sets only `client_id`
  registers for Copilot.** grim used to skip every oauth-bearing server for
  Copilot. It writes the client ID as `oauthClientId` (and
  `oauth.clientId` in `.vscode/mcp.json`). A block with scopes, a callback
  port, or a metadata URL is still skipped with a warning naming the field.
  A same-named entry you added by hand is refused as untracked (exit 65)
  until you delete it or pass `--force`.
- **Junie receives agents from this release on.** grim used to decline
  them. It writes `.junie/agents/<name>.md`, or `~/.junie/agents/<name>.md`
  with `--global`. `grim status` lists each missing agent under
  `outputs_pending`, and the next `grim install` writes it. The other
  clients' files stay untouched.
  - **A hand-written agent of the same name** in that directory is
    untracked, so grim refuses to install over it (exit 65). Delete yours,
    or run `grim install --force`.
  - **A name Junie rejects**, with a leading digit or a `.`, is skipped for
    Junie with a warning and never reported as pending.
  - **The `junie.permission-mode`, `junie.reasoning-level` and
    `junie.max-turns` agent keys render natively.** An unknown key used to
    warn and drop. A bad literal (outside the enum, or not an integer) now
    fails `grim build` (exit 65) and a fresh install. No Junie agent was
    rendered before this release, so no existing file keeps old bytes.

  See [Junie][junie-gap].
- **A global MCP server registers for Cline.** grim used to decline MCP for
  Cline entirely. It writes the flat entry into the file the Cline CLI and VS
  Code extension share, `~/.cline/data/settings/cline_mcp_settings.json`,
  under Cline's own lock. `grim status --global` lists the missing
  registration under `outputs_pending`, and the next `grim install --global`
  adds it. A same-named `mcpServers.<name>` entry you added there yourself
  makes that install exit **65**. Delete yours, or run
  `grim install --global --force` to replace it.
- **A project-scope MCP install warns for Cline.** Cline has no project MCP
  file, so grim names it in a warning and writes nothing for it.
- **Droid now installs agents and MCP servers.** An agent lands as a custom
  droid in `.factory/droids/<name>.md`, and an MCP server as an entry in
  `.factory/mcp.json` (`~/.factory/` with `--global`). Before, both were
  skipped for Droid. `grim status` lists the new outputs under
  `outputs_pending`, and the next `grim install` writes them without touching
  other clients. A file or a same-named `mcpServers` entry you added there by
  hand is refused as untracked (exit `65`) until you remove it or run
  `grim install --force`. That includes the copy Droid's UI writes to
  `~/.factory/mcp.json` when you toggle a project server. `droid.reasoning-effort`
  (`low`, `medium` or `high`) now renders instead of warning; any other
  literal fails `grim build` (exit `65`). See [Droid's entry][droid-gap].
- **The TUI now asks before acting on more than one artifact.** Pressing `i`,
  `u`, or `d` on a marked set or a selected group opens a confirmation naming
  the count and source before anything runs. A single artifact still acts on
  the first press.
- **Three more Copilot agent keys render instead of warning.**
  `copilot.disable-model-invocation`, `copilot.user-invocable` (both bool),
  and `copilot.target` (`vscode` or `github-copilot`) are now known keys
  that render natively — an unknown key used to warn and drop. A bad
  literal (not `true`/`false`, or a `target` outside the two-value enum)
  now fails `grim build` (exit 65) and a fresh install. An artifact
  installed before this release keeps its old bytes until the pin changes
  (`grim update`). `--force` alone does not rewrite it: delete the rendered
  agent file, then run `grim install`.
- **An OpenCode agent with an invalid `opencode.color` or `opencode.steps`
  now installs with the field dropped, not rejected wholesale.** OpenCode's
  own schema accepts only `#RRGGBB` or one of seven theme names for
  `color`, and a positive integer for `steps`; a bad value used to reach the
  written agent file unchecked, and OpenCode would then refuse its entire
  config — every agent and verb, not just the offending one. grim now
  validates the lifted value at install time and drops it with a warning
  instead. An existing broken install repairs itself on the next pin change
  that touches the agent. `--force` alone does not repair it: delete the
  rendered agent file first, then run `grim install` to repair it right
  away. See the [`opencode.*` agent registry][vendor-metadata-opencode].
- **An MCP server with a `[server.oauth]` block now registers for OpenCode
  and Zed when they can carry it.** grim used to skip such a server for
  both. OpenCode now gets an `oauth` object when the block sets no
  `auth_server_metadata_url` and no `callback_port = 0`. Zed gets one when
  the block sets only a literal `client_id`; a `${VAR}` id still skips,
  because Zed expands no references. Any other block still skips, and the warning now names the
  fields that could not be carried. The next `grim install` writes the new
  entry without touching the other clients' entries.
  If you worked around the old skip by adding a same-named entry to
  `opencode.json` (`mcp.<name>`) or Zed's `settings.json`
  (`context_servers.<name>`) by hand, grim now refuses to install over it
  as untracked (exit 65). Delete your entry, or run `grim install --force`
  to replace it. See [the oauth block][mcp-oauth].
- **Goose and Kilo install agents.** Earlier releases skipped an agent
  artifact for both, and this release writes it to the paths listed under
  [agent install locations][agent-locations]. On a project that already has
  agents installed, `grim status` lists the new files under
  `outputs_pending`, and the next `grim install` writes them. A file you
  placed at one of those paths by hand is refused as untracked (exit 65).
  Delete it, or run `grim install --force`.
- **Gemini CLI no longer receives a server's `timeout`.** Gemini applies
  that value to every tool call as well as startup, so a descriptor tuned for
  a quick start also cut long tool calls short. grim now drops it with a
  warning, and Gemini's 10-minute default applies. An entry installed before
  this release keeps its `timeout` until the pin changes (`grim update`).
  `--force` alone does not rewrite an entry that is still intact. To drop it
  now, delete the server's entry under `mcpServers` in `.gemini/settings.json`
  (globally `~/.gemini/settings.json`, or `$GEMINI_CLI_HOME/.gemini/settings.json`
  when that is set) and run `grim install`. An entry you edited yourself reads `modified` as
  before, and grim leaves it alone unless you pass `--force`. See
  [`timeout`][mcp-server-table].
- **MCP servers now register for Warp.** grim writes them into
  `.warp/.mcp.json`, or `~/.warp/.mcp.json` with `--global`. `grim status`
  lists the missing Warp registration under `outputs_pending`, and the next
  `grim install` adds it without touching other clients' entries. A server
  using a `${VAR}` reference, any `oauth` field or the `ws` transport is
  skipped for Warp with a warning, as the next entry describes. If you already added a same-named server to
  that file by hand, grim refuses to install over it (exit 65): delete your
  entry, or pass `--force` to replace it. Warp can also read Claude's
  `.mcp.json`, so with both clients selected a server can show up twice in
  Warp. See [Warp: MCP][clients-warp-mcp].
- **A server a client cannot represent no longer makes every install report
  `updated`.** Some clients skip some servers with a warning. Warp skips a
  `${VAR}` reference, and Copilot CLI skips a url invalid before expansion.
  Cline skips any oauth block. grim used to count that skipped file as
  missing, so each `grim install` re-ran the MCP pass. Now the install
  reports the server `unchanged` and writes nothing. `grim status` may still
  list that client under `outputs_pending` for a registry artifact, because
  status reads no server descriptor offline.
- **A plain table escapes hidden characters in a record.** Every plain table
  prints a hidden code point from a registry or index record as `\u{hex}`.
  That covers control characters, bidi controls, invisible format characters
  and tag characters, but not a well-formed flag sequence. A tab or line feed
  inside a cell prints as one space, because a cell never spans lines. JSON
  output is unchanged, and plain output carries [no compatibility
  promise][stability].

<!-- internal -->
[rule-with-lookup-data]: ./guides/dependencies.md#rule-with-lookup-data
[requires]: ./artifacts.md#requires
[claude-md-excludes]: ./vendor-metadata.md#claude-md-excludes
[entry-readme]: ./publishing.md#description-entry-readme
[agents-limitations]: ./agents.md#limitations
[agent-locations]: ./agents.md#locations
[mods]: ./mods.md
[stability-forward-compat]: ./stability.md#limitations-forward-compat
[changelog]: https://github.com/grimoire-rs/grimoire/blob/main/CHANGELOG.md
[mcp-oauth]: ./mcp-servers.md#server-oauth
[git-provenance]: ./publishing.md#git-provenance
[browse-filters]: ./configuration.md#browse-filters
[ratings]: ./ratings.md
[indexer]: ./hosting-an-index.md
[stability]: ./stability.md
[unstable]: ./stability.md#unstable
[status]: ./commands.md#status
[export-plugin]: ./commands.md#export-plugin
[export-marketplace]: ./commands.md#export-marketplace
[marketplace-table]: ./configuration.md#marketplace-table
[plugin-metadata]: ./configuration.md#plugin-metadata
[install]: ./commands.md#install
[compression]: ./publishing.md#compression
[describe-compression]: ./json-interface.md#describe-compression
[update]: ./commands.md#update
[remove]: ./commands.md#remove
[tui]: ./commands.md#tui
[vendor-metadata]: ./vendor-metadata.md#projection-semantics
[vendor-metadata-opencode]: ./vendor-metadata.md#opencode-agent-registry
[no-clobber]: ./json-interface.md#error-reason
[multi-registry]: ./configuration.md#multiple-registries
[droid-gap]: ./clients.md#gap-droid
[env-refs]: ./mcp-servers.md#env-references
[gap-antigravity]: ./clients.md#gap-antigravity
[mcp-limitations]: ./mcp-servers.md#limitations
[mcp-server-table]: ./mcp-servers.md#server-table
[clients-warp-mcp]: ./clients.md#gap-warp-mcp
[junie-gap]: ./clients.md#gap-junie
[index-discovery]: ./package-index.md#consuming-discovery
[index-backoff]: ./package-index.md#consuming-backoff
[index-stats-rule]: ./package-index.md#consuming-stats
[data-layout]: ./configuration.md#data-layout
[commands-context]: ./commands.md#context
[why]: ./commands.md#why
[uninstall]: ./commands.md#uninstall
[commands-consent]: ./commands.md#consent
[lock]: ./commands.md#lock
[lock-pins]: ./commands.md#lock-pins
[add]: ./commands.md#add
[install-dev]: ./commands.md#install-dev
[json-error-document]: ./json-interface.md#error-non-regular
[status-check]: ./commands.md#status-check
[lock-held-back]: ./commands.md#lock-held-back
[json-shapes-items]: ./json-interface.md#shapes-items
[json-update-rows]: ./json-interface.md#update-rows
[stability-additive]: ./stability.md#frozen-additive-fields
[stability-forward-compat]: ./stability.md#limitations-forward-compat
[dependencies-new-grim]: #dependencies-need-new-grim
[fetch]: ./commands.md#fetch
[describe]: ./commands.md#describe
[gap-shared-pool]: ./clients.md#gap-shared-pool
[options-vendors]: ./configuration.md#options-vendors
[config]: ./commands.md#config
[search]: ./commands.md#search
[settings]: ./settings.md
[json-update]: ./json-interface.md#shapes-items
[status-adoption]: ./commands.md#status-adoption
[checkout-models]: ./guides/shared-skills.md#checkout-models
[plain-http]: ./configuration.md#plain-http-registries

<!-- internal -->
[ref-rule-support-dir]: #rule-support-dir
[ref-logo-svg]: #package-readme-companion
[ref-agent-companions]: #agent-companions
