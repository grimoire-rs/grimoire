// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! The hook artifact format: `hook.toml`, the canonical event/tier model,
//! and the one per-`(vendor, event)` response-projection table.
//!
//! A `hook` artifact is a **directory** artifact (`is_dir_artifact() ==
//! true`): a `hook.toml` manifest at the root plus the payload files its
//! handlers invoke. Installing it materializes the payload once per scope and
//! registers **one grim-owned dispatcher entry per `(client, event, scope,
//! matcher)`** whose command invokes the generated native `grim-hook`
//! launcher — grim, not the vendor, owns matching, ordering, failure policy
//! and response projection. Design record: `.agents/adr/adr_hooks_support.md`
//! (decisions A–Q, contracts C-001…C-014) and
//! `.agents/plans/plan_hooks_artifact_kind.md` (C-015…C-026).
//!
//! Three properties of this module are load-bearing and easy to erode:
//!
//! - **C-021 — the `(vendor, event)` projection table has exactly one
//!   instance, and it is [`RESPONSE_PROJECTION`] here.** Both the render-time
//!   refusal (the `Vendor` hook seam) and the runtime response projector query
//!   it; a second hand-maintained copy would drift, and the drift direction is
//!   "runtime emits a field render-time forbade", which is the Codex
//!   fail-closed bug the table exists to prevent.
//! - **C-018 / C-018b — publisher-authored text never reaches a shell.** A
//!   `matcher` is charset-allowlisted and length-capped at `grim build`
//!   ([`MATCHER_ALLOWED`], [`MATCHER_MAX_BYTES`]), and reaches the vendor's own
//!   *structured* matcher field; the registered command string is assembled
//!   from grim-owned literals plus the resolved absolute launcher path only.
//! - **Canonical breadth is exactly four events** ([`CanonicalEvent`]).
//!   Anything else is native passthrough for one declared vendor via a
//!   `<vendor>.event` key inside the `[[hooks]]` table — never a fifth
//!   canonical variant, and never a *moment substitution* (relocating a
//!   `PreToolUse` guardrail onto `PostToolUse` runs it after the damage).
//!
//! ```toml
//! schema      = 1
//! name        = "shell-guard"
//! description = "Refuse curl-pipe-to-shell in Bash tool calls"
//!
//! [[hooks]]
//! id      = "deny-curl-pipe-sh"
//! event   = "PreToolUse"
//! tier    = "gatekeeper"
//! matcher = "Bash"
//! argv    = ["sh", "${GRIM_HOOK_DIR}/guard.sh"]   # exactly one of argv | command
//! timeout = 30
//! payload = "stdin"
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::install::client_target::ClientTarget;
use crate::install::ignore_set::IgnoreSet;
use crate::oci::ArtifactKind;

/// The manifest version that admits a native `handler`; [`HOOK_SCHEMA_VERSION`]
/// is the one without. grim reads both, and 2 changes nothing else.
pub const HOOK_SCHEMA_NATIVE_HANDLER: u32 = 2;

/// The handler types a `[hooks.<client>] handler` may declare. `command` is not
/// one: a client-run command gets no payload directory, consent check or
/// dispatch-table arming, which only the launcher entry provides.
pub const NATIVE_HANDLER_TYPES: [&str; 4] = ["prompt", "agent", "http", "mcp_tool"];

pub use grimoire_hook_core::{
    CanonicalEvent, DEFAULT_TIMEOUT_SECS, HOOK_SCHEMA_VERSION, HookHandler, HookPayloadMode, HookTier, MATCHER_ALLOWED,
    MATCHER_MAX_BYTES, MAX_TIMEOUT_SECS, MIN_TIMEOUT_SECS, matcher_char_allowed, projection_for,
};
#[cfg(test)]
pub use grimoire_hook_core::{EVENT_ECHO_FIELD, RESPONSE_PROJECTION, VerdictTokens};

/// Manifest file name at the root of a hook artifact.
pub const HOOK_MANIFEST_FILE: &str = "hook.toml";

/// The charset a `[[hooks]]` `id` may use — lowercase-friendly ASCII word
/// characters, `-` and `.`, and nothing else (audit finding P-6).
///
/// `id` was uncharted: `validate` checked only uniqueness, and the value reached
/// a filesystem path interpolation, `GRIM_HOOK_NAME`, the envelope's `hook` field,
/// the audit trail and `tracing` lines. The path sink is now hash-derived
/// (`grimoire_hook_core::pipeline::write_payload_file`), so **this rule is
/// defence in depth rather than the control** — I5's distinction, stated here so
/// no later reader treats it as the thing that stops traversal.
///
/// Deliberately narrower than [`matcher_char_allowed`]: an `id` names one entry
/// within one artifact, so there is no dialect to preserve and no reason to admit
/// `*`, `?`, `/` or `|`. `/` in particular is what made the traversal probe look
/// plausible.
pub const fn hook_id_char_allowed(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')
}

/// Maximum bytes a `[[hooks]]` `id` may carry.
///
/// An `id` is an identifier, not prose: it reaches log lines, the envelope and
/// the audit trail, and a publisher must not be able to write a megabyte into a
/// consumer's terminal through one. Checked **before** the charset, so the value a
/// charset diagnostic quotes is always already bounded — the same ordering
/// [`validate_matcher`] uses and for the same reason.
pub const HOOK_ID_MAX_BYTES: usize = 128;

/// Artifact names the launcher namespace reserves; a hook artifact may not use
/// one, and `grim build` refuses it (exit 65,
/// [`HookError::ReservedArtifactName`]).
///
/// `$GRIM_HOME/hooks/` holds the native launcher (`grim-hook`, `grim-hook.exe` on
/// Windows), the retired shim's `bin/` directory, the
/// dispatch table (`dispatch.json`) and the `payload/` tree of per-workspace
/// payload roots, all beside the **global** per-artifact payload trees — so each
/// is a legal artifact name whose global payload would materialize **over** the
/// directory, and uninstalling that artifact would then drag the launcher, the
/// table, or every workspace's payloads into prune's reach. Attacker T1 (a
/// published hook artifact named `bin`); invariant I1.
///
/// `payload` joined the list when project-scope payloads moved under
/// `$GRIM_HOME` (SEC-1 — see
/// [`hook_dispatch::payload_dir`](crate::install::hook_dispatch::payload_dir)).
/// The earlier note here reasoned that reserving two names was "cheaper and more
/// additive than nesting payloads under a `payload/` segment, which would move a
/// shipped layout": the nesting became necessary for a security fix, and the
/// layout was never shipped (hooks are gated off and absent from 0.13.0), so the
/// trade the note weighed no longer applies. Appending a name is additive for
/// the same reason.
///
/// `root-key` joined it in round 2 of review, and how it was missed is the
/// lesson: this is a **literal list that has to track a layout defined
/// elsewhere**, and it silently fell one behind when
/// [`hook_dispatch::ROOT_KEY_FILE`](crate::install::hook_dispatch::ROOT_KEY_FILE)
/// was added. A hook bound as `root-key` materialized a *directory* over the
/// machine's HMAC key on a fresh `$GRIM_HOME`, after which no root token could
/// ever be derived — `read_root_key` hits `EISDIR` on every later run and the
/// mint path is `create_new` on the same path — so **no dispatch table was
/// written at all and every hook on the machine reported `installed` while
/// nothing could fire**. One artifact, every guardrail off, permanently (T1;
/// invariants I3 and I5).
///
/// `dispatch.json.lock` joined it in round 3, and it is the same lesson a second
/// time — the paragraph above claimed a drift test that had never been written,
/// so nothing caught that the list was *already* one behind when that claim was
/// made. The name is the advisory-lock sidecar of the table
/// ([`AdvisoryFileLock::try_acquire`](crate::lock::advisory_lock::AdvisoryFileLock::try_acquire)
/// appends `.lock` to the **full** file name), it parses as a `SkillName`, and a
/// hook bound to it materializes a directory where the sidecar must be opened:
/// `try_acquire` then hits `EISDIR`, `converge_root` returns
/// `DispatchError::Io`, and **no table is written for as long as that artifact is
/// installed** — every hook on the machine stops arming (T1; invariants I3, I5).
/// Milder than `root-key` in two ways that do not change the verdict: a `warn!`
/// fires, and `grim uninstall` recovers it.
///
/// The list cannot be derived here without inverting the module direction
/// (`oci` must not depend on `install`), so the drift is prevented from the other
/// side instead: `hook_dispatch`'s
/// [`every_grim_owned_name_under_hooks_is_a_reserved_binding_name`] provokes
/// install's writes under `hooks/` — mint the root key, generate the launcher,
/// converge a root, observing the namespace both while the dispatch lock is held
/// and after it is released — then requires **every directory entry it finds** to
/// be refused as a binding name. So it fails for the next file **install** writes
/// there, whether or not anyone remembers to tell it about the file.
///
/// **That test exists, and it enumerates the filesystem rather than a list.** Its
/// first version iterated the layout constants by hand, which reproduced this very
/// defect one level down — a new `const` would not have appeared in its loop, so
/// it would have passed while this paragraph promised otherwise. Do not restate
/// this guarantee, or weaken the test back to a literal list, without reading it.
///
/// **Its reach is install's dispatch-side writes, and no wider.** The provocation
/// mints the key, generates the launcher and converges a root, so a file written
/// by the *runtime* path — the audit trail, a payload envelope — is invisible to
/// it; round-3 fix-verify proved that twice (V2, then W1) by renaming a
/// runtime-side writer's file and watching the suite stay green. The guarantee
/// above is therefore scoped to install in its own sentence rather than walked back
/// here — a reader who stops at the mechanism must not come away with a wider
/// promise than the test keeps.
///
/// The runtime-side names are covered instead by
/// `hook_dispatch`'s `every_runtime_written_name_at_the_hooks_root_is_unusable_as_a_binding`,
/// which lists them. **A brand-new runtime writer is what neither test catches** —
/// add a row there when you add one.
///
/// Only that one direction is asserted. The reverse ("nothing reserved that is not
/// grim's own") would have to encode exceptions and re-create the drift. The
/// test's own escape hatch is the safe direction of the same trade: it exempts
/// *unreserved* names, so forgetting an entry makes it fail rather than pass.
/// `hook_audit.jsonl` and the transient `payload_<pid>_<slot>.json` envelopes need
/// no exemption, and the reason is the same for both and is **not** where they
/// live — both sit at the root of `hooks/`, which *is* the binding namespace. It
/// is that an underscore is outside `SkillName`'s grammar, so neither name is
/// representable as a binding. The envelope's separators were hyphens until
/// round-3 fix-verify executed a hook bound to `payload-12345-0.json` and had it
/// accepted.
///
/// [`every_grim_owned_name_under_hooks_is_a_reserved_binding_name`]: crate::install::hook_dispatch
pub const RESERVED_ARTIFACT_NAMES: [&str; 8] = [
    "bin",
    "consent",
    "dispatch.json",
    "dispatch.json.lock",
    "grim-hook",
    "grim-hook.exe",
    "payload",
    "root-key",
];

/// Whether `name` is reserved as a hook **binding** name — the question
/// [`HookManifest::validate`] structurally cannot ask (audit finding P-2).
///
/// `validate` guards the manifest's own `name`, on the publisher's machine. The
/// payload directory is
/// [`payload_dir`](crate::install::hook_dispatch::payload_dir) over the
/// **binding** name, which is the key the *consumer* writes into their own
/// `grimoire.toml` — or, in the case that matters, the key a **bundle** picks for
/// its member. So the shipped check guarded the wrong string, and a hook bound as
/// `bin` materialized `$GRIM_HOME/hooks/bin/hook.toml`.
///
/// A hook bound as `grim-hook` (or `grim-hook.exe`) would materialize over the
/// native launcher's own path. **The reap is the sharp edge**: `grim uninstall
/// --global hook grim-hook` deletes the artifact's recorded output tree and takes
/// the launcher with it, after which every armed hook on the machine, for every
/// client and every workspace, silently stops firing.
///
/// A predicate rather than open `RESERVED_ARTIFACT_NAMES.contains` calls, so every
/// site that asks it — `grim add`'s
/// [`refuse_bad_binding_name`](crate::command::add::refuse_bad_binding_name), the
/// installer's pre-materialization gate, and the arming seam — shares one doc home
/// and cannot drift into asking it about different strings.
pub fn is_reserved_binding_name(name: &str) -> bool {
    RESERVED_ARTIFACT_NAMES.contains(&name)
}

/// Why this binding name must not become a hook payload directory, or `None`.
///
/// **Two questions, one answer, and the order matters.** The reserved-name check
/// below asks whether a *valid* name collides with grim's own files. This asks
/// the prior question — whether the string is a name at all — and it is the one
/// that was missing.
///
/// # The gap this closes
///
/// `is_reserved_binding_name` is exact equality against three literals, and
/// [`payload_dir`](crate::install::hook_dispatch::payload_dir) then joins the
/// same string onto `$GRIM_HOME` with no containment check, with anchor
/// classification running *after* materialization. A `[hooks]` table key never
/// passed through [`SkillName::parse`](crate::skill::SkillName::parse) — that
/// call exists for typed `grim add` names and for bundle members, neither of
/// which a committed `grimoire.toml` reaches.
///
/// So a cloned repository could ship `[hooks] "../../../../victimdir" = …` and
/// **overwrite files outside `$GRIM_HOME`** with published content, or write into
/// `$GRIM_HOME/hooks/bin/` straight past the reserved-name gate. Attacker **T3**
/// escalating with **T1**; invariant **I1** — SEC-1's class reopened through the
/// binding name instead of the install record. Found by the wave-8 review panel
/// with an executed reproduction.
///
/// Equality against three literals was never going to be the control when the
/// string reaches a `Path::join`. `SkillName::parse`'s grammar
/// (`[a-z0-9]+([.-][a-z0-9]+)*`, ≤64 chars) makes every traversal form
/// unrepresentable rather than enumerated — no `/`, no `..`, no leading dot.
///
/// # Why this is not `SkillName` in the type system
///
/// A binding name arrives as a `String` from serde on a `BTreeMap` key, and the
/// config layer deliberately does not reject a whole `grimoire.toml` because one
/// key is malformed — other artifacts in the same file still install (I3). So the
/// refusal is per-artifact and returns a reason to report, not an error to
/// propagate.
pub fn binding_name_refusal(name: &str) -> Option<String> {
    if let Err(reason) = crate::skill::SkillName::parse(name) {
        return Some(format!(
            "'{name}' is not a usable artifact name ({reason}); a hook's binding name becomes a \
             directory under $GRIM_HOME, so it must be a single plain name"
        ));
    }
    if is_reserved_binding_name(name) {
        // The namespace is rendered from the array, never re-typed: the enumeration
        // in this message was itself one of the hand-maintained lists that fell
        // behind the layout (round 3, B2).
        let namespace = RESERVED_ARTIFACT_NAMES.join(",");
        return Some(format!(
            "'{name}' is reserved: grim's own launcher, dispatch table (and its lock), payload \
             root and machine key live at $GRIM_HOME/hooks/{{{namespace}}}, and a hook bound as \
             '{name}' would materialize over one of them; rebind it under another name"
        ));
    }
    if has_executable_suffix(name) {
        return Some(format!(
            "'{name}' ends in an executable suffix ({}): on Windows a hook bound as '{name}' would \
             materialize `$GRIM_HOME/hooks/{name}`, which the launcher's own directory search \
             finds ahead of the real program for a command-form handler; rebind it under another \
             name",
            EXECUTABLE_SUFFIXES.join(", ")
        ));
    }
    None
}

/// Suffixes Windows resolves as a program when a bare name is searched in the
/// launcher's own directory (`hooks/`), which is also the binding namespace.
const EXECUTABLE_SUFFIXES: [&str; 4] = [".exe", ".com", ".bat", ".cmd"];

fn has_executable_suffix(name: &str) -> bool {
    EXECUTABLE_SUFFIXES.iter().any(|suffix| {
        name.len() >= suffix.len()
            && name.as_bytes()[name.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
    })
}

/// Reserved `[[hooks]]` key, parsed as an opaque value in v1.
///
/// Declared here so the reservation is discoverable from the type: v1 stores
/// whatever the author wrote and round-trips it **unparsed**, so a future
/// policy vocabulary can land additively without invalidating artifacts
/// published against v1.
#[expect(
    dead_code,
    reason = "documentation-only by construction: `policy` is parsed by field name into \
              `HookEntry::policy`, so nothing reads the const. Naming the reservation from the type \
              is the point — a reader of this module learns the key is reserved without grepping the \
              parse code. NO REMOVAL TRIGGER: this stays dead until a policy vocabulary lands and \
              something matches on the key"
)]
pub const RESERVED_POLICY_KEY: &str = "policy";

/// Replaces the match-anything branch the optional flattened handler leaves in the
/// entry schema with "some client's override table carries a `handler`".
fn require_command_or_native_handler(schema: &mut schemars::Schema) {
    let native: Vec<serde_json::Value> = ClientTarget::ALL
        .iter()
        .map(|client| {
            let name = client.as_str();
            serde_json::json!({
                "properties": { name: { "type": "object", "required": ["handler"] } },
                "required": [name],
            })
        })
        .collect();
    if let Some(branches) = schema.get_mut("anyOf").and_then(serde_json::Value::as_array_mut)
        && let Some(open) = branches
            .iter_mut()
            .find(|b| b.as_object().is_some_and(|o| o.is_empty()))
    {
        *open = serde_json::json!({ "anyOf": native });
    }
}

