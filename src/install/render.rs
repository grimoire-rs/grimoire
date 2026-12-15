// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! The per-vendor frontmatter projection engine.
//!
//! Lifts tool-namespaced `metadata` keys (`claude.<field>: "…"`) out of a
//! canonical, agentskills-pure artifact into the native typed frontmatter
//! each client actually reads. The canonical artifact stays spec-compliant
//! on the wire: `metadata` values are strings, tool capabilities are
//! namespaced keys inside it. The same projection runs for skills and for
//! rule `metadata`, against the registries each [`Vendor`] declares:
//!
//! - a known `<vendor>.<field>` key converts to the field's native YAML
//!   type and is emitted as a native top-level key;
//! - an unknown `<vendor>.<field>` key is a typo guard: **warn + drop**;
//! - a known key with an invalid literal is a hard [`RenderError`]
//!   (fails publish, never silently ships a broken value);
//! - a foreign-namespace key (`opencode.*` while rendering Claude) is
//!   dropped silently;
//! - plain metadata keys (no known tool prefix) pass through unchanged.
//!
//! This module is pure mechanics; vendor field knowledge lives in the
//! [`Vendor`] registries (`vendor_claude` / `vendor_opencode` /
//! `vendor_copilot`). The projection is deterministic: identical input
//! yields byte-identical output, so rendered files can be
//! integrity-hashed like any generated file.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::sync::LazyLock;

use serde_yaml::Value;

use crate::oci::ArtifactKind;
use crate::skill::agent_frontmatter::ParsedAgent;
use crate::skill::rule_frontmatter::ParsedRule;
use crate::skill::{AgentFrontmatter, RuleFrontmatter, SkillFrontmatter};

use super::client_target::ClientTarget;
use super::native::{self, FormatGeneration, NativeKey, NativePhase, RenderContext};
use super::vendor::{FieldType, KindSupport, KnownField, Vendor};

/// The known tool namespaces a `metadata` key may carry. Keys prefixed
/// with anything else (`vendor.x`) are plain metadata, not tool keys.
///
/// Derived from [`ClientTarget::ALL`] so a new vendor reserves its namespace
/// automatically — the one non-compile-forced per-vendor edit the old literal
/// required (`adr_vendor_wave_expansion.md` §4). A `dyn` trait call is not
/// const-evaluable, so this is a [`LazyLock`] rather than a `const`.
///
/// **A client reserves a namespace only if it is a real vendor.**
/// [`ClientTarget::Agents`] is excluded, and the reason is specific to that
/// name rather than general: the generic client is vendor-neutral by
/// definition, owns no metadata namespace, and lifts nothing (all three of its
/// field registries are empty) — and `agents` is an ordinary English word
/// likely to appear in skill metadata that has nothing to do with a vendor, so
/// reserving `agents.*` would strip genuine user data broadly. A name like
/// `cline.*` or `kilo.*` carries no such risk.
///
/// Reservation itself is **additive, not a break**: it is the shipped
/// behaviour every client already follows (`codex` and `antigravity` are the
/// released precedent), it is documented as policy in
/// `docs/src/content/docs/vendor-metadata.md`, and the newly-reserved key is dropped with a
/// **warning that names it**, never silently. Drift is measured by hashing the
/// installed file against its recorded `content_hash`, never by re-rendering,
/// and grim only re-renders on force, a pin change, or a newly added client —
/// re-recording the hash in the same pass. So an untouched install never
/// falsely reports `Modified`.
static KNOWN_NAMESPACES: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    ClientTarget::ALL
        .iter()
        .filter(|c| !matches!(c, ClientTarget::Agents))
        .map(|c| c.vendor().name())
        .collect()
});

/// A projection failure: a known namespaced key carries a literal that
/// cannot convert to the field's native type. Hard error — publish fails
/// rather than shipping a silently broken value.
#[derive(thiserror::Error, Debug)]
pub enum RenderError {
    /// A known `<vendor>.<field>` key with an unconvertible value.
    ///
    /// Escaped on the attribute rather than at the four construction sites:
    /// `value` is unconstrained registry-fetched text and this reaches a
    /// terminal through `SkillErrorKind::MetadataInvalid`'s `#[source]` chain.
    /// `key` is a closed-set `<vendor>.<field>` today — escaped anyway, so a
    /// future field lookup that stops matching exactly cannot silently reopen
    /// the hole (the `ClientsInvalid::Duplicate` precedent).
    #[error("invalid value '{}' for metadata key '{}': expected {expected}", .value.escape_debug(), .key.escape_debug())]
    InvalidValue {
        /// The full namespaced metadata key (`claude.effort`).
        key: String,
        /// The offending string literal.
        value: String,
        /// Human-readable description of accepted literals.
        expected: String,
    },

    /// A native key this client cannot receive: the value is not valid YAML,
    /// TOML cannot hold it, or the merged document does not serialize. The
    /// install refuses this client before any write.
    #[error(
        "{subject} not installed for {client}: native key '{}' is not valid YAML, not representable in {client}'s format, or cannot be serialized",
        .key.escape_debug()
    )]
    NativeKeyRefused {
        /// The artifact, as `skill 'name'`.
        subject: String,
        /// The client refused.
        client: &'static str,
        /// The raw metadata key (or keys, comma-joined).
        key: String,
        /// The parser, converter or serializer failure.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },

    /// Serializing a rendered document to its native on-disk format failed.
    /// In practice unreachable for the flat string tables grim emits (Codex
    /// agent TOML) — surfaced rather than `.expect()`-panicked to keep
    /// library code free of panics across the render boundary.
    #[error("failed to serialize rendered {format} document")]
    Serialization {
        /// The target format (e.g. `TOML`).
        format: &'static str,
        /// The underlying serializer error.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

/// The result of projecting a skill's frontmatter for one vendor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedSkill {
    /// The re-serialized frontmatter YAML (no `---` fences).
    pub frontmatter_yaml: String,
    /// Typo-guard warnings (unknown `<vendor>.*` keys, override notes).
    pub warnings: Vec<String>,
}

/// A fully rendered document (skill or rule index) for one vendor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedDoc {
    /// The complete rendered document.
    pub document: String,
    /// Typo-guard warnings from the projection.
    pub warnings: Vec<String>,
}

/// The generic projection of a metadata map for one vendor.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleProjection {
    /// The vendor's lifted `(native key, value)` pairs, registry order.
    pub lifted: Vec<(&'static str, Value)>,
    /// The client's native keys, merged after the typed fields.
    pub native: NativeLane,
    /// The frontmatter with every tool-namespaced metadata key removed
    /// (plain metadata, `paths`, and forward-compat extras preserved).
    pub cleaned: RuleFrontmatter,
    /// Typo-guard warnings (unknown own-namespace keys).
    pub warnings: Vec<String>,
    /// Whether any tool-namespaced key was present at all — `false` means
    /// a canonical-style vendor can install the source bytes verbatim.
    pub had_tool_keys: bool,
}

/// Whether `fm` carries any tool-namespaced metadata key — i.e. whether a
/// render would differ from the canonical bytes. `false` means the caller
/// can (and should) copy the file verbatim: byte-identical installs for
/// plain skills.
pub fn has_tool_namespaced_metadata(fm: &SkillFrontmatter) -> bool {
    fm.metadata.keys().any(|k| split_namespaced(k).is_some())
}

/// Whether `vendor_name` reserves a `<name>.` metadata prefix. False only for
/// the vendor-neutral `agents` client — see [`KNOWN_NAMESPACES`] for why.
///
/// Test-only: production code asks the question through [`split_namespaced`],
/// which needs the field half too. This exists so an invariant test can derive
/// its client set from the reservation policy instead of restating it.
#[cfg(test)]
pub fn reserves_namespace(vendor_name: &str) -> bool {
    KNOWN_NAMESPACES.contains(&vendor_name)
}

/// Split a metadata key into `(known_namespace, field)`; `None` when the
/// key has no known tool prefix (plain metadata).
fn split_namespaced(key: &str) -> Option<(&str, &str)> {
    let (ns, field) = key.split_once('.')?;
    KNOWN_NAMESPACES.contains(&ns).then_some((ns, field))
}

/// The native keys of one client for one render, parsed and ready to merge.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NativeLane {
    entries: Vec<(NativeKey, Value)>,
    subject: String,
    client: &'static str,
}

impl NativeLane {
    /// Whether no native key applies, so the plain render path stays in use.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The first path segment of the first native key that is one of `names`.
    pub fn first_segment_in(&self, names: &[&str]) -> Option<&str> {
        self.entries
            .iter()
            .filter_map(|(k, _)| k.path.segments().first().map(String::as_str))
            .find(|first| names.contains(first))
    }

    /// Whether a native key sets exactly `path` (a deeper or shallower path
    /// does not count).
    pub fn sets_path(&self, path: &[&str]) -> bool {
        self.entries
            .iter()
            .any(|(k, _)| k.path.segments().iter().map(String::as_str).eq(path.iter().copied()))
    }

    /// The refusal for `key`, naming the artifact and the client.
    pub fn refusal(&self, key: &str, source: Box<dyn std::error::Error + Send + Sync>) -> RenderError {
        RenderError::NativeKeyRefused {
            subject: self.subject.clone(),
            client: self.client,
            key: key.to_string(),
            source,
        }
    }

    /// Merge the keys into `mapping` after the typed and derived fields,
    /// pushing the warning for each value a deeper path discarded.
    pub fn merge_into(&self, mapping: &mut serde_yaml::Mapping, warnings: &mut Vec<String>) {
        warnings.extend(native::merge_native(mapping, &self.entries));
    }

    /// Serialize `mapping`: the plain path keeps its infallible fallback, a
    /// mapping carrying native keys propagates the serializer error.
    ///
    /// # Errors
    ///
    /// [`RenderError::NativeKeyRefused`] when the merged mapping does not serialize.
    pub fn serialize(&self, mapping: &serde_yaml::Mapping) -> Result<String, RenderError> {
        if self.is_empty() {
            return Ok(serialize_mapping(mapping));
        }
        serde_yaml::to_string(mapping).map_err(|e| {
            let keys = self
                .entries
                .iter()
                .map(|(k, _)| k.source_key.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            self.refusal(&keys, Box::new(e))
        })
    }
}

impl NativeLane {
    /// Merge the keys into a TOML document after its typed fields, by the
    /// same order and replace rules as [`Self::merge_into`]: a leaf replaces
    /// in place, a missing table appends, a non-table on the way is discarded.
    ///
    /// # Errors
    ///
    /// [`RenderError::NativeKeyRefused`] for a value TOML cannot hold.
    pub fn merge_into_toml(
        &self,
        doc: &mut toml_edit::DocumentMut,
        warnings: &mut Vec<String>,
    ) -> Result<(), RenderError> {
        for (key, value) in &self.entries {
            native::toml_representable(&key.source_key, value)
                .map_err(|e| self.refusal(&key.source_key, Box::new(e)))?;
        }
        let mut sorted: Vec<&(NativeKey, Value)> = self.entries.iter().collect();
        sorted.sort_by(|a, b| {
            (a.0.path.segments().len(), &a.0.source_key).cmp(&(b.0.path.segments().len(), &b.0.source_key))
        });
        for (key, value) in sorted {
            place_toml(doc.as_table_mut(), 0, key, value, warnings);
        }
        Ok(())
    }
}

fn place_toml(table: &mut toml_edit::Table, depth: usize, key: &NativeKey, value: &Value, warnings: &mut Vec<String>) {
    let segments = key.path.segments();
    let Some(segment) = segments.get(depth) else {
        return;
    };
    if depth + 1 == segments.len() {
        table.insert(segment, yaml_to_toml_item(value));
        return;
    }
    if !table.get(segment).is_some_and(toml_edit::Item::is_table) {
        if let Some(old) = table.get(segment) {
            warnings.push(format!(
                "metadata key '{}' replaces the {} at '{}'; that value is discarded",
                key.source_key.escape_debug(),
                old.type_name(),
                segments[..=depth].join(".").escape_debug()
            ));
        }
        table.insert(segment, toml_edit::Item::Table(toml_edit::Table::new()));
    }
    if let Some(next) = table.get_mut(segment).and_then(toml_edit::Item::as_table_mut) {
        place_toml(next, depth + 1, key, value, warnings);
    }
}

/// A YAML value as a TOML item; a mapping at the top becomes a table. The
/// value passed `native::toml_representable`, so null never occurs.
fn yaml_to_toml_item(value: &Value) -> toml_edit::Item {
    match value {
        Value::Mapping(map) => {
            let mut table = toml_edit::Table::new();
            for (k, v) in map {
                if let Some(k) = k.as_str() {
                    table.insert(k, yaml_to_toml_item(v));
                }
            }
            toml_edit::Item::Table(table)
        }
        other => toml_edit::Item::Value(yaml_to_toml_value(other)),
    }
}

fn yaml_to_toml_value(value: &Value) -> toml_edit::Value {
    match value {
        Value::Bool(b) => toml_edit::Value::from(*b),
        Value::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) => toml_edit::Value::from(i),
            (None, Some(f)) => toml_edit::Value::from(f),
            (None, None) => toml_edit::Value::from(0_i64),
        },
        Value::String(s) => toml_edit::Value::from(s.as_str()),
        Value::Sequence(items) => items
            .iter()
            .map(yaml_to_toml_value)
            .collect::<toml_edit::Array>()
            .into(),
        Value::Mapping(map) => {
            let mut inline = toml_edit::InlineTable::new();
            for (k, v) in map {
                if let Some(k) = k.as_str() {
                    inline.insert(k, yaml_to_toml_value(v));
                }
            }
            inline.into()
        }
        Value::Null | Value::Tagged(_) => toml_edit::Value::from(""),
    }
}

type Metadata = std::collections::BTreeMap<String, String>;

/// The native keys of `metadata` for this render: the active ones, and the
/// reserved ones (`name`, `metadata`) the install parse skips. Both empty
/// when the context is not native-active.
fn split_native(metadata: &Metadata, ctx: &RenderContext) -> (Vec<NativeKey>, Vec<NativeKey>) {
    if !ctx.native_active {
        return (Vec::new(), Vec::new());
    }
    // The install parse never refuses; a malformed key is plain metadata.
    let active = native::parse_native_keys(metadata, NativePhase::Install(*ctx))
        .map(|p| p.keys)
        .unwrap_or_default();
    // A reserved key is skipped by the install parse, so parse each `native.`
    // key alone under the build rules to find it again.
    let reserved = metadata
        .iter()
        .filter(|(k, _)| k.starts_with("native."))
        .filter_map(|(k, v)| {
            let one = Metadata::from([(k.clone(), v.clone())]);
            native::parse_native_keys(&one, NativePhase::Build).ok()?.keys.pop()
        })
        .filter(|k| native::reserved_field(&k.path).is_some())
        .collect();
    (active, reserved)
}

