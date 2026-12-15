// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Persisted install state: what is installed, pinned to what, hashed to
//! what, and where.
//!
//! ## V2 on-disk layout (current)
//!
//! * **Global scope** — `$GRIM_HOME/state/global.json`. The location is
//!   unchanged from V1; records now carry anchor-relativized paths.
//! * **Project scope** — `<workspace>/.grimoire/state.json`. The directory
//!   (`<workspace>/.grimoire/`) is the collision key so two workspaces
//!   sharing one `$GRIM_HOME` can never collide (the old V1 key was
//!   `sha256(canonicalize(config_path))`, which is identical across
//!   machines for a shared `/workspace`).
//!
//! The `$GRIM_HOME/state/projects/<sha256>.json` path lives on **only** as
//! the migration-discovery helper [`InstallState::legacy_project_path`].
//! No new code ever writes to that path.
//!
//! ## Format
//!
//! The file is version-enveloped via `serde_repr` (an unknown version is
//! rejected, never silently reset) and written through the shared
//! atomic-write primitive.
//!
//! The in-memory map is keyed by `(ArtifactKind, name)`. JSON object keys
//! cannot be a tuple, so on disk the records are a list sorted by
//! `(kind, name)` for byte-stability; the list is folded back into the map
//! on load.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::str::FromStr as _;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_repr::{Deserialize_repr, Serialize_repr};
use sha2::Digest as _;

use crate::config::scope::ConfigScope;
use crate::install::client_target::ClientTarget;
use crate::install::content_hash::footprint_hash_for_record;
use crate::install::hook_dispatch::{HOOKS_DIR, PAYLOAD_DIR, RootScope, payload_relative};
use crate::install::hook_registrar::validate_grim_home;
use crate::install::installer::client_supports_kind;
use crate::install::json_splice;
use crate::install::path_anchor::{AnchorError, AnchorRoots, AnchoredPath, Containment, PathAnchor, candidate_anchors};
use crate::install::settings_store;
use crate::install::vendor::{MergeClass, SettingsField};
use crate::lock::advisory_lock::AdvisoryFileLock;
use crate::lock::lock_error::LockErrorKind;
use crate::lock::locked_source::LockedSource;
use crate::oci::mcp::McpDescriptor;
use crate::oci::{ArtifactKind, Digest, NodeKey, PinnedIdentifier};
use crate::store::atomic_write::atomic_write;

/// How long [`InstallState::persist`] polls a held state-file lock before it writes unlocked.
const PERSIST_LOCK_WAIT: Duration = Duration::from_secs(2);

/// The pause between two tries of a held state-file lock.
const LOCK_POLL: Duration = Duration::from_millis(20);

/// A record a caller proved in memory, for [`InstallState::commit_proven`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProvenRecord {
    /// The record the proof read, or `None` when it proved a new one.
    pub prior: Option<InstallRecord>,
    /// The record to write: the evidence pin, and each matched output's hash.
    pub record: InstallRecord,
}

/// What [`InstallState::commit_proven`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommitOutcome {
    /// This many records were written; zero leaves the state file untouched.
    Written(usize),
    /// Nothing was written, for this cause.
    Skipped(SkipCause),
}

/// Why a commit wrote nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkipCause {
    /// Another process holds the state-file lock.
    Contended,
    /// Locking, reading or writing failed.
    Io,
    /// The state directory cannot be written.
    ReadOnly,
    /// `.grimoire` or the state file is a link, or resolves outside the workspace.
    LinkedOrOutside,
}

/// On-disk install-state envelope version.
///
/// Closed internal on-disk discriminant — not `#[non_exhaustive]`, per the
/// project convention. An unknown discriminant fails deserialization at
/// the `serde_repr` layer with no silent fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum InstallStateVersion {
    /// Version 1 of the on-disk format (absolute paths, denormalized
    /// top-level `target`/`content_hash`).
    V1 = 1,
    /// Version 2: anchor-relativized, portable outputs; the denormalized
    /// top-level fields are gone (`outputs` is the single source of truth).
    V2 = 2,
}

/// What [`ClientOutput::presence`] found on disk.
#[derive(Debug)]
pub enum Presence {
    /// The target file, or the managed member inside it, is missing.
    Absent,
    /// The target exists and, for an entry output, holds the member.
    Present,
    /// The config file exists but cannot be read or parsed, so whether the
    /// member is in it is unknown.
    Unreadable(io::Error),
}

/// One client target's materialized output for an artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientOutput {
    /// The client target name (`claude`/`opencode`/`copilot`).
    pub client: String,
    /// The anchor-relativized on-disk path the artifact was materialized to
    /// for this client. For a rule this is the index `<name>.md` file beside
    /// any [`Self::support_dir`].
    pub target: AnchoredPath,
    /// The content hash of the materialized output at install time. For a
    /// generated (transformed) target this is the hash of the *expected*
    /// generated bytes, so a user edit is detected as drift. For a
    /// multi-file rule it covers the combined index + support-dir footprint.
    pub content_hash: Digest,
    /// For a multi-file rule, the anchor-relativized sibling support
    /// directory installed beside the index `target` (`<parent>/<name>/`).
    /// Absent for skills and single-file rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_dir: Option<AnchoredPath>,
    /// For a config-registration output, the JSON pointer of the managed
    /// member inside the `target` config file: two-level for an MCP server
    /// entry (e.g. `/mcpServers/grim`), RFC 6901 of any depth for a settings
    /// piece. Present ⇒ `target` is a shared, user-owned config file:
    /// integrity is judged **semantically** on the pointed-at value (key
    /// order and formatting in the file are invisible), and uninstall removes
    /// the entry, never the file.
    /// Absent for every file/dir output — state files without MCP
    /// artifacts stay byte-identical (the `support_dir` precedent; an
    /// older grim cannot parse a state file that carries this field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// This output was **adopted**, not written: the destination already held
    /// exactly what grim would have installed, so the install recorded it
    /// without writing a byte. Uninstall consults it — a member the user (or
    /// another tool) authored is left in the config file rather than spliced
    /// out.
    ///
    /// Set on `entry` outputs only. File outputs can be adopted too, but
    /// nothing reads the flag for them, and writing it would put a field an
    /// older grim rejects into every state file that ever adopted a
    /// directory. A future file-side reader re-adds the emission additively.
    ///
    /// Never serialized when `false` (the `dev` precedent). Both this struct
    /// and `RawInstallRecord` are `deny_unknown_fields`, so an always-emitted
    /// `"adopted": false` would make every new state file unreadable by an
    /// older grim — a breaking change, not an additive one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adopted: bool,
    /// For a settings piece that is one element of a set, the element inside
    /// the array at [`Self::entry`]; `None` for every other output.
    ///
    /// Never serialized when `None`: this struct is `deny_unknown_fields`, so
    /// an always-emitted key would make every new state file unreadable by an
    /// older grim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
}

impl ClientOutput {
    /// Recompute this output's on-disk content hash over its full footprint
    /// (the resolved target plus, for a multi-file rule, its sibling support
    /// dir). The integrity gate compares this against [`Self::content_hash`].
    ///
    /// `containment` is the caller's intent, forwarded to
    /// [`AnchoredPath::resolve`] — see [`Containment`].
    ///
    /// # Errors
    ///
    /// [`AnchorError`] from resolving/validating the anchored target or
    /// support dir, or an I/O error from walking the footprint.
    /// `kind` is the owning record's kind: a hook payload root never ignores
    /// its `hook.toml` (C-160), so the walk has to know it.
    pub fn current_hash(
        &self,
        kind: ArtifactKind,
        roots: &AnchorRoots,
        containment: Containment,
    ) -> Result<Digest, AnchorError> {
        let target = self.resolved_target(roots, containment)?;
        if let Some(pointer) = &self.entry {
            return current_entry_hash(
                &target,
                pointer,
                kind,
                self.element.as_deref(),
                self.entry_format(kind),
                self.entry_vendor_owned_keys(kind),
            )
            .map_err(|source| AnchorError::Io { path: target, source });
        }
        // A footprint hash folds the file's name in; these kinds judge bytes.
        if matches!(kind, ArtifactKind::Settings | ArtifactKind::Mod) {
            return crate::store::read_regular(&target)
                .map(|bytes| own_file_hash(&bytes))
                .map_err(|source| AnchorError::Io { path: target, source });
        }
        let support = self.resolved_support_dir(roots, containment)?;
        // A record from before `.grimignore` hashed ignored files too; the
        // fallback returns that legacy digest when it still matches.
        footprint_hash_for_record(kind, &target, support.as_deref(), &self.content_hash)
            .map_err(|source| AnchorError::Io { path: target, source })
    }

    /// Whether this output is present on disk: the target path exists, and —
    /// for an entry output — the managed member resolves inside the (parseable)
    /// config file. Read-side derivations use this instead of a bare
    /// `exists()` so an entry deleted from a still-present config file reads
    /// as missing.
    ///
    /// `containment` is the caller's intent, forwarded to
    /// [`AnchoredPath::resolve`] — see [`Containment`]. `kind` is the owning
    /// record's kind, which picks how the entry is read.
    ///
    /// A config file grim cannot read or parse reads as `false` here, the
    /// same as an absent member; [`Self::presence`] tells the two apart.
    ///
    /// # Errors
    ///
    /// [`AnchorError`] from the two-layer containment guard (an unparseable
    /// config file is `Ok(false)`, not an error — absence, not corruption of
    /// grim's own state).
    pub fn is_present(
        &self,
        kind: ArtifactKind,
        roots: &AnchorRoots,
        containment: Containment,
    ) -> Result<bool, AnchorError> {
        Ok(matches!(self.presence(kind, roots, containment)?, Presence::Present))
    }

    /// [`Self::is_present`] with the one distinction it folds away: a file or
    /// member that is missing is [`Presence::Absent`], while a config file that
    /// exists but cannot be reached, read or parsed is [`Presence::Unreadable`]. Only a
    /// caller that drops a record on absence needs the difference.
    ///
    /// # Errors
    ///
    /// [`AnchorError`] from the two-layer containment guard.
    pub fn presence(
        &self,
        kind: ArtifactKind,
        roots: &AnchorRoots,
        containment: Containment,
    ) -> Result<Presence, AnchorError> {
        let target = self.resolved_target(roots, containment)?;
        // `Path::exists` folds every metadata error into "absent", and a config
        // behind a directory this process cannot search is not absent.
        match target.try_exists() {
            Ok(true) => {}
            Ok(false) => return Ok(Presence::Absent),
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {
                return Ok(Presence::Absent);
            }
            Err(e) => return Ok(Presence::Unreadable(e)),
        }
        let Some(pointer) = &self.entry else {
            return Ok(Presence::Present);
        };
        Ok(
            match read_entry_value(&target, pointer, kind, self.element.as_deref(), self.entry_format(kind)) {
                Ok(Some(_)) => Presence::Present,
                Ok(None) => Presence::Absent,
                Err(e) => Presence::Unreadable(e),
            },
        )
    }

    /// The format an entry output of `kind` is read in. Every kind but
    /// settings is an MCP registration here, whatever the caller passed.
    fn entry_format(&self, kind: ArtifactKind) -> crate::install::vendor::McpConfigFormat {
        if kind == ArtifactKind::Settings {
            return self
                .client
                .parse::<ClientTarget>()
                .map(|c| c.vendor().settings_config_format())
                .unwrap_or_default();
        }
        self.mcp_format()
    }

    /// The keys the integrity hash ignores in an entry output of `kind`. A
    /// settings piece is compared whole.
    fn entry_vendor_owned_keys(&self, kind: ArtifactKind) -> &'static [&'static str] {
        if kind == ArtifactKind::Settings {
            return &[];
        }
        self.mcp_vendor_owned_keys()
    }

    /// The splice format [`Self::client`]'s vendor writes its MCP config
    /// in — used to read back an `entry` output's semantic value with the
    /// matching parser (Codex writes TOML, every other vendor JSON/JSONC).
    /// An unparsable/legacy client string falls back to the JSON default.
    /// Shared with the uninstall seam so the read-back, integrity, and
    /// removal sides all dispatch on one source of truth.
    pub fn mcp_format(&self) -> crate::install::vendor::McpConfigFormat {
        self.client
            .parse::<ClientTarget>()
            .map(|c| c.vendor().mcp_config_format())
            .unwrap_or_default()
    }

    /// [`Vendor::mcp_entry_vendor_owned_keys`](crate::install::vendor::Vendor::mcp_entry_vendor_owned_keys)
    /// of [`Self::client`]'s vendor; none for an unparsable client string.
    pub fn mcp_vendor_owned_keys(&self) -> &'static [&'static str] {
        self.client
            .parse::<ClientTarget>()
            .map(|c| c.vendor().mcp_entry_vendor_owned_keys())
            .unwrap_or_default()
    }

    /// Resolve + validate this output's anchored target into an absolute
    /// on-disk path, contained per `containment` (see [`Containment`]).
    ///
    /// An `entry` output is only ever read or spliced in place — never
    /// deleted — so it resolves with [`Containment::AllowRelocatedFile`]
    /// whatever the caller asked for: a dotfiles-managed vendor config
    /// (`~/.codex/config.toml → ~/dotfiles/…`) is the user's layout, not an
    /// escape, and the splice must land on the real file.
    ///
    /// # Errors
    ///
    /// [`AnchorError`] from the two-layer containment guard.
    pub fn resolved_target(&self, roots: &AnchorRoots, containment: Containment) -> Result<PathBuf, AnchorError> {
        let containment = if self.entry.is_some() {
            Containment::AllowRelocatedFile
        } else {
            containment
        };
        self.target.resolve(roots, containment)
    }

    /// Resolve + validate this output's anchored support dir, when present,
    /// contained per `containment` (see [`Containment`]).
    ///
    /// # Errors
    ///
    /// [`AnchorError`] from the two-layer containment guard.
    pub fn resolved_support_dir(
        &self,
        roots: &AnchorRoots,
        containment: Containment,
    ) -> Result<Option<PathBuf>, AnchorError> {
        self.support_dir
            .as_ref()
            .map(|dir| dir.resolve(roots, containment))
            .transpose()
    }
}

/// The canonical semantic hash of a managed config-entry value: SHA-256
/// over the compact `serde_json` serialization. `serde_json::Map` is a
/// `BTreeMap` (no `preserve_order` feature), so the serialization is
/// sorted-key and whitespace-free — both the recording side (the rendered
/// entry) and the checking side (the value read back from the user's
/// file) go through this one function, making key order and formatting
/// in the file invisible to the drift check.
pub fn entry_value_hash(value: &serde_json::Value) -> Result<Digest, io::Error> {
    let canonical = serde_json::to_string(value).map_err(io::Error::other)?;
    Ok(crate::oci::Algorithm::Sha256.hash(canonical.as_bytes()))
}

/// The canonical semantic hash of a settings piece's value: SHA-256 over the
/// compact sorted-key serialization, as [`entry_value_hash`], after an
/// integer-valued float becomes that integer at any depth, because a file may
/// spell `1` as `1.0`. MCP hashes stay separate: [`entry_value_hash`] tells
/// the two apart, and recorded hashes must keep matching.
///
/// The hash of a set element is this hash of `Value::String(element)`.
pub fn settings_value_hash(value: &serde_json::Value) -> Digest {
    let canonical = integers_for_whole_floats(value).to_string();
    crate::oci::Algorithm::Sha256.hash(canonical.as_bytes())
}

/// The hash of a file a settings piece owns whole: SHA-256 over its bytes, so
/// a file of any content has one and none can fail to parse.
pub fn own_file_hash(bytes: &[u8]) -> Digest {
    crate::oci::Algorithm::Sha256.hash(bytes)
}

/// Where `binding`'s own file sits under its client's root. The prefix can
/// never name a file the client keeps there, such as Codex's `default.rules`.
pub(crate) fn own_file_relative(binding: &str) -> String {
    format!("rules/grim-{binding}.rules")
}

fn integers_for_whole_floats(value: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;

    match value {
        Value::Number(number) => Value::Number(whole_float_as_integer(number).unwrap_or_else(|| number.clone())),
        Value::Array(items) => Value::Array(items.iter().map(integers_for_whole_floats).collect()),
        Value::Object(members) => Value::Object(
            members
                .iter()
                .map(|(key, member)| (key.clone(), integers_for_whole_floats(member)))
                .collect(),
        ),
        Value::Null | Value::Bool(_) | Value::String(_) => value.clone(),
    }
}

/// `number` as an integer when it is a float with no fraction that fits `i64`
/// or `u64`. The bounds are exclusive above: `as` saturates, so 2^64 would
/// otherwise hash as `u64::MAX`.
fn whole_float_as_integer(number: &serde_json::Number) -> Option<serde_json::Number> {
    const TWO_POW_63: f64 = 9_223_372_036_854_775_808.0;
    const TWO_POW_64: f64 = 18_446_744_073_709_551_616.0;

    let float = number
        .as_f64()
        .filter(|float| number.is_f64() && float.fract() == 0.0)?;
    if (-TWO_POW_63..TWO_POW_63).contains(&float) {
        return Some((float as i64).into());
    }
    (0.0..TWO_POW_64).contains(&float).then(|| (float as u64).into())
}

/// `value` without the top-level `keys` the vendor owns inside grim's entry
/// — the view the integrity hash and the adopt/refuse comparison judge.
pub fn without_vendor_owned(value: &serde_json::Value, keys: &[&str]) -> serde_json::Value {
    let mut value = value.clone();
    if let Some(map) = value.as_object_mut() {
        map.retain(|k, _| !keys.contains(&k.as_str()));
    }
    value
}

/// `value` with the vendor-owned `keys` carried over from `existing` (the
/// entry on disk), so a grim rewrite never wipes the client's own state.
pub fn with_vendor_owned(
    value: &serde_json::Value,
    existing: Option<&serde_json::Value>,
    keys: &[&str],
) -> serde_json::Value {
    let mut value = value.clone();
    if let (Some(map), Some(existing)) = (value.as_object_mut(), existing.and_then(|e| e.as_object())) {
        for key in keys {
            if let Some(kept) = existing.get(*key) {
                map.insert((*key).to_string(), kept.clone());
            }
        }
    }
    value
}

/// Read the managed member `pointer` points at inside the config file at
/// `target`, using the splice engine `format` names (JSON/JSONC-tolerant,
/// or TOML). `Ok(None)` when the member (or the `instructions`-style
/// container) is absent; `Err` on I/O or an unparseable file. A settings
/// piece reads through [`read_settings_value`], every other kind as an MCP
/// entry; `element` means nothing there.
fn read_entry_value(
    target: &Path,
    pointer: &str,
    kind: ArtifactKind,
    element: Option<&str>,
    format: crate::install::vendor::McpConfigFormat,
) -> io::Result<Option<serde_json::Value>> {
    use crate::install::vendor::McpConfigFormat;

    let raw = crate::store::read_regular_to_string(target)?;
    if kind == ArtifactKind::Settings {
        return read_settings_value(&raw, pointer, element, format);
    }
    match format {
        McpConfigFormat::Json => {
            let (doc, _) = crate::install::json_config::parse_object(&raw, target)?;
            Ok(serde_json::Value::Object(doc).pointer(pointer).cloned())
        }
        McpConfigFormat::Toml => {
            let Some((container, member)) = crate::install::json_splice::split_pointer(pointer) else {
                return Ok(None);
            };
            // `member_value` reads a parse failure as an absent member; the
            // whole-document read is what refuses unparseable text.
            crate::install::toml_splice::value_at(&raw, &[])?;
            Ok(crate::install::toml_splice::member_value(&raw, container, member))
        }
    }
}

/// The settings piece at `pointer` in `raw`, at any depth. With `element`, the
/// element itself when the array at `pointer` holds it, so a bare string equal
/// to it reads absent. A malformed pointer or a blocked path reads absent too:
/// the rule engine asks [`value_at`](crate::install::json_splice::value_at)
/// for the blocking ancestor.
fn read_settings_value(
    raw: &str,
    pointer: &str,
    element: Option<&str>,
    format: crate::install::vendor::McpConfigFormat,
) -> io::Result<Option<serde_json::Value>> {
    use crate::install::json_splice::{self, PointerRead};
    use crate::install::vendor::McpConfigFormat;

    let Some(path) = json_splice::split_pointer_path(pointer) else {
        return Ok(None);
    };
    let read = match format {
        McpConfigFormat::Json => json_splice::value_at(raw, &path)?,
        McpConfigFormat::Toml => crate::install::toml_splice::value_at(raw, &path)?,
    };
    let value = match read {
        PointerRead::Found(value) => value,
        PointerRead::Absent | PointerRead::Blocked { .. } => return Ok(None),
    };
    let Some(element) = element else {
        return Ok(Some(value));
    };
    let held = value
        .as_array()
        .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(element)));
    Ok(held.then(|| serde_json::Value::String(element.to_string())))
}

/// The current semantic hash of the entry at `pointer` in `target`. An
/// absent file/member surfaces as `NotFound` so the caller's
/// missing-vs-modified precedence holds.
fn current_entry_hash(
    target: &Path,
    pointer: &str,
    kind: ArtifactKind,
    element: Option<&str>,
    format: crate::install::vendor::McpConfigFormat,
    vendor_owned: &[&str],
) -> io::Result<Digest> {
    let value = read_entry_value(target, pointer, kind, element, format)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("managed entry '{pointer}' not present in '{}'", target.display()),
        )
    })?;
    let value = without_vendor_owned(&value, vendor_owned);
    if kind == ArtifactKind::Settings {
        return Ok(settings_value_hash(&value));
    }
    entry_value_hash(&value)
}

/// Filter `outputs` to those whose client is in the currently-active set.
///
/// `InstallRecord.outputs` records one entry per client targeted *at install
/// time*. A read-side derivation (`status`, the TUI, the catalog badge) must
/// reconcile that against the *currently-active* client set (a vendor dir
/// present for the scope — see [`crate::install::target::detect_clients`]) so a
/// client the user removed since install does not flag its now-absent files as
/// a broken install. This is the single source of truth for that reconciliation
/// so the read-side derivations cannot drift.
///
/// An output whose client string does not name a supported target is treated
/// as inactive (filtered out) — it can never belong to the active set.
///
/// [`ClientTarget::Agents`] is the one **unconditional** member: the generic
/// client is never *detected* (`AgentsVendor::detect` is `false` at both
/// scopes, by design), so it can never appear in `active` and reconciling it
/// against detection is meaningless. It is only ever *selected* — explicitly
/// or as the no-client-detected fallback — so a recorded `agents` output is
/// always a real one. Filtering it would make a healthy install report
/// `outputs: []` and state `missing` the moment any real client appeared in
/// the workspace.
pub fn active_outputs<'a>(
    outputs: &'a [ClientOutput],
    active: &'a [ClientTarget],
) -> impl Iterator<Item = &'a ClientOutput> + 'a {
    outputs.iter().filter(move |o| {
        o.client
            .parse::<ClientTarget>()
            .is_ok_and(|c| c == ClientTarget::Agents || active.contains(&c))
    })
}

/// One installed artifact's recorded state.
///
/// `outputs` is the single source of truth for every materialized client
/// target (no denormalized top-level mirror of the first client). `load`
/// always converts a legacy V1 record in memory so a synthesized output is
/// present, but no parse rule requires one: a settings record with no piece
/// applying here holds none, so no consumer may index `outputs[0]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawInstallRecord", into = "RawInstallRecord")]
pub struct InstallRecord {
    /// Skill or rule.
    pub kind: ArtifactKind,
    /// Config binding name.
    pub name: String,
    /// The source the artifact was installed from: a registry pin
    /// (`pinned` on the wire) or a local path + content hash
    /// (`path` + `hash`).
    pub source: crate::lock::locked_source::LockedSource,
    /// Dev-install marker: the record was written by `grim install <path>`
    /// without a declaration; `prune_orphans` never reaps it.
    pub dev: bool,
    /// Per-client materialized outputs (the single source of truth).
    pub outputs: Vec<ClientOutput>,
}

/// Wire shape of an [`InstallRecord`]: exactly one of `pinned` XOR the
/// `path` + `hash` pair. Field order keeps a registry record's JSON
/// byte-identical to the pre-path-sources format.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawInstallRecord {
    kind: ArtifactKind,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pinned: Option<PinnedIdentifier>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<crate::config::path_source::PathSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hash: Option<crate::oci::Digest>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    dev: bool,
    outputs: Vec<ClientOutput>,
}

impl TryFrom<RawInstallRecord> for InstallRecord {
    type Error = String;

    fn try_from(raw: RawInstallRecord) -> Result<Self, Self::Error> {
        use crate::lock::locked_source::LockedSource;
        let source = match (raw.pinned, raw.path, raw.hash) {
            (Some(pinned), None, None) => LockedSource::Registry(pinned),
            (None, Some(path), Some(hash)) => {
                // Constrain a path `hash` to SHA-256 on the wire: packing
                // only ever emits SHA-256, so a `sha384`/`sha512` recorded
                // hash could never verify.
                crate::lock::locked_source::validate_path_hash_algorithm(&hash)?;
                LockedSource::Path { path, hash }
            }
            (Some(_), _, _) => {
                return Err("an install record carries either `pinned` or `path`/`hash`, not both".to_string());
            }
            _ => return Err("`path` and `hash` must be set together".to_string()),
        };
        Ok(Self {
            kind: raw.kind,
            name: raw.name,
            source,
            dev: raw.dev,
            outputs: raw.outputs,
        })
    }
}

impl From<InstallRecord> for RawInstallRecord {
    fn from(record: InstallRecord) -> Self {
        use crate::lock::locked_source::LockedSource;
        let (pinned, path, hash) = match record.source {
            LockedSource::Registry(pinned) => (Some(pinned), None, None),
            LockedSource::Path { path, hash } => (None, Some(path), Some(hash)),
        };
        Self {
            kind: record.kind,
            name: record.name,
            pinned,
            path,
            hash,
            dev: record.dev,
            outputs: record.outputs,
        }
    }
}

/// Versioned envelope persisted at the scope's state file.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InstallStateFile {
    version: InstallStateVersion,
    /// Records sorted by `(kind, name)` for byte-stable output.
    records: Vec<InstallRecord>,
}

/// Minimal envelope used to peek the on-disk version discriminant before
/// committing to a V1 or V2 deserialization. Deliberately tolerant of the
/// other fields (no `deny_unknown_fields`) so the same bytes can be re-read
/// into the version-specific struct afterward.
#[derive(Debug, Deserialize)]
struct VersionProbe {
    version: InstallStateVersion,
}

/// Secondary probe used only when [`VersionProbe`] fails: reads the raw
/// `version` integer so a file written by a newer grim (a discriminant the
/// `serde_repr` [`InstallStateVersion`] enum does not know) can be told apart
/// from a genuinely-corrupt file and surfaced as an actionable "upgrade grim"
/// message rather than an opaque `InvalidData`.
#[derive(Debug, Deserialize)]
struct RawVersionProbe {
    version: u8,
}

/// The V1 on-disk envelope — read-only, used solely to deserialize a legacy
/// file before converting it to the V2 in-memory shape. Never written.
///
/// `deny_unknown_fields` on the V2 [`InstallStateFile`] is what makes a V2
/// blob fail to deserialize into the V1 wire types (the rollback trap): the
/// V1 records carry `target`/`content_hash`/`clients`, which a V2 file does
/// not have, and a V2 file's `outputs` is unknown here.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct InstallStateFileV1 {
    #[allow(dead_code)]
    version: InstallStateVersion,
    records: Vec<InstallRecordV1>,
}

/// One V1 on-disk record: denormalized top-level `target`/`content_hash`
/// (a mirror of the first client) plus an optional `clients` list.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct InstallRecordV1 {
    kind: ArtifactKind,
    name: String,
    pinned: PinnedIdentifier,
    /// Denormalized absolute target (mirror of `clients[0]`).
    target: PathBuf,
    /// Denormalized content hash (mirror of `clients[0]`).
    content_hash: Digest,
    /// Per-client outputs. Empty in the earliest V1 files (the denormalized
    /// fields are then the only source), populated in later V1 files.
    #[serde(default)]
    clients: Vec<ClientRecordV1>,
}

/// One V1 on-disk client record: an absolute `target`/`support_dir` and the
/// content hash captured at install time.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientRecordV1 {
    client: String,
    target: PathBuf,
    content_hash: Digest,
    #[serde(default)]
    support_dir: Option<PathBuf>,
}

/// The in-memory record map, keyed by `(kind, name)`. Aliased so the
/// `(map, lossy)` parse return and the struct field share one name (and to
/// keep the parse signature under `clippy::type_complexity`).
type RecordMap = BTreeMap<(ArtifactKind, String), InstallRecord>;

/// Outputs kept out of a [`RecordMap`] for one run, under the same keys.
type WithheldOutputs = BTreeMap<(ArtifactKind, String), Vec<ClientOutput>>;

/// Where a state's `Settings` records live, decided once at load.
///
/// A project's `state.json` can arrive with a `git pull`, so its records live
/// under `$GRIM_HOME`, and a `$GRIM_HOME` the hook guard refuses cannot hold
/// them (`adr_settings_artifact_kind.md`, Decision 6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsStore {
    /// In the state file itself: global scope.
    Inline,
    /// In the record file at `path`, whose envelope names `workspace`.
    Workspace { path: PathBuf, workspace: PathBuf },
    /// Nowhere: none is read and none is written. The hook guard refused
    /// `$GRIM_HOME`, or the store could not be read.
    Refused,
}

/// In-memory install state for one scope, with its backing file path.
#[derive(Debug, Clone)]
pub struct InstallState {
    path: PathBuf,
    records: RecordMap,
    settings_store: SettingsStore,
    /// Set when a V1→V2 conversion dropped any output or whole record
    /// (unanchorable). A lossy migration must NOT reap the legacy file —
    /// it is the only remaining record of what was lost, so it is kept as
    /// a recovery breadcrumb. Default `false` (empty state, V2 load, or a
    /// clean V1 conversion that lost nothing).
    legacy_migration_lossy: bool,
    /// Outputs a load set aside, for [`is_in_another_runs_file`] or a refused
    /// `GRIM_HOME`: no consumer reads them, and [`Self::write_files`] puts them
    /// back on their records.
    withheld: WithheldOutputs,
}

/// Install state as a loader read it, not yet handed to its caller. The caller
/// says how it treats files that no record describes yet, as after a clone, a
/// pull or a checkout: [`Self::adopt`], [`Self::defer`] or [`Self::exempt`].
/// Outside test builds every loader returns this.
#[must_use = "hand the state over with adopt, defer or exempt"]
pub(crate) struct Unadopted {
    state: InstallState,
}

/// Why a caller reads install state without adopting what is on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Exempt {
    /// The install gate, which compares each output itself after staging.
    InstallGate,
    /// Search rows and badges.
    Browse,
    /// Hook records: a hook is never proven.
    HookRecords,
    /// The settings conflict check: a settings package is never proven.
    SettingsPreflight,
    /// Dev records: no lock describes a dev install.
    DevRecords,
    /// The other scope's records, read to warn of a shadowed install.
    CrossScopeShadow,
}

impl Unadopted {
    /// The state for a caller that reports or changes install state: it hands
    /// the state to its pre-pass with the lock that describes the disk.
    pub(crate) fn adopt(self) -> InstallState {
        self.state
    }

    /// The state for a caller that adopts in a background task.
    pub(crate) fn defer(self) -> InstallState {
        self.state
    }

    /// The state for a caller that does not adopt; `why` names the reason at the call site.
    pub(crate) fn exempt(self, _why: Exempt) -> InstallState {
        self.state
    }
}

#[cfg(test)]
impl Unadopted {
    /// The state for a test, which has no reason to give.
    pub(crate) fn into_state(self) -> InstallState {
        self.state
    }
}

impl InstallState {
    /// The global-scope state file under `state_dir`.
    pub fn global_path(state_dir: &Path) -> PathBuf {
        state_dir.join("global.json")
    }

    /// The project-scope state file: `<workspace>/.grimoire/state.json`.
    /// The directory location is the collision key (replaces the old
    /// `sha256(config_path)` filename), so two workspaces sharing one
    /// `$GRIM_HOME` never collide.
    pub fn project_state_path(workspace: &Path) -> PathBuf {
        workspace.join(".grimoire").join("state.json")
    }

    /// The legacy project-scope state file for `canonical_config_path` under
    /// `state_dir`: `projects/<sha256-of-path>.json`. Retained only as the
    /// V1→V2 migration discovery helper (the sole surviving use of the old
    /// hash formula).
    pub fn legacy_project_path(state_dir: &Path, canonical_config_path: &Path) -> PathBuf {
        let mut hasher = sha2::Sha256::new();
        hasher.update(canonical_config_path.to_string_lossy().as_bytes());
        let hex = hex::encode(hasher.finalize());
        state_dir.join("projects").join(format!("{hex}.json"))
    }

