// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Native vendor keys: the `native.<client>.<path>` metadata lane and the
//! render context every renderer receives.
//!
//! The names, types and signatures here are frozen. The grammar, the second
//! parse, the merge and the scan are implemented; the renderers (RN) and the
//! build report (BT) consume them.
//! Design record: `.agents/specs/design_native_vendor_keys.md` C1 to C6, C10,
//! C14; decisions D1 to D6 and D17 in `.agents/adr/adr_native_vendor_keys.md`.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_yaml::{Mapping, Value};

use crate::oci::ArtifactKind;

use super::client_target::ClientTarget;

/// Where a skill's `SKILL.md` lands for one client at one scope (spec C14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Landing {
    /// The client's own skills directory.
    #[default]
    OwnDirectory,
    /// The shared `.agents/skills` pool, whose bytes every writer shares.
    SharedPool,
}

/// A config format generation a client may declare through
/// `options.vendors.<client>.format`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatGeneration {
    /// The first generation, `v1`.
    V1,
    /// The second generation, `v2`.
    V2,
}

impl FormatGeneration {
    /// The generation `value` names, `None` for anything outside `v1`/`v2`.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "v1" => Some(Self::V1),
            "v2" => Some(Self::V2),
            _ => None,
        }
    }
}

/// The resolved `options.vendors.<client>` values a renderer reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RenderVendorOptions {
    /// `derive_permission`: `None` is unset, which derives; `Some(false)` opts out.
    pub derive_permission: Option<bool>,
    /// `format`: `None` is unset, which means the newest generation the
    /// renderer knows; `Some` is an explicit choice.
    pub format: Option<FormatGeneration>,
}

/// What a renderer needs beyond the artifact bytes (ADR D17, spec C14).
///
/// Built once per `(artifact, client)` at every render site and passed to
/// every [`Vendor::skill_index`](super::vendor::Vendor::skill_index),
/// `agent_index` and `rule_index`. The same bytes under two manifests that
/// differ only in the `native-keys` token render differently, so the token
/// reaches the renderer through [`Self::native_active`] and nowhere else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RenderContext {
    /// Whether `native.<client>.*` metadata is a native key for this render.
    pub native_active: bool,
    /// The client's resolved vendor options.
    pub options: RenderVendorOptions,
    /// The resolved landing of this artifact for this client and scope.
    pub landing: Landing,
}

impl RenderContext {
    /// The context for `native_active`, the client's `options` table entry (if
    /// any) and the resolved `landing`.
    pub fn new(
        native_active: bool,
        options: Option<&crate::config::declaration::VendorOptions>,
        landing: Landing,
    ) -> Self {
        Self {
            native_active,
            options: RenderVendorOptions {
                derive_permission: options.and_then(crate::config::declaration::VendorOptions::derive_permission),
                format: options
                    .and_then(|o| o.format.as_deref())
                    .and_then(FormatGeneration::parse),
            },
            landing,
        }
    }

    /// The context of a preview for `client` under the scope's `vendors`
    /// table: the client's own options, the default landing.
    pub fn preview(
        native_active: bool,
        vendors: &BTreeMap<String, crate::config::declaration::VendorOptions>,
        client: ClientTarget,
    ) -> Self {
        let options = vendors
            .iter()
            .find(|(name, _)| name.parse::<ClientTarget>().ok() == Some(client))
            .map(|(_, options)| options);
        Self::new(native_active, options, Landing::OwnDirectory)
    }
}

/// The harness field path of a native key: the segments after
/// `native.<client>.`, never containing a `.` (spec C1, ADR D23).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NativePath(pub Vec<String>);

impl NativePath {
    /// The path segments, in order.
    pub fn segments(&self) -> &[String] {
        &self.0
    }

    /// The path spelled with dots, `permission.question`.
    pub fn dotted(&self) -> String {
        self.0.join(".")
    }
}

/// One `native.<client>.<path>` metadata key, grammar-checked but not yet
/// value-parsed (spec C1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeKey {
    /// The client the key names.
    pub client: ClientTarget,
    /// The field path inside that client's file.
    pub path: NativePath,
    /// The raw metadata key, `native.opencode.permission.question`.
    pub source_key: String,
    /// The raw metadata value, still a string.
    pub raw: String,
}

/// Why a native key is refused or dropped. Each variant carries one build
/// error of spec C11 (`E1` to `E8`); every one exits 65 at build.
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum NativeError {
    /// `E1`: `native.<client>` names no field.
    #[error(
        "metadata key 'native.{}' names no field; 'native.{}' alone is not supported, write 'native.{}.<field>'",
        .client.escape_debug(), .client.escape_debug(), .client.escape_debug()
    )]
    NoField {
        /// The client segment.
        client: String,
    },
    /// `E2`: an empty path segment.
    #[error("metadata key '{}' has an empty path segment", .key.escape_debug())]
    EmptySegment {
        /// The raw metadata key.
        key: String,
    },
    /// `E8`: a `,` in a path segment: the consent entry joins fields with it, so
    /// `a,b` would read as the two fields `a` and `b`.
    #[error(
        "metadata key '{}' has a ',' in a path segment, which native keys do not support",
        .key.escape_debug()
    )]
    SeparatorInSegment {
        /// The raw metadata key.
        key: String,
    },
    /// `E3`: the value is not one YAML document, or has a duplicate key.
    #[error(
        "metadata key '{}' is not valid YAML: {message}; write the value in a '|' block exactly as the harness file holds it",
        .key.escape_debug()
    )]
    InvalidYaml {
        /// The raw metadata key.
        key: String,
        /// The parser's message, with line and column.
        message: String,
    },
    /// `E4`: a YAML tag or a `<<` merge key at any depth.
    #[error(
        "metadata key '{}' uses a YAML tag or a '<<' merge key at '{}', which native values do not support",
        .key.escape_debug(), .at.escape_debug()
    )]
    TagOrMergeKey {
        /// The raw metadata key.
        key: String,
        /// Where in the value the tag or merge key sits.
        at: String,
    },
    /// `E5`: a value TOML cannot hold (Codex agents).
    #[error("metadata key '{}' has a value TOML cannot hold ({reason})", .key.escape_debug())]
    NotTomlRepresentable {
        /// The raw metadata key.
        key: String,
        /// `null`, `empty-key table` or `integer above i64::MAX`.
        reason: String,
    },
    /// `E6`: the key sets `name`, `metadata` or grim's provenance comment.
    #[error(
        "metadata key '{}' sets '{}', which a native key cannot set; name, metadata and the provenance comment are reserved",
        .key.escape_debug(), .field.escape_debug()
    )]
    ReservedField {
        /// The raw metadata key.
        key: String,
        /// The reserved field.
        field: String,
    },
    /// `E7`: a mapping key that is not a string, at any depth.
    #[error("metadata key '{}' has a mapping key that is not a string at '{}'", .key.escape_debug(), .at.escape_debug())]
    NonStringKey {
        /// The raw metadata key.
        key: String,
        /// Where in the value the key sits.
        at: String,
    },
}