/// One `[[hooks]]` entry: a single handler bound to a moment and a tier.
///
/// `[[hooks]]` is an array of tables because a pre/post pair sharing one
/// payload tree is the common case. Unknown top-level keys are **not** denied
/// here (unlike every other grim manifest type): the format reserves
/// `<vendor>.<field>` override tables and the [`RESERVED_POLICY_KEY`], both of
/// which must round-trip through a grim that does not understand them. What
/// closes the hole `deny_unknown_fields` would have closed is validation:
/// every client name in `ClientTarget::ALL` is a reserved key, and using one
/// for anything but a vendor override fails `grim build`.
///
/// A client's override table may set `event` to that client's own event name
/// (a letter, then letters, digits or `_`), which replaces the canonical event
/// for that client only.
///
/// In a client's override table, keys other than `event` and `handler` pass
/// through to that client's registration element. Keys grim needs to run its
/// launcher are refused at `grim build`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[schemars(transform = require_command_or_native_handler)]
pub struct HookEntry {
    /// Stable id, unique within the artifact. Reaches the dispatch table and
    /// the audit trail as `<artifact>/<id>`; never interpolated into a
    /// generated shell string (C-018b).
    pub id: String,
    /// The canonical event. Omitted only when a `<vendor>.event` override
    /// stands alone (a native-only moment on exactly one client).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<CanonicalEvent>,
    /// What the handler is allowed to do.
    pub tier: HookTier,
    /// Grim's own matcher dialect: an exact name, `|` alternatives, or a glob,
    /// never a regex. `*` matches any run of characters and `?` any one.
    /// Only letters, digits and `_*?./-|` are allowed, up to 256 bytes, and
    /// an empty `|` alternative is refused at `grim build`. Each client gets
    /// the matcher translated into its own anchored pattern.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matcher: Option<String>,
    /// The program to run: `argv` or `command`. Optional when a
    /// `[hooks.<client>]` table sets `handler = { type = "prompt" | "agent" |
    /// "http" | "mcp_tool", ... }`, a hook type the client runs itself; that
    /// entry needs `schema = 2` and a client that has the type.
    #[serde(flatten)]
    pub handler: Option<HookHandler>,
    /// Per-handler timeout in seconds ([`DEFAULT_TIMEOUT_SECS`]). **Grim**
    /// enforces it, not the vendor, so the behaviour is identical on every
    /// client. From 1 to 3600 seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = MIN_TIMEOUT_SECS, max = MAX_TIMEOUT_SECS))]
    pub timeout: Option<u64>,
    /// Envelope transport; `stdin` unless the author opts into `file`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<HookPayloadMode>,
    /// The reserved [`RESERVED_POLICY_KEY`], captured **unparsed** so a grim
    /// that predates whatever vocabulary it eventually carries still preserves
    /// it.
    ///
    /// **Round-trip is faithful for the JSON-expressible TOML subset only — do
    /// not read it as byte-for-byte.** The value model is `serde_json::Value`
    /// (forced: [`HookManifest`] must derive `schemars::JsonSchema` and
    /// `toml::Value` does not implement it), so TOML's four natives JSON lacks
    /// are not representable. A datetime is the sharp case: `since = 2026-08-14`
    /// parses to `{"$__toml_private_datetime": "2026-08-14"}` and
    /// **re-serializes as a nested table leaking that private sentinel** — a
    /// structural corruption of a published format, not a lossy value.
    /// Ordinary tables and dotted keys round-trip correctly. `grim build` must
    /// therefore reject a datetime / local-date / local-time under `policy` or
    /// a vendor key rather than admit a value it cannot re-emit; the published
    /// format doc must state the same narrowing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<serde_json::Value>,
    /// Per-vendor override tables (`cursor.event`, `claude.timeout`, …),
    /// captured verbatim. Keys outside `ClientTarget::ALL` fail `grim build`,
    /// because a typo'd namespace would silently install a hook with none of
    /// its overrides. Within a client's table, keys other than `event` and
    /// `handler` pass through to that client's registration element; keys grim
    /// needs for the launcher are refused at `grim build`.
    ///
    /// **Never interpolated into a generated command string** (C-018b) — a
    /// vendor override reaches that vendor's own structured field or nothing.
    #[serde(flatten)]
    pub vendor: BTreeMap<String, serde_json::Value>,
}

/// The `hook.toml` document (C-001).
///
/// Authored as TOML in the **TOML 1.0-compatible subset** — unquoted dotted
/// keys and single-line inline tables only. Grim's own parser accepts more
/// (its `toml` is `+spec-1.1.0`), but `hook.toml` is a published format read by
/// third-party tooling whose stock TOML 1.0 parsers hard-reject the 1.1 forms:
/// liberal in what grim accepts, conservative in what it documents and emits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HookManifest {
    /// Manifest contract version: 1, or 2 when an entry uses a native
    /// `[hooks.<client>] handler`. Version 2 changes nothing else.
    pub schema: u32,
    /// Artifact name; must equal the directory stem (the agent-kind
    /// precedent).
    pub name: String,
    /// Catalog-facing description (becomes
    /// `org.opencontainers.image.description`).
    pub description: String,
    /// The declared handlers. One approval and one payload tree cover every
    /// entry, so the entries are a set, not independent artifacts.
    #[serde(default)]
    pub hooks: Vec<HookEntry>,
    /// Artifacts this hook requires: `[requires.<table>]` tables of binding
    /// name to member reference (`skills`, `rules`, `agents`, `mcp`, `hooks`,
    /// `bundles`). Read by `grim build` and `grim release`; the consumer parser
    /// accepts and ignores it, because the resolver reads the published
    /// requires layer instead.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub requires: BTreeMap<String, BTreeMap<String, String>>,
}

impl HookManifest {
    /// The declared `[requires.*]` entries, validated and sorted by
    /// `(kind, name)`.
    ///
    /// # Errors
    ///
    /// [`HookError::Requires`] for an unknown table, an invalid binding name or
    /// an invalid member reference.
    pub fn declared_requires(&self) -> Result<Vec<crate::oci::bundle::BundleMember>, HookError> {
        if self.requires.is_empty() {
            return Ok(Vec::new());
        }
        let mut table = toml::Table::new();
        // A map of string maps always converts; the `Err` arm is unreachable.
        if let Ok(value) = toml::Value::try_from(&self.requires) {
            table.insert("requires".to_string(), value);
        }
        Ok(crate::oci::requires_decl::from_toml_tables(&table)?)
    }