    /// Create the project `.grimoire/` directory and write a self-managed
    /// `.grimoire/.gitignore` (`*`) when absent, so machine-local install
    /// state is never committed (uv/pixi pattern). Idempotent: never
    /// overwrites a user-edited gitignore. Called from mutating project-scope
    /// seams before `save`, never from read-only consumers.
    ///
    /// # Errors
    ///
    /// An I/O failure creating the directory or writing the gitignore.
    /// Returns a descriptive error when `.grimoire` already exists as a
    /// regular file (not a directory) so grim can create its state directory.
    pub fn ensure_project_state_dir(workspace: &Path) -> std::io::Result<()> {
        let dir = workspace.join(".grimoire");

        // Detect the case where `.grimoire` exists as a file — `create_dir_all`
        // would return an opaque OS error ("not a directory"). Surface a
        // descriptive message instead so users know what to remove.
        if dir.exists() && !dir.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!(
                    "'.grimoire' exists as a file at '{}'; remove it so grim can create its state directory",
                    dir.display()
                ),
            ));
        }

        std::fs::create_dir_all(&dir)?;

        // Write the self-managed gitignore atomically using create_new: open
        // succeeds only when the file does not yet exist. On AlreadyExists the
        // file is already there (possibly hand-edited) — treat as success,
        // never clobber. Any other error is propagated.
        //
        // This avoids the TOCTOU race in a check-then-write pattern: two
        // concurrent grim invocations both see the file absent, then one writes
        // and the other overwrites — create_new makes that impossible because
        // only one opener wins the O_EXCL create.
        let gitignore = dir.join(".gitignore");
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&gitignore)
        {
            Ok(mut file) => {
                use std::io::Write as _;
                file.write_all(b"*\n")?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // Already present (grim-managed or hand-edited) — idempotent, do nothing.
            }
            Err(e) => return Err(e),
        }

        Ok(())
    }

    /// An empty state backed by `scope_path` (nothing installed yet).
    pub fn empty(scope_path: &Path) -> Self {
        Self {
            path: scope_path.to_path_buf(),
            records: BTreeMap::new(),
            settings_store: SettingsStore::Inline,
            legacy_migration_lossy: false,
            withheld: WithheldOutputs::new(),
        }
    }

    /// Load the state at `scope_path` in a test. An absent file yields empty
    /// state. V2 only: with no [`AnchorRoots`] to relativize its absolute paths,
    /// a V1 file is rejected as [`std::io::ErrorKind::InvalidData`].
    ///
    /// # Errors
    ///
    /// [`std::io::Error`] for a read failure; an unknown version or a
    /// corrupt file is surfaced as [`std::io::ErrorKind::InvalidData`].
    #[cfg(test)]
    pub fn load(scope_path: &Path) -> std::io::Result<Self> {
        let bytes = match crate::store::read_regular(scope_path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    path: scope_path.to_path_buf(),
                    records: BTreeMap::new(),
                    settings_store: SettingsStore::Inline,
                    legacy_migration_lossy: false,
                    withheld: WithheldOutputs::new(),
                });
            }
            Err(e) => return Err(e),
        };
        let (records, legacy_migration_lossy) = Self::records_from_bytes(&bytes, scope_path, None)?;
        Ok(Self {
            path: scope_path.to_path_buf(),
            records,
            settings_store: SettingsStore::Inline,
            legacy_migration_lossy,
            withheld: WithheldOutputs::new(),
        })
    }

    /// The state [`Self::read_global`] reads, for a test.
    ///
    /// # Errors
    ///
    /// As [`Self::read_global`].
    #[cfg(test)]
    pub fn load_global(scope_path: &Path, roots: &AnchorRoots) -> std::io::Result<Self> {
        Self::read_global(scope_path, roots).map(|read| read.state)
    }

    /// Read the global-scope state at `scope_path`, threading `roots` so a
    /// legacy V1 `global.json` converts to anchored outputs in memory (no
    /// disk write). An absent file yields empty state.
    ///
    /// This is the global-scope counterpart of [`Self::read_project`]: a bare
    /// `load` cannot anchor a V1 global file (it has no vendor roots),
    /// so a global V1 file would be rejected as `InvalidData`. Threading
    /// `roots` lets the global vendor anchors (`VendorRoot("claude")` /
    /// `OpenCodeSkills` / `GrimHome`) classify each legacy absolute target.
    ///
    /// # Errors
    ///
    /// [`std::io::Error`] for a read failure; an unknown version or a corrupt
    /// file is surfaced as [`std::io::ErrorKind::InvalidData`].
    pub(crate) fn read_global(scope_path: &Path, roots: &AnchorRoots) -> std::io::Result<Unadopted> {
        let bytes = match crate::store::read_regular(scope_path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Unadopted {
                    state: Self {
                        path: scope_path.to_path_buf(),
                        records: BTreeMap::new(),
                        settings_store: SettingsStore::Inline,
                        legacy_migration_lossy: false,
                        withheld: WithheldOutputs::new(),
                    },
                });
            }
            Err(e) => return Err(e),
        };
        let (mut records, legacy_migration_lossy, mut withheld) =
            Self::parse_records(&bytes, scope_path, Some((ConfigScope::Global, roots)))?;
        // Not `roots.workspace`: a project run reads this file too, and at global
        // scope the home is its own placeholder workspace.
        if validate_grim_home(&roots.grim_home, &roots.grim_home, ConfigScope::Global).is_err() {
            withhold_settings_outputs(&mut records, &mut withheld);
        }
        Ok(Unadopted {
            state: Self {
                path: scope_path.to_path_buf(),
                records,
                settings_store: SettingsStore::Inline,
                legacy_migration_lossy,
                withheld,
            },
        })
    }

    /// A serde failure as `InvalidData`, with its message **bounded and
    /// escaped** — the single chokepoint for every `state.json` parse error.
    ///
    /// Serde quotes attacker-controlled text back at the user: an unknown
    /// **field name** (`RawInstallRecord` is `deny_unknown_fields`, which
    /// stays — it is the fail-closed guard), a variant tag, a bad literal. The
    /// message lands on a terminal through `tracing::error!("{err:#}")`, and a
    /// `state.json` can arrive with a `git clone` — grim's own `.gitignore`
    /// exists only after grim has run.
    ///
    /// Same shape as [`PathAnchor`](super::path_anchor::PathAnchor)'s
    /// deserialize error one struct away: `escape_debug` because
    /// `char::is_control` misses U+202E and the other bidi / zero-width format
    /// characters, and a length bound because a 1 MiB field name otherwise
    /// echoes whole. 512 chars, not 64: serde appends the field vocabulary and
    /// `at line L column C`, which is the actionable half of the message.
    fn invalid_state_data(e: &serde_json::Error) -> std::io::Error {
        let shown: String = e.to_string().chars().take(512).collect();
        std::io::Error::new(std::io::ErrorKind::InvalidData, shown.escape_debug().to_string())
    }

    /// Parse raw state bytes into the in-memory record map, converting a V1
    /// file to V2 in memory when `convert` supplies the `(scope, roots)` the
    /// anchoring step needs. A V1 file with `convert == None` (global `load`,
    /// where vendor roots are not threaded yet) is rejected as
    /// [`std::io::ErrorKind::InvalidData`] rather than silently producing
    /// empty outputs.
    ///
    /// The returned `bool` is the lossy flag: `true` when a V1 conversion
    /// dropped any output or whole record (a V2 file is never lossy). The
    /// caller threads it into [`Self::legacy_migration_lossy`] so a lossy
    /// migration skips the legacy-file reap.
    ///
    /// With `convert`, a project file first loses its settings records
    /// ([`discard_settings_records`]), then every record passes through
    /// [`drop_illegal_outputs`]. A drop from a V1 file counts as lossy too.
    fn parse_records(
        bytes: &[u8],
        path: &Path,
        convert: Option<(ConfigScope, &AnchorRoots)>,
    ) -> std::io::Result<(RecordMap, bool, WithheldOutputs)> {
        let probe: VersionProbe = match serde_json::from_slice(bytes) {
            Ok(probe) => probe,
            Err(e) => {
                // The `serde_repr` discriminant probe failed. Before surfacing
                // an opaque `InvalidData`, try a raw integer probe: a file
                // written by a newer grim carries a version this binary does
                // not recognize. Distinguish that from genuine corruption so
                // the user gets an actionable "upgrade grim" message.
                if let Ok(raw) = serde_json::from_slice::<RawVersionProbe>(bytes)
                    && raw.version > InstallStateVersion::V2 as u8
                {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!(
                            "install state at {} was written by a newer version of grim (version {}); upgrade grim to read it",
                            path.display(),
                            raw.version
                        ),
                    ));
                }
                return Err(Self::invalid_state_data(&e));
            }
        };
        let (mut records, mut lossy) = match probe.version {
            InstallStateVersion::V2 => {
                let file: InstallStateFile = serde_json::from_slice(bytes).map_err(|e| Self::invalid_state_data(&e))?;
                (file.records, false)
            }
            InstallStateVersion::V1 => {
                let Some((scope, roots)) = convert else {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "legacy V1 install state cannot be loaded without anchor roots",
                    ));
                };
                let file: InstallStateFileV1 =
                    serde_json::from_slice(bytes).map_err(|e| Self::invalid_state_data(&e))?;
                convert_v1_records(file.records, scope, roots)
            }
        };
        let mut withheld = WithheldOutputs::new();
        // Both scopes: the mod store is the only home of a mod record.
        discard_mod_records(&mut records, path);
        if let Some((scope, roots)) = convert {
            if scope == ConfigScope::Project {
                discard_settings_records(&mut records, path);
            }
            let (dropped, aside) = drop_illegal_outputs(&mut records, scope, roots);
            lossy |= dropped && probe.version == InstallStateVersion::V1;
            withheld = aside;
        }
        Ok((
            records.into_iter().map(|r| ((r.kind, r.name.clone()), r)).collect(),
            lossy,
            withheld,
        ))
    }

    /// [`Self::parse_records`] for a scope that withholds nothing: only a
    /// global load sets an output aside.
    fn records_from_bytes(
        bytes: &[u8],
        path: &Path,
        convert: Option<(ConfigScope, &AnchorRoots)>,
    ) -> std::io::Result<(RecordMap, bool)> {
        let (records, lossy, _) = Self::parse_records(bytes, path, convert)?;
        Ok((records, lossy))
    }

    /// The recorded state for `(kind, name)`, if installed.
    pub fn get(&self, kind: ArtifactKind, name: &str) -> Option<&InstallRecord> {
        self.records.get(&(kind, name.to_string()))
    }

    /// The outputs a load set aside for `(kind, name)`: on disk, but in no record.
    pub(crate) fn set_aside(&self, kind: ArtifactKind, name: &str) -> &[ClientOutput] {
        self.withheld.get(&(kind, name.to_string())).map_or(&[], Vec::as_slice)
    }

    /// Iterate every recorded artifact (order: `(kind, name)`).
    ///
    /// Used by the catalog badge derivation, which keys on the pinned
    /// repository rather than the config binding name.
    pub fn iter_records(&self) -> impl Iterator<Item = &InstallRecord> {
        self.records.values()
    }

    /// Whether the V1→V2 conversion that produced this state dropped any
    /// output or whole record (unanchorable). A mutating command must skip
    /// the legacy-file reap when this is `true`, preserving the legacy file
    /// as a recovery breadcrumb for the lost records.
    pub fn legacy_migration_lossy(&self) -> bool {
        self.legacy_migration_lossy
    }

    /// Insert or replace the record for an artifact.
    pub fn record(&mut self, record: InstallRecord) {
        self.records.insert((record.kind, record.name.clone()), record);
    }

    /// Where this state keeps its settings records.
    pub(crate) fn settings_store(&self) -> &SettingsStore {
        &self.settings_store
    }

    /// Drop the record for `(kind, name)`, returning it if present.
    /// Idempotent — removing an absent record is a no-op (`None`).
    pub fn remove(&mut self, kind: ArtifactKind, name: &str) -> Option<InstallRecord> {
        self.records.remove(&(kind, name.to_string()))
    }

    /// The next step after the settings store at a named path cannot be read.
    pub(crate) const UNREADABLE_STORE_REMEDY: &str =
        "make that path a file your user can read, then re-run the command";

    /// The state [`Self::read_project`] reads, for a test.
    ///
    /// # Errors
    ///
    /// As [`Self::read_project`].
    #[cfg(test)]
    pub fn load_project(workspace: &Path, grim_home: &Path, config_path: &Path) -> std::io::Result<Self> {
        Self::read_project(workspace, grim_home, config_path).map(|read| read.state)
    }

    /// Read the project-scope state for a workspace, with a V1 legacy
    /// fallback.
    ///
    /// This is the project-scope variant of a bare `load` that also checks
    /// for a legacy `$GRIM_HOME/state/projects/<sha>.json` file when the
    /// new `<workspace>/.grimoire/state.json` is absent. If found, the V1
    /// file is converted in memory (no disk write). If neither file exists,
    /// an empty state is returned.
    ///
    /// Either file's settings records are discarded with a warning. The real
    /// ones are merged from the store unless `validate_grim_home` refuses
    /// `grim_home` or the store cannot be read, when none is read and
    /// [`Self::save`] writes none.
    ///
    /// # Errors
    ///
    /// [`std::io::Error`] for a read failure; an unknown version or a
    /// corrupt file is surfaced as [`std::io::ErrorKind::InvalidData`].
    pub(crate) fn read_project(workspace: &Path, grim_home: &Path, config_path: &Path) -> std::io::Result<Unadopted> {
        let (records, legacy_migration_lossy) = Self::read_project_records(workspace, grim_home, config_path)?;
        let mut state = Self {
            path: Self::project_state_path(workspace),
            records,
            settings_store: SettingsStore::Refused,
            legacy_migration_lossy,
            withheld: WithheldOutputs::new(),
        };
        // A refusal stays silent here: a project without the kind must print
        // what it always did, and the settings gate reports the cause.
        if validate_grim_home(grim_home, workspace, ConfigScope::Project).is_ok() {
            let path = settings_store::path(grim_home, workspace);
            match settings_store::load(&path, workspace) {
                Ok(stored) => {
                    state.merge_settings_records(stored);
                    state.settings_store = SettingsStore::Workspace {
                        path,
                        workspace: workspace.to_path_buf(),
                    };
                }
                // `Workspace` here would fail the save of a project without the
                // kind, or remove a store that is readable again by then.
                Err(e) => tracing::warn!(
                    "ignoring the settings records at {}: {e}; this run reads and writes none; {}",
                    path.display(),
                    Self::UNREADABLE_STORE_REMEDY
                ),
            }
        }
        Ok(Unadopted { state })
    }

    /// Add the store's records. Only the kind the store holds: the output rule
    /// ran before this merge, so any other kind would arrive unchecked and could
    /// replace a state record.
    fn merge_settings_records(&mut self, stored: Vec<InstallRecord>) {
        for record in stored {
            if record.kind == ArtifactKind::Settings {
                self.record(record);
            } else {
                tracing::warn!(
                    "ignored a {} record '{}' in the settings store",
                    record.kind,
                    shown(&record.name)
                );
            }
        }
    }

    /// The records of the project state file, or of its legacy fallback.
    fn read_project_records(
        workspace: &Path,
        grim_home: &Path,
        config_path: &Path,
    ) -> std::io::Result<(RecordMap, bool)> {
        let new_path = Self::project_state_path(workspace);

        // Project-scope anchoring only ever uses the `Workspace` root, so the
        // vendor roots stay unresolvable (a V1 client target outside the workspace
        // is correctly classified as unanchorable and dropped). `grim_home`
        // is supplied for completeness / future global threading.
        let roots = AnchorRoots {
            workspace: workspace.to_path_buf(),
            grim_home: grim_home.to_path_buf(),
            vendor_roots: Default::default(),
            opencode_skills: None,
            claude_user_dir: None,
            agents_skills: None,
        };
        let convert = (ConfigScope::Project, &roots);

        // Primary location: <workspace>/.grimoire/state.json. Present ⇒ read
        // it (V2 direct, or V1 converted in memory — never written here).
        match crate::store::read_regular(&new_path) {
            Ok(bytes) => return Self::records_from_bytes(&bytes, &new_path, Some(convert)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }

        // Fallback: the legacy $GRIM_HOME/state/projects/<sha>.json file from
        // before the relocation. Discovered via the legacy sha formula
        // (`sha256(canonicalize(config_path))`, matching the V1 writer and the
        // reap step) and converted in memory only — nothing is written, so a
        // consumer sees migrated outputs without a write; only `commit_proven`
        // persists, and only what a proof covered.
        let state_dir = grim_home.join("state");
        let canonical = std::fs::canonicalize(config_path).unwrap_or_else(|_| config_path.to_path_buf());
        let legacy_path = Self::legacy_project_path(&state_dir, &canonical);
        match crate::store::read_regular(&legacy_path) {
            // The state stays backed by the NEW location, so a later mutating
            // `save` relocates it (the legacy file is reaped by the migration
            // persist step, not here — and only when the conversion was
            // non-lossy).
            Ok(bytes) => Self::records_from_bytes(&bytes, &legacy_path, Some(convert)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((BTreeMap::new(), false)),
            Err(e) => Err(e),
        }
    }

    /// Atomically persist the state to its backing file.
    ///
    /// Records are sorted by `(name, kind)` ascending before serialization;
    /// within each record, `outputs` is sorted by `client` ascending. This
    /// guarantees identical JSON regardless of insertion order.
    ///
    /// A lossy V1→V2 migration is snapshotted here, immediately before the
    /// write — **not** in [`Self::persist`]. This is the only chokepoint every
    /// write passes through, and the installer's mid-run progress save reaches
    /// it directly: snapshotting one layer up let that first write destroy the
    /// V1 original, after which `persist` copied the already-converted bytes
    /// into `.v1.bak` and announced that the original had been kept.
    ///
    /// The same chokepoint splits records by kind, per [`SettingsStore`].
    ///
    /// # Errors
    ///
    /// Serialization or atomic-write I/O failure.
    pub fn save(&self) -> std::io::Result<()> {
        self.write_files().map_err(|(_, source)| source)
    }

    /// [`Self::save`], naming the file that failed.
    fn write_files(&self) -> Result<(), (PathBuf, std::io::Error)> {
        let settings = self.write_state_file()?;
        // State first: a store failure in a mid-run save, which only logs, must
        // not cost the ordinary records this run has already materialized.
        if let SettingsStore::Workspace { path, workspace } = &self.settings_store {
            let settings: Vec<&InstallRecord> = settings.iter().collect();
            settings_store::save(path, workspace, &settings).map_err(|source| (path.clone(), source))?;
        }
        Ok(())
    }

    /// Write the state file alone, returning the settings records it leaves to the store.
    fn write_state_file(&self) -> Result<Vec<InstallRecord>, (PathBuf, std::io::Error)> {
        if self.legacy_migration_lossy() {
            Self::snapshot_lossy_migration(&self.path);
        }
        let mut records: Vec<InstallRecord> = self.records.values().cloned().collect();
        // Leaving these out would lose them for good: a load judges only what
        // the file holds.
        for record in &mut records {
            if let Some(outputs) = self.withheld.get(&(record.kind, record.name.clone())) {
                record.outputs.extend_from_slice(outputs);
            }
        }
        // Sort records by `(name, kind)` ascending, and each record's outputs
        // by `client` ascending, so the serialized bytes are identical
        // regardless of insertion order.
        records.sort_by(|a, b| (a.name.as_str(), a.kind).cmp(&(b.name.as_str(), b.kind)));
        for record in &mut records {
            record.outputs.sort_by(|a, b| a.client.cmp(&b.client));
        }
        let inline = self.settings_store == SettingsStore::Inline;
        let (records, settings): (Vec<_>, Vec<_>) = records
            .into_iter()
            .partition(|record| inline || record.kind != ArtifactKind::Settings);
        let file = InstallStateFile {
            version: InstallStateVersion::V2,
            records,
        };
        serde_json::to_vec_pretty(&file)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
            .and_then(|bytes| atomic_write(&self.path, &bytes))
            .map_err(|source| (self.path.clone(), source))?;
        Ok(settings)
    }

    /// Best-effort removal of the legacy `$GRIM_HOME/state/projects/<sha>.json`
    /// file for a project scope, after the state has been relocated to
    /// `<workspace>/.grimoire/state.json` via [`Self::save`].
    ///
    /// Discovery recomputes the legacy sha from `sha256(canonicalize(config_path))`
    /// — the only surviving use of the old hash formula (the new file's V2
    /// discriminant prevents any re-conversion, so leaving a stale legacy file
    /// is harmless, but reaping keeps `$GRIM_HOME` from accreting orphans).
    ///
    /// Idempotent: an already-absent legacy file is a silent no-op. A removal
    /// failure (e.g. a permission error) is swallowed deliberately — the
    /// relocation has already succeeded, so a failed reap must not fail the
    /// command; the worst case is a leftover stale file, never data loss.
    pub fn reap_legacy_project_state(grim_home: &Path, config_path: &Path) {
        let canonical = std::fs::canonicalize(config_path).unwrap_or_else(|_| config_path.to_path_buf());
        let legacy_path = Self::legacy_project_path(&grim_home.join("state"), &canonical);
        if let Err(e) = std::fs::remove_file(&legacy_path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(
                path = %legacy_path.display(),
                error = %e,
                "could not reap legacy project install-state file after relocation"
            );
        }
    }

    /// Persist install state with the project-scope `.grimoire/` lifecycle.
    ///
    /// `ConfigScope::Project`: ensure `.grimoire/` (+ self-managed gitignore),
    /// save, then reap the pre-relocation legacy state file — but ONLY when the
    /// V1→V2 migration was not lossy (a lossy migration keeps the legacy file as
    /// the sole recovery breadcrumb). `ConfigScope::Global`: save only.
    ///
    /// Single seam for every install-state write (3 CLI commands + TUI) so the
    /// lossy-migration reap guard can never diverge across call sites.
    ///
    /// # Errors
    ///
    /// [`PersistError::EnsureDir`] when creating `.grimoire/` (or its
    /// gitignore) fails; [`PersistError::Save`] when the write of the state
    /// file or the settings store fails. A reap failure is intentionally never
    /// surfaced — the relocation already succeeded, so a stale legacy file is
    /// the worst case.
    pub fn persist(
        &self,
        scope: ConfigScope,
        workspace: &Path,
        grim_home: &Path,
        config_path: &Path,
    ) -> Result<(), PersistError> {
        if scope == ConfigScope::Project {
            Self::ensure_project_state_dir(workspace).map_err(|source| PersistError::EnsureDir {
                path: workspace.to_path_buf(),
                source,
            })?;
        }
        // Held across the write: a status commit that reloads before it and
        // writes after it would drop this run's records. Past the wait the
        // write goes ahead unlocked, so a commit may delay a persist, never fail it.
        let _lock = self.save_lock();
        // The reap below is skipped when the V1→V2 conversion dropped any
        // output/record, keeping the legacy file as the sole recovery
        // breadcrumb. (`save` owns the `.v1.bak` snapshot — it is the one
        // chokepoint every write passes through.)
        let lossy = self.legacy_migration_lossy();
        self.write_files()
            .map_err(|(path, source)| PersistError::Save { path, source })?;
        if scope == ConfigScope::Project && !lossy {
            Self::reap_legacy_project_state(grim_home, config_path);
        }
        Ok(())
    }

    /// [`Self::save`] holding the state-file lock as [`Self::persist`] holds it,
    /// for a save that runs while a status commit may.
    ///
    /// # Errors
    ///
    /// Serialization or atomic-write I/O failure, as [`Self::save`].
    pub fn save_locked(&self) -> std::io::Result<()> {
        let _lock = self.save_lock();
        self.save()
    }

    /// The lock a save holds across its write, polled for up to
    /// `PERSIST_LOCK_WAIT`; `None` past it. A state file that is a link takes
    /// none: its sidecar would land beside the file the link names, outside
    /// the workspace when a repository carries the link.
    fn save_lock(&self) -> Option<AdvisoryFileLock> {
        if std::fs::symlink_metadata(&self.path).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return None;
        }
        Self::lock_within(&self.path, PERSIST_LOCK_WAIT)
    }

    /// The state-file lock at `path`, polled while another holder keeps it, for
    /// up to `wait`. `None` past the wait or on any other failure.
    fn lock_within(path: &Path, wait: Duration) -> Option<AdvisoryFileLock> {
        let started = Instant::now();
        loop {
            match AdvisoryFileLock::try_acquire(path) {
                Ok(lock) => return Some(lock),
                Err(e) if matches!(e.kind, LockErrorKind::Locked) && started.elapsed() < wait => {
                    // shortcut: blocks the calling thread while a status commit holds
                    // the lock, move to spawn_blocking if a commit ever holds it longer.
                    std::thread::sleep(LOCK_POLL);
                }
                Err(_) => return None,
            }
        }
    }

    /// Write records a caller proved in memory, each only while its node is
    /// unchanged since the proof: the same record (or still none), an evidence
    /// pin the reader `evidence` builds still names, and present outputs that
    /// still hash to the record, at least one for a node with no record. The
    /// state-file lock is taken with `try_acquire` and held only to reload,
    /// re-check and write the state file; `evidence` is called again after it
    /// is taken. The config lock is never taken and the settings store never written.
    ///
    /// Nothing proven touches nothing. Contention, an I/O failure, a read-only
    /// directory, or a `.grimoire` or state file that is a link or resolves
    /// outside the workspace skips the commit, and the caller reports from memory.
    pub(crate) fn commit_proven<E: Fn(&NodeKey) -> Option<LockedSource>>(
        scope: ConfigScope,
        roots: &AnchorRoots,
        config_path: &Path,
        proven: &[ProvenRecord],
        evidence: impl Fn() -> E,
    ) -> CommitOutcome {
        if proven.is_empty() {
            return CommitOutcome::Written(0);
        }
        match Self::commit_checked(scope, roots, config_path, proven, evidence) {
            Ok(written) => CommitOutcome::Written(written),
            Err(cause) => CommitOutcome::Skipped(cause),
        }
    }

    /// [`Self::commit_proven`] for a non-empty `proven`.
    fn commit_checked<E: Fn(&NodeKey) -> Option<LockedSource>>(
        scope: ConfigScope,
        roots: &AnchorRoots,
        config_path: &Path,
        proven: &[ProvenRecord],
        evidence: impl Fn() -> E,
    ) -> Result<usize, SkipCause> {
        let path = match scope {
            ConfigScope::Project => Self::project_state_path(&roots.workspace),
            ConfigScope::Global => Self::global_path(&roots.grim_home.join("state")),
        };
        // A commit that writes nothing creates nothing: with no `.grimoire/`
        // yet, re-check before creating it, and again under the lock.
        if scope == ConfigScope::Project
            && std::fs::symlink_metadata(roots.workspace.join(".grimoire"))
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        {
            let now = Self::reload(scope, roots, config_path, &path)?;
            if surviving(&now, proven, roots, &evidence()).is_empty() {
                return Ok(0);
            }
        }
        Self::ready_commit_dir(scope, &roots.workspace, &path)?;
        let _lock = AdvisoryFileLock::try_acquire(&path).map_err(|e| match e.kind {
            LockErrorKind::Locked => SkipCause::Contended,
            LockErrorKind::Io(io) => skip_cause(&io),
            _ => SkipCause::Io,
        })?;
        let mut fresh = Self::reload(scope, roots, config_path, &path)?;
        // Read again under the lock, so the re-check never reuses the pre-check's evidence.
        let survivors = surviving(&fresh, proven, roots, &evidence());
        let written = survivors.len();
        for record in survivors {
            fresh.record(record.clone());
        }
        if written > 0 {
            fresh.write_state_file().map_err(|(_, e)| skip_cause(&e))?;
        }
        Ok(written)
    }

    /// The state a commit re-checks against, read from `path`'s scope.
    fn reload(
        scope: ConfigScope,
        roots: &AnchorRoots,
        config_path: &Path,
        path: &Path,
    ) -> Result<InstallState, SkipCause> {
        match scope {
            ConfigScope::Project => Self::read_project(&roots.workspace, &roots.grim_home, config_path),
            ConfigScope::Global => Self::read_global(path, roots),
        }
        .map(|read| read.adopt())
        .map_err(|e| skip_cause(&e))
    }

    /// Ready the directory a commit writes into, refusing a link: create a
    /// missing `.grimoire/` with its gitignore, never follow one that is a link.
    fn ready_commit_dir(scope: ConfigScope, workspace: &Path, path: &Path) -> Result<(), SkipCause> {
        if scope == ConfigScope::Project {
            let dir = workspace.join(".grimoire");
            match std::fs::symlink_metadata(&dir) {
                Ok(meta) if meta.file_type().is_symlink() => return Err(SkipCause::LinkedOrOutside),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    Self::ensure_project_state_dir(workspace).map_err(|e| skip_cause(&e))?;
                }
                Err(e) => return Err(skip_cause(&e)),
            }
            // A Windows junction is no symlink here, so judge where the directory resolves.
            let resolved = dunce::canonicalize(&dir).map_err(|e| skip_cause(&e))?;
            let root = dunce::canonicalize(workspace).map_err(|e| skip_cause(&e))?;
            if !resolved.starts_with(&root) {
                return Err(SkipCause::LinkedOrOutside);
            }
        } else if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| skip_cause(&e))?;
        }
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_symlink() => Err(SkipCause::LinkedOrOutside),
            Ok(_) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(skip_cause(&e)),
        }
    }

    /// Copy the pre-migration state file to `<file>.v1.bak` before a lossy
    /// V1→V2 write overwrites it.
    ///
    /// A lossy conversion dropped records/outputs that exist in no other
    /// place. Project scope already had a recovery breadcrumb — the legacy
    /// `projects/<sha>.json` the reap guard leaves alone — but a **global**
    /// V1 file *is* [`Self::path`], so the save destroyed the only copy of
    /// exactly what the per-record warnings said had been lost. (Project scope
    /// hits the same hole when the V1 document sits at the new path already.)
    ///
    /// Written with `create_new`, so the first snapshot always wins: a later
    /// `persist` in the same run — `grim update` persists more than once —
    /// would otherwise write the already-converted V2 bytes over it. An
    /// absent file (project scope reading from the legacy path) is nothing to
    /// preserve.
    ///
    /// Best-effort: a failure warns and the save proceeds. Refusing to persist
    /// would leave freshly-installed artifacts unrecorded, which is the worse
    /// outcome.
    fn snapshot_lossy_migration(path: &Path) {
        let Some(name) = path.file_name() else { return };
        let mut backup_name = name.to_os_string();
        backup_name.push(".v1.bak");
        let backup = path.with_file_name(backup_name);

        let snapshot = || -> std::io::Result<bool> {
            let bytes = match crate::store::read_regular(path) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
                Err(e) => return Err(e),
            };
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&backup) {
                Ok(mut file) => {
                    use std::io::Write as _;
                    file.write_all(&bytes)?;
                    Ok(true)
                }
                // A snapshot is already there and it holds the pre-migration
                // bytes; this one would not. Keep the older, better copy.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
                Err(e) => Err(e),
            }
        };

        match snapshot() {
            Ok(true) => tracing::warn!(
                backup = %backup.display(),
                "install-state migration dropped records; the original file was kept at this path"
            ),
            Ok(false) => {}
            Err(e) => tracing::warn!(
                path = %path.display(),
                error = %e,
                "could not keep a copy of the install state before a lossy migration write"
            ),
        }
    }
}

/// The skip cause an I/O failure of a commit maps to.
fn skip_cause(error: &io::Error) -> SkipCause {
    tracing::debug!(error = %error, "install-state commit skipped");
    match error.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => SkipCause::ReadOnly,
        _ => SkipCause::Io,
    }
}

/// Whether a commit may write `record`: an adoption candidate's kind, never a dev record.
fn adoptable(record: &InstallRecord) -> bool {
    !record.dev
        && matches!(
            record.kind,
            ArtifactKind::Skill | ArtifactKind::Rule | ArtifactKind::Agent | ArtifactKind::Mcp
        )
}

/// The proven records a commit may write over `fresh`: an adoption candidate
/// whose node is unchanged since the proof.
fn surviving<'a>(
    fresh: &InstallState,
    proven: &'a [ProvenRecord],
    roots: &AnchorRoots,
    evidence_now: &impl Fn(&NodeKey) -> Option<LockedSource>,
) -> Vec<&'a InstallRecord> {
    proven
        .iter()
        .filter(|item| {
            let record = &item.record;
            // A new record needs a present match: one whose outputs are all gone
            // was uninstalled after the proof, and writing it would resurrect it.
            adoptable(record)
                && fresh.get(record.kind, &record.name) == item.prior.as_ref()
                && evidence_now(&(record.kind, record.name.clone())).is_some_and(|pin| pin.eq_content(&record.source))
                && present_matches(record, roots).is_some_and(|present| present > 0 || item.prior.is_some())
        })
        .map(|item| &item.record)
        .collect()
}

/// How many outputs of `record` are present, `None` when a present one no
/// longer hashes to its recorded match. An absent output passes: it reads
/// `missing`, never as an edit the record hides.
fn present_matches(record: &InstallRecord, roots: &AnchorRoots) -> Option<usize> {
    let mut present = 0;
    for out in &record.outputs {
        match out.presence(record.kind, roots, Containment::Strict) {
            Ok(Presence::Absent) => {}
            Ok(Presence::Present)
                if out
                    .current_hash(record.kind, roots, Containment::Strict)
                    .is_ok_and(|hash| hash == out.content_hash) =>
            {
                present += 1;
            }
            Ok(Presence::Present | Presence::Unreadable(_)) | Err(_) => return None,
        }
    }
    Some(present)
}

/// The outputs `before` recorded that `after` no longer does — the set an
/// operation between the two snapshots **retired**.
///
/// The reversible config-registration seam ([`super::vendor::Vendor::sync_config`])
/// converges on post-mutation state, which cannot answer "what went away":
/// an uninstalled rule's record — and its name with it — is already gone by
/// the time the sync runs. Diffing the two snapshots answers it exactly, for
/// every operation shape, without a state-schema change: a dropped record, an
/// output reaped from a surviving record, and a re-install whose new version
/// dropped its support directory all surface here, and a pure install
/// surfaces nothing.
///
/// An output is retired when the post-state's record for the same
/// `(kind, name)` does not hold it **verbatim**. A re-install at a new pin
/// therefore reports the old output as retired even though the client still
/// has one; consumers that care must intersect with what the new state wants
/// (see [`super::claude_config`]).
pub fn retired_outputs(before: &InstallState, after: &InstallState) -> Vec<ClientOutput> {
    before
        .iter_records()
        // A settings output feeds no vendor sync: the settings phase owns its file.
        .filter(|rec| rec.kind != ArtifactKind::Settings)
        .flat_map(|rec| {
            let survivor = after.get(rec.kind, &rec.name);
            rec.outputs
                .iter()
                .filter(move |out| !survivor.is_some_and(|now| now.outputs.contains(out)))
        })
        .cloned()
        .collect()
}

/// The clients whose vendor config must be converged after an operation:
/// everything `selected` for the run, plus every client an output in
/// `retired` names.
///
/// `selected` alone is not that set. A recorded client outside the run's
/// `--client` selection can still lose an output — `installer`'s
/// `preserved_recorded_clients` carries one along on a pin change, and
/// `update`'s prune / dropped-client reap act on clients the run never
/// targeted. Whether that matters is a per-vendor question, but the removal
/// side has **no convergence**: nothing re-checks a missed deregistration on
/// a later run, and `retired` is per-operation, so a re-run finds nothing to
/// retire. A client left out here keeps its stale registration forever.
///
/// Order is `selected` first, then first-appearance order of the retired
/// additions, so the sync order stays stable. An unparsable/legacy client
/// string is skipped — it names no vendor to sync.
pub fn sync_client_set(selected: &[ClientTarget], retired: &[ClientOutput]) -> Vec<ClientTarget> {
    let mut set = selected.to_vec();
    for client in retired.iter().filter_map(|out| out.client.parse::<ClientTarget>().ok()) {
        if !set.contains(&client) {
            set.push(client);
        }
    }
    set
}