/// Whether `metadata` holds a native key this render applies or drops, which
/// takes the artifact off the verbatim fast path.
pub fn has_native(metadata: &Metadata, ctx: &RenderContext) -> bool {
    let (active, reserved) = split_native(metadata, ctx);
    !active.is_empty() || !reserved.is_empty()
}

/// `metadata` without any native key this render applies or drops, for the
/// clients that do not read it (the universal render).
fn without_native(metadata: &Metadata, ctx: &RenderContext) -> Metadata {
    let (active, reserved) = split_native(metadata, ctx);
    metadata
        .iter()
        .filter(|(k, _)| !active.iter().chain(&reserved).any(|n| &n.source_key == *k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn kind_word(kind: ArtifactKind) -> &'static str {
    match kind {
        ArtifactKind::Skill => "skill",
        ArtifactKind::Rule => "rule",
        _ => "agent",
    }
}

/// Split `metadata` for one render: the plain map with every native key
/// removed (whichever client it names), and the lane of this client's keys.
///
/// A field the client cannot receive (rules for OpenCode and Junie, a skill
/// in the shared pool) is dropped with its warning, and a reserved key is
/// dropped with its own; neither is classified for the gate.
///
/// # Errors
///
/// [`RenderError::NativeKeyRefused`] for a value that is not valid YAML; the
/// install refuses this client before any write.
pub fn split_native_lane(
    metadata: &Metadata,
    vendor: &dyn Vendor,
    kind: ArtifactKind,
    name: Option<&str>,
    ctx: &RenderContext,
    warnings: &mut Vec<String>,
) -> Result<(Metadata, NativeLane), RenderError> {
    let (active, reserved) = split_native(metadata, ctx);
    if active.is_empty() && reserved.is_empty() {
        return Ok((metadata.clone(), NativeLane::default()));
    }
    let plain = metadata
        .iter()
        .filter(|(k, _)| !active.iter().chain(&reserved).any(|n| &n.source_key == *k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let client = vendor.name();
    let subject = match name {
        Some(n) => format!("{} '{}'", kind_word(kind), n.escape_debug()),
        None => kind_word(kind).to_string(),
    };
    let mut lane = NativeLane {
        entries: Vec::new(),
        subject: subject.clone(),
        client,
    };
    for key in reserved.iter().filter(|k| k.client.as_str() == client) {
        warnings.push(format!(
            "{subject} for {client}: native key '{}' sets a reserved field and is dropped",
            key.source_key.escape_debug()
        ));
    }
    for key in active.into_iter().filter(|k| k.client.as_str() == client) {
        if !native::lands(key.client, kind, ctx.landing) {
            warnings.push(dropped_field_warning(&subject, vendor, kind, &key));
            continue;
        }
        let value =
            native::second_parse(&key.source_key, &key.raw).map_err(|e| lane.refusal(&key.source_key, Box::new(e)))?;
        lane.entries.push((key, value));
    }
    Ok((plain, lane))
}

fn dropped_field_warning(subject: &str, vendor: &dyn Vendor, kind: ArtifactKind, key: &NativeKey) -> String {
    let client = vendor.name();
    let field = key.path.dotted();
    if kind == ArtifactKind::Skill {
        let hint = if vendor.pool_capable() {
            format!("; set options.vendors.{client}.shared_skills = false to apply it")
        } else {
            String::new()
        };
        format!(
            "{subject} for {client}: native field '{}' dropped, {client} writes the shared .agents/skills file{hint}",
            field.escape_debug()
        )
    } else {
        format!(
            "{subject} for {client}: native field '{}' dropped, {client} writes no frontmatter for rules",
            field.escape_debug()
        )
    }
}

/// Convert a string metadata literal to the native YAML value for `ty`.
fn convert(key: &str, value: &str, ty: FieldType) -> Result<Value, RenderError> {
    match ty {
        FieldType::Bool => match value {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            other => Err(RenderError::InvalidValue {
                key: key.to_string(),
                value: other.to_string(),
                expected: "'true' or 'false'".to_string(),
            }),
        },
        FieldType::String => Ok(Value::String(value.to_string())),
        FieldType::Enum(allowed) => {
            if allowed.contains(&value) {
                Ok(Value::String(value.to_string()))
            } else {
                Err(RenderError::InvalidValue {
                    key: key.to_string(),
                    value: value.to_string(),
                    expected: format!("one of {}", allowed.join(", ")),
                })
            }
        }
        FieldType::Integer => {
            value
                .parse::<i64>()
                .map(|n| Value::Number(n.into()))
                .map_err(|_| RenderError::InvalidValue {
                    key: key.to_string(),
                    value: value.to_string(),
                    expected: "an integer".to_string(),
                })
        }
        FieldType::Float => match value.parse::<f64>() {
            Ok(f) if f.is_finite() => Ok(Value::Number(serde_yaml::Number::from(f))),
            _ => Err(RenderError::InvalidValue {
                key: key.to_string(),
                value: value.to_string(),
                expected: "a finite number".to_string(),
            }),
        },
        FieldType::CommaList => Ok(comma_list_value(value)),
    }
}

/// A comma-separated string as a native YAML sequence: segments trimmed,
/// empty segments dropped, input order kept. Deterministic, never fails.
pub fn comma_list_value(value: &str) -> Value {
    Value::Sequence(
        value
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| Value::String(s.to_string()))
            .collect(),
    )
}

/// A vendor's agent-name grammar that is narrower than grim's own
/// `[a-z0-9]+([.-][a-z0-9]+)*` ([`crate::skill::skill_name`]). A name the
/// vendor would reject is skipped for that vendor with a warning, never
/// renamed — a rename would break every reference to the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameGrammar {
    /// `[a-z][a-z0-9_-]*` (Junie): no leading digit, no `.`.
    LeadingLetterNoDot,
    /// `[a-z0-9_-]+` (Droid): no `.`.
    NoDot,
}

impl NameGrammar {
    /// The grammar as a regex, for the skip warning.
    pub(crate) fn pattern(self) -> &'static str {
        match self {
            Self::LeadingLetterNoDot => "[a-z][a-z0-9_-]*",
            Self::NoDot => "[a-z0-9_-]+",
        }
    }
}

/// Whether `name` fits `grammar`.
pub(crate) fn agent_name_fits(name: &str, grammar: NameGrammar) -> bool {
    let body = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-';
    let first_ok = match grammar {
        NameGrammar::LeadingLetterNoDot => name.starts_with(|c: char| c.is_ascii_lowercase()),
        NameGrammar::NoDot => !name.is_empty(),
    };
    first_ok && name.chars().all(body)
}

/// Partition a metadata map for one vendor: plain keys into `plain`,
/// the vendor's own known keys converted into `lifted` (registry order),
/// own unknown keys into `warnings`, foreign tool keys dropped.
#[allow(clippy::type_complexity)]
fn partition_metadata(
    metadata: &std::collections::BTreeMap<String, String>,
    registry: &'static [KnownField],
    vendor_name: &str,
) -> Result<
    (
        std::collections::BTreeMap<String, String>,
        Vec<(&'static str, Value)>,
        Vec<String>,
        bool,
    ),
    RenderError,
> {
    let mut plain = std::collections::BTreeMap::new();
    let mut lifted: Vec<(&'static str, Value)> = Vec::new();
    let mut warnings = Vec::new();
    let mut had_tool_keys = false;

    for (key, value) in metadata {
        match split_namespaced(key) {
            None => {
                plain.insert(key.clone(), value.clone());
            }
            Some((ns, field)) if ns == vendor_name => {
                had_tool_keys = true;
                match registry.iter().find(|f| f.field == field) {
                    Some(known) => {
                        let converted = convert(key, value, known.ty)?;
                        lifted.push((known.native, converted));
                    }
                    None => {
                        // `escape_debug` renders the control byte as `\u{…}`;
                        // the raw byte never reaches stderr. Escaped for a
                        // reason `char::is_control` does not cover either: the
                        // bidi and zero-width format characters (U+202E,
                        // U+200B) are not control chars, so a hostile
                        // registry-published key reaches here intact.
                        // `vendor_name` is a closed-set `&'static str`.
                        warnings.push(format!(
                            "unknown metadata key '{}' for client '{vendor_name}': dropped (typo?)",
                            key.escape_debug()
                        ));
                    }
                }
            }
            // Foreign tool namespace: not for this vendor, drop silently.
            Some(_) => {
                had_tool_keys = true;
            }
        }
    }

    // Keep the registry's declared order regardless of BTreeMap iteration
    // order, so the emitted YAML is stable when fields are added.
    lifted.sort_by_key(|(native, _)| registry.iter().position(|f| f.native == *native).unwrap_or(usize::MAX));

    Ok((plain, lifted, warnings, had_tool_keys))
}

/// Project a skill's frontmatter for `target`: lift the vendor's
/// namespaced metadata keys into native typed top-level fields, drop
/// foreign-namespace keys, keep plain metadata, and re-serialize
/// deterministically.
///
/// # Errors
///
/// [`RenderError::InvalidValue`] when a known `<vendor>.<field>` key
/// carries a literal that does not convert to the field's native type.
#[cfg(test)]
pub fn project_skill(fm: &SkillFrontmatter, vendor: &dyn Vendor) -> Result<RenderedSkill, RenderError> {
    project_skill_with(fm, vendor, &RenderContext::default())
}

/// [`project_skill`] for a render context: native keys of this client merge
/// in after the typed fields, and every native key leaves `metadata`.
///
/// # Errors
///
/// As [`project_skill`], plus [`RenderError::NativeKeyRefused`].
pub fn project_skill_with(
    fm: &SkillFrontmatter,
    vendor: &dyn Vendor,
    ctx: &RenderContext,
) -> Result<RenderedSkill, RenderError> {
    let mut native_warnings = Vec::new();
    let (metadata, lane) = split_native_lane(
        &fm.metadata,
        vendor,
        ArtifactKind::Skill,
        Some(fm.name.as_str()),
        ctx,
        &mut native_warnings,
    )?;
    let (plain_metadata, lifted, mut warnings, _) =
        partition_metadata(&metadata, vendor.skill_fields(), vendor.name())?;

    let mut plain = fm.clone();
    plain.metadata = plain_metadata;

    // Serialize the cleaned frontmatter, then append the lifted native
    // keys. serde_yaml's Mapping preserves insertion order, so the output
    // is: struct fields (declaration order), `extra` keys (BTreeMap
    // order), lifted keys (registry order) — fully deterministic.
    let mut mapping = to_mapping(&plain);
    append_lifted(&mut mapping, lifted, vendor.name(), &[], &mut warnings);
    lane.merge_into(&mut mapping, &mut native_warnings);
    warnings.append(&mut native_warnings);

    Ok(RenderedSkill {
        frontmatter_yaml: lane.serialize(&mapping)?,
        warnings,
    })
}

/// Project a rule's `metadata` map for `vendor` in a render context: the
/// projection carries this client's native keys, and `had_tool_keys` holds for
/// any native key. The vendor decides how (and whether) to emit the result.
///
/// # Errors
///
/// [`RenderError::InvalidValue`] for a known key with a bad literal, and
/// [`RenderError::NativeKeyRefused`].
pub fn project_rule_with(
    fm: &RuleFrontmatter,
    vendor: &dyn Vendor,
    ctx: &RenderContext,
) -> Result<RuleProjection, RenderError> {
    let mut native_warnings = Vec::new();
    let (metadata, native) = split_native_lane(
        &fm.metadata,
        vendor,
        ArtifactKind::Rule,
        None,
        ctx,
        &mut native_warnings,
    )?;
    let (plain_metadata, lifted, mut warnings, mut had_tool_keys) =
        partition_metadata(&metadata, vendor.rule_fields(), vendor.name())?;
    had_tool_keys |= has_native(&fm.metadata, ctx);
    warnings.append(&mut native_warnings);
    let mut cleaned = fm.clone();
    cleaned.metadata = plain_metadata;
    Ok(RuleProjection {
        lifted,
        native,
        cleaned,
        warnings,
        had_tool_keys,
    })
}

/// The warning for a client that reads its `globs` value as one
/// comma-separated string (Cursor, Antigravity): a comma inside a glob — a
/// `{a,b}` brace alternation included — splits it into several patterns.
/// The render stays unchanged; this only flags the hazard so the author can
/// split the rule. `None` when no glob carries a comma.
pub fn comma_glob_warning(paths: &[String], client: &str) -> Option<String> {
    paths.iter().any(|p| p.contains(',')).then(|| {
        format!(
            "a glob contains a comma: {client} splits `globs:` on every comma (including inside `{{a,b}}` \
             braces), so the pattern will be read as multiple globs"
        )
    })
}

/// The scope a `Degraded`-scoping client cannot express, said in prose so the
/// model self-gates on it instead of applying the rule everywhere.
///
/// A class-2 compensating render (`adr_vendor_support_tiers`): ordinary body
/// text, deterministic, and gone when the artifact is uninstalled. Empty
/// `paths` yields an empty string; otherwise a blockquote line plus the blank
/// line that keeps the author's body starting cleanly.
pub fn scope_notice(paths: &[String]) -> String {
    if paths.is_empty() {
        return String::new();
    }
    let globs: Vec<String> = paths.iter().map(|p| format!("`{}`", code_span_safe(p))).collect();
    format!(
        "> Applies only when working on files matching {}.\n\n",
        globs.join(", ")
    )
}

/// Neutralize a publisher-supplied glob for the markdown code span it is
/// about to sit in: a backtick would close the span early and let the rest of
/// the value render as live markdown, and a control character (newline
/// included) would break the notice out of its single line. Both collapse to
/// a space.
///
/// Deliberately *not* `vendor::single_line`, which HTML-escapes `<`/`>` —
/// right inside an HTML comment, wrong inside a code span.
fn code_span_safe(glob: &str) -> Cow<'_, str> {
    if glob.chars().any(|c| c.is_control() || c == '`') {
        Cow::Owned(
            glob.chars()
                .map(|c| if c.is_control() || c == '`' { ' ' } else { c })
                .collect(),
        )
    } else {
        Cow::Borrowed(glob)
    }
}

/// The generic projection of an agent's metadata map for one vendor.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentProjection {
    /// The vendor's lifted `(native key, value)` pairs, registry order.
    pub lifted: Vec<(&'static str, Value)>,
    /// The client's native keys, merged after the typed fields.
    pub native: NativeLane,
    /// The frontmatter with every tool-namespaced metadata key removed
    /// (common fields, plain metadata, and forward-compat extras kept).
    pub cleaned: AgentFrontmatter,
    /// Typo-guard warnings (unknown own-namespace keys).
    pub warnings: Vec<String>,
    /// Whether any tool-namespaced key was present at all — `false` means
    /// a canonical-style vendor can install the source bytes verbatim.
    pub had_tool_keys: bool,
}

/// Project an agent's `metadata` map for `vendor`. Pure partition — the
/// vendor decides which common fields to emit and how (the per-vendor
/// emit matrix lives in the `agent_index` impls).
///
/// # Errors
///
/// [`RenderError::InvalidValue`] for a known key with a bad literal.
#[cfg(test)]
pub fn project_agent(fm: &AgentFrontmatter, vendor: &dyn Vendor) -> Result<AgentProjection, RenderError> {
    project_agent_with(fm, vendor, &RenderContext::default())
}

/// [`project_agent`] for a render context: the projection also carries this
/// client's native keys, and `had_tool_keys` holds for any native key.
///
/// # Errors
///
/// As [`project_agent`], plus [`RenderError::NativeKeyRefused`].
pub fn project_agent_with(
    fm: &AgentFrontmatter,
    vendor: &dyn Vendor,
    ctx: &RenderContext,
) -> Result<AgentProjection, RenderError> {
    let mut native_warnings = Vec::new();
    let (metadata, native) = split_native_lane(
        &fm.metadata,
        vendor,
        ArtifactKind::Agent,
        Some(fm.name.as_str()),
        ctx,
        &mut native_warnings,
    )?;
    let (plain_metadata, lifted, mut warnings, mut had_tool_keys) =
        partition_metadata(&metadata, vendor.agent_fields(), vendor.name())?;
    had_tool_keys |= has_native(&fm.metadata, ctx);
    warnings.append(&mut native_warnings);
    let mut cleaned = fm.clone();
    cleaned.metadata = plain_metadata;
    Ok(AgentProjection {
        lifted,
        native,
        cleaned,
        warnings,
        had_tool_keys,
    })
}

/// Render an agent document in **canonical style** for a vendor whose
/// native format equals the canonical one (Claude): `None` when the agent
/// carries no tool-namespaced metadata (verbatim install), else the
/// cleaned full frontmatter (own keys lifted — a collision on a native in
/// `expected_overrides` replaces the projected common field silently —
/// foreign keys dropped, plain metadata kept) re-serialized over the
/// verbatim body.
///
/// # Errors
///
/// [`RenderError::InvalidValue`] for a known key with a bad literal.
pub fn render_agent_canonical(
    parsed: &ParsedAgent,
    vendor: &dyn Vendor,
    expected_overrides: &[&str],
    ctx: &RenderContext,
) -> Result<Option<RenderedDoc>, RenderError> {
    let projection = project_agent_with(&parsed.frontmatter, vendor, ctx)?;
    if !projection.had_tool_keys {
        return Ok(None);
    }

    let mut warnings = projection.warnings;
    let mut mapping = to_mapping(&projection.cleaned);
    append_lifted(
        &mut mapping,
        projection.lifted,
        vendor.name(),
        expected_overrides,
        &mut warnings,
    );
    projection.native.merge_into(&mut mapping, &mut warnings);

    let mut document = String::new();
    if !mapping.is_empty() {
        document.push_str("---\n");
        document.push_str(&projection.native.serialize(&mapping)?);
        document.push_str("---\n");
    }
    document.push_str(&parsed.body);
    Ok(Some(RenderedDoc { document, warnings }))
}

/// Build an agent frontmatter block (`---\n…---\n`, or empty when nothing
/// is emitted) from explicit native `(key, value)` pairs plus the vendor's
/// lifted keys — the shared mechanics behind the transforming vendors'
/// `agent_index` impls (OpenCode, Copilot). Override-aware: a lifted key
/// whose native name is in `expected_overrides` replaces the projected
/// common pair silently; any other collision warns.
///
/// # Errors
///
/// [`RenderError::NativeKeyRefused`] when the merged mapping with native keys
/// does not serialize.
pub fn agent_frontmatter_block(
    natives: Vec<(&'static str, Value)>,
    lifted: Vec<(&'static str, Value)>,
    native: &NativeLane,
    vendor_name: &str,
    expected_overrides: &[&str],
    warnings: &mut Vec<String>,
) -> Result<String, RenderError> {
    let mut mapping = serde_yaml::Mapping::new();
    for (key, value) in natives {
        mapping.insert(Value::String(key.to_string()), value);
    }
    append_lifted(&mut mapping, lifted, vendor_name, expected_overrides, warnings);
    native.merge_into(&mut mapping, warnings);

    if mapping.is_empty() {
        return Ok(String::new());
    }
    let mut block = String::from("---\n");
    block.push_str(&native.serialize(&mapping)?);
    block.push_str("---\n");
    Ok(block)
}

/// Render a rule index in **canonical style** for a vendor that reads the
/// canonical frontmatter natively (Claude): `None` when the rule carries
/// no tool-namespaced metadata (verbatim install), else the cleaned
/// frontmatter (own keys lifted, foreign keys dropped, plain keys kept)
/// re-serialized over the verbatim body.
///
/// # Errors
///
/// [`RenderError::InvalidValue`] for a known key with a bad literal.
pub fn render_rule_canonical(
    parsed: &ParsedRule,
    vendor: &dyn Vendor,
    ctx: &RenderContext,
) -> Result<Option<RenderedDoc>, RenderError> {
    let projection = project_rule_with(&parsed.frontmatter, vendor, ctx)?;
    if !projection.had_tool_keys {
        return Ok(None);
    }

    let mut warnings = projection.warnings;
    let mut mapping = to_mapping(&projection.cleaned);
    append_lifted(&mut mapping, projection.lifted, vendor.name(), &[], &mut warnings);
    projection.native.merge_into(&mut mapping, &mut warnings);

    let mut document = String::new();
    if !mapping.is_empty() {
        document.push_str("---\n");
        document.push_str(&projection.native.serialize(&mapping)?);
        document.push_str("---\n");
    }
    document.push_str(&parsed.body);
    Ok(Some(RenderedDoc { document, warnings }))
}

/// Render a full `SKILL.md` document for `target`, or `None` when the
/// canonical bytes should be installed verbatim: the document carries no
/// tool-namespaced metadata, or it does not parse as a skill at all (a
/// foreign artifact is copied untouched).
///
/// # Errors
///
/// [`RenderError::InvalidValue`] when a known `<vendor>.<field>` key
/// carries an unconvertible literal — never silently install a broken
/// projection.
pub fn render_skill_doc(
    doc: &str,
    vendor: &dyn Vendor,
    ctx: &RenderContext,
) -> Result<Option<RenderedDoc>, RenderError> {
    let path = std::path::Path::new("SKILL.md");
    // Split once; `parse_doc` would re-run the same frontmatter scan.
    let Ok((fm_yaml, body)) = SkillFrontmatter::split(doc, path) else {
        return Ok(None);
    };
    let Ok(fm) = SkillFrontmatter::from_yaml(&fm_yaml, path) else {
        return Ok(None);
    };
    if !has_tool_namespaced_metadata(&fm) && !has_native(&fm.metadata, ctx) {
        return Ok(None);
    }
    let mut rendered = project_skill_with(&fm, vendor, ctx)?;
    if vendor.name() != "claude" && fm.metadata.contains_key(DISALLOWED_TOOLS_KEY) {
        rendered
            .warnings
            .push(disallowed_tools_text(fm.name.as_str(), vendor.name()));
    }

    let mut document = String::with_capacity(rendered.frontmatter_yaml.len() + body.len() + 8);
    document.push_str("---\n");
    document.push_str(&rendered.frontmatter_yaml);
    document.push_str("---\n");
    document.push_str(&body);
    Ok(Some(RenderedDoc {
        document,
        warnings: rendered.warnings,
    }))
}

/// Render a full `SKILL.md` document in the **universal** Agent-Skills shape:
/// every tool-namespaced metadata key (of any known vendor) is dropped,
/// nothing is lifted, and plain metadata / body survive unchanged. `None`
/// when the canonical bytes install verbatim (no tool-namespaced metadata, or
/// the document does not parse as a skill).
///
/// Vendor-independent **by construction**: no vendor field registry is
/// consulted here, so nothing per-vendor can leak into the ONE
/// `$HOME/.agents/skills/<name>` file every pool member writes.
///
/// **Its one production caller is [`ClientTarget::Agents`]**, the vendor-neutral
/// client that reserves no metadata namespace. Every other vendor — pool member
/// or not — routes `skill_index` through [`render_skill_doc`], because a vendor
/// that reserves a namespace must drop an unknown own-namespace key **by name**
/// and this renderer returns `warnings: Vec::new()` unconditionally, having no
/// vendor to attribute a warning to. That is a diagnostic difference only: with
/// an empty `skill_fields()` registry the two emit byte-identical documents
/// (`append_lifted` is a no-op on an empty lift list, and both keep exactly the
/// keys `split_namespaced` calls plain), and warnings never reach disk.
///
/// So this function is also the pool's **independent byte anchor**: the pool
/// identity tests compare each member's `.document` against it rather than
/// against each other, which is what keeps those assertions non-vacuous.
///
/// Infallible: with no vendor context and no field registry, no metadata
/// value is ever converted, so there is no [`RenderError`] path — the result
/// is a plain [`Option`].
pub fn render_universal_skill_doc(doc: &str, ctx: &RenderContext) -> Option<RenderedDoc> {
    let path = std::path::Path::new("SKILL.md");
    let (fm_yaml, body) = SkillFrontmatter::split(doc, path).ok()?;
    let fm = SkillFrontmatter::from_yaml(&fm_yaml, path).ok()?;
    if !has_tool_namespaced_metadata(&fm) && !has_native(&fm.metadata, ctx) {
        return None;
    }
    // Drop every tool-namespaced key (nothing is lifted), keep plain metadata.
    // `split_namespaced` is the single source of truth for "is this a known
    // tool key" — the same predicate the vendor-aware partition uses — so the
    // output stays byte-identical to what an empty-registry vendor emits.
    let mut plain = fm.clone();
    plain.metadata = without_native(&fm.metadata, ctx)
        .into_iter()
        .filter(|(k, _)| split_namespaced(k).is_none())
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();

    let frontmatter_yaml = serialize_mapping(&to_mapping(&plain));
    let mut document = String::with_capacity(frontmatter_yaml.len() + body.len() + 8);
    document.push_str("---\n");
    document.push_str(&frontmatter_yaml);
    document.push_str("---\n");
    document.push_str(&body);
    Some(RenderedDoc {
        document,
        warnings: Vec::new(),
    })
}

/// Rewrite the frontmatter `name` of a skill document to `binding`, or
/// `None` when nothing needs rewriting: the names already agree, or the
/// document does not parse as a skill at all (a foreign artifact is
/// copied untouched).
///
/// Why: a `--name` rebinding installs under `skills/<binding>/`, and the
/// Agent Skills directory-equality rule (enforced at build time in
/// `skill_package`) requires the frontmatter `name` to equal that
/// directory name — without the rewrite, a rebound skill ships a stale
/// `name` that can collide with the original at the client level.
///
/// Operates on the raw frontmatter mapping so every other key — known,
/// metadata, unknown — survives; only the `name` value changes.
/// Deterministic (identical input yields identical output), so the
/// installer's untracked-clobber preview and the real install agree.
pub fn rebind_skill_name(doc: &str, binding: &str) -> Option<String> {
    rebind_name::<SkillFrontmatter>(doc, binding, |fm| fm.name.as_str())
}

/// [`rebind_skill_name`] for an agent document: rewrite only the
/// frontmatter `name` to `binding`, or `None` when the names already agree
/// or the document does not parse as an agent. Deterministic.
///
/// Why: a renamed plugin member ships as `agents/<binding>.md`, and the
/// client addresses the agent by its frontmatter `name` — a stale one would
/// collide with the unrenamed original. Only export renames agents.
pub fn rebind_agent_name(doc: &str, binding: &str) -> Option<String> {
    rebind_name::<AgentFrontmatter>(doc, binding, |fm| fm.name.as_str())
}

/// The shared rewrite behind [`rebind_skill_name`] and
/// [`rebind_agent_name`]: `T` is the frontmatter the document must parse
/// as, `name` reads its current name.
fn rebind_name<T: serde::de::DeserializeOwned>(doc: &str, binding: &str, name: fn(&T) -> &str) -> Option<String> {
    let (fm_yaml, body) = SkillFrontmatter::split(doc, std::path::Path::new("SKILL.md")).ok()?;
    let fm: T = serde_yaml::from_str(&fm_yaml).ok()?;
    if name(&fm) == binding {
        return None;
    }
    let mut mapping: serde_yaml::Mapping = serde_yaml::from_str(&fm_yaml).ok()?;
    mapping.insert(Value::String("name".to_string()), Value::String(binding.to_string()));

    let mut document = String::with_capacity(doc.len() + 16);
    document.push_str("---\n");
    document.push_str(&serialize_mapping(&mapping));
    document.push_str("---\n");
    document.push_str(&body);
    Some(document)
}

/// Serialize a struct to a YAML mapping (a struct always serializes to a
/// mapping; the fallback keeps the arm total without panicking).
fn to_mapping<T: serde::Serialize>(value: &T) -> serde_yaml::Mapping {
    match serde_yaml::to_value(value) {
        Ok(Value::Mapping(m)) => m,
        Ok(_) | Err(_) => serde_yaml::Mapping::new(),
    }
}

/// Append lifted native keys to `mapping`, warning when a lifted key
/// overrides an existing (legacy top-level) key. The namespaced metadata
/// value always wins. A collision on a native named in
/// `expected_overrides` is **documented precedence** (a vendor key
/// overriding a projected common field, e.g. `claude.model` over `model`)
/// and replaces silently — no warning.
fn append_lifted(
    mapping: &mut serde_yaml::Mapping,
    lifted: Vec<(&'static str, Value)>,
    vendor_name: &str,
    expected_overrides: &[&str],
    warnings: &mut Vec<String>,
) {
    for (native, value) in lifted {
        let native_key = Value::String(native.to_string());
        if mapping.contains_key(&native_key) && !expected_overrides.contains(&native) {
            warnings.push(format!(
                "metadata key '{vendor_name}.{native}' overrides the top-level '{native}' frontmatter key"
            ));
        }
        mapping.insert(native_key, value);
    }
}

/// Serialize a YAML mapping to a deterministic string. `serde_yaml`
/// serialization of scalar/string/sequence values is itself
/// deterministic; this wrapper only exists to keep the unreachable error
/// arm in one place.
fn serialize_mapping(mapping: &serde_yaml::Mapping) -> String {
    serde_yaml::to_string(mapping).unwrap_or_else(|_| {
        // Serializing an in-memory mapping of plain values cannot fail;
        // return an empty document rather than panicking in library code.
        let mut s = String::new();
        let _ = writeln!(s, "{{}}");
        s
    })
}

/// The agentskills-standard cap on a skill's `compatibility` field: 1-500
/// characters if provided.
const MAX_SKILL_COMPATIBILITY_LEN: usize = 500;

/// Clients that write an agent with no way to limit its tools.
const TOOLS_UNLIMITED_CLIENTS: &[&str] = &["codex", "cursor", "goose"];

/// Clients that take the tool names as written, with no run showing the harness limits them.
const TOOLS_UNVERIFIED_CLIENTS: &[&str] = &["copilot", "gemini", "droid", "antigravity"];

/// The warning for an agent with `tools` on a client that cannot limit tools.
pub(crate) fn tools_cannot_limit_warning(agent: &str, client: &str) -> String {
    format!(
        "agent '{}' for {client}: cannot limit tools; installed with every tool",
        agent.escape_debug()
    )
}

/// The warning for an agent with `tools` on a client where no run showed the names are limited.
pub(crate) fn tools_unverified_warning(agent: &str, client: &str) -> String {
    format!(
        "agent '{}' for {client}: tool names are passed as written; {client} may not limit them",
        agent.escape_debug()
    )
}

/// The build-side tool-limit warnings of an agent, one per client in the two lists.
fn tool_limit_warnings(agent: &AgentFrontmatter) -> Vec<String> {
    if agent.tools.is_none() {
        return Vec::new();
    }
    let name = agent.name.as_str();
    let unlimited = TOOLS_UNLIMITED_CLIENTS
        .iter()
        .map(|c| tools_cannot_limit_warning(name, c));
    let unverified = TOOLS_UNVERIFIED_CLIENTS
        .iter()
        .map(|c| tools_unverified_warning(name, c));
    unlimited.chain(unverified).collect()
}

/// The metadata key whose limit only Claude applies to a skill.
const DISALLOWED_TOOLS_KEY: &str = "claude.disallowed-tools";

/// The build-side warnings of an agent's `tools`: the per-client limits, the
/// derived-permission translation, and an empty list.
fn agent_tools_warnings(agent: &AgentFrontmatter) -> Vec<String> {
    let mut warnings = tool_limit_warnings(agent);
    let Some(tools) = agent.tools.as_deref() else {
        return warnings;
    };
    if tools.trim().is_empty() || tools.split(',').all(|p| p.trim().is_empty()) {
        warnings.push(format!(
            "agent '{}': 'tools' is empty; no permission block is derived",
            agent.name.as_str().escape_debug()
        ));
        return warnings;
    }
    for client in [ClientTarget::OpenCode, ClientTarget::Kilo] {
        let generation = match client {
            ClientTarget::OpenCode => super::vendor_opencode::OPENCODE_DEFAULT_FORMAT,
            _ => FormatGeneration::V1,
        };
        for w in super::vendor_opencode::derive_permission(agent.name.as_str(), tools, client, generation).1 {
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
    }
    warnings
}

/// The build-side warning for a skill whose `claude.disallowed-tools` no other client reads.
fn disallowed_tools_warning(skill: &SkillFrontmatter) -> Option<String> {
    skill.metadata.contains_key(DISALLOWED_TOOLS_KEY).then(|| {
        let clients: Vec<&str> = ClientTarget::ALL
            .iter()
            .filter(|c| {
                !matches!(c, ClientTarget::Claude | ClientTarget::Agents)
                    && c.vendor().kind_support(ArtifactKind::Skill) != KindSupport::Declined
            })
            .map(|c| c.as_str())
            .collect();
        disallowed_tools_text(skill.name.as_str(), &clients.join(", "))
    })
}

/// The `claude.disallowed-tools` warning text for `clients`, one name or a list.
pub(crate) fn disallowed_tools_text(skill: &str, clients: &str) -> String {
    format!(
        "skill '{}' for {clients}: 'claude.disallowed-tools' has no equivalent; installed without the limit",
        skill.escape_debug()
    )
}

/// The context a build validates under: native keys live, rendered at each
/// client's own directory. A set of keys the build scan refuses stays inert, so
/// the refusal is the only report.
fn build_context(kind: ArtifactKind, name: &str, metadata: &Metadata) -> RenderContext {
    RenderContext {
        native_active: native::scan(kind, name, metadata).errors.is_empty(),
        ..RenderContext::default()
    }
}

/// `result` with a refused native value read as no projection: the build's
/// native scan owns that refusal (`E3`, `E5`), and an install skips the client.
fn unless_native_refused<T>(result: Result<T, RenderError>) -> Result<Option<T>, RenderError> {
    match result {
        Err(RenderError::NativeKeyRefused { .. }) => Ok(None),
        other => other.map(Some),
    }
}

/// Spec `W5` at build: every native field of a skill that a pool-capable
/// client would drop once it writes the shared `.agents/skills` file.
fn pooled_skill_warnings(fm: &SkillFrontmatter) -> Vec<String> {
    let scan = native::scan(ArtifactKind::Skill, fm.name.as_str(), &fm.metadata);
    if !scan.errors.is_empty() {
        return Vec::new();
    }
    scan.fields
        .iter()
        .filter(|field| field.client.vendor().pool_capable())
        .map(|field| {
            let client = field.client.as_str();
            format!(
                "skill '{}': native field '{}' dropped wherever {client} writes the shared .agents/skills file; \
                 set options.vendors.{client}.shared_skills = false to apply it",
                fm.name.as_str().escape_debug(),
                field.field.escape_debug()
            )
        })
        .collect()
}

/// Validate the namespaced metadata of a skill against **every** supported
/// target: a publish-time gate. Returns the union of per-target warnings
/// (deduplicated, in target order).
///
/// # Errors
///
/// The first [`RenderError`] from any target — a known key with a bad
/// literal must fail the publish before the artifact reaches a registry.
pub fn validate_namespaced_metadata(fm: &SkillFrontmatter) -> Result<Vec<String>, RenderError> {
    let mut warnings = lint_namespaced_metadata(fm)?;
    warnings.extend(disallowed_tools_warning(fm));
    Ok(warnings)
}

/// [`validate_namespaced_metadata`] without the line naming every client a
/// `claude.disallowed-tools` limit misses: a dev install packs before its
/// client set is known, and the install itself warns per rendered client.
///
/// # Errors
///
/// As [`validate_namespaced_metadata`].
pub fn lint_namespaced_metadata(fm: &SkillFrontmatter) -> Result<Vec<String>, RenderError> {
    let mut warnings = Vec::new();
    let ctx = build_context(ArtifactKind::Skill, fm.name.as_str(), &fm.metadata);
    for target in ClientTarget::ALL {
        let Some(rendered) = unless_native_refused(project_skill_with(fm, target.vendor(), &ctx))? else {
            continue;
        };
        for w in rendered.warnings {
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
    }
    for w in pooled_skill_warnings(fm) {
        if !warnings.contains(&w) {
            warnings.push(w);
        }
    }
    // agentskills cap: `compatibility`, if provided, must be 1-500 characters
    // (https://github.com/agentskills/agentskills/blob/main/docs/specification.mdx).
    // Additive: warn only, never fails the publish (Principle 9).
    if let Some(compatibility) = &fm.compatibility {
        if compatibility.trim().is_empty() {
            warnings.push(
                "skill 'compatibility' is empty; omit the field or describe environment requirements".to_string(),
            );
        } else {
            let len = compatibility.chars().count();
            if len > MAX_SKILL_COMPATIBILITY_LEN {
                warnings.push(format!(
                    "skill 'compatibility' is {len} characters, exceeding the agentskills {MAX_SKILL_COMPATIBILITY_LEN}-character cap"
                ));
            }
        }
    } else if fm.compatibility_key_is_null {
        // A bare `compatibility:` or `compatibility: ~` parses as YAML
        // null, indistinguishable from an absent key at the `Option<String>`
        // level — the null form still needs the same warning, since the
        // spec requires the field to be "1-500 characters if provided"
        // (https://github.com/agentskills/agentskills/blob/main/docs/specification.mdx)
        // and an authored-but-empty value does not meet that bar. This is
        // NOT because the upstream reference validator rejects it: its
        // `_validate_compatibility` only checks `isinstance(str)` and
        // `len > 500`, and strictyaml parses both a bare `compatibility:`
        // and `compatibility: ~` to strings (`''` and `'~'` respectively),
        // so the reference validator accepts both.
        warnings
            .push("skill 'compatibility' is empty; omit the field or describe environment requirements".to_string());
    }
    // Migration nudge: a known tool-specific field authored as a top-level
    // frontmatter key (it landed in `extra`) should move into namespaced
    // metadata.
    for key in fm.extra.keys() {
        let claude_fields = ClientTarget::Claude.vendor().skill_fields();
        // Match either spelling (registry key or native key), but always
        // advise the canonical registry key — `field` and `native` diverge
        // for `when-to-use`, and only `claude.<field>` is recognized.
        if let Some(f) = claude_fields
            .iter()
            .find(|f| f.native == key.as_str() || f.field == key.as_str())
        {
            warnings.push(format!(
                "top-level frontmatter key '{key}' is not an agentskills field; author it as metadata 'claude.{}' instead",
                f.field
            ));
        }
    }
    Ok(warnings)
}

/// Validate an agent's tool-namespaced `metadata` keys against every
/// supported target: a publish-time gate. Returns the union of per-target
/// typo-guard warnings plus a migration nudge for vendor-namespaced keys
/// authored top-level (in `extra` — the modeled common fields `model` /
/// `tools` are legitimate top-level keys and never nudged).
///
/// # Errors
///
/// The first [`RenderError`] from any target — a known key with a bad
/// literal must fail the publish before the artifact reaches a registry.
pub fn validate_agent_metadata(fm: &AgentFrontmatter) -> Result<Vec<String>, RenderError> {
    let mut warnings = Vec::new();
    let ctx = build_context(ArtifactKind::Agent, fm.name.as_str(), &fm.metadata);
    for target in ClientTarget::ALL {
        let Some(projection) = unless_native_refused(project_agent_with(fm, target.vendor(), &ctx))? else {
            continue;
        };
        let mut replaced = Vec::new();
        projection
            .native
            .merge_into(&mut serde_yaml::Mapping::new(), &mut replaced);
        for w in projection.warnings.into_iter().chain(replaced) {
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
    }
    warnings.extend(agent_tools_warnings(fm));
    // Migration nudge: a tool-namespaced key authored top-level in the
    // agent frontmatter is never projected — it belongs inside `metadata`.
    for key in fm.extra.keys() {
        if split_namespaced(key).is_some() {
            // Escaped: `split_namespaced` constrains only the namespace half,
            // so the field half is arbitrary frontmatter text. Unlike the skill
            // nudge above, whose key must equal a registry field name.
            warnings.push(format!(
                "top-level agent frontmatter key '{}' is not projected; author it inside 'metadata' instead",
                key.escape_debug()
            ));
        }
    }
    Ok(warnings)
}

/// Validate a rule's tool-namespaced `metadata` keys against every
/// supported target: a publish-time gate. Returns typo-guard warnings
/// plus a migration nudge for vendor keys authored top-level.
///
/// # Errors
///
/// [`RenderError::InvalidValue`] for a known key with a bad literal
/// (today only `copilot.exclude-agent`).
pub fn validate_rule_metadata(fm: &RuleFrontmatter, name: &str) -> Result<Vec<String>, RenderError> {
    let mut warnings = Vec::new();
    let ctx = build_context(ArtifactKind::Rule, name, &fm.metadata);
    let named = format!("rule '{}' for ", name.escape_debug());
    for target in ClientTarget::ALL {
        let Some(projection) = unless_native_refused(project_rule_with(fm, target.vendor(), &ctx))? else {
            continue;
        };
        let mut replaced = Vec::new();
        projection
            .native
            .merge_into(&mut serde_yaml::Mapping::new(), &mut replaced);
        for w in projection.warnings.into_iter().chain(replaced) {
            // The projection knows no rule name; spec `W4` names it.
            let w = w
                .strip_prefix("rule for ")
                .map_or(w.clone(), |rest| format!("{named}{rest}"));
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
    }
    // Migration nudge: a tool-namespaced key authored top-level in the
    // rule frontmatter is never projected — it belongs inside `metadata`.
    for key in fm.extra.keys() {
        if split_namespaced(key).is_some() {
            // Escaped for the same reason as the agent nudge above.
            warnings.push(format!(
                "top-level rule frontmatter key '{}' is not projected; author it inside 'metadata' instead",
                key.escape_debug()
            ));
        }
    }
    Ok(warnings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::native::RenderContext;
    use std::path::Path;

    #[test]
    fn agent_name_fits_each_vendor_grammar() {
        use NameGrammar::*;
        // (name, LeadingLetterNoDot, NoDot)
        let cases = [
            ("reviewer", true, true),
            ("code-reviewer", true, true),
            ("snake_case", true, true),
            ("a1", true, true),
            ("1password", false, true),
            ("socket.io", false, false),
            ("9.x", false, false),
            ("", false, false),
            ("Upper", false, false),
            ("_lead", false, true),
        ];
        for (name, junie, droid) in cases {
            assert_eq!(agent_name_fits(name, LeadingLetterNoDot), junie, "{name:?} junie");
            assert_eq!(agent_name_fits(name, NoDot), droid, "{name:?} droid");
        }
    }

    fn fm(doc: &str) -> SkillFrontmatter {
        SkillFrontmatter::parse_doc(doc, Path::new("SKILL.md")).expect("parse")
    }

    fn agent_with_tools(tools: &str) -> AgentFrontmatter {
        AgentFrontmatter::parse_doc(
            &format!("---\nname: rev\ndescription: d\ntools: {tools}\n---\nbody\n"),
            Path::new("rev.md"),
        )
        .expect("parse")
        .frontmatter
    }

    #[test]
    fn build_names_each_client_that_cannot_limit_tools() {
        let warnings = validate_agent_metadata(&agent_with_tools("Read, Grep")).expect("valid");
        for client in ["codex", "cursor", "goose"] {
            let want = format!("agent 'rev' for {client}: cannot limit tools; installed with every tool");
            assert!(warnings.contains(&want), "{client}: {warnings:?}");
        }
        for client in ["copilot", "gemini", "droid", "antigravity"] {
            let want =
                format!("agent 'rev' for {client}: tool names are passed as written; {client} may not limit them");
            assert!(warnings.contains(&want), "{client}: {warnings:?}");
        }
        assert_eq!(warnings.len(), 7, "{warnings:?}");
    }

    #[test]
    fn build_warns_an_empty_tools_list_derives_nothing() {
        let warnings = validate_agent_metadata(&agent_with_tools("\" \"")).expect("valid");
        assert!(
            warnings.contains(&"agent 'rev': 'tools' is empty; no permission block is derived".to_string()),
            "{warnings:?}"
        );
    }

    #[test]
    fn build_reports_the_derivation_warnings_per_client() {
        let warnings = validate_agent_metadata(&agent_with_tools("Read, Monitor")).expect("valid");
        for client in ["opencode", "kilo"] {
            let want = format!("agent 'rev': tool 'Monitor' has no {client} permission key; left out");
            assert!(warnings.contains(&want), "{client}: {warnings:?}");
        }
    }

    #[test]
    fn an_agent_without_tools_gets_no_tool_warning() {
        let agent = AgentFrontmatter::parse_doc("---\nname: rev\ndescription: d\n---\nbody\n", Path::new("rev.md"))
            .expect("parse")
            .frontmatter;
        assert!(validate_agent_metadata(&agent).expect("valid").is_empty());
    }

    const DISALLOWED_SKILL: &str =
        "---\nname: s\ndescription: d\nmetadata:\n  claude.disallowed-tools: Bash\n---\nbody\n";

    #[test]
    fn build_lists_the_clients_a_disallowed_tools_limit_does_not_reach() {
        let warnings = validate_namespaced_metadata(&fm(DISALLOWED_SKILL)).expect("valid");
        let line = warnings
            .iter()
            .find(|w| w.contains("'claude.disallowed-tools' has no equivalent"))
            .unwrap_or_else(|| panic!("{warnings:?}"));
        assert!(line.starts_with("skill 's' for "), "{line}");
        assert!(line.contains("codex") && line.contains("cursor"), "{line}");
        assert!(!line.contains("claude,") && !line.contains(" claude:"), "{line}");
    }

    #[test]
    fn lint_omits_the_disallowed_tools_client_list_that_build_keeps() {
        let skill = fm(DISALLOWED_SKILL);
        let has_line = |w: &Vec<String>| {
            w.iter()
                .any(|w| w.contains("'claude.disallowed-tools' has no equivalent"))
        };
        assert!(!has_line(&lint_namespaced_metadata(&skill).expect("valid")));
        assert!(has_line(&validate_namespaced_metadata(&skill).expect("valid")));
    }

    #[test]
    fn install_warns_each_non_claude_client_and_not_claude() {
        let warn_for = |client: ClientTarget| {
            client
                .vendor()
                .skill_index(DISALLOWED_SKILL, &RenderContext::default())
                .expect("render")
                .expect("rendered")
                .warnings
        };
        assert_eq!(
            warn_for(ClientTarget::Cursor),
            vec!["skill 's' for cursor: 'claude.disallowed-tools' has no equivalent; installed without the limit"]
        );
        assert!(warn_for(ClientTarget::Claude).is_empty());
    }

    #[test]
    fn a_pool_sibling_warns_without_writing() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("SKILL.md"), DISALLOWED_SKILL).expect("write");
        let before: Vec<_> = std::fs::read_dir(dir.path()).expect("read").collect();
        crate::install::expected_outputs::warn_pool_sibling(
            ClientTarget::Cursor,
            "s",
            dir.path(),
            &RenderContext::default(),
        );
        assert_eq!(std::fs::read_dir(dir.path()).expect("read").count(), before.len());
    }

    // ── rebind_skill_name ──────────────────────────────────────────

    #[test]
    fn rebind_rewrites_only_the_name_key() {
        let doc =
            "---\nname: foo\ndescription: d\nlicense: MIT\nmetadata:\n  keywords: a,b\nfuture-key: kept\n---\n# body\n";
        let out = rebind_skill_name(doc, "bar").expect("mismatch must rebind");
        assert!(out.contains("name: bar"), "{out}");
        assert!(!out.contains("name: foo"), "{out}");
        assert!(out.contains("license: MIT"), "known key kept: {out}");
        assert!(out.contains("keywords: a,b"), "metadata kept: {out}");
        assert!(out.contains("future-key: kept"), "unknown key kept: {out}");
        assert!(out.ends_with("# body\n"), "body preserved: {out}");
    }

    #[test]
    fn rebind_is_none_when_names_agree() {
        let doc = "---\nname: foo\ndescription: d\n---\n";
        assert!(rebind_skill_name(doc, "foo").is_none());
    }

    #[test]
    fn rebind_is_none_for_a_foreign_document() {
        // No frontmatter / not a skill — copied untouched, never rewritten.
        assert!(rebind_skill_name("# plain markdown\n", "bar").is_none());
        assert!(rebind_skill_name("---\ndescription: no name\n---\n", "bar").is_none());
    }

    #[test]
    fn rebind_is_deterministic() {
        let doc = "---\nname: foo\ndescription: d\nmetadata:\n  keywords: a\n---\nbody\n";
        let a = rebind_skill_name(doc, "bar").unwrap();
        let b = rebind_skill_name(doc, "bar").unwrap();
        assert_eq!(a, b, "rebind must be byte-identical across runs");
    }

    // ── rebind_agent_name (C-019) ──────────────────────────────────

    /// Body with a `name:` line and a `---` fence of its own: only the
    /// frontmatter key may change, never these bytes.
    const AGENT_BODY: &str = "\n# Reviewer\n\nname: foo stays in the body.\n---\ntrailing  \n\n";

    fn agent_doc() -> String {
        format!(
            "---\nname: foo\ndescription: Review diffs.\nmodel: opus\ntools: Read, Grep\nmetadata:\n  keywords: a,b\nfuture-key: kept\n---\n{AGENT_BODY}"
        )
    }

    #[test]
    fn c019_rebind_agent_rewrites_only_the_frontmatter_name() {
        let out = rebind_agent_name(&agent_doc(), "bar").expect("mismatch must rebind");
        let ParsedAgent { frontmatter: fm, body } =
            AgentFrontmatter::parse_doc(&out, Path::new("bar.md")).expect("still an agent");
        assert_eq!(fm.name.as_str(), "bar");
        assert_eq!(fm.description.as_str(), "Review diffs.");
        assert_eq!(fm.model.as_deref(), Some("opus"));
        assert_eq!(fm.tools.as_deref(), Some("Read, Grep"));
        assert_eq!(fm.metadata.get("keywords").map(String::as_str), Some("a,b"));
        assert!(fm.extra.contains_key("future-key"), "unknown key kept: {out}");
        assert_eq!(body, AGENT_BODY, "body bytes untouched");
        assert!(out.ends_with(AGENT_BODY), "{out}");
        assert!(
            out.contains("name: foo stays in the body."),
            "body `name:` line not rewritten: {out}"
        );
    }

    #[test]
    fn c019_rebind_agent_is_none_when_names_agree() {
        assert!(rebind_agent_name(&agent_doc(), "foo").is_none());
    }

    #[test]
    fn c019_rebind_agent_is_none_for_an_unparseable_document() {
        assert!(rebind_agent_name("# plain markdown\n", "bar").is_none());
        assert!(rebind_agent_name("---\ndescription: no name\n---\n", "bar").is_none());
        // A name alone is not an agent: `description` is required.
        assert!(rebind_agent_name("---\nname: foo\n---\nbody\n", "bar").is_none());
        assert!(rebind_agent_name("---\nname: [unterminated\n---\n", "bar").is_none());
    }

    #[test]
    fn c019_rebind_agent_is_deterministic() {
        let a = rebind_agent_name(&agent_doc(), "bar").unwrap();
        let b = rebind_agent_name(&agent_doc(), "bar").unwrap();
        assert_eq!(a, b, "rebind must be byte-identical across runs");
        // Idempotent: the rebound document already carries the binding.
        assert!(rebind_agent_name(&a, "bar").is_none());
    }

    fn rule(doc: &str) -> ParsedRule {
        RuleFrontmatter::parse_doc(doc, Path::new("r.md")).expect("parse")
    }

    const NAMESPACED: &str = r#"---
name: next
description: Suggest the next command.
metadata:
  keywords: workflow,planning
  claude.disable-model-invocation: "true"
  claude.model: opus
  opencode.future-flag: "x"
---
# body
"#;

    #[test]
    fn claude_lifts_native_typed_fields() {
        let r = project_skill(&fm(NAMESPACED), ClientTarget::Claude.vendor()).expect("render");
        // Native bool, not the string "true".
        assert!(r.frontmatter_yaml.contains("disable-model-invocation: true"));
        assert!(!r.frontmatter_yaml.contains("disable-model-invocation: 'true'"));
        assert!(r.frontmatter_yaml.contains("model: opus"));
        // The namespaced keys are gone from metadata; plain metadata stays.
        assert!(!r.frontmatter_yaml.contains("claude."));
        assert!(r.frontmatter_yaml.contains("keywords: workflow,planning"));
        // The foreign opencode key is dropped silently — no warning.
        assert!(!r.frontmatter_yaml.contains("future-flag"));
        assert!(r.warnings.is_empty(), "no warnings expected: {:?}", r.warnings);
    }

    #[test]
    fn opencode_render_is_clean_universal_with_warning_for_own_unknown_key() {
        let r = project_skill(&fm(NAMESPACED), ClientTarget::OpenCode.vendor()).expect("render");
        // No tool key survives; opencode's registry is empty so its own
        // namespaced key warns (typo guard).
        assert!(!r.frontmatter_yaml.contains("claude."));
        assert!(!r.frontmatter_yaml.contains("opencode."));
        assert!(!r.frontmatter_yaml.contains("disable-model-invocation"));
        assert!(r.frontmatter_yaml.contains("keywords: workflow,planning"));
        assert_eq!(r.warnings.len(), 1);
        assert!(r.warnings[0].contains("opencode.future-flag"));
    }

    #[test]
    fn copilot_skill_render_matches_opencode_universal_shape() {
        // OpenCode and Copilot both read only universal fields: identical
        // rendered frontmatter (the unified universal render).
        let oc = project_skill(&fm(NAMESPACED), ClientTarget::OpenCode.vendor()).expect("render");
        let cp = project_skill(&fm(NAMESPACED), ClientTarget::Copilot.vendor()).expect("render");
        assert_eq!(oc.frontmatter_yaml, cp.frontmatter_yaml);
        assert!(cp.warnings.is_empty(), "foreign namespaces drop silently");
    }

    #[test]
    fn bad_bool_literal_is_render_error() {
        let doc = "---\nname: s\ndescription: d\nmetadata:\n  claude.user-invocable: \"yes\"\n---\n";
        let err = project_skill(&fm(doc), ClientTarget::Claude.vendor()).expect_err("bad bool");
        let msg = err.to_string();
        assert!(msg.contains("claude.user-invocable"), "{msg}");
        assert!(msg.contains("'true' or 'false'"), "{msg}");
    }

    #[test]
    fn bad_enum_literals_are_render_errors() {
        for (key, value) in [
            ("claude.effort", "ultra"),
            ("claude.context", "thread"),
            ("claude.shell", "zsh"),
        ] {
            let doc = format!("---\nname: s\ndescription: d\nmetadata:\n  {key}: \"{value}\"\n---\n");
            let err = project_skill(&fm(&doc), ClientTarget::Claude.vendor()).expect_err("bad enum");
            assert!(err.to_string().contains(key), "{err}");
        }
        // The valid literals pass.
        let doc = "---\nname: s\ndescription: d\nmetadata:\n  claude.effort: xhigh\n  claude.context: fork\n  claude.shell: bash\n---\n";
        let r = project_skill(&fm(doc), ClientTarget::Claude.vendor()).expect("valid enums");
        assert!(r.frontmatter_yaml.contains("effort: xhigh"));
        assert!(r.frontmatter_yaml.contains("context: fork"));
        assert!(r.frontmatter_yaml.contains("shell: bash"));
    }

    #[test]
    fn unknown_target_key_warns_and_drops() {
        let doc = "---\nname: s\ndescription: d\nmetadata:\n  claude.modle: opus\n---\n";
        let r = project_skill(&fm(doc), ClientTarget::Claude.vendor()).expect("render");
        assert!(!r.frontmatter_yaml.contains("modle"));
        assert_eq!(r.warnings.len(), 1);
        assert!(r.warnings[0].contains("claude.modle"));
    }

    /// The dropped key is escaped. It is **registry-fetched** skill metadata,
    /// and on the plain install path this warning reaches a terminal verbatim
    /// through `tracing::warn!` (only `--format json` escaped it, via serde).
    ///
    /// Both hostile shapes, because they need different guards: ESC drives the
    /// terminal, and U+202E is **not** `char::is_control`, so an ESC-only test
    /// would pass while the bidi case still shipped.
    ///
    /// Driven through `partition_metadata` rather than a YAML fixture so the
    /// raw code points reach the sink unaltered by the parser.
    #[test]
    fn an_unknown_target_key_is_escaped_in_the_warning() {
        let metadata =
            std::collections::BTreeMap::from([("claude.\u{1b}[2J\u{202e}evil".to_string(), "opus".to_string())]);
        let (_, _, warnings, _) =
            partition_metadata(&metadata, ClientTarget::Claude.vendor().skill_fields(), "claude").expect("partition");
        let w = warnings.first().expect("an unknown own-namespace key must warn");
        assert!(!w.contains('\u{1b}'), "raw ESC must not reach the terminal: {w:?}");
        assert!(!w.contains('\u{202e}'), "raw U+202E must not reach the terminal: {w:?}");
        assert!(
            w.contains(r"claude.\u{1b}[2J\u{202e}evil"),
            "the escaped key must still name what the author has to fix: {w:?}"
        );
    }

    /// The sibling sink of the test above, and the one that matters more: the
    /// *value* of a KNOWN key is unconstrained registry-fetched text, whereas
    /// the key is a closed-set `<vendor>.<field>`. `RenderError::InvalidValue`
    /// reaches a terminal through `SkillErrorKind::MetadataInvalid`, which
    /// carries it as `#[source]`, so `{err:#}` prints it.
    ///
    /// Escaping only the warning and leaving this raw is how the hole reopens.
    #[test]
    fn an_invalid_metadata_value_is_escaped_in_the_error() {
        let metadata =
            std::collections::BTreeMap::from([("claude.effort".to_string(), "\u{1b}[2J\u{202e}evil".to_string())]);
        let err = partition_metadata(&metadata, ClientTarget::Claude.vendor().skill_fields(), "claude")
            .expect_err("an unconvertible literal must be refused");
        let msg = err.to_string();
        assert!(!msg.contains('\u{1b}'), "raw ESC must not reach the terminal: {msg:?}");
        assert!(
            !msg.contains('\u{202e}'),
            "raw U+202E must not reach the terminal: {msg:?}"
        );
        assert!(
            msg.contains(r"\u{1b}[2J\u{202e}evil"),
            "the escaped literal must still name what the author has to fix: {msg:?}"
        );
    }

    #[test]
    fn when_to_use_lifts_to_native_underscore_key() {
        let doc = "---\nname: s\ndescription: d\nmetadata:\n  claude.when-to-use: planning time\n---\n";
        let r = project_skill(&fm(doc), ClientTarget::Claude.vendor()).expect("render");
        assert!(r.frontmatter_yaml.contains("when_to_use: planning time"));
        assert!(!r.frontmatter_yaml.contains("when-to-use"));
    }

    #[test]
    fn render_is_deterministic_and_identity_detection_works() {
        let f = fm(NAMESPACED);
        let a = project_skill(&f, ClientTarget::Claude.vendor()).expect("render");
        let b = project_skill(&f, ClientTarget::Claude.vendor()).expect("render");
        assert_eq!(a, b, "re-render must be byte-identical");
        assert!(has_tool_namespaced_metadata(&f));

        let plain = fm("---\nname: s\ndescription: d\nmetadata:\n  keywords: a,b\n  vendor.x: y\n---\n");
        // `vendor.` is not a known tool namespace ⇒ plain metadata.
        assert!(!has_tool_namespaced_metadata(&plain));
    }

    // ── D1a: universal skill renderer / shared-pool invariant ─────────────

    #[test]
    fn generic_client_reserves_no_metadata_namespace() {
        // Principle 9: an `agents.*` metadata key predates the generic client
        // and must keep installing verbatim. If `agents` ever joined
        // KNOWN_NAMESPACES, such a key would be reclassified as tool-namespaced
        // and silently dropped, changing the rendered bytes of an already-
        // installed skill.
        assert!(
            !KNOWN_NAMESPACES.contains(&"agents"),
            "the generic client must not reserve a metadata namespace"
        );
        assert_eq!(
            KNOWN_NAMESPACES.len(),
            ClientTarget::ALL.len() - 1,
            "every client except the generic one reserves its vendor namespace"
        );
        // End to end: a plain `agents.*` key leaves the doc on the verbatim
        // fast path (no tool-namespaced metadata ⇒ `None` ⇒ install as-is).
        let doc = "---\nname: s\ndescription: d\nmetadata:\n  agents.foo: bar\n---\nbody\n";
        assert!(
            render_universal_skill_doc(doc, &RenderContext::default()).is_none(),
            "an `agents.*` key must stay plain metadata and install verbatim"
        );
        for client in ClientTarget::ALL {
            assert!(
                client
                    .vendor()
                    .skill_index(doc, &RenderContext::default())
                    .expect("no error")
                    .is_none(),
                "{client} must leave a plain `agents.*` key on the verbatim path"
            );
        }
    }

    #[test]
    fn pool_vendors_declare_no_skill_fields() {
        // Every pool vendor resolves every skill to the ONE shared
        // `$HOME/.agents/skills/<name>` pool, so the pooled SKILL.md must stay
        // vendor-independent. Every pool vendor but `agents` routes `skill_index`
        // through the vendor-AWARE `render_skill_doc` (so an unknown
        // own-namespace key is dropped by name rather than silently), which means
        // a `skill_fields()` entry added to a pool vendor really would lift — and
        // that member's bytes would diverge from its siblings', invalidating
        // every recorded `content_hash` for the one shared file. This asserts the
        // registry stays empty, so that divergence cannot be introduced at all.
        use crate::config::scope::ConfigScope;

        // The pool roster, named rather than counted. `checked` below is
        // derived from `skills_root`, so deriving the expectation from
        // `skills_root` too would make this assertion vacuous — a vendor
        // silently LEAVING the pool would shrink both sides and still pass,
        // which is precisely the drift the old `assert_eq!(checked, 4)`
        // existed to catch. The roster is the independent anchor: it changes
        // only when a human decides membership changed, and naming the members
        // makes the failure say who joined or left instead of `5 != 4`.
        const POOL_ROSTER: &[ClientTarget] = &[
            ClientTarget::Codex,
            ClientTarget::Gemini,
            ClientTarget::Zed,
            ClientTarget::Amp,
            ClientTarget::Agents,
            // Antigravity pools at PROJECT scope only — its global skills live
            // under its own `~/.gemini/config/skills`. The invariant below
            // probes the project root, which is what makes it a member here.
            ClientTarget::Antigravity,
            // Goose renders INTO the pool at both scopes — upstream labels its
            // own `.goose/skills` back-compat and names `.agents/skills` the
            // recommended location. Warp is pool-*capable* but renders
            // natively, so it is deliberately NOT here: this roster is "who
            // writes the shared tree", not "who can read it".
            ClientTarget::Goose,
        ];

        let ws = Path::new("/w");
        let pool = Path::new(".agents/skills");
        let mut checked: Vec<&'static str> = Vec::new();
        for target in ClientTarget::ALL {
            let vendor = target.vendor();
            if vendor.skills_root(ws, ConfigScope::Project).ends_with(pool) {
                assert!(
                    vendor.skill_fields().is_empty(),
                    "pool vendor '{}' shares `.agents/skills` — it must declare no skill_fields (the shared SKILL.md is vendor-independent)",
                    vendor.name()
                );
                checked.push(vendor.name());
            }
        }
        let expected: Vec<&'static str> = POOL_ROSTER.iter().map(|c| c.vendor().name()).collect();
        assert_eq!(
            checked, expected,
            "the set of vendors resolving into .agents/skills must equal the declared pool roster — \
             a vendor joining or leaving the pool is a deliberate change, not a silent one"
        );
    }

    #[test]
    fn pool_vendors_render_byte_identical_skill_bytes() {
        // The four shared-pool vendors write to ONE `.agents/skills/<name>`
        // file, so their `skill_index` must emit byte-identical bytes for the
        // same source. Proven on a fixture carrying own- and foreign-namespace
        // vendor keys (which forces the render path off the verbatim fast path).
        let doc = "---\nname: s\ndescription: d\nmetadata:\n  keywords: a,b\n  claude.model: opus\n  codex.reasoning-effort: high\n---\n# body\n";
        let pool = [
            ClientTarget::Codex,
            ClientTarget::Gemini,
            ClientTarget::Zed,
            ClientTarget::Amp,
        ];
        let rendered: Vec<String> = pool
            .iter()
            .map(|c| {
                c.vendor()
                    .skill_index(doc, &RenderContext::default())
                    .expect("render")
                    .expect("namespaced metadata ⇒ rendered")
                    .document
            })
            .collect();
        for w in rendered.windows(2) {
            assert_eq!(w[0], w[1], "pool vendors must emit byte-identical skill bytes");
        }
        // The vendor-less universal renderer agrees with every pool vendor.
        let universal = render_universal_skill_doc(doc, &RenderContext::default())
            .expect("namespaced metadata ⇒ rendered")
            .document;
        assert_eq!(
            rendered[0], universal,
            "pool skill_index must equal the universal render"
        );
        // Every tool-namespaced key is stripped; plain metadata survives.
        assert!(
            !universal.contains("claude.") && !universal.contains("codex."),
            "no tool-namespaced key survives: {universal}"
        );
        assert!(universal.contains("keywords: a,b"), "plain metadata kept: {universal}");
        // THE GOLDEN LITERAL. Every assertion above is relative — each renderer
        // is compared against another renderer, and both sides share
        // `SkillFrontmatter::split`, `from_yaml`, `to_mapping`,
        // `serialize_mapping` and the fence concat. A change to any one of those
        // moves BOTH sides together, so every relative assertion still passes
        // while the pool file's bytes silently change and every member's
        // recorded `content_hash` is invalidated. This literal is the only
        // tripwire for that class. Update it only when the byte change is
        // intended, and treat an "unrelated" edit that trips it as the finding.
        assert_eq!(
            universal, "---\nname: s\ndescription: d\nmetadata:\n  keywords: a,b\n---\n# body\n",
            "the shared-pool document bytes changed"
        );
    }

    #[test]
    fn every_pool_capable_vendor_renders_the_universal_skill_bytes() {
        // The test above covers the vendors that render into the pool by
        // default. `[options.vendors.<name>].shared_skills` lets a user move
        // ANY pool-capable client in there — cursor, copilot, opencode — onto
        // the same one `.agents/skills/<name>` directory, where every member
        // records its own `content_hash` against the same bytes. So the
        // identity has to hold for the whole capability roster, not just the
        // default members, and it is where a future `cursor.*` skill field
        // would break first.
        //
        // Derived from `pool_capable` rather than a literal list, so a vendor
        // added to the roster is covered without editing this.
        //
        // What it actually catches, since the two routes differ: a vendor
        // declaring `skill_fields` cannot reach here at all — `pool_capable`
        // ANDs an empty registry, so that drift is refused upstream. What
        // survives is a vendor whose `skill_index` OVERRIDE does something
        // other than delegate to `render_skill_doc` (prepend a provenance
        // header, rewrite the body — `rule_index` already varies that way).
        // Mutation-proven against exactly that.
        let doc = "---\nname: s\ndescription: d\nmetadata:\n  keywords: a,b\n  claude.model: opus\n  codex.reasoning-effort: high\n---\n# body\n";
        let universal = render_universal_skill_doc(doc, &RenderContext::default())
            .expect("namespaced metadata ⇒ rendered")
            .document;
        //
        // `agents` is on the roster and its assertion is a TAUTOLOGY — its
        // `skill_index` IS `render_universal_skill_doc`, so it compares a
        // function to itself. Named rather than skipped: a reader who spots it
        // and "fixes" the test by dropping the member removes the guard that
        // catches the day `AgentsVendor` stops delegating.
        let mut checked = 0usize;
        for client in ClientTarget::ALL {
            if !client.vendor().pool_capable() {
                continue;
            }
            checked += 1;
            let rendered = client
                .vendor()
                .skill_index(doc, &RenderContext::default())
                .expect("render")
                .expect("namespaced metadata ⇒ rendered")
                .document;
            assert_eq!(
                rendered,
                universal,
                "'{}' is pool-capable, so shared_skills can put its skills in the same \
                 directory as every other member — its render must be byte-identical to \
                 the universal one, or opting it in silently rewrites its siblings' bytes \
                 and invalidates their recorded content_hash",
                client.vendor().name()
            );
        }
        assert!(
            checked >= 8,
            "the capability roster shrank unexpectedly ({checked} clients)"
        );
    }

    #[test]
    fn switching_to_the_vendor_aware_renderer_moved_no_document_bytes() {
        // These five shipped with `skill_index` calling `render_universal_skill_doc`
        // directly, which cannot warn — an own-namespace key vanished with no
        // diagnostic. They now call `render_skill_doc`, and this is the proof
        // that the switch changed diagnostics ONLY: for every document shape,
        // the vendor-aware render must equal what the universal renderer emits,
        // which is byte-for-byte what these vendors wrote before the switch.
        //
        // It matters more here than for any other renderer change: all five
        // write the ONE shared `.agents/skills/<name>/SKILL.md`, and a single
        // byte of drift invalidates every sibling client's recorded
        // `content_hash` for that file. The named list is historical — it is the
        // set that switched, not a set derived from any current predicate — so
        // it is deliberately not derived from `pool_capable` (which does not
        // even reach Antigravity).
        const SWITCHED: &[ClientTarget] = &[
            ClientTarget::Amp,
            ClientTarget::Antigravity,
            ClientTarget::Codex,
            ClientTarget::Gemini,
            ClientTarget::Zed,
        ];
        // Chosen for the boundaries a divergence could hide behind, not for
        // volume. The one that earned its place: entry 1 puts a PLAIN dotted key
        // (`vendor.x` — unknown prefix, so not a tool key) beside a reserved one.
        // A mutation that drifts only on `doc.contains("agents.")` passed the
        // whole install suite before this entry existed, because nothing
        // exercised the line between "dotted but plain" and "dotted and
        // reserved". Entry 2 routes an unknown top-level key through the
        // `extra` bucket, the one part of the frontmatter neither renderer
        // touches but both re-serialize.
        let corpus = [
            // Own-namespace key: the ONLY place the two renderers differ at all
            // (one warns, one does not), so the byte claim rests here.
            "---\nname: s\ndescription: d\nmetadata:\n  codex.made-up: x\n---\n# body\n",
            // Plain dotted keys + a reserved one + an undotted plain key,
            // together. `agents.foo` is the sharp case: `agents` IS a client
            // name, deliberately left unreserved, so it must survive while
            // `codex.made-up` next to it is dropped.
            "---\nname: s\ndescription: d\nmetadata:\n  agents.foo: keep-me\n  vendor.x: keep-me-too\n  codex.made-up: drop-me\n  keywords: a,b\n---\n# body\n",
            // Unknown top-level frontmatter key ⇒ `extra`, re-emitted by both.
            "---\nname: s\ndescription: d\nfuture_field: kept\nmetadata:\n  zed.made-up: x\n---\n# body\n",
            // Several reserved namespaces at once, and key ordering: `zzz`/`aaa`
            // prove the emitted order comes from the map, not from input order.
            "---\nname: s\ndescription: d\nmetadata:\n  zzz: last\n  amp.a: 1\n  antigravity.b: 2\n  gemini.c: 3\n  aaa: first\n---\nbody\n",
            // Unicode in key and value, and a body with no trailing newline.
            "---\nname: s\ndescription: d\nmetadata:\n  gemini.wränkel: „quoted“ ✓\n---\n# ünïcode body",
            // Foreign namespace only — dropped silently by both, no warning.
            "---\nname: s\ndescription: d\nmetadata:\n  claude.model: opus\n---\n# body\n",
            // Verbatim fast path (no tool key) and a non-skill document: both
            // renderers must agree on `None` too, since `None` installs the
            // canonical bytes and `Some` installs generated ones.
            "---\nname: s\ndescription: d\nmetadata:\n  keywords: a,b\n---\n# body\n",
            "# not a skill at all\n",
        ];
        let mut rendered_shapes = 0usize;
        for doc in corpus {
            let expected = render_universal_skill_doc(doc, &RenderContext::default()).map(|d| d.document);
            rendered_shapes += usize::from(expected.is_some());
            for client in SWITCHED {
                let vendor = client.vendor();
                let actual = vendor
                    .skill_index(doc, &RenderContext::default())
                    .map(|o| o.map(|d| d.document))
                    // Not `unwrap`: with an empty `skill_fields()` registry the
                    // only fallible call in `render_skill_doc` is unreachable.
                    // If a registry is ever populated this must be revisited,
                    // not silently unwrapped.
                    .unwrap_or_else(|e| panic!("'{}' must not error on an empty registry: {e}", vendor.name()));
                assert_eq!(
                    actual,
                    expected,
                    "'{}' must emit the universal pool bytes unchanged — this is the \
                     shared `.agents/skills` file, and one byte of drift invalidates every \
                     sibling's content_hash. Document:\n{doc}",
                    vendor.name()
                );
            }
        }
        // A corpus of `None == None` pairs would assert nothing. Only the
        // entries that actually render carry signal, so their count is pinned.
        assert!(
            rendered_shapes >= 6,
            "too few corpus entries reach the render path ({rendered_shapes}) — the rest compare None to None"
        );
    }

    #[test]
    fn universal_render_is_none_for_a_plain_or_foreign_skill() {
        // No tool-namespaced metadata ⇒ verbatim install (None), like the
        // vendor-aware path. A `vendor.x` key is plain (unknown namespace).
        assert!(
            render_universal_skill_doc(
                "---\nname: s\ndescription: d\nmetadata:\n  keywords: a\n  vendor.x: y\n---\nbody\n",
                &RenderContext::default()
            )
            .is_none()
        );
        // Not a skill at all ⇒ copied untouched.
        assert!(render_universal_skill_doc("# plain markdown\n", &RenderContext::default()).is_none());
    }

    #[test]
    fn rendered_skill_doc_reparses() {
        let doc = render_skill_doc(NAMESPACED, ClientTarget::Claude.vendor(), &RenderContext::default())
            .expect("render")
            .expect("namespaced metadata present");
        assert!(doc.document.starts_with("---\n"));
        let again = SkillFrontmatter::parse_doc(&doc.document, Path::new("SKILL.md")).expect("reparse");
        assert_eq!(again.name.as_str(), "next");
        // Plain skill ⇒ identity.
        assert!(
            render_skill_doc(
                "---\nname: s\ndescription: d\n---\nbody\n",
                ClientTarget::Claude.vendor(),
                &RenderContext::default()
            )
            .expect("render")
            .is_none()
        );
    }

    #[test]
    fn top_level_override_warns_but_namespaced_wins() {
        // `model` authored top-level (lands in extra) AND namespaced.
        let doc = "---\nname: s\ndescription: d\nmodel: haiku\nmetadata:\n  claude.model: opus\n---\n";
        let r = project_skill(&fm(doc), ClientTarget::Claude.vendor()).expect("render");
        assert!(r.frontmatter_yaml.contains("model: opus"));
        assert!(!r.frontmatter_yaml.contains("haiku"));
        assert_eq!(r.warnings.len(), 1);
        assert!(r.warnings[0].contains("overrides"));
    }

    #[test]
    fn validate_namespaced_metadata_unions_warnings_and_fails_on_bad_literal() {
        let ok = fm(NAMESPACED);
        let warnings = validate_namespaced_metadata(&ok).expect("valid");
        // opencode.future-flag is unknown for opencode (its registry is
        // empty) ⇒ exactly one warning.
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("opencode.future-flag"));

        let bad = fm("---\nname: s\ndescription: d\nmetadata:\n  claude.effort: warp\n---\n");
        assert!(validate_namespaced_metadata(&bad).is_err());
    }

    #[test]
    fn validate_warns_on_empty_or_oversized_compatibility() {
        let blank = fm("---\nname: s\ndescription: d\ncompatibility: \"   \"\n---\n");
        let warnings = validate_namespaced_metadata(&blank).expect("valid");
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("compatibility") && w.contains("empty")),
            "{warnings:?}"
        );

        // A bare `compatibility:` and `compatibility: ~` both parse as YAML
        // null — `SkillFrontmatter.compatibility` sees `None` either way,
        // same as an absent key, so the warning relies on
        // `compatibility_key_is_null` rather than the `Option`.
        let bare_null = fm("---\nname: s\ndescription: d\ncompatibility:\n---\n");
        let warnings = validate_namespaced_metadata(&bare_null).expect("valid");
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("compatibility") && w.contains("empty")),
            "{warnings:?}"
        );

        let tilde_null = fm("---\nname: s\ndescription: d\ncompatibility: ~\n---\n");
        let warnings = validate_namespaced_metadata(&tilde_null).expect("valid");
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("compatibility") && w.contains("empty")),
            "{warnings:?}"
        );

        let long = format!(
            "---\nname: s\ndescription: d\ncompatibility: \"{}\"\n---\n",
            "x".repeat(501)
        );
        let warnings = validate_namespaced_metadata(&fm(&long)).expect("valid");
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("compatibility") && w.contains("500")),
            "{warnings:?}"
        );

        // Exactly 500 chars is the accepted maximum — no warning.
        let max = format!(
            "---\nname: s\ndescription: d\ncompatibility: \"{}\"\n---\n",
            "x".repeat(500)
        );
        let warnings = validate_namespaced_metadata(&fm(&max)).expect("valid");
        assert!(warnings.iter().all(|w| !w.contains("compatibility")), "{warnings:?}");

        let ok = fm("---\nname: s\ndescription: d\ncompatibility: claude>=2\n---\n");
        let warnings = validate_namespaced_metadata(&ok).expect("valid");
        assert!(warnings.iter().all(|w| !w.contains("compatibility")), "{warnings:?}");

        // Field absent entirely ⇒ no warning either.
        let absent = fm("---\nname: s\ndescription: d\n---\n");
        let warnings = validate_namespaced_metadata(&absent).expect("valid");
        assert!(warnings.iter().all(|w| !w.contains("compatibility")), "{warnings:?}");
    }

    #[test]
    fn validate_lints_legacy_top_level_claude_keys() {
        let legacy = fm("---\nname: s\ndescription: d\nuser-invocable: true\n---\n");
        let warnings = validate_namespaced_metadata(&legacy).expect("valid");
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("claude.user-invocable"), "{:?}", warnings);
    }

    #[test]
    fn migration_nudge_suggests_canonical_registry_key_not_native_spelling() {
        // `when_to_use` is the *native* spelling; the registry key is
        // `when-to-use`. The nudge must advise the key the renderer
        // actually knows, or following it lands in the typo-drop path.
        let legacy = fm("---\nname: s\ndescription: d\nwhen_to_use: planning\n---\n");
        let warnings = validate_namespaced_metadata(&legacy).expect("valid");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("claude.when-to-use"), "{:?}", warnings);
    }

    // ── Agent projection ─────────────────────────────────────────────────

    fn agent(doc: &str) -> ParsedAgent {
        crate::skill::AgentFrontmatter::parse_doc(doc, Path::new("rev.md")).expect("parse")
    }

    #[test]
    fn comma_list_trims_and_drops_empties_in_input_order() {
        let v = comma_list_value(" b , a ,, c,");
        let Value::Sequence(items) = v else { panic!("sequence") };
        let strs: Vec<&str> = items.iter().filter_map(|i| i.as_str()).collect();
        assert_eq!(strs, vec!["b", "a", "c"], "input order kept, empties dropped");
        assert_eq!(comma_list_value(""), Value::Sequence(vec![]));
    }

    #[test]
    fn integer_and_float_conversion_and_errors() {
        assert_eq!(
            convert("k", "12", FieldType::Integer).unwrap(),
            Value::Number(12.into())
        );
        assert!(convert("k", "12.5", FieldType::Integer).is_err());
        assert!(convert("k", "0.25", FieldType::Float).is_ok());
        assert!(convert("k", "NaN", FieldType::Float).is_err(), "non-finite rejected");
        assert!(convert("k", "inf", FieldType::Float).is_err());
        assert!(convert("k", "warm", FieldType::Float).is_err());
    }

    #[test]
    fn project_agent_partitions_and_detects_tool_keys() {
        let p = agent(
            "---\nname: rev\ndescription: d\nmodel: sonnet\nmetadata:\n  keywords: a,b\n  claude.memory: project\n  copilot.tools: \"x\"\n---\nbody\n",
        );
        let claude = project_agent(&p.frontmatter, ClientTarget::Claude.vendor()).expect("project");
        assert!(claude.had_tool_keys);
        assert_eq!(claude.lifted.len(), 1, "only the claude key lifts for claude");
        assert_eq!(claude.lifted[0].0, "memory");
        assert_eq!(
            claude.cleaned.metadata.get("keywords").map(String::as_str),
            Some("a,b"),
            "plain metadata survives the clean"
        );
        assert!(!claude.cleaned.metadata.contains_key("claude.memory"));

        let plain = agent("---\nname: rev\ndescription: d\n---\nbody\n");
        let proj = project_agent(&plain.frontmatter, ClientTarget::Claude.vendor()).expect("project");
        assert!(!proj.had_tool_keys, "no tool keys ⇒ verbatim-capable");
    }

    #[test]
    fn render_agent_canonical_verbatim_and_override_paths() {
        // No tool keys ⇒ None (verbatim).
        let plain = agent("---\nname: rev\ndescription: d\nmodel: sonnet\n---\nbody\n");
        assert!(
            render_agent_canonical(
                &plain,
                ClientTarget::Claude.vendor(),
                &["model", "tools"],
                &RenderContext::default()
            )
            .expect("render")
            .is_none()
        );

        // claude.model overrides the common model — silently (expected).
        let over = agent("---\nname: rev\ndescription: d\nmodel: sonnet\nmetadata:\n  claude.model: opus\n---\nbody\n");
        let out = render_agent_canonical(
            &over,
            ClientTarget::Claude.vendor(),
            &["model", "tools"],
            &RenderContext::default(),
        )
        .expect("render")
        .expect("tool keys present");
        assert!(out.document.contains("model: opus"));
        assert!(!out.document.contains("sonnet"));
        assert!(
            out.warnings.is_empty(),
            "expected override is silent: {:?}",
            out.warnings
        );

        // A collision NOT in expected_overrides still warns (extra key).
        let legacy =
            agent("---\nname: rev\ndescription: d\nmemory: user\nmetadata:\n  claude.memory: project\n---\nbody\n");
        let out = render_agent_canonical(
            &legacy,
            ClientTarget::Claude.vendor(),
            &["model", "tools"],
            &RenderContext::default(),
        )
        .expect("render")
        .expect("rendered");
        assert!(out.document.contains("memory: project"), "namespaced wins");
        assert_eq!(out.warnings.len(), 1);
        assert!(out.warnings[0].contains("overrides"));
    }

    #[test]
    fn agent_frontmatter_block_is_deterministic_and_override_aware() {
        let natives = vec![
            ("description", Value::String("d".to_string())),
            ("model", Value::String("sonnet".to_string())),
        ];
        let lifted = vec![("model", Value::String("anthropic/claude-sonnet-4-5".to_string()))];
        let mut warnings = Vec::new();
        let a = agent_frontmatter_block(
            natives.clone(),
            lifted.clone(),
            &NativeLane::default(),
            "opencode",
            &["model"],
            &mut warnings,
        )
        .unwrap();
        assert!(a.starts_with("---\n") && a.ends_with("---\n"));
        assert!(a.contains("model: anthropic/claude-sonnet-4-5"));
        assert!(!a.contains("sonnet\n"), "common value replaced");
        assert!(warnings.is_empty(), "{warnings:?}");
        let b = agent_frontmatter_block(
            natives,
            lifted,
            &NativeLane::default(),
            "opencode",
            &["model"],
            &mut warnings,
        )
        .unwrap();
        assert_eq!(a, b, "re-render byte-identical");
        // Empty mapping ⇒ no block at all.
        assert_eq!(
            agent_frontmatter_block(vec![], vec![], &NativeLane::default(), "opencode", &[], &mut warnings).unwrap(),
            ""
        );
    }

    #[test]
    fn validate_agent_metadata_unions_and_nudges() {
        // Unknown own-namespace key warns; common top-level fields never nudge.
        let ok = agent(
            "---\nname: rev\ndescription: d\nmodel: sonnet\ntools: Read\nmetadata:\n  opencode.future: \"x\"\n---\nbody\n",
        );
        let warnings = validate_agent_metadata(&ok.frontmatter).expect("valid");
        assert!(warnings[0].contains("opencode.future"), "{warnings:?}");
        // The typo warning plus one tool-limit line per client that cannot limit tools.
        assert_eq!(warnings.len(), 8, "{warnings:?}");

        // Bad literal fails the gate.
        let bad = agent("---\nname: rev\ndescription: d\nmetadata:\n  claude.effort: warp\n---\nbody\n");
        assert!(validate_agent_metadata(&bad.frontmatter).is_err());

        // Vendor key authored top-level: migration nudge.
        let legacy = agent("---\nname: rev\ndescription: d\nclaude.memory: project\n---\nbody\n");
        let warnings = validate_agent_metadata(&legacy.frontmatter).expect("valid");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("author it inside 'metadata'"));
    }

    /// The agent and rule migration nudges gate on `split_namespaced(key)`,
    /// which constrains only the namespace half — `claude.<anything>` passes
    /// and `key` comes straight from `fm.extra`. Unlike the skill nudge, whose
    /// `key` must equal a registry field name exactly, these two are wide open.
    ///
    /// Reachable under a plain `grim install` through `pack_local_artifact`
    /// (`src/skill/local_pack.rs`) on the path-dependency path, so a cloned
    /// repo delivers it — the `state.json` threat model.
    ///
    /// ESC and U+202E together: an upstream layer already escapes ESC here
    /// while leaving the bidi override intact, which is exactly how an
    /// ESC-only test ships the hole.
    #[test]
    fn top_level_namespaced_key_nudges_are_escaped() {
        let hostile = "\"claude.\\e[2J\\u202Eevil\": x\n";
        let clean = |w: &str| !w.contains('\u{1b}') && !w.contains('\u{202e}');

        let a = agent(&format!("---\nname: rev\ndescription: d\n{hostile}---\nbody\n"));
        let aw = validate_agent_metadata(&a.frontmatter).expect("valid");
        assert!(aw.iter().all(|w| clean(w)), "agent nudge leaked raw bytes: {aw:?}");

        let r = rule(&format!("---\nname: r\ndescription: d\n{hostile}---\nbody\n"));
        let rw = validate_rule_metadata(&r.frontmatter, "r").expect("valid");
        assert!(rw.iter().all(|w| clean(w)), "rule nudge leaked raw bytes: {rw:?}");

        // The escaped key must still name what the author has to fix.
        assert!(
            aw.iter()
                .chain(&rw)
                .any(|w| w.contains(r"claude.\u{1b}[2J\u{202e}evil"))
        );
    }

    #[test]
    fn validate_agent_metadata_rejects_bad_wave1_literals() {
        // The publish gate projects against EVERY target, so a bad literal in
        // any wave-1 vendor's typed registry fails the gate — not just Claude:
        // cursor.readonly is a bool, gemini.temperature a float, gemini.max-turns
        // an int.
        for doc in [
            "---\nname: rev\ndescription: d\nmetadata:\n  cursor.readonly: \"maybe\"\n---\nbody\n",
            "---\nname: rev\ndescription: d\nmetadata:\n  gemini.temperature: \"warm\"\n---\nbody\n",
            "---\nname: rev\ndescription: d\nmetadata:\n  gemini.max-turns: \"many\"\n---\nbody\n",
        ] {
            assert!(
                validate_agent_metadata(&agent(doc).frontmatter).is_err(),
                "bad literal must fail the publish gate: {doc}"
            );
        }
    }

    // ── Rule projection ──────────────────────────────────────────────────

    #[test]
    fn plain_rule_is_identity_for_canonical_vendor() {
        let parsed = rule("---\npaths: [\"**/*.rs\"]\nkeywords: rust\n---\n# R\nbody\n");
        let out =
            render_rule_canonical(&parsed, ClientTarget::Claude.vendor(), &RenderContext::default()).expect("render");
        assert!(out.is_none(), "no tool-namespaced metadata ⇒ verbatim");
    }

    #[test]
    fn rule_with_foreign_vendor_key_renders_cleaned_for_claude() {
        let parsed = rule(
            "---\npaths: [\"**/*.rs\"]\nkeywords: rust\nmetadata:\n  copilot.exclude-agent: code-review\n---\n# R\nbody\n",
        );
        let out = render_rule_canonical(&parsed, ClientTarget::Claude.vendor(), &RenderContext::default())
            .expect("render")
            .expect("tool keys present ⇒ rendered");
        // Foreign vendor key dropped; canonical scoping + plain keys kept.
        assert!(!out.document.contains("copilot.exclude-agent"));
        assert!(out.document.contains("**/*.rs"));
        assert!(out.document.contains("keywords: rust"));
        assert!(out.document.ends_with("# R\nbody\n"));
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        // Deterministic re-render.
        let again = render_rule_canonical(&parsed, ClientTarget::Claude.vendor(), &RenderContext::default())
            .expect("render")
            .expect("rendered");
        assert_eq!(out, again);
    }

    #[test]
    fn rule_with_only_foreign_metadata_and_no_other_frontmatter_drops_the_block() {
        let parsed = rule("---\nmetadata:\n  copilot.exclude-agent: code-review\n---\nbody\n");
        let out = render_rule_canonical(&parsed, ClientTarget::Claude.vendor(), &RenderContext::default())
            .expect("render")
            .expect("rendered");
        assert_eq!(out.document, "body\n", "empty frontmatter block is omitted");
    }

    #[test]
    fn unknown_own_namespace_rule_key_warns_for_claude() {
        let parsed = rule("---\nmetadata:\n  claude.unknown-thing: x\n---\nbody\n");
        let out = render_rule_canonical(&parsed, ClientTarget::Claude.vendor(), &RenderContext::default())
            .expect("render")
            .expect("rendered");
        assert_eq!(out.warnings.len(), 1);
        assert!(out.warnings[0].contains("claude.unknown-thing"));
        assert!(!out.document.contains("unknown-thing"));
    }

    #[test]
    fn validate_rule_metadata_checks_all_vendors_and_lints_top_level_keys() {
        // Valid metadata key for copilot ⇒ no error; unknown key warns once.
        let ok = rule("---\nmetadata:\n  copilot.exclude-agent: cloud-agent\n  claude.foo: x\n---\nbody\n");
        let warnings = validate_rule_metadata(&ok.frontmatter, "r").expect("valid");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("claude.foo"));

        // Bad literal fails.
        let bad = rule("---\nmetadata:\n  copilot.exclude-agent: everything\n---\nbody\n");
        assert!(validate_rule_metadata(&bad.frontmatter, "r").is_err());

        // Vendor key authored top-level: migration nudge.
        let legacy = rule("---\ncopilot.exclude-agent: code-review\n---\nbody\n");
        let warnings = validate_rule_metadata(&legacy.frontmatter, "r").expect("valid");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("author it inside 'metadata'"));
    }

    #[test]
    fn the_build_validators_report_dropped_native_fields_in_the_spec_words() {
        // W4: OpenCode and Junie write no rule frontmatter.
        let r = rule("---\nmetadata:\n  native.opencode.color: blue\n---\nbody\n");
        let warnings = validate_rule_metadata(&r.frontmatter, "style").expect("valid");
        assert_eq!(
            warnings,
            vec!["rule 'style' for opencode: native field 'color' dropped, opencode writes no frontmatter for rules"]
        );

        // W5: a pool-capable client drops the field wherever it writes the shared pool.
        let skill =
            fm("---\nname: sk\ndescription: d\nmetadata:\n  native.codex.x: a\n  native.claude.model: b\n---\nbody\n");
        let warnings = validate_namespaced_metadata(&skill).expect("valid");
        assert_eq!(
            warnings,
            vec![
                "skill 'sk': native field 'x' dropped wherever codex writes the shared .agents/skills file; \
                 set options.vendors.codex.shared_skills = false to apply it"
            ]
        );
    }

    // ── scope_notice: the class-2 compensating render ──

    #[test]
    fn scope_notice_states_every_glob_and_ends_with_a_blank_line() {
        assert_eq!(
            scope_notice(&["**/*.rs".to_string()]),
            "> Applies only when working on files matching `**/*.rs`.\n\n"
        );
        assert_eq!(
            scope_notice(&["**/*.rs".to_string(), "**/*.toml".to_string()]),
            "> Applies only when working on files matching `**/*.rs`, `**/*.toml`.\n\n"
        );
    }

    #[test]
    fn scope_notice_is_empty_for_an_unscoped_rule() {
        assert_eq!(scope_notice(&[]), "", "nothing scoped ⇒ nothing to restate");
    }

    #[test]
    fn scope_notice_neutralizes_a_glob_that_would_escape_its_code_span() {
        // A publisher-supplied path cannot close the span and continue as
        // live markdown, nor break the notice onto a second line.
        let out = scope_notice(&["a`b\nc".to_string()]);
        assert_eq!(out, "> Applies only when working on files matching `a b c`.\n\n");
        assert_eq!(out.trim_end().lines().count(), 1, "one line, not two: {out:?}");
    }

    #[test]
    fn scope_notice_is_deterministic() {
        let paths = ["**/*.rs".to_string(), "b/**".to_string()];
        assert_eq!(scope_notice(&paths), scope_notice(&paths));
    }

    // ── native vendor keys ─────────────────────────────────────────
    use crate::config::ConfigScope;
    use crate::install::native::Landing;

    fn active() -> RenderContext {
        RenderContext::new(true, None, Landing::OwnDirectory)
    }

    fn agent_with(metadata: &str) -> ParsedAgent {
        agent(&format!(
            "---\nname: a\ndescription: d\nmodel: base\nmetadata:\n{metadata}---\nbody\n"
        ))
    }

    fn agent_render(client: ClientTarget, parsed: &ParsedAgent, ctx: &RenderContext) -> RenderedDoc {
        client
            .vendor()
            .agent_index(parsed, "pin", ctx)
            .expect("render")
            .expect("rendered")
    }

    #[test]
    fn a_native_value_wins_over_the_common_one() {
        let parsed = agent_with("  native.claude.model: from-native\n");
        let out = agent_render(ClientTarget::Claude, &parsed, &active());
        assert!(out.document.contains("model: from-native"), "{}", out.document);
        assert!(!out.document.contains("model: base"), "{}", out.document);
        assert!(!out.document.contains("native."), "{}", out.document);
    }

    #[test]
    fn an_inactive_context_keeps_the_native_key_as_plain_metadata() {
        let parsed = agent_with("  native.claude.model: from-native\n");
        let out = ClientTarget::Claude
            .vendor()
            .agent_index(&parsed, "pin", &RenderContext::default())
            .expect("render");
        assert!(out.is_none(), "an inactive native key leaves the verbatim file");
    }

    #[test]
    fn a_nested_native_key_writes_a_quoted_key_and_a_plain_no() {
        let parsed = agent_with("  native.opencode.permission.bash: |\n    \"*.env\": ask\n    rm: \"no\"\n");
        let out = agent_render(ClientTarget::OpenCode, &parsed, &active());
        assert!(out.document.contains("permission:\n  bash:\n"), "{}", out.document);
        assert!(out.document.contains("'*.env': ask"), "{}", out.document);
        assert!(out.document.contains("rm: no\n"), "{}", out.document);
    }

    #[test]
    fn a_deeper_native_path_discards_a_scalar_and_warns() {
        let parsed = agent_with("  native.claude.color: blue\n  native.claude.color.shade: dark\n");
        let out = agent_render(ClientTarget::Claude, &parsed, &active());
        assert!(out.document.contains("shade: dark"), "{}", out.document);
        assert!(!out.document.contains("color: blue"), "{}", out.document);
        assert!(out.warnings.iter().any(|w| w.contains("color")), "{:?}", out.warnings);
    }

    #[test]
    fn a_typed_key_and_a_native_key_of_one_client_render_together() {
        let parsed = agent_with("  claude.isolation: worktree\n  keywords: a\n  native.claude.color: blue\n");
        let out = agent_render(ClientTarget::Claude, &parsed, &active());
        assert!(out.document.contains("color: blue"), "{}", out.document);
        assert!(out.document.contains("keywords"), "{}", out.document);
    }

    #[test]
    fn codex_writes_a_native_value_into_the_toml() {
        let parsed = agent_with("  native.codex.model_reasoning_effort: high\n");
        let out = agent_render(ClientTarget::Codex, &parsed, &active());
        assert!(
            out.document.contains("model_reasoning_effort = \"high\""),
            "{}",
            out.document
        );
        out.document.parse::<toml_edit::DocumentMut>().expect("valid toml");
    }

    #[test]
    fn codex_refuses_a_value_toml_cannot_hold() {
        let parsed = agent_with("  native.codex.thing: '~'\n");
        let err = ClientTarget::Codex
            .vendor()
            .agent_index(&parsed, "pin", &active())
            .expect_err("null has no toml form");
        assert!(matches!(err, RenderError::NativeKeyRefused { .. }), "{err:?}");
    }

    #[test]
    fn a_copilot_rule_keeps_a_non_string_native_value() {
        let parsed = rule("---\nmetadata:\n  native.copilot.priority: '3'\n---\n# Rule\n");
        let out = ClientTarget::Copilot
            .vendor()
            .rule_index(&parsed, ConfigScope::Project, "pin", &active())
            .expect("render")
            .expect("rendered");
        assert!(out.document.contains("priority: 3\n"), "{}", out.document);
    }

    #[test]
    fn opencode_and_junie_rules_drop_a_native_key_with_a_warning() {
        let parsed = rule("---\nmetadata:\n  native.opencode.custom: x\n  native.junie.custom: y\n---\n# Rule\n");
        for client in [ClientTarget::OpenCode, ClientTarget::Junie] {
            let out = client
                .vendor()
                .rule_index(&parsed, ConfigScope::Project, "pin", &active())
                .expect("render");
            let document = out.as_ref().map(|d| d.document.as_str()).unwrap_or("");
            assert!(!document.contains("custom"), "{client:?}: {document}");
            let warnings = out.map(|d| d.warnings).unwrap_or_default();
            assert!(
                warnings.iter().any(|w| w.contains("writes no frontmatter for rules")),
                "{client:?}: {warnings:?}"
            );
        }
    }

    const POOL_SKILL: &str = "---\nname: s\ndescription: d\nmetadata:\n  keywords: a\n  native.claude.effort: high\n  native.cursor.color: blue\n---\n# body\n";

    #[test]
    fn every_pool_capable_vendor_drops_native_keys_in_the_shared_pool() {
        let pool = RenderContext::new(true, None, Landing::SharedPool);
        let universal = render_universal_skill_doc(POOL_SKILL, &pool)
            .expect("rendered")
            .document;
        assert!(!universal.contains("effort"), "{universal}");
        for client in ClientTarget::ALL {
            if !client.vendor().pool_capable() {
                continue;
            }
            let rendered = client
                .vendor()
                .skill_index(POOL_SKILL, &pool)
                .expect("render")
                .expect("rendered")
                .document;
            assert_eq!(rendered, universal, "{client:?}");
        }
    }

    #[test]
    fn a_pool_reader_warns_with_the_shared_skills_hint() {
        let pool = RenderContext::new(true, None, Landing::SharedPool);
        let out = ClientTarget::Cursor
            .vendor()
            .skill_index(POOL_SKILL, &pool)
            .expect("render")
            .expect("rendered");
        assert!(
            out.warnings
                .iter()
                .any(|w| w.contains("options.vendors.cursor.shared_skills = false")),
            "{:?}",
            out.warnings
        );
    }

    #[test]
    fn an_own_directory_skill_lifts_its_native_key() {
        let out = ClientTarget::Claude
            .vendor()
            .skill_index(POOL_SKILL, &active())
            .expect("render")
            .expect("rendered");
        assert!(out.document.contains("effort: high"), "{}", out.document);
    }
}