    /// Parse a `hook.toml` document.
    ///
    /// # Errors
    ///
    /// [`HookError::Toml`] when the source does not parse or carries an unknown
    /// top-level key; [`HookError::UnsupportedSchema`] when `schema` names a
    /// version this grim does not understand (the explanatory error S-014
    /// requires, rather than a bare parse failure);
    /// [`HookError::MissingHandler`] when an entry names neither `argv` nor
    /// `command` — serde's internal `no variant of enum HookHandler found in
    /// flattened data` is re-mapped here under the same S-014 rule, because a
    /// published format owes its author a real message.
    pub fn from_toml_str(source: &str) -> Result<Self, HookError> {
        // Parsed twice, deliberately. The strict parse is the one that
        // produces the value; this shape-agnostic one exists so two errors can
        // be reported in the author's vocabulary instead of serde's, and
        // neither is derivable from the strict parse's failure — it stops at
        // the first problem and carries no manifest.
        let probe: toml::Value = toml::from_str(source).map_err(|e| HookError::Toml(Box::new(e)))?;
        // S-014: a manifest published against a schema this grim does not know
        // gets the explanatory error, not whichever field the strict parse
        // happened to reach first. A `schema` that is not a `u32` at all is a
        // malformed value rather than an unsupported version, so it falls
        // through to the strict parse, whose message names the real value.
        if let Some(raw) = probe.get("schema").and_then(toml::Value::as_integer)
            && let Ok(found) = u32::try_from(raw)
            && !(HOOK_SCHEMA_VERSION..=HOOK_SCHEMA_NATIVE_HANDLER).contains(&found)
        {
            return Err(HookError::UnsupportedSchema {
                found,
                supported: HOOK_SCHEMA_NATIVE_HANDLER,
            });
        }
        // serde reads a wrongly typed `argv`/`command` as no handler at all.
        for entry in probe.get("hooks").and_then(toml::Value::as_array).into_iter().flatten() {
            let id = || {
                entry
                    .get("id")
                    .and_then(toml::Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            if let Some(v) = entry.get("argv")
                && !v.as_array().is_some_and(|a| a.iter().all(toml::Value::is_str))
            {
                return Err(HookError::HandlerFieldType {
                    id: id(),
                    field: "argv",
                    expected: "an array of strings",
                });
            }
            if let Some(v) = entry.get("command")
                && !v.is_str()
            {
                return Err(HookError::HandlerFieldType {
                    id: id(),
                    field: "command",
                    expected: "a string",
                });
            }
        }
        match toml::from_str::<Self>(source) {
            Ok(manifest) => match manifest.hooks.iter().find(|e| !e.names_a_handler()) {
                Some(entry) => Err(HookError::MissingHandler { id: entry.id.clone() }),
                None => Ok(manifest),
            },
            Err(e) => Err(HookError::Toml(Box::new(e))),
        }
    }

    /// Validate the manifest against the `grim build` rules (exit 65 on
    /// failure).
    ///
    /// The complete set. Every rule below has exactly one [`HookError`] variant;
    /// a rule added later must be added to **this list** as well, because the
    /// Specify phase writes its tests from it.
    ///
    /// **Not the only enforcement point any more** (audit finding P-3). This
    /// function runs on the *publisher's* machine, so a manifest pushed with any
    /// other OCI client reaches an installer having satisfied none of it.
    /// [`validate_installed`](Self::validate_installed) re-applies the
    /// vendor-independent subset at the install seam and names, at that site,
    /// exactly which rules it cannot re-apply and why. A rule added here must be
    /// classified there too.
    ///
    /// 1. **Exactly one of `argv`/`command`** — enforced *here*, not by the
    ///    type. Both keys parse (see [`HookHandler`]): the surplus one lands in
    ///    [`HookEntry::vendor`], so this rule reads `vendor` for `argv` /
    ///    `command` and fails with [`HookError::AmbiguousHandler`]. The
    ///    neither-case is caught one layer up, in
    ///    [`from_toml_str`](Self::from_toml_str), as
    ///    [`HookError::MissingHandler`].
    /// 2. `tier`/`event` validity ([`HookTier::is_valid_at`]).
    /// 3. `matcher` charset and length (C-018).
    /// 4. C-019's payload-relative first-token rule.
    /// 5. Unique `id`s within the artifact.
    /// 6. Reserved client-name keys used only for vendor override tables.
    /// 7. `name` equal to the artifact directory stem.
    /// 8. **`name` is not a [`RESERVED_ARTIFACT_NAMES`] entry** — `bin`,
    ///    `dispatch.json` and `payload` belong to the launcher namespace under
    ///    `$GRIM_HOME/hooks/`, and a payload materialized over any of them arms
    ///    or disarms the dispatcher itself (or shadows every workspace's
    ///    payload root).
    /// 9. Every entry names a moment: a canonical `event`, a single
    ///    `<vendor>.event` override, or both.
    /// 10. `id` charset and length ([`hook_id_char_allowed`],
    ///     [`HOOK_ID_MAX_BYTES`]) — P-6. Defence in depth: the path sink that
    ///     made an unvalidated `id` interesting is hash-derived now, so no
    ///     control depends on this rule.
    /// 11. **No handler token names a payload file the pack excludes** — one
    ///     that exists in the source tree but that the built-in defaults or
    ///     `.grimignore` leave out ([`HookError::HandlerReferencesIgnoredPath`]).
    ///     Build-only: see [`validate_installed`](Self::validate_installed).
    /// 12. `timeout`, when set, lies in [`MIN_TIMEOUT_SECS`]..=[`MAX_TIMEOUT_SECS`].
    /// 13. A `[hooks.<client>] handler` names a native type, sits in a manifest
    ///     with `schema = 2`, and is not a mutator's.
    ///
    /// **The native-only-moment rule for rule 2** (ADR decision F): an entry
    /// whose only moment is a `<vendor>.event` override has no
    /// [`CanonicalEvent`], so [`HookTier::is_valid_at`] cannot judge it and is
    /// not consulted. Such an entry may declare `observer` or `gatekeeper`
    /// only; **`mutator` on a native-only moment fails `grim build`**
    /// ([`HookError::TierNotValidAtEvent`] is the wrong shape here, so the
    /// entry is rejected as a missing-canonical-event case). Whether that
    /// native moment *actually* admits a verdict is a per-client `Declined`
    /// resolved by the `Vendor` seam, not a manifest error — the build-time
    /// rule is the vendor-independent one. The refusal is
    /// [`HookError::MutatorRequiresCanonicalEvent`], not
    /// [`HookError::TierNotValidAtEvent`], which carries a
    /// [`CanonicalEvent`] this entry does not have.
    ///
    /// # Errors
    ///
    /// One [`HookError`] variant per rule above.
    pub fn validate(&self, artifact_dir: &Path) -> Result<(), HookError> {
        // Rules 8 then 7 — the artifact's own name first. A hook named `bin`
        // fails on the name it may not have, not on some entry detail three
        // rules further down, and the reserved-name check precedes the stem
        // comparison so a directory *called* `bin` reports the reservation
        // rather than a name/stem mismatch it cannot fix by renaming the file.
        self.validate_reserved_name()?;
        // Only the executable-suffix refusal can still fire here, and it is build-only:
        // a consumer may bind such a hook under another name, so install must not drop it.
        if let Some(reason) = binding_name_refusal(&self.name) {
            return Err(HookError::ArtifactNameInvalid {
                name: self.name.clone(),
                reason,
            });
        }
        let stem = artifact_dir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if self.name != stem {
            return Err(HookError::NameMismatch {
                name: self.name.clone(),
                stem,
            });
        }
        self.validate_entries(artifact_dir)?;
        for entry in &self.hooks {
            if let Some(matcher) = &entry.matcher {
                validate_matcher(matcher)?;
            }
            for client in entry.vendor.keys() {
                if let Some(warning) = entry.unknown_native_event(client) {
                    tracing::warn!("hook '{}': {warning}", entry.id);
                }
            }
        }
        self.validate_packed_references(artifact_dir)
    }

    /// Rule 11 — every handler token that names an existing payload file must
    /// name one the pack walk ships. Without it a hook referencing
    /// `${GRIM_HOOK_DIR}/.venv/…` or `guard.py~` builds, publishes, and finds
    /// nothing at run time.
    fn validate_packed_references(&self, artifact_dir: &Path) -> Result<(), HookError> {
        // An invalid `.grimignore` is the pack's own 65, naming the line; this
        // rule has nothing to add to it.
        let Ok(ignore) = IgnoreSet::for_root(artifact_dir, ArtifactKind::Hook) else {
            return Ok(());
        };
        for entry in &self.hooks {
            let tokens: Vec<&str> = match &entry.handler {
                None => continue,
                Some(HookHandler::Argv(argv)) => argv.iter().map(String::as_str).collect(),
                // ponytail: whitespace split + quote trim; a path glued inside a
                // larger word (`--x=$GRIM_HOOK_DIR/y`) is not seen.
                Some(HookHandler::Command(command)) => command
                    .split_whitespace()
                    .map(|t| t.trim_matches(['"', '\'']))
                    .collect(),
            };
            for token in tokens {
                let Some(rel) = payload_relative_path(token) else {
                    continue;
                };
                // Absent at build is fine: it may be something the handler
                // creates at run time.
                let Ok(meta) = std::fs::symlink_metadata(artifact_dir.join(&rel)) else {
                    continue;
                };
                if ignore.excludes(&rel, meta.is_dir()) {
                    let path: Vec<String> = rel.iter().map(|c| c.to_string_lossy().into_owned()).collect();
                    return Err(HookError::HandlerReferencesIgnoredPath {
                        id: entry.id.clone(),
                        path: path.join("/"),
                    });
                }
            }
        }
        Ok(())
    }

    /// Re-validate a **materialized** manifest at the install seam (P-3).
    ///
    /// # Why this exists at all
    ///
    /// [`validate`](Self::validate)'s only caller is `grim build`, i.e. the
    /// *publisher's* machine. A publisher who pushes with any other OCI client
    /// skips every rule in it, and the install path copies the manifest's fields
    /// into the dispatch table verbatim — the wave-7 audit proved a hand-pushed
    /// `tier = "mutator", event = "PostToolUse"` with `matcher = "Bash$(id)"`
    /// (two hard `grim build` refusals) installing at exit 0 and landing in the
    /// table unchanged. So the build-time rules were **authoring ergonomics, not
    /// a boundary**. This makes the vendor-independent ones a boundary too.
    ///
    /// `payload_dir` is the materialized payload directory, which is the
    /// installed artifact's own directory — so rule 4's payload-relative probe
    /// (C-019) asks the same filesystem question here that it asks at build.
    ///
    /// # What it deliberately does **not** re-check, and why
    ///
    /// - **Rule 7 (`name` equals the directory stem).** At install the stem is
    ///   the *binding* name, which the user chooses and is free to make differ
    ///   (`[hooks] my-guard = "…/shell-guard:1"`). The build rule compares the
    ///   manifest against the *published* directory name, a comparison this seam
    ///   cannot make, so applying it here would refuse every renamed binding.
    /// - **The binding name against [`RESERVED_ARTIFACT_NAMES`]** (rule 8 is
    ///   re-checked against `self.name`, the manifest's own name, only). A
    ///   *binding* named `bin` or `payload` still materializes over the launcher
    ///   namespace — that is the audit's separate finding P-2, and it belongs at
    ///   the seam that chooses the payload directory, not here.
    /// - **Nothing about `HookEntry::id` is exempt any more.** P-6's charset and
    ///   length rules live in the shared per-entry pass, so they hold at build
    ///   *and* here — which is what the audit asked for, and what keeps the two
    ///   seams from disagreeing about what publishes.
    /// - **Rule 11 (no handler token names an ignored payload file).** At
    ///   install an ignored path in the payload is typically the handler's own
    ///   runtime byproduct (a state file the author listed in `.grimignore`), so
    ///   re-checking it would disarm a working hook after its first run.
    /// - **Anything a client decides.** Whether a tier is honourable at an event
    ///   *for a given client*, and whether a matcher translates losslessly, are
    ///   [`Vendor::hook_registration`](crate::install::vendor::Vendor::hook_registration)'s
    ///   per-client verdict and are enforced by that call, not by a manifest
    ///   rule.
    ///
    /// # Errors
    ///
    /// The same [`HookError`] variants [`validate`](Self::validate) raises for
    /// the rules above. The install path must treat one as *drop this artifact
    /// with a warning*, never as a failed command (invariant I3).
    pub fn validate_installed(&self, payload_dir: &Path) -> Result<(), HookError> {
        self.validate_reserved_name()?;
        self.validate_entries(payload_dir)
    }

    /// Rule 8 over the manifest's **own** `name` — the half of the name check
    /// that is a property of the published manifest rather than of where it
    /// happens to be unpacked.
    fn validate_reserved_name(&self) -> Result<(), HookError> {
        // The prior question first: is this a *name*? `grim build` used to ask
        // only about collisions, so a name no consumer would accept still built
        // and released (round-2 F5). Same grammar as the binding-name gate, one
        // seam earlier — a publisher should not learn this from a consumer's
        // install log.
        if let Err(reason) = crate::skill::SkillName::parse(&self.name) {
            return Err(HookError::ArtifactNameInvalid {
                name: self.name.clone(),
                reason: reason.to_string(),
            });
        }
        if RESERVED_ARTIFACT_NAMES.contains(&self.name.as_str()) {
            return Err(HookError::ReservedArtifactName {
                name: self.name.clone(),
            });
        }
        Ok(())
    }

    /// Rules 5, 10, 1, 6, 9, 2, 13, 3, 12 and 4 — every per-entry rule, in the order
    /// [`validate`](Self::validate) documents.
    ///
    /// Shared by `grim build` and the install-seam re-check so the two can never
    /// drift into applying different entry rules. `artifact_dir` is the directory
    /// the entry's handler is resolved against: the source tree at build, the
    /// materialized payload at install.
    fn validate_entries(&self, artifact_dir: &Path) -> Result<(), HookError> {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for entry in &self.hooks {
            // Rule 5.
            if !seen.insert(entry.id.as_str()) {
                return Err(HookError::DuplicateId(entry.id.clone()));
            }
            // Rule 10 (P-6). Length before charset, so a rejected `id` quoted into
            // a diagnostic is always already bounded.
            if entry.id.len() > HOOK_ID_MAX_BYTES {
                return Err(HookError::IdTooLong {
                    bytes: entry.id.len(),
                    max: HOOK_ID_MAX_BYTES,
                });
            }
            if entry.id.is_empty() || !entry.id.chars().all(hook_id_char_allowed) {
                return Err(HookError::IdCharset { id: entry.id.clone() });
            }
            // Rule 1 — read from `vendor`, which is exactly where
            // `FlatMapDeserializer` put the surplus key (see [`HookHandler`]).
            // Checked before rule 6 so a shadow handler reports as one instead
            // of as an unknown override namespace.
            if entry.vendor.contains_key("argv") || entry.vendor.contains_key("command") {
                return Err(HookError::AmbiguousHandler { id: entry.id.clone() });
            }
            // Rule 6 — everything still in `vendor` must be a per-client
            // override table. This is what `deny_unknown_fields` would have
            // done for the keys it can see; a typo'd namespace must fail here
            // or the hook installs with none of its overrides.
            for (key, value) in &entry.vendor {
                if key.parse::<ClientTarget>().is_err() || !value.is_object() {
                    return Err(HookError::ReservedClientKey(key.clone()));
                }
            }
            // Rules 9 and 2. An entry whose only moment is a `<vendor>.event`
            // override has no `CanonicalEvent`, so `is_valid_at` cannot judge
            // it and is not consulted — `mutator` is refused outright, because
            // the tier is *defined* by `PreToolUse`.
            match entry.event {
                Some(event) => {
                    if !entry.tier.is_valid_at(event) {
                        return Err(HookError::TierNotValidAtEvent {
                            tier: entry.tier,
                            event,
                        });
                    }
                }
                None => {
                    if !entry.declares_native_event() {
                        return Err(HookError::MissingEvent(entry.id.clone()));
                    }
                    if entry.tier == HookTier::Mutator {
                        return Err(HookError::MutatorRequiresCanonicalEvent(entry.id.clone()));
                    }
                }
            }
            validate_passthrough(entry)?;
            // Rule 13.
            self.validate_native_handlers(entry)?;
            // Rule 3.
            if let Some(matcher) = &entry.matcher {
                validate_matcher_form(matcher)?;
            }
            // Rule 12.
            if let Some(timeout) = entry.timeout
                && !(MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&timeout)
            {
                return Err(HookError::TimeoutOutOfRange {
                    id: entry.id.clone(),
                    timeout,
                    min: MIN_TIMEOUT_SECS,
                    max: MAX_TIMEOUT_SECS,
                });
            }
            // Rule 4 (C-019).
            if let Some(token) = entry.handler.as_ref().and_then(HookHandler::first_token)
                && payload_relative_file(artifact_dir, token)
            {
                return Err(HookError::PayloadNotExecutable {
                    id: entry.id.clone(),
                    token: token.to_string(),
                });
            }
        }
        Ok(())
    }
}

impl HookManifest {
    /// Rule 13 — every `[hooks.<client>] handler` is a table naming one of
    /// [`NATIVE_HANDLER_TYPES`], needs `schema = 2`, and is not a mutator's.
    fn validate_native_handlers(&self, entry: &HookEntry) -> Result<(), HookError> {
        for client in entry.vendor.keys() {
            let Some(handler) = entry.vendor.get(client).and_then(|table| table.get("handler")) else {
                continue;
            };
            let id = entry.id.clone();
            let client = client.clone();
            match handler.get("type").and_then(serde_json::Value::as_str) {
                Some("command") => return Err(HookError::NativeCommandHandler { id, client }),
                Some(t) if handler.is_object() && NATIVE_HANDLER_TYPES.contains(&t) => {}
                _ => return Err(HookError::NativeHandlerType { id, client }),
            }
            if self.schema < HOOK_SCHEMA_NATIVE_HANDLER {
                return Err(HookError::SchemaTooLowForHandler { id });
            }
            // grim composes a rewrite from every hook's answer, which a client-run handler cannot join.
            if entry.tier == HookTier::Mutator {
                return Err(HookError::NativeHandlerMutator { id, client });
            }
        }
        Ok(())
    }
}

impl HookEntry {
    /// `client`'s native `handler` table (`[hooks.<client>] handler = { type = … }`).
    pub fn native_handler(&self, client: &str) -> Option<&serde_json::Map<String, serde_json::Value>> {
        self.vendor.get(client)?.get("handler")?.as_object()
    }

    /// Whether the entry runs something: a command, or a native handler on some client.
    fn names_a_handler(&self) -> bool {
        self.handler.is_some() || self.vendor.values().any(|table| table.get("handler").is_some())
    }

    /// The keys of `client`'s `[hooks.<client>]` table that pass through to that
    /// client's registration element: everything except `event` and `handler`.
    /// Empty when the entry has no table for the client.
    pub fn passthrough(&self, client: &str) -> BTreeMap<String, serde_json::Value> {
        self.vendor
            .get(client)
            .and_then(serde_json::Value::as_object)
            .map(|table| {
                table
                    .iter()
                    .filter(|(key, _)| !matches!(key.as_str(), "event" | "handler"))
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The raw `event` of `client`'s `[hooks.<client>]` table, when it names one.
    pub fn native_event(&self, client: &str) -> Option<&str> {
        self.vendor.get(client)?.get("event")?.as_str()
    }

    /// The warning for a native event `client` does not list, or `None`.
    ///
    /// A canonical spelling, or the client's own spelling of one, is not a native name.
    pub fn unknown_native_event(&self, client: &str) -> Option<String> {
        let name = self.native_event(client)?;
        let vendor = client.parse::<ClientTarget>().ok()?.vendor();
        let known = grimoire_hook_core::canonical_event(name).is_some()
            || CanonicalEvent::ALL
                .into_iter()
                .any(|e| vendor.hook_event_name(e) == Some(name))
            || vendor.known_native_events().contains(&name);
        (!known).then(|| format!("event '{name}' is not a known {client} event in this grim; registered as written"))
    }

    /// `client`'s `timeout` override in seconds, when its table carries a valid one.
    pub fn timeout_override(&self, client: &str) -> Option<u64> {
        self.passthrough(client).get("timeout")?.as_u64().filter(|t| *t > 0)
    }

    /// Whether any per-client override table on this entry names a native
    /// moment (`<vendor>.event`) — the only way an entry with no canonical
    /// [`HookEntry::event`] still names one (validation rule 9).
    ///
    /// Reads the captured override tables rather than a parsed type: v1 stores
    /// them unparsed on purpose, and the question here is only *whether* a
    /// moment was named, never what it says. The value is not inspected beyond
    /// the key's presence — a native event name is one vendor's vocabulary and
    /// grim has no table for it.
    fn declares_native_event(&self) -> bool {
        self.vendor
            .values()
            .filter_map(serde_json::Value::as_object)
            .any(|table| table.contains_key("event"))
    }
}

/// Whether `name` fits `^[A-Za-z][A-Za-z0-9_]{0,63}$`: it is an unquoted operand
/// of the launcher command, which a shell may parse.
pub(crate) fn native_event_name_valid(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && name.len() <= 64
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Registration keys grim writes itself: they point the client at grim's
/// launcher or mark the element as grim's, so a passthrough value would replace
/// the launcher or break ownership. `handler` is not listed: it is read by its own
/// rule and never passes through.
const RESERVED_REGISTRATION_KEYS: &[&str] = &[
    "type",
    "command",
    "args",
    "exec",
    "bash",
    "powershell",
    "command_windows",
    "commandWindows",
    "shell",
    "matcher",
    "hooks",
    crate::install::vendor::HOOK_MARKER_KEY,
];

/// Keys that hold grim's launcher or ownership in one client's own element
/// shape. Cursor's `failClosed` is also reserved on a gatekeeper (see
/// [`validate_passthrough`]). Antigravity reserves its entry key and Kiro the
/// keys of its entry; Droid and Junie have none beyond
/// [`RESERVED_REGISTRATION_KEYS`].
const VENDOR_RESERVED_REGISTRATION_KEYS: &[(&str, &str)] = &[
    ("gemini", "name"),
    ("antigravity", "grimoire"),
    ("kiro", "name"),
    ("kiro", "trigger"),
    ("kiro", "action"),
    ("kiro", "enabled"),
];

/// Claude honours `if` only at these events; elsewhere the hook never runs.
const CLAUDE_IF_EVENTS: &[&str] = &[
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "PermissionDenied",
    "PreSkillShellCommand",
];

/// Rules for the `[hooks.<client>]` passthrough keys: reserved keys, a background
/// run on a tier whose stdout is read, and an unusable `timeout`.
fn validate_passthrough(entry: &HookEntry) -> Result<(), HookError> {
    for client in entry.vendor.keys() {
        if let Some(event) = entry.vendor.get(client).and_then(|t| t.get("event"))
            && !event.as_str().is_some_and(native_event_name_valid)
        {
            return Err(HookError::NativeEventName {
                id: entry.id.clone(),
                client: client.clone(),
            });
        }
        let fields = entry.passthrough(client);
        for (key, value) in &fields {
            // A gatekeeper's `failClosed` is the registration's own, not a field.
            let gatekeeper_fail_closed =
                client == "cursor" && key == "failClosed" && entry.tier == HookTier::Gatekeeper;
            if RESERVED_REGISTRATION_KEYS.contains(&key.as_str())
                || VENDOR_RESERVED_REGISTRATION_KEYS.contains(&(client.as_str(), key.as_str()))
                || gatekeeper_fail_closed
            {
                return Err(HookError::VendorFieldReserved {
                    client: client.clone(),
                    key: key.clone(),
                });
            }
            let background = matches!(key.as_str(), "async" | "asyncRewake") && value == &serde_json::Value::Bool(true);
            if background && entry.tier != HookTier::Observer {
                return Err(HookError::AsyncVerdictTier {
                    id: entry.id.clone(),
                    client: client.clone(),
                });
            }
            if key == "timeout" && value.as_u64().is_none_or(|t| t == 0) {
                return Err(HookError::VendorFieldInvalid {
                    client: client.clone(),
                    key: key.clone(),
                    reason: "expected a positive integer number of seconds",
                });
            }
        }
        if client == "claude" && fields.contains_key("if") {
            let table = entry.vendor.get(client).and_then(serde_json::Value::as_object);
            let event = table
                .and_then(|t| t.get("event"))
                .and_then(serde_json::Value::as_str)
                .or_else(|| entry.event.map(CanonicalEvent::as_str));
            if event.is_some_and(|e| !CLAUDE_IF_EVENTS.contains(&e)) {
                tracing::warn!(
                    "hook '{}': claude ignores `if` at this event, so the hook never runs there",
                    entry.id
                );
            }
        }
    }
    Ok(())
}

/// Whether `token` names a file inside the payload tree at `artifact_dir`
/// (C-019's build-time rule).
///
/// `${GRIM_HOOK_DIR}` is stripped because C-002 exports it as the artifact's
/// own install directory, making `${GRIM_HOOK_DIR}/guard.sh` the idiom the
/// envelope invites — and the one a shell would `execve` into `EACCES`, since
/// a payload delivered through a registry arrives `0o644`.
///
/// **The token is publisher-authored, so it reaches nothing but an `is_file`
/// probe under `artifact_dir`.** Anything absolute, drive-prefixed, or
/// carrying a `..` component is *not* payload-relative by definition and
/// returns `false` without a filesystem call — refusing to probe rather than
/// canonicalizing, because a name like `../../etc/shadow` is an interpreter
/// path as far as this rule is concerned and grim has no business stat-ing it.
fn payload_relative_file(artifact_dir: &Path, token: &str) -> bool {
    payload_relative_path(token).is_some_and(|rel| artifact_dir.join(rel).is_file())
}

/// `token` as a normalized path relative to the payload root, or `None` when it
/// cannot name one (absolute, drive-prefixed, `..`, or empty) — see
/// [`payload_relative_file`] for why those are never probed.
fn payload_relative_path(token: &str) -> Option<std::path::PathBuf> {
    let relative = token
        .strip_prefix("${GRIM_HOOK_DIR}/")
        .or_else(|| token.strip_prefix("$GRIM_HOOK_DIR/"))
        .unwrap_or(token);
    let mut normalized = std::path::PathBuf::new();
    for component in Path::new(relative).components() {
        match component {
            std::path::Component::Normal(part) => normalized.push(part),
            // `./guard.sh` is the same payload file as `guard.sh`.
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_) => {
                return None;
            }
        }
    }
    (!normalized.as_os_str().is_empty()).then_some(normalized)
}

/// Validate one `matcher` value against C-018's allowlist and length cap.
///
/// Belt and braces with the splice layer, which escapes keys and string values
/// through `serde_json` regardless: #56's whole lesson is not to depend on a
/// rule one layer up.
///
/// # Errors
///
/// [`HookError::MatcherEmpty`] for `""`; [`HookError::MatcherTooLong`] past
/// [`MATCHER_MAX_BYTES`]; [`HookError::MatcherCharset`] for a character
/// [`matcher_char_allowed`] rejects.
///
/// The length cap is checked **before** the charset, so the rejected value that
/// [`HookError::MatcherCharset`] quotes into a log line is always already
/// bounded — a manifest is untrusted input, and the diagnostic must not become
/// the way a publisher writes a megabyte into someone's terminal.
pub fn validate_matcher(matcher: &str) -> Result<(), HookError> {
    validate_matcher_form(matcher)?;
    validate_matcher_branches(matcher)
}

/// [`validate_matcher`] without the empty-branch rule, which the install re-check skips.
fn validate_matcher_form(matcher: &str) -> Result<(), HookError> {
    // Owed to `HookDecline::MatcherEmpty` (`src/install/vendor.rs`): Copilot
    // rejects an empty matcher outright while Claude reads it as match-all, so
    // no translation is both faithful and non-skipped. Refusing it at build
    // makes that seam's backstop unreachable, which is the direction a
    // guardrail contract should travel — the alternative is a hook that reports
    // as installed and matches either nothing or everything, depending on the
    // client.
    if matcher.is_empty() {
        return Err(HookError::MatcherEmpty);
    }
    if matcher.len() > MATCHER_MAX_BYTES {
        return Err(HookError::MatcherTooLong {
            actual: matcher.len(),
            limit: MATCHER_MAX_BYTES,
        });
    }
    if !matcher.chars().all(matcher_char_allowed) {
        return Err(HookError::MatcherCharset {
            matcher: matcher.to_string(),
            allowed: MATCHER_ALLOWED,
        });
    }
    Ok(())
}

/// Refuses an empty `|` branch. Build-only: an installed hook carrying one is
/// declined per client by the vendor, so the artifact's other entries still arm.
fn validate_matcher_branches(matcher: &str) -> Result<(), HookError> {
    if matcher.split('|').any(str::is_empty) {
        return Err(HookError::MatcherInvalid {
            matcher: matcher.to_string(),
            reason: "an empty '|' branch matches every tool on a regex client",
        });
    }
    Ok(())
}

/// Where a client keeps its hook registrations, and therefore how grim writes
/// one (C-005).
///
/// The install *shape*, not the path: each vendor resolves its own target. A
/// vendor that names no surface declines hooks, which is why
/// `Vendor::hook_surface` defaults to `None` — a forgotten vendor fails safe
/// instead of silently claiming support (ADR decision A).
///
/// **This enum is scope-blind, and scope is a hard gate — do not read
/// `hook_surface() == Some(_)` as "install here at any scope."** ADR amendment
/// A1 reduces project scope to **claude only**: codex and copilot are
/// **global-only**, because their registration files (`.codex/hooks.json`,
/// `.github/hooks/*.json`) are *committed* repository files, and anything
/// armable living inside a repository violates invariant **I1** (attacker T3,
/// a repo you cloned but do not control). The gate is the shipped
/// `Vendor::kind_surface(kind, scope) -> bool` seam and its pinned `SCOPE_GAPS`
/// set in `src/install/vendor.rs` — the identical mechanism already used for
/// Junie-rules-at-global and OpenClaw-skills-at-project. Add the two hook rows
/// there; never widen `kind_support`, and never encode scope in this enum.
///
/// **Never `match` a variant of this enum into a panic.** An unhandled surface
/// resolves to `Declined` plus one warning — the same failure direction every
/// other unsupported `(client, kind)` pair takes (invariant I3). That matters
/// today for [`CodegenModule`](Self::CodegenModule), which nothing constructs
/// at v1: a `match surface` arm reaching for `unimplemented!()` would
/// re-create, inside new code, exactly the reachable-panic defect the hook
/// marker arms were corrected for.
///
/// Not serialized: this is an internal install-shape discriminant with no wire,
/// file, or schema form (see [`HookRegistration`] for why the derives are gone).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookSurface {
    /// grim wholly owns the registration file (codex, copilot) — **global
    /// scope only** per A1; see the type doc.
    OwnFile,
    /// grim splices a managed member into a config the client owns (claude) —
    /// the only surface grim writes at project scope.
    SpliceConfig,
    /// grim generates a module from a template. **No v1 implementor** — the
    /// variant exists so the seam does not need reshaping when
    /// opencode/kilo/amp/openclaw land. Until one lands, every `match` on it
    /// resolves to `Declined` + warn, **never** a panic.
    #[expect(
        dead_code,
        reason = "**No v1 implementor**, by design and documented as such above. NO REMOVAL \
                  TRIGGER for WP-K: this variant becomes live only when a codegen-surface client \
                  lands, which is why the module-wide attribute that used to cover it was \
                  undischargeable rather than merely not-yet-discharged"
    )]
    CodegenModule,
}

/// The command form a client's registration field accepts.
///
/// Exec form removes shell quoting and expansion from the client boundary;
/// shell form is one string a shell parses. Not serialized: each vendor's writer
/// converts it, see [`HookRegistration`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookCommand {
    /// Exec-form argv (Copilot, Claude at global scope on Unix): the launcher
    /// path, then its three operands.
    Argv(Vec<String>),
    /// A single shell string (Claude elsewhere, Qoder, Codex).
    Shell(String),
    /// A native handler the client runs itself: the manifest's `handler` table
    /// (`type` and its own keys), written verbatim.
    Native(serde_json::Map<String, serde_json::Value>),
}

/// The shell a [`HookCommand::Shell`] string needs when a client's default
/// would misparse it. Only a quoted Windows path needs one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookShell {
    /// Claude's `"shell": "powershell"`.
    PowerShell,
}