/// Failure persisting install state through [`InstallState::persist`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PersistError {
    /// Creating the project `.grimoire/` directory (or its gitignore) failed.
    #[error("failed to create install-state directory {path}")]
    EnsureDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The write of the state file or the settings store failed.
    #[error("failed to save install state {path}")]
    Save {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Convert V1 wire records into V2 in-memory [`InstallRecord`]s, anchoring
/// every absolute target against `roots` for `scope`. `content_hash` is
/// carried through UNCHANGED so the drift baseline survives the migration.
///
/// Returns the converted records and a lossy flag: `true` when any output
/// or whole record was dropped (unanchorable). A lossy conversion must NOT
/// reap the legacy file — it is the only surviving record of what was lost.
///
/// Per §5 of the migration design:
/// - an empty `clients` list synthesizes one `claude` output from the
///   denormalized top-level `target`/`content_hash`;
/// - each output whose absolute target classifies under no known anchor is
///   dropped after a `tracing::warn!` (never fabricated, never panics);
/// - an output whose `support_dir` is `Some(_)` but fails to anchor is
///   dropped WHOLE (not just its support dir): the stored `content_hash`
///   covered the combined index + support-dir footprint, so keeping the
///   output with a target-only footprint would permanently report the rule
///   as `modified` (false drift). Dropping the whole output is honest — the
///   record is then dropped too if it was the only output;
/// - a record left with zero anchorable outputs is dropped after a warning;
/// - when a **non-empty** V1 file yields **zero** anchorable records (all
///   dropped), a single summary `tracing::warn!` is emitted so the
///   drift-baseline-reset / empty-outcome is visible in logs.
///
/// **Lazy rebuild intentionally omitted.** The design considered re-hashing
/// current on-disk bytes as a fallback when all records are unanchorable.
/// That was rejected as unsafe: it silently resets the drift baseline
/// (user-edited files would appear "clean"), produces no record of the
/// reset, and is indistinguishable from a fresh install in the state file.
/// Callers that need a clean slate should delete `.grimoire/state.json` and
/// re-run `grim install`.
fn convert_v1_records(
    records: Vec<InstallRecordV1>,
    scope: ConfigScope,
    roots: &AnchorRoots,
) -> (Vec<InstallRecord>, bool) {
    let had_records = !records.is_empty();
    let mut lossy = false;
    let mut converted = Vec::with_capacity(records.len());
    for v1 in records {
        // `clients.is_empty() ? [synth claude] : clients` — the denormalized
        // top-level fields are the source only for the earliest V1 files.
        let raw_outputs: Vec<ClientRecordV1> = if v1.clients.is_empty() {
            vec![ClientRecordV1 {
                client: "claude".to_string(),
                target: v1.target.clone(),
                content_hash: v1.content_hash.clone(),
                support_dir: None,
            }]
        } else {
            v1.clients
        };

        let mut outputs = Vec::with_capacity(raw_outputs.len());
        for out in raw_outputs {
            // A client string that does not name a supported target cannot be
            // anchored (the candidate-anchor set is keyed on the target), so
            // drop it the same way as an unanchorable path.
            let Ok(client_target) = ClientTarget::from_str(&out.client) else {
                tracing::warn!(client = %out.client, name = %v1.name, "skipping unknown client in legacy install state");
                lossy = true;
                continue;
            };
            let target = match AnchoredPath::from_target(&out.target, scope, client_target, v1.kind, roots) {
                Ok(anchored) => anchored,
                Err(err) => {
                    tracing::warn!(path = %out.target.display(), error = %err, "skipping unanchorable target in legacy install state");
                    lossy = true;
                    continue;
                }
            };
            // A `support_dir` that fails to anchor cannot be dropped in
            // isolation: the stored `content_hash` covered the combined
            // index + support-dir footprint, so keeping a target-only output
            // would make `current_hash` (target-only) never match — the rule
            // would be reported `modified` forever (false drift). Drop the
            // WHOLE output instead; honest loss beats a permanently-wrong
            // baseline. (A `support_dir: None` output is unaffected.)
            let support_dir = match out.support_dir {
                Some(dir) => match AnchoredPath::from_target(&dir, scope, client_target, v1.kind, roots) {
                    Ok(anchored) => Some(anchored),
                    Err(err) => {
                        tracing::warn!(path = %dir.display(), error = %err, "dropping legacy output whose support dir is unanchorable (combined content_hash would never match a target-only footprint)");
                        lossy = true;
                        continue;
                    }
                },
                None => None,
            };
            outputs.push(ClientOutput {
                client: out.client,
                target,
                content_hash: out.content_hash,
                support_dir,
                entry: None,
                adopted: false,
                element: None,
            });
        }

        if outputs.is_empty() {
            tracing::warn!(name = %v1.name, "dropping legacy install record with no anchorable outputs");
            lossy = true;
            continue;
        }
        converted.push(InstallRecord {
            kind: v1.kind,
            name: v1.name,
            source: crate::lock::locked_source::LockedSource::Registry(v1.pinned),
            dev: false,
            outputs,
        });
    }

    // Emit a single summary warning when a non-empty V1 file produced no
    // anchorable records at all. Individual per-record warnings have already
    // fired above; this summary makes the empty-outcome visible at a glance
    // (e.g. when tailing logs or filtering for WARN-level messages).
    if had_records && converted.is_empty() {
        tracing::warn!(
            "all records from legacy V1 install state were unanchorable and dropped; \
             the resulting state is empty (drift baseline reset). \
             Run install again in this scope to rebuild."
        );
    }

    (converted, lossy)
}

/// Stands in for a real descriptor where only the vendor's member pointer is
/// wanted: a vendor renders this plain stdio shape without a skip or a warning.
const MCP_POINTER_PROBE: &str = "description = \"probe\"\n[server]\ntransport = \"stdio\"\ncommand = \"probe\"\n";

/// Drop every output its record's kind may not legally address, warning once
/// per output, and return whether anything was dropped, with the outputs
/// [`is_in_another_runs_file`] set aside. The record stays: a zero-output record
/// is sound.
///
/// A state file can arrive with a `git clone`, and every consumer acts on the
/// `target` and `entry` it reads back (`adr_settings_artifact_kind.md`,
/// Decision 6).
fn drop_illegal_outputs(
    records: &mut [InstallRecord],
    scope: ConfigScope,
    roots: &AnchorRoots,
) -> (bool, WithheldOutputs) {
    let mut dropped = false;
    let mut withheld = WithheldOutputs::new();
    for record in records {
        let (kind, name) = (record.kind, record.name.as_str());
        let mut aside = Vec::new();
        record.outputs.retain(|out| {
            if output_is_legal(out, kind, name, scope, roots) {
                return true;
            }
            if is_in_another_runs_file(out, kind, name, scope, roots) {
                aside.push(out.clone());
                return false;
            }
            dropped = true;
            tracing::warn!(
                "dropped a recorded output of {kind} '{}': {} at {}/{} is not a surface a {kind} may address",
                shown(name),
                shown(&out.client),
                out.target.anchor,
                shown(&out.target.relative),
            );
            false
        });
        if !aside.is_empty() {
            tracing::warn!(
                "set aside {} recorded output(s) of {kind} '{}': they sit in a file this run does not resolve, and return on a run that does",
                aside.len(),
                shown(name),
            );
            withheld.insert((kind, name.to_string()), aside);
        }
    }
    (dropped, withheld)
}

/// Set aside every settings output in `records`, whose file may be a
/// repository's: a matching hash lets a consumer change or remove a value. The
/// records stay, and the next save keeps the outputs for a home that can judge them.
fn withhold_settings_outputs(records: &mut RecordMap, withheld: &mut WithheldOutputs) {
    for record in records
        .values_mut()
        .filter(|record| record.kind == ArtifactKind::Settings)
    {
        let outputs = std::mem::take(&mut record.outputs);
        let aside = withheld.entry((record.kind, record.name.clone())).or_default();
        aside.extend(outputs);
    }
}

/// `out` is a piece of a key its client lists, in a file this run does not
/// resolve: the client has no settings file on this host, or
/// `$OPENCODE_CONFIG` renamed OpenCode's, and a stored name cannot be told
/// from a forged one.
///
/// Such an output stays recorded and unread. Visible, it would resolve to a
/// file grim never wrote, where a matching hash lets a consumer change a
/// value. Dropped, the next save would lose it for good.
fn is_in_another_runs_file(
    out: &ClientOutput,
    kind: ArtifactKind,
    name: &str,
    scope: ConfigScope,
    roots: &AnchorRoots,
) -> bool {
    if kind != ArtifactKind::Settings
        || out.support_dir.is_some()
        || !is_normal_remainder(name)
        || !is_normal_remainder(&out.target.relative)
    {
        return false;
    }
    let Ok(client) = ClientTarget::from_str(&out.client) else {
        return false;
    };
    candidate_anchors(scope, client, kind).contains(&out.target.anchor)
        && settings_row_of(out, client, name).is_some()
        && file_is_elsewhere(out, client, settings_file_anchored(client, scope, roots).as_ref())
}

/// Whether `out`'s file is one this run cannot judge, given the file `here`
/// it resolves for `client`. Only OpenCode's file takes its name from a
/// variable, so only a sibling name at its root can be another run's.
fn file_is_elsewhere(out: &ClientOutput, client: ClientTarget, here: Option<&AnchoredPath>) -> bool {
    match here {
        None => true,
        Some(_) => client == ClientTarget::OpenCode && Path::new(&out.target.relative).components().count() == 1,
    }
}

/// Drop every settings record from a project state file, warning once per
/// record.
///
/// `git pull` can replace a gitignored state file, and a matching record lets
/// grim change or remove a value without `--force`, so these records are only
/// ever read from the store (`adr_settings_artifact_kind.md`, Decision 6). This
/// is not lossy: no grim writes the kind to a project state file.
fn discard_settings_records(records: &mut Vec<InstallRecord>, path: &Path) {
    records.retain(|record| {
        let foreign = record.kind == ArtifactKind::Settings;
        if foreign {
            tracing::warn!(
                "discarded settings record '{}' from {}: a project state file cannot carry one",
                shown(&record.name),
                path.display()
            );
        }
        !foreign
    });
}

/// Drop every mod record from a state file of either scope, warning once per
/// record: mod records live only in the mod store (`mod_store.rs`), and a state
/// file a `git pull` replaced must not supply a record the integrity gate trusts.
fn discard_mod_records(records: &mut Vec<InstallRecord>, path: &Path) {
    records.retain(|record| {
        let foreign = record.kind == ArtifactKind::Mod;
        if foreign {
            tracing::warn!(
                "discarded mod record '{}' from {}: a state file cannot carry one",
                shown(&record.name),
                path.display()
            );
        }
        !foreign
    });
}

/// State-file text for a terminal, bounded and escaped for the reasons
/// [`InstallState::invalid_state_data`] gives.
fn shown(text: &str) -> String {
    text.chars().take(128).collect::<String>().escape_debug().to_string()
}

/// Whether `out` is a surface `client` gives `kind`, read from the kind's
/// anchor table and the vendor's own paths, never from the path alone: vendor
/// files overlap, so one file is legal for one kind and client and not another.
fn output_is_legal(
    out: &ClientOutput,
    kind: ArtifactKind,
    name: &str,
    scope: ConfigScope,
    roots: &AnchorRoots,
) -> bool {
    // The containment guard owns these: its refusal is a frozen exit code, and
    // dropping the output here would turn that refusal into a quiet success.
    let mut recorded = std::iter::once(&out.target).chain(&out.support_dir);
    if recorded.any(|path| !is_normal_remainder(&path.relative)) {
        return true;
    }
    let Ok(client) = ClientTarget::from_str(&out.client) else {
        return false;
    };
    if !is_normal_remainder(name) || !candidate_anchors(scope, client, kind).contains(&out.target.anchor) {
        return false;
    }
    // Reached at global only, with every project anchor always resolvable: a
    // root this host lacks cannot act, and the host that has it keeps the output.
    if out.target.anchor.root(roots).is_none() {
        return true;
    }
    if !client_supports_kind(client, kind, &roots.workspace, scope)
        || (kind != ArtifactKind::Settings && out.entry.is_some() != (kind == ArtifactKind::Mcp))
        || !support_dir_is_legal(out, kind, name)
    {
        return false;
    }
    match kind {
        ArtifactKind::Skill | ArtifactKind::Rule | ArtifactKind::Agent => {
            is_file_surface(&out.target, client, kind, name, scope, roots)
        }
        ArtifactKind::Mcp => is_own_mcp_member(out, client, name, scope, roots),
        ArtifactKind::Hook => is_hook_payload(&out.target, name, scope),
        ArtifactKind::Settings => is_settings_piece(out, client, name, scope, roots),
        ArtifactKind::Bundle | ArtifactKind::Mod => false,
    }
}

/// The non-empty, `Normal`-only remainder `AnchoredPath::resolve` accepts.
fn is_normal_remainder(relative: &str) -> bool {
    let normal = |component| matches!(component, std::path::Component::Normal(_));
    !relative.is_empty() && Path::new(relative).components().all(normal)
}

/// A support directory is a rule's, and only the sibling named after it.
fn support_dir_is_legal(out: &ClientOutput, kind: ArtifactKind, name: &str) -> bool {
    out.support_dir.as_ref().is_none_or(|dir| {
        let sibling = Path::new(&out.target.relative).with_file_name(name);
        kind == ArtifactKind::Rule && dir.anchor == out.target.anchor && Path::new(&dir.relative) == sibling
    })
}

fn is_file_surface(
    target: &AnchoredPath,
    client: ClientTarget,
    kind: ArtifactKind,
    name: &str,
    scope: ConfigScope,
    roots: &AnchorRoots,
) -> bool {
    let mut surfaces = vec![client.path_for(&roots.workspace, scope, kind, name)];
    if kind == ArtifactKind::Skill && client.vendor().pool_capable() {
        surfaces.push(ClientTarget::Agents.path_for(&roots.workspace, scope, kind, name));
    }
    // The fallback with no vendor root, and a retired global layout whose
    // records the reaper still has to find: the workspace shape under `$GRIM_HOME`.
    if scope == ConfigScope::Global {
        surfaces.push(client.path_for(&roots.grim_home, ConfigScope::Project, kind, name));
    }
    surfaces.iter().any(
        |path| match AnchoredPath::from_target(path, scope, client, kind, roots) {
            Ok(surface) => surface == *target,
            // Same doctrine as `output_at_current_layout`: a global layout that
            // cannot be computed counts as current. Project roots always anchor.
            Err(_) => scope == ConfigScope::Global,
        },
    )
}

/// The output is `name`'s member in a config file of `client`'s, never a
/// sibling key of a settings file the vendor shares with the user.
fn is_own_mcp_member(
    out: &ClientOutput,
    client: ClientTarget,
    name: &str,
    scope: ConfigScope,
    roots: &AnchorRoots,
) -> bool {
    let Some(pointer) = out.entry.as_deref() else {
        return false;
    };
    let vendor = client.vendor();
    vendor.mcp_config_paths(&roots.workspace, scope).iter().any(|path| {
        // A vendor variable can repoint a global file between runs, and
        // `prefer_jsonc` picks by what is on disk now, so neither binds a record.
        // The other spelling binds only a client that picks one: for the rest it
        // names a file no harness reads.
        let same_file = scope == ConfigScope::Global
            || out.target.lexical(roots).is_some_and(|here| {
                if picks_json_spelling_on_disk(client) {
                    json_spelling(&here) == json_spelling(path)
                } else {
                    here == *path
                }
            });
        same_file && mcp_member_pointer(client, scope, path, name).is_some_and(|own| own == pointer)
    })
}

/// The pointer at which `client` writes MCP server `name` into its config
/// file `path`; `None` where the vendor declines a plain stdio server there.
pub(crate) fn mcp_member_pointer(client: ClientTarget, scope: ConfigScope, path: &Path, name: &str) -> Option<String> {
    let (probe, _) = McpDescriptor::from_toml_str_with_requires(MCP_POINTER_PROBE).ok()?;
    let (pointer, _) = client.vendor().mcp_entry_for(scope, path, name, &probe)?;
    Some(pointer)
}

fn json_spelling(path: &Path) -> PathBuf {
    if path.extension().is_some_and(|ext| ext == "jsonc") {
        path.with_extension("json")
    } else {
        path.to_path_buf()
    }
}

/// The output is a piece of a key `client` lists, in the file that key lives
/// in, with an element on a set row and nowhere else.
///
/// Project records never get here: a state file's are discarded first, and the
/// store's merge after this rule.
fn is_settings_piece(
    out: &ClientOutput,
    client: ClientTarget,
    name: &str,
    scope: ConfigScope,
    roots: &AnchorRoots,
) -> bool {
    let Some(row) = settings_row_of(out, client, name) else {
        return false;
    };
    row.merge == MergeClass::OwnFile
        || settings_file_anchored(client, scope, roots)
            .is_some_and(|here| is_settings_file(client, &out.target.relative, &here.relative))
}

/// The row `out` is a piece of, when its shape fits that row: an element on a
/// set row and nowhere else, and an own file only at its binding's name.
fn settings_row_of(out: &ClientOutput, client: ClientTarget, name: &str) -> Option<&'static SettingsField> {
    let row = settings_row(client.vendor().settings_fields(), out.entry.as_deref())?;
    // `GrimHome` only closes the anchor table: no harness reads a file there.
    let fits = out.target.anchor != PathAnchor::GrimHome
        && out.element.is_some() == (row.merge == MergeClass::Set)
        && (row.merge != MergeClass::OwnFile || out.target.relative == own_file_relative(name));
    fits.then_some(row)
}

/// The file `client` takes settings in at `scope` on this host, anchored as an
/// install records it; `None` where it has none here.
fn settings_file_anchored(client: ClientTarget, scope: ConfigScope, roots: &AnchorRoots) -> Option<AnchoredPath> {
    let file = super::settings_phase::settings_file_here(client, &roots.workspace, scope).ok()?;
    AnchoredPath::from_target(&file, scope, client, ArtifactKind::Settings, roots).ok()
}

/// The row `entry` addresses: a pointer's, or with none the row owning a file.
fn settings_row<'f>(fields: &'f [SettingsField], entry: Option<&str>) -> Option<&'f SettingsField> {
    let Some(pointer) = entry else {
        return fields.iter().find(|row| row.merge == MergeClass::OwnFile);
    };
    let path = json_splice::split_pointer_path(pointer)?;
    fields.iter().find(|row| row_spells(row, &path))
}

/// `path` is `row`'s pointer, where an angle-bracketed segment stands for one
/// map key, one of `map_keys` when the row closes them.
fn row_spells(row: &SettingsField, path: &[String]) -> bool {
    // The own-file row is no pointer.
    let Some(pointer) = row.pointer.strip_prefix('/') else {
        return false;
    };
    let segments: Vec<&str> = pointer.split('/').collect();
    segments.len() == path.len()
        && segments.iter().zip(path).all(|(segment, key)| {
            if segment.starts_with('<') {
                row.map_keys.is_none_or(|keys| keys.contains(&key.as_str()))
            } else {
                *segment == key
            }
        })
}

/// `relative` is the file `here` names below its anchor, in either JSON
/// spelling only where `client` picks one by what is on disk now. The anchor
/// is not compared: a variable or Cursor's existing-file order moves the file
/// between roots.
fn is_settings_file(client: ClientTarget, relative: &str, here: &str) -> bool {
    if picks_json_spelling_on_disk(client) {
        json_spelling(Path::new(relative)) == json_spelling(Path::new(here))
    } else {
        Path::new(relative) == Path::new(here)
    }
}

/// OpenCode and Amp edit `.jsonc` when it exists and Kilo `kilo.json` when
/// only it exists, so a user's rename moves their recorded file. Every other
/// client reads one name, and a record spelled otherwise names a file no
/// harness reads.
fn picks_json_spelling_on_disk(client: ClientTarget) -> bool {
    matches!(client, ClientTarget::OpenCode | ClientTarget::Amp | ClientTarget::Kilo)
}