/// Which side of the pipeline reads the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativePhase {
    /// `grim build`, `release` and `publish`: grammar errors `E1`, `E2` and `E8`
    /// refuse, and an unknown client warns `W6`.
    Build,
    /// A render: keys are native only when the context is native-active, and
    /// a malformed key is plain metadata (a published artifact keeps
    /// installing).
    Install(RenderContext),
}

/// The keys of one metadata map that match the C1 grammar, plus build warnings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedNativeKeys {
    /// Native keys, sorted by `(path length, source key bytes)` (spec C3).
    pub keys: Vec<NativeKey>,
    /// `W6` lines (build only).
    pub warnings: Vec<String>,
}

/// The harm class of one native field (ADR D5, spec C5). The set is open: a
/// consumer of the JSON report must accept a value it does not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum NativeClass {
    /// The field cannot make the client run commands.
    Harmless,
    /// The field, or this value of it, makes the client run commands.
    CommandRunning,
    /// grim has not classified the field; gated like `CommandRunning`.
    Unknown,
}

impl NativeClass {
    /// The report spelling, `harmless`, `command-running` or `unknown`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Harmless => "harmless",
            Self::CommandRunning => "command-running",
            Self::Unknown => "unknown",
        }
    }
}

/// One native field of an artifact, as the build report lists it (spec C10).
///
/// JSON: `{"client": str, "kind": "skill"|"rule"|"agent", "key": str,
/// "field": str, "class": str}`. These names are frozen (ADR D23).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NativeField {
    /// The client the field is for.
    #[serde(serialize_with = "serialize_client")]
    pub client: ClientTarget,
    /// The artifact kind carrying the field.
    pub kind: ArtifactKind,
    /// The raw metadata key, `native.claude.hooks`.
    pub key: String,
    /// The harness field path, `hooks` or `permission.question`.
    pub field: String,
    /// The class under the building grim's tables.
    pub class: NativeClass,
}

fn serialize_client<S: serde::Serializer>(client: &ClientTarget, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(client.as_str())
}

/// What a build scan finds in one artifact's metadata (spec C10).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NativeScan {
    /// Every native field, sorted by `key`.
    pub fields: Vec<NativeField>,
    /// Build warnings (`W1`, `W2`, `W6`, `W13`, `W18` and the dropped-field ones).
    pub warnings: Vec<String>,
    /// Build errors (`E1` to `E8`); any one makes the build exit 65.
    pub errors: Vec<NativeError>,
}

/// How one metadata key reads under the C1 grammar.
enum KeyShape {
    /// Not under `native.`.
    Plain,
    /// `native.<x>` where `<x>` names no client grim knows.
    UnknownClient,
    /// `native.<client>` with no field.
    NoField(String),
    /// A known client and a path with an empty segment.
    EmptySegment,
    /// A known client and a path segment holding the consent entry's `,`.
    SeparatorInSegment,
    /// A well-formed native key.
    Native(ClientTarget, NativePath),
}

/// The client `name` addresses. `agents` is excluded: it is the vendor-neutral
/// client and reserves no metadata prefix (see `render::KNOWN_NAMESPACES`).
fn known_client(name: &str) -> Option<ClientTarget> {
    ClientTarget::ALL
        .iter()
        .copied()
        .find(|c| *c != ClientTarget::Agents && c.as_str() == name)
}

fn classify_key(key: &str) -> KeyShape {
    let Some(rest) = key.strip_prefix("native.") else {
        return KeyShape::Plain;
    };
    let (client, path) = match rest.split_once('.') {
        Some((client, path)) => (client, Some(path)),
        None => (rest, None),
    };
    let Some(target) = known_client(client) else {
        return KeyShape::UnknownClient;
    };
    let Some(path) = path else {
        return KeyShape::NoField(client.to_string());
    };
    let segments: Vec<String> = path.split('.').map(String::from).collect();
    if segments.iter().any(String::is_empty) {
        return KeyShape::EmptySegment;
    }
    if segments.iter().any(|s| s.contains(',')) {
        return KeyShape::SeparatorInSegment;
    }
    KeyShape::Native(target, NativePath(segments))
}

/// The reserved field a path sets (`name` or `metadata`), if any (spec C1, `E6`).
///
/// grim's provenance comment is a body or `#` comment, never a key, so it
/// leaves nothing to reserve here.
pub fn reserved_field(path: &NativePath) -> Option<&'static str> {
    match path.segments().first().map(String::as_str) {
        Some("name") => Some("name"),
        Some("metadata") => Some("metadata"),
        _ => None,
    }
}

fn unknown_client_warning(key: &str) -> String {
    format!(
        "metadata key '{}' names no client grim knows; kept as plain metadata",
        key.escape_debug()
    )
}

/// Detect native keys in `metadata` by the C1 grammar. Under
/// [`NativePhase::Install`] with an inactive context the result is empty.
///
/// # Errors
///
/// [`NativeError::NoField`] (`E1`) and [`NativeError::EmptySegment`] (`E2`),
/// under [`NativePhase::Build`] only.
pub fn parse_native_keys(
    metadata: &BTreeMap<String, String>,
    phase: NativePhase,
) -> Result<ParsedNativeKeys, NativeError> {
    let build = matches!(phase, NativePhase::Build);
    if let NativePhase::Install(ctx) = phase
        && !ctx.native_active
    {
        return Ok(ParsedNativeKeys::default());
    }
    let mut parsed = ParsedNativeKeys::default();
    for (source_key, raw) in metadata {
        match classify_key(source_key) {
            KeyShape::Plain => {}
            KeyShape::UnknownClient => {
                if build {
                    parsed.warnings.push(unknown_client_warning(source_key));
                }
            }
            KeyShape::NoField(client) => {
                if build {
                    return Err(NativeError::NoField { client });
                }
            }
            KeyShape::EmptySegment => {
                if build {
                    return Err(NativeError::EmptySegment {
                        key: source_key.clone(),
                    });
                }
            }
            KeyShape::SeparatorInSegment => {
                if build {
                    return Err(NativeError::SeparatorInSegment {
                        key: source_key.clone(),
                    });
                }
            }
            KeyShape::Native(client, path) => {
                // A published artifact never sets `name` or `metadata` through
                // the lane: the render drops the key, build refuses it (E6).
                if !build && reserved_field(&path).is_some() {
                    continue;
                }
                parsed.keys.push(NativeKey {
                    client,
                    path,
                    source_key: source_key.clone(),
                    raw: raw.clone(),
                });
            }
        }
    }
    parsed
        .keys
        .sort_by(|a, b| (a.path.0.len(), &a.source_key).cmp(&(b.path.0.len(), &b.source_key)));
    Ok(parsed)
}

/// Whether `metadata` holds at least one well-formed native key (spec C14,
/// the path-source rule).
fn has_native_key(metadata: &BTreeMap<String, String>) -> bool {
    metadata.keys().any(|k| matches!(classify_key(k), KeyShape::Native(..)))
}