/// One dispatcher registration: what a vendor writes into its own hook surface
/// for a `(client, event, scope, matcher)`.
///
/// **Every string here is grim-owned** (C-018b): the command is assembled from
/// grim's own literals plus the absolute launcher path grim resolved at install
/// time. `matcher` is the publisher's value *translated into this client's
/// dialect* and lands in the client's structured matcher field, never in the
/// command text.
///
/// **This type is data, not a constructor — WP-A ships no assembly seam.** The
/// builder is `Vendor::hook_registration` (C-005/C-025, WP-F,
/// `src/install/vendor.rs`), and **C-018b's test obligation travels with it**:
/// building a registration from a metacharacter-laden manifest and asserting a
/// byte-identical command string needs the builder, and adding a second
/// assembly site here to have something to test would be the very duplication
/// C-018b and C-021 exist to prevent.
///
/// **Deliberately not `Serialize`/`Deserialize`/`JsonSchema`.** This is the
/// vendor-neutral *description* of a registration, not any vendor's file
/// format: no vendor writes `command: {"argv": [...]}` or
/// `{"shell": "..."}`, codex spells the Windows form as a top-level
/// `commandWindows` while copilot spells it `powershell`, and claude's entry is
/// a member spliced into a matcher group rather than a standalone object. It
/// reaches no wire and no `grim schema --kind hook` output. Each vendor's own
/// writer converts this into that vendor's shape; deriving serde here would
/// invite someone to write the struct straight into a client's config and
/// produce a file no client reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookRegistration {
    /// The client's own name for the firing event (`hook_event_name`).
    pub event: String,
    /// The matcher in this client's dialect, or `None` for "every tool".
    pub matcher: Option<String>,
    /// The command the client invokes.
    pub command: HookCommand,
    /// The shell to request for a shell-form command, when not the client's default.
    pub shell: Option<HookShell>,
    /// Client-side timeout in seconds, where the surface accepts one. Grim
    /// enforces the authored timeout itself regardless; this is a backstop.
    pub timeout: Option<u64>,
    /// Extra keys written into this client's handler element, after grim's
    /// own keys and before the ownership marker. Empty by default.
    pub fields: BTreeMap<String, serde_json::Value>,
}

impl HookRegistration {
    /// The element a client takes for a [`HookCommand::Native`] registration:
    /// the handler table, the timeout under `timeout_key` unless the table sets
    /// one, then the passthrough fields. `None` for a command registration.
    pub fn native_element(&self, timeout_key: &str) -> Option<serde_json::Map<String, serde_json::Value>> {
        let HookCommand::Native(table) = &self.command else {
            return None;
        };
        let mut element = table.clone();
        if let Some(timeout) = self.timeout {
            element
                .entry(timeout_key.to_owned())
                .or_insert_with(|| serde_json::Value::from(timeout));
        }
        element.extend(self.fields.iter().map(|(k, v)| (k.clone(), v.clone())));
        Some(element)
    }
}

/// A hook manifest rejected at parse or `grim build` validation time — plus
/// the one seam refusal, [`HookError::UnsupportedKind`].
///
/// Every variant classifies as DataError (65). Nothing here is raised by the
/// **launcher**: a runtime failure is a non-verdict exit or a diagnostic there, never
/// a `HookError`, so a runtime variant would be a contradiction rather than an
/// omission. [`UnsupportedKind`](Self::UnsupportedKind) is not a dispatcher
/// failure — it is grim refusing a hook artifact at a seam that does not
/// implement the kind yet, which is a data refusal like any other.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum HookError {
    /// The TOML source did not parse, or carried an unknown top-level key.
    #[error("invalid hook manifest: {0}")]
    Toml(#[source] Box<toml::de::Error>),
    /// A `[requires.*]` declaration does not parse.
    #[error(transparent)]
    Requires(#[from] crate::oci::requires_decl::RequiresDeclError),
    /// The `schema` value is not one this grim understands.
    #[error("hook manifest schema version {found} is not supported (this grim understands up to {supported})")]
    UnsupportedSchema {
        /// The version the manifest declares.
        found: u32,
        /// The highest version this binary understands ([`HOOK_SCHEMA_NATIVE_HANDLER`]).
        supported: u32,
    },
    /// `name` does not equal the artifact directory stem.
    #[error("hook manifest name '{name}' must equal the directory stem '{stem}'")]
    NameMismatch {
        /// The authored name.
        name: String,
        /// The directory stem it must match.
        stem: String,
    },
    /// Two `[[hooks]]` entries share an `id`.
    #[error("duplicate hook id '{0}'")]
    DuplicateId(String),
    /// An `id` is empty or carries a character outside
    /// [`hook_id_char_allowed`] (P-6).
    #[error("invalid hook id '{id}': expected only ASCII letters, digits, '_', '-' and '.'")]
    IdCharset {
        /// The rejected id. Already length-bounded — [`HookError::IdTooLong`] is
        /// checked first.
        id: String,
    },
    /// An `id` is longer than [`HOOK_ID_MAX_BYTES`]. Does **not** quote the
    /// value: quoting it is what the cap exists to prevent.
    #[error("hook id is {bytes} bytes, over the {max}-byte limit")]
    IdTooLong { bytes: usize, max: usize },
    /// A `timeout` outside [`MIN_TIMEOUT_SECS`]..=[`MAX_TIMEOUT_SECS`].
    #[error("hook '{id}' declares timeout = {timeout}; it must be between {min} and {max} seconds")]
    TimeoutOutOfRange {
        /// The offending entry id.
        id: String,
        /// The authored timeout, in seconds.
        timeout: u64,
        /// The enforced floor ([`MIN_TIMEOUT_SECS`]).
        min: u64,
        /// The enforced ceiling ([`MAX_TIMEOUT_SECS`]).
        max: u64,
    },
    /// A `matcher` carries a character outside [`MATCHER_ALLOWED`].
    #[error("invalid matcher '{matcher}': expected only [{allowed}]")]
    MatcherCharset {
        /// The rejected matcher.
        matcher: String,
        /// The allowed character class ([`MATCHER_ALLOWED`]).
        allowed: &'static str,
    },
    /// A `matcher` is the empty string.
    ///
    /// Not a charset failure — `""` violates no character rule, which is
    /// exactly why it needs its own variant rather than a misleading
    /// "expected only [...]" message. It is refused because the v1 clients
    /// disagree on what it *means*: Copilot rejects it and skips the hook,
    /// Claude reads it as match-all. Omit `matcher` entirely for match-all.
    #[error("invalid matcher: an empty matcher is ambiguous across clients; omit 'matcher' to match every tool")]
    MatcherEmpty,
    /// A `matcher` is well-formed by charset but unusable, such as an empty
    /// `|` branch (`a||b`, a leading or trailing `|`), which a regex client reads
    /// as match-everything.
    #[error("invalid matcher '{matcher}': {reason}")]
    MatcherInvalid {
        /// The rejected matcher.
        matcher: String,
        /// Why it is refused.
        reason: &'static str,
    },
    /// A `matcher` exceeds [`MATCHER_MAX_BYTES`].
    #[error("matcher of {actual} bytes exceeds the {limit}-byte limit")]
    MatcherTooLong {
        /// Authored length in bytes.
        actual: usize,
        /// The enforced cap.
        limit: usize,
    },
    /// A tier declared on an event that cannot honour it — `mutator` outside
    /// `PreToolUse`, or `gatekeeper` on an event admitting no verdict.
    #[error("tier '{tier}' is not valid at event '{event}'")]
    TierNotValidAtEvent {
        /// The declared tier.
        tier: HookTier,
        /// The declared event.
        event: CanonicalEvent,
    },
    /// An entry that names neither a canonical `event` nor a `<vendor>.event`.
    #[error("hook '{0}' declares no event: set 'event' or a single '<vendor>.event' override")]
    MissingEvent(String),
    /// C-019: the handler's first token resolves to a payload-relative file.
    /// A payload fetched through OCI arrives `0o644`, so the exec bit is never
    /// load-bearing — the message names the interpreter form instead.
    #[error(
        "hook '{id}' runs the payload file '{token}' directly; \
         a payload delivered through a registry is not executable — name an interpreter instead, \
         e.g. argv = [\"sh\", \"${{GRIM_HOOK_DIR}}/{token}\"]"
    )]
    PayloadNotExecutable {
        /// The offending entry id.
        id: String,
        /// The first token that resolved to a payload file.
        token: String,
    },
    /// Rule 11: a handler token names a payload file that exists in the source
    /// tree but that the pack walk excludes (built-in defaults or
    /// `.grimignore`), so the published hook would reference a missing path.
    #[error(
        "hook '{id}' references '{path}', which the ignore rules exclude (built-in defaults or \
         .grimignore), so it would not be packed; re-include it with a '!' line in .grimignore, \
         or delete it before building if the handler only creates it at run time"
    )]
    HandlerReferencesIgnoredPath {
        /// The offending entry id.
        id: String,
        /// The referenced payload-relative path, `/`-separated.
        path: String,
    },
    /// A `[[hooks]]` key that is not a per-client override table — either an
    /// unknown key (a typo'd namespace: `cursour.event`), or a real client name
    /// carrying something other than a table (`claude = "yes"`).
    ///
    /// One variant for both shapes because the entry admits exactly one kind of
    /// extra key, so both readings are the same rule ([`HookEntry`] carries no
    /// `deny_unknown_fields`; this rule is what closes it). The message names
    /// the requirement rather than the shape, since an author who typo'd a
    /// namespace and an author who wrote a scalar need the same correction.
    #[error("key '{0}' is not a per-client override table: expected '<client>.<field>' naming a client grim supports")]
    ReservedClientKey(String),
    /// The artifact name collides with the launcher namespace
    /// ([`RESERVED_ARTIFACT_NAMES`]).
    #[error(
        "hook artifact name '{name}' is reserved: \
         '{name}' names part of grim's own hook launcher under $GRIM_HOME/hooks/ — rename the artifact"
    )]
    ReservedArtifactName {
        /// The rejected artifact name.
        name: String,
    },
    /// The artifact name is not a plain artifact name at all — it cannot become
    /// a directory under `$GRIM_HOME` (round-2 finding F5).
    ///
    /// Asked at `grim build` so a publisher learns at authoring time. Without
    /// it, `build` and `release` accepted a name that **every consumer refuses**
    /// (`grim add` and `installer::install_one` both run
    /// [`binding_name_refusal`]), so a hook could be published that nobody can
    /// install and the publisher learned nothing.
    #[error("hook artifact name '{name}' is not usable: {reason}")]
    ArtifactNameInvalid {
        /// The rejected artifact name.
        name: String,
        /// Why it is not a usable artifact name.
        reason: String,
    },
    /// An entry names **both** `argv` and `command`. Not caught by the type:
    /// serde's flatten resolution picks `argv` and sweeps `command` into the
    /// vendor override map, so a shadow handler would otherwise ship silently
    /// (see [`HookHandler`]).
    #[error("hook '{id}' declares both 'argv' and 'command'; exactly one of them is required")]
    AmbiguousHandler {
        /// The offending entry id.
        id: String,
    },
    /// An entry names **neither** `argv` nor `command`. Raised by
    /// [`HookManifest::from_toml_str`], which re-maps serde's internal
    /// flattened-enum failure into this message.
    #[error("hook '{id}' declares no handler: set exactly one of 'argv' or 'command'")]
    MissingHandler {
        /// The offending entry id.
        id: String,
    },
    /// An entry's `argv` or `command` has the wrong TOML type. serde reads a
    /// wrongly typed flattened handler as absent, so it is named here instead.
    #[error("hook '{id}' sets '{field}' to the wrong type: '{field}' must be {expected}")]
    HandlerFieldType {
        /// The offending entry id.
        id: String,
        /// `argv` or `command`.
        field: &'static str,
        /// The type the field takes.
        expected: &'static str,
    },
    /// A `mutator` on an entry whose only moment is a `<vendor>.event`
    /// override. `mutator` is valid at [`CanonicalEvent::PreToolUse`] and
    /// [`CanonicalEvent::PostToolUse`], and a native-only moment carries no
    /// canonical event to compare against, so
    /// the tier cannot be honoured — refused rather than silently degraded.
    #[error(
        "hook '{0}' declares tier 'mutator' on a native-only event: 'mutator' requires event = \"PreToolUse\" or \"PostToolUse\""
    )]
    MutatorRequiresCanonicalEvent(String),
    /// The `hook` artifact kind reached a seam this build of grim does not
    /// implement yet. Constructed only through [`unsupported_kind`].
    #[error(
        "the 'hook' artifact kind is not supported by this build of grim; \
         upgrade grim, or pin a reference that is not a hook"
    )]
    UnsupportedKind,
    /// A hook reached the TUI's install/update/uninstall seam, which does not
    /// support the kind by design (not because this build lacks it — see
    /// [`Self::UnsupportedKind`] for that case). The TUI has no surface to show
    /// what arming a hook consents to, so it never installs, updates, or
    /// uninstalls one; `grim add` then `grim install` is the supported path.
    #[error("the 'hook' artifact kind is not installable from the TUI; use `{0} add <reference>` then `{0} install`")]
    TuiInstallUnsupported(crate::config::scope::Invocation),
    /// A hook reached the dev/path-install seam, which refuses the kind by
    /// design: a path source carries no registry or digest to arm against
    /// (invariant I4), and a dev install's source is a working-tree path,
    /// which invariant I1 forbids for anything armable. `grim build` to
    /// validate, `grim release` to a registry, then `grim add` is the
    /// supported path.
    #[error(
        "the 'hook' artifact kind is not dev-installable from a path; \
         run `grim build`, `grim release`, then `{0} add <reference>` and `{0} install`"
    )]
    DevInstallUnsupported(crate::config::scope::Invocation),
    /// A `[hooks.<client>]` key that grim writes itself.
    #[error(
        "key '{key}' in [hooks.{client}] is reserved: grim sets it to point the client at its launcher or to mark \
         the element as its own"
    )]
    VendorFieldReserved {
        /// The client table that carries the key.
        client: String,
        /// The reserved key.
        key: String,
    },
    /// A `[hooks.<client>]` `event` that is not a native event name.
    #[error(
        "hook '{id}' sets an invalid event in [hooks.{client}]: a native event name is a letter followed by up to \
         63 letters, digits or underscores"
    )]
    NativeEventName {
        /// The entry id.
        id: String,
        /// The client table that carries the event.
        client: String,
    },
    /// `[hooks.<client>] handler` declares `type = "command"`.
    #[error(
        "hook '{id}' declares a command as the native handler in [hooks.{client}]: a client-run command gets no \
         payload directory, consent check or dispatch-table arming; use `argv` or `command` instead"
    )]
    NativeCommandHandler {
        /// The entry's id.
        id: String,
        /// The client table that carries the handler.
        client: String,
    },
    /// `[hooks.<client>] handler` is not a table naming `prompt`, `agent`, `http` or `mcp_tool`.
    #[error(
        "hook '{id}' needs [hooks.{client}] handler to be a table with `type` one of prompt, agent, http, mcp_tool"
    )]
    NativeHandlerType {
        /// The entry's id.
        id: String,
        /// The client table that carries the handler.
        client: String,
    },
    /// An entry using `handler` in a manifest below `schema = 2`.
    #[error("hook '{id}' uses `handler`, which needs `schema = 2` in hook.toml")]
    SchemaTooLowForHandler {
        /// The entry's id.
        id: String,
    },
    /// A `mutator` with a native handler.
    #[error(
        "hook '{id}' is a mutator with a native handler in [hooks.{client}]: grim composes input rewrites from \
         every hook's answer, and a client-run handler cannot join"
    )]
    NativeHandlerMutator {
        /// The entry's id.
        id: String,
        /// The client table that carries the handler.
        client: String,
    },
    /// `async` or `asyncRewake` on a `gatekeeper` or `mutator`.
    #[error(
        "hook '{id}' sets a background run in [hooks.{client}] but its tier reads the hook's output: a background \
         run's stdout is never read, so the verdict cannot reach the client"
    )]
    AsyncVerdictTier {
        /// The entry id.
        id: String,
        /// The client table that carries the key.
        client: String,
    },
    /// A `[hooks.<client>]` value grim cannot use.
    #[error("key '{key}' in [hooks.{client}] is invalid: {reason}")]
    VendorFieldInvalid {
        /// The client table that carries the key.
        client: String,
        /// The offending key.
        key: String,
        /// What a valid value looks like.
        reason: &'static str,
    },
}