/// A hook payload sits on grim's own layout. The key is checked for shape, not
/// equality: a moved workspace keeps its record, and the reaper needs the
/// pre-relocation `.grimoire/hooks/<name>` to find that tree.
fn is_hook_payload(target: &AnchoredPath, name: &str, scope: ConfigScope) -> bool {
    match (scope, target.anchor) {
        (ConfigScope::Global, PathAnchor::GrimHome) => target.relative == payload_relative(RootScope::Global, name),
        (ConfigScope::Project, PathAnchor::Workspace) => target.relative == format!(".grimoire/hooks/{name}"),
        (ConfigScope::Project, PathAnchor::GrimHome) => target
            .relative
            .strip_prefix(&format!("{HOOKS_DIR}/{PAYLOAD_DIR}/"))
            .and_then(|rest| rest.strip_suffix(&format!("/{name}")))
            .is_some_and(|key| key.len() == 64 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::path_anchor::{AnchoredPath, PathAnchor};
    use crate::oci::{Algorithm, Identifier};

    // ── Shared test helpers ─────────────────────────────────────────────────

    /// Build a deterministic `PinnedIdentifier` for `(repo, byte)`.
    fn pinned(repo: &str, byte: char) -> PinnedIdentifier {
        let id = Identifier::new_registry(repo, "localhost:5000")
            .clone_with_digest(Digest::Sha256(std::iter::repeat_n(byte, 64).collect()));
        PinnedIdentifier::try_from(id).unwrap()
    }

    /// Build a `ClientOutput` with a `Workspace`-anchored target.
    fn client_output_workspace(client: &str, name: &str, kind: ArtifactKind) -> ClientOutput {
        ClientOutput {
            client: client.to_string(),
            target: AnchoredPath {
                anchor: PathAnchor::Workspace,
                relative: format!(".claude/{}/{name}", kind.subdir()),
            },
            content_hash: Algorithm::Sha256.hash(name.as_bytes()),
            support_dir: None,
            entry: None,
            adopted: false,
            element: None,
        }
    }

    /// `adopted` is additive: absent reads as `false`, and `false` is never
    /// written. Both this struct and `RawInstallRecord` are
    /// `deny_unknown_fields`, so an always-emitted `"adopted": false` would
    /// make every state file written by this grim unreadable by an older one.
    #[test]
    fn adopted_defaults_to_false_and_only_serializes_when_true() {
        let without = r#"{"client":"claude","target":{"anchor":"workspace","relative":".mcp.json"},"content_hash":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","entry":"/mcpServers/x"}"#;
        let parsed: ClientOutput = serde_json::from_str(without).expect("absent `adopted` must parse");
        assert!(!parsed.adopted);
        assert!(
            !serde_json::to_string(&parsed).unwrap().contains("adopted"),
            "a false `adopted` must not reach the wire"
        );

        let adopted = ClientOutput {
            adopted: true,
            ..parsed
        };
        let json = serde_json::to_string(&adopted).unwrap();
        assert!(json.contains(r#""adopted":true"#), "{json}");
        assert!(serde_json::from_str::<ClientOutput>(&json).unwrap().adopted);
    }

    /// `RawInstallRecord` carries `#[serde(deny_unknown_fields)]`, so serde
    /// echoes a hostile **field name** from the same `state.json` the anchor
    /// tag comes from — one struct away from the escape already applied there.
    /// The message reaches a terminal via `tracing::error!("{err:#}")`.
    ///
    /// `deny_unknown_fields` stays: it is the fail-closed guard, and this test
    /// depends on it firing.
    #[test]
    fn a_hostile_field_name_in_state_json_is_escaped_and_bounded() {
        let msg = |field: &str| {
            let json = format!(r#"{{"version":2,"records":[{{"{field}":1,"kind":"skill","name":"n","outputs":[]}}]}}"#);
            InstallState::records_from_bytes(json.as_bytes(), std::path::Path::new("/s.json"), None)
                .expect_err("an unknown field must be refused")
                .to_string()
        };

        // ESC and U+202E together — U+202E is not `char::is_control`. Written
        // as JSON `\u` escapes: a raw control byte inside a JSON string is not
        // valid JSON, so serde decodes these into the real code points.
        let hostile = msg(r"\u001b[2J\u202Eevil");
        assert!(
            !hostile.contains('\u{1b}'),
            "raw ESC must not reach the terminal: {hostile:?}"
        );
        assert!(
            !hostile.contains('\u{202e}'),
            "raw U+202E must not reach the terminal: {hostile:?}"
        );

        // Bounded independently of the escaping, as for the anchor tag.
        let long = msg(&"a".repeat(1024 * 1024));
        assert!(
            !long.contains(&"a".repeat(513)),
            "a 1 MiB field name must be truncated, not echoed whole (message is {} bytes)",
            long.len()
        );
    }

    #[test]
    fn active_outputs_keeps_agents_but_still_reconciles_every_real_client() {
        // `AgentsVendor::detect` is false at both scopes by design, so the
        // generic client can NEVER appear in the active set. Reconciling it
        // against detection would make a healthy install report `outputs: []`
        // and state `missing` the moment any real client showed up in the
        // workspace — the file is on disk and grim put it there.
        let outputs = vec![
            client_output_workspace("agents", "code-review", ArtifactKind::Skill),
            client_output_workspace("claude", "code-review", ArtifactKind::Skill),
            client_output_workspace("opencode", "code-review", ArtifactKind::Skill),
            client_output_workspace("not-a-client", "code-review", ArtifactKind::Skill),
        ];

        let kept: Vec<&str> = active_outputs(&outputs, &[ClientTarget::Claude])
            .map(|o| o.client.as_str())
            .collect();
        assert_eq!(
            kept,
            vec!["agents", "claude"],
            "the generic client survives detection; opencode is correctly reconciled away"
        );

        // The reconciliation this function exists for still works: an empty
        // active set drops every real client but keeps the generic one.
        let kept: Vec<&str> = active_outputs(&outputs, &[]).map(|o| o.client.as_str()).collect();
        assert_eq!(kept, vec!["agents"]);

        // An unparseable client name is still never active.
        let kept: Vec<&str> = active_outputs(&outputs, &ClientTarget::ALL)
            .map(|o| o.client.as_str())
            .collect();
        assert_eq!(kept, vec!["agents", "claude", "opencode"]);
    }

    /// Build a `ClientOutput` with a configurable anchor.
    fn client_output_anchored(client: &str, anchor: PathAnchor, relative: &str) -> ClientOutput {
        ClientOutput {
            client: client.to_string(),
            target: AnchoredPath {
                anchor,
                relative: relative.to_string(),
            },
            content_hash: Algorithm::Sha256.hash(relative.as_bytes()),
            support_dir: None,
            entry: None,
            adopted: false,
            element: None,
        }
    }

    /// Build an `InstallRecord` with one `claude` `Workspace`-anchored output.
    fn record(name: &str, kind: ArtifactKind) -> InstallRecord {
        InstallRecord {
            kind,
            name: name.to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned(name, 'a')),
            dev: false,
            outputs: vec![client_output_workspace("claude", name, kind)],
        }
    }

    // ── retired_outputs: what an operation removed ──────────────────────

    /// The four shapes `sync_config`'s removal side depends on. `retired_outputs`
    /// is the only thing that can answer "what went away" once a mutation has
    /// landed, so each shape is pinned here rather than only through its
    /// vendor consumer.
    #[test]
    fn retired_outputs_reports_every_shape_of_removal() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("state.json");

        // A record that is dropped whole (uninstall, or a pruned orphan).
        let dropped = record("dropped", ArtifactKind::Rule);
        // A record that survives while ONE of its outputs is reaped.
        let mut shrinking = record("shrinking", ArtifactKind::Skill);
        shrinking
            .outputs
            .push(client_output_workspace("opencode", "shrinking", ArtifactKind::Skill));
        // A record that survives while its output is REPLACED (a new pin, or a
        // version that dropped its support directory).
        let replaced = record("replaced", ArtifactKind::Rule);
        let mut rerecorded = replaced.clone();
        rerecorded.outputs[0].content_hash = Algorithm::Sha256.hash(b"v2");

        let mut before = InstallState::empty(&path);
        before.record(dropped.clone());
        before.record(shrinking.clone());
        before.record(replaced.clone());

        let mut after = InstallState::empty(&path);
        let mut kept = shrinking.clone();
        kept.outputs.retain(|o| o.client == "claude");
        after.record(kept);
        after.record(rerecorded);
        // …plus one record that is purely new: an install retires nothing.
        after.record(record("fresh", ArtifactKind::Skill));

        let retired = retired_outputs(&before, &after);

        assert_eq!(
            retired,
            // Record order is the state map's `(kind, name)` order.
            vec![
                shrinking.outputs[1].clone(),
                dropped.outputs[0].clone(),
                replaced.outputs[0].clone(),
            ],
            "a dropped record, a replaced output, and a reaped sibling are all retired; \
             a surviving verbatim output and a freshly added record are not"
        );

        assert!(
            retired_outputs(&after, &after).is_empty(),
            "an unchanged state retires nothing"
        );
    }

    /// A client can lose an output without being selected for the run
    /// (`preserved_recorded_clients` on a pin change, `update`'s prune and
    /// dropped-client reap), and the removal side never self-heals — so the
    /// sync set has to be the union, not the selection.
    #[test]
    fn sync_client_set_unions_every_retired_clients_vendor() {
        let unselected = client_output_workspace("opencode", "r", ArtifactKind::Rule);
        let selected = client_output_workspace("claude", "r", ArtifactKind::Rule);
        let mut legacy = unselected.clone();
        legacy.client = "no-such-client".to_string();

        assert_eq!(
            sync_client_set(&[ClientTarget::Claude], &[selected, unselected, legacy]),
            vec![ClientTarget::Claude, ClientTarget::OpenCode],
            "a retired output's client joins the set even when the run never selected it;              an already-selected one is not duplicated and an unparsable one names no vendor"
        );

        assert_eq!(
            sync_client_set(&[ClientTarget::Claude], &[]),
            vec![ClientTarget::Claude],
            "a pure install retires nothing and syncs exactly what it targeted"
        );
    }

    // ── Hook records on the wire (WP-J2) ────────────────────────────

    /// A hook record round-trips through `state.json` with the on-disk kind
    /// tag `"hook"` and **one output per arming client onto one shared payload
    /// directory** (S-003). Principle 9: the tag and the several-outputs-one-
    /// path shape are on-disk contracts — the reap-after-uninstall path and
    /// the prune refcount both key on them, so a change here is a breaking
    /// change, not a refactor.
    #[test]
    fn a_hook_record_round_trips_with_one_output_per_arming_client() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let payload = AnchoredPath {
            anchor: PathAnchor::GrimHome,
            relative: "hooks/shell-guard".to_string(),
        };
        let mut st = InstallState::empty(&path);
        st.record(InstallRecord {
            kind: ArtifactKind::Hook,
            name: "shell-guard".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("shell-guard", 'a')),
            dev: false,
            outputs: ["claude", "codex"]
                .into_iter()
                .map(|client| ClientOutput {
                    client: client.to_string(),
                    target: payload.clone(),
                    content_hash: Algorithm::Sha256.hash(b"payload"),
                    support_dir: None,
                    entry: None,
                    adopted: false,
                    element: None,
                })
                .collect(),
        });
        st.save().unwrap();

        let raw = std::fs::read_to_string(&path).unwrap();
        // The file is pretty-printed, so match the token pair rather than a
        // compact spelling.
        assert!(
            raw.contains(r#""kind""#) && raw.contains(r#""hook""#),
            "the frozen on-disk kind tag: {raw}"
        );
        assert!(raw.contains(r#""grim-home""#), "the frozen anchor tag: {raw}");

        let reloaded = InstallState::load(&path).unwrap();
        let got = reloaded.get(ArtifactKind::Hook, "shell-guard").expect("present");
        assert_eq!(got.kind, ArtifactKind::Hook);
        assert_eq!(got.outputs.len(), 2);
        assert!(
            got.outputs.iter().all(|o| o.target == payload),
            "the payload is client-independent — every output names the ONE directory"
        );
        assert!(
            got.outputs.iter().all(|o| o.entry.is_none() && o.support_dir.is_none()),
            "a hook payload is a plain directory: no config entry, no support dir"
        );
    }

    // ── F7: path hash constrained to SHA-256 on the wire ────────────────

    /// Contract test (design record F7): an install record's path `hash`
    /// must be SHA-256, mirroring the lock-tier `RawLockedArtifact` gate —
    /// packing only ever emits SHA-256, so a non-SHA-256 recorded hash can
    /// never verify. `validate_path_hash_algorithm` enforces this at parse.
    #[test]
    fn try_from_rejects_non_sha256_path_hash() {
        let json = format!(
            r#"{{"kind":"skill","name":"m","path":"./skills/m","hash":"sha512:{}","outputs":[]}}"#,
            "b".repeat(128)
        );
        assert!(
            serde_json::from_str::<InstallRecord>(&json).is_err(),
            "a non-SHA-256 path hash must be rejected"
        );
    }

    /// Regression lock: a `sha256:` path hash keeps parsing once F7 lands.
    #[test]
    fn try_from_accepts_sha256_path_hash() {
        let json = format!(
            r#"{{"kind":"skill","name":"m","path":"./skills/m","hash":"sha256:{}","outputs":[]}}"#,
            "b".repeat(64)
        );
        let record: InstallRecord = serde_json::from_str(&json).expect("a sha256 path hash must parse");
        assert_eq!(record.name, "m");
        assert_eq!(record.source.path().map(|p| p.as_str()), Some("./skills/m"));
    }

    // ── Ported tests (V2 API) ────────────────────────────────────────────────

    /// A V2 state with anchored `ClientOutput` records survives a full
    /// save/load round-trip with outputs intact.
    #[test]
    fn round_trips_through_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state/global.json");
        std::fs::create_dir_all(dir.path().join("state")).unwrap();
        let mut st = InstallState::load(&path).unwrap();
        assert!(st.get(ArtifactKind::Skill, "code-review").is_none());
        st.record(record("code-review", ArtifactKind::Skill));
        st.record(record("rust-style", ArtifactKind::Rule));
        st.save().unwrap();

        let reloaded = InstallState::load(&path).unwrap();
        let got = reloaded.get(ArtifactKind::Skill, "code-review").expect("present");
        assert_eq!(got.name, "code-review");
        assert_eq!(got.kind, ArtifactKind::Skill);
        // V2 records carry outputs, not a top-level target field
        assert!(!got.outputs.is_empty(), "outputs must be non-empty after round-trip");
        assert_eq!(got.outputs[0].client, "claude");
        assert!(reloaded.get(ArtifactKind::Rule, "rust-style").is_some());
    }

    /// Removing a record returns it; removing a second time is a no-op.
    #[test]
    fn remove_returns_record_then_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = InstallState::load(&dir.path().join("g.json")).unwrap();
        st.record(record("code-review", ArtifactKind::Skill));
        let dropped = st.remove(ArtifactKind::Skill, "code-review");
        assert_eq!(dropped.expect("present").name, "code-review");
        assert!(st.get(ArtifactKind::Skill, "code-review").is_none());
        assert!(
            st.remove(ArtifactKind::Skill, "code-review").is_none(),
            "removing again is a no-op"
        );
    }

    /// An absent state file yields an empty state, not an I/O error.
    #[test]
    fn absent_file_is_empty_not_error() {
        let dir = tempfile::tempdir().unwrap();
        let st = InstallState::load(&dir.path().join("nope.json")).unwrap();
        assert!(st.get(ArtifactKind::Skill, "x").is_none());
    }

    /// Every way out of [`Unadopted`] hands over the records the loader read,
    /// for both scopes.
    #[test]
    fn every_way_out_hands_over_the_records_it_read() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("ws");
        let grim_home = dir.path().join("home");
        let config_path = workspace.join("grimoire.toml");
        InstallState::ensure_project_state_dir(&workspace).unwrap();
        std::fs::create_dir_all(grim_home.join("state")).unwrap();
        let global_path = InstallState::global_path(&grim_home.join("state"));
        for path in [InstallState::project_state_path(&workspace), global_path.clone()] {
            let mut st = InstallState::empty(&path);
            st.record(record("code-review", ArtifactKind::Skill));
            st.save().unwrap();
        }
        let roots = AnchorRoots {
            workspace: workspace.clone(),
            grim_home: grim_home.clone(),
            ..Default::default()
        };
        let project = || InstallState::read_project(&workspace, &grim_home, &config_path).unwrap();
        let global = || InstallState::read_global(&global_path, &roots).unwrap();
        let reasons = [
            Exempt::InstallGate,
            Exempt::Browse,
            Exempt::HookRecords,
            Exempt::SettingsPreflight,
            Exempt::DevRecords,
            Exempt::CrossScopeShadow,
        ];
        for read in [&project as &dyn Fn() -> Unadopted, &global] {
            let mut handed = vec![read().adopt(), read().defer()];
            handed.extend(reasons.map(|why| read().exempt(why)));
            for state in handed {
                let names: Vec<_> = state.iter_records().map(|r| r.name.as_str()).collect();
                assert_eq!(names, ["code-review"]);
            }
        }
    }

    /// A state file of either scope never supplies a mod record: the mod store is
    /// their only home, so one found here (a replaced `state.json`) is dropped.
    #[test]
    fn a_mod_record_in_a_state_file_is_dropped_with_a_warning() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("ws");
        let grim_home = dir.path().join("home");
        let config_path = workspace.join("grimoire.toml");
        InstallState::ensure_project_state_dir(&workspace).unwrap();
        std::fs::create_dir_all(grim_home.join("state")).unwrap();
        let global_path = InstallState::global_path(&grim_home.join("state"));
        for path in [InstallState::project_state_path(&workspace), global_path.clone()] {
            let mut st = InstallState::empty(&path);
            st.record(record("code-review", ArtifactKind::Skill));
            st.record(record("sneaky-mod", ArtifactKind::Mod));
            st.save().unwrap();
        }
        let roots = AnchorRoots {
            workspace: workspace.clone(),
            grim_home: grim_home.clone(),
            ..Default::default()
        };
        let project = || InstallState::read_project(&workspace, &grim_home, &config_path).unwrap();
        let global = || InstallState::read_global(&global_path, &roots).unwrap();
        for read in [&project as &dyn Fn() -> Unadopted, &global] {
            let (read_back, warnings) = project_settings::warnings_during(|| read().adopt());
            let names: Vec<_> = read_back.iter_records().map(|r| r.name.as_str()).collect();
            assert_eq!(names, ["code-review"]);
            assert!(warnings.contains("discarded mod record 'sneaky-mod'"), "{warnings}");
        }
    }

    /// No loader that returns a bare [`InstallState`] is visible outside a test
    /// build, so production code reads state only through [`Unadopted`].
    #[test]
    fn a_bare_loader_is_declared_only_for_test_builds() {
        let lines: Vec<&str> = include_str!("install_state.rs").lines().map(str::trim).collect();
        for name in ["load", "load_project", "load_global"] {
            let signature = format!("fn {name}(");
            let visible = format!(" {signature}");
            let declared: Vec<usize> = (0..lines.len())
                .filter(|&at| {
                    let line = lines[at];
                    line.starts_with(&signature) || (line.starts_with("pub") && line.contains(&visible))
                })
                .collect();
            assert!(!declared.is_empty(), "no declaration of `{name}` found");
            for at in declared {
                let attributes = lines[..at]
                    .iter()
                    .rev()
                    .take_while(|line| line.starts_with("#[") || line.starts_with("///"));
                let test_only = attributes.into_iter().any(|line| *line == "#[cfg(test)]");
                assert!(
                    test_only || !lines[at].starts_with("pub"),
                    "line {}: `{name}` is visible outside test builds",
                    at + 1
                );
            }
        }
    }

    /// An unknown on-disk version (e.g. 99) is rejected with `InvalidData`,
    /// never silently reset.
    #[test]
    fn unknown_version_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("global.json");
        std::fs::write(&path, r#"{"version":99,"records":[]}"#).unwrap();
        let err = InstallState::load(&path).expect_err("unknown version must reject");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    }

    /// Records inserted in any order serialize to identical bytes.
    /// Sort key is `(name, kind)` ascending; outputs by `client` ascending.
    #[test]
    fn save_is_byte_stable_regardless_of_insert_order() {
        let dir = tempfile::tempdir().unwrap();
        let p1 = dir.path().join("a.json");
        let p2 = dir.path().join("b.json");

        let mut s1 = InstallState::load(&p1).unwrap();
        s1.record(record("zeta", ArtifactKind::Skill));
        s1.record(record("alpha", ArtifactKind::Skill));
        s1.save().unwrap();

        let mut s2 = InstallState::load(&p2).unwrap();
        s2.record(record("alpha", ArtifactKind::Skill));
        s2.record(record("zeta", ArtifactKind::Skill));
        s2.save().unwrap();

        assert_eq!(std::fs::read(&p1).unwrap(), std::fs::read(&p2).unwrap());
    }

    // ── project_state_path replaces deleted project_path_is_hash_of_config_path ──

    /// The project-scope state file is `<workspace>/.grimoire/state.json`.
    /// The workspace directory is the collision key — no sha256 filename.
    ///
    /// Replaces the deleted `project_path_is_hash_of_config_path` test.
    #[test]
    fn project_state_path_is_under_grimoire_subdir() {
        let ws = Path::new("/my/project");
        let path = InstallState::project_state_path(ws);
        assert_eq!(path, ws.join(".grimoire").join("state.json"));
        assert!(path.starts_with(ws), "must be under workspace, not grim_home");
        assert!(
            !path.to_string_lossy().contains("projects"),
            "new path must not contain 'projects' (sha-keyed path is legacy only)"
        );
    }

    // ── T7 spec tests ────────────────────────────────────────────────────────

    /// V2 anchored outputs preserve `anchor` and `relative` through a full
    /// save/load cycle (regression contract for AnchoredPath serde).
    #[test]
    fn v2_anchored_round_trip_preserves_anchor_and_relative() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");

        let mut st = InstallState::load(&path).unwrap();
        st.record(InstallRecord {
            kind: ArtifactKind::Skill,
            name: "my-skill".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("my-skill", 'b')),
            dev: false,
            outputs: vec![ClientOutput {
                client: "claude".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::VendorRoot("claude"),
                    relative: "skills/my-skill".to_string(),
                },
                content_hash: Algorithm::Sha256.hash(b"v2test"),
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        });
        st.save().unwrap();

        let reloaded = InstallState::load(&path).unwrap();
        let got = reloaded
            .get(ArtifactKind::Skill, "my-skill")
            .expect("present after round-trip");
        assert_eq!(got.outputs.len(), 1);
        assert_eq!(got.outputs[0].target.anchor, PathAnchor::VendorRoot("claude"));
        assert_eq!(got.outputs[0].target.relative, "skills/my-skill");
        assert_eq!(got.outputs[0].content_hash, Algorithm::Sha256.hash(b"v2test"));
    }

    /// Byte-stable save when records are inserted in reversed order AND outputs
    /// within each record are inserted with reversed client order.
    ///
    /// Contract: sort key is `(name, kind)` ascending; outputs sorted by
    /// `client` ascending.  Both dimensions are re-sorted by `save`.
    #[test]
    fn save_byte_stable_reversed_insertion_matches_forward() {
        let dir = tempfile::tempdir().unwrap();
        let forward_path = dir.path().join("forward.json");
        let reversed_path = dir.path().join("reversed.json");

        // Forward: alpha, beta, gamma; claude before opencode within each
        let make_forward = |name: &str| InstallRecord {
            kind: ArtifactKind::Skill,
            name: name.to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned(name, 'c')),
            dev: false,
            outputs: vec![
                client_output_anchored("claude", PathAnchor::Workspace, &format!(".claude/skills/{name}")),
                client_output_anchored("opencode", PathAnchor::Workspace, &format!(".opencode/skills/{name}")),
            ],
        };
        let mut sf = InstallState::load(&forward_path).unwrap();
        sf.record(make_forward("alpha"));
        sf.record(make_forward("beta"));
        sf.record(make_forward("gamma"));
        sf.save().unwrap();

        // Reversed: gamma, beta, alpha; opencode before claude within each
        let make_reversed = |name: &str| InstallRecord {
            kind: ArtifactKind::Skill,
            name: name.to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned(name, 'c')),
            dev: false,
            outputs: vec![
                client_output_anchored("opencode", PathAnchor::Workspace, &format!(".opencode/skills/{name}")),
                client_output_anchored("claude", PathAnchor::Workspace, &format!(".claude/skills/{name}")),
            ],
        };
        let mut sr = InstallState::load(&reversed_path).unwrap();
        sr.record(make_reversed("gamma"));
        sr.record(make_reversed("beta"));
        sr.record(make_reversed("alpha"));
        sr.save().unwrap();

        assert_eq!(
            std::fs::read(&forward_path).unwrap(),
            std::fs::read(&reversed_path).unwrap(),
            "bytes must be identical regardless of insertion order"
        );
    }

    /// Legacy V1 wire format with an empty `clients` list: loading migrates
    /// the record in memory, synthesizing one `claude` `ClientOutput` whose
    /// `content_hash` is UNCHANGED from the V1 denorm field (drift baseline
    /// preservation).
    ///
    /// Requirement: §4 edge case 6 / §5 converter.
    #[test]
    fn legacy_v1_empty_clients_synthesizes_claude_output_content_hash_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("v1ec_ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let grim_home = dir.path().join("v1ec_grim");
        std::fs::create_dir_all(grim_home.join("state/projects")).unwrap();

        let config_path = workspace.join("grimoire.toml");
        let legacy_path = InstallState::legacy_project_path(&grim_home.join("state"), &config_path);
        std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();

        let v1_hash = "a".repeat(64);
        let ws = workspace.to_string_lossy();
        // V1 JSON: denorm `target` + `content_hash` at top level; empty `clients`
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"skill","name":"code-review","pinned":"localhost:5000/code-review@sha256:{sha}","target":"{ws}/.claude/skills/code-review","content_hash":"sha256:{hash}","clients":[]}}]}}"#,
            sha = "b".repeat(64),
            ws = ws,
            hash = v1_hash,
        );
        std::fs::write(&legacy_path, v1_json).unwrap();

        // New state.json must not exist yet
        let new_path = InstallState::project_state_path(&workspace);
        assert!(!new_path.exists());

        let st = InstallState::load_project(&workspace, &grim_home, &config_path).unwrap();

        let rec = st
            .get(ArtifactKind::Skill, "code-review")
            .expect("record must be present after in-memory V1 migration");

        assert_eq!(rec.outputs.len(), 1, "exactly one synthesized output");
        assert_eq!(
            rec.outputs[0].client, "claude",
            "synthesized output must be for the 'claude' client"
        );
        assert_eq!(
            rec.outputs[0].content_hash,
            Digest::Sha256(v1_hash.clone()),
            "content_hash must be preserved UNCHANGED from V1 (drift baseline)"
        );
    }

    /// Legacy V1 with a non-empty `clients` list (abs paths): each client
    /// entry is converted to an anchored `ClientOutput`, `content_hash`
    /// preserved unchanged.
    ///
    /// Requirement: §5 converter "clients.is_empty()? … : clients".
    #[test]
    fn legacy_v1_populated_clients_each_anchored_content_hash_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("v1pc_ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let grim_home = dir.path().join("v1pc_grim");
        std::fs::create_dir_all(grim_home.join("state/projects")).unwrap();

        let config_path = workspace.join("grimoire.toml");
        let legacy_path = InstallState::legacy_project_path(&grim_home.join("state"), &config_path);
        std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();

        let v1_hash = "c".repeat(64);
        let ws = workspace.to_string_lossy();
        // V1 JSON with a non-empty clients list (abs path under workspace)
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"rule","name":"rust-style","pinned":"localhost:5000/rust-style@sha256:{sha}","target":"{ws}/.claude/rules/rust-style.md","content_hash":"sha256:{hash}","clients":[{{"client":"claude","target":"{ws}/.claude/rules/rust-style.md","content_hash":"sha256:{hash}"}}]}}]}}"#,
            sha = "d".repeat(64),
            ws = ws,
            hash = v1_hash,
        );
        std::fs::write(&legacy_path, v1_json).unwrap();

        let st = InstallState::load_project(&workspace, &grim_home, &config_path).unwrap();

        let rec = st
            .get(ArtifactKind::Rule, "rust-style")
            .expect("record present after V1 migration");
        assert!(!rec.outputs.is_empty(), "outputs must be populated from V1 clients");
        // Every output must have content_hash from the V1 entry (unchanged)
        for out in &rec.outputs {
            assert_eq!(
                out.content_hash,
                Digest::Sha256(v1_hash.clone()),
                "content_hash must be preserved from V1 client entry"
            );
        }
    }

    /// Read-only V1 load: loading a V1 file MUST NOT write to disk, and the
    /// in-memory state must have non-empty `outputs` (synthesized).
    ///
    /// Requirement: §4 edge case 7 / §5 "CONVERT IN MEMORY … NO disk write".
    #[test]
    fn read_only_v1_load_yields_populated_outputs_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("ro_ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let grim_home = dir.path().join("ro_grim");
        std::fs::create_dir_all(grim_home.join("state/projects")).unwrap();

        let config_path = workspace.join("grimoire.toml");
        let legacy_path = InstallState::legacy_project_path(&grim_home.join("state"), &config_path);
        std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();

        let v1_hash = "e".repeat(64);
        let ws = workspace.to_string_lossy();
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"skill","name":"helper","pinned":"localhost:5000/helper@sha256:{sha}","target":"{ws}/.claude/skills/helper","content_hash":"sha256:{hash}","clients":[]}}]}}"#,
            sha = "f".repeat(64),
            ws = ws,
            hash = v1_hash,
        );
        std::fs::write(&legacy_path, v1_json).unwrap();

        let new_state_path = InstallState::project_state_path(&workspace);

        let st = InstallState::load_project(&workspace, &grim_home, &config_path).unwrap();

        assert!(
            !new_state_path.exists(),
            "read-only V1 load must NOT create new state.json"
        );
        let rec = st
            .get(ArtifactKind::Skill, "helper")
            .expect("record present after in-memory V1 migration");
        assert!(
            !rec.outputs.is_empty(),
            "outputs must be non-empty (synthesized in memory)"
        );
    }

    /// Legacy fallback path: new `<workspace>/.grimoire/state.json` is ABSENT
    /// and the legacy `projects/<sha>.json` IS PRESENT.
    ///
    /// `load_project` must discover the legacy file, return migrated state
    /// IN MEMORY, and write NOTHING to disk. A second call must return the
    /// same result (idempotent — still no write).
    ///
    /// Requirement: §5 "NOT FOUND at new location" branch / round-2 Codex fix.
    #[test]
    fn legacy_fallback_absent_new_file_present_legacy_returns_migrated_no_write() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("fb_ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let grim_home = dir.path().join("fb_grim");
        std::fs::create_dir_all(grim_home.join("state/projects")).unwrap();

        let config_path = workspace.join("grimoire.toml");
        let legacy_path = InstallState::legacy_project_path(&grim_home.join("state"), &config_path);
        std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();

        let ws = workspace.to_string_lossy();
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"skill","name":"fb-skill","pinned":"localhost:5000/fb-skill@sha256:{sha}","target":"{ws}/.claude/skills/fb-skill","content_hash":"sha256:{hash}","clients":[]}}]}}"#,
            sha = "1".repeat(64),
            ws = ws,
            hash = "2".repeat(64),
        );
        std::fs::write(&legacy_path, v1_json).unwrap();

        let new_state_path = InstallState::project_state_path(&workspace);

        // First call: must discover legacy, return migrated state, write nothing
        let st1 = InstallState::load_project(&workspace, &grim_home, &config_path).unwrap();
        assert!(!new_state_path.exists(), "first load must NOT write new state.json");
        assert!(
            st1.get(ArtifactKind::Skill, "fb-skill").is_some(),
            "first load must return migrated records"
        );

        // Second call: same result, still no write (idempotent)
        let st2 = InstallState::load_project(&workspace, &grim_home, &config_path).unwrap();
        assert!(!new_state_path.exists(), "second load must NOT write new state.json");
        assert!(
            st2.get(ArtifactKind::Skill, "fb-skill").is_some(),
            "second load must return migrated records (idempotent)"
        );
    }

    // ── T12: migration persistence (relocate + reap legacy) ──────────────────

    /// Seeded legacy → mutating persist → the new `<ws>/.grimoire/state.json`
    /// exists, resolves cleanly, and the old `projects/<sha>.json` is gone.
    ///
    /// This exercises the full migration-persist contract a mutating command
    /// runs: `load_project` discovers + migrates the legacy file in memory,
    /// `ensure_project_state_dir` + `save` relocate it to the new location as
    /// V2, and `reap_legacy_project_state` removes the legacy file.
    ///
    /// Requirement: T12 "seeded legacy … after install, new state.json exists,
    /// resolves clean, old file gone".
    #[test]
    fn migration_persist_relocates_to_new_file_and_reaps_legacy() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("mig_ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let grim_home = dir.path().join("mig_grim");
        std::fs::create_dir_all(grim_home.join("state/projects")).unwrap();

        // The config file exists on disk so the canonicalized legacy formula
        // (`sha256(canonicalize(config_path))`) matches between the writer here
        // and the reap step. Without an on-disk file, canonicalize falls back
        // to the raw path — still consistent, but pinning the real path proves
        // the canonical formula.
        let config_path = workspace.join("grimoire.toml");
        std::fs::write(&config_path, "[skills]\n").unwrap();
        let canonical = std::fs::canonicalize(&config_path).unwrap();
        let legacy_path = InstallState::legacy_project_path(&grim_home.join("state"), &canonical);
        std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();

        let v1_hash = "a".repeat(64);
        let ws = workspace.to_string_lossy();
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"rule","name":"style","pinned":"localhost:5000/style@sha256:{sha}","target":"{ws}/.claude/rules/style.md","content_hash":"sha256:{hash}","clients":[]}}]}}"#,
            sha = "b".repeat(64),
            ws = ws,
            hash = v1_hash,
        );
        std::fs::write(&legacy_path, v1_json).unwrap();

        let new_path = InstallState::project_state_path(&workspace);
        assert!(!new_path.exists(), "new state.json absent before migration");
        assert!(legacy_path.exists(), "legacy file present before migration");

        // The mutating persist sequence a command runs.
        let state = InstallState::load_project(&workspace, &grim_home, &config_path).unwrap();
        InstallState::ensure_project_state_dir(&workspace).unwrap();
        state.save().unwrap();
        InstallState::reap_legacy_project_state(&grim_home, &config_path);

        // New file exists and reloads as V2 with the preserved content hash.
        assert!(new_path.exists(), "the V2 state.json is written at the new location");
        let reloaded = InstallState::load_project(&workspace, &grim_home, &config_path).unwrap();
        let rec = reloaded
            .get(ArtifactKind::Rule, "style")
            .expect("record present after relocation");
        assert_eq!(
            rec.outputs[0].content_hash,
            Digest::Sha256(v1_hash.clone()),
            "content_hash preserved through the relocation"
        );
        assert_eq!(
            rec.outputs[0].target.anchor,
            PathAnchor::Workspace,
            "the relocated output is Workspace-anchored"
        );

        // The legacy file is gone; reaping again is a silent no-op.
        assert!(!legacy_path.exists(), "the legacy projects/<sha>.json is reaped");
        InstallState::reap_legacy_project_state(&grim_home, &config_path);
        assert!(
            !legacy_path.exists(),
            "reaping an already-absent legacy file is a no-op"
        );
    }

    /// A LOSSY project migration must NOT reap the legacy file. A V1 record
    /// carries two `clients`: one anchorable (under workspace) and one whose
    /// path is unanchorable. The unanchorable output is dropped (record kept
    /// because one output survives), so the conversion is lossy. After the
    /// mutating persist sequence — guarded on `legacy_migration_lossy()` —
    /// the new V2 file exists but the legacy `projects/<sha>.json` is
    /// PRESERVED as a recovery breadcrumb.
    ///
    /// Requirement: Codex-2 data-safety fix (skip reap after lossy migration).
    #[test]
    fn lossy_migration_persist_does_not_reap_legacy() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("lossy_ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let grim_home = dir.path().join("lossy_grim");
        std::fs::create_dir_all(grim_home.join("state/projects")).unwrap();

        let config_path = workspace.join("grimoire.toml");
        std::fs::write(&config_path, "[skills]\n").unwrap();
        let canonical = std::fs::canonicalize(&config_path).unwrap();
        let legacy_path = InstallState::legacy_project_path(&grim_home.join("state"), &canonical);
        std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();

        let hash = "a".repeat(64);
        let ws = workspace.to_string_lossy();
        // One record, two client outputs: claude under the workspace
        // (anchorable) and a second client target on a path outside every
        // anchor root (unanchorable → dropped → lossy, record still kept).
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"rule","name":"mixed","pinned":"localhost:5000/mixed@sha256:{sha}","target":"{ws}/.claude/rules/mixed.md","content_hash":"sha256:{hash}","clients":[{{"client":"claude","target":"{ws}/.claude/rules/mixed.md","content_hash":"sha256:{hash}"}},{{"client":"opencode","target":"/totally/unrelated/mixed.md","content_hash":"sha256:{hash}"}}]}}]}}"#,
            sha = "b".repeat(64),
            ws = ws,
            hash = hash,
        );
        std::fs::write(&legacy_path, v1_json).unwrap();

        let new_path = InstallState::project_state_path(&workspace);
        assert!(!new_path.exists(), "new state.json absent before migration");
        assert!(legacy_path.exists(), "legacy file present before migration");

        // The mutating persist sequence a command runs, with the lossy guard.
        let state = InstallState::load_project(&workspace, &grim_home, &config_path).unwrap();
        assert!(
            state.legacy_migration_lossy(),
            "dropping the unanchorable output must flag the conversion lossy"
        );
        // The record survives (one output anchored).
        let rec = state
            .get(ArtifactKind::Rule, "mixed")
            .expect("record kept: one output was anchorable");
        assert_eq!(rec.outputs.len(), 1, "only the anchorable output survives");

        InstallState::ensure_project_state_dir(&workspace).unwrap();
        let migration_lossy = state.legacy_migration_lossy();
        state.save().unwrap();
        if !migration_lossy {
            InstallState::reap_legacy_project_state(&grim_home, &config_path);
        }

        // The V2 file was written, but the legacy file is preserved.
        assert!(new_path.exists(), "the V2 state.json is written at the new location");
        assert!(
            legacy_path.exists(),
            "a lossy migration must NOT reap the legacy file (recovery breadcrumb)"
        );
    }

    /// Loser-skips: a pre-seeded V2 `state.json` is read as V2 (no
    /// conversion), and a second migration-path call reads the same V2 bytes —
    /// the conversion path is never re-entered (the V2 discriminant gates it).
    ///
    /// `load_project` itself performs no write (it is the read path); this
    /// pins that a V2 file at the new location short-circuits conversion, so a
    /// concurrent "loser" run that finds the winner's V2 file does no extra
    /// work beyond a plain V2 read.
    ///
    /// Requirement: T12 "loser-skips test … reads V2, skips conversion".
    #[test]
    fn migration_loser_reads_v2_and_skips_conversion() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("loser_ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let grim_home = dir.path().join("loser_grim");
        std::fs::create_dir_all(grim_home.join("state/projects")).unwrap();
        let config_path = workspace.join("grimoire.toml");

        // The "winner" already relocated a V2 file to the new location.
        InstallState::ensure_project_state_dir(&workspace).unwrap();
        let new_path = InstallState::project_state_path(&workspace);
        let mut winner = InstallState::load_project(&workspace, &grim_home, &config_path).unwrap();
        winner.record(record("winner-rule", ArtifactKind::Rule));
        winner.save().unwrap();
        let v2_bytes = std::fs::read(&new_path).unwrap();

        // A *also-present* legacy file the loser must NOT re-convert (the V2
        // file at the new location wins; the legacy fallback is never reached).
        let canonical = std::fs::canonicalize(&config_path).unwrap_or_else(|_| config_path.clone());
        let legacy_path = InstallState::legacy_project_path(&grim_home.join("state"), &canonical);
        std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
        let ws = workspace.to_string_lossy();
        let legacy_json = format!(
            r#"{{"version":1,"records":[{{"kind":"skill","name":"legacy-only","pinned":"localhost:5000/legacy-only@sha256:{sha}","target":"{ws}/.claude/skills/legacy-only","content_hash":"sha256:{hash}","clients":[]}}]}}"#,
            sha = "c".repeat(64),
            ws = ws,
            hash = "d".repeat(64),
        );
        std::fs::write(&legacy_path, legacy_json).unwrap();

        // The loser loads: it must see the V2 record only (the legacy file is
        // never consulted because the new file is present), and the on-disk V2
        // bytes are unchanged by the read.
        let loser = InstallState::load_project(&workspace, &grim_home, &config_path).unwrap();
        assert!(
            loser.get(ArtifactKind::Rule, "winner-rule").is_some(),
            "the loser reads the winner's V2 record"
        );
        assert!(
            loser.get(ArtifactKind::Skill, "legacy-only").is_none(),
            "the V2 file at the new location wins; the legacy file is NOT re-converted"
        );
        assert_eq!(
            std::fs::read(&new_path).unwrap(),
            v2_bytes,
            "a read of the V2 file performs zero writes (bytes identical)"
        );
    }

    /// A V1 record whose absolute path matches no known anchor is silently
    /// dropped (after a `tracing::warn!`); no panic, no fabricated hash.
    ///
    /// Requirement: §4 edge case 4 / §5 "Err -> warn; drop output".
    #[test]
    fn v1_record_unanchorable_path_dropped_no_panic() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("ua_ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let grim_home = dir.path().join("ua_grim");
        std::fs::create_dir_all(grim_home.join("state/projects")).unwrap();

        let config_path = workspace.join("grimoire.toml");
        let legacy_path = InstallState::legacy_project_path(&grim_home.join("state"), &config_path);
        std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();

        // A target path that does NOT live under the workspace or any known anchor
        let bad_path = "/totally/unrelated/path/skill";
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"skill","name":"orphan","pinned":"localhost:5000/orphan@sha256:{sha}","target":"{bad}","content_hash":"sha256:{hash}","clients":[]}}]}}"#,
            sha = "3".repeat(64),
            bad = bad_path,
            hash = "4".repeat(64),
        );
        std::fs::write(&legacy_path, v1_json).unwrap();

        // Must NOT panic; must silently drop the orphan record
        let st = InstallState::load_project(&workspace, &grim_home, &config_path).unwrap();
        assert!(
            st.get(ArtifactKind::Skill, "orphan").is_none(),
            "record with unanchorable path must be silently dropped"
        );
    }

    /// Rollback trap: a V2-format JSON blob MUST fail when an old consumer
    /// attempts to interpret it as V1 (e.g. using `deny_unknown_fields` on
    /// a V1 wire struct that expects `target`/`content_hash`/`clients`
    /// rather than `outputs`).
    ///
    /// Requirement: §5 "Forward-compat / rollback trap" / review sota-F9.
    #[test]
    fn rollback_trap_v2_json_into_v1_struct_is_invalid_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v2.json");

        // Write a valid V2 file via save (uses AnchoredPath / outputs)
        let mut st = InstallState::load(&path).unwrap();
        st.record(InstallRecord {
            kind: ArtifactKind::Skill,
            name: "trap".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("trap", '5')),
            dev: false,
            outputs: vec![client_output_anchored(
                "claude",
                PathAnchor::VendorRoot("claude"),
                "skills/trap",
            )],
        });
        st.save().unwrap();

        // Attempt to parse the V2 bytes as a V1 wire struct.
        // V1 wire expects top-level `target: String`, `content_hash: String`,
        // and `clients: []` per record — none of these exist in V2.
        // `deny_unknown_fields` must reject the parse.
        #[derive(serde::Deserialize)]
        #[allow(dead_code)]
        #[serde(deny_unknown_fields)]
        struct V1WireRecord {
            kind: ArtifactKind,
            name: String,
            target: String,
            content_hash: String,
            clients: Vec<serde_json::Value>,
        }

        #[derive(serde::Deserialize)]
        #[allow(dead_code)]
        #[serde(deny_unknown_fields)]
        struct V1WireFile {
            version: u8,
            records: Vec<V1WireRecord>,
        }

        let bytes = std::fs::read(&path).unwrap();
        let result = serde_json::from_slice::<V1WireFile>(&bytes);
        assert!(
            result.is_err(),
            "V2 JSON parsed into V1 wire struct must fail (rollback trap)"
        );
    }

    // ── Existing path helpers tests ──────────────────────────────────────────

    /// `global_path` produces `<state_dir>/global.json` (unchanged from V1).
    #[test]
    fn global_path_is_under_state_dir() {
        let state_dir = Path::new("/grim/state");
        let path = InstallState::global_path(state_dir);
        assert_eq!(path, PathBuf::from("/grim/state/global.json"));
    }

    /// `legacy_project_path` encodes `canonical_config_path` as sha256 hex
    /// under `<state_dir>/projects/`. Deterministic, collision-sensitive.
    #[test]
    fn legacy_project_path_is_sha256_of_config_path() {
        let dir = Path::new("/grim/state");
        let a = InstallState::legacy_project_path(dir, Path::new("/proj/grimoire.toml"));
        let b = InstallState::legacy_project_path(dir, Path::new("/proj/grimoire.toml"));
        let c = InstallState::legacy_project_path(dir, Path::new("/other/grimoire.toml"));
        assert_eq!(a, b, "same config path must produce same legacy path");
        assert_ne!(a, c, "different config path must produce different legacy path");
        assert!(a.starts_with("/grim/state/projects"));
        assert!(a.extension().is_some_and(|e| e == "json"));
    }

    /// `ensure_project_state_dir` creates `<ws>/.grimoire/` and writes a
    /// self-managed `.gitignore` (`*`) on first call.
    #[test]
    fn ensure_project_state_dir_creates_dir_and_gitignore_with_star() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();

        InstallState::ensure_project_state_dir(ws).unwrap();

        let grimoire_dir = ws.join(".grimoire");
        assert!(grimoire_dir.is_dir(), ".grimoire dir is created");
        let gitignore = grimoire_dir.join(".gitignore");
        assert!(gitignore.is_file(), ".gitignore is written");
        assert_eq!(
            std::fs::read_to_string(&gitignore).unwrap(),
            "*\n",
            "the self-managed gitignore ignores the whole .grimoire tree"
        );
    }

    /// `ensure_project_state_dir` is idempotent and never overwrites a
    /// hand-edited `.grimoire/.gitignore`.
    #[test]
    fn ensure_project_state_dir_leaves_hand_edited_gitignore_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let grimoire_dir = ws.join(".grimoire");
        std::fs::create_dir_all(&grimoire_dir).unwrap();
        let gitignore = grimoire_dir.join(".gitignore");
        // A user (or a previous grim with different policy) edited the file.
        std::fs::write(&gitignore, "# hand edited\n!state.json\n").unwrap();

        InstallState::ensure_project_state_dir(ws).unwrap();

        assert_eq!(
            std::fs::read_to_string(&gitignore).unwrap(),
            "# hand edited\n!state.json\n",
            "a pre-existing gitignore must never be overwritten (idempotent)"
        );
    }

    /// `ensure_project_state_dir` is for the project scope only — a global
    /// scope never goes through it, so its state dir never gets a
    /// `.gitignore`. This pins that the helper is the *only* gitignore writer
    /// and that the global `$GRIM_HOME/state/` path (written via `save`
    /// directly) is left clean.
    #[test]
    fn global_state_dir_never_gets_a_gitignore() {
        let dir = tempfile::tempdir().unwrap();
        let grim_home = dir.path();
        let state_dir = grim_home.join("state");
        std::fs::create_dir_all(&state_dir).unwrap();

        // A global save writes global.json directly; it must not produce a
        // `.gitignore` (only `ensure_project_state_dir` writes one, and the
        // global path never calls it).
        let global_path = InstallState::global_path(&state_dir);
        let mut st = InstallState::load(&global_path).unwrap();
        st.record(record("g", ArtifactKind::Skill));
        st.save().unwrap();

        assert!(global_path.is_file(), "global.json is written");
        assert!(
            !state_dir.join(".gitignore").exists(),
            "the global state dir never gets a self-managed gitignore"
        );
    }

    /// Build a minimal V1 envelope JSON string for a single record with an
    /// empty `clients` list (the denorm-only case). The `target` is a
    /// workspace-relative `.claude/{subdir}/{name}` path under `ws`.
    ///
    /// `sha` is the 64-hex `pinned` digest; `hash` the 64-hex `content_hash`.
    ///
    /// The six existing V1 migration tests have subtly different payloads
    /// (empty vs populated clients, rules vs skills, support_dir). This helper
    /// covers the shared shape and is used by the new F0x tests. Existing tests
    /// that need more control (populated clients, support_dir) retain their
    /// inline `format!` calls.
    fn v1_json_empty_clients(ws: &str, kind: &str, name: &str, sha: &str, hash: &str) -> String {
        let subdir = if kind == "rule" { "rules" } else { "skills" };
        let ext = if kind == "rule" { ".md" } else { "" };
        format!(
            r#"{{"version":1,"records":[{{"kind":"{kind}","name":"{name}","pinned":"localhost:5000/{name}@sha256:{sha}","target":"{ws}/.claude/{subdir}/{name}{ext}","content_hash":"sha256:{hash}","clients":[]}}]}}"#,
        )
    }

    // ── F01: load_global with V1 converts in memory, writes nothing ──────────

    /// `load_global` with a V1 `global.json` under the grim-home anchors:
    /// the records are converted in memory (global vendor anchors resolve),
    /// `content_hash` is unchanged, and nothing is written to disk.
    ///
    /// Requirement: F01 (load_global V1 in-memory conversion).
    #[test]
    fn f01_load_global_v1_converts_in_memory_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        // Use the grim_home itself as the Claude root so the global target
        // is anchored to the claude vendor root (simplest resolvable global anchor).
        let grim_home = dir.path().join("grim");
        let claude_root = dir.path().join("claude");
        let state_dir = grim_home.join("state");
        std::fs::create_dir_all(&state_dir).unwrap();

        let global_path = InstallState::global_path(&state_dir);
        let hash = "a".repeat(64);
        // A global Claude skill: target under claude_root/skills/
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"skill","name":"global-skill","pinned":"localhost:5000/global-skill@sha256:{sha}","target":"{claude}/skills/global-skill","content_hash":"sha256:{hash}","clients":[]}}]}}"#,
            sha = "b".repeat(64),
            claude = claude_root.display(),
            hash = hash,
        );
        std::fs::write(&global_path, v1_json).unwrap();
        let mtime_before = std::fs::metadata(&global_path).unwrap().modified().unwrap();

        let roots = AnchorRoots {
            workspace: PathBuf::from("/unused"),
            grim_home: grim_home.clone(),
            vendor_roots: [("claude", claude_root.clone())].into(),
            opencode_skills: None,
            claude_user_dir: None,
            agents_skills: None,
        };

        let st = InstallState::load_global(&global_path, &roots).unwrap();

        // Conversion is in memory only — the file must not be touched.
        let mtime_after = std::fs::metadata(&global_path).unwrap().modified().unwrap();
        assert_eq!(mtime_before, mtime_after, "load_global must not write to disk");

        let rec = st
            .get(ArtifactKind::Skill, "global-skill")
            .expect("record present after in-memory V1 conversion");
        assert_eq!(rec.outputs.len(), 1);
        assert_eq!(
            rec.outputs[0].content_hash,
            Digest::Sha256(hash),
            "content_hash must be UNCHANGED (drift baseline preserved)"
        );
        // The target was under the claude root → anchored to that vendor root.
        assert_eq!(rec.outputs[0].target.anchor, PathAnchor::VendorRoot("claude"));
    }

    // ── C3.2: V1 global state carrying a Codex RULE record ───────────────────

    /// A V1-era (or hand-edited) `global.json` can carry a `(codex, rule)`
    /// record even though a fresh install can never produce one today (the
    /// installer's `supports_kind` gate declines Codex rules before
    /// anchoring). `candidate_anchors` handles this declined pair with an
    /// empty candidate set rather than `unreachable!()`, so the conversion
    /// must degrade gracefully: warn, drop the unanchorable record, mark the
    /// migration lossy — never panic.
    ///
    /// Requirement: C3.2 (V1-migration panic guard for the (Codex, Rule) pair).
    #[test]
    fn c3_2_v1_global_codex_rule_record_is_dropped_lossy_no_panic() {
        let dir = tempfile::tempdir().unwrap();
        let grim_home = dir.path().join("grim");
        let state_dir = grim_home.join("state");
        std::fs::create_dir_all(&state_dir).unwrap();

        let global_path = InstallState::global_path(&state_dir);
        let hash = "c".repeat(64);
        // A global Codex RULE record — declined at fresh-install time, but
        // still representable in a legacy/hand-edited V1 file.
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"rule","name":"legacy-rule","pinned":"localhost:5000/legacy-rule@sha256:{sha}","target":"/home/u/.codex/rules/legacy-rule.md","content_hash":"sha256:{hash}","clients":[{{"client":"codex","target":"/home/u/.codex/rules/legacy-rule.md","content_hash":"sha256:{hash}","support_dir":null}}]}}]}}"#,
            sha = "d".repeat(64),
            hash = hash,
        );
        std::fs::write(&global_path, v1_json).unwrap();

        let roots = AnchorRoots {
            workspace: PathBuf::from("/unused"),
            grim_home: grim_home.clone(),
            vendor_roots: [("codex", PathBuf::from("/home/u/.codex"))].into(),
            opencode_skills: None,
            claude_user_dir: None,
            agents_skills: None,
        };

        // Must not panic (the historical bug: `unreachable!()` in
        // `candidate_anchors` for the (Codex, Rule) global pair).
        let st = InstallState::load_global(&global_path, &roots).expect("load_global must not error, let alone panic");

        assert!(
            st.get(ArtifactKind::Rule, "legacy-rule").is_none(),
            "the unanchorable (codex, rule) record must be dropped, not kept with a bogus anchor"
        );
        assert!(
            st.legacy_migration_lossy(),
            "dropping a record must flag the migration lossy so the legacy file is not reaped"
        );
    }

    /// A lossy V1→V2 **global** migration must copy the pre-migration file
    /// aside before `persist` overwrites it.
    ///
    /// The dropped records survive nowhere else: project scope keeps the
    /// legacy `projects/<sha>.json` (the reap guard skips it when lossy), but
    /// a global V1 file **is** `self.path`, so the save destroyed the only
    /// copy of what the warnings said had been dropped.
    #[test]
    fn lossy_global_migration_snapshots_the_original_before_persisting() {
        let dir = tempfile::tempdir().unwrap();
        let grim_home = dir.path().join("grim");
        let state_dir = grim_home.join("state");
        std::fs::create_dir_all(&state_dir).unwrap();

        // Same shape as the (codex, rule) case above: representable in V1,
        // unanchorable today, so the conversion drops it and flags lossy.
        let global_path = InstallState::global_path(&state_dir);
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"rule","name":"legacy-rule","pinned":"localhost:5000/legacy-rule@sha256:{sha}","target":"/home/u/.codex/rules/legacy-rule.md","content_hash":"sha256:{hash}","clients":[{{"client":"codex","target":"/home/u/.codex/rules/legacy-rule.md","content_hash":"sha256:{hash}","support_dir":null}}]}}]}}"#,
            sha = "d".repeat(64),
            hash = "c".repeat(64),
        );
        let original = v1_json.into_bytes();
        std::fs::write(&global_path, &original).unwrap();

        let roots = AnchorRoots {
            workspace: PathBuf::from("/unused"),
            grim_home: grim_home.clone(),
            vendor_roots: [("codex", PathBuf::from("/home/u/.codex"))].into(),
            opencode_skills: None,
            claude_user_dir: None,
            agents_skills: None,
        };
        let st = InstallState::load_global(&global_path, &roots).unwrap();
        assert!(st.legacy_migration_lossy(), "fixture must produce a lossy migration");

        let workspace = dir.path().join("unused-ws");
        let config_path = workspace.join("grimoire.toml");
        st.persist(ConfigScope::Global, &workspace, &grim_home, &config_path)
            .unwrap();

        let backup = state_dir.join("global.json.v1.bak");
        assert_eq!(
            std::fs::read(&backup).unwrap(),
            original,
            "the pre-migration bytes must survive the lossy write"
        );
        let written: serde_json::Value = serde_json::from_slice(&std::fs::read(&global_path).unwrap()).unwrap();
        assert_eq!(written["version"], 2, "the state file itself is the converted V2 doc");

        // A second persist in the same run (update persists twice) must not
        // replace the snapshot with the already-converted bytes.
        st.persist(ConfigScope::Global, &workspace, &grim_home, &config_path)
            .unwrap();
        assert_eq!(
            std::fs::read(&backup).unwrap(),
            original,
            "an existing snapshot is never overwritten"
        );
    }

    /// The snapshot must hang off `save`, not `persist`: the installer's
    /// mid-run progress save writes through `save` directly, and it runs
    /// BEFORE any `persist`. Snapshotting only in `persist` let that first
    /// write destroy the V1 original, after which `persist` faithfully copied
    /// the already-migrated V2 bytes into `.v1.bak` and warned that "the
    /// original file was kept" — a falsified backup, with the dropped V1
    /// records surviving nowhere.
    #[test]
    fn lossy_migration_snapshots_on_a_bare_save_not_just_persist() {
        let dir = tempfile::tempdir().unwrap();
        let grim_home = dir.path().join("grim");
        let state_dir = grim_home.join("state");
        std::fs::create_dir_all(&state_dir).unwrap();

        let global_path = InstallState::global_path(&state_dir);
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"rule","name":"legacy-rule","pinned":"localhost:5000/legacy-rule@sha256:{sha}","target":"/home/u/.codex/rules/legacy-rule.md","content_hash":"sha256:{hash}","clients":[{{"client":"codex","target":"/home/u/.codex/rules/legacy-rule.md","content_hash":"sha256:{hash}","support_dir":null}}]}}]}}"#,
            sha = "d".repeat(64),
            hash = "c".repeat(64),
        );
        let original = v1_json.into_bytes();
        std::fs::write(&global_path, &original).unwrap();

        let roots = AnchorRoots {
            workspace: PathBuf::from("/unused"),
            grim_home: grim_home.clone(),
            vendor_roots: [("codex", PathBuf::from("/home/u/.codex"))].into(),
            opencode_skills: None,
            claude_user_dir: None,
            agents_skills: None,
        };
        let st = InstallState::load_global(&global_path, &roots).unwrap();
        assert!(st.legacy_migration_lossy(), "fixture must produce a lossy migration");

        st.save().unwrap();

        assert_eq!(
            std::fs::read(state_dir.join("global.json.v1.bak")).unwrap(),
            original,
            "a bare save must snapshot the original before overwriting it"
        );
    }

    /// The snapshot is for lossy migrations only — an ordinary V2 save must
    /// not litter the state directory with `.v1.bak` files.
    #[test]
    fn clean_save_writes_no_migration_backup() {
        let dir = tempfile::tempdir().unwrap();
        let grim_home = dir.path().join("grim");
        let state_dir = grim_home.join("state");
        std::fs::create_dir_all(&state_dir).unwrap();
        let global_path = InstallState::global_path(&state_dir);

        let state = InstallState::empty(&global_path);
        let workspace = dir.path().join("unused-ws");
        state
            .persist(
                ConfigScope::Global,
                &workspace,
                &grim_home,
                &workspace.join("grimoire.toml"),
            )
            .unwrap();
        state
            .persist(
                ConfigScope::Global,
                &workspace,
                &grim_home,
                &workspace.join("grimoire.toml"),
            )
            .unwrap();

        assert!(
            !state_dir.join("global.json.v1.bak").exists(),
            "a non-lossy save must not write a migration backup"
        );
    }

    // ── C3.2b: V1 global state carrying a BUNDLE record ──────────────────────

    /// A V1-era (or hand-edited) `global.json` can carry a `(client, bundle)`
    /// record. `ArtifactKind::Bundle` is declined by NO vendor, so the
    /// `is_declined_global_pair` guard never fires for it — before the fix the
    /// bundle arm of `candidate_anchors` was `unreachable!()`, so this record
    /// PANICKED the whole `load_global`. A bundle never materializes (it
    /// expands into members), so it has no anchor: the conversion must degrade
    /// gracefully — warn, drop the unanchorable record, mark the migration
    /// lossy — never panic. Sibling of
    /// [`c3_2_v1_global_codex_rule_record_is_dropped_lossy_no_panic`].
    #[test]
    fn c3_2b_v1_global_bundle_record_is_dropped_lossy_no_panic() {
        let dir = tempfile::tempdir().unwrap();
        let grim_home = dir.path().join("grim");
        let state_dir = grim_home.join("state");
        std::fs::create_dir_all(&state_dir).unwrap();

        let global_path = InstallState::global_path(&state_dir);
        let hash = "c".repeat(64);
        // A global bundle record — never producible by a fresh install (bundles
        // expand into members), but representable in a legacy/hand-edited file.
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"bundle","name":"legacy-bundle","pinned":"localhost:5000/legacy-bundle@sha256:{sha}","target":"/home/u/.claude/bundles/legacy-bundle","content_hash":"sha256:{hash}","clients":[{{"client":"claude","target":"/home/u/.claude/bundles/legacy-bundle","content_hash":"sha256:{hash}","support_dir":null}}]}}]}}"#,
            sha = "d".repeat(64),
            hash = hash,
        );
        std::fs::write(&global_path, v1_json).unwrap();

        let roots = AnchorRoots {
            workspace: PathBuf::from("/unused"),
            grim_home: grim_home.clone(),
            vendor_roots: [("claude", PathBuf::from("/home/u/.claude"))].into(),
            opencode_skills: None,
            claude_user_dir: None,
            agents_skills: None,
        };

        // Must not panic (the historical bug: `unreachable!("bundles are never
        // materialized")` in `candidate_anchors` for a global bundle pair).
        let st = InstallState::load_global(&global_path, &roots).expect("load_global must not error, let alone panic");

        assert!(
            st.get(ArtifactKind::Bundle, "legacy-bundle").is_none(),
            "the unanchorable bundle record must be dropped, not kept with a bogus anchor"
        );
        assert!(
            st.legacy_migration_lossy(),
            "dropping a record must flag the migration lossy so the legacy file is not reaped"
        );
    }

    // ── F02: bare load() of a V1 file returns Err(InvalidData) ──────────────

    /// Bare `load()` on a V1 file rejects with `InvalidData` because no
    /// [`AnchorRoots`] are threaded — anchoring legacy absolute paths is
    /// impossible. All production loading goes through `load_global` /
    /// `load_project`.
    ///
    /// Requirement: F02 (bare load V1 → InvalidData).
    #[test]
    fn f02_bare_load_of_v1_file_returns_invalid_data() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let path = dir.path().join("state.json");

        let v1_json = v1_json_empty_clients(
            &workspace.to_string_lossy(),
            "skill",
            "my-skill",
            &"e".repeat(64),
            &"f".repeat(64),
        );
        std::fs::write(&path, v1_json).unwrap();

        let err = InstallState::load(&path).expect_err("bare load of V1 must fail");
        assert_eq!(
            err.kind(),
            std::io::ErrorKind::InvalidData,
            "V1 file without roots must be rejected as InvalidData, got kind {:?}",
            err.kind()
        );
    }

    // ── F03: V2 round-trip with support_dir: Some(AnchoredPath) ─────────────

    /// A V2 record carrying `support_dir: Some(AnchoredPath)` survives a full
    /// save/load round-trip with both `target.anchor`, `target.relative`,
    /// `support_dir.anchor`, and `support_dir.relative` intact.
    ///
    /// Requirement: F03 (V2 round-trip with support_dir preserved).
    #[test]
    fn f03_v2_round_trip_preserves_support_dir_anchor_and_relative() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");

        let mut st = InstallState::load(&path).unwrap();
        st.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "multi-file-rule".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("multi-file-rule", 'c')),
            dev: false,
            outputs: vec![ClientOutput {
                client: "claude".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: ".claude/rules/multi-file-rule.md".to_string(),
                },
                content_hash: Algorithm::Sha256.hash(b"f03-hash"),
                support_dir: Some(AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: ".claude/rules/multi-file-rule".to_string(),
                }),
                entry: None,
                adopted: false,
                element: None,
            }],
        });
        st.save().unwrap();

        let reloaded = InstallState::load(&path).unwrap();
        let got = reloaded
            .get(ArtifactKind::Rule, "multi-file-rule")
            .expect("record present after round-trip");
        assert_eq!(got.outputs.len(), 1);
        let out = &got.outputs[0];
        assert_eq!(out.target.anchor, PathAnchor::Workspace);
        assert_eq!(out.target.relative, ".claude/rules/multi-file-rule.md");
        let sd = out
            .support_dir
            .as_ref()
            .expect("support_dir must be Some after round-trip");
        assert_eq!(sd.anchor, PathAnchor::Workspace);
        assert_eq!(sd.relative, ".claude/rules/multi-file-rule");
        assert_eq!(out.content_hash, Algorithm::Sha256.hash(b"f03-hash"));
    }

    // ── F04: V1 migration with support_dir under workspace ───────────────────

    /// V1 migration where a `clients[0].support_dir` is set under the
    /// workspace: the migrated output's `support_dir` is
    /// `Some(AnchoredPath { anchor: Workspace, .. })` and `content_hash`
    /// is preserved unchanged.
    ///
    /// Requirement: F04 (V1 support_dir migration).
    #[test]
    fn f04_v1_migration_support_dir_under_workspace_anchored_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("f04_ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let grim_home = dir.path().join("f04_grim");
        std::fs::create_dir_all(grim_home.join("state/projects")).unwrap();

        let config_path = workspace.join("grimoire.toml");
        let legacy_path = InstallState::legacy_project_path(&grim_home.join("state"), &config_path);
        std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();

        let hash = "f".repeat(64);
        let ws = workspace.to_string_lossy();
        // V1 JSON with a populated clients entry that includes a support_dir
        // under the workspace.
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"rule","name":"multi","pinned":"localhost:5000/multi@sha256:{sha}","target":"{ws}/.claude/rules/multi.md","content_hash":"sha256:{hash}","clients":[{{"client":"claude","target":"{ws}/.claude/rules/multi.md","content_hash":"sha256:{hash}","support_dir":"{ws}/.claude/rules/multi"}}]}}]}}"#,
            sha = "4".repeat(64),
            ws = ws,
            hash = hash,
        );
        std::fs::write(&legacy_path, v1_json).unwrap();

        let st = InstallState::load_project(&workspace, &grim_home, &config_path).unwrap();

        let rec = st
            .get(ArtifactKind::Rule, "multi")
            .expect("record present after V1 migration");
        assert_eq!(rec.outputs.len(), 1);
        assert_eq!(
            rec.outputs[0].content_hash,
            Digest::Sha256(hash),
            "content_hash must be UNCHANGED"
        );
        let sd = rec.outputs[0]
            .support_dir
            .as_ref()
            .expect("support_dir must be Some after migration");
        assert_eq!(
            sd.anchor,
            PathAnchor::Workspace,
            "support_dir under workspace must anchor to Workspace"
        );
        assert_eq!(sd.relative, ".claude/rules/multi");
    }

    // ── F08: V1 mixed — target anchorable, support_dir unanchorable ──────────

    /// V1 record where the `target` is anchorable (under workspace) but the
    /// `support_dir` is NOT under any known anchor (external path): the WHOLE
    /// output is dropped, not just the support dir. The stored
    /// `content_hash` covered the combined index + support-dir footprint, so
    /// keeping the output with a target-only footprint would report the rule
    /// as `modified` forever (false drift). Because this was the record's
    /// only output, the record itself is dropped (existing zero-output
    /// logic), and the conversion is marked lossy.
    ///
    /// Requirement: F08 (V1 mixed anchorability) / Codex-3 correctness fix.
    #[test]
    fn f08_v1_mixed_target_anchorable_support_dir_unanchorable_output_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("f08_ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let grim_home = dir.path().join("f08_grim");
        std::fs::create_dir_all(grim_home.join("state/projects")).unwrap();

        let config_path = workspace.join("grimoire.toml");
        let legacy_path = InstallState::legacy_project_path(&grim_home.join("state"), &config_path);
        std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();

        let hash = "8".repeat(64);
        let ws = workspace.to_string_lossy();
        // Target is under workspace (anchorable); support_dir is under a
        // completely unrelated path (not under any anchor root).
        let unanchorable_sd = "/totally/unrelated/support_dir";
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"rule","name":"mixed","pinned":"localhost:5000/mixed@sha256:{sha}","target":"{ws}/.claude/rules/mixed.md","content_hash":"sha256:{hash}","clients":[{{"client":"claude","target":"{ws}/.claude/rules/mixed.md","content_hash":"sha256:{hash}","support_dir":"{sd}"}}]}}]}}"#,
            sha = "9".repeat(64),
            ws = ws,
            hash = hash,
            sd = unanchorable_sd,
        );
        std::fs::write(&legacy_path, v1_json).unwrap();

        let st = InstallState::load_project(&workspace, &grim_home, &config_path).unwrap();

        // The output (and thus the record, its only output) is dropped: a
        // target-only footprint would never match the combined V1 hash.
        assert!(
            st.get(ArtifactKind::Rule, "mixed").is_none(),
            "the output (and the record) must be dropped when the V1 support_dir is unanchorable"
        );
        // The conversion is lossy → a mutating command must preserve the
        // legacy file rather than reap it.
        assert!(
            st.legacy_migration_lossy(),
            "a conversion that dropped an output must be flagged lossy"
        );
    }

    // ── F3: ensure_project_state_dir errors when .grimoire is a file ─────────

    /// `ensure_project_state_dir` returns a descriptive error when `.grimoire`
    /// already exists as a regular file (not a directory).
    ///
    /// Without this check, `create_dir_all` returns an opaque OS error; the
    /// descriptive message tells the user what to remove.
    #[test]
    fn ensure_project_state_dir_errors_when_grimoire_is_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        // Plant a regular file at the .grimoire path.
        let grimoire_path = ws.join(".grimoire");
        std::fs::write(&grimoire_path, "oops").unwrap();

        let err = InstallState::ensure_project_state_dir(ws).expect_err("must fail when .grimoire is a file");
        assert_eq!(
            err.kind(),
            std::io::ErrorKind::AlreadyExists,
            "error kind must be AlreadyExists, got {:?}",
            err.kind()
        );
        let msg = err.to_string();
        assert!(
            msg.contains(".grimoire"),
            "error message must mention '.grimoire': {msg}"
        );
    }

    // ── B1: persist() is the single seam (lossy-reap guard cannot diverge) ────

    /// Build a project scope whose `load_project` produces a LOSSY migration.
    /// One V1 record with two clients: claude (anchorable under workspace) and
    /// opencode (path outside every anchor → dropped → lossy, record kept).
    /// Returns `(state, workspace, grim_home, config_path, legacy_path)` ready
    /// for a `persist` call. Modeled on `lossy_migration_persist_does_not_reap_legacy`.
    fn seed_lossy_project_scope(dir: &Path, slug: &str) -> (InstallState, PathBuf, PathBuf, PathBuf, PathBuf) {
        let workspace = dir.join(format!("{slug}_ws"));
        std::fs::create_dir_all(&workspace).unwrap();
        let grim_home = dir.join(format!("{slug}_grim"));
        std::fs::create_dir_all(grim_home.join("state/projects")).unwrap();

        let config_path = workspace.join("grimoire.toml");
        std::fs::write(&config_path, "[skills]\n").unwrap();
        let canonical = std::fs::canonicalize(&config_path).unwrap();
        let legacy_path = InstallState::legacy_project_path(&grim_home.join("state"), &canonical);
        std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();

        let hash = "a".repeat(64);
        let ws = workspace.to_string_lossy();
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"rule","name":"mixed","pinned":"localhost:5000/mixed@sha256:{sha}","target":"{ws}/.claude/rules/mixed.md","content_hash":"sha256:{hash}","clients":[{{"client":"claude","target":"{ws}/.claude/rules/mixed.md","content_hash":"sha256:{hash}"}},{{"client":"opencode","target":"/totally/unrelated/mixed.md","content_hash":"sha256:{hash}"}}]}}]}}"#,
            sha = "b".repeat(64),
            ws = ws,
            hash = hash,
        );
        std::fs::write(&legacy_path, v1_json).unwrap();

        let state = InstallState::load_project(&workspace, &grim_home, &config_path).unwrap();
        (state, workspace, grim_home, config_path, legacy_path)
    }

    /// Build a project scope whose `load_project` produces a NON-lossy
    /// migration. One V1 record, one client (claude under workspace) — fully
    /// anchorable, nothing dropped. Returns the same tuple as
    /// [`seed_lossy_project_scope`].
    fn seed_clean_project_scope(dir: &Path, slug: &str) -> (InstallState, PathBuf, PathBuf, PathBuf, PathBuf) {
        let workspace = dir.join(format!("{slug}_ws"));
        std::fs::create_dir_all(&workspace).unwrap();
        let grim_home = dir.join(format!("{slug}_grim"));
        std::fs::create_dir_all(grim_home.join("state/projects")).unwrap();

        let config_path = workspace.join("grimoire.toml");
        std::fs::write(&config_path, "[skills]\n").unwrap();
        let canonical = std::fs::canonicalize(&config_path).unwrap();
        let legacy_path = InstallState::legacy_project_path(&grim_home.join("state"), &canonical);
        std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();

        let hash = "a".repeat(64);
        let ws = workspace.to_string_lossy();
        let v1_json = format!(
            r#"{{"version":1,"records":[{{"kind":"rule","name":"clean","pinned":"localhost:5000/clean@sha256:{sha}","target":"{ws}/.claude/rules/clean.md","content_hash":"sha256:{hash}","clients":[]}}]}}"#,
            sha = "b".repeat(64),
            ws = ws,
            hash = hash,
        );
        std::fs::write(&legacy_path, v1_json).unwrap();

        let state = InstallState::load_project(&workspace, &grim_home, &config_path).unwrap();
        (state, workspace, grim_home, config_path, legacy_path)
    }

    /// REGRESSION (B1): a project-scope `persist` of a LOSSY migration must NOT
    /// reap the legacy file. The legacy file is the only surviving record of the
    /// dropped output, so it is preserved as a recovery breadcrumb. This is the
    /// behavior the TUI's hand-rolled copy lacked, turning recoverable loss into
    /// permanent loss; `persist` is now the single seam so the guard cannot
    /// diverge across the 3 CLI commands + TUI.
    #[test]
    fn persist_lossy_project_migration_does_not_reap_legacy() {
        let dir = tempfile::tempdir().unwrap();
        let (state, workspace, grim_home, config_path, legacy_path) = seed_lossy_project_scope(dir.path(), "p_lossy");

        assert!(state.legacy_migration_lossy(), "fixture must produce a lossy migration");
        let new_path = InstallState::project_state_path(&workspace);
        assert!(!new_path.exists(), "new state.json absent before persist");
        assert!(legacy_path.exists(), "legacy file present before persist");

        state
            .persist(ConfigScope::Project, &workspace, &grim_home, &config_path)
            .expect("persist must succeed");

        assert!(
            new_path.exists(),
            "persist writes the V2 state.json at the new location"
        );
        assert!(
            legacy_path.exists(),
            "a lossy migration must NOT reap the legacy file (recovery breadcrumb)"
        );
    }

    /// REGRESSION (B1): a project-scope `persist` of a NON-lossy migration DOES
    /// reap the legacy file (the relocation succeeded and nothing was lost, so
    /// no breadcrumb is needed).
    #[test]
    fn persist_clean_project_migration_reaps_legacy() {
        let dir = tempfile::tempdir().unwrap();
        let (state, workspace, grim_home, config_path, legacy_path) = seed_clean_project_scope(dir.path(), "p_clean");

        assert!(
            !state.legacy_migration_lossy(),
            "fixture must produce a non-lossy migration"
        );
        let new_path = InstallState::project_state_path(&workspace);
        assert!(!new_path.exists(), "new state.json absent before persist");
        assert!(legacy_path.exists(), "legacy file present before persist");

        state
            .persist(ConfigScope::Project, &workspace, &grim_home, &config_path)
            .expect("persist must succeed");

        assert!(
            new_path.exists(),
            "persist writes the V2 state.json at the new location"
        );
        assert!(
            !legacy_path.exists(),
            "a non-lossy migration reaps the legacy file after relocation"
        );
    }

    /// REGRESSION (B1): a GLOBAL-scope `persist` neither ensures a `.grimoire/`
    /// directory nor reaps a legacy project file — it is save-only. Proven by
    /// running `persist` in a workspace that has a (project) legacy file present:
    /// the legacy file survives, and no `.grimoire/` dir is created.
    #[test]
    fn persist_global_scope_neither_ensures_dir_nor_reaps() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("g_ws");
        std::fs::create_dir_all(&workspace).unwrap();
        let grim_home = dir.path().join("g_grim");
        let state_dir = grim_home.join("state");
        std::fs::create_dir_all(state_dir.join("projects")).unwrap();

        let config_path = workspace.join("grimoire.toml");
        std::fs::write(&config_path, "[skills]\n").unwrap();
        let canonical = std::fs::canonicalize(&config_path).unwrap();
        // Plant a legacy *project* file so we can prove a global persist leaves
        // it untouched (global scope never reaps the project legacy file).
        let legacy_path = InstallState::legacy_project_path(&state_dir, &canonical);
        std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
        std::fs::write(&legacy_path, r#"{"version":1,"records":[]}"#).unwrap();

        let global_path = InstallState::global_path(&state_dir);
        let mut state = InstallState::load(&global_path).unwrap();
        state.record(record("g-skill", ArtifactKind::Skill));

        state
            .persist(ConfigScope::Global, &workspace, &grim_home, &config_path)
            .expect("persist must succeed");

        assert!(global_path.is_file(), "global persist writes global.json");
        assert!(
            !workspace.join(".grimoire").exists(),
            "global scope must NOT create a project .grimoire/ directory"
        );
        assert!(
            legacy_path.exists(),
            "global scope must NOT reap the project legacy file"
        );
    }

    // ── W3: a newer on-disk version yields an actionable upgrade message ──────

    /// REGRESSION (W3): a V3 (newer-than-V2) state file is surfaced with an
    /// actionable "upgrade grim" message naming the version, not an opaque
    /// `InvalidData` from the `serde_repr` discriminant probe.
    #[test]
    fn newer_on_disk_version_reports_upgrade_message() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("global.json");
        std::fs::write(&path, r#"{"version":3,"records":[]}"#).unwrap();

        let err = InstallState::load(&path).expect_err("a newer version must be rejected");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        let msg = err.to_string();
        assert!(
            msg.contains("newer version"),
            "message must mention a newer version: {msg}"
        );
        assert!(msg.contains('3'), "message must name the on-disk version (3): {msg}");
    }

    // ── W5: `.copilot`-twice denormalization absence (defect class 4) ─────────

    /// REGRESSION (W5): a record with three distinct `ClientOutput`s
    /// (claude/copilot/opencode, distinct content hashes) round-trips with all
    /// three clients and hashes preserved, AND the serialized record carries NO
    /// top-level `target` or `content_hash` keys — proof the V1 denormalization
    /// (a top-level mirror of the first client) is gone. `outputs` is the single
    /// source of truth, so a second `.copilot` output can never collapse onto a
    /// denormalized mirror of the first.
    #[test]
    fn three_outputs_round_trip_with_no_denormalized_top_level_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");

        let mut st = InstallState::load(&path).unwrap();
        st.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "tri".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("tri", 'a')),
            dev: false,
            outputs: vec![
                ClientOutput {
                    client: "claude".to_string(),
                    target: AnchoredPath {
                        anchor: PathAnchor::Workspace,
                        relative: ".claude/rules/tri.md".to_string(),
                    },
                    content_hash: Algorithm::Sha256.hash(b"claude-bytes"),
                    support_dir: None,
                    entry: None,
                    adopted: false,
                    element: None,
                },
                ClientOutput {
                    client: "copilot".to_string(),
                    target: AnchoredPath {
                        anchor: PathAnchor::Workspace,
                        relative: ".github/instructions/tri.instructions.md".to_string(),
                    },
                    content_hash: Algorithm::Sha256.hash(b"copilot-bytes"),
                    support_dir: None,
                    entry: None,
                    adopted: false,
                    element: None,
                },
                ClientOutput {
                    client: "opencode".to_string(),
                    target: AnchoredPath {
                        anchor: PathAnchor::Workspace,
                        relative: ".opencode/rules/tri.md".to_string(),
                    },
                    content_hash: Algorithm::Sha256.hash(b"opencode-bytes"),
                    support_dir: None,
                    entry: None,
                    adopted: false,
                    element: None,
                },
            ],
        });
        st.save().unwrap();

        // Reload: all three distinct clients + distinct hashes survive.
        let reloaded = InstallState::load(&path).unwrap();
        let rec = reloaded
            .get(ArtifactKind::Rule, "tri")
            .expect("present after round-trip");
        assert_eq!(rec.outputs.len(), 3, "all three outputs survive the round-trip");

        let clients: std::collections::BTreeSet<&str> = rec.outputs.iter().map(|o| o.client.as_str()).collect();
        assert_eq!(clients.len(), 3, "three distinct clients");
        assert!(clients.contains("claude") && clients.contains("copilot") && clients.contains("opencode"));

        let hashes: std::collections::BTreeSet<&Digest> = rec.outputs.iter().map(|o| &o.content_hash).collect();
        assert_eq!(hashes.len(), 3, "three distinct content hashes");

        // Defect-class-4 proof: parse the on-disk bytes and assert the
        // serialized record has NO top-level `target` or `content_hash` keys
        // (the V1 denormalized mirror is gone).
        let bytes = std::fs::read(&path).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let record_value = value["records"][0]
            .as_object()
            .expect("each record serializes as a JSON object");
        assert!(
            !record_value.contains_key("target"),
            "the serialized record must NOT carry a top-level `target` key (denorm gone)"
        );
        assert!(
            !record_value.contains_key("content_hash"),
            "the serialized record must NOT carry a top-level `content_hash` key (denorm gone)"
        );
    }

    // ── Entry-typed outputs (MCP config registrations) ───────────────────

    /// A `ClientOutput` pointing at a managed entry inside `cfg`, hashed
    /// over `value`'s canonical serialization, for an arbitrary `client`
    /// name / config filename (so a TOML-spliced client can share this
    /// helper with the JSON-spliced ones below).
    fn entry_output_for(
        tmp: &std::path::Path,
        client: &str,
        filename: &str,
        pointer: &str,
        value: &serde_json::Value,
    ) -> (ClientOutput, AnchorRoots) {
        let roots = AnchorRoots {
            workspace: tmp.to_path_buf(),
            grim_home: tmp.join("grim-home"),
            vendor_roots: Default::default(),
            opencode_skills: None,
            claude_user_dir: None,
            agents_skills: None,
        };
        let out = ClientOutput {
            client: client.to_string(),
            target: AnchoredPath {
                anchor: PathAnchor::Workspace,
                relative: filename.to_string(),
            },
            content_hash: entry_value_hash(value).unwrap(),
            support_dir: None,
            entry: Some(pointer.to_string()),
            adopted: false,
            element: None,
        };
        (out, roots)
    }

    /// A Claude (JSON-spliced) `ClientOutput` pointing at a managed entry
    /// inside `.mcp.json`, hashed over `value`'s canonical serialization.
    fn entry_output(tmp: &std::path::Path, pointer: &str, value: &serde_json::Value) -> (ClientOutput, AnchorRoots) {
        entry_output_for(tmp, "claude", ".mcp.json", pointer, value)
    }

    /// An entry output is only ever read or spliced in place, never deleted,
    /// so its resolve follows the user's own symlink layout even when the
    /// caller asks for `Strict` — issue #117's shape on a vendor config.
    #[cfg(unix)]
    #[test]
    fn entry_output_resolves_through_a_symlinked_config_under_strict() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let value = serde_json::json!({"command": "grim"});
        let (out, roots) = entry_output(tmp.path(), "/mcpServers/grim", &value);
        let real = tmp.path().parent().unwrap().join(format!(
            "{}-dotfiles-mcp.json",
            tmp.path().file_name().unwrap().to_string_lossy()
        ));
        std::fs::write(&real, r#"{"mcpServers": {"grim": {"command": "grim"}}}"#).unwrap();
        symlink(&real, tmp.path().join(".mcp.json")).unwrap();

        assert!(
            out.is_present(ArtifactKind::Mcp, &roots, Containment::Strict).unwrap(),
            "the entry must be read through the link"
        );
        assert_eq!(
            out.current_hash(ArtifactKind::Skill, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash
        );
        assert_eq!(
            out.resolved_target(&roots, Containment::Strict).unwrap(),
            dunce::canonicalize(&real).unwrap(),
            "the splice target must be the real file"
        );
        std::fs::remove_file(&real).unwrap();
    }

    #[test]
    fn entry_hash_ignores_formatting_and_key_order() {
        let tmp = tempfile::tempdir().unwrap();
        let value = serde_json::json!({"command": "grim", "args": ["mcp"]});
        let (out, roots) = entry_output(tmp.path(), "/mcpServers/grim", &value);

        // Reordered keys, exotic whitespace, extra foreign keys: same hash.
        std::fs::write(
            tmp.path().join(".mcp.json"),
            "{\n  \"other\": 1,\n  \"mcpServers\": {\n    \"grim\": {\n\t\"args\":   [\"mcp\"],\n      \"command\": \"grim\"\n    }\n  }\n}\n",
        )
        .unwrap();
        assert!(out.is_present(ArtifactKind::Mcp, &roots, Containment::Strict).unwrap());
        assert_eq!(
            out.current_hash(ArtifactKind::Skill, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash
        );

        // A real value change flips the hash.
        std::fs::write(
            tmp.path().join(".mcp.json"),
            "{\"mcpServers\": {\"grim\": {\"command\": \"evil\", \"args\": [\"mcp\"]}}}",
        )
        .unwrap();
        assert!(out.is_present(ArtifactKind::Mcp, &roots, Containment::Strict).unwrap());
        assert_ne!(
            out.current_hash(ArtifactKind::Skill, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash
        );
    }

    #[test]
    fn presence_tells_a_missing_member_from_an_unreadable_file() {
        let tmp = tempfile::tempdir().unwrap();
        let value = serde_json::json!({"command": "grim"});
        let (out, roots) = entry_output(tmp.path(), "/mcpServers/grim", &value);
        let cfg = tmp.path().join(".mcp.json");
        let presence = |out: &ClientOutput| out.presence(ArtifactKind::Mcp, &roots, Containment::Strict).unwrap();

        assert!(matches!(presence(&out), Presence::Absent), "no file");
        std::fs::write(&cfg, "{\"mcpServers\": {\"other\": {}}}").unwrap();
        assert!(matches!(presence(&out), Presence::Absent), "file without the member");
        std::fs::write(&cfg, "{\"mcpServers\": {\"grim\": {}}}").unwrap();
        assert!(matches!(presence(&out), Presence::Present));

        // Non-UTF-8 bytes and unparseable text are both "cannot tell", and
        // `is_present` keeps folding them into `false` for its other callers.
        for bytes in [&[0xff_u8, 0xfe, 0x00][..], b"{"] {
            std::fs::write(&cfg, bytes).unwrap();
            assert!(matches!(presence(&out), Presence::Unreadable(_)), "{bytes:?}");
            assert!(!out.is_present(ArtifactKind::Mcp, &roots, Containment::Strict).unwrap());
        }
    }

    #[test]
    fn entry_presence_tracks_the_member_not_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let value = serde_json::json!({"command": "grim"});
        let (out, roots) = entry_output(tmp.path(), "/mcpServers/grim", &value);

        // No file at all.
        assert!(!out.is_present(ArtifactKind::Mcp, &roots, Containment::Strict).unwrap());
        // File present, member absent.
        std::fs::write(tmp.path().join(".mcp.json"), "{\"mcpServers\": {\"other\": {}}}").unwrap();
        assert!(!out.is_present(ArtifactKind::Mcp, &roots, Containment::Strict).unwrap());
        assert!(
            out.current_hash(ArtifactKind::Skill, &roots, Containment::Strict)
                .is_err(),
            "absent entry has no current hash"
        );
        // Unparseable file: absent, not an error (read-side degradation).
        std::fs::write(tmp.path().join(".mcp.json"), "not json {{{").unwrap();
        assert!(!out.is_present(ArtifactKind::Mcp, &roots, Containment::Strict).unwrap());
        // Member present.
        std::fs::write(
            tmp.path().join(".mcp.json"),
            "{\"mcpServers\": {\"grim\": {\"command\": \"grim\"}}}",
        )
        .unwrap();
        assert!(out.is_present(ArtifactKind::Mcp, &roots, Containment::Strict).unwrap());
    }

    #[test]
    fn vendor_owned_keys_are_invisible_to_the_hash_and_survive_a_rewrite() {
        let written = serde_json::json!({"command": "grim"});
        let on_disk = serde_json::json!({"command": "grim", "autoApprove": ["t"], "oauth": {"tokens": {}}});
        let keys = ["autoApprove", "oauth"];
        assert_eq!(
            entry_value_hash(&without_vendor_owned(&on_disk, &keys)).unwrap(),
            entry_value_hash(&written).unwrap()
        );
        assert_eq!(with_vendor_owned(&written, Some(&on_disk), &keys), on_disk);
        assert_eq!(
            without_vendor_owned(&on_disk, &[]),
            on_disk,
            "no keys: every other vendor unchanged"
        );
        assert_eq!(with_vendor_owned(&written, Some(&on_disk), &[]), written);
    }

    #[test]
    fn entry_value_hash_is_sorted_key_canonical() {
        // Guard: serde_json without `preserve_order` serializes maps
        // sorted-key, which the semantic drift check depends on. A future
        // `preserve_order` feature flip must fail here loudly.
        let a: serde_json::Value = serde_json::from_str("{\"z\": 1, \"a\": {\"y\": 2, \"b\": 3}}").unwrap();
        assert_eq!(serde_json::to_string(&a).unwrap(), "{\"a\":{\"b\":3,\"y\":2},\"z\":1}");
        let b: serde_json::Value = serde_json::from_str("{\"a\": {\"b\": 3, \"y\": 2}, \"z\": 1}").unwrap();
        assert_eq!(entry_value_hash(&a).unwrap(), entry_value_hash(&b).unwrap());
    }

    #[test]
    fn entry_field_stays_off_the_wire_when_absent() {
        // A state file without MCP artifacts must stay byte-identical to
        // pre-entry grim: `entry` is skip_serializing_if.
        let out = ClientOutput {
            client: "claude".to_string(),
            target: AnchoredPath {
                anchor: PathAnchor::Workspace,
                relative: ".claude/rules/r.md".to_string(),
            },
            content_hash: Algorithm::Sha256.hash(b"x"),
            support_dir: None,
            entry: None,
            adopted: false,
            element: None,
        };
        let json = serde_json::to_string(&out).unwrap();
        assert!(!json.contains("entry"), "absent entry must not serialize: {json}");
        let round: ClientOutput = serde_json::from_str(&json).unwrap();
        assert_eq!(round, out);
    }

    // ── C3.9 leftover: TOML dispatch on the read side (Codex) ────────────

    /// The MCP status badge and the settings-value read both see through a
    /// byte-order mark on a Claude file.
    #[test]
    fn a_bom_prefixed_claude_file_is_read_for_an_mcp_entry_and_a_settings_value() {
        use crate::install::vendor::McpConfigFormat::Json;

        let tmp = tempfile::tempdir().unwrap();
        let mcp = tmp.path().join(".claude.json");
        std::fs::write(&mcp, "\u{feff}{\"mcpServers\": {\"grim\": {\"command\": \"grim\"}}}").unwrap();
        let value = read_entry_value(&mcp, "/mcpServers/grim", ArtifactKind::Mcp, None, Json)
            .unwrap()
            .expect("member present past the BOM");
        assert_eq!(value["command"], "grim");
        assert_eq!(
            current_entry_hash(&mcp, "/mcpServers/grim", ArtifactKind::Mcp, None, Json, &[]).unwrap(),
            entry_value_hash(&value).unwrap()
        );

        let settings = tmp.path().join("settings.json");
        std::fs::write(&settings, "\u{feff}{\"permissions\": {\"deny\": [\"Bash\"]}}").unwrap();
        let deny = read_entry_value(&settings, "/permissions/deny", ArtifactKind::Settings, None, Json)
            .unwrap()
            .expect("settings value present past the BOM");
        assert_eq!(deny, serde_json::json!(["Bash"]));
    }

    #[test]
    fn read_entry_value_and_current_entry_hash_direct_toml() {
        use crate::install::vendor::McpConfigFormat;

        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("config.toml");
        std::fs::write(&cfg, "[mcp_servers.grim]\ncommand = \"grim\"\n").unwrap();

        let value = read_entry_value(
            &cfg,
            "/mcp_servers/grim",
            ArtifactKind::Mcp,
            None,
            McpConfigFormat::Toml,
        )
        .unwrap()
        .expect("member present");
        assert_eq!(value["command"], "grim");

        let hash = current_entry_hash(
            &cfg,
            "/mcp_servers/grim",
            ArtifactKind::Mcp,
            None,
            McpConfigFormat::Toml,
            &[],
        )
        .unwrap();
        assert_eq!(hash, entry_value_hash(&value).unwrap());

        // Absent member surfaces as NotFound (missing-vs-modified precedence).
        let err = current_entry_hash(
            &cfg,
            "/mcp_servers/absent",
            ArtifactKind::Mcp,
            None,
            McpConfigFormat::Toml,
            &[],
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn an_unparseable_toml_config_is_invalid_data_not_absent() {
        use crate::install::vendor::McpConfigFormat;

        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("config.toml");
        std::fs::write(&cfg, "[mcp_servers.x\n").unwrap();

        let err = read_entry_value(&cfg, "/mcp_servers/x", ArtifactKind::Mcp, None, McpConfigFormat::Toml).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        let err = current_entry_hash(
            &cfg,
            "/mcp_servers/x",
            ArtifactKind::Mcp,
            None,
            McpConfigFormat::Toml,
            &[],
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        // `is_present` still reads the unparseable file as absent.
        let (out, roots) = entry_output_for(
            tmp.path(),
            "codex",
            "config.toml",
            "/mcp_servers/x",
            &serde_json::json!({}),
        );
        assert!(!out.is_present(ArtifactKind::Mcp, &roots, Containment::Strict).unwrap());
    }

    #[test]
    fn client_output_dispatches_to_toml_for_codex_entries() {
        // End-to-end proof (through the public `is_present`/`current_hash`
        // seam) that a Codex `ClientOutput` reads its managed member back
        // via the TOML splice engine, not the JSON one.
        let tmp = tempfile::tempdir().unwrap();
        let value = serde_json::json!({"command": "grim", "args": ["mcp"]});
        let (out, roots) = entry_output_for(tmp.path(), "codex", ".codex/config.toml", "/mcp_servers/grim", &value);

        std::fs::create_dir_all(tmp.path().join(".codex")).unwrap();
        std::fs::write(
            tmp.path().join(".codex/config.toml"),
            "model = \"gpt-5-codex\"\n\n[mcp_servers.grim]\nargs = [\"mcp\"]\ncommand = \"grim\"\n",
        )
        .unwrap();
        assert!(out.is_present(ArtifactKind::Mcp, &roots, Containment::Strict).unwrap());
        assert_eq!(
            out.current_hash(ArtifactKind::Skill, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash,
            "reordered TOML keys/foreign content must still match semantically"
        );

        std::fs::write(
            tmp.path().join(".codex/config.toml"),
            "[mcp_servers.grim]\ncommand = \"evil\"\n",
        )
        .unwrap();
        assert_ne!(
            out.current_hash(ArtifactKind::Skill, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash
        );
    }

    #[test]
    fn mcp_format_falls_back_to_json_for_unparsable_client_string() {
        // A client string that does not name a supported `ClientTarget`
        // (a legacy or corrupt recorded value) must not fail the read: the
        // `mcp_format()` `unwrap_or_default()` fallback treats it as JSON,
        // matching the pre-Codex wire contract.
        let tmp = tempfile::tempdir().unwrap();
        let value = serde_json::json!({"command": "grim"});
        let (out, roots) = entry_output_for(tmp.path(), "not-a-real-client", ".mcp.json", "/mcpServers/grim", &value);
        std::fs::write(
            tmp.path().join(".mcp.json"),
            "{\"mcpServers\": {\"grim\": {\"command\": \"grim\"}}}",
        )
        .unwrap();
        assert!(
            out.is_present(ArtifactKind::Mcp, &roots, Containment::Strict).unwrap(),
            "JSON fallback must parse the file"
        );
        assert_eq!(
            out.current_hash(ArtifactKind::Skill, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash
        );
    }

    // ── Settings pieces: the record, the hash, the read path ─────────────

    const SET_POINTER: &str = "/permissions/deny";
    const SET_ELEMENT: &str = "Bash(rm:*)";

    /// A Claude output recording a settings piece at `settings.json`, hashed
    /// over `value` the way the rule engine records it.
    fn settings_output(
        tmp: &std::path::Path,
        pointer: &str,
        element: Option<&str>,
        value: &serde_json::Value,
    ) -> (ClientOutput, AnchorRoots) {
        let (mut out, roots) = entry_output_for(tmp, "claude", "settings.json", pointer, value);
        out.content_hash = settings_value_hash(value);
        out.element = element.map(str::to_string);
        (out, roots)
    }

    fn set_element_output(tmp: &std::path::Path) -> (ClientOutput, AnchorRoots) {
        let value = serde_json::Value::String(SET_ELEMENT.to_string());
        settings_output(tmp, SET_POINTER, Some(SET_ELEMENT), &value)
    }

    fn read_settings_toml(text: &str, pointer: &str) -> Option<serde_json::Value> {
        use crate::install::vendor::McpConfigFormat;

        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("config.toml");
        std::fs::write(&cfg, text).unwrap();
        read_entry_value(&cfg, pointer, ArtifactKind::Settings, None, McpConfigFormat::Toml).unwrap()
    }

    /// Bytes a grim without `element` wrote: every optional output field in
    /// use, `save`'s `(name, kind)` order, its pretty print, no final newline.
    fn pre_existing_state() -> String {
        let (a, b, c, d) = ("a".repeat(64), "b".repeat(64), "c".repeat(64), "d".repeat(64));
        format!(
            r#"{{
  "version": 2,
  "records": [
    {{
      "kind": "mcp",
      "name": "a-server",
      "pinned": "localhost:5000/a-server@sha256:{a}",
      "outputs": [
        {{
          "client": "claude",
          "target": {{
            "anchor": "workspace",
            "relative": ".mcp.json"
          }},
          "content_hash": "sha256:{b}",
          "entry": "/mcpServers/a-server",
          "adopted": true
        }},
        {{
          "client": "codex",
          "target": {{
            "anchor": "workspace",
            "relative": ".codex/config.toml"
          }},
          "content_hash": "sha256:{c}",
          "entry": "/mcp_servers/a-server"
        }}
      ]
    }},
    {{
      "kind": "skill",
      "name": "local",
      "path": "./skills/local",
      "hash": "sha256:{d}",
      "dev": true,
      "outputs": [
        {{
          "client": "claude",
          "target": {{
            "anchor": "workspace",
            "relative": ".claude/skills/local"
          }},
          "content_hash": "sha256:{b}"
        }}
      ]
    }},
    {{
      "kind": "rule",
      "name": "style",
      "pinned": "localhost:5000/style@sha256:{a}",
      "outputs": [
        {{
          "client": "claude",
          "target": {{
            "anchor": "workspace",
            "relative": ".claude/rules/style.md"
          }},
          "content_hash": "sha256:{c}",
          "support_dir": {{
            "anchor": "workspace",
            "relative": ".claude/rules/style"
          }}
        }}
      ]
    }}
  ]
}}"#
        )
    }

    #[test]
    fn a_pre_existing_state_file_round_trips_byte_identical() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("state.json");
        std::fs::write(&path, pre_existing_state()).unwrap();

        let state = InstallState::load(&path).unwrap();
        assert_eq!(state.records.len(), 3, "the fixture loads whole");
        std::fs::remove_file(&path).unwrap();
        state.save().unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), pre_existing_state());
    }

    #[test]
    fn element_is_omitted_when_none_and_round_trips_when_set() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut out, _) = set_element_output(tmp.path());

        let set = serde_json::to_string(&out).unwrap();
        assert!(set.ends_with(r#""element":"Bash(rm:*)"}"#), "{set}");
        assert_eq!(serde_json::from_str::<ClientOutput>(&set).unwrap(), out);

        out.element = None;
        let unset = serde_json::to_string(&out).unwrap();
        assert!(!unset.contains("element"), "{unset}");
        assert_eq!(serde_json::from_str::<ClientOutput>(&unset).unwrap(), out);
    }

    #[test]
    fn one_and_one_point_zero_hash_equal_under_settings_and_differ_under_mcp() {
        let (int, float) = (serde_json::json!(1), serde_json::json!(1.0));
        assert_eq!(settings_value_hash(&int), settings_value_hash(&float));
        assert_ne!(entry_value_hash(&int).unwrap(), entry_value_hash(&float).unwrap());
    }

    #[test]
    fn settings_value_hash_canonicalises_inside_objects_and_arrays() {
        let file = serde_json::json!({"a": {"b": [1.0, {"c": -2.0}]}, "z": 0.0});
        let wanted = serde_json::json!({"a": {"b": [1, {"c": -2}]}, "z": 0});
        assert_eq!(settings_value_hash(&file), settings_value_hash(&wanted));
    }

    #[test]
    fn settings_value_hash_canonicalises_across_the_whole_integer_range() {
        let negative_zero = serde_json::json!(-0.0);
        assert_eq!(
            settings_value_hash(&negative_zero),
            settings_value_hash(&serde_json::json!(0))
        );

        let below_i64 = serde_json::json!(-9_223_372_036_854_775_808.0_f64);
        let i64_min = serde_json::json!(i64::MIN);
        assert_eq!(settings_value_hash(&below_i64), settings_value_hash(&i64_min));

        let above_i64 = serde_json::json!(9_223_372_036_854_775_808.0_f64);
        let u64_value = serde_json::json!(9_223_372_036_854_775_808_u64);
        assert_eq!(settings_value_hash(&above_i64), settings_value_hash(&u64_value));
    }

    #[test]
    fn settings_value_hash_keeps_a_fraction_and_a_float_past_every_integer() {
        assert_ne!(
            settings_value_hash(&serde_json::json!(1.5)),
            settings_value_hash(&serde_json::json!(1))
        );
        let huge = serde_json::json!(1e300);
        assert_eq!(
            settings_value_hash(&huge),
            settings_value_hash(&serde_json::json!(1e300))
        );
        let past_u64 = serde_json::json!(18_446_744_073_709_551_616.0_f64);
        assert_ne!(
            settings_value_hash(&past_u64),
            settings_value_hash(&serde_json::json!(u64::MAX)),
            "2^64 must not saturate onto u64::MAX"
        );
    }

    #[test]
    fn settings_value_hash_is_blind_to_key_order() {
        let a: serde_json::Value = serde_json::from_str(r#"{"b": 1, "a": 2}"#).unwrap();
        let b: serde_json::Value = serde_json::from_str(r#"{"a": 2, "b": 1}"#).unwrap();
        assert_eq!(settings_value_hash(&a), settings_value_hash(&b));
    }

    #[test]
    fn a_one_segment_toml_pointer_reads_under_settings_and_stays_absent_under_mcp() {
        use crate::install::vendor::McpConfigFormat;

        let text = "model = \"gpt-5\"\n";
        assert_eq!(read_settings_toml(text, "/model"), Some(serde_json::json!("gpt-5")));

        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("config.toml");
        std::fs::write(&cfg, text).unwrap();
        let mcp = read_entry_value(&cfg, "/model", ArtifactKind::Mcp, None, McpConfigFormat::Toml).unwrap();
        assert_eq!(mcp, None, "the two-segment read path is unchanged");
    }

    #[test]
    fn a_deep_toml_pointer_reads_under_settings() {
        let text = "[tui]\nnotifications.sound.enabled = true\n";
        assert_eq!(
            read_settings_toml(text, "/tui/notifications/sound/enabled"),
            Some(serde_json::json!(true))
        );
        assert_eq!(read_settings_toml(text, "/tui/notifications/sound/volume"), None);
    }

    #[test]
    fn an_escaped_settings_pointer_reads_its_decoded_member() {
        let tmp = tempfile::tempdir().unwrap();
        let value = serde_json::json!(true);
        let (out, roots) = settings_output(tmp.path(), "/enabledPlugins/a~1b~0c", None, &value);
        std::fs::write(
            tmp.path().join("settings.json"),
            r#"{"enabledPlugins": {"a/b~c": true}}"#,
        )
        .unwrap();

        assert!(
            out.is_present(ArtifactKind::Settings, &roots, Containment::Strict)
                .unwrap()
        );
        assert_eq!(
            out.current_hash(ArtifactKind::Settings, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash
        );
    }

    #[test]
    fn a_settings_pointer_under_a_non_container_reads_absent() {
        let tmp = tempfile::tempdir().unwrap();
        let (out, roots) = settings_output(tmp.path(), "/permissions/defaultMode", None, &serde_json::json!("plan"));
        std::fs::write(tmp.path().join("settings.json"), r#"{"permissions": "none"}"#).unwrap();

        assert!(
            !out.is_present(ArtifactKind::Settings, &roots, Containment::Strict)
                .unwrap()
        );
    }

    #[test]
    fn a_malformed_settings_pointer_reads_absent() {
        let tmp = tempfile::tempdir().unwrap();
        let (out, roots) = settings_output(tmp.path(), "model", None, &serde_json::json!("opus"));
        std::fs::write(tmp.path().join("settings.json"), r#"{"model": "opus"}"#).unwrap();

        assert!(
            !out.is_present(ArtifactKind::Settings, &roots, Containment::Strict)
                .unwrap()
        );
    }

    #[test]
    fn a_set_element_reads_present_and_hashes_as_recorded() {
        let tmp = tempfile::tempdir().unwrap();
        let (out, roots) = set_element_output(tmp.path());
        std::fs::write(
            tmp.path().join("settings.json"),
            r#"{"permissions": {"deny": ["Read(.env)", "Bash(rm:*)"]}}"#,
        )
        .unwrap();

        assert!(
            out.is_present(ArtifactKind::Settings, &roots, Containment::Strict)
                .unwrap()
        );
        assert_eq!(
            out.current_hash(ArtifactKind::Settings, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash,
            "a foreign sibling is never compared"
        );
    }

    #[test]
    fn a_set_element_reads_from_a_toml_array() {
        use crate::install::vendor::McpConfigFormat;

        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("config.toml");
        std::fs::write(&cfg, "[shell]\nallow = [\"ls\", \"cat\"]\nbare = \"ls\"\n").unwrap();
        let read = |pointer, element| {
            read_entry_value(&cfg, pointer, ArtifactKind::Settings, element, McpConfigFormat::Toml).unwrap()
        };

        assert_eq!(read("/shell/allow", Some("ls")), Some(serde_json::json!("ls")));
        assert_eq!(read("/shell/allow", Some("rm")), None);
        assert_eq!(read("/shell/bare", Some("ls")), None);
    }

    /// Asserts a missing piece the way every reader sees it: not present, and
    /// `NotFound` so the caller's missing-vs-modified precedence holds.
    fn assert_reads_missing(out: &ClientOutput, roots: &AnchorRoots, file: &str) {
        assert!(
            !out.is_present(ArtifactKind::Settings, roots, Containment::Strict)
                .unwrap(),
            "{file}"
        );
        match out.current_hash(ArtifactKind::Settings, roots, Containment::Strict) {
            Err(AnchorError::Io { source, .. }) => assert_eq!(source.kind(), io::ErrorKind::NotFound, "{file}"),
            other => panic!("expected NotFound for {file}, got {other:?}"),
        }
    }

    #[test]
    fn a_set_element_reads_absent_without_its_array() {
        let tmp = tempfile::tempdir().unwrap();
        let (out, roots) = set_element_output(tmp.path());
        for file in ["{}", r#"{"permissions": {}}"#, r#"{"permissions": 3}"#] {
            std::fs::write(tmp.path().join("settings.json"), file).unwrap();
            assert_reads_missing(&out, &roots, file);
        }
    }

    #[test]
    fn a_set_element_reads_absent_beside_only_its_siblings() {
        let tmp = tempfile::tempdir().unwrap();
        let (out, roots) = set_element_output(tmp.path());
        let file = r#"{"permissions": {"deny": ["Read(.env)", "Bash(rm:*) ", 7]}}"#;
        std::fs::write(tmp.path().join("settings.json"), file).unwrap();

        assert_reads_missing(&out, &roots, file);
    }

    #[test]
    fn a_bare_string_equal_to_the_element_reads_absent() {
        let tmp = tempfile::tempdir().unwrap();
        let (out, roots) = set_element_output(tmp.path());
        let file = r#"{"permissions": {"deny": "Bash(rm:*)"}}"#;
        std::fs::write(tmp.path().join("settings.json"), file).unwrap();

        assert_reads_missing(&out, &roots, file);
    }

    #[test]
    fn a_nested_array_never_answers_for_the_element() {
        let tmp = tempfile::tempdir().unwrap();
        let (out, roots) = set_element_output(tmp.path());
        let file = r#"{"permissions": {"deny": [["Bash(rm:*)"], {"x": "Bash(rm:*)"}]}}"#;
        std::fs::write(tmp.path().join("settings.json"), file).unwrap();

        assert_reads_missing(&out, &roots, file);
    }

    #[test]
    fn a_settings_value_matches_across_number_spellings_on_the_read_path() {
        let tmp = tempfile::tempdir().unwrap();
        let value = serde_json::json!({"timeout": 1});
        let (mut out, roots) = settings_output(tmp.path(), "/sandbox/limits", None, &value);
        std::fs::write(
            tmp.path().join("settings.json"),
            r#"{"sandbox": {"limits": {"timeout": 1.0}}}"#,
        )
        .unwrap();

        assert_eq!(
            out.current_hash(ArtifactKind::Settings, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash
        );

        out.content_hash = entry_value_hash(&value).unwrap();
        assert_ne!(
            out.current_hash(ArtifactKind::Mcp, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash,
            "the MCP hash keeps telling them apart"
        );
    }

    #[test]
    fn a_settings_read_keeps_a_key_the_mcp_read_strips() {
        let tmp = tempfile::tempdir().unwrap();
        let wanted = serde_json::json!({"command": "grim"});
        let (mut out, roots) = entry_output_for(tmp.path(), "droid", "settings.json", "/mcpServers/grim", &wanted);
        std::fs::write(
            tmp.path().join("settings.json"),
            r#"{"mcpServers": {"grim": {"command": "grim", "disabled": true}}}"#,
        )
        .unwrap();
        assert_eq!(
            out.current_hash(ArtifactKind::Mcp, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash,
            "control: Droid owns `disabled` inside an MCP entry"
        );

        out.content_hash = settings_value_hash(&wanted);
        assert_ne!(
            out.current_hash(ArtifactKind::Settings, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash,
            "a settings piece has no vendor-owned keys"
        );
    }

    #[test]
    fn an_unparseable_settings_file_errs_to_current_hash_and_reads_absent_to_is_present() {
        let tmp = tempfile::tempdir().unwrap();
        let (out, roots) = set_element_output(tmp.path());
        std::fs::write(tmp.path().join("settings.json"), "not json {{{").unwrap();

        assert!(
            !out.is_present(ArtifactKind::Settings, &roots, Containment::Strict)
                .unwrap()
        );
        match out.current_hash(ArtifactKind::Settings, &roots, Containment::Strict) {
            Err(AnchorError::Io { source, .. }) => assert_eq!(source.kind(), io::ErrorKind::InvalidData),
            other => panic!("expected InvalidData, got {other:?}"),
        }
    }

    #[test]
    fn entry_format_answers_the_settings_format_under_settings() {
        use crate::install::vendor::McpConfigFormat;

        let tmp = tempfile::tempdir().unwrap();
        let value = serde_json::json!({});
        let (codex, _) = entry_output_for(tmp.path(), "codex", "config.toml", "/a/b", &value);
        assert_eq!(codex.entry_format(ArtifactKind::Mcp), McpConfigFormat::Toml);
        assert_eq!(
            codex.entry_format(ArtifactKind::Settings),
            ClientTarget::Codex.vendor().settings_config_format()
        );

        let (unknown, _) = entry_output_for(tmp.path(), "not-a-real-client", "x.json", "/a/b", &value);
        assert_eq!(unknown.entry_format(ArtifactKind::Settings), McpConfigFormat::Json);
    }

    #[test]
    fn entry_vendor_owned_keys_are_empty_under_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let value = serde_json::json!({});
        let (droid, _) = entry_output_for(tmp.path(), "droid", "settings.json", "/a/b", &value);
        assert!(!droid.entry_vendor_owned_keys(ArtifactKind::Mcp).is_empty(), "control");
        assert!(droid.entry_vendor_owned_keys(ArtifactKind::Settings).is_empty());
    }

    #[test]
    fn an_own_file_settings_output_hashes_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("grim-x.rules");
        let rules = "prefix_rule(pattern = [\"ls\"])\n";
        std::fs::write(&file, rules).unwrap();
        let (mut out, roots) = settings_output(tmp.path(), "/", None, &serde_json::json!({}));
        out.target.relative = "grim-x.rules".to_string();
        out.entry = None;
        out.content_hash = own_file_hash(rules.as_bytes());

        assert!(
            out.is_present(ArtifactKind::Settings, &roots, Containment::Strict)
                .unwrap()
        );
        assert_eq!(
            out.current_hash(ArtifactKind::Settings, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash
        );

        std::fs::write(&file, "edited\n").unwrap();
        assert_ne!(
            out.current_hash(ArtifactKind::Settings, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash
        );
    }

    /// A record written before `.grimignore` existed hashed every file,
    /// including a `.pyc` the artifact shipped. The filtered walk no longer
    /// sees that file, so `current_hash` must fall back to the unfiltered
    /// digest when it reproduces the record — and still report real drift.
    #[test]
    fn legacy_unfiltered_record_is_not_drift() {
        use crate::install::content_hash::footprint_hash_unfiltered;

        let tmp = tempfile::tempdir().unwrap();
        let skill = tmp.path().join(".claude/skills/s");
        std::fs::create_dir_all(skill.join("__pycache__")).unwrap();
        std::fs::write(skill.join("SKILL.md"), "---\nname: s\n---\n").unwrap();
        std::fs::write(skill.join("__pycache__/x.cpython-313.pyc"), "shipped").unwrap();
        let (mut out, roots) = entry_output_for(tmp.path(), "claude", ".claude/skills/s", "/", &serde_json::json!({}));
        out.entry = None;
        out.content_hash = footprint_hash_unfiltered(&skill, None).unwrap();

        assert_eq!(
            out.current_hash(ArtifactKind::Skill, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash
        );

        std::fs::write(skill.join("SKILL.md"), "---\nname: s\n---\nedited\n").unwrap();
        assert_ne!(
            out.current_hash(ArtifactKind::Skill, &roots, Containment::Strict)
                .unwrap(),
            out.content_hash
        );
    }

    // ── State load rule ─────────────────────────────────────────────────────

    const ALL_KINDS: [ArtifactKind; 6] = [
        ArtifactKind::Skill,
        ArtifactKind::Rule,
        ArtifactKind::Agent,
        ArtifactKind::Mcp,
        ArtifactKind::Bundle,
        ArtifactKind::Hook,
    ];
    const HOOK_KEY: &str = "d6315ff4c8b678d6315ff4c8b678d6315ff4c8b678d6315ff4c8b678d6315ff4";

    fn anchored(client: &str, anchor: PathAnchor, relative: &str) -> ClientOutput {
        ClientOutput {
            client: client.to_string(),
            target: AnchoredPath {
                anchor,
                relative: relative.to_string(),
            },
            content_hash: Algorithm::Sha256.hash(relative.as_bytes()),
            support_dir: None,
            entry: None,
            adopted: false,
            element: None,
        }
    }

    fn workspace_output(client: &str, relative: &str) -> ClientOutput {
        anchored(client, PathAnchor::Workspace, relative)
    }

    fn member_output(client: &str, relative: &str, pointer: &str) -> ClientOutput {
        ClientOutput {
            entry: Some(pointer.to_string()),
            ..workspace_output(client, relative)
        }
    }

    fn record_of(kind: ArtifactKind, name: &str, outputs: Vec<ClientOutput>) -> InstallRecord {
        InstallRecord {
            kind,
            name: name.to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned(name, 'c')),
            dev: false,
            outputs,
        }
    }

    fn state_at(path: PathBuf, records: Vec<InstallRecord>) -> InstallState {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        InstallState {
            path,
            records: records.into_iter().map(|r| ((r.kind, r.name.clone()), r)).collect(),
            settings_store: SettingsStore::Inline,
            legacy_migration_lossy: false,
            withheld: WithheldOutputs::new(),
        }
    }

    /// `records` through a real save and a real project load.
    fn reload_project(workspace: &Path, records: Vec<InstallRecord>) -> InstallState {
        state_at(InstallState::project_state_path(workspace), records)
            .save()
            .unwrap();
        InstallState::load_project(workspace, &workspace.join("grim"), &workspace.join("grimoire.toml")).unwrap()
    }

    /// The outputs of the one project record `(kind, "x")` after a reload.
    fn surviving(kind: ArtifactKind, outputs: Vec<ClientOutput>) -> Vec<ClientOutput> {
        let tmp = tempfile::tempdir().unwrap();
        let st = reload_project(tmp.path(), vec![record_of(kind, "x", outputs)]);
        st.get(kind, "x").expect("a zero-output record stays").outputs.clone()
    }

    fn project_roots(workspace: &Path) -> AnchorRoots {
        AnchorRoots {
            workspace: workspace.to_path_buf(),
            grim_home: workspace.join("grim"),
            vendor_roots: Default::default(),
            opencode_skills: None,
            claude_user_dir: None,
            agents_skills: None,
        }
    }

    /// Global roots agreeing with what `path_for` reads from the environment,
    /// as `AnchorRoots::resolve` does in production. Nothing here is opened.
    fn global_roots(grim_home: &Path) -> AnchorRoots {
        let mut vendor_roots: BTreeMap<&'static str, PathBuf> = ClientTarget::ALL
            .iter()
            .map(|c| (c.vendor().name(), grim_home.join("vendor").join(c.as_str())))
            .collect();
        vendor_roots.insert(
            "claude",
            crate::install::vendor_claude::scope_root(grim_home, ConfigScope::Global),
        );
        AnchorRoots {
            workspace: grim_home.to_path_buf(),
            grim_home: grim_home.to_path_buf(),
            vendor_roots,
            opencode_skills: Some(grim_home.join("opencode").join("skills")),
            claude_user_dir: Some(grim_home.join("user")),
            agents_skills: Some(grim_home.join("agents-skills")),
        }
    }

    fn reload_global(grim_home: &Path, records: Vec<InstallRecord>) -> InstallState {
        let path = grim_home.join("state").join("global.json");
        state_at(path.clone(), records).save().unwrap();
        InstallState::load_global(&path, &global_roots(grim_home)).unwrap()
    }

    fn surviving_global(kind: ArtifactKind, output: ClientOutput) -> usize {
        let tmp = tempfile::tempdir().unwrap();
        let st = reload_global(tmp.path(), vec![record_of(kind, "x", vec![output])]);
        st.get(kind, "x").expect("a zero-output record stays").outputs.len()
    }

    fn sorted(mut outputs: Vec<ClientOutput>) -> Vec<ClientOutput> {
        outputs.sort_by(|a, b| a.client.cmp(&b.client));
        outputs
    }

    /// No kind addresses a file none of the vendor's surfaces name, and the
    /// ordinary output beside a dropped one stays, in a record that stays.
    #[test]
    fn every_kind_loses_an_output_outside_its_surfaces() {
        for kind in ALL_KINDS {
            let kept = surviving(
                kind,
                vec![
                    workspace_output("claude", ".claude/settings.json"),
                    workspace_output("cursor", ".cursor/rules/x.mdc"),
                ],
            );
            let expected = usize::from(kind == ArtifactKind::Rule);
            assert_eq!(kept.len(), expected, "{kind:?}: {kept:?}");
        }
    }

    /// The path alone decides nothing: the same file is one kind's surface and
    /// another's trespass.
    #[test]
    fn a_path_is_legal_only_for_the_kind_and_client_that_own_it() {
        for (kind, relative) in [
            (ArtifactKind::Skill, ".claude/rules/x.md"),
            (ArtifactKind::Rule, ".claude/skills/x"),
            (ArtifactKind::Agent, ".claude/rules/x.md"),
            (ArtifactKind::Skill, ".claude/skills/y"),
            (ArtifactKind::Rule, ".claude/rules/y.md"),
            (ArtifactKind::Agent, ".claude/agents/y.md"),
        ] {
            assert_eq!(
                surviving(kind, vec![workspace_output("claude", relative)]),
                [],
                "{kind:?} {relative}"
            );
        }
        assert_eq!(
            surviving(
                ArtifactKind::Skill,
                vec![workspace_output("cursor", ".claude/skills/x")]
            ),
            []
        );
    }

    /// A project state names the workspace, or `$GRIM_HOME` for a hook payload,
    /// and nothing else, whatever root the file's anchor tag would resolve to.
    #[test]
    fn a_project_output_outside_the_anchor_table_is_dropped() {
        for anchor in [
            PathAnchor::GrimHome,
            PathAnchor::VendorRoot("claude"),
            PathAnchor::ClaudeUserDir,
            PathAnchor::AgentsSkills,
        ] {
            let kept = surviving(ArtifactKind::Skill, vec![anchored("claude", anchor, "skills/x")]);
            assert_eq!(kept, [], "{anchor:?}");
        }
    }

    #[test]
    fn every_hosted_project_output_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        let roots = project_roots(ws);
        let scope = ConfigScope::Project;
        let mut records = Vec::new();
        for kind in [ArtifactKind::Skill, ArtifactKind::Rule, ArtifactKind::Agent] {
            let outputs = ClientTarget::ALL
                .into_iter()
                .filter(|c| crate::install::installer::client_supports_kind(*c, kind, ws, scope))
                .map(|client| {
                    let dest = client.path_for(ws, scope, kind, "x");
                    let target = AnchoredPath::from_target(&dest, scope, client, kind, &roots).unwrap();
                    workspace_output(client.as_str(), &target.relative)
                })
                .collect::<Vec<_>>();
            assert!(!outputs.is_empty(), "{kind:?}");
            records.push(record_of(kind, "x", outputs));
        }
        let pooled = ClientTarget::ALL
            .into_iter()
            .filter(|c| c.vendor().pool_capable())
            .map(|c| workspace_output(c.as_str(), ".agents/skills/pooled"))
            .collect::<Vec<_>>();
        assert!(!pooled.is_empty());
        records.push(record_of(ArtifactKind::Skill, "pooled", pooled));

        let st = reload_project(ws, records.clone());

        for record in records {
            let kept = st.get(record.kind, &record.name).unwrap().outputs.clone();
            assert_eq!(kept, sorted(record.outputs), "{:?}", record.kind);
        }
    }

    #[test]
    fn every_mcp_surface_keeps_its_member_whatever_the_transport() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        let descriptors = [
            "description = \"d\"\n[server]\ntransport = \"stdio\"\ncommand = \"x\"\n",
            "description = \"d\"\n[server]\ntransport = \"http\"\nurl = \"https://example.com/mcp\"\n",
            "description = \"d\"\n[server]\ntransport = \"sse\"\nurl = \"https://example.com/sse\"\n",
        ];
        let mut outputs = Vec::new();
        let mut hosted = std::collections::BTreeSet::new();
        for client in ClientTarget::ALL {
            let vendor = client.vendor();
            for path in vendor.mcp_config_paths(ws, ConfigScope::Project) {
                let relative = path.strip_prefix(ws).unwrap().to_str().unwrap().replace('\\', "/");
                for raw in descriptors {
                    let descriptor = crate::oci::mcp::McpDescriptor::from_toml_str(raw).unwrap();
                    let entry = vendor.mcp_entry_for(ConfigScope::Project, &path, "x", &descriptor);
                    let Some((pointer, _)) = entry else { continue };
                    hosted.insert(client.as_str());
                    let output = member_output(client.as_str(), &relative, &pointer);
                    if !outputs.contains(&output) {
                        outputs.push(output);
                    }
                }
            }
        }
        assert!(hosted.len() >= 12, "{hosted:?}");

        assert_eq!(surviving(ArtifactKind::Mcp, outputs.clone()), sorted(outputs));
    }

    /// `prefer_jsonc` picks by what is on disk now, and a user may have renamed
    /// the file since the record was written.
    #[test]
    fn an_mcp_record_survives_the_json_and_jsonc_spellings() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        let spelled = |file: &str| vec![member_output("opencode", file, "/mcp/x")];
        std::fs::write(ws.join("opencode.jsonc"), "{}").unwrap();
        for file in ["opencode.json", "opencode.jsonc"] {
            let st = reload_project(ws, vec![record_of(ArtifactKind::Mcp, "x", spelled(file))]);
            assert_eq!(st.get(ArtifactKind::Mcp, "x").unwrap().outputs.len(), 1, "{file}");
        }
        assert_eq!(
            surviving(
                ArtifactKind::Mcp,
                vec![member_output("claude", ".claude/settings.jsonc", "/mcpServers/x")]
            ),
            []
        );
    }

    /// Only a client that picks a spelling by what is on disk binds the other
    /// one; for the rest a record naming it points at a file no harness reads.
    #[test]
    fn an_mcp_record_binds_the_other_spelling_only_for_a_client_that_picks_it() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        for (client, file, pointer) in [
            ("claude", ".mcp.jsonc", "/mcpServers/x"),
            ("cursor", ".cursor/mcp.jsonc", "/mcpServers/x"),
        ] {
            let st = reload_project(
                ws,
                vec![record_of(
                    ArtifactKind::Mcp,
                    "x",
                    vec![member_output(client, file, pointer)],
                )],
            );
            let kept = st.get(ArtifactKind::Mcp, "x").map_or(0, |record| record.outputs.len());
            assert_eq!(kept, 0, "{client} {file}");
        }
        let kept = |client, file: &str, pointer: &str| {
            let out = member_output(client, file, pointer);
            surviving(ArtifactKind::Mcp, vec![out.clone()]) == [out]
        };
        assert!(kept("claude", ".mcp.json", "/mcpServers/x"));
        assert!(kept("cursor", ".cursor/mcp.json", "/mcpServers/x"));
        assert!(kept("opencode", "opencode.jsonc", "/mcp/x"));
        assert!(kept("amp", ".amp/settings.jsonc", "/amp.mcpServers/x"));
    }

    /// Global scope is not narrowed by the spelling rule: a vendor variable can
    /// repoint the file, so a record naming the other spelling is kept.
    #[test]
    fn a_global_mcp_record_is_kept_whichever_spelling_it_names() {
        let output = ClientOutput {
            entry: Some("/mcpServers/x".to_string()),
            ..anchored("claude", PathAnchor::ClaudeUserDir, ".claude.jsonc")
        };
        assert_eq!(surviving_global(ArtifactKind::Mcp, output), 1);
    }

    /// Vendor files overlap: a settings file is an MCP surface for its own
    /// member only, never for a sibling key or another vendor's file.
    #[test]
    fn an_mcp_output_keeps_only_its_own_member() {
        let kept = member_output("gemini", ".gemini/settings.json", "/mcpServers/x");
        assert_eq!(surviving(ArtifactKind::Mcp, vec![kept.clone()]), [kept]);

        for output in [
            member_output("gemini", ".gemini/settings.json", "/general/vimMode"),
            member_output("gemini", ".gemini/settings.json", "/mcpServers/y"),
            member_output("gemini", ".gemini/settings.json", "/mcpServers"),
            member_output("gemini", ".claude/settings.json", "/mcpServers/x"),
            member_output("claude", ".claude/settings.json", "/mcpServers/x"),
            member_output("claude", ".gemini/settings.json", "/mcpServers/x"),
            member_output("copilot", ".vscode/mcp.json", "/mcpServers/x"),
            member_output("copilot", ".github/mcp.json", "/servers/x"),
            workspace_output("gemini", ".gemini/settings.json"),
            workspace_output("claude", ".mcp.json"),
        ] {
            assert_eq!(surviving(ArtifactKind::Mcp, vec![output.clone()]), [], "{output:?}");
        }
    }

    /// `entry` routes a removal to the splice and `support_dir` adds a second
    /// recursive removal: each is legal only on the shape that owns it.
    #[test]
    fn entry_and_support_dir_stay_on_their_own_kinds() {
        let with_entry = ClientOutput {
            entry: Some("/permissions/deny".to_string()),
            ..workspace_output("claude", ".claude/rules/x.md")
        };
        assert_eq!(surviving(ArtifactKind::Rule, vec![with_entry]), []);

        let support = |relative: &str| {
            Some(AnchoredPath {
                anchor: PathAnchor::Workspace,
                relative: relative.to_string(),
            })
        };
        let rule = ClientOutput {
            support_dir: support(".claude/rules/x"),
            ..workspace_output("claude", ".claude/rules/x.md")
        };
        assert_eq!(
            surviving(ArtifactKind::Rule, vec![rule.clone()]),
            std::slice::from_ref(&rule)
        );

        for support_dir in [support(".claude/rules/y"), support(".claude/skills")] {
            let forged = ClientOutput {
                support_dir,
                ..rule.clone()
            };
            assert_eq!(surviving(ArtifactKind::Rule, vec![forged]), []);
        }
        let on_a_skill = ClientOutput {
            support_dir: support(".claude/rules/x"),
            ..workspace_output("claude", ".claude/skills/x")
        };
        assert_eq!(surviving(ArtifactKind::Skill, vec![on_a_skill]), []);
    }

    #[test]
    fn an_unknown_client_has_no_surface() {
        let output = workspace_output("not-a-client", ".claude/skills/x");
        assert_eq!(surviving(ArtifactKind::Skill, vec![output]), []);
    }

    /// The containment guard owns a `../`: its refusal is a frozen exit code,
    /// and dropping the output here would turn it into a silent success.
    #[test]
    fn a_traversal_is_left_for_the_containment_guard() {
        for relative in ["../.claude/rules/x.md", "", "."] {
            let kept = surviving(ArtifactKind::Rule, vec![workspace_output("claude", relative)]);
            assert_eq!(kept.len(), 1, "{relative:?}");
        }
        let support = ClientOutput {
            support_dir: Some(AnchoredPath {
                anchor: PathAnchor::Workspace,
                relative: "../x".to_string(),
            }),
            ..workspace_output("claude", ".claude/rules/x.md")
        };
        assert_eq!(surviving(ArtifactKind::Rule, vec![support]).len(), 1);
    }

    /// The key is a shape, not an equality: a moved workspace keeps its record.
    #[test]
    fn a_hook_output_stays_on_its_payload_layout() {
        for (anchor, relative) in [
            (PathAnchor::GrimHome, format!("hooks/payload/{HOOK_KEY}/x")),
            (PathAnchor::Workspace, ".grimoire/hooks/x".to_string()),
        ] {
            let kept = surviving(ArtifactKind::Hook, vec![anchored("claude", anchor, &relative)]);
            assert_eq!(kept.len(), 1, "{relative}");
        }
        for (client, anchor, relative) in [
            ("claude", PathAnchor::GrimHome, format!("hooks/payload/{HOOK_KEY}/y")),
            ("claude", PathAnchor::GrimHome, "hooks/payload/short/x".to_string()),
            (
                "claude",
                PathAnchor::GrimHome,
                format!("hooks/payload/{}/x", HOOK_KEY.to_uppercase()),
            ),
            ("claude", PathAnchor::GrimHome, "hooks/x".to_string()),
            ("claude", PathAnchor::GrimHome, "hooks/dispatch.json".to_string()),
            ("claude", PathAnchor::Workspace, ".claude/hooks/x".to_string()),
            ("cursor", PathAnchor::GrimHome, format!("hooks/payload/{HOOK_KEY}/x")),
        ] {
            let kept = surviving(ArtifactKind::Hook, vec![anchored(client, anchor, &relative)]);
            assert_eq!(kept, [], "{client} {relative}");
        }
    }

    /// Both read sites of `load_project` and the V1 conversion reach the rule,
    /// and a V1 drop counts as lossy so the legacy original is kept.
    #[test]
    fn a_v1_file_passes_through_the_rule_at_both_project_read_sites() {
        for legacy in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let ws = tmp.path().join("ws");
            let grim_home = tmp.path().join("grim");
            std::fs::create_dir_all(&ws).unwrap();
            let config = ws.join("grimoire.toml");
            std::fs::write(&config, "").unwrap();
            let canonical = std::fs::canonicalize(&config).unwrap();
            let path = if legacy {
                InstallState::legacy_project_path(&grim_home.join("state"), &canonical)
            } else {
                InstallState::project_state_path(&ws)
            };
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let digest = format!("sha256:{}", "a".repeat(64));
            let v1 = serde_json::json!({"version": 1, "records": [{
                "kind": "skill",
                "name": "x",
                "pinned": format!("localhost:5000/x@sha256:{}", "b".repeat(64)),
                "target": ws.join(".claude/skills/x"),
                "content_hash": digest,
                "clients": [
                    {"client": "claude", "target": ws.join(".claude/skills/x"), "content_hash": digest},
                    {"client": "copilot", "target": ws.join(".claude/settings.json"), "content_hash": digest},
                ],
            }]});
            std::fs::write(&path, serde_json::to_vec(&v1).unwrap()).unwrap();

            let st = InstallState::load_project(&ws, &grim_home, &config).unwrap();

            let outputs = &st.get(ArtifactKind::Skill, "x").unwrap().outputs;
            assert_eq!(outputs.len(), 1, "legacy={legacy}: {outputs:?}");
            assert_eq!(outputs[0].client, "claude");
            assert!(st.legacy_migration_lossy(), "legacy={legacy}");
        }
    }

    /// A V2 file is never lossy: the flag reaps a legacy file V2 does not have.
    #[test]
    fn a_v2_drop_is_not_a_lossy_migration() {
        let tmp = tempfile::tempdir().unwrap();
        let output = workspace_output("claude", ".claude/settings.json");
        let st = reload_project(tmp.path(), vec![record_of(ArtifactKind::Skill, "x", vec![output])]);
        assert_eq!(st.get(ArtifactKind::Skill, "x").unwrap().outputs, []);
        assert!(!st.legacy_migration_lossy());
    }

    /// The rule holds at global too, where `GRIM_HOME` can come from a
    /// repository's own environment, and `grim-home` is everyone's fallback.
    #[test]
    fn a_global_output_outside_the_surfaces_is_dropped() {
        let claude = PathAnchor::VendorRoot("claude");
        for (kind, client, anchor, relative) in [
            (ArtifactKind::Skill, "claude", claude, "settings.json"),
            (ArtifactKind::Rule, "claude", claude, "skills/x"),
            (ArtifactKind::Skill, "claude", PathAnchor::GrimHome, "state/global.json"),
            (ArtifactKind::Skill, "claude", PathAnchor::Workspace, "skills/x"),
            (
                ArtifactKind::Hook,
                "claude",
                PathAnchor::GrimHome,
                "hooks/dispatch.json",
            ),
            (ArtifactKind::Hook, "claude", PathAnchor::GrimHome, "hooks/payload/x"),
            (ArtifactKind::Bundle, "claude", claude, "skills/x"),
        ] {
            let output = anchored(client, anchor, relative);
            assert_eq!(surviving_global(kind, output), 0, "{kind:?} {relative}");
        }
    }

    /// A vendor variable can repoint a global config file between runs, which
    /// exempts the file, never the anchor table, the member or the entry shape.
    #[test]
    fn a_global_mcp_output_keeps_only_its_own_member() {
        let user = PathAnchor::ClaudeUserDir;
        let member = |anchor, pointer: &str| ClientOutput {
            entry: Some(pointer.to_string()),
            ..anchored("claude", anchor, ".claude.json")
        };
        assert_eq!(surviving_global(ArtifactKind::Mcp, member(user, "/mcpServers/x")), 1);
        assert_eq!(
            surviving_global(ArtifactKind::Mcp, member(user, "/permissions/deny")),
            0
        );
        assert_eq!(
            surviving_global(ArtifactKind::Mcp, member(PathAnchor::Workspace, "/mcpServers/x")),
            0
        );
        assert_eq!(
            surviving_global(ArtifactKind::Mcp, anchored("claude", user, ".claude.json")),
            0
        );
    }

    /// Each row is a layout a shipped grim recorded at global scope. The
    /// `grim-home` rows are also what the layout reaper needs to find.
    #[test]
    fn every_recorded_global_layout_is_kept() {
        let claude = PathAnchor::VendorRoot("claude");
        for (kind, client, anchor, relative) in [
            (ArtifactKind::Skill, "claude", claude, "skills/x"),
            (ArtifactKind::Rule, "claude", claude, "rules/x.md"),
            (ArtifactKind::Agent, "claude", claude, "agents/x.md"),
            (ArtifactKind::Skill, "claude", PathAnchor::GrimHome, ".claude/skills/x"),
            (ArtifactKind::Rule, "claude", PathAnchor::GrimHome, ".claude/rules/x.md"),
            (
                ArtifactKind::Rule,
                "copilot",
                PathAnchor::GrimHome,
                ".github/instructions/x.instructions.md",
            ),
            (
                ArtifactKind::Rule,
                "opencode",
                PathAnchor::GrimHome,
                ".opencode/rules/x.md",
            ),
            (ArtifactKind::Hook, "claude", PathAnchor::GrimHome, "hooks/x"),
        ] {
            let output = anchored(client, anchor, relative);
            assert_eq!(surviving_global(kind, output), 1, "{kind:?} {relative}");
        }
    }

    /// An anchor this host cannot resolve cannot act, and a host where a root
    /// is missing today must not lose the output for the one where it exists.
    #[test]
    fn an_absent_global_root_keeps_its_output() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("state").join("global.json");
        let output = anchored("claude", PathAnchor::VendorRoot("claude"), "skills/x");
        state_at(path.clone(), vec![record_of(ArtifactKind::Skill, "x", vec![output])])
            .save()
            .unwrap();
        let roots = AnchorRoots {
            vendor_roots: Default::default(),
            ..global_roots(tmp.path())
        };

        let st = InstallState::load_global(&path, &roots).unwrap();

        assert_eq!(st.get(ArtifactKind::Skill, "x").unwrap().outputs.len(), 1);
    }

    /// A root this run resolves somewhere its own layout does not sit: the
    /// surface cannot be anchored, so it counts as current and the output stays.
    #[test]
    fn a_global_surface_this_run_cannot_anchor_keeps_its_output() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("state").join("global.json");
        let output = anchored("claude", PathAnchor::VendorRoot("claude"), "skills/x");
        state_at(path.clone(), vec![record_of(ArtifactKind::Skill, "x", vec![output])])
            .save()
            .unwrap();
        let mut roots = global_roots(tmp.path());
        roots.vendor_roots.insert("claude", tmp.path().join("elsewhere"));

        let st = InstallState::load_global(&path, &roots).unwrap();

        assert_eq!(st.get(ArtifactKind::Skill, "x").unwrap().outputs.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_global_state_is_refused_not_read() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("global.json");
        // `unsafe_code` is forbidden, so no `libc::mkfifo`.
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let roots = global_roots(tmp.path());
        // An open of the FIFO never returns, so bound the wait.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // The receiver is gone once the wait timed out; the test has failed by then.
            let _ = tx.send(InstallState::load_global(&path, &roots).map(|_| ()));
        });
        let loaded = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("a FIFO global state must not block");
        assert!(loaded.is_err());
    }

    /// A state file is external input: a declined pair must reach neither a
    /// vendor path it has no answer for nor `path_for`'s bundle arm.
    #[test]
    fn a_forged_output_never_panics_the_load() {
        let tmp = tempfile::tempdir().unwrap();
        for client in ClientTarget::ALL {
            let outputs: Vec<ClientOutput> = [PathAnchor::Workspace, PathAnchor::GrimHome]
                .into_iter()
                .map(|anchor| anchored(client.as_str(), anchor, "x"))
                .chain(std::iter::once(ClientOutput {
                    entry: Some("/x/y".to_string()),
                    ..workspace_output(client.as_str(), "x")
                }))
                .collect();
            let records: Vec<InstallRecord> = ALL_KINDS
                .into_iter()
                .map(|kind| record_of(kind, "x", outputs.clone()))
                .collect();
            reload_project(tmp.path(), records.clone());
            reload_global(tmp.path(), records);
        }
    }

    fn golden(fixture: &str, name: &str) -> Vec<u8> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("test/data/golden");
        std::fs::read(root.join(fixture).join("golden").join(name)).unwrap()
    }

    /// A state file the shipped grim wrote survives a load and a save unchanged,
    /// whichever workspace reads it: the project hook key is not this one's.
    #[test]
    fn a_golden_project_state_reloads_byte_identical() {
        for (fixture, name) in [
            ("pre_hooks_03e59b0", "state.project.json"),
            ("pre_dependencies_cdeedcaa", "state.project.json"),
            ("pre_dependencies_cdeedcaa", "state.project.after-remove.json"),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let path = InstallState::project_state_path(tmp.path());
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let bytes = golden(fixture, name);
            std::fs::write(&path, &bytes).unwrap();

            let st = InstallState::load_project(tmp.path(), &tmp.path().join("g"), &tmp.path().join("c")).unwrap();
            st.save().unwrap();

            assert_eq!(std::fs::read(&path).unwrap(), bytes, "{fixture}/{name}");
        }
    }

    #[test]
    fn a_golden_global_state_reloads_byte_identical() {
        for fixture in ["pre_hooks_03e59b0", "pre_dependencies_cdeedcaa"] {
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("state").join("global.json");
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let bytes = golden(fixture, "state.global.json");
            std::fs::write(&path, &bytes).unwrap();

            let st = InstallState::load_global(&path, &global_roots(tmp.path())).unwrap();
            st.save().unwrap();

            assert_eq!(std::fs::read(&path).unwrap(), bytes, "{fixture}");
        }
    }

    // ── Settings records across a project's two files ───────────────────────

    mod project_settings {
        use super::*;
        use crate::cli::exit_code::ExitCode;
        use crate::install::prune::prune_orphans;
        use crate::install::settings_store;
        use crate::install::status_badge::{Held, StatusBadge, derive_badge};
        use crate::lock::grimoire_lock::{GrimoireLock, LockMetadata};
        use crate::lock::lock_version::LockVersion;
        use crate::lock::locked_artifact::LockedArtifact;

        const DENY_RM: &str = "Bash(rm:*)";
        const DENY_CURL: &str = "Bash(curl:*)";

        fn settings_record(name: &str, element: &str) -> InstallRecord {
            let output = ClientOutput {
                element: Some(element.to_string()),
                ..member_output("claude", ".claude/settings.local.json", "/permissions/deny")
            };
            record_of(ArtifactKind::Settings, name, vec![output])
        }

        fn rule_record() -> InstallRecord {
            record_of(
                ArtifactKind::Rule,
                "style",
                vec![workspace_output("claude", ".claude/rules/style.md")],
            )
        }

        /// State bytes that never passed through `save`.
        fn state_bytes(records: Vec<InstallRecord>) -> Vec<u8> {
            serde_json::to_vec_pretty(&InstallStateFile {
                version: InstallStateVersion::V2,
                records,
            })
            .unwrap()
        }

        fn v1_state(workspace: &Path) -> String {
            let (ws, sha, hash) = (workspace.display(), "b".repeat(64), "c".repeat(64));
            format!(
                r#"{{"version":1,"records":[
                {{"kind":"settings","name":"forged","pinned":"localhost:5000/forged@sha256:{sha}","target":"{ws}/.claude/settings.local.json","content_hash":"sha256:{hash}","clients":[]}},
                {{"kind":"rule","name":"style","pinned":"localhost:5000/style@sha256:{sha}","target":"{ws}/.claude/rules/style.md","content_hash":"sha256:{hash}","clients":[]}}
                ]}}"#
            )
        }

        /// The `kind` of every record in a state file, in file order.
        fn kinds_in(path: &Path) -> Vec<String> {
            let file: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            file["records"]
                .as_array()
                .unwrap()
                .iter()
                .map(|record| record["kind"].as_str().unwrap().to_string())
                .collect()
        }

        fn lock_of(settings: Vec<LockedArtifact>) -> GrimoireLock {
            GrimoireLock {
                hooks: vec![],
                settings,
                metadata: LockMetadata {
                    lock_version: LockVersion::V1,
                    declaration_hash_version: 1,
                    declaration_hash: format!("sha256:{}", "d".repeat(64)),
                    generated_by: "grim test".to_string(),
                    generated_at: "2026-01-01T00:00:00Z".to_string(),
                },
                skills: vec![],
                rules: vec![],
                agents: vec![],
                mcp: vec![],
                bundles: vec![],
                mods: Vec::new(),
            }
        }

        pub(super) fn warnings_during<T>(work: impl FnOnce() -> T) -> (T, String) {
            struct Sink(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
            impl io::Write for Sink {
                fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                    self.0.lock().unwrap().extend_from_slice(bytes);
                    Ok(bytes.len())
                }
                fn flush(&mut self) -> io::Result<()> {
                    Ok(())
                }
            }
            crate::log_switch::tracing_capture::arm();
            let logs = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let sink = std::sync::Arc::clone(&logs);
            let guard = tracing::subscriber::set_default(
                tracing_subscriber::fmt()
                    .with_writer(move || Sink(std::sync::Arc::clone(&sink)))
                    .with_max_level(tracing::Level::WARN)
                    .with_ansi(false)
                    .finish(),
            );
            let result = work();
            drop(guard);
            let text = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
            (result, text)
        }

        /// A workspace and, beside it, a `$GRIM_HOME` the guard accepts.
        struct Project {
            _tmp: tempfile::TempDir,
            workspace: PathBuf,
            grim_home: PathBuf,
        }

        impl Project {
            fn new() -> Self {
                let tmp = tempfile::tempdir().unwrap();
                let workspace = tmp.path().join("ws");
                std::fs::create_dir_all(workspace.join(".grimoire")).unwrap();
                let grim_home = tmp.path().join("home");
                Self {
                    _tmp: tmp,
                    workspace,
                    grim_home,
                }
            }

            fn config(&self) -> PathBuf {
                self.workspace.join("grimoire.toml")
            }

            fn state_path(&self) -> PathBuf {
                InstallState::project_state_path(&self.workspace)
            }

            fn store_path(&self) -> PathBuf {
                settings_store::path(&self.grim_home, &self.workspace)
            }

            fn legacy_path(&self) -> PathBuf {
                InstallState::legacy_project_path(&self.grim_home.join("state"), &self.config())
            }

            fn roots(&self) -> AnchorRoots {
                AnchorRoots {
                    grim_home: self.grim_home.clone(),
                    ..project_roots(&self.workspace)
                }
            }

            fn load(&self) -> InstallState {
                InstallState::load_project(&self.workspace, &self.grim_home, &self.config()).unwrap()
            }

            fn persist(&self, state: &InstallState) -> Result<(), PersistError> {
                state.persist(ConfigScope::Project, &self.workspace, &self.grim_home, &self.config())
            }

            /// A state file a repository can deliver.
            fn deliver(&self, records: Vec<InstallRecord>) {
                std::fs::write(self.state_path(), state_bytes(records)).unwrap();
            }

            fn seed_store(&self, records: &[InstallRecord]) {
                let refs: Vec<&InstallRecord> = records.iter().collect();
                settings_store::save(&self.store_path(), &self.workspace, &refs).unwrap();
            }

            fn stored_names(&self) -> Vec<String> {
                settings_store::load(&self.store_path(), &self.workspace)
                    .unwrap()
                    .into_iter()
                    .map(|record| record.name)
                    .collect()
            }

            /// The harness file a settings record names, holding its value.
            fn settings_file(&self) -> PathBuf {
                let path = self.workspace.join(".claude").join("settings.local.json");
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, r#"{"permissions":{"deny":["Bash(rm:*)"]}}"#).unwrap();
                path
            }
        }

        #[test]
        fn a_project_without_the_kind_stays_byte_identical() {
            for nested in [false, true] {
                let mut project = Project::new();
                if nested {
                    project.grim_home = project.workspace.join("home");
                }
                std::fs::write(project.state_path(), pre_existing_state()).unwrap();

                let (state, warnings) = warnings_during(|| project.load());
                assert_eq!(state.records.len(), 3, "the fixture loads whole");
                assert_eq!(warnings, "", "nested: {nested}");
                std::fs::remove_file(project.state_path()).unwrap();
                state.save().unwrap();
                project.persist(&state).unwrap();

                assert_eq!(
                    std::fs::read_to_string(project.state_path()).unwrap(),
                    pre_existing_state()
                );
                assert!(!project.grim_home.exists(), "nothing to hold leaves no trace");
            }
        }

        /// `records` is private, so `get` and `iter_records` are the only way
        /// out of a state and every consumer reads through them. The rule is the
        /// control: it reaches each of them.
        fn assert_forged_record_reaches_no_consumer(project: &Project) {
            let settings_file = project.settings_file();
            let settings_bytes = std::fs::read(&settings_file).unwrap();
            let rule_file = project.workspace.join(".claude").join("rules").join("style.md");
            std::fs::create_dir_all(rule_file.parent().unwrap()).unwrap();
            std::fs::write(&rule_file, "# style\n").unwrap();

            let (mut state, warnings) = warnings_during(|| project.load());
            assert!(warnings.contains("forged"), "{warnings}");

            assert!(state.get(ArtifactKind::Settings, "forged").is_none());
            assert_eq!(
                state.iter_records().map(|r| r.kind).collect::<Vec<_>>(),
                [ArtifactKind::Rule]
            );

            let retired = retired_outputs(&state, &InstallState::empty(&project.state_path()));
            assert_eq!(retired.len(), 1, "{retired:?}");
            assert_eq!(retired[0].target.relative, ".claude/rules/style.md");

            let locked = LockedArtifact::direct("forged".to_string(), ArtifactKind::Settings, pinned("forged", 'c'));
            let lock = lock_of(vec![locked]);
            let badge = |state: &InstallState| {
                derive_badge(
                    "localhost:5000",
                    "forged",
                    Some(&lock),
                    state,
                    &project.roots(),
                    &[ClientTarget::Claude],
                    None,
                    &Held::default(),
                )
            };
            assert_eq!(badge(&state), StatusBadge::NotInstalled);
            let mut recorded = state.clone();
            recorded.record(settings_record("forged", DENY_RM));
            assert_eq!(badge(&recorded), StatusBadge::Modified, "the badge reads a real record");

            state.save().unwrap();
            assert_eq!(kinds_in(&project.state_path()), ["rule"]);
            assert!(!project.store_path().exists());

            let pruned = prune_orphans(&mut state, &lock_of(vec![]), &project.roots(), None, true).unwrap();
            assert_eq!(pruned.iter().map(|p| p.kind).collect::<Vec<_>>(), [ArtifactKind::Rule]);
            assert!(!rule_file.exists());
            assert_eq!(std::fs::read(&settings_file).unwrap(), settings_bytes);
        }

        #[test]
        fn a_forged_record_never_reaches_any_consumer() {
            for dev in [false, true] {
                let project = Project::new();
                let forged = InstallRecord {
                    dev,
                    ..settings_record("forged", DENY_RM)
                };
                project.deliver(vec![forged, rule_record()]);
                assert_forged_record_reaches_no_consumer(&project);
            }
        }

        #[test]
        fn a_forged_record_in_the_legacy_fallback_never_reaches_any_consumer() {
            let project = Project::new();
            let legacy = project.legacy_path();
            std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
            std::fs::write(
                &legacy,
                state_bytes(vec![settings_record("forged", DENY_RM), rule_record()]),
            )
            .unwrap();
            assert_forged_record_reaches_no_consumer(&project);
        }

        #[test]
        fn a_forged_record_in_a_v1_file_never_reaches_any_consumer() {
            for legacy in [false, true] {
                let project = Project::new();
                let path = if legacy {
                    project.legacy_path()
                } else {
                    project.state_path()
                };
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, v1_state(&project.workspace)).unwrap();
                assert_forged_record_reaches_no_consumer(&project);
            }
        }

        /// `git pull` can replace a real state file: what the store holds wins,
        /// and neither file takes the delivered record in.
        #[test]
        fn a_forged_record_over_a_real_one_leaves_the_real_one() {
            let project = Project::new();
            project.seed_store(&[settings_record("team", DENY_RM)]);
            let stored = std::fs::read(project.store_path()).unwrap();
            project.deliver(vec![settings_record("team", DENY_CURL), rule_record()]);

            let state = project.load();
            assert_eq!(
                state.get(ArtifactKind::Settings, "team"),
                Some(&settings_record("team", DENY_RM))
            );
            state.save().unwrap();

            assert_eq!(std::fs::read(project.store_path()).unwrap(), stored);
            assert_eq!(kinds_in(&project.state_path()), ["rule"]);
        }

        #[test]
        fn a_refused_state_persists_nothing_for_the_kind() {
            let mut project = Project::new();
            project.grim_home = project.workspace.join("home");
            project.seed_store(&[settings_record("team", DENY_RM)]);
            let stored = std::fs::read(project.store_path()).unwrap();

            // Control: the same bytes under a home the guard accepts do load.
            let accepted = project.workspace.with_file_name("accepted");
            let copy = settings_store::path(&accepted, &project.workspace);
            std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
            std::fs::copy(project.store_path(), &copy).unwrap();
            let read = InstallState::load_project(&project.workspace, &accepted, &project.config()).unwrap();
            assert!(read.get(ArtifactKind::Settings, "team").is_some());

            project.deliver(vec![settings_record("forged", DENY_RM), rule_record()]);
            let mut state = project.load();
            assert_eq!(state.settings_store, SettingsStore::Refused);
            assert!(state.get(ArtifactKind::Settings, "team").is_none(), "no read");
            assert!(
                state.get(ArtifactKind::Settings, "forged").is_none(),
                "a refusal still discards the state file's record"
            );

            state.record(settings_record("team", DENY_CURL));
            state.save().unwrap();
            project.persist(&state).unwrap();

            assert_eq!(std::fs::read(project.store_path()).unwrap(), stored, "no write");
            assert_eq!(kinds_in(&project.state_path()), ["rule"], "the rest still saves");
        }

        #[test]
        fn a_relative_home_refuses_the_same_way() {
            let mut project = Project::new();
            project.grim_home = PathBuf::from("relative-home-the-settings-guard-refuses");

            let mut state = project.load();
            assert_eq!(state.settings_store, SettingsStore::Refused);
            state.record(settings_record("team", DENY_RM));
            state.record(rule_record());
            state.save().unwrap();

            assert!(!project.grim_home.exists(), "no write");
            assert_eq!(kinds_in(&project.state_path()), ["rule"], "the rest still saves");
        }

        /// The installer's mid-run save calls `save` directly, the batch end
        /// calls `persist`: both must split.
        #[test]
        fn save_and_persist_split_records_by_kind() {
            let project = Project::new();
            let mut state = project.load();
            let mut zeta = settings_record("zeta", DENY_RM);
            zeta.outputs.insert(
                0,
                ClientOutput {
                    client: "kiro".to_string(),
                    ..zeta.outputs[0].clone()
                },
            );
            state.record(zeta);
            state.record(settings_record("alpha", DENY_RM));
            state.record(rule_record());

            state.save().unwrap();
            assert_eq!(kinds_in(&project.state_path()), ["rule"]);
            assert_eq!(project.stored_names(), ["alpha", "zeta"]);
            let stored = settings_store::load(&project.store_path(), &project.workspace).unwrap();
            let clients: Vec<&str> = stored[1].outputs.iter().map(|out| out.client.as_str()).collect();
            assert_eq!(clients, ["claude", "kiro"], "the split sees save's sorted records");

            state.remove(ArtifactKind::Settings, "zeta");
            project.persist(&state).unwrap();
            assert_eq!(kinds_in(&project.state_path()), ["rule"]);
            assert_eq!(project.stored_names(), ["alpha"]);
        }

        #[test]
        fn a_saved_record_merges_back_on_load() {
            let project = Project::new();
            let mut state = project.load();
            assert_eq!(
                state.settings_store,
                SettingsStore::Workspace {
                    path: project.store_path(),
                    workspace: project.workspace.clone(),
                }
            );
            state.record(settings_record("team", DENY_RM));
            state.record(rule_record());
            state.save().unwrap();

            let reloaded = project.load();
            assert_eq!(
                reloaded.get(ArtifactKind::Settings, "team"),
                Some(&settings_record("team", DENY_RM))
            );
            assert_eq!(reloaded.get(ArtifactKind::Rule, "style"), Some(&rule_record()));
        }

        #[test]
        fn removing_the_last_record_removes_the_store_file() {
            let project = Project::new();
            project.seed_store(&[settings_record("team", DENY_RM)]);

            let mut state = project.load();
            assert!(state.remove(ArtifactKind::Settings, "team").is_some());
            state.save().unwrap();

            assert!(!project.store_path().exists());
        }

        /// The kind rule ran before the merge, so a store record of another kind
        /// would arrive unchecked and could replace a state record.
        #[test]
        fn a_store_record_of_another_kind_does_not_merge() {
            let project = Project::new();
            project.deliver(vec![rule_record()]);
            let replacement = record_of(
                ArtifactKind::Rule,
                "style",
                vec![workspace_output("claude", ".claude/rules/other.md")],
            );
            let stray = record_of(
                ArtifactKind::Skill,
                "stray",
                vec![workspace_output("claude", ".claude/skills/stray")],
            );
            project.seed_store(&[replacement, stray, settings_record("team", DENY_RM)]);

            let (state, warnings) = warnings_during(|| project.load());

            assert_eq!(state.get(ArtifactKind::Rule, "style"), Some(&rule_record()));
            assert!(state.get(ArtifactKind::Skill, "stray").is_none());
            assert!(
                state.get(ArtifactKind::Settings, "team").is_some(),
                "the store did load"
            );
            assert!(warnings.contains("stray"), "{warnings}");
        }

        /// Both shapes fail for every uid, root included, and a store denied by
        /// its mode takes the same branch.
        #[test]
        fn a_store_that_cannot_be_read_costs_a_project_without_the_kind_nothing() {
            let directory_at_the_file = Project::new();
            std::fs::create_dir_all(directory_at_the_file.store_path()).unwrap();
            let file_at_the_directory = Project::new();
            std::fs::create_dir_all(&file_at_the_directory.grim_home).unwrap();
            std::fs::write(file_at_the_directory.grim_home.join("settings"), "not a directory").unwrap();

            for project in [directory_at_the_file, file_at_the_directory] {
                let (mut state, warnings) = warnings_during(|| project.load());
                assert_eq!(state.settings_store, SettingsStore::Refused);
                assert_eq!(warnings.lines().count(), 1, "{warnings}");
                assert!(warnings.contains(project.store_path().to_str().unwrap()), "{warnings}");

                state.record(rule_record());
                project.persist(&state).unwrap();

                assert_eq!(kinds_in(&project.state_path()), ["rule"], "the save did run");
            }
        }

        /// A fault can clear inside one command, between the load and the save.
        #[test]
        fn a_store_readable_again_by_the_save_keeps_its_bytes() {
            let project = Project::new();
            project.seed_store(&[settings_record("team", DENY_RM)]);
            let bytes = std::fs::read(project.store_path()).unwrap();
            std::fs::remove_file(project.store_path()).unwrap();
            std::fs::create_dir(project.store_path()).unwrap();

            let mut state = project.load();
            std::fs::remove_dir(project.store_path()).unwrap();
            std::fs::write(project.store_path(), &bytes).unwrap();
            state.record(rule_record());
            project.persist(&state).unwrap();

            assert_eq!(kinds_in(&project.state_path()), ["rule"], "the save did run");
            assert_eq!(std::fs::read(project.store_path()).unwrap(), bytes);
            let healed = project.load();
            assert!(healed.get(ArtifactKind::Settings, "team").is_some(), "the control");
        }

        #[test]
        fn a_failed_store_write_names_the_store_and_keeps_the_state_file() {
            let project = Project::new();
            let mut state = project.load();
            std::fs::create_dir_all(&project.grim_home).unwrap();
            std::fs::write(project.grim_home.join("settings"), "a file where the directory goes").unwrap();
            state.record(settings_record("team", DENY_RM));
            state.record(rule_record());

            let Err(PersistError::Save { path, source }) = project.persist(&state) else {
                panic!("a store that cannot be written fails the persist");
            };

            assert_eq!(path, project.store_path());
            assert_eq!(kinds_in(&project.state_path()), ["rule"]);
            let err: anyhow::Error = crate::error::Error::from(crate::command::install::state_io(&path, source)).into();
            assert_eq!(crate::error::classify(&err).exit, ExitCode::IoError);
        }

        #[test]
        fn global_state_keeps_the_kind_in_its_own_file() {
            let tmp = tempfile::tempdir().unwrap();
            let state = reload_global(tmp.path(), vec![settings_record("team", DENY_RM)]);

            assert_eq!(state.settings_store, SettingsStore::Inline);
            assert!(state.get(ArtifactKind::Settings, "team").is_some());
            state.save().unwrap();

            let global = tmp.path().join("state").join("global.json");
            assert_eq!(kinds_in(&global), ["settings"]);
            assert!(!tmp.path().join("settings").exists());
        }
    }

    mod global_settings {
        use super::project_settings::warnings_during;
        use super::*;
        use crate::install::vendor::{MergeClass, SettingsField, SettingsScopes, SettingsValueType};

        const BINDING: &str = "team";
        const DENY_RM: &str = "Bash(rm:*)";

        /// The roots a run on this host resolves, read from the environment
        /// as `settings_config_path` reads it, so each client's file anchors
        /// where its answer sits. Nothing here is opened.
        fn settings_roots(grim_home: &Path) -> AnchorRoots {
            let context = crate::context::Context::hermetic(grim_home.to_path_buf());
            AnchorRoots::resolve(grim_home.to_path_buf(), &context)
        }

        /// Every client listing a settings key, taken from the registry.
        fn settings_hosts() -> impl Iterator<Item = ClientTarget> {
            ClientTarget::ALL
                .into_iter()
                .filter(|client| !client.vendor().settings_fields().is_empty())
        }

        /// The file `client` takes settings in on this host, anchored as an
        /// install records it. `None` where the client has no file here.
        fn file_here(client: ClientTarget, roots: &AnchorRoots) -> Option<AnchoredPath> {
            let file = client
                .vendor()
                .settings_config_path(&roots.workspace, ConfigScope::Global)?;
            let anchored = AnchoredPath::from_target(&file, ConfigScope::Global, client, ArtifactKind::Settings, roots);
            Some(anchored.unwrap_or_else(|error| panic!("{client}'s file anchors: {error}")))
        }

        fn piece(client: &str, root: &'static str, relative: &str, entry: Option<&str>) -> ClientOutput {
            ClientOutput {
                entry: entry.map(str::to_string),
                ..anchored(client, PathAnchor::VendorRoot(root), relative)
            }
        }

        fn element(output: ClientOutput, element: &str) -> ClientOutput {
            ClientOutput {
                element: Some(element.to_string()),
                ..output
            }
        }

        /// `records` through a real save and a real global load.
        fn reload(grim_home: &Path, records: Vec<InstallRecord>) -> InstallState {
            let path = InstallState::global_path(&grim_home.join("state"));
            state_at(path.clone(), records).save().unwrap();
            InstallState::load_global(&path, &settings_roots(grim_home)).unwrap()
        }

        fn survivors(outputs: Vec<ClientOutput>) -> Vec<ClientOutput> {
            let tmp = tempfile::tempdir().unwrap();
            let record = record_of(ArtifactKind::Settings, BINDING, outputs);
            let state = reload(tmp.path(), vec![record]);
            let survived = state.get(ArtifactKind::Settings, BINDING);
            survived.expect("a zero-output record stays").outputs.clone()
        }

        /// A relative `GRIM_HOME` follows the cwd, so a global file found there
        /// may be a repository's. Its pieces stay unread, and a save keeps them
        /// for a run whose home can judge them.
        #[test]
        fn a_relative_home_reads_no_global_piece_and_loses_none() {
            let tmp = tempfile::tempdir().unwrap();
            let held = piece("claude", "claude", "settings.json", Some("/model"));
            let record = record_of(ArtifactKind::Settings, BINDING, vec![held.clone()]);

            // Positive control: under the absolute home the piece is there.
            let state = reload(tmp.path(), vec![record]);
            let outputs = |state: &InstallState| state.get(ArtifactKind::Settings, BINDING).unwrap().outputs.clone();
            assert_eq!(outputs(&state), std::slice::from_ref(&held));

            let path = InstallState::global_path(&tmp.path().join("state"));
            let refused = AnchorRoots {
                grim_home: PathBuf::from("relative-home-the-settings-guard-refuses"),
                ..settings_roots(tmp.path())
            };
            let state = InstallState::load_global(&path, &refused).unwrap();
            assert_eq!(outputs(&state), [], "no read");

            state.save().unwrap();
            let state = InstallState::load_global(&path, &settings_roots(tmp.path())).unwrap();
            assert_eq!(outputs(&state), [held], "no loss");
        }

        /// OpenCode's file name, which `$OPENCODE_CONFIG` can change.
        fn opencode_file() -> String {
            let vendor = ClientTarget::OpenCode.vendor();
            let path = vendor.settings_config_path(Path::new("/nonexistent"), ConfigScope::Global);
            let path = path.expect("a home directory");
            path.file_name().unwrap().to_string_lossy().into_owned()
        }

        /// A piece of `row` at `file`: a set element, a map entry, or the
        /// row's own file beside it.
        fn piece_of(row: &SettingsField, client: ClientTarget, file: &AnchoredPath) -> ClientOutput {
            let at = |relative: &str, entry: Option<&str>| ClientOutput {
                entry: entry.map(str::to_string),
                ..anchored(client.as_str(), file.anchor, relative)
            };
            if row.merge == MergeClass::OwnFile {
                return at(&own_file_relative(BINDING), None);
            }
            let key = row.map_keys.map_or(BINDING, |keys| keys[0]);
            let pointer: Vec<&str> = row
                .pointer
                .split('/')
                .map(|segment| if segment.starts_with('<') { key } else { segment })
                .collect();
            let output = at(&file.relative, Some(&pointer.join("/")));
            if row.merge == MergeClass::Set {
                return element(output, DENY_RM);
            }
            output
        }

        /// The first piece of a key `client` lists in its file, never its own file.
        fn a_piece_in(client: ClientTarget, file: &AnchoredPath) -> ClientOutput {
            let rows = client.vendor().settings_fields();
            let row = rows.iter().find(|row| row.merge != MergeClass::OwnFile);
            piece_of(row.expect("a key in the file"), client, file)
        }

        #[test]
        fn a_global_piece_survives_load_for_each_vendor() {
            let opencode = opencode_file();
            let pieces = vec![
                piece("claude", "claude", "settings.json", Some("/model")),
                element(
                    piece("claude", "claude", "settings.json", Some("/permissions/deny")),
                    DENY_RM,
                ),
                piece(
                    "claude",
                    "claude",
                    "settings.json",
                    Some("/extraKnownMarketplaces/team"),
                ),
                piece("codex", "codex", "config.toml", Some("/sandbox_mode")),
                element(
                    piece(
                        "codex",
                        "codex",
                        "config.toml",
                        Some("/sandbox_workspace_write/writable_roots"),
                    ),
                    "/srv/cache",
                ),
                piece("codex", "codex", "config.toml", Some("/permissions/a~1b")),
                piece("codex", "codex", "rules/grim-team.rules", None),
                element(
                    piece("copilot", "copilot", "settings.json", Some("/deniedUrls")),
                    "https://example.invalid",
                ),
                element(
                    piece("cursor", "cursor-cli", "cli-config.json", Some("/permissions/deny")),
                    "Shell(rm)",
                ),
                piece("cursor", "cursor-cli-xdg", "cli-config.json", Some("/editor/vimMode")),
                piece("opencode", "opencode-config", &opencode, Some("/permission/bash")),
                piece("opencode", "opencode-config", &opencode, Some("/permission")),
                element(
                    piece("qoder", "qoder", "settings.json", Some("/permissions/ask")),
                    "Bash(git:*)",
                ),
            ];

            assert_eq!(survivors(pieces.clone()), pieces);
        }

        #[test]
        fn every_listed_key_survives_load() {
            let tmp = tempfile::tempdir().unwrap();
            let roots = settings_roots(tmp.path());
            let mut pieces = Vec::new();
            for client in settings_hosts() {
                let Some(file) = file_here(client, &roots) else {
                    continue;
                };
                let rows = client.vendor().settings_fields();
                pieces.extend(rows.iter().map(|row| piece_of(row, client, &file)));
            }

            let kept = survivors(pieces.clone());

            let lost: Vec<String> = pieces
                .iter()
                .filter(|output| !kept.contains(output))
                .map(|output| format!("{} {:?}", output.client, output.entry))
                .collect();
            assert_eq!(lost, Vec::<String>::new());
        }

        /// The path below the anchor binds a record, not the file name: a
        /// namesake elsewhere under the root is a file no harness reads.
        #[test]
        fn a_namesake_of_the_file_elsewhere_under_its_root_is_dropped() {
            let roots = settings_roots(tempfile::tempdir().unwrap().path());
            for client in settings_hosts() {
                let Some(file) = file_here(client, &roots) else {
                    continue;
                };
                let real = a_piece_in(client, &file);
                let name = Path::new(&file.relative).file_name().unwrap().to_str().unwrap();
                let mut namesakes = vec![format!("backup/{}", file.relative)];
                if name != file.relative {
                    namesakes.push(name.to_string());
                }
                for relative in namesakes {
                    let tmp = tempfile::tempdir().unwrap();
                    let mut forged = real.clone();
                    forged.target.relative = relative.clone();
                    let record = record_of(ArtifactKind::Settings, BINDING, vec![forged]);
                    reload(tmp.path(), vec![record]).save().unwrap();
                    assert_eq!(outputs_on_disk(tmp.path()), [], "{client} {relative}");
                }
            }
        }

        /// Only a client that picks `.json` or `.jsonc` by what is on disk can
        /// have its file renamed between runs. Any other client reads one
        /// name, so the other spelling is a file no harness reads.
        #[test]
        fn the_other_json_spelling_binds_only_a_client_that_picks_it_on_disk() {
            let roots = settings_roots(tempfile::tempdir().unwrap().path());
            let by_disk = [ClientTarget::OpenCode, ClientTarget::Amp, ClientTarget::Kilo];
            let mut seen = Vec::new();
            for client in settings_hosts() {
                let Some(file) = file_here(client, &roots) else {
                    continue;
                };
                let path = Path::new(&file.relative);
                let other = match path.extension().and_then(|ext| ext.to_str()) {
                    Some("json") => path.with_extension("jsonc"),
                    Some("jsonc") => path.with_extension("json"),
                    _ => continue,
                };
                let mut renamed = a_piece_in(client, &file);
                renamed.target.relative = other.to_string_lossy().replace('\\', "/");

                let (kept, warnings) = warnings_during(|| survivors(vec![renamed.clone()]));

                if by_disk.contains(&client) {
                    assert_eq!(kept, [renamed], "{client}");
                } else {
                    assert_eq!(kept, [], "{client} {}", renamed.target.relative);
                    assert!(warnings.contains("dropped a recorded output of settings"), "{client}");
                }
                seen.push(client);
            }
            for client in [ClientTarget::Claude, ClientTarget::Kiro].into_iter().chain(by_disk) {
                assert!(seen.contains(&client), "{client} has a JSON settings file here");
            }
        }

        #[test]
        fn a_global_record_stays_inline_and_keeps_its_element() {
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path();
            let deny = element(
                piece("claude", "claude", "settings.json", Some("/permissions/deny")),
                DENY_RM,
            );
            let model = piece("claude", "claude", "settings.json", Some("/model"));
            let record = record_of(ArtifactKind::Settings, BINDING, vec![deny.clone(), model.clone()]);

            let state = reload(home, vec![record]);

            assert_eq!(state.settings_store, SettingsStore::Inline);
            let outputs = &state.get(ArtifactKind::Settings, BINDING).unwrap().outputs;
            assert_eq!(*outputs, [deny, model]);

            let global = InstallState::global_path(&home.join("state"));
            let config = home.join("grimoire.toml");
            state.persist(ConfigScope::Global, home, home, &config).unwrap();
            let saved = std::fs::read(&global).unwrap();
            let file: serde_json::Value = serde_json::from_slice(&saved).unwrap();
            let outputs = &file["records"][0]["outputs"];
            assert_eq!(file["records"][0]["kind"], "settings");
            assert_eq!(outputs[0]["element"], DENY_RM);
            assert!(outputs[1].get("element").is_none(), "a scalar writes no element key");
            assert!(!home.join("settings").exists(), "global scope has no store");

            let again = InstallState::load_global(&global, &settings_roots(home)).unwrap();
            again.save().unwrap();
            assert_eq!(std::fs::read(&global).unwrap(), saved);
        }

        #[test]
        fn an_absent_global_file_loads_inline() {
            let tmp = tempfile::tempdir().unwrap();
            let global = InstallState::global_path(&tmp.path().join("state"));

            let state = InstallState::load_global(&global, &settings_roots(tmp.path())).unwrap();

            assert_eq!(state.settings_store, SettingsStore::Inline);
        }

        #[test]
        fn an_entry_on_a_file_kind_is_dropped() {
            let tmp = tempfile::tempdir().unwrap();
            let claude = PathAnchor::VendorRoot("claude");
            for (kind, anchor, relative) in [
                (ArtifactKind::Skill, claude, "skills/team"),
                (ArtifactKind::Rule, claude, "rules/team.md"),
                (ArtifactKind::Agent, claude, "agents/team.md"),
                (ArtifactKind::Hook, PathAnchor::GrimHome, "hooks/team"),
            ] {
                let legal = anchored("claude", anchor, relative);
                let forged = ClientOutput {
                    entry: Some("/model".to_string()),
                    ..legal.clone()
                };
                let record = record_of(kind, BINDING, vec![legal.clone(), forged]);

                let state = reload(tmp.path(), vec![record]);

                let survived = state.get(kind, BINDING).expect("the legal output keeps the record");
                assert_eq!(survived.outputs, vec![legal], "{kind:?}");
            }
        }

        /// Every output the global state file under `grim_home` holds.
        fn outputs_on_disk(grim_home: &Path) -> Vec<ClientOutput> {
            let bytes = std::fs::read(InstallState::global_path(&grim_home.join("state"))).unwrap();
            let file: InstallStateFile = serde_json::from_slice(&bytes).unwrap();
            file.records.into_iter().flat_map(|record| record.outputs).collect()
        }

        /// What `$OPENCODE_CONFIG` leaves behind when it changes between runs.
        /// `current` is this run's name, so one test covers both directions: run
        /// it plain and with the variable naming `custom.json`.
        #[test]
        fn a_piece_of_another_runs_file_stays_recorded_and_out_of_reach() {
            let tmp = tempfile::tempdir().unwrap();
            let current = opencode_file();
            let other = if current == "custom.json" {
                "opencode.json"
            } else {
                "custom.json"
            };
            let here = piece("opencode", "opencode-config", &current, Some("/permission/bash"));
            let there = piece("opencode", "opencode-config", other, Some("/permission/bash"));
            let record = record_of(ArtifactKind::Settings, BINDING, vec![here.clone(), there.clone()]);

            let state = reload(tmp.path(), vec![record]);
            let seen: Vec<&ClientOutput> = state.iter_records().flat_map(|record| &record.outputs).collect();
            assert_eq!(seen, [&here], "a consumer would resolve it through the moved root");

            state.save().unwrap();
            assert_eq!(outputs_on_disk(tmp.path()), [here.clone(), there.clone()]);

            let path = InstallState::global_path(&tmp.path().join("state"));
            let next_run = InstallState::load_global(&path, &settings_roots(tmp.path())).unwrap();
            next_run.save().unwrap();
            assert_eq!(outputs_on_disk(tmp.path()), [here, there], "a second run loses nothing");
        }

        /// A rewrite in the gap keeps the piece, and an uninstall takes it along.
        #[test]
        fn a_withheld_output_goes_back_on_its_record_and_leaves_with_it() {
            let tmp = tempfile::tempdir().unwrap();
            let path = InstallState::global_path(&tmp.path().join("state"));
            let names = ["kept", "removed"];
            let records = names.map(|name| record_of(ArtifactKind::Settings, name, vec![]));
            let mut state = state_at(path, records.to_vec());
            let output = piece("opencode", "opencode-config", "custom.json", Some("/permission/bash"));
            for name in names {
                let key = (ArtifactKind::Settings, name.to_string());
                state.withheld.insert(key, vec![output.clone()]);
            }

            state.record(record_of(ArtifactKind::Settings, "kept", vec![]));
            state.remove(ArtifactKind::Settings, "removed");
            state.save().unwrap();

            assert_eq!(outputs_on_disk(tmp.path()), [output]);
        }

        /// A skill's name can spell OpenCode's file, and no variable moves a skill.
        #[test]
        fn only_a_settings_output_is_ever_set_aside() {
            let tmp = tempfile::tempdir().unwrap();
            let roots = settings_roots(tmp.path());
            let scope = ConfigScope::Global;
            let piece = piece("opencode", "opencode-config", "other.json", Some("/permission/bash"));
            assert!(is_in_another_runs_file(
                &piece,
                ArtifactKind::Settings,
                BINDING,
                scope,
                &roots
            ));

            let skill = anchored("opencode", PathAnchor::OpenCodeSkills, "other");
            let named_like_the_file = opencode_file();
            assert!(!is_in_another_runs_file(
                &skill,
                ArtifactKind::Skill,
                &named_like_the_file,
                scope,
                &roots
            ));
        }

        /// A carried state can name a client with no settings file on this
        /// host. Its pieces wait for a host that has one; anywhere else only
        /// OpenCode's renamable file is another run's.
        #[test]
        fn a_piece_of_a_client_with_no_file_here_waits_for_one() {
            let roots = settings_roots(tempfile::tempdir().unwrap().path());
            let warp = piece(
                "warp",
                "warp-config",
                "settings.toml",
                Some("/agents/knowledge/rules_enabled"),
            );
            assert!(file_is_elsewhere(&warp, ClientTarget::Warp, None));

            for client in settings_hosts() {
                let Some(file) = file_here(client, &roots) else {
                    continue;
                };
                let mut renamed = a_piece_in(client, &file);
                renamed.target.relative = "other.json".to_string();
                let renamable = client == ClientTarget::OpenCode;
                assert_eq!(file_is_elsewhere(&renamed, client, Some(&file)), renamable, "{client}");
                renamed.target.relative = "sub/other.json".to_string();
                assert!(
                    !file_is_elsewhere(&renamed, client, Some(&file)),
                    "{client} below the root"
                );
            }
        }

        #[test]
        fn a_forged_output_a_variable_cannot_explain_leaves_the_file() {
            let opencode = |root, relative: &str, pointer| piece("opencode", root, relative, Some(pointer));
            let forged = [
                (
                    "below the root",
                    opencode("opencode-config", "sub/custom.json", "/permission/bash"),
                ),
                (
                    "a key no row lists",
                    opencode("opencode-config", "custom.json", "/apiKeyHelper"),
                ),
                (
                    "a map key the row closes",
                    opencode("opencode-config", "custom.json", "/permission/shell"),
                ),
                (
                    "an element on a scalar",
                    element(opencode("opencode-config", "custom.json", "/permission/bash"), DENY_RM),
                ),
                ("another root", opencode("claude", "custom.json", "/permission/bash")),
                (
                    "the root skills sit under",
                    ClientOutput {
                        entry: Some("/permission/bash".to_string()),
                        ..anchored("opencode", PathAnchor::OpenCodeRoot, "custom.json")
                    },
                ),
                (
                    "the grim home",
                    ClientOutput {
                        entry: Some("/permission/bash".to_string()),
                        ..anchored("opencode", PathAnchor::GrimHome, "custom.json")
                    },
                ),
                (
                    "a sibling of a file no variable renames",
                    piece("claude", "claude", ".credentials.json", Some("/model")),
                ),
                (
                    "a sibling of Codex's file",
                    piece("codex", "codex", "other.toml", Some("/sandbox_mode")),
                ),
            ];
            for (label, output) in forged {
                let tmp = tempfile::tempdir().unwrap();
                let record = record_of(ArtifactKind::Settings, BINDING, vec![output]);
                reload(tmp.path(), vec![record]).save().unwrap();
                assert_eq!(outputs_on_disk(tmp.path()), [], "{label}");
            }

            let tmp = tempfile::tempdir().unwrap();
            let kept = opencode("opencode-config", "custom.json", "/permission/bash");
            let record = record_of(ArtifactKind::Settings, BINDING, vec![kept.clone()]);
            reload(tmp.path(), vec![record]).save().unwrap();
            assert_eq!(outputs_on_disk(tmp.path()), [kept], "the control");
        }

        #[test]
        fn a_forged_output_is_dropped_beside_a_real_one() {
            let keyless = ClientTarget::ALL
                .into_iter()
                .find(|client| client.vendor().settings_fields().is_empty())
                .expect("a client that lists no settings key");
            let real = piece("claude", "claude", "settings.json", Some("/model"));
            let claude = |pointer| piece("claude", "claude", "settings.json", Some(pointer));
            let rules = |file| piece("codex", "codex", file, None);
            let forged = [
                ("a key a hook owns", claude("/hooks")),
                ("a member an MCP entry owns", claude("/mcpServers/server")),
                ("a key no row lists", claude("/apiKeyHelper")),
                ("a member inside a scalar", claude("/model/name")),
                (
                    "a member inside a map entry",
                    claude("/extraKnownMarketplaces/team/source"),
                ),
                ("a pointer with no slash", claude("model")),
                ("a pointer with a bad escape", claude("/model~2")),
                ("the whole document", claude("")),
                (
                    "a map key the row closes",
                    piece(
                        "opencode",
                        "opencode-config",
                        &opencode_file(),
                        Some("/permission/shell"),
                    ),
                ),
                (
                    "a sibling file in the root",
                    piece("claude", "claude", ".credentials.json", Some("/model")),
                ),
                (
                    "a namesake below the root",
                    piece("claude", "claude", "backup/settings.json", Some("/model")),
                ),
                (
                    "the grim home",
                    ClientOutput {
                        entry: Some("/model".to_string()),
                        ..anchored("claude", PathAnchor::GrimHome, "settings.json")
                    },
                ),
                (
                    "another client's root",
                    piece("claude", "codex", "settings.json", Some("/model")),
                ),
                (
                    "a client listing no key",
                    piece(
                        keyless.as_str(),
                        keyless.vendor().name(),
                        "settings.json",
                        Some("/model"),
                    ),
                ),
                (
                    "an unknown client",
                    piece("nobody", "claude", "settings.json", Some("/model")),
                ),
                ("an element on a scalar", element(claude("/model"), DENY_RM)),
                ("a set with no element", claude("/permissions/deny")),
                (
                    "an element on a map entry",
                    element(claude("/extraKnownMarketplaces/team"), DENY_RM),
                ),
                (
                    "a config file with no pointer",
                    piece("claude", "claude", "settings.json", None),
                ),
                (
                    "a rules file a client does not own",
                    piece("claude", "claude", "rules/grim-team.rules", None),
                ),
                ("codex's own rules", rules("rules/default.rules")),
                ("another binding's rules", rules("rules/grim-other.rules")),
                ("a config file as an own file", rules("config.toml")),
                (
                    "a rules file with a pointer",
                    piece("codex", "codex", "rules/grim-team.rules", Some("/sandbox_mode")),
                ),
                (
                    "a rules file with an element",
                    element(rules("rules/grim-team.rules"), DENY_RM),
                ),
                (
                    "a support directory",
                    ClientOutput {
                        support_dir: Some(AnchoredPath {
                            anchor: PathAnchor::VendorRoot("claude"),
                            relative: "team".to_string(),
                        }),
                        ..claude("/model")
                    },
                ),
            ];

            for (shape, output) in forged {
                let (kept, warnings) = warnings_during(|| survivors(vec![real.clone(), output]));

                assert_eq!(kept.as_slice(), std::slice::from_ref(&real), "{shape}");
                assert!(warnings.contains("dropped a recorded output of settings"), "{shape}");
            }
        }

        const fn row(pointer: &'static str, merge: MergeClass) -> SettingsField {
            SettingsField {
                pointer,
                ty: SettingsValueType::Bool,
                merge,
                scopes: SettingsScopes::Both,
                map_keys: None,
                project_values: None,
                required_by_client: false,
            }
        }

        const ROWS: [SettingsField; 5] = [
            row("/permission", MergeClass::Scalar),
            SettingsField {
                map_keys: Some(&["read", "edit"]),
                ..row("/permission/<tool>", MergeClass::Map)
            },
            row("/marketplaces/<name>", MergeClass::Map),
            row("/sandbox/roots", MergeClass::Set),
            row("rules", MergeClass::OwnFile),
        ];

        fn pointer_of(entry: Option<&str>) -> Option<&'static str> {
            settings_row(&ROWS, entry).map(|row| row.pointer)
        }

        #[test]
        fn a_pointer_finds_the_row_that_spells_it() {
            assert_eq!(pointer_of(Some("/permission")), Some("/permission"));
            assert_eq!(pointer_of(Some("/sandbox/roots")), Some("/sandbox/roots"));
            assert_eq!(pointer_of(Some("/sandbox")), None, "a container has no row");
            assert_eq!(pointer_of(Some("/sandbox/roots/0")), None);
            assert_eq!(pointer_of(Some("/sandbox/other")), None);
        }

        #[test]
        fn a_map_row_takes_one_key_from_the_set_it_closes() {
            assert_eq!(pointer_of(Some("/permission/read")), Some("/permission/<tool>"));
            assert_eq!(pointer_of(Some("/permission/shell")), None);
            assert_eq!(pointer_of(Some("/marketplaces/any~1key")), Some("/marketplaces/<name>"));
            assert_eq!(pointer_of(Some("/marketplaces")), None);
            assert_eq!(pointer_of(Some("/marketplaces/a/b")), None);
        }

        #[test]
        fn no_pointer_finds_the_row_that_owns_a_file() {
            assert_eq!(pointer_of(None), Some("rules"));
            assert_eq!(pointer_of(Some("rules")), None, "the row is not a pointer");
            assert_eq!(settings_row(&ROWS[..4], None).map(|row| row.pointer), None);
        }

        #[test]
        fn a_file_matches_by_its_anchored_path_in_either_json_spelling() {
            let file = |client, here: &str, relative: &str| is_settings_file(client, relative, here);
            let (claude, kiro) = (ClientTarget::Claude, ClientTarget::Kiro);

            assert!(file(claude, "settings.json", "settings.json"));
            assert!(file(ClientTarget::Codex, "config.toml", "config.toml"));
            assert!(file(ClientTarget::OpenCode, "opencode.json", "opencode.jsonc"));
            assert!(file(ClientTarget::OpenCode, "opencode.jsonc", "opencode.json"));
            assert!(file(ClientTarget::Amp, "settings.json", "settings.jsonc"));
            assert!(file(ClientTarget::Kilo, "kilo.jsonc", "kilo.json"));
            assert!(file(ClientTarget::OpenCode, "custom.json", "custom.json"));
            assert!(file(kiro, "settings/cli.json", "settings/cli.json"));
            assert!(!file(claude, "settings.json", "settings.jsonc"), "one name only");
            assert!(!file(kiro, "settings/cli.json", "settings/cli.jsonc"), "one name only");
            assert!(!file(claude, "settings.json", "config.toml"));
            assert!(!file(claude, "settings.json", "backup/settings.json"));
            assert!(!file(kiro, "settings/cli.json", "cli.json"), "the name alone");
            assert!(!file(kiro, "settings/cli.json", "other/cli.json"));
        }
    }

    /// A status write of proven records under the state-file lock, and the
    /// `persist` that waits for it.
    mod commit_proven {
        use super::*;

        /// A project workspace with `GRIM_HOME` beside it.
        struct Scope {
            dir: tempfile::TempDir,
            roots: AnchorRoots,
            config: PathBuf,
        }

        fn scope() -> Scope {
            let dir = tempfile::tempdir().unwrap();
            let workspace = dir.path().join("ws");
            let grim_home = dir.path().join("home");
            std::fs::create_dir_all(&workspace).unwrap();
            std::fs::create_dir_all(&grim_home).unwrap();
            let config = workspace.join("grimoire.toml");
            std::fs::write(&config, "").unwrap();
            let roots = AnchorRoots {
                workspace,
                grim_home,
                vendor_roots: Default::default(),
                opencode_skills: None,
                claude_user_dir: None,
                agents_skills: None,
            };
            Scope { dir, roots, config }
        }

        impl Scope {
            fn state_path(&self) -> PathBuf {
                InstallState::project_state_path(&self.roots.workspace)
            }

            fn load(&self) -> InstallState {
                InstallState::load_project(&self.roots.workspace, &self.roots.grim_home, &self.config).unwrap()
            }

            /// A rule record pinned to `pin` whose one output holds `body` on disk.
            fn rule(&self, name: &str, body: &str, pin: char) -> InstallRecord {
                let mut rec = record(name, ArtifactKind::Rule);
                rec.source = LockedSource::Registry(pinned(name, pin));
                // The load drops an output off the client's rule surface.
                rec.outputs[0].target.relative = format!(".claude/rules/{name}.md");
                let file = self.roots.workspace.join(&rec.outputs[0].target.relative);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(&file, body).unwrap();
                rec.outputs[0].content_hash = rec.outputs[0]
                    .current_hash(ArtifactKind::Rule, &self.roots, Containment::Strict)
                    .unwrap();
                rec
            }

            /// Another writer's state: exactly `records`, persisted.
            fn seed(&self, records: &[InstallRecord]) {
                let mut state = InstallState::empty(&self.state_path());
                for rec in records {
                    state.record(rec.clone());
                }
                state
                    .persist(
                        ConfigScope::Project,
                        &self.roots.workspace,
                        &self.roots.grim_home,
                        &self.config,
                    )
                    .unwrap();
            }

            /// A commit whose evidence lock names `pin` for every node.
            fn commit(&self, proven: &[ProvenRecord], pin: char) -> CommitOutcome {
                InstallState::commit_proven(ConfigScope::Project, &self.roots, &self.config, proven, || {
                    move |key: &NodeKey| Some(LockedSource::Registry(pinned(&key.1, pin)))
                })
            }

            fn on_disk(&self, name: &str) -> Option<InstallRecord> {
                self.load().get(ArtifactKind::Rule, name).cloned()
            }
        }

        fn proven(prior: Option<&InstallRecord>, record: &InstallRecord) -> ProvenRecord {
            ProvenRecord {
                prior: prior.cloned(),
                record: record.clone(),
            }
        }

        #[test]
        fn a_proven_record_is_written_atomically_without_the_config_lock() {
            let s = scope();
            let old = s.rule("x", "old", 'a');
            s.seed(std::slice::from_ref(&old));
            let new = s.rule("x", "new", 'b');
            #[cfg(unix)]
            let inode = {
                use std::os::unix::fs::MetadataExt as _;
                std::fs::metadata(s.state_path()).unwrap().ino()
            };
            let _config_lock = AdvisoryFileLock::try_acquire(&s.config).unwrap();

            assert_eq!(s.commit(&[proven(Some(&old), &new)], 'b'), CommitOutcome::Written(1));

            assert_eq!(s.on_disk("x"), Some(new));
            // temp + rename: a new inode, and no temp file or lock sidecar left behind.
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt as _;
                assert_ne!(std::fs::metadata(s.state_path()).unwrap().ino(), inode);
            }
            let mut names: Vec<String> = std::fs::read_dir(s.state_path().parent().unwrap())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            assert_eq!(names, [".gitignore", "state.json"]);
        }

        #[test]
        fn a_new_record_creates_the_state_directory_with_its_gitignore() {
            let s = scope();
            let new = s.rule("x", "new", 'b');

            assert_eq!(s.commit(&[proven(None, &new)], 'b'), CommitOutcome::Written(1));

            assert_eq!(s.on_disk("x"), Some(new));
            assert!(s.roots.workspace.join(".grimoire/.gitignore").is_file());
        }

        #[test]
        fn a_record_another_writer_changed_removed_repinned_or_added_is_left_alone() {
            let changed = |rec: &InstallRecord| {
                let mut rec = rec.clone();
                rec.outputs[0].content_hash = Algorithm::Sha256.hash(b"theirs");
                rec
            };
            let repinned = |rec: &InstallRecord| InstallRecord {
                source: LockedSource::Registry(pinned("x", 'c')),
                ..rec.clone()
            };
            for case in ["changed", "removed", "repinned", "added"] {
                let s = scope();
                let old = s.rule("x", "old", 'a');
                let (prior, theirs) = match case {
                    "changed" => (Some(&old), Some(changed(&old))),
                    "removed" => (Some(&old), None),
                    "repinned" => (Some(&old), Some(repinned(&old))),
                    _ => (None, Some(old.clone())),
                };
                let new = s.rule("x", "new", 'b');
                s.seed(theirs.as_slice());
                let before = std::fs::read(s.state_path()).unwrap();

                assert_eq!(
                    s.commit(&[proven(prior, &new)], 'b'),
                    CommitOutcome::Written(0),
                    "{case}"
                );

                assert_eq!(
                    std::fs::read(s.state_path()).unwrap(),
                    before,
                    "{case}: nothing written"
                );
            }
        }

        #[test]
        fn a_node_whose_evidence_pin_or_files_moved_is_skipped_and_the_rest_written() {
            let s = scope();
            let (a0, b0, c0) = (
                s.rule("a", "old", 'a'),
                s.rule("b", "old", 'a'),
                s.rule("c", "old", 'a'),
            );
            s.seed(&[a0.clone(), b0.clone(), c0.clone()]);
            let a1 = s.rule("a", "new", 'b');
            // Proven against pin `c`, while the evidence lock now names `b`.
            let b1 = s.rule("b", "new", 'c');
            let c1 = s.rule("c", "new", 'b');
            std::fs::write(
                s.roots.workspace.join(&c1.outputs[0].target.relative),
                "edited after the proof",
            )
            .unwrap();
            // Never adoption candidates, whatever the proof says.
            let hook = InstallRecord {
                kind: ArtifactKind::Hook,
                name: "h".into(),
                source: LockedSource::Registry(pinned("h", 'b')),
                dev: false,
                outputs: vec![],
            };
            let dev = InstallRecord {
                name: "d".into(),
                source: LockedSource::Registry(pinned("d", 'b')),
                dev: true,
                outputs: vec![],
                ..a1.clone()
            };
            let items = [
                proven(Some(&a0), &a1),
                proven(Some(&b0), &b1),
                proven(Some(&c0), &c1),
                proven(None, &hook),
                proven(None, &dev),
            ];

            assert_eq!(s.commit(&items, 'b'), CommitOutcome::Written(1));

            let state = s.load();
            assert_eq!(state.get(ArtifactKind::Rule, "a"), Some(&a1));
            assert_eq!(state.get(ArtifactKind::Rule, "b"), Some(&b0));
            assert_eq!(state.get(ArtifactKind::Rule, "c"), Some(&c0));
            assert_eq!(state.get(ArtifactKind::Hook, "h"), None);
            assert_eq!(state.get(ArtifactKind::Rule, "d"), None);
        }

        /// A new record whose outputs are all gone at commit time, as after an
        /// uninstall that ran between the proof and the commit, is not written;
        /// one present matching output still writes the record.
        #[test]
        fn a_new_record_whose_outputs_are_all_gone_is_not_written() {
            let s = scope();
            s.seed(&[]);
            let gone = s.rule("x", "new", 'b');
            std::fs::remove_file(s.roots.workspace.join(&gone.outputs[0].target.relative)).unwrap();
            let mut kept = s.rule("y", "new", 'b');
            let absent = ClientOutput {
                client: "copilot".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: ".github/instructions/y.instructions.md".to_string(),
                },
                ..kept.outputs[0].clone()
            };
            kept.outputs.push(absent);

            assert_eq!(
                s.commit(&[proven(None, &gone), proven(None, &kept)], 'b'),
                CommitOutcome::Written(1)
            );

            assert_eq!(s.on_disk("x"), None);
            assert!(s.on_disk("y").is_some());
        }

        #[test]
        fn a_held_state_lock_skips_the_commit() {
            let s = scope();
            let old = s.rule("x", "old", 'a');
            s.seed(std::slice::from_ref(&old));
            let new = s.rule("x", "new", 'b');
            let before = std::fs::read(s.state_path()).unwrap();
            let _held = AdvisoryFileLock::try_acquire(&s.state_path()).unwrap();

            assert_eq!(
                s.commit(&[proven(Some(&old), &new)], 'b'),
                CommitOutcome::Skipped(SkipCause::Contended)
            );

            assert_eq!(std::fs::read(s.state_path()).unwrap(), before);
        }

        #[cfg(unix)]
        #[test]
        fn a_linked_grimoire_or_state_file_is_refused_and_nothing_is_written_outside() {
            use std::os::unix::fs::symlink;
            let refused = CommitOutcome::Skipped(SkipCause::LinkedOrOutside);

            let s = scope();
            let outside = s.dir.path().join("outside");
            std::fs::create_dir_all(&outside).unwrap();
            symlink(&outside, s.roots.workspace.join(".grimoire")).unwrap();
            let new = s.rule("x", "new", 'b');
            assert_eq!(s.commit(&[proven(None, &new)], 'b'), refused);
            assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0, "nothing lands outside");

            let s = scope();
            s.seed(&[]);
            let outside = s.dir.path().join("outside");
            std::fs::create_dir_all(&outside).unwrap();
            let elsewhere = outside.join("state.json");
            std::fs::rename(s.state_path(), &elsewhere).unwrap();
            symlink(&elsewhere, s.state_path()).unwrap();
            let before = std::fs::read(&elsewhere).unwrap();
            let new = s.rule("x", "new", 'b');
            assert_eq!(s.commit(&[proven(None, &new)], 'b'), refused);
            assert_eq!(std::fs::read(&elsewhere).unwrap(), before);
            assert_eq!(
                std::fs::read_dir(&outside).unwrap().count(),
                1,
                "no lock sidecar outside"
            );
        }

        #[cfg(unix)]
        #[test]
        fn a_read_only_state_directory_skips_the_commit() {
            use std::os::unix::fs::PermissionsExt as _;
            let s = scope();
            let old = s.rule("x", "old", 'a');
            s.seed(std::slice::from_ref(&old));
            let new = s.rule("x", "new", 'b');
            let dir = s.state_path().parent().unwrap().to_path_buf();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
            let writable = tempfile::tempfile_in(&dir).is_ok();

            let outcome = s.commit(&[proven(Some(&old), &new)], 'b');

            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
            // Root writes through 0o555, so the failure cannot be provoked.
            if writable {
                return;
            }
            assert_eq!(outcome, CommitOutcome::Skipped(SkipCause::ReadOnly));
            assert_eq!(s.on_disk("x"), Some(old));
        }

        #[test]
        fn nothing_proven_writes_nothing_and_creates_no_directory() {
            let s = scope();
            assert_eq!(s.commit(&[], 'b'), CommitOutcome::Written(0));
            assert!(!s.roots.workspace.join(".grimoire").exists());

            s.seed(&[s.rule("x", "old", 'a')]);
            let bytes = std::fs::read(s.state_path()).unwrap();
            let mtime = std::fs::metadata(s.state_path()).unwrap().modified().unwrap();
            assert_eq!(s.commit(&[], 'b'), CommitOutcome::Written(0));
            assert_eq!(std::fs::read(s.state_path()).unwrap(), bytes);
            assert_eq!(std::fs::metadata(s.state_path()).unwrap().modified().unwrap(), mtime);
        }

        #[test]
        fn a_commit_whose_every_item_fails_the_re_check_creates_no_directory() {
            let s = scope();
            // Proven against pin `c`, while the evidence lock now names `b`.
            let moved = s.rule("x", "new", 'c');

            assert_eq!(s.commit(&[proven(None, &moved)], 'b'), CommitOutcome::Written(0));

            assert!(!s.roots.workspace.join(".grimoire").exists());
        }

        /// A lock keyed on a linked state file would put its sidecar beside the
        /// file the link names, so a persist through a link takes none.
        #[cfg(unix)]
        #[test]
        fn persist_through_a_linked_state_file_locks_nothing_beside_its_target() {
            let s = scope();
            s.seed(&[]);
            let outside = s.dir.path().join("outside");
            std::fs::create_dir_all(&outside).unwrap();
            let elsewhere = outside.join("state.json");
            std::fs::rename(s.state_path(), &elsewhere).unwrap();
            std::os::unix::fs::symlink(&elsewhere, s.state_path()).unwrap();
            // Held on the target's sidecar: a persist that locked it would wait the lock out.
            let _held = AdvisoryFileLock::try_acquire(&elsewhere).unwrap();
            let state = InstallState::empty(&s.state_path());

            let started = Instant::now();
            state
                .persist(ConfigScope::Project, &s.roots.workspace, &s.roots.grim_home, &s.config)
                .unwrap();
            let waited = started.elapsed();

            assert!(
                waited < PERSIST_LOCK_WAIT,
                "locked beside the link's target: {waited:?}"
            );
        }

        #[test]
        fn persist_waits_at_most_two_seconds_on_a_held_lock_then_writes() {
            let s = scope();
            std::fs::create_dir_all(s.state_path().parent().unwrap()).unwrap();
            let rec = s.rule("x", "old", 'a');
            let mut state = s.load();
            state.record(rec.clone());
            let _held = AdvisoryFileLock::try_acquire(&s.state_path()).unwrap();

            let started = Instant::now();
            state
                .persist(ConfigScope::Project, &s.roots.workspace, &s.roots.grim_home, &s.config)
                .expect("a held lock delays a persist, never fails it");
            let waited = started.elapsed();

            assert!(waited >= PERSIST_LOCK_WAIT, "{waited:?}");
            assert!(waited < PERSIST_LOCK_WAIT * 3, "{waited:?}");
            assert_eq!(s.on_disk("x"), Some(rec));
        }

        #[test]
        fn persist_takes_the_lock_once_its_holder_releases_it() {
            let s = scope();
            std::fs::create_dir_all(s.state_path().parent().unwrap()).unwrap();
            let rec = s.rule("x", "old", 'a');
            let mut state = s.load();
            state.record(rec.clone());
            let held = AdvisoryFileLock::try_acquire(&s.state_path()).unwrap();
            let release = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                drop(held);
            });

            let started = Instant::now();
            state
                .persist(ConfigScope::Project, &s.roots.workspace, &s.roots.grim_home, &s.config)
                .unwrap();
            let waited = started.elapsed();
            release.join().unwrap();

            assert!(waited >= Duration::from_millis(150), "{waited:?}");
            assert!(waited < PERSIST_LOCK_WAIT, "took the lock on release: {waited:?}");
            assert_eq!(s.on_disk("x"), Some(rec));
            AdvisoryFileLock::try_acquire(&s.state_path()).expect("persist releases the lock");
        }
    }
}