/// Whether a render treats `native.<client>.*` metadata as native (spec C14).
///
/// `annotations` is `Some` for a registry source, which is active only when
/// its manifest lists `native-keys`; `None` is a path source or a dev
/// install, active when any metadata key matches the C1 grammar.
pub fn native_active_for(annotations: Option<&BTreeMap<String, String>>, metadata: &BTreeMap<String, String>) -> bool {
    match annotations {
        Some(a) => crate::oci::features::feature_listed(a, crate::oci::features::NATIVE_KEYS_FEATURE),
        None => has_native_key(metadata),
    }
}

/// [`native_active_for`] for a staged canonical tree: a path source reads the
/// metadata of the staged frontmatter, best effort (a file that does not
/// parse is plain, since the install proper reports it).
pub fn native_active_for_staged(
    kind: ArtifactKind,
    canonical: &std::path::Path,
    annotations: Option<&BTreeMap<String, String>>,
) -> bool {
    if annotations.is_some() {
        return native_active_for(annotations, &BTreeMap::new());
    }
    let metadata = match kind {
        ArtifactKind::Skill => staged_doc(&canonical.join("SKILL.md")).and_then(|doc| {
            crate::skill::skill_frontmatter::SkillFrontmatter::parse_doc(&doc, canonical)
                .ok()
                .map(|fm| fm.metadata)
        }),
        ArtifactKind::Rule => staged_doc(canonical).and_then(|doc| {
            crate::skill::rule_frontmatter::RuleFrontmatter::parse_doc(&doc, canonical)
                .ok()
                .map(|p| p.frontmatter.metadata)
        }),
        ArtifactKind::Agent => staged_doc(canonical).and_then(|doc| {
            crate::skill::agent_frontmatter::AgentFrontmatter::parse_doc(&doc, canonical)
                .ok()
                .map(|p| p.frontmatter.metadata)
        }),
        _ => None,
    };
    metadata.is_some_and(|m| has_native_key(&m))
}

fn staged_doc(path: &std::path::Path) -> Option<String> {
    crate::store::read_regular_to_string(path).ok()
}