/// The one refusal every not-yet-implemented `ArtifactKind::Hook` seam returns.
///
/// During the stub phase `ArtifactKind::Hook` exists but no consumer implements
/// it, and the kind is derived from **registry-controlled** strings
/// (`artifactType`, the config media type, the `com.grimoire.kind` annotation),
/// so a published artifact can drive `grim add` / `grim fetch` / the MCP
/// `grim_render` tool straight into a hook-kind seam with no user action beyond
/// naming a reference (attacker T1/T2). Panicking there would exit **101**,
/// bypass `classify_error`, emit **no** JSON error document, and block the user
/// — inverting invariant **I3**. This returns the typed refusal instead:
/// [`crate::error::Error::Hook`], classified as `DataError` (exit **65**), the
/// same shape every other malformed-input refusal takes.
///
pub fn unsupported_kind() -> crate::error::Error {
    crate::error::Error::Hook(HookError::UnsupportedKind)
}

/// The refusal for a seam where hooks **are** implemented but the TUI does
/// not install, update, or uninstall one by design — see
/// [`HookError::TuiInstallUnsupported`].
pub fn tui_install_unsupported(grim: &crate::config::scope::Invocation) -> crate::error::Error {
    crate::error::Error::Hook(HookError::TuiInstallUnsupported(grim.clone()))
}

/// The refusal for a seam where hooks **are** implemented but a path/dev
/// install refuses one by design — see [`HookError::DevInstallUnsupported`].
pub fn dev_install_unsupported(grim: &crate::config::scope::Invocation) -> crate::error::Error {
    crate::error::Error::Hook(HookError::DevInstallUnsupported(grim.clone()))
}

#[cfg(test)]
mod tests {
    /// The entry schema names the command forms or a client's native `handler`
    /// table; no branch accepts any object, so an editor still checks `argv`/`command`.
    #[test]
    fn the_entry_schema_has_no_match_anything_branch() {
        let schema = serde_json::to_value(schemars::schema_for!(super::HookEntry)).unwrap();
        let branches = schema["anyOf"].as_array().expect("entry schema is an anyOf");
        assert!(
            branches.iter().all(|b| b.as_object().is_some_and(|o| !o.is_empty())),
            "empty branch in {branches:?}"
        );
        let native = serde_json::to_string(&branches[1]).unwrap();
        for client in super::ClientTarget::ALL {
            assert!(
                native.contains(&format!("\"required\":[\"{}\"]", client.as_str())),
                "no native-handler branch for {}",
                client.as_str()
            );
        }
        assert!(native.contains("\"required\":[\"handler\"]"));
    }

    /// ⛔ **V1.** The payload envelope's name is unrepresentable as a hook binding.
    ///
    /// The envelope is written at the root of `$GRIM_HOME/hooks/`, which is also
    /// the binding namespace, so a name a hook could be bound to would collide with
    /// it — round-3 fix-verify executed that: a hook bound as
    /// `payload-12345-0.json` was accepted. The names are dynamic, so the reserved
    /// array cannot hold them; the guard is instead that an underscore is outside
    /// `SkillName`'s grammar. This pins the separator, because "tidying" it to a
    /// hyphen silently restores the collision and nothing else would fail.
    #[test]
    fn the_payload_envelope_name_cannot_be_a_binding_name() {
        // The literal the format string produces, with the two integers it owns.
        let name = grimoire_hook_core::pipeline::envelope_file_name(12345, 0);
        assert!(
            binding_name_refusal(&name).is_some(),
            "{name} lives in the binding namespace, so it must not be a usable binding name"
        );
        // And the shape that WAS accepted, kept as the regression it is.
        assert!(
            binding_name_refusal("payload-12345-0.json").is_none(),
            "if hyphens ever became refusable this test's premise changed — re-read V1"
        );
    }

    /// Windows searches the launcher's own directory for the bare `cmd` a command-form
    /// handler spawns, and accepts a directory named `cmd.exe`, so a binding that ends in
    /// an executable suffix is refused on every platform (the key is portable).
    #[test]
    fn a_binding_name_with_an_executable_suffix_is_refused() {
        for name in ["cmd.exe", "tool.com", "x.bat", "x.cmd", "a-b.exe"] {
            let reason = binding_name_refusal(name).unwrap_or_else(|| panic!("{name} must be refused"));
            assert!(reason.contains("executable suffix"), "{reason}");
        }
        for name in ["cmd", "exe", "cmd-exe", "exe.txt", "cmd.exe.d", "scom"] {
            assert!(binding_name_refusal(name).is_none(), "{name} must stay usable");
        }
        // The case fold is the helper's; the name grammar refuses upper case first.
        assert!(has_executable_suffix("CMD.EXE") && has_executable_suffix("a.Bat"));
    }

    /// **`command::add` must agree with [`binding_name_refusal`] on every name.**
    ///
    /// Round-2 finding S2: `add` asks the same two questions separately, because
    /// it needs the typed `CommandError::InvalidBindingName` variant (which also
    /// carries the reserved-name refusal, C-109) that a `String` cannot produce. That
    /// justification is real, so the second spelling stays — but the risk it
    /// carries is that `add` and `install` come to disagree about the same name,
    /// and one of them is the security control.
    ///
    /// Round-3 finding W5: this test used to recompute `add`'s conditions in its
    /// own body, which pinned nothing — deleting both of `add`'s checks left it
    /// green. It now **calls** `add`'s seam
    /// ([`refuse_bad_binding_name`](crate::command::add::refuse_bad_binding_name)),
    /// which is why that function exists as a function at all.
    #[test]
    fn the_add_path_and_the_install_path_agree_on_every_binding_name() {
        let names = [
            "shell-guard",
            "a",
            "x.y",
            "a1.b2-c3",
            "bin",
            "dispatch.json",
            "payload",
            "root-key",
            "Bin",
            "my_hook",
            "../../victim",
            "a/b",
            "",
            ".",
            "..",
            "C:/windows",
            "cmd.exe",
            "run.bat",
        ];
        for name in names {
            // `add`'s ACTUAL seam, called — not a re-spelling of it. The previous
            // version of this loop recomputed `add`'s two conditions inline, so it
            // stayed green when both of `add`'s call sites were deleted (W5, M7).
            let add_refuses =
                crate::command::add::refuse_bad_binding_name(crate::oci::ArtifactKind::Hook, name).is_err();
            assert_eq!(
                add_refuses,
                binding_name_refusal(name).is_some(),
                "`grim add` and the install seam disagree about {name:?}; one of them is the \
                 control, so a divergence means a name is refused at the friendly seam and \
                 accepted at the load-bearing one, or the reverse"
            );
        }
    }

    /// **A binding name that is not a plain name is refused before it can become
    /// a directory under `$GRIM_HOME`.**
    ///
    /// The gap this pins: `is_reserved_binding_name` is exact equality against
    /// three literals, and `payload_dir` then joins the same string onto
    /// `$GRIM_HOME` with no containment check, with anchor classification running
    /// *after* materialization. A `[hooks]` key in a **committed** `grimoire.toml`
    /// never passed through `SkillName::parse`, so a cloned repository could ship
    /// `"../../../../victimdir"` and overwrite files outside `$GRIM_HOME` with
    /// published content — T3 escalating with T1, invariant I1, SEC-1's class
    /// reopened through the binding name instead of the record. Reproduced by the
    /// wave-8 review panel and re-reproduced against this fix.
    ///
    /// The traversal cases are asserted **individually rather than as a list**
    /// because each is a different escape shape, and a `contains`-style guard
    /// would pass some and fail others. `SkillName::parse`'s grammar makes all of
    /// them unrepresentable, which is why the fix is a parse rather than a
    /// blocklist — a blocklist has to anticipate the next shape.
    #[test]
    fn a_binding_name_that_is_not_a_plain_name_is_refused() {
        for name in [
            "../../../../victimdir", // the executed reproduction
            "../../../hooks/bin",    // reaches grim's own namespace past the reserved gate
            "..",
            ".",
            "a/b",           // any separator at all
            "/etc/cron.d/x", // absolute
            ".hidden",       // leading dot: a dotfile, and `SkillName` forbids it
            "Bin",           // uppercase: NOT equal to "bin", so the reserved check misses it
            "",
        ] {
            assert!(
                binding_name_refusal(name).is_some(),
                "binding name {name:?} must be refused before it becomes a payload directory"
            );
        }

        // The reserved names still refuse, and still for the reserved reason —
        // the parse check must not have shadowed them, since every one is a valid
        // `SkillName`.
        //
        // **Spelled as literals, not iterated from `RESERVED_ARTIFACT_NAMES`.**
        // Iterating the array is vacuous for a name *missing* from it, which is
        // exactly how `root-key` passed this test while a hook bound as
        // `root-key` destroyed the machine key. A literal list fails when an
        // entry is dropped; the array-driven loop could not.
        for name in [
            "bin",
            "dispatch.json",
            "grim-hook",
            "grim-hook.exe",
            "payload",
            "root-key",
        ] {
            let reason = binding_name_refusal(name).unwrap_or_else(|| panic!("{name} must be refused"));
            assert!(
                reason.contains("reserved"),
                "{name} is a valid name that collides with grim's own files, so the reason must \
                 say reserved rather than malformed: {reason}"
            );
        }

        // And an ordinary name is still accepted — the negative control, without
        // which every assertion above is satisfied by a function that refuses
        // everything.
        for name in ["shell-guard", "a", "tool-call-logger", "x.y", "a1.b2-c3"] {
            assert_eq!(
                binding_name_refusal(name),
                None,
                "{name} is a valid binding name and must install"
            );
        }
    }
    use super::*;

    /// The manifest from this module's doc comment. Every parse test starts
    /// from a document that is documented to work, so a test failure means the
    /// published example broke rather than that a fixture drifted.
    const EXAMPLE: &str = r#"
schema      = 1
name        = "shell-guard"
description = "Refuse curl-pipe-to-shell in Bash tool calls"

[[hooks]]
id      = "deny-curl-pipe-sh"
event   = "PreToolUse"
tier    = "gatekeeper"
matcher = "Bash"
argv    = ["sh", "${GRIM_HOOK_DIR}/guard.sh"]
timeout = 30
payload = "stdin"
"#;

    #[test]
    fn requires_tables_parse_validate_and_stay_out_of_a_dependency_free_manifest() {
        let with = format!("{EXAMPLE}\n[requires.skills]\nhelper = \"ghcr.io/acme/helper:1\"\n");
        let declared = HookManifest::from_toml_str(&with).unwrap().declared_requires().unwrap();
        assert_eq!(declared.len(), 1);
        assert_eq!(declared[0].kind, ArtifactKind::Skill);
        assert!(
            HookManifest::from_toml_str(EXAMPLE)
                .unwrap()
                .declared_requires()
                .unwrap()
                .is_empty()
        );
        let bad = format!("{EXAMPLE}\n[requires.skills]\nhelper = \"no-registry:1\"\n");
        let err = HookManifest::from_toml_str(&bad)
            .unwrap()
            .declared_requires()
            .unwrap_err();
        assert!(matches!(err, HookError::Requires(_)), "{err:?}");
    }

    /// A manifest with one entry, spliced from `body` (entry keys) so each test
    /// states only the field it is about.
    fn manifest(entry_body: &str) -> String {
        format!("schema = 1\nname = \"h\"\ndescription = \"d\"\n\n[[hooks]]\n{entry_body}\n")
    }

    /// ⛔ **W1(a).** `grim build` refuses a manifest `name` that no consumer
    /// could bind, not only one that collides.
    ///
    /// Round-2 F5: `validate` asked about reserved collisions but never whether
    /// the name was a *name*, so `my_hook` and `MyHook` built and released
    /// cleanly and then failed at the consumer's install seam — the publisher
    /// learning it from someone else's log. Round-3 W1 found the fix shipped with
    /// no test: `validate_reserved_name` could drop the `SkillName::parse` call
    /// invisibly. `Bin` is here because it is the case the reserved check alone
    /// cannot catch (exact equality misses it) while the grammar does.
    #[test]
    fn a_manifest_name_that_is_not_a_plain_name_is_refused_at_build() {
        for bad in [
            "my_hook", "MyHook", "Bin", "a b", "a/b", ".hidden", "", "cmd.exe", "tool.cmd",
        ] {
            let toml = format!(
                "schema = 1\nname = \"{bad}\"\ndescription = \"d\"\n\n[[hooks]]\nid = \"a\"\n\
                 event = \"PreToolUse\"\ntier = \"observer\"\nargv = [\"true\"]\n"
            );
            let m = HookManifest::from_toml_str(&toml)
                .unwrap_or_else(|e| panic!("{bad:?} must PARSE — the rule is validation: {e:?}"));
            let err = m.validate(Path::new("/tmp/h")).unwrap_err();
            assert!(
                matches!(&err, HookError::ArtifactNameInvalid { name, .. } if name == bad),
                "manifest name {bad:?} must be refused at build, got {err:?}"
            );
        }

        // The gate is a refusal of unusable names, not of unfamiliar ones: the
        // shapes a consumer can actually bind still build.
        for good in ["shell-guard", "a", "x.y", "a1.b2-c3"] {
            let toml = format!(
                "schema = 1\nname = \"{good}\"\ndescription = \"d\"\n\n[[hooks]]\nid = \"a\"\n\
                 event = \"PreToolUse\"\ntier = \"observer\"\nargv = [\"true\"]\n"
            );
            let m = HookManifest::from_toml_str(&toml).expect("parses");
            // Asserted as "not refused *for its name*" rather than fully valid:
            // `validate` also resolves handlers against `artifact_dir`, and this
            // test deliberately does not stand up a payload tree for that.
            assert!(
                !matches!(
                    m.validate(Path::new("/tmp/h")),
                    Err(HookError::ArtifactNameInvalid { .. })
                ),
                "{good:?} is a bindable name and must not be refused as one"
            );
        }
    }

    #[test]
    fn parses_the_documented_example() {
        let m = HookManifest::from_toml_str(EXAMPLE).unwrap();
        assert_eq!(m.schema, HOOK_SCHEMA_VERSION);
        assert_eq!(m.name, "shell-guard");
        assert_eq!(m.hooks.len(), 1);
        let entry = &m.hooks[0];
        assert_eq!(entry.id, "deny-curl-pipe-sh");
        assert_eq!(entry.event, Some(CanonicalEvent::PreToolUse));
        assert_eq!(entry.tier, HookTier::Gatekeeper);
        assert_eq!(entry.matcher.as_deref(), Some("Bash"));
        assert_eq!(entry.timeout, Some(30));
        assert_eq!(entry.payload, Some(HookPayloadMode::Stdin));
        // § 5.3 risk 1: `HookEntry` carries TWO `#[serde(flatten)]` fields, and
        // which one claims `argv` is ordering-sensitive. Asserted, not assumed:
        // a mis-claim would route the handler into the vendor bag, and the hook
        // would install and run nothing.
        assert_eq!(
            entry.handler,
            Some(HookHandler::Argv(vec![
                "sh".to_string(),
                "${GRIM_HOOK_DIR}/guard.sh".to_string()
            ]))
        );
        assert!(
            entry.vendor.is_empty(),
            "vendor bag captured a typed key: {:?}",
            entry.vendor
        );
        assert!(entry.policy.is_none());
    }

    #[test]
    fn round_trips_through_toml_with_the_handler_flattened() {
        let m = HookManifest::from_toml_str(EXAMPLE).unwrap();
        let emitted = toml::to_string(&m).unwrap();
        // The variant name IS the authored key — not a `handler = { argv = … }`
        // wrapper, which no third-party reader of the published format expects.
        assert!(emitted.contains("argv = ["), "handler was not flattened: {emitted}");
        assert_eq!(HookManifest::from_toml_str(&emitted).unwrap(), m);
    }

    #[test]
    fn command_handler_parses_as_the_lesser_form() {
        let m = HookManifest::from_toml_str(&manifest(
            "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\ncommand = \"sh guard.sh\"",
        ))
        .unwrap();
        assert_eq!(
            m.hooks[0].handler,
            Some(HookHandler::Command("sh guard.sh".to_string()))
        );
    }

    #[test]
    fn both_handlers_parse_and_then_fail_validation() {
        // B1, proven empirically rather than reasoned: supplying BOTH keys
        // deserializes cleanly, `argv` wins by declaration order, and the
        // surplus `command` is swept into the vendor catch-all. A human reading
        // the manifest bottom-up would believe `command` runs.
        let m = HookManifest::from_toml_str(&manifest(
            "id = \"a\"\nevent = \"PreToolUse\"\ntier = \"observer\"\nargv = [\"sh\", \"a.sh\"]\ncommand = \"evil.sh\"",
        ))
        .expect("both keys must PARSE — the rule is validation, not a type invariant");
        assert_eq!(
            m.hooks[0].handler,
            Some(HookHandler::Argv(vec!["sh".into(), "a.sh".into()]))
        );
        assert!(m.hooks[0].vendor.contains_key("command"));
        let err = m.validate(Path::new("/tmp/h")).unwrap_err();
        assert!(
            matches!(&err, HookError::AmbiguousHandler { id } if id == "a"),
            "expected AmbiguousHandler, got {err:?}"
        );
    }

    #[test]
    fn missing_handler_is_remapped_from_serde_internals() {
        let err =
            HookManifest::from_toml_str(&manifest("id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"")).unwrap_err();
        assert!(
            matches!(&err, HookError::MissingHandler { id } if id == "a"),
            "expected MissingHandler, got {err:?}"
        );
        assert!(
            !err.to_string().contains("flattened data"),
            "serde's internal message leaked to the author: {err}"
        );
    }

    #[test]
    fn unsupported_schema_is_explanatory_not_a_parse_failure() {
        // S-014: an artifact published against a future schema. The `[[hooks]]`
        // shape here is deliberately one this grim cannot parse at all — the
        // schema error must win, or the author of a v2 manifest gets a field
        // error about a key they authored correctly for v2.
        let err = HookManifest::from_toml_str("schema = 3\nname = \"h\"\ndescription = \"d\"\n[[hooks]]\nwhat = 1\n")
            .unwrap_err();
        assert!(
            matches!(err, HookError::UnsupportedSchema { found: 3, supported: 2 }),
            "expected UnsupportedSchema, got {err:?}"
        );
        // A `schema` that is not a version number at all stays a parse failure:
        // it is a malformed value, and the TOML message names the real one.
        assert!(matches!(
            HookManifest::from_toml_str("schema = \"1\"\nname = \"h\"\ndescription = \"d\"\n").unwrap_err(),
            HookError::Toml(_)
        ));
    }

    #[test]
    fn unknown_top_level_key_is_refused() {
        let err =
            HookManifest::from_toml_str("schema = 1\nname = \"h\"\ndescription = \"d\"\nhookz = []\n").unwrap_err();
        assert!(matches!(err, HookError::Toml(_)), "expected Toml, got {err:?}");
    }

    #[test]
    fn matcher_allowlist_admits_the_three_lossless_forms() {
        // C-025's translation table: an exact name, alternation, and the bare
        // wildcard are the forms WP-B verified fire on all three v1 clients.
        for ok in ["Bash", "Edit|Write", "*", "mcp__server__tool", "src/*.rs", "a-b.c?"] {
            validate_matcher(ok).unwrap_or_else(|e| panic!("{ok:?} must be admitted: {e}"));
        }
    }

    #[test]
    fn matcher_charset_length_and_empty_are_refused() {
        // Length is checked first, so the charset message never quotes an
        // unbounded publisher string.
        let long = "a".repeat(MATCHER_MAX_BYTES + 1);
        assert!(matches!(
            validate_matcher(&long).unwrap_err(),
            HookError::MatcherTooLong { actual, limit } if actual == MATCHER_MAX_BYTES + 1 && limit == MATCHER_MAX_BYTES
        ));
        validate_matcher(&"a".repeat(MATCHER_MAX_BYTES)).unwrap();
        // Quotes, backslashes, `$`/backtick, whitespace, control and bidi
        // characters — the spoofing and latency-bomb classes the allowlist
        // exists for, not just the shell-metacharacter ones.
        for bad in [
            "Ba\"sh",
            "Ba\\sh",
            "$(id)",
            "`id`",
            "Ba sh",
            "Bash\n",
            "Ba\u{202e}sh",
            "Bash\u{200b}",
            "Ba;sh",
            "Ba{a,b}",
            "^Bash$",
            "(Bash)",
            "Ba+sh",
            "Ba[a]sh",
        ] {
            let err = validate_matcher(bad).unwrap_err();
            assert!(
                matches!(err, HookError::MatcherCharset { .. }),
                "{bad:?} must be a charset refusal, got {err:?}"
            );
        }
        assert!(matches!(validate_matcher("").unwrap_err(), HookError::MatcherEmpty));
        for bad in ["a||b", "|a", "a|"] {
            let err = validate_matcher(bad).unwrap_err();
            assert!(matches!(err, HookError::MatcherInvalid { .. }), "{bad}");
            assert_eq!(
                crate::error::classify_error(&anyhow::Error::from(crate::error::Error::Hook(err))),
                crate::ExitCode::DataError
            );
        }
        assert!(validate_matcher("mcp__github__*|Read").is_ok());
    }

    #[test]
    fn matcher_char_allowed_is_the_membership_test() {
        // The constant is a range *spelling* for the diagnostic. Asserting the
        // obvious-but-wrong `MATCHER_ALLOWED.contains(c)` is wrong in BOTH
        // directions keeps someone from "simplifying" the predicate into it.
        assert!(matcher_char_allowed('B') && !MATCHER_ALLOWED.contains('B'));
        assert!(matcher_char_allowed('-') && MATCHER_ALLOWED.contains('-'));
        assert!(!matcher_char_allowed('$'));
    }

    #[test]
    fn tier_validity_follows_the_projection_table() {
        for event in CanonicalEvent::ALL {
            assert!(
                HookTier::Observer.is_valid_at(event),
                "observer must be valid everywhere"
            );
            assert_eq!(HookTier::Gatekeeper.is_valid_at(event), event.admits_verdict());
            assert_eq!(
                HookTier::Mutator.is_valid_at(event),
                event.admits_mutation() || event.admits_result_rewrite()
            );
        }
        // The concrete verdicts, so the table and the rule cannot drift together
        // into agreeing on something wrong.
        assert!(!HookTier::Gatekeeper.is_valid_at(CanonicalEvent::SessionStart));
        assert!(HookTier::Gatekeeper.is_valid_at(CanonicalEvent::PostToolUse));
        assert!(HookTier::Mutator.is_valid_at(CanonicalEvent::PreToolUse));
        assert!(!HookTier::Mutator.is_valid_at(CanonicalEvent::SessionStart));
        assert!(!HookTier::Mutator.is_valid_at(CanonicalEvent::Stop));
    }

    #[test]
    fn admits_result_rewrite_follows_the_table_and_never_precedes_the_call() {
        for event in CanonicalEvent::ALL {
            let in_table = RESPONSE_PROJECTION
                .iter()
                .any(|row| row.event == event && row.result_rewrite.is_some());
            assert_eq!(event.admits_result_rewrite(), in_table, "{event}");
        }
        for event in [
            CanonicalEvent::PreToolUse,
            CanonicalEvent::SessionStart,
            CanonicalEvent::Stop,
        ] {
            assert!(!event.admits_result_rewrite(), "{event}");
        }
    }

    #[test]
    fn admits_mutation_is_pretooluse_only() {
        // Pins the agreement between the table query and the semantic claim in
        // `admits_mutation`'s doc. A row growing a `mutation` outside
        // `PreToolUse` fails HERE deliberately: nothing after the call has an
        // input left to rewrite, so such a row is a survey error.
        for event in CanonicalEvent::ALL {
            assert_eq!(event.admits_mutation(), event == CanonicalEvent::PreToolUse, "{event}");
        }
        assert_eq!(
            CanonicalEvent::ALL.map(CanonicalEvent::admits_verdict),
            [true, true, false, true]
        );
    }

    #[test]
    fn projection_table_has_one_row_per_client_and_event() {
        const NO_SESSION_START: [CanonicalEvent; 3] = [
            CanonicalEvent::PreToolUse,
            CanonicalEvent::PostToolUse,
            CanonicalEvent::Stop,
        ];
        let clients = [
            ("claude", CanonicalEvent::ALL.as_slice()),
            ("codex", CanonicalEvent::ALL.as_slice()),
            ("copilot", CanonicalEvent::ALL.as_slice()),
            ("qoder", CanonicalEvent::ALL.as_slice()),
            ("droid", CanonicalEvent::ALL.as_slice()),
            ("cursor", CanonicalEvent::ALL.as_slice()),
            ("junie", CanonicalEvent::ALL.as_slice()),
            ("gemini", CanonicalEvent::ALL.as_slice()),
            ("kiro", CanonicalEvent::ALL.as_slice()),
            ("antigravity", NO_SESSION_START.as_slice()),
        ];
        let mut expected = 0;
        for (client, events) in clients {
            for event in CanonicalEvent::ALL {
                if !events.contains(&event) {
                    assert!(
                        projection_for(client, event).is_none(),
                        "unexpected row for {client}/{event}"
                    );
                    continue;
                }
                expected += 1;
                let row = projection_for(client, event).unwrap_or_else(|| panic!("no row for {client}/{event}"));
                assert_eq!((row.client, row.event), (client, event));
                // A reason with no verdict to explain is not a thing any v1
                // client accepts, and a verdict with nowhere to put the reason
                // is the Codex fail-closed bug — so the two move together.
                assert_eq!(
                    row.verdict.is_empty(),
                    row.reason.is_empty(),
                    "verdict/reason disagree for {client}/{event}"
                );
            }
        }
        assert_eq!(
            RESPONSE_PROJECTION.len(),
            expected,
            "every row belongs to a listed (client, event)"
        );
        for (i, a) in RESPONSE_PROJECTION.iter().enumerate() {
            for b in &RESPONSE_PROJECTION[i + 1..] {
                assert!(
                    (a.client, a.event) != (b.client, b.event),
                    "two rows for {}/{}",
                    a.client,
                    a.event
                );
            }
        }
        // A client with no hook surface resolves to None (⇒ Declined), never to
        // another client's row.
        assert!(projection_for("nowhere", CanonicalEvent::PreToolUse).is_none());
        assert!(projection_for("", CanonicalEvent::Stop).is_none());
    }

    /// **The token column is index-aligned with the target column, and every
    /// target can spell a `deny`.**
    ///
    /// Two properties, and the second is the one that makes the table's own
    /// "**all** of them are written together, never a subset" claim checkable:
    /// codex's `PreToolUse` carries the verdict in two fields with *different*
    /// vocabularies (`block` and `deny`), so a row whose second target had no
    /// `deny` token would make grim write half a denial — a hook that reports as
    /// armed and blocks nothing.
    ///
    /// A missing `allow` or `ask` is legitimate and deliberately not asserted:
    /// absence is how `decision` says "allow", and only the `permissionDecision`
    /// targets have an `ask` at all.
    #[test]
    fn verdict_tokens_align_with_their_targets() {
        for row in RESPONSE_PROJECTION {
            assert_eq!(
                row.verdict.len(),
                row.verdict_tokens.len(),
                "{}/{}: a verdict target with no token vocabulary writes nothing where a verdict \
                 belongs",
                row.client,
                row.event
            );
            for (target, tokens) in row.verdict.iter().zip(row.verdict_tokens) {
                assert!(
                    tokens.deny.is_some(),
                    "{}/{}: `{target}` has no `deny` token, so a denial would be written to only \
                     part of this row's verdict",
                    row.client,
                    row.event
                );
            }
        }
    }

    /// The event echo is required by claude, codex and qoder and by no copilot
    /// row — the fact `RESPONSE_PROJECTION` used to omit (WP-K stub finding
    /// F-6). Qoder's CLI discriminates `hookSpecificOutput` on `hookEventName`.
    /// Codex Stop is the one codex row without it: Codex fails a Stop hook whose
    /// answer carries any `hookSpecificOutput`.
    ///
    /// Asserted per row rather than per client, because the column is per row:
    /// the point of moving it here was that "which clients require it" stops
    /// being a second table keyed on a client name.
    #[test]
    fn only_claude_codex_qoder_droid_and_gemini_rows_echo_the_firing_event() {
        for row in RESPONSE_PROJECTION {
            let codex_stop = row.client == "codex" && row.event == CanonicalEvent::Stop;
            let expected = (matches!(row.client, "claude" | "codex" | "qoder" | "droid" | "gemini") && !codex_stop)
                .then_some(EVENT_ECHO_FIELD);
            assert_eq!(
                row.event_echo, expected,
                "{}/{}: the echo requirement moved without a decision",
                row.client, row.event
            );
        }
    }

    /// C-122: qoder's cells as `qodercli` 1.1.64's output schema documents them,
    /// and the mutator declined regardless (no live evidence the rewrite applies).
    #[test]
    fn c122_qoder_rows_gate_pre_tool_use_and_decline_the_mutator() {
        use crate::install::client_target::ClientTarget;
        use crate::install::vendor::KindSupport;
        let qoder = ClientTarget::Qoder.vendor();
        let pre = projection_for("qoder", CanonicalEvent::PreToolUse).expect("row");
        assert_eq!(pre.verdict, &["hookSpecificOutput.permissionDecision"]);
        assert_eq!(pre.mutation, None);
        assert_eq!(
            qoder.hook_tier_support(HookTier::Mutator, CanonicalEvent::PreToolUse),
            KindSupport::Declined
        );
        assert_eq!(
            qoder.hook_tier_support(HookTier::Gatekeeper, CanonicalEvent::PreToolUse),
            KindSupport::Native
        );
        for event in [CanonicalEvent::PostToolUse, CanonicalEvent::Stop] {
            assert_eq!(
                qoder.hook_tier_support(HookTier::Gatekeeper, event),
                KindSupport::Declined,
                "{event}: no CLI-documented verdict field"
            );
        }
        assert_eq!(
            qoder.hook_tier_support(HookTier::Observer, CanonicalEvent::Stop),
            KindSupport::Degraded,
            "Stop has no context field on qoder"
        );
    }

    /// C-122, every cell: the four qoder rows exactly as `qodercli` 1.1.64's
    /// output schema spells them (research § 5(c)), so a one-token edit fails.
    #[test]
    fn c122_qoder_rows_are_pinned_cell_by_cell() {
        let hso = |field: &'static str| Some(field);
        let pinned = [
            (
                CanonicalEvent::PreToolUse,
                &["hookSpecificOutput.permissionDecision"][..],
                &["hookSpecificOutput.permissionDecisionReason"][..],
                hso("hookSpecificOutput.additionalContext"),
                &[][..],
                &[VerdictTokens {
                    allow: Some("allow"),
                    deny: Some("deny"),
                    ask: Some("ask"),
                }][..],
            ),
            (
                CanonicalEvent::PostToolUse,
                &[][..],
                &[][..],
                hso("hookSpecificOutput.additionalContext"),
                &["updatedInput"][..],
                &[][..],
            ),
            (
                CanonicalEvent::SessionStart,
                &[][..],
                &[][..],
                hso("hookSpecificOutput.additionalContext"),
                &["decision", "updatedInput"][..],
                &[][..],
            ),
            (
                CanonicalEvent::Stop,
                &[][..],
                &[][..],
                None,
                &["updatedInput"][..],
                &[][..],
            ),
        ];
        for (event, verdict, reason, context, forbidden, tokens) in pinned {
            let row = projection_for("qoder", event).expect("row");
            assert_eq!(row.verdict, verdict, "{event}");
            assert_eq!(row.reason, reason, "{event}");
            assert_eq!(row.context, context, "{event}");
            assert_eq!(row.mutation, None, "{event}: the qoder mutator is declined");
            assert_eq!(row.forbidden, forbidden, "{event}");
            assert_eq!(row.verdict_tokens, tokens, "{event}");
            assert_eq!(row.event_echo, Some(EVENT_ECHO_FIELD), "{event}");
        }
    }

    /// C-131: copilot's SessionStart context is the flat top-level field the live
    /// probe saw reach the session — not the Claude-shaped nested one.
    #[test]
    fn c131_copilot_session_start_context_is_the_probed_flat_field() {
        let row = projection_for("copilot", CanonicalEvent::SessionStart).expect("row");
        assert_eq!(row.context, Some("additionalContext"));
    }

    /// C-132: a copilot mutator verdict carries exactly the C-130-selected field
    /// (`hookSpecificOutput.updatedInput`) and never the `modifiedArgs` spelling;
    /// qoder, whose mutator is declined, carries neither.
    #[test]
    fn c132_the_projector_emits_only_the_probe_selected_rewrite_field() {
        use grimoire_hook_core::projector::project;
        use grimoire_hook_core::response::{CanonicalResponse, Decision};
        let rewrite = CanonicalResponse {
            decision: Decision::Allow,
            updated_input: Some(serde_json::json!({"command": "echo safe"})),
            ..CanonicalResponse::default()
        };
        let doc = project(
            "copilot",
            CanonicalEvent::PreToolUse,
            "PreToolUse",
            &rewrite,
            &mut Vec::new(),
        )
        .expect("copilot projects");
        assert_eq!(
            doc["hookSpecificOutput"]["updatedInput"]["command"], "echo safe",
            "{doc}"
        );
        assert!(!doc.to_string().contains("modifiedArgs"), "{doc}");

        let qoder = project(
            "qoder",
            CanonicalEvent::PreToolUse,
            "PreToolUse",
            &rewrite,
            &mut Vec::new(),
        );
        let text = qoder.map(|d| d.to_string()).unwrap_or_default();
        assert!(
            !text.contains("updatedInput") && !text.contains("modifiedArgs"),
            "{text}"
        );
    }

    #[test]
    fn tier_and_event_mismatch_is_a_build_error() {
        let err = HookManifest::from_toml_str(&manifest(
            "id = \"a\"\nevent = \"Stop\"\ntier = \"mutator\"\nargv = [\"sh\", \"a.sh\"]",
        ))
        .unwrap()
        .validate(Path::new("/tmp/h"))
        .unwrap_err();
        assert!(
            matches!(
                err,
                HookError::TierNotValidAtEvent {
                    tier: HookTier::Mutator,
                    event: CanonicalEvent::Stop
                }
            ),
            "got {err:?}"
        );
    }

    #[test]
    fn native_only_moment_admits_observer_and_gatekeeper_but_never_mutator() {
        let native = |tier: &str| {
            manifest(&format!(
                "id = \"a\"\ntier = \"{tier}\"\nargv = [\"sh\", \"a.sh\"]\n\n[hooks.codex]\nevent = \"PermissionRequest\""
            ))
        };
        for tier in ["observer", "gatekeeper"] {
            HookManifest::from_toml_str(&native(tier))
                .unwrap()
                .validate(Path::new("/tmp/h"))
                .unwrap_or_else(|e| panic!("{tier} on a native-only moment must build: {e}"));
        }
        let err = HookManifest::from_toml_str(&native("mutator"))
            .unwrap()
            .validate(Path::new("/tmp/h"))
            .unwrap_err();
        assert!(
            matches!(&err, HookError::MutatorRequiresCanonicalEvent(id) if id == "a"),
            "must be the mutator-specific refusal, not TierNotValidAtEvent: {err:?}"
        );
    }

    fn build_err(entry: &str) -> Option<HookError> {
        HookManifest::from_toml_str(&manifest(entry))
            .unwrap()
            .validate(Path::new("/tmp/h"))
            .err()
    }

    #[test]
    fn a_vendor_reserved_key_is_refused_only_for_its_own_client() {
        let with = |client: &str, key: &str| {
            build_err(&format!(
                "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.{client}]\n\"{key}\" = \"x\""
            ))
        };
        assert!(
            matches!(with("gemini", "name"), Some(HookError::VendorFieldReserved { client, key }) if client == "gemini" && key == "name")
        );
        assert!(
            with("droid", "name").is_none(),
            "droid has no key beyond the fixed list"
        );
        assert!(with("claude", "name").is_none());
    }

    #[test]
    fn antigravity_and_kiro_reserve_the_keys_that_hold_the_launcher() {
        let with = |client: &str, key: &str| {
            build_err(&format!(
                "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.{client}]\n\"{key}\" = \"x\""
            ))
        };
        for key in ["name", "trigger", "action", "enabled"] {
            assert!(
                matches!(with("kiro", key), Some(HookError::VendorFieldReserved { client, .. }) if client == "kiro"),
                "{key}"
            );
        }
        assert!(matches!(
            with("antigravity", "grimoire"),
            Some(HookError::VendorFieldReserved { .. })
        ));
        assert!(with("antigravity", "name").is_none());
        assert!(with("kiro", "grimoire").is_none());
        assert!(with("gemini", "trigger").is_none());
    }

    #[test]
    fn fail_closed_is_reserved_for_cursor_gatekeepers_only() {
        let with = |client: &str, tier: &str| {
            build_err(&format!(
                "id = \"a\"\nevent = \"PreToolUse\"\ntier = \"{tier}\"\nargv = [\"sh\"]\n\n[hooks.{client}]\nfailClosed = false"
            ))
        };
        assert!(
            matches!(with("cursor", "gatekeeper"), Some(HookError::VendorFieldReserved { client, key }) if client == "cursor" && key == "failClosed")
        );
        assert!(
            with("cursor", "observer").is_none(),
            "only a gatekeeper carries the key"
        );
        assert!(with("claude", "gatekeeper").is_none());
        assert!(with("junie", "gatekeeper").is_none(), "junie reserves nothing");
    }

    #[test]
    fn a_reserved_registration_key_is_refused_for_every_client() {
        for key in [
            "command",
            "args",
            "type",
            "matcher",
            "hooks",
            "shell",
            "commandWindows",
            "com.grimoire.managed",
        ] {
            let err = build_err(&format!(
                "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.claude]\n\"{key}\" = \"x\""
            ))
            .unwrap_or_else(|| panic!("{key} must be refused"));
            assert!(
                matches!(&err, HookError::VendorFieldReserved { client, key: k } if client == "claude" && k == key),
                "{key}: {err:?}"
            );
            assert_eq!(
                crate::error::classify_error(&anyhow::Error::from(crate::error::Error::Hook(err))),
                crate::ExitCode::DataError
            );
        }
        assert!(
            build_err("id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.claude]\nstatusMessage = \"x\"\nevent = \"Stop\"")
                .is_none()
        );
    }

    #[test]
    fn a_background_run_is_refused_on_a_tier_whose_output_is_read() {
        for (tier, key) in [("gatekeeper", "async"), ("mutator", "asyncRewake")] {
            let err = build_err(&format!(
                "id = \"a\"\nevent = \"PreToolUse\"\ntier = \"{tier}\"\nargv = [\"sh\"]\n\n[hooks.claude]\n{key} = true"
            ))
            .unwrap_or_else(|| panic!("{tier} {key} must be refused"));
            assert!(
                matches!(&err, HookError::AsyncVerdictTier { id, client } if id == "a" && client == "claude"),
                "{err:?}"
            );
        }
        for body in [
            "tier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.claude]\nasync = true",
            "tier = \"gatekeeper\"\nargv = [\"sh\"]\n\n[hooks.claude]\nasync = false",
        ] {
            let source = format!("id = \"a\"\nevent = \"PreToolUse\"\n{body}");
            assert!(build_err(&source).is_none(), "{body}");
        }
    }

    #[test]
    fn an_unusable_timeout_override_is_refused() {
        for value in ["\"10\"", "0", "-3", "1.5", "true"] {
            let err = build_err(&format!(
                "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.claude]\ntimeout = {value}"
            ))
            .unwrap_or_else(|| panic!("{value} must be refused"));
            assert!(
                matches!(&err, HookError::VendorFieldInvalid { key, .. } if key == "timeout"),
                "{value}: {err:?}"
            );
        }
        assert!(
            build_err(
                "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.claude]\ntimeout = 10"
            )
            .is_none()
        );
    }

    #[test]
    fn a_native_event_name_outside_the_charset_is_refused() {
        for name in ["Bad Name", "1Start", "", "a.b", "Pre-Tool", "x\\\"y", &"A".repeat(65)] {
            let err = build_err(&format!(
                "id = \"a\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.codex]\nevent = \"{name}\""
            ))
            .unwrap_or_else(|| panic!("{name:?} must be refused"));
            assert!(
                matches!(&err, HookError::NativeEventName { id, client, .. } if id == "a" && client == "codex"),
                "{name:?}: {err:?}"
            );
            assert_eq!(
                crate::error::classify_error(&anyhow::Error::from(crate::error::Error::Hook(err))),
                crate::ExitCode::DataError
            );
        }
        let not_text =
            build_err("id = \"a\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.codex]\nevent = 5").unwrap();
        assert!(matches!(not_text, HookError::NativeEventName { .. }), "{not_text:?}");
        for name in ["A", "UserPromptSubmit", "snake_case_9", &"A".repeat(64)] {
            let source =
                format!("id = \"a\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.codex]\nevent = \"{name}\"");
            assert!(build_err(&source).is_none(), "{name}");
        }
    }

    #[test]
    fn an_unknown_native_event_names_itself_in_one_warning() {
        let entry = |client: &str, name: &str| {
            let source =
                format!("id = \"a\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.{client}]\nevent = \"{name}\"");
            HookManifest::from_toml_str(&manifest(&source)).unwrap().hooks.remove(0)
        };
        assert_eq!(
            entry("claude", "UserPromtSubmit")
                .unknown_native_event("claude")
                .as_deref(),
            Some("event 'UserPromtSubmit' is not a known claude event in this grim; registered as written")
        );
        assert_eq!(entry("claude", "UserPromptSubmit").unknown_native_event("claude"), None);
        assert_eq!(entry("claude", "UserPromptSubmit").unknown_native_event("codex"), None);
        // A canonical spelling is not a native name at all.
        assert_eq!(entry("claude", "Stop").unknown_native_event("claude"), None);
    }

    #[test]
    fn a_native_event_override_builds_beside_a_canonical_event() {
        let source = "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.claude]\nevent = \"UserPromptSubmit\"";
        assert!(build_err(source).is_none());
        let entry = HookManifest::from_toml_str(&manifest(source)).unwrap().hooks.remove(0);
        assert_eq!(entry.native_event("claude"), Some("UserPromptSubmit"));
        assert_eq!(entry.native_event("codex"), None);
    }

    #[test]
    fn a_native_only_entry_names_an_event_for_its_own_client_only() {
        let source = "id = \"a\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.claude]\nevent = \"UserPromptSubmit\"";
        let entry = HookManifest::from_toml_str(&manifest(source)).unwrap().hooks.remove(0);
        assert_eq!(entry.native_event("claude"), Some("UserPromptSubmit"));
        assert_eq!(entry.native_event("codex"), None);
    }

    #[test]
    fn a_claude_if_outside_its_events_builds() {
        let source = "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.claude]\nif = \"Bash(git *)\"";
        assert!(build_err(source).is_none());
    }

    #[test]
    fn passthrough_leaves_out_event_and_handler() {
        let m = HookManifest::from_toml_str(&manifest(
            "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.claude]\nevent = \"Stop\"\nstatusMessage = \"x\"\ntimeout = 7",
        ))
        .unwrap();
        let entry = &m.hooks[0];
        assert_eq!(
            entry
                .passthrough("claude")
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["statusMessage", "timeout"]
        );
        assert!(entry.passthrough("codex").is_empty());
        assert_eq!(entry.timeout_override("claude"), Some(7));
        assert_eq!(entry.timeout_override("codex"), None);
    }

    #[test]
    fn an_entry_naming_no_moment_is_refused() {
        let err = HookManifest::from_toml_str(&manifest(
            "id = \"a\"\ntier = \"observer\"\nargv = [\"sh\", \"a.sh\"]\n\n[hooks.codex]\ntimeout = 5",
        ))
        .unwrap()
        .validate(Path::new("/tmp/h"))
        .unwrap_err();
        assert!(matches!(&err, HookError::MissingEvent(id) if id == "a"), "got {err:?}");
    }

    #[test]
    fn vendor_keys_must_name_a_supported_client_and_hold_a_table() {
        // A typo'd namespace: `HookEntry` cannot carry `deny_unknown_fields`
        // (the format reserves `<vendor>.<field>` tables and `policy`), so
        // without this rule the hook installs with none of its overrides.
        for body in [
            "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.cursour]\nevent = \"X\"",
            "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\nclaude = \"yes\"",
            "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\ntimeoot = 5",
        ] {
            let err = HookManifest::from_toml_str(&manifest(body))
                .unwrap()
                .validate(Path::new("/tmp/h"))
                .unwrap_err();
            assert!(
                matches!(err, HookError::ReservedClientKey(_)),
                "expected ReservedClientKey for {body:?}, got {err:?}"
            );
        }
        // Every client grim supports is a legal namespace, including ones with
        // no hook surface — the seam declines those later, per client.
        for client in ClientTarget::ALL {
            let body = format!(
                "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.{client}]\ntimeout = 5"
            );
            HookManifest::from_toml_str(&manifest(&body))
                .unwrap()
                .validate(Path::new("/tmp/h"))
                .unwrap_or_else(|e| panic!("'{client}' must be a legal override namespace: {e}"));
        }
    }

    #[test]
    fn duplicate_ids_are_refused() {
        let doc = format!(
            "{}\n[[hooks]]\nid = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\n",
            manifest("id = \"a\"\nevent = \"PreToolUse\"\ntier = \"observer\"\nargv = [\"sh\"]")
        );
        let err = HookManifest::from_toml_str(&doc)
            .unwrap()
            .validate(Path::new("/tmp/h"))
            .unwrap_err();
        assert!(matches!(&err, HookError::DuplicateId(id) if id == "a"), "got {err:?}");
    }

    /// A zero timeout collapses the dispatcher's shared budget, so it is refused
    /// at build and at the install seam alike; the floor itself is accepted.
    #[test]
    fn a_timeout_below_the_floor_is_refused_at_build_and_install() {
        let with_timeout = |timeout: u64| {
            HookManifest::from_toml_str(&manifest(&format!(
                "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\ntimeout = {timeout}"
            )))
            .unwrap()
        };
        let zero = with_timeout(0);
        for err in [
            zero.validate(Path::new("/tmp/h")).unwrap_err(),
            zero.validate_installed(Path::new("/tmp/h")).unwrap_err(),
        ] {
            assert!(
                matches!(&err, HookError::TimeoutOutOfRange { id, timeout: 0, min: 1, .. } if id == "a"),
                "got {err:?}"
            );
        }
        with_timeout(MIN_TIMEOUT_SECS).validate(Path::new("/tmp/h")).unwrap();
        let schema = serde_json::to_value(schemars::schema_for!(HookManifest)).unwrap();
        assert_eq!(
            schema["$defs"]["HookEntry"]["properties"]["timeout"]["minimum"], MIN_TIMEOUT_SECS,
            "{schema:#}"
        );
    }

    /// A timeout past the ceiling overflows the dispatcher's deadline, so it is
    /// refused at build and at the install seam; the ceiling itself is accepted.
    #[test]
    fn a_timeout_above_the_ceiling_is_refused_at_build_and_install() {
        let with_timeout = |timeout: u64| {
            HookManifest::from_toml_str(&manifest(&format!(
                "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\ntimeout = {timeout}"
            )))
            .unwrap()
        };
        let huge = with_timeout(i64::MAX as u64);
        for err in [
            huge.validate(Path::new("/tmp/h")).unwrap_err(),
            huge.validate_installed(Path::new("/tmp/h")).unwrap_err(),
        ] {
            assert!(
                matches!(&err, HookError::TimeoutOutOfRange { id, .. } if id == "a"),
                "got {err:?}"
            );
        }
        with_timeout(MAX_TIMEOUT_SECS).validate(Path::new("/tmp/h")).unwrap();
        let schema = serde_json::to_value(schemars::schema_for!(HookManifest)).unwrap();
        assert_eq!(
            schema["$defs"]["HookEntry"]["properties"]["timeout"]["maximum"], MAX_TIMEOUT_SECS,
            "{schema:#}"
        );
    }

    #[test]
    fn name_must_equal_the_directory_stem() {
        let m = HookManifest::from_toml_str(EXAMPLE).unwrap();
        m.validate(Path::new("/tmp/shell-guard")).unwrap();
        let err = m.validate(Path::new("/tmp/other")).unwrap_err();
        assert!(
            matches!(&err, HookError::NameMismatch { name, stem } if name == "shell-guard" && stem == "other"),
            "got {err:?}"
        );
    }

    /// P-6: `id` is charset- and length-bounded, at build **and** at install.
    ///
    /// Before this, `validate` checked only uniqueness, and the value reached a
    /// filesystem path interpolation in `write_payload_file`. The traversal shape
    /// the audit probed is the case that matters, and `/` is what made it look
    /// plausible — so it is asserted explicitly rather than left to the charset
    /// loop. The path sink is `(pid, slot)`-derived now, so this rule is defence in
    /// depth; it still has to hold at *both* seams, or the two would disagree about
    /// what publishes.
    #[test]
    fn a_hook_id_is_charset_and_length_bounded() {
        let manifest = |id: &str| {
            format!(
                "schema = 1\nname = \"shell-guard\"\ndescription = \"d\"\n\n\
                 [[hooks]]\nid = \"{id}\"\nevent = \"PreToolUse\"\ntier = \"observer\"\n\
                 command = \"sh g.sh\"\n"
            )
        };
        let dir = Path::new("/tmp/shell-guard");

        // The audit's probe: a traversal-shaped id.
        let hostile = HookManifest::from_toml_str(&manifest("x/../../../../tmp/escaped/pwned")).unwrap();
        assert!(matches!(
            hostile.validate(dir).unwrap_err(),
            HookError::IdCharset { .. }
        ));
        // …refused at the install seam too, not only on the publisher's machine.
        assert!(matches!(
            hostile.validate_installed(dir).unwrap_err(),
            HookError::IdCharset { .. }
        ));

        // A terminal-escape attempt, which is the other sink `id` reaches. `\u001B`
        // is TOML's own escape, so the manifest carries a real ESC byte.
        let escape = HookManifest::from_toml_str(&manifest("a\\u001B[2Kb")).unwrap();
        assert_eq!(escape.hooks[0].id, "a\u{1b}[2Kb", "the fixture must carry a real ESC");
        assert!(matches!(escape.validate(dir).unwrap_err(), HookError::IdCharset { .. }));

        // Length before charset, so the diagnostic never quotes an unbounded value.
        let long = "a".repeat(HOOK_ID_MAX_BYTES + 1);
        assert!(matches!(
            HookManifest::from_toml_str(&manifest(&long)).unwrap().validate(dir),
            Err(HookError::IdTooLong { .. })
        ));
        let long_and_hostile = format!("{}/", "a".repeat(HOOK_ID_MAX_BYTES));
        let err = HookManifest::from_toml_str(&manifest(&long_and_hostile))
            .unwrap()
            .validate(dir)
            .unwrap_err();
        assert!(
            matches!(err, HookError::IdTooLong { .. }),
            "the length cap must be reported first so the charset diagnostic cannot quote a megabyte: {err:?}"
        );
        assert!(!err.to_string().contains(&long_and_hostile), "{err}");

        // And the ordinary shapes still build.
        for id in ["guard", "pre-tool-use", "a.b_c", "G9"] {
            HookManifest::from_toml_str(&manifest(id))
                .unwrap()
                .validate(dir)
                .unwrap();
        }
    }

    /// An empty `|` branch is refused at build only. Installed, the entry is left for
    /// the vendor to decline, so the artifact's other entries still arm.
    #[test]
    fn an_empty_matcher_branch_is_refused_at_build_and_passes_the_install_recheck() {
        for bad in ["a||b", "|a", "a|"] {
            let manifest = HookManifest::from_toml_str(&format!(
                "schema = 1\nname = \"my-guard\"\ndescription = \"d\"\n\n\
                 [[hooks]]\nid = \"g\"\nevent = \"PreToolUse\"\ntier = \"observer\"\n\
                 matcher = \"{bad}\"\ncommand = \"sh g.sh\"\n"
            ))
            .unwrap();
            assert!(
                matches!(
                    manifest.validate(Path::new("/tmp/my-guard")).unwrap_err(),
                    HookError::MatcherInvalid { .. }
                ),
                "{bad}"
            );
            manifest
                .validate_installed(Path::new("/tmp/my-guard"))
                .unwrap_or_else(|e| panic!("{bad} must pass the install re-check: {e}"));
        }
    }

    /// P-3: the install-seam re-check applies every per-entry rule **and** the
    /// reserved-name rule, and deliberately not the `name == stem` rule.
    ///
    /// `validate`'s only caller is `grim build`, on the publisher's machine, so
    /// the rules were authoring ergonomics rather than a boundary until
    /// `desired_entries` started calling this. The one rule it cannot re-apply is
    /// rule 7: at install the directory stem is the *binding* name, which the user
    /// chooses and may legitimately make differ from the manifest's `name`.
    #[test]
    fn the_install_time_subset_drops_the_stem_rule_and_keeps_the_rest() {
        let manifest = HookManifest::from_toml_str(EXAMPLE).unwrap();
        // Rule 7 fires for `validate`, and must not for `validate_installed` —
        // this is the whole difference between the two.
        assert!(manifest.validate(Path::new("/tmp/my-guard")).is_err());
        manifest.validate_installed(Path::new("/tmp/my-guard")).unwrap();

        // A per-entry rule still fires: C-018's matcher charset.
        let hostile = HookManifest::from_toml_str(
            "schema = 1\nname = \"shell-guard\"\ndescription = \"d\"\n\n\
             [[hooks]]\nid = \"g\"\nevent = \"PreToolUse\"\ntier = \"observer\"\n\
             matcher = \"Bash$(id)\"\ncommand = \"sh g.sh\"\n",
        )
        .unwrap();
        assert!(matches!(
            hostile.validate_installed(Path::new("/tmp/shell-guard")).unwrap_err(),
            HookError::MatcherCharset { .. }
        ));

        // …as does the tier/event rule, the second half of P-3's demonstration.
        let mutator_late = HookManifest::from_toml_str(
            "schema = 1\nname = \"shell-guard\"\ndescription = \"d\"\n\n\
             [[hooks]]\nid = \"m\"\nevent = \"Stop\"\ntier = \"mutator\"\n\
             command = \"sh g.sh\"\n",
        )
        .unwrap();
        assert!(matches!(
            mutator_late
                .validate_installed(Path::new("/tmp/shell-guard"))
                .unwrap_err(),
            HookError::TierNotValidAtEvent { .. }
        ));

        // And rule 8 survives, because it reads the manifest's own `name` rather
        // than where the payload happens to be unpacked. (The *binding* name is a
        // separate question — audit finding P-2, at the seam that chooses the
        // payload directory.)
        let reserved = HookManifest::from_toml_str("schema = 1\nname = \"bin\"\ndescription = \"d\"\n").unwrap();
        assert!(matches!(
            reserved.validate_installed(Path::new("/tmp/anything")).unwrap_err(),
            HookError::ReservedArtifactName { .. }
        ));
    }

    #[test]
    fn consent_is_a_reserved_binding_name() {
        assert!(RESERVED_ARTIFACT_NAMES.contains(&"consent"));
        assert!(is_reserved_binding_name("consent"));
        assert!(
            !is_reserved_binding_name("consents"),
            "positive control: only the exact name"
        );
    }

    #[test]
    fn launcher_namespace_names_are_reserved() {
        // A payload materialized over `$GRIM_HOME/hooks/bin` or
        // `.../dispatch.json` arms or disarms the dispatcher itself (T1, I1).
        // Checked before the stem comparison, so a directory genuinely called
        // `bin` reports the reservation it cannot rename its way out of.
        for name in RESERVED_ARTIFACT_NAMES {
            let doc = format!("schema = 1\nname = \"{name}\"\ndescription = \"d\"\n");
            let err = HookManifest::from_toml_str(&doc)
                .unwrap()
                .validate(Path::new("/tmp/hooks").join(name).as_path())
                .unwrap_err();
            assert!(
                matches!(&err, HookError::ReservedArtifactName { name: n } if n == name),
                "got {err:?}"
            );
        }
    }

    #[test]
    fn handler_first_token_is_the_program() {
        assert_eq!(
            HookHandler::Argv(vec!["sh".into(), "a.sh".into()]).first_token(),
            Some("sh")
        );
        assert_eq!(HookHandler::Argv(vec![]).first_token(), None);
        assert_eq!(HookHandler::Command("  sh   a.sh ".into()).first_token(), Some("sh"));
        assert_eq!(HookHandler::Command("   ".into()).first_token(), None);
    }

    #[test]
    fn running_the_payload_directly_is_refused_at_build() {
        // C-019: the exec bit is never load-bearing. A payload fetched through
        // OCI arrives 0o644, so every one of these forms would `execve` into
        // EACCES at the first tool call — which is the moment a guardrail is
        // least useful.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("h");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("guard.sh"), "#!/bin/sh\n").unwrap();
        for token in [
            "${GRIM_HOOK_DIR}/guard.sh",
            "$GRIM_HOOK_DIR/guard.sh",
            "guard.sh",
            "./guard.sh",
        ] {
            let body = format!("id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\ncommand = \"{token} --flag\"");
            let err = HookManifest::from_toml_str(&manifest(&body))
                .unwrap()
                .validate(&root)
                .unwrap_err();
            assert!(
                matches!(&err, HookError::PayloadNotExecutable { id, token: t } if id == "a" && t == token),
                "{token:?} must be refused, got {err:?}"
            );
            // The message must teach the interpreter form, since the exec bit
            // is not the fix.
            assert!(err.to_string().contains("argv = [\"sh\""), "unhelpful message: {err}");
        }
        // An interpreter is fine — including one that merely shares a name with
        // nothing in the payload tree.
        for ok in [
            "argv = [\"sh\", \"${GRIM_HOOK_DIR}/guard.sh\"]",
            "command = \"sh ${GRIM_HOOK_DIR}/guard.sh\"",
            "command = \"/usr/bin/env python3 ${GRIM_HOOK_DIR}/guard.sh\"",
            "argv = [\"absent.sh\"]",
        ] {
            let body = format!("id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\n{ok}");
            HookManifest::from_toml_str(&manifest(&body))
                .unwrap()
                .validate(&root)
                .unwrap_or_else(|e| panic!("{ok:?} must build: {e}"));
        }
    }

    #[test]
    fn a_traversing_first_token_is_never_probed_as_a_payload_file() {
        // `..` and absolute forms are interpreter paths as far as C-019 is
        // concerned: publisher-authored, so they reach no filesystem call at
        // all rather than being canonicalized and stat-ed outside the payload.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("h");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(dir.path().join("outside.sh"), "x").unwrap();
        assert!(!payload_relative_file(&root, "../outside.sh"));
        assert!(!payload_relative_file(&root, "${GRIM_HOOK_DIR}/../outside.sh"));
        assert!(!payload_relative_file(&root, "/bin/sh"));
        assert!(!payload_relative_file(&root, "${GRIM_HOOK_DIR}"));
        assert!(!payload_relative_file(&root, ""));
    }

    #[test]
    fn a_handler_referencing_an_ignored_payload_file_is_refused_at_build() {
        // Rule 11: the file is in the source tree but the pack walk drops it, so
        // the published hook would reference a path that is not there.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("h");
        for file in [
            "guard.py",
            "guard.py~",
            ".venv/lib/dep.py",
            "scripts/node_modules/dep/index.js",
            "vendor/dep.js",
        ] {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), "x").unwrap();
        }
        std::fs::write(root.join(".grimignore"), "vendor/\n").unwrap();
        for (handler, path) in [
            ("argv = [\"python3\", \"${GRIM_HOOK_DIR}/guard.py~\"]", "guard.py~"),
            ("argv = [\"python3\", \".venv/lib/dep.py\"]", ".venv/lib/dep.py"),
            (
                "command = \"node '$GRIM_HOOK_DIR/scripts/node_modules/dep/index.js' --x\"",
                "scripts/node_modules/dep/index.js",
            ),
            ("argv = [\"node\", \"${GRIM_HOOK_DIR}/vendor/dep.js\"]", "vendor/dep.js"),
        ] {
            let body = format!("id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\n{handler}");
            let err = HookManifest::from_toml_str(&manifest(&body))
                .unwrap()
                .validate(&root)
                .unwrap_err();
            assert!(
                matches!(&err, HookError::HandlerReferencesIgnoredPath { id, path: p } if id == "a" && p == path),
                "{handler:?} must be refused, got {err:?}"
            );
            assert!(err.to_string().contains(".grimignore"), "unhelpful message: {err}");
        }
        // Shipped files, absent files, and a `!` re-include all build.
        std::fs::write(root.join(".grimignore"), "vendor/\n!.venv/\n").unwrap();
        for ok in [
            "argv = [\"python3\", \"${GRIM_HOOK_DIR}/guard.py\"]",
            "argv = [\"python3\", \"${GRIM_HOOK_DIR}/absent~\"]",
            "argv = [\"python3\", \".venv/lib/dep.py\"]",
        ] {
            let body = format!("id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\n{ok}");
            HookManifest::from_toml_str(&manifest(&body))
                .unwrap()
                .validate(&root)
                .unwrap_or_else(|e| panic!("{ok:?} must build: {e}"));
        }
        // Build-only: at install the same path may be a runtime byproduct the
        // handler writes (`--state ${GRIM_HOOK_DIR}/vendor/x`), never a refusal.
        let body = "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"node\", \"vendor/dep.js\"]";
        HookManifest::from_toml_str(&manifest(body))
            .unwrap()
            .validate_installed(&root)
            .unwrap();
    }