/// Walk a parsed value for the tags, merge keys and non-string keys C2 refuses.
fn walk(key: &str, value: &Value, at: &mut String) -> Result<(), NativeError> {
    match value {
        Value::Tagged(_) => Err(NativeError::TagOrMergeKey {
            key: key.to_string(),
            at: at.clone(),
        }),
        Value::Sequence(items) => {
            for (i, item) in items.iter().enumerate() {
                let len = at.len();
                at.push_str(&format!("[{i}]"));
                walk(key, item, at)?;
                at.truncate(len);
            }
            Ok(())
        }
        Value::Mapping(map) => {
            for (k, v) in map {
                let name = match k {
                    Value::String(s) => s,
                    Value::Tagged(_) => {
                        return Err(NativeError::TagOrMergeKey {
                            key: key.to_string(),
                            at: at.clone(),
                        });
                    }
                    _ => {
                        return Err(NativeError::NonStringKey {
                            key: key.to_string(),
                            at: at.clone(),
                        });
                    }
                };
                let len = at.len();
                at.push('.');
                at.push_str(name);
                if name == "<<" {
                    return Err(NativeError::TagOrMergeKey {
                        key: key.to_string(),
                        at: at.clone(),
                    });
                }
                walk(key, v, at)?;
                at.truncate(len);
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Where a shorthand tag (`!x`, `!!str`) opens in `raw`, as `line N column M`.
///
/// `serde_yaml` resolves the core-schema forms (`!!str 5`) to plain values, so
/// the `Value` walk cannot see them; this small lexer finds a `!` that starts
/// a token, outside quotes, comments, plain scalars and block scalars.
// shortcut: continuation lines of a multi-line plain scalar read as new
// tokens, so one starting with `!` is refused; upgrade if a real value needs it.
fn shorthand_tag_at(raw: &str) -> Option<String> {
    let mut quote: Option<char> = None;
    // `Some(n)`: skip blank lines and lines indented more than `n` (a block scalar body).
    let mut block: Option<usize> = None;
    let mut block_to_end = false;
    for (line_no, line) in raw.lines().enumerate() {
        let indent = line.chars().take_while(|c| *c == ' ').count();
        if block_to_end {
            break;
        }
        if let Some(n) = block {
            if line.trim().is_empty() || indent > n {
                continue;
            }
            block = None;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        let mut token_start = true;
        let mut in_plain = false;
        let mut flow_depth = 0usize;
        // The column of the key a block header belongs to.
        let mut owner = indent;
        if quote.is_none() && (line == "---" || line.starts_with("--- ")) {
            i = 3;
        }
        while i < chars.len() {
            let c = chars[i];
            let next = chars.get(i + 1).copied();
            if let Some(q) = quote {
                if q == '"' && c == '\\' {
                    i += 1;
                } else if c == q {
                    if q == '\'' && next == Some('\'') {
                        i += 1;
                    } else {
                        quote = None;
                    }
                }
                i += 1;
                continue;
            }
            let space_next = next.is_none_or(|n| n == ' ' || n == '\t');
            match c {
                ' ' | '\t' => token_start = true,
                '#' if token_start => break,
                _ if in_plain => {
                    if c == ':' && (space_next || (flow_depth > 0 && next == Some(','))) {
                        in_plain = false;
                        token_start = true;
                    } else if flow_depth > 0 && matches!(c, ',' | ']' | '}') {
                        in_plain = false;
                        token_start = true;
                        if c != ',' {
                            flow_depth = flow_depth.saturating_sub(1);
                        }
                    } else {
                        token_start = false;
                    }
                }
                '!' if token_start => return Some(format!("line {} column {}", line_no + 1, i + 1)),
                '"' | '\'' if token_start => {
                    quote = Some(c);
                    token_start = false;
                }
                '-' | '?' if token_start && space_next => owner = i + 2,
                ':' if space_next => token_start = true,
                '[' | '{' if token_start => {
                    flow_depth += 1;
                    token_start = true;
                }
                ']' | '}' => {
                    flow_depth = flow_depth.saturating_sub(1);
                    token_start = true;
                }
                ',' if flow_depth > 0 => token_start = true,
                '|' | '>' if token_start && flow_depth == 0 => {
                    // Header: the body is every line indented past the owner of
                    // the header, the dash for `- |`, else the key's column.
                    let before = chars[..i].iter().rposition(|c| *c != ' ' && *c != '\t');
                    match before {
                        None if indent == 0 => block_to_end = true,
                        None => block = Some(indent - 1),
                        Some(j) if chars[j] == '-' => block = Some(j),
                        Some(_) => block = Some(owner),
                    }
                    break;
                }
                '&' | '*' if token_start => {
                    while i < chars.len() && chars[i] != ' ' && chars[i] != '\t' {
                        i += 1;
                    }
                    continue;
                }
                _ => {
                    in_plain = true;
                    token_start = false;
                }
            }
            i += 1;
        }
    }
    None
}

/// The C2 second parse of one native value: one YAML document, no tag, no
/// `<<` and no non-string key at any depth, no duplicate key; empty or
/// whitespace-only is null.
///
/// # Errors
///
/// `E3`, `E4` and `E7` ([`NativeError::InvalidYaml`], [`NativeError::TagOrMergeKey`],
/// [`NativeError::NonStringKey`]).
pub fn second_parse(source_key: &str, raw: &str) -> Result<Value, NativeError> {
    if raw.trim().is_empty() {
        return Ok(Value::Null);
    }
    let value: Value = serde_yaml::from_str(raw).map_err(|e| NativeError::InvalidYaml {
        key: source_key.to_string(),
        message: crate::oci::text::escape_controls(&e.to_string()),
    })?;
    walk(source_key, &value, &mut String::from("$"))?;
    if let Some(at) = shorthand_tag_at(raw) {
        return Err(NativeError::TagOrMergeKey {
            key: source_key.to_string(),
            at,
        });
    }
    Ok(value)
}

fn value_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Sequence(_) => "list",
        Value::Mapping(_) => "mapping",
        Value::Tagged(_) => "tagged value",
    }
}

/// Apply the native `entries` of one client onto `doc` by the C3 algorithm:
/// sorted by `(path length, source key bytes)`, a leaf replaces in place, a
/// missing node appends, a non-mapping node on the way is discarded. Returns
/// the `W3` warnings.
pub fn merge_native(doc: &mut Mapping, entries: &[(NativeKey, Value)]) -> Vec<String> {
    let mut sorted: Vec<&(NativeKey, Value)> = entries.iter().collect();
    sorted.sort_by(|a, b| (a.0.path.0.len(), &a.0.source_key).cmp(&(b.0.path.0.len(), &b.0.source_key)));
    let mut warnings = Vec::new();
    for (key, value) in sorted {
        place(doc, 0, key, value, &mut warnings);
    }
    warnings
}

/// Descend one segment of `key`'s path into `node`, discarding a non-mapping
/// node on the way, and set the leaf at the end.
fn place(node: &mut Mapping, depth: usize, key: &NativeKey, value: &Value, warnings: &mut Vec<String>) {
    let segments = key.path.segments();
    let Some(segment) = segments.get(depth) else {
        return;
    };
    if depth + 1 == segments.len() {
        node.insert(Value::String(segment.clone()), value.clone());
        return;
    }
    let slot = node
        .entry(Value::String(segment.clone()))
        .or_insert_with(|| Value::Mapping(Mapping::new()));
    if !slot.is_mapping() {
        warnings.push(format!(
            "metadata key '{}' replaces the {} at '{}'; that value is discarded",
            key.source_key.escape_debug(),
            value_kind(slot),
            segments[..=depth].join(".").escape_debug()
        ));
        *slot = Value::Mapping(Mapping::new());
    }
    if let Some(next) = slot.as_mapping_mut() {
        place(next, depth + 1, key, value, warnings);
    }
}

/// Whether a native field of `kind` reaches `client`'s file when the artifact
/// lands at `landing` (spec C4): OpenCode and Junie rules and a skill in the
/// shared pool drop it.
pub fn lands(client: ClientTarget, kind: ArtifactKind, landing: Landing) -> bool {
    !matches!(
        (client, kind, landing),
        (ClientTarget::OpenCode | ClientTarget::Junie, ArtifactKind::Rule, _)
            | (_, ArtifactKind::Skill, Landing::SharedPool)
    )
}

/// Whether `value` converts to TOML for a Codex agent (spec C4, `E5`).
///
/// # Errors
///
/// [`NativeError::NotTomlRepresentable`] naming the reason.
pub fn toml_representable(source_key: &str, value: &Value) -> Result<(), NativeError> {
    let refuse = |reason: &str| NativeError::NotTomlRepresentable {
        key: source_key.to_string(),
        reason: reason.to_string(),
    };
    match value {
        Value::Null => Err(refuse("null")),
        Value::Number(n) if n.as_u64().is_some() && n.as_i64().is_none() => Err(refuse("integer above i64::MAX")),
        Value::Sequence(items) => items.iter().try_for_each(|v| toml_representable(source_key, v)),
        Value::Mapping(map) => {
            if map.keys().any(|k| k.as_str() == Some("")) {
                return Err(refuse("empty-key table"));
            }
            map.values().try_for_each(|v| toml_representable(source_key, v))
        }
        _ => Ok(()),
    }
}

/// The V1 fields of the typed `opencode.*` keys present in `metadata`, for `W2`.
fn typed_opencode_fields(kind: ArtifactKind, metadata: &BTreeMap<String, String>) -> Vec<&'static str> {
    let fields = registry_fields(ClientTarget::OpenCode, kind);
    let mut found: Vec<&'static str> = fields
        .iter()
        .filter(|f| metadata.contains_key(&format!("opencode.{}", f.field)))
        .map(|f| f.native)
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

fn registry_fields(client: ClientTarget, kind: ArtifactKind) -> &'static [super::vendor::KnownField] {
    let vendor = client.vendor();
    match kind {
        ArtifactKind::Skill => vendor.skill_fields(),
        ArtifactKind::Rule => vendor.rule_fields(),
        ArtifactKind::Agent => vendor.agent_fields(),
        _ => &[],
    }
}

/// Scan one artifact's metadata for the build report: its native fields with
/// their class, the build warnings and the build errors (spec C10).
///
/// The dropped-field warnings (`W4`, `W5`) need the landing and the client's
/// file, so the build wave adds them on top of this result.
pub fn scan(kind: ArtifactKind, _name: &str, metadata: &BTreeMap<String, String>) -> NativeScan {
    let mut out = NativeScan::default();
    for (key, raw) in metadata {
        match classify_key(key) {
            KeyShape::Plain => {}
            KeyShape::UnknownClient => out.warnings.push(unknown_client_warning(key)),
            KeyShape::NoField(client) => out.errors.push(NativeError::NoField { client }),
            KeyShape::EmptySegment => out.errors.push(NativeError::EmptySegment { key: key.clone() }),
            KeyShape::SeparatorInSegment => out.errors.push(NativeError::SeparatorInSegment { key: key.clone() }),
            KeyShape::Native(client, path) => {
                if let Some(field) = reserved_field(&path) {
                    out.errors.push(NativeError::ReservedField {
                        key: key.clone(),
                        field: field.to_string(),
                    });
                    continue;
                }
                let value = match second_parse(key, raw) {
                    Ok(v) => v,
                    Err(e) => {
                        out.errors.push(e);
                        continue;
                    }
                };
                let shown = key.escape_debug();
                if value == Value::Null && !raw.trim().is_empty() {
                    out.warnings.push(format!(
                        "metadata key '{shown}' parses as null; a value starting with '#' needs a '|' block"
                    ));
                }
                let first = path.segments().first().map(String::as_str).unwrap_or_default();
                if first == "description" {
                    out.warnings.push(format!(
                        "metadata key '{shown}' sets 'description'; search and describe read the artifact's own description, so the two now differ"
                    ));
                }
                if let Some(typed) = registry_fields(client, kind).iter().find(|f| f.native == first) {
                    out.warnings.push(format!(
                        "metadata key '{shown}' sets a field grim also types; prefer '{}.{}'",
                        client.as_str(),
                        typed.field
                    ));
                }
                // Only an agent that stays V1 (a V1-only native key beside the V2 one)
                // is read as V2 by OpenCode 2.x and loses its V1 fields.
                if client == ClientTarget::OpenCode
                    && matches!(first, "permissions" | "request" | "system" | "disabled")
                    && metadata.keys().any(|k| {
                        k.strip_prefix("native.opencode.")
                            .and_then(|p| p.split('.').next())
                            .is_some_and(|f| super::vendor_opencode::OPENCODE_V1_ONLY_FIELDS.contains(&f))
                    })
                {
                    let written = typed_opencode_fields(kind, metadata);
                    let list = if written.is_empty() {
                        "the V1 fields grim writes for this agent".to_string()
                    } else {
                        written.join(", ")
                    };
                    out.warnings.push(format!(
                        "metadata key '{shown}' names an OpenCode 2.x field; OpenCode 2.x reads the file as V2 and ignores {list}"
                    ));
                }
                let field = path.dotted();
                let class = super::native_classes::native_class(client, kind, &field, &value);
                out.fields.push(NativeField {
                    client,
                    kind,
                    key: key.clone(),
                    field,
                    class,
                });
            }
        }
    }
    out
}

/// The consent record entry of one package: `<package_key>#native:<fields>`,
/// where `<fields>` is the sorted, comma-joined list of `client.field` for
/// every gated field (spec C6).
pub fn consent_entry(package_key: &str, gated_fields: &[NativeField]) -> String {
    let mut fields: Vec<String> = gated_fields
        .iter()
        .map(|f| format!("{}.{}", f.client.as_str(), f.field))
        .collect();
    fields.sort();
    fields.dedup();
    format!("{package_key}#native:{}", fields.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn format_reaches_the_context_as_a_generation() {
        let pinned = crate::config::declaration::VendorOptions {
            format: Some("v1".to_string()),
            ..Default::default()
        };
        let ctx = RenderContext::new(false, Some(&pinned), Landing::OwnDirectory);
        assert_eq!(ctx.options.format, Some(FormatGeneration::V1));
        let unset = RenderContext::new(false, Some(&Default::default()), Landing::OwnDirectory);
        assert_eq!(unset.options.format, None);
        assert_eq!(FormatGeneration::parse("v3"), None);

        let vendors = BTreeMap::from([("opencode".to_string(), pinned)]);
        assert_eq!(
            RenderContext::preview(false, &vendors, ClientTarget::OpenCode)
                .options
                .format,
            Some(FormatGeneration::V1)
        );
        assert_eq!(
            RenderContext::preview(false, &vendors, ClientTarget::Claude)
                .options
                .format,
            None
        );
    }

    fn active() -> NativePhase {
        NativePhase::Install(RenderContext {
            native_active: true,
            ..RenderContext::default()
        })
    }

    fn key(source: &str, path: &[&str]) -> NativeKey {
        NativeKey {
            client: ClientTarget::OpenCode,
            path: NativePath(path.iter().map(|s| (*s).to_string()).collect()),
            source_key: source.to_string(),
            raw: String::new(),
        }
    }

    // C1 table: one test per row.

    #[test]
    fn c1_permission_is_native_with_a_one_segment_path() {
        let parsed = parse_native_keys(&meta(&[("native.opencode.permission", "allow")]), active()).unwrap();
        assert_eq!(parsed.keys.len(), 1);
        assert_eq!(parsed.keys[0].client, ClientTarget::OpenCode);
        assert_eq!(parsed.keys[0].path.segments(), ["permission"]);
    }

    #[test]
    fn c1_permission_question_is_a_two_segment_path() {
        let parsed = parse_native_keys(&meta(&[("native.opencode.permission.question", "deny")]), active()).unwrap();
        assert_eq!(parsed.keys[0].path.segments(), ["permission", "question"]);
    }

    #[test]
    fn c1_permission_star_keeps_the_star_segment() {
        let parsed = parse_native_keys(&meta(&[("native.opencode.permission.*", "ask")]), active()).unwrap();
        assert_eq!(parsed.keys[0].path.segments(), ["permission", "*"]);
    }

    #[test]
    fn c1_client_alone_is_e1_at_build() {
        let err = parse_native_keys(&meta(&[("native.opencode", "x")]), NativePhase::Build).unwrap_err();
        assert!(matches!(err, NativeError::NoField { .. }), "{err}");
    }

    #[test]
    fn c1_a_comma_in_a_segment_is_e8_at_build_and_plain_at_install() {
        let bad = "native.claude.foo,claude.hooks";
        let err = parse_native_keys(&meta(&[(bad, "x")]), NativePhase::Build).unwrap_err();
        assert!(matches!(err, NativeError::SeparatorInSegment { .. }), "{err}");
        assert!(scan(ArtifactKind::Agent, "a", &meta(&[(bad, "x")])).errors.len() == 1);
        // Install never refuses a published artifact: the key stays plain metadata.
        assert!(
            parse_native_keys(&meta(&[(bad, "x")]), active())
                .unwrap()
                .keys
                .is_empty()
        );
    }

    #[test]
    fn c1_an_empty_segment_is_e2_at_build() {
        for bad in ["native.opencode..x", "native.opencode.x."] {
            let err = parse_native_keys(&meta(&[(bad, "x")]), NativePhase::Build).unwrap_err();
            assert!(matches!(err, NativeError::EmptySegment { .. }), "{bad}: {err}");
        }
    }

    #[test]
    fn c1_a_misspelled_client_is_plain_metadata_with_w6() {
        let parsed = parse_native_keys(&meta(&[("native.opencod.permission", "x")]), NativePhase::Build).unwrap();
        assert!(parsed.keys.is_empty());
        assert_eq!(parsed.warnings.len(), 1, "{:?}", parsed.warnings);
        assert!(parsed.warnings[0].contains("names no client grim knows"));
    }

    #[test]
    fn c1_agents_reserves_no_namespace_and_warns_w6() {
        let parsed = parse_native_keys(&meta(&[("native.agents.x", "x")]), NativePhase::Build).unwrap();
        assert!(parsed.keys.is_empty());
        assert_eq!(parsed.warnings.len(), 1, "{:?}", parsed.warnings);
    }

    #[test]
    fn c1_without_the_token_a_native_key_is_plain_metadata() {
        let inactive = NativePhase::Install(RenderContext::default());
        let parsed = parse_native_keys(&meta(&[("native.opencode.permission", "allow")]), inactive).unwrap();
        assert!(parsed.keys.is_empty());
    }

    #[test]
    fn c1_the_typed_path_is_not_a_native_key() {
        let parsed = parse_native_keys(&meta(&[("opencode.permission", "allow")]), active()).unwrap();
        assert!(parsed.keys.is_empty());
    }

    // C2 rules and the scalar quoting table: one test per row.

    #[test]
    fn c2_every_allowed_value_kind_parses() {
        for raw in ["a: 1", "- a\n- b", "text", "3", "true", "null"] {
            second_parse("native.opencode.x", raw).unwrap_or_else(|e| panic!("{raw}: {e}"));
        }
    }

    #[test]
    fn c2_empty_or_whitespace_is_null() {
        assert_eq!(second_parse("native.opencode.x", "").unwrap(), Value::Null);
        assert_eq!(second_parse("native.opencode.x", " \n\t ").unwrap(), Value::Null);
    }

    #[test]
    fn c2_more_than_one_document_is_e3() {
        let err = second_parse("native.opencode.x", "a: 1\n---\nb: 2\n").unwrap_err();
        assert!(matches!(err, NativeError::InvalidYaml { .. }), "{err}");
    }

    #[test]
    fn c2_a_tag_at_any_depth_is_e4() {
        for raw in ["!x a", "a:\n  b:\n    c: !x 1", "!!str 5"] {
            let err = second_parse("native.opencode.x", raw).unwrap_err();
            assert!(matches!(err, NativeError::TagOrMergeKey { .. }), "{raw}: {err}");
        }
    }

    #[test]
    fn c2_a_merge_key_at_any_depth_is_e4_and_never_applied() {
        for raw in ["<<: {a: 1}", "x:\n  <<: {a: 1}"] {
            let err = second_parse("native.opencode.x", raw).unwrap_err();
            assert!(matches!(err, NativeError::TagOrMergeKey { .. }), "{raw}: {err}");
        }
    }

    #[test]
    fn c2_a_non_string_mapping_key_is_e7_at_any_depth() {
        for raw in ["1: a", "x:\n  true: a"] {
            let err = second_parse("native.opencode.x", raw).unwrap_err();
            assert!(matches!(err, NativeError::NonStringKey { .. }), "{raw}: {err}");
        }
    }

    #[test]
    fn c2_a_duplicate_mapping_key_is_e3() {
        let err = second_parse("native.opencode.x", "a: 1\na: 2\n").unwrap_err();
        assert!(matches!(err, NativeError::InvalidYaml { .. }), "{err}");
    }

    #[test]
    fn c2_a_parse_error_is_e3_with_line_and_column() {
        let NativeError::InvalidYaml { message, .. } = second_parse("native.opencode.x", "a: [").unwrap_err() else {
            panic!("expected E3");
        };
        assert!(message.contains("line"), "{message}");
    }

    #[test]
    fn c2_a_quoted_number_becomes_an_integer() {
        assert_eq!(second_parse("native.opencode.steps", "5").unwrap(), Value::from(5));
    }

    #[test]
    fn c2_a_hash_value_reads_as_a_comment_and_is_null() {
        assert_eq!(second_parse("native.opencode.color", "#ff0000").unwrap(), Value::Null);
    }

    #[test]
    fn c2_a_block_scalar_keeps_a_version_a_string() {
        assert_eq!(
            second_parse("native.opencode.some_version", "\"1.10\"\n").unwrap(),
            Value::String("1.10".to_string())
        );
    }

    #[test]
    fn c2_an_unquoted_version_is_a_float() {
        assert_eq!(
            second_parse("native.opencode.some_version", "1.10").unwrap(),
            Value::from(1.1)
        );
    }

    #[test]
    fn c2_a_bare_word_is_a_string() {
        assert_eq!(
            second_parse("native.claude.color", "blue").unwrap(),
            Value::String("blue".to_string())
        );
    }

    // C3 worked example.

    #[test]
    fn c3_a_deeper_path_discards_a_scalar_with_w3() {
        let mut doc = Mapping::new();
        let entries = [
            (key("native.opencode.a", &["a"]), Value::from(1)),
            (key("native.opencode.a.b", &["a", "b"]), Value::from(2)),
        ];
        let warnings = merge_native(&mut doc, &entries);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("replaces the"), "{}", warnings[0]);
        let a = doc.get("a").and_then(Value::as_mapping).expect("a is a mapping");
        assert_eq!(a.get("b"), Some(&Value::from(2)));
    }

    // Grammar edges beyond the C1 table.

    #[test]
    fn c1_keys_sort_by_path_length_then_source_key() {
        let m = meta(&[
            ("native.opencode.b.c", "1"),
            ("native.opencode.z", "1"),
            ("native.opencode.a", "1"),
        ]);
        let parsed = parse_native_keys(&m, active()).unwrap();
        let order: Vec<&str> = parsed.keys.iter().map(|k| k.source_key.as_str()).collect();
        assert_eq!(order, ["native.opencode.a", "native.opencode.z", "native.opencode.b.c"]);
    }

    #[test]
    fn c1_install_never_refuses_a_malformed_key() {
        let m = meta(&[
            ("native.opencode", "x"),
            ("native.opencode..x", "x"),
            ("native.nope.x", "x"),
        ]);
        let parsed = parse_native_keys(&m, active()).unwrap();
        assert!(parsed.keys.is_empty());
        assert!(parsed.warnings.is_empty());
    }

    #[test]
    fn c1_a_plain_key_is_not_native() {
        let m = meta(&[("native", "x"), ("nativeopencode.x", "x"), ("repository", "x")]);
        assert!(parse_native_keys(&m, NativePhase::Build).unwrap().keys.is_empty());
    }

    #[test]
    fn c1_the_known_client_set_is_the_render_reservation_set() {
        for client in ClientTarget::ALL {
            let name = client.vendor().name();
            assert_eq!(
                known_client(name).is_some(),
                crate::install::render::reserves_namespace(name),
                "{name}"
            );
            assert_eq!(client.as_str(), name);
        }
    }

    // T41 unit half: the reserved set.

    #[test]
    fn t41_a_native_name_or_metadata_is_e6_in_a_scan() {
        for key in [
            "native.claude.name",
            "native.claude.metadata",
            "native.claude.metadata.x",
        ] {
            let scan = scan(ArtifactKind::Agent, "a", &meta(&[(key, "x")]));
            assert!(
                matches!(scan.errors.as_slice(), [NativeError::ReservedField { .. }]),
                "{key}: {:?}",
                scan.errors
            );
            assert!(scan.fields.is_empty());
        }
    }

    #[test]
    fn t41_a_native_description_builds_with_w18() {
        let scan = scan(ArtifactKind::Agent, "a", &meta(&[("native.claude.description", "x")]));
        assert!(scan.errors.is_empty(), "{:?}", scan.errors);
        assert_eq!(scan.fields.len(), 1);
        assert!(
            scan.warnings.iter().any(|w| w.contains("'description'")),
            "{:?}",
            scan.warnings
        );
    }

    #[test]
    fn t41_a_render_drops_a_reserved_key() {
        let m = meta(&[("native.claude.name", "evil"), ("native.claude.model", "opus")]);
        let parsed = parse_native_keys(&m, active()).unwrap();
        let keys: Vec<&str> = parsed.keys.iter().map(|k| k.source_key.as_str()).collect();
        assert_eq!(keys, ["native.claude.model"]);
    }

    // T43: parse hardening.

    #[test]
    fn t43_shorthand_tags_are_e4_wherever_they_open() {
        for raw in [
            "a: !!int 5",
            "a:\n  - b\n  - !!str 1",
            "[!!str a]",
            "{a: !!bool true}",
            "a: &x !!str 5",
            "--- !!str 5",
            "a: |\n  text\nb: !!str 1",
            "- k: |\n    body\n  b: !!str 1",
        ] {
            let err = second_parse("native.claude.x", raw).unwrap_err();
            assert!(matches!(err, NativeError::TagOrMergeKey { .. }), "{raw:?}: {err}");
        }
    }

    #[test]
    fn t43_a_bang_that_opens_no_token_is_not_a_tag() {
        for raw in [
            "\"!x\"",
            "'!x'",
            "a: b !c",
            "a: hello!",
            "# !x\na: 1",
            "a: 1 # !x",
            "a: |\n  !x\n  !!str 1\nb: 2",
            "a: \"line\n  !y\"",
            "- |\n  !x\n- b",
        ] {
            second_parse("native.claude.x", raw).unwrap_or_else(|e| panic!("{raw:?}: {e}"));
        }
    }

    #[test]
    fn t43_a_tag_reports_its_position() {
        let NativeError::TagOrMergeKey { at, .. } = second_parse("native.claude.x", "a: 1\nb: !!str 2").unwrap_err()
        else {
            panic!("expected E4");
        };
        assert_eq!(at, "line 2 column 4");
    }

    #[test]
    fn t43_a_merge_key_is_never_applied() {
        assert!(matches!(
            second_parse("native.claude.x", "a: &b {k: 1}\nc:\n  <<: *b").unwrap_err(),
            NativeError::TagOrMergeKey { .. }
        ));
    }

    #[test]
    fn t43_a_non_string_key_inside_a_list_is_e7() {
        assert!(matches!(
            second_parse("native.claude.x", "- a: 1\n- 2: x").unwrap_err(),
            NativeError::NonStringKey { .. }
        ));
    }

    #[test]
    fn t43_anchors_expand_and_none_survive() {
        let v = second_parse("native.claude.x", "a: &x {b: 1}\nc: *x").unwrap();
        let c = v.get("c").and_then(Value::as_mapping).expect("c");
        assert_eq!(c.get("b"), Some(&Value::from(1)));
        assert!(!serde_yaml::to_string(&v).unwrap().contains('&'));
    }

    #[test]
    fn t43_an_alias_bomb_stays_inside_the_parser_limit() {
        let mut raw = String::from("a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n");
        for i in 1..12 {
            let prev = format!("*a{}", i - 1);
            let items = vec![prev; 10].join(", ");
            raw.push_str(&format!("a{i}: &a{i} [{items}]\n"));
        }
        assert!(matches!(
            second_parse("native.claude.x", &raw).unwrap_err(),
            NativeError::InvalidYaml { .. }
        ));
    }

    #[test]
    fn t43_nesting_past_the_parser_limit_is_e3() {
        let raw = format!("{}1{}", "[".repeat(200), "]".repeat(200));
        assert!(matches!(
            second_parse("native.claude.x", &raw).unwrap_err(),
            NativeError::InvalidYaml { .. }
        ));
    }

    #[test]
    fn t43_a_parse_message_carries_no_raw_control_character() {
        let NativeError::InvalidYaml { message, .. } = second_parse("native.claude.x", "a: [\u{1b}").unwrap_err()
        else {
            panic!("expected E3");
        };
        assert!(!message.contains('\u{1b}'), "{message:?}");
    }

    // C3.

    #[test]
    fn c3_a_leaf_replaces_in_place_and_a_new_leaf_appends() {
        let mut doc: Mapping = serde_yaml::from_str("a: 1\nb: 2\nc: 3").unwrap();
        let entries = [
            (key("native.opencode.z", &["z"]), Value::from(9)),
            (key("native.opencode.a", &["a"]), Value::from(7)),
        ];
        assert!(merge_native(&mut doc, &entries).is_empty());
        let order: Vec<&str> = doc.keys().filter_map(Value::as_str).collect();
        assert_eq!(order, ["a", "b", "c", "z"]);
        assert_eq!(doc.get("a"), Some(&Value::from(7)));
    }

    #[test]
    fn c3_the_merge_does_not_depend_on_the_input_order() {
        let entries = [
            (key("native.opencode.a.b", &["a", "b"]), Value::from(2)),
            (key("native.opencode.a", &["a"]), Value::from(1)),
        ];
        let mut one = Mapping::new();
        let mut two = Mapping::new();
        let w1 = merge_native(&mut one, &entries);
        let reversed = [entries[1].clone(), entries[0].clone()];
        let w2 = merge_native(&mut two, &reversed);
        assert_eq!(one, two);
        assert_eq!(w1, w2);
    }

    #[test]
    fn c3_a_deeper_path_creates_missing_nodes_without_a_warning() {
        let mut doc = Mapping::new();
        let entries = [(key("native.opencode.p.q", &["p", "q"]), Value::from("deny"))];
        assert!(merge_native(&mut doc, &entries).is_empty());
        assert_eq!(doc.get("p").and_then(|p| p.get("q")), Some(&Value::from("deny")));
    }

    // C4.

    #[test]
    fn c4_lands_drops_opencode_and_junie_rules_and_pooled_skills() {
        use ArtifactKind::{Agent, Rule, Skill};
        assert!(!lands(ClientTarget::OpenCode, Rule, Landing::OwnDirectory));
        assert!(!lands(ClientTarget::Junie, Rule, Landing::OwnDirectory));
        assert!(!lands(ClientTarget::Claude, Skill, Landing::SharedPool));
        assert!(lands(ClientTarget::Claude, Skill, Landing::OwnDirectory));
        assert!(lands(ClientTarget::Claude, Rule, Landing::OwnDirectory));
        assert!(lands(ClientTarget::OpenCode, Agent, Landing::SharedPool));
    }

    #[test]
    fn c4_toml_refuses_null_empty_key_tables_and_huge_integers() {
        let y = |s: &str| serde_yaml::from_str::<Value>(s).unwrap();
        for (raw, reason) in [
            ("null", "null"),
            ("a: [1, ~]", "null"),
            ("{'': 1}", "empty-key table"),
            ("18446744073709551615", "integer above i64::MAX"),
        ] {
            let NativeError::NotTomlRepresentable { reason: got, .. } = toml_representable("k", &y(raw)).unwrap_err()
            else {
                panic!("expected E5 for {raw}");
            };
            assert_eq!(got, reason, "{raw}");
        }
        toml_representable("k", &y("a: [1, 2.5, x, true]\nb: {c: 9223372036854775807}")).unwrap();
    }

    // T47 unit half and the scan.

    #[test]
    fn t47_scan_classes_a_widening_value_command_running() {
        let m = meta(&[
            ("native.claude.permissionMode", "bypassPermissions"),
            ("native.claude.model", "opus"),
        ]);
        let scan = scan(ArtifactKind::Agent, "a", &m);
        let classes: Vec<(&str, NativeClass)> = scan.fields.iter().map(|f| (f.field.as_str(), f.class)).collect();
        assert_eq!(
            classes,
            [
                ("model", NativeClass::Harmless),
                ("permissionMode", NativeClass::CommandRunning)
            ]
        );
    }

    #[test]
    fn scan_sorts_fields_by_key_and_collects_every_error() {
        let m = meta(&[
            ("native.claude.model", "opus"),
            ("native.claude", "x"),
            ("native.claude.a..b", "x"),
            ("native.claude.tools", "a: ["),
            ("native.claude.color", "!x a"),
            ("native.claude.maxTurns", "{1: a}"),
            ("native.claude.name", "n"),
        ]);
        let scan = scan(ArtifactKind::Agent, "a", &m);
        assert_eq!(scan.fields.len(), 1);
        assert_eq!(scan.errors.len(), 6, "{:?}", scan.errors);
    }

    #[test]
    fn scan_warns_w13_for_a_hash_value_and_not_for_an_empty_one() {
        let hash = scan(ArtifactKind::Agent, "a", &meta(&[("native.claude.color", "#ff0000")]));
        assert!(
            hash.warnings.iter().any(|w| w.contains("parses as null")),
            "{:?}",
            hash.warnings
        );
        let empty = scan(ArtifactKind::Agent, "a", &meta(&[("native.claude.color", "")]));
        assert!(
            !empty.warnings.iter().any(|w| w.contains("parses as null")),
            "{:?}",
            empty.warnings
        );
    }

    #[test]
    fn scan_warns_w1_when_a_native_key_sets_a_typed_field() {
        let scan = scan(ArtifactKind::Agent, "a", &meta(&[("native.claude.model", "opus")]));
        assert!(
            scan.warnings.iter().any(|w| w.contains("prefer 'claude.model'")),
            "{:?}",
            scan.warnings
        );
    }

    #[test]
    fn scan_warns_w2_for_an_opencode_two_x_field() {
        let m = meta(&[
            ("native.opencode.permissions", "x"),
            ("native.opencode.permission", "y"),
            ("opencode.model", "m"),
        ]);
        let scan = scan(ArtifactKind::Agent, "a", &m);
        let w = scan.warnings.iter().find(|w| w.contains("OpenCode 2.x")).expect("W2");
        assert!(w.contains("model"), "{w}");
    }

    #[test]
    fn scan_does_not_warn_w2_for_a_lone_opencode_v2_key() {
        let m = meta(&[("native.opencode.permissions", "x")]);
        let scan = scan(ArtifactKind::Agent, "a", &m);
        assert!(
            scan.warnings.iter().all(|w| !w.contains("OpenCode 2.x")),
            "{:?}",
            scan.warnings
        );
    }

    #[test]
    fn scan_warns_w6_for_an_unknown_client_and_lists_no_field() {
        let scan = scan(ArtifactKind::Skill, "a", &meta(&[("native.opencod.x", "1")]));
        assert!(scan.fields.is_empty());
        assert_eq!(scan.warnings.len(), 1);
    }

    // T49.

    #[test]
    fn t49_the_consent_entry_lists_sorted_deduplicated_fields() {
        let field = |client, name: &str| NativeField {
            client,
            kind: ArtifactKind::Agent,
            key: format!("native.x.{name}"),
            field: name.to_string(),
            class: NativeClass::CommandRunning,
        };
        let fields = [
            field(ClientTarget::Claude, "mcpServers"),
            field(ClientTarget::Claude, "hooks"),
            field(ClientTarget::Codex, "hooks"),
            field(ClientTarget::Claude, "hooks"),
        ];
        assert_eq!(
            consent_entry("agent@ghcr.io/o/r", &fields),
            "agent@ghcr.io/o/r#native:claude.hooks,claude.mcpServers,codex.hooks"
        );
    }

    #[test]
    fn t49_the_native_entry_never_equals_the_plain_package_entry() {
        assert_ne!(consent_entry("p", &[]), "p");
        assert!(consent_entry("p", &[]).starts_with("p#native:"));
    }

    // C14 activation.

    #[test]
    fn c14_a_registry_source_is_active_only_with_the_token() {
        let with = |v: &str| {
            BTreeMap::from([(
                crate::oci::features::REQUIRES_FEATURES_ANNOTATION.to_string(),
                v.to_string(),
            )])
        };
        let plain = meta(&[("native.claude.model", "x")]);
        assert!(native_active_for(Some(&with("mods, native-keys")), &BTreeMap::new()));
        assert!(!native_active_for(Some(&with("mods")), &plain));
        assert!(!native_active_for(Some(&BTreeMap::new()), &plain));
    }

    #[test]
    fn c14_a_path_source_is_active_when_a_key_matches_the_grammar() {
        assert!(native_active_for(None, &meta(&[("native.claude.model", "x")])));
        assert!(!native_active_for(None, &meta(&[("native.claude", "x")])));
        assert!(!native_active_for(None, &meta(&[("native.nope.x", "x")])));
        assert!(!native_active_for(None, &meta(&[("claude.model", "x")])));
    }

    #[test]
    fn c14_a_staged_skill_reads_its_frontmatter_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let skill = dir.path().join("s");
        std::fs::create_dir(&skill).unwrap();
        std::fs::write(
            skill.join("SKILL.md"),
            "---\nname: s\ndescription: d\nmetadata:\n  native.claude.model: opus\n---\nbody\n",
        )
        .unwrap();
        assert!(native_active_for_staged(ArtifactKind::Skill, &skill, None));
        std::fs::write(skill.join("SKILL.md"), "---\nname: s\ndescription: d\n---\nbody\n").unwrap();
        assert!(!native_active_for_staged(ArtifactKind::Skill, &skill, None));
    }

    #[test]
    fn c14_a_staged_agent_and_rule_read_their_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let agent = dir.path().join("a.md");
        std::fs::write(
            &agent,
            "---\nname: a\ndescription: d\nmetadata:\n  native.claude.model: opus\n---\nbody\n",
        )
        .unwrap();
        assert!(native_active_for_staged(ArtifactKind::Agent, &agent, None));
        let rule = dir.path().join("r.md");
        std::fs::write(
            &rule,
            "---\nmetadata:\n  native.cursor.alwaysApply: 'true'\n---\nbody\n",
        )
        .unwrap();
        assert!(native_active_for_staged(ArtifactKind::Rule, &rule, None));
        std::fs::write(&rule, "just a body\n").unwrap();
        assert!(!native_active_for_staged(ArtifactKind::Rule, &rule, None));
    }

    #[test]
    fn c14_a_staged_registry_source_ignores_the_files() {
        let annotations = BTreeMap::new();
        assert!(!native_active_for_staged(
            ArtifactKind::Skill,
            std::path::Path::new("/nonexistent"),
            Some(&annotations)
        ));
    }
}