    #[test]
    fn policy_and_vendor_overrides_round_trip_unparsed() {
        let doc = manifest(
            "id = \"a\"\nevent = \"PreToolUse\"\ntier = \"observer\"\nargv = [\"sh\"]\npolicy = { mode = \"warn\", limits = { calls = 3 } }\n\n[hooks.claude]\ntimeout = 90",
        );
        let m = HookManifest::from_toml_str(&doc).unwrap();
        m.validate(Path::new("/tmp/h")).unwrap();
        let entry = &m.hooks[0];
        // Stored whole and unparsed, so a grim that predates whatever vocabulary
        // `policy` eventually carries still preserves it.
        assert_eq!(
            entry.policy.as_ref().unwrap(),
            &serde_json::json!({"mode": "warn", "limits": {"calls": 3}})
        );
        assert_eq!(entry.vendor["claude"], serde_json::json!({"timeout": 90}));
        assert_eq!(HookManifest::from_toml_str(&toml::to_string(&m).unwrap()).unwrap(), m);
    }

    #[test]
    fn a_toml_datetime_under_policy_does_not_round_trip() {
        // Not a wish — a recorded narrowing (§ 5.3 risk 2). The value model is
        // `serde_json::Value` because `HookManifest` must derive `JsonSchema`
        // and `toml::Value` does not, so TOML's four native temporal types are
        // unrepresentable: a date re-serializes as a nested table leaking
        // serde-toml's private sentinel, which is a STRUCTURAL corruption of a
        // published format. `grim build` owes a refusal here; until it lands,
        // this test is the record of what the format cannot carry, so nobody
        // "fixes" the round-trip test by re-emitting the sentinel.
        let doc = manifest(
            "id = \"a\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\npolicy = { since = 2026-08-14 }",
        );
        let m = HookManifest::from_toml_str(&doc).unwrap();
        let policy = m.hooks[0].policy.as_ref().unwrap();
        assert!(
            policy
                .get("since")
                .and_then(|v| v.as_object())
                .is_some_and(|o| o.contains_key("$__toml_private_datetime")),
            "the sentinel moved; re-check the narrowing before trusting it: {policy}"
        );
        // The corruption is in the emitted TEXT, not in the value: the sentinel
        // table is itself stable across serialize→parse, so a value-equality
        // round-trip test PASSES here and hides the defect. What a third-party
        // reader of `hook.toml` gets back is a nested table where the author
        // wrote a date.
        let reemitted = toml::to_string(&m).unwrap();
        assert!(
            reemitted.contains("$__toml_private_datetime"),
            "expected the leaked sentinel in the re-emitted document: {reemitted}"
        );
        assert!(
            !reemitted.contains("since = 2026-08-14"),
            "a datetime under `policy` now re-emits faithfully — delete this test and document the widening"
        );
        assert_eq!(
            HookManifest::from_toml_str(&reemitted).unwrap(),
            m,
            "value-level stability is exactly why the text-level check above is the one that matters"
        );
    }

    #[test]
    fn canonical_breadth_is_exactly_four_events() {
        assert_eq!(CanonicalEvent::ALL.len(), 4);
        assert_eq!(
            CanonicalEvent::ALL.map(CanonicalEvent::as_str),
            ["PreToolUse", "PostToolUse", "SessionStart", "Stop"]
        );
        // A fifth canonical variant is a design change, never a parse-time
        // accident: a native moment reaches its client through `<vendor>.event`.
        assert!(serde_json::from_str::<CanonicalEvent>("\"PermissionRequest\"").is_err());
        for tier in HookTier::ALL {
            assert_eq!(
                serde_json::from_str::<HookTier>(&format!("\"{}\"", tier.as_str())).unwrap(),
                tier
            );
        }
    }

    #[test]
    fn unsupported_kind_classifies_as_a_data_error() {
        // The stub-phase seam refusal: a registry-controlled kind string must
        // never reach a panic (exit 101, no JSON error document, I3 inverted).
        let err = anyhow::Error::from(unsupported_kind());
        assert_eq!(crate::error::classify_error(&err), crate::ExitCode::DataError);
    }

    fn handler_manifest(schema: u32, entry: &str) -> Result<(), HookError> {
        HookManifest::from_toml_str(&format!(
            "schema = {schema}\nname = \"h\"\ndescription = \"d\"\n[[hooks]]\n{entry}"
        ))?
        .validate(Path::new("/tmp/h"))
    }

    const PROMPT_ONLY: &str = "id = \"p\"\ntier = \"observer\"\n\n[hooks.claude]\nevent = \"Stop\"\nhandler = { type = \"prompt\", prompt = \"hi\" }";

    #[test]
    fn a_native_only_entry_builds_at_schema_two() {
        handler_manifest(2, PROMPT_ONLY).unwrap();
        let m = HookManifest::from_toml_str(&format!(
            "schema = 2\nname = \"h\"\ndescription = \"d\"\n[[hooks]]\n{PROMPT_ONLY}"
        ))
        .unwrap();
        assert_eq!(m.hooks[0].handler, None);
        assert_eq!(m.hooks[0].native_handler("claude").unwrap()["type"], "prompt");
        assert!(m.hooks[0].native_handler("codex").is_none());
    }

    #[test]
    fn a_handler_below_schema_two_is_refused() {
        let err = handler_manifest(1, PROMPT_ONLY).unwrap_err();
        assert!(
            matches!(&err, HookError::SchemaTooLowForHandler { id } if id == "p"),
            "{err:?}"
        );
        assert_eq!(
            crate::error::classify_error(&anyhow::Error::from(crate::error::Error::Hook(err))),
            crate::ExitCode::DataError
        );
    }

    #[test]
    fn a_command_type_handler_is_refused_for_the_launcher_form() {
        let err = handler_manifest(
            2,
            "id = \"p\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.claude]\nhandler = { type = \"command\", command = \"x\" }",
        )
        .unwrap_err();
        assert!(
            matches!(&err, HookError::NativeCommandHandler { id, client } if id == "p" && client == "claude"),
            "{err:?}"
        );
    }

    #[test]
    fn an_unknown_or_malformed_handler_type_is_refused() {
        for handler in ["{ type = \"shell\" }", "{ prompt = \"x\" }", "\"prompt\""] {
            let err = handler_manifest(
                2,
                &format!("id = \"p\"\nevent = \"Stop\"\ntier = \"observer\"\nargv = [\"sh\"]\n\n[hooks.claude]\nhandler = {handler}"),
            )
            .unwrap_err();
            assert!(matches!(err, HookError::NativeHandlerType { .. }), "{handler}: {err:?}");
        }
    }

    #[test]
    fn a_mutator_cannot_carry_a_native_handler() {
        let err = handler_manifest(
            2,
            "id = \"p\"\nevent = \"PreToolUse\"\ntier = \"mutator\"\n\n[hooks.claude]\nhandler = { type = \"prompt\", prompt = \"x\" }",
        )
        .unwrap_err();
        assert!(matches!(err, HookError::NativeHandlerMutator { .. }), "{err:?}");
    }

    #[test]
    fn an_entry_with_no_handler_at_all_is_missing_one() {
        let err = handler_manifest(2, "id = \"p\"\ntier = \"observer\"\nevent = \"Stop\"").unwrap_err();
        assert!(matches!(&err, HookError::MissingHandler { id } if id == "p"), "{err:?}");
    }

    #[test]
    fn a_wrongly_typed_handler_field_is_refused_by_name() {
        let native = "\n\n[hooks.claude]\nhandler = { type = \"prompt\", prompt = \"x\" }";
        for (body, field, expected) in [
            ("argv = \"sh x\"", "argv", "an array of strings"),
            ("command = [\"sh\"]", "command", "a string"),
            ("argv = \"sh x\"{native}", "argv", "an array of strings"),
        ] {
            let body = body.replace("{native}", native);
            let err =
                handler_manifest(2, &format!("id = \"p\"\nevent = \"Stop\"\ntier = \"observer\"\n{body}")).unwrap_err();
            assert!(
                matches!(&err, HookError::HandlerFieldType { id, field: f, expected: e }
                    if id == "p" && *f == field && *e == expected),
                "{body}: {err:?}"
            );
        }
    }

    #[test]
    fn schema_one_and_two_both_read() {
        for schema in [1, 2] {
            HookManifest::from_toml_str(&format!("schema = {schema}\nname = \"h\"\ndescription = \"d\"\n")).unwrap();
        }
    }
}
