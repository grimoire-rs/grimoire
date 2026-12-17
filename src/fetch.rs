// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! The neutral fetch core: resolve + fetch + shape artifact content,
//! shared by the `grim fetch` CLI, the MCP `grim_fetch` / `grim_render`
//! tools, and the CLI report layer.
//!
//! This is the single downward seam every front-end depends on (the
//! role-analogue of `catalog::catalog_service`). It takes only
//! already-resolved, neutral lower-layer inputs — a [`FetchScope`] the
//! caller computed and an `Arc<dyn OciAccess>` — so it never reaches back
//! into the `command` layer and the `command ↔ mcp` cycle stays broken.
//!
//! Use ≠ install (`adr_mcp_percall_scope_fetch_render.md`): an agent that
//! wants a skill *now* gets its markdown in the tool result instead of an
//! install that its harness will not see until the next session. Content is
//! canonical (as-authored) unless a `vendor` projection is requested; a
//! `path` fetches one support file; a `files` listing is always included
//! for multi-file kinds.
//!
//! Two ceilings with different failure modes: the layer descriptor size is
//! checked against [`FETCH_BLOB_SIZE_LIMIT`] *before* download (a cheap
//! reject for an honestly-declared oversize layer), and the same limit
//! caps the actual streamed bytes during the blob fetch — a registry that
//! serves more than it declared aborts mid-transfer into `OversizeBlob`
//! rather than growing an unbounded body in memory (CWE-770). Returned
//! documents truncate at [`FETCH_DOC_SIZE_LIMIT`] with a marker naming
//! `grim_render` / `grim install` as the escape hatch (a truncated doc is
//! still useful in-context).

use crate::install::native::RenderContext;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context as _, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::Serialize;

use crate::config::ResolvedRegistry;
use crate::config::scope::ConfigScope;
use crate::install::client_target::ClientTarget;
use crate::install::materializer::{
    ArtifactMaterializer, DefaultMaterializer, TarEntryData, path_to_slash, unpack_tar_in_memory,
};
use crate::oci::access::error::{AccessError, AccessErrorKind};
use crate::oci::access::{OciAccess, Operation};
use crate::oci::bundle::BUNDLE_LAYER_SIZE_LIMIT;
use crate::oci::manifest::LayerLayout;
use crate::oci::mcp::{MCP_LAYER_SIZE_LIMIT, McpDescriptor};
use crate::oci::settings::SETTINGS_LAYER_SIZE_LIMIT;
use crate::oci::{ArtifactKind, Identifier, PinnedIdentifier};
use crate::resolve::{ResolveError, ResolveErrorKind};

/// Upper bound on a fetched layer blob. Checked against the manifest's
/// layer-descriptor `size` before download (a cheap reject for an
/// honestly-declared oversize layer), then passed to `fetch_blob` as the
/// cap on the actual streamed bytes — a registry serving more than it
/// declared aborts mid-stream into `OversizeBlob` instead of growing an
/// unbounded body in memory (CWE-770). Skill/rule/agent layers have no
/// publish-side cap of their own, so this is their only ceiling.
pub const FETCH_BLOB_SIZE_LIMIT: u64 = 32 * 1024 * 1024;

/// Upper bound on any single document returned in a tool result. Content
/// beyond this truncates (with a marker) rather than erroring — a truncated
/// skill doc is still useful in-context; see the module doc.
pub const FETCH_DOC_SIZE_LIMIT: usize = 256 * 1024;

/// The marker line appended to truncated content, naming the escape hatch.
const TRUNCATION_MARKER: &str = "\n[grim: content truncated at the 256 KiB tool-result cap; use grim_render to write the \
     full files to disk, or install with grim install]";

/// Wrap a subsystem error through [`crate::error::Error`] into
/// [`anyhow::Error`] so its exit-code classification survives. This module
/// cannot route errors through `command::grim` (that would reintroduce the
/// `command ↔ fetch` cycle), so it converts directly.
fn wrap<T, E>(result: Result<T, E>) -> anyhow::Result<T>
where
    crate::error::Error: From<E>,
{
    result.map_err(|e| anyhow::Error::from(crate::error::Error::from(e)))
}

/// Build a not-found error for a resolved `id` the registry has no tag or
/// manifest for. Classifies to `NotFound` (79) — the documented fetch
/// taxonomy (`docs/src/content/docs/commands.md`: "a missing repository is a not-found
/// failure (parity with grim fetch)") — by routing through the existing
/// [`ResolveErrorKind::TagNotFound`] classification rather than a bare
/// `anyhow!` (which would fall through to the generic failure, 1).
fn not_found(id: &Identifier) -> anyhow::Error {
    // The kind is unknown before the manifest read (this fires on the resolve
    // miss), so the error names the identifier and no kind. A miss on the
    // reserved companion tag is a missing description, not a missing tag.
    let kind = if id.tag() == Some(crate::oci::description::DESC_TAG) {
        ResolveErrorKind::NoDescription
    } else {
        ResolveErrorKind::TagNotFound
    };
    anyhow::Error::from(crate::error::Error::from(ResolveError::for_identifier(
        id.clone(),
        kind,
    )))
}

/// Resolved scope inputs for a fetch, computed once by the caller.
///
/// Mirrors `catalog::BadgeContext` — the caller does scope/registry
/// resolution (which reads config scopes and folds the global-config
/// fallback tier, genuine `command`-layer orchestration) and hands the
/// neutral result down to the fetch core.
pub struct FetchScope {
    /// The ordered registry browse set (short-id + alias resolution).
    pub registries: Vec<ResolvedRegistry>,
    /// The default registry for short-id expansion.
    pub short_id_default: String,
    /// The resolved scope kind (vendor mcp entries are scope-shaped).
    pub scope: ConfigScope,
    /// Warnings accumulated during scope resolution (e.g. degraded scope).
    pub warnings: Vec<String>,
    /// The resolved scope's `[options.vendors]` table, which a preview renders under.
    pub vendors: BTreeMap<String, crate::config::declaration::VendorOptions>,
}

/// What a fetched manifest turned out to be: a typed artifact kind, or a
/// `__grimoire` description companion (`com.grimoire.kind: desc`) — a tar
/// layer indexed by `README.md`, not an installable artifact. Replaces a
/// former `kind: ArtifactKind` + `is_description: bool` pair on
/// [`FetchedArtifact`], where the kind field held a lying placeholder
/// (`ArtifactKind::Skill`) for the description case.
///
/// Closed internal enum: the binary is the only consumer, so matches stay
/// total — no `#[non_exhaustive]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchedPayload {
    /// A typed, installable artifact.
    Artifact(ArtifactKind),
    /// A `__grimoire` description companion.
    Description,
}

/// A resolved + fetched + digest-verified artifact layer (shared between
/// `grim_fetch` and `grim_render`).
#[derive(Debug)]
pub struct FetchedArtifact {
    /// The fully-qualified identifier the input reference resolved to.
    pub identifier: Identifier,
    /// The pinned (digest-addressed) form of [`Self::identifier`].
    pub pinned: PinnedIdentifier,
    /// What the fetched manifest turned out to be.
    pub payload: FetchedPayload,
    /// The artifact name (the reference's last path segment).
    pub name: String,
    /// The verified single-layer blob; for a tar kind or a description
    /// companion, the decoded tar.
    pub blob: Vec<u8>,
    /// The resolved scope kind (project/global; project when scope
    /// resolution degraded) — vendor MCP entries are scope-shaped.
    pub scope: ConfigScope,
    /// Warnings accumulated during resolution (e.g. degraded scope).
    pub warnings: Vec<String>,
    /// Whether the manifest lists `native-keys`, so `native.<client>.*`
    /// metadata is a native key in this artifact's renders. `false` for a
    /// description companion.
    pub native_active: bool,
}

/// One entry of the `files` listing.
#[derive(Debug, Serialize)]
pub struct FetchFileEntry {
    /// Path inside the artifact tree.
    pub path: String,
    /// Full (untruncated) size in bytes, as reported by the tar header.
    pub size: u64,
}

/// The `grim_fetch` tool result payload.
///
/// JSON format: `{ref, digest, kind, name, vendor, path?, content,
/// encoding?, truncated?, files?, pointer?, warnings?}` — empty/default
/// fields are omitted.
#[derive(Debug, Serialize)]
pub struct FetchReport {
    /// The fully-qualified resolved reference.
    #[serde(rename = "ref")]
    pub reference: String,
    /// The resolved manifest digest.
    pub digest: String,
    /// The artifact kind.
    pub kind: String,
    /// The artifact name.
    pub name: String,
    /// `"canonical"` or the projected client name.
    pub vendor: String,
    /// The support-file path when one was requested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The document content (canonical or projected), or the base64 of a
    /// binary support file when [`Self::encoding`] is `"base64"`.
    pub content: String,
    /// `"base64"` when [`Self::content`] is the base64 of a non-UTF-8
    /// `--path` support file; omitted (UTF-8 text) otherwise. Plain mode
    /// decodes it back to the raw bytes so a redirect round-trips.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
    /// Whether `content` was truncated at [`FETCH_DOC_SIZE_LIMIT`].
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// Every file in the artifact tree (tar-backed kinds only).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<FetchFileEntry>,
    /// The vendor config JSON pointer (mcp kind with `vendor` only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pointer: Option<String>,
    /// Non-fatal notes (degraded scope, projection typo guards, …).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// One member of a description companion bundle.
#[derive(Debug, Serialize)]
pub struct DescriptionFile {
    /// Path inside the companion tree.
    pub path: String,
    /// Full size in bytes, as reported by the tar header.
    pub size: u64,
    /// The member content: UTF-8 text verbatim, or the base64 of a non-UTF-8
    /// member when [`Self::encoding`] is `"base64"`.
    pub content: String,
    /// `"base64"` when [`Self::content`] is the base64 of a non-UTF-8 member;
    /// omitted (UTF-8 text) otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
}

/// The `grim fetch --description` result: the whole repository description
/// companion with every member inline.
///
/// JSON format: `{ref, digest, kind: "desc", files: [{path, size, content,
/// encoding?}], warnings?}`. Every member is inline (bounded by the 32 MiB
/// layer gate, no per-file truncation) so the consumer reads the entire
/// companion in one call.
#[derive(Debug, Serialize)]
pub struct DescriptionReport {
    /// The fully-qualified resolved companion reference (`…:__grimoire`).
    #[serde(rename = "ref")]
    pub reference: String,
    /// The resolved companion manifest digest.
    pub digest: String,
    /// Always `"desc"` — the companion discriminator.
    pub kind: String,
    /// Every member of the companion tree, sorted by path.
    pub files: Vec<DescriptionFile>,
    /// Non-fatal notes (degraded scope, …).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// The `grim fetch --digest-only` result: a cheap resolve probe with no
/// content download.
///
/// JSON format: `{ref, digest, warnings?}`. The digest equals the full
/// fetch's manifest digest, so a consumer caches on it and skips unchanged
/// downloads.
#[derive(Debug, Serialize)]
pub struct DigestReport {
    /// The fully-qualified resolved reference.
    #[serde(rename = "ref")]
    pub reference: String,
    /// The resolved manifest digest.
    pub digest: String,
    /// Non-fatal notes (degraded scope, …).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// The tri-shaped `grim fetch` result: full content, a description bundle, or
/// a bare digest probe. Serializes untagged, so each variant is its own flat
/// JSON object (the MCP server and the CLI report render it directly).
///
/// Closed internal enum — the binary is the only consumer, so matches stay
/// total (no `#[non_exhaustive]`).
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum FetchOutcome {
    /// A resolved + shaped artifact document (default / `--vendor` / `--path`).
    Content(Box<FetchReport>),
    /// The repository description companion (`--description`).
    Description(DescriptionReport),
    /// A resolve-only digest probe (`--digest-only`).
    Digest(DigestReport),
}

impl FetchOutcome {
    /// Non-fatal warnings accumulated during resolution, for stderr surfacing
    /// (the CLI keeps stdout a pure payload).
    pub fn warnings(&self) -> &[String] {
        match self {
            Self::Content(r) => &r.warnings,
            Self::Description(r) => &r.warnings,
            Self::Digest(r) => &r.warnings,
        }
    }
}

/// Resolve `reference` against the pre-resolved scope's registries and
/// fetch its single verified layer. `max_layer_size` gates the layer
/// descriptor size before download (`None` ⇒ no generic gate — `grim_render`
/// writes to disk with install parity); the mcp/bundle kind caps always
/// apply.
///
/// # Errors
///
/// Reference parse failures, resolution/transport faults (their own
/// taxonomy: offline 81, auth 80, unreachable 69, …), a missing tag or
/// manifest, a multi-layer manifest, an un-inferable kind, an oversize
/// layer, or a blob digest mismatch. A tar layer this grim cannot decode or
/// whose decoded bytes it refuses is [`crate::error::Error::Layer`] (65).
pub async fn fetch_artifact(
    scope: &FetchScope,
    access: &Arc<dyn OciAccess>,
    reference: &str,
    max_layer_size: Option<u64>,
) -> anyhow::Result<FetchedArtifact> {
    // Seed with any warning the caller accumulated resolving the scope
    // (e.g. a degraded scope falling back to the flag/env/global chain).
    let warnings = scope.warnings.clone();

    let id = wrap(crate::config::resolve_reference(
        reference,
        &scope.registries,
        &scope.short_id_default,
    ))?;
    let id = id.or_latest();
    let name = id.name().to_string();

    // `Resolve` (not `Query`) so an offline-uncached miss surfaces as
    // offline-blocked (81), matching the sibling digest-only/describe paths and
    // the documented `fetch`/`fetch --description` contract — a bare `Query`
    // would fold that into a plain not-found (79). The MCP `grim_render` tool
    // rides this same caller (via `mcp::render`), so it inherits the identical
    // offline-blocked semantics. Online, this write-throughs the tag pin like
    // every other resolve.
    let digest = wrap(access.resolve_digest(&id, Operation::Resolve).await)?.ok_or_else(|| not_found(&id))?;
    let pinned = PinnedIdentifier::try_from(id.clone_with_digest(digest))
        .map_err(|e| anyhow!("resolved digest did not pin '{id}': {e}"))?;

    let manifest = wrap(access.fetch_manifest(&pinned).await)?
        .ok_or_else(|| anyhow!("manifest for '{pinned}' not found on the registry"))?;
    // A `__grimoire` description companion carries no artifact kind; it is a
    // tar layer like a skill, so it takes the generic size cap below via the
    // `_ => max_layer_size` arm rather than a real kind.
    let is_description = crate::oci::description::is_description_manifest(&manifest);
    let native_active = !is_description
        && crate::install::native::native_active_for(Some(&manifest.annotations), &std::collections::BTreeMap::new());
    let payload = match crate::oci::annotations::kind_from_manifest(&manifest) {
        Some(kind) => FetchedPayload::Artifact(kind),
        None if is_description => FetchedPayload::Description,
        None => {
            return Err(anyhow!(
                "'{pinned}' is not a Grimoire artifact (no kind on the manifest)"
            ));
        }
    };
    // The description companion keeps its single-layer read; an artifact is
    // gated on the features it requires and read by its layout.
    let layer = match payload {
        FetchedPayload::Artifact(kind) => {
            let reference = pinned.as_identifier().to_string();
            crate::oci::features::check_required_features(&reference, &manifest).map_err(crate::error::Error::from)?;
            match manifest
                .layout(kind)
                .map_err(|e| crate::error::Error::from(e.for_reference(&reference)))?
            {
                LayerLayout::Content(layer)
                | LayerLayout::ContentWithRequires { content: layer, .. }
                | LayerLayout::BundleMembers(layer) => layer,
            }
        }
        FetchedPayload::Description => manifest.single_layer().ok_or_else(|| {
            anyhow!(
                "expected a single-layer artifact, manifest has {} layers",
                manifest.layers.len()
            )
        })?,
    };
    let tar_layer = match payload {
        FetchedPayload::Artifact(kind) => crate::oci::layer::is_tar_kind(kind),
        FetchedPayload::Description => true,
    };
    let layer_refused = || format!("cannot read the layer of '{pinned}'");
    if tar_layer {
        // Refuse an undecodable (`+zstd`) layer before downloading it.
        crate::oci::layer::classify(&layer.media_type)
            .map_err(crate::error::Error::from)
            .with_context(layer_refused)?;
    }

    // Size gate on the (untrusted) descriptor BEFORE the transfer. The
    // publish-side kind caps always hold; the generic cap is the caller's.
    let cap = match payload {
        FetchedPayload::Artifact(ArtifactKind::Mcp) => Some(MCP_LAYER_SIZE_LIMIT),
        FetchedPayload::Artifact(ArtifactKind::Bundle) => Some(BUNDLE_LAYER_SIZE_LIMIT),
        FetchedPayload::Artifact(ArtifactKind::Settings) => Some(SETTINGS_LAYER_SIZE_LIMIT),
        _ => max_layer_size,
    };
    let repo: Identifier = pinned.as_identifier().without_tag();
    if let Some(cap) = cap
        && layer.size > cap
    {
        // Same `AccessErrorKind::OversizeBlob` the streamed path uses, so
        // both the pre-download reject and the mid-stream abort classify to
        // `DataError` (65) — a bare `anyhow!` here would fall through to the
        // generic `Failure` (1) instead.
        return Err(anyhow::Error::from(crate::error::Error::from(
            AccessError::with_identifier(repo, AccessErrorKind::OversizeBlob { limit: cap }),
        )));
    }

    let layer_digest = layer.digest.clone();
    // Cap the streamed body at the descriptor's declared size: the abort
    // trips on ACTUAL bytes, so a registry serving more than it declared
    // errors mid-stream instead of exhausting memory (CWE-770).
    let layer_size = layer.size;
    let blob = wrap(access.fetch_blob(&repo, &layer_digest, layer_size).await)?
        .ok_or_else(|| anyhow!("layer blob for '{pinned}' not found on the registry"))?;
    let actual = layer_digest.algorithm().hash(&blob);
    if actual != layer_digest {
        return Err(anyhow!(
            "layer blob digest mismatch for '{pinned}': expected {layer_digest}, got {actual}"
        ));
    }
    // The decode cap is the caller's layer cap, so a gzip layer carries no
    // more content than a raw one and `grim fetch` truncation stays
    // unreachable. The `?` converts through `Error`, keeping exit 65.
    let blob = if tar_layer {
        let limit = cap.unwrap_or(crate::install::installer::INSTALL_LAYER_SIZE_LIMIT);
        crate::oci::layer::decode_layer_blocking(layer.clone(), blob, limit)
            .await
            .map_err(crate::error::Error::from)
            .with_context(layer_refused)?
    } else {
        blob
    };

    Ok(FetchedArtifact {
        identifier: id,
        pinned,
        payload,
        name,
        blob,
        scope: scope.scope,
        warnings,
        native_active,
    })
}

/// Fetch the artifact and shape its content per kind/vendor/path, capping
/// each returned document at `doc_limit`.
///
/// The MCP tool passes [`FETCH_DOC_SIZE_LIMIT`] (a truncated doc is still
/// useful in a tool result); the `grim fetch` CLI passes the 32 MiB
/// [`FETCH_BLOB_SIZE_LIMIT`], which the pre-download layer gate already
/// enforces — so CLI truncation is unreachable and the payload pipes
/// byte-complete.
///
/// # Errors
///
/// [`fetch_artifact`] failures, an unknown `vendor`, a `vendor` on a
/// bundle, a missing index/`path` entry, or non-UTF-8 content.
pub async fn fetch_with_limit(
    scope: &FetchScope,
    access: &Arc<dyn OciAccess>,
    reference: &str,
    vendor: Option<&str>,
    path: Option<&str>,
    doc_limit: usize,
) -> anyhow::Result<FetchReport> {
    let vendor_client: Option<ClientTarget> = match vendor {
        Some(v) => Some(wrap(v.parse::<ClientTarget>())?),
        None => None,
    };

    let mut fetched = fetch_artifact(scope, access, reference, Some(FETCH_BLOB_SIZE_LIMIT)).await?;
    let mut warnings = std::mem::take(&mut fetched.warnings);

    let mut report = FetchReport {
        reference: fetched.identifier.to_string(),
        digest: fetched.pinned.strip_advisory().digest().to_string(),
        kind: match fetched.payload {
            FetchedPayload::Description => crate::oci::description::DESC_KIND.to_string(),
            FetchedPayload::Artifact(kind) => kind.to_string(),
        },
        name: fetched.name.clone(),
        vendor: vendor_client.map_or_else(|| "canonical".to_string(), |v| v.as_str().to_string()),
        path: path.map(str::to_string),
        content: String::new(),
        encoding: None,
        truncated: false,
        files: Vec::new(),
        pointer: None,
        warnings: Vec::new(),
    };

    // A description companion is a tar layer like a skill, but indexed by
    // `README.md` and never vendor-projected — handle it before the kind match.
    match fetched.payload {
        FetchedPayload::Description => {
            if vendor_client.is_some() {
                return Err(anyhow!(
                    "a description companion has no vendor projection; omit --vendor"
                ));
            }
            let entries = wrap(unpack_tar_in_memory(&fetched.blob, doc_limit as u64))?;
            report.files = entries
                .iter()
                .map(|e| FetchFileEntry {
                    path: path_to_slash(&e.path),
                    size: e.size,
                })
                .collect();
            if let Some(path) = path {
                let entry = entries
                    .iter()
                    .find(|e| e.path == std::path::Path::new(path))
                    .ok_or_else(|| anyhow!("no file '{path}' in this description (see the files listing)"))?;
                let (content, truncated, encoding) = path_content(entry)?;
                report.content = content;
                report.truncated = truncated;
                report.encoding = encoding;
            } else {
                let index = entries
                    .iter()
                    .find(|e| e.path == std::path::Path::new("README.md"))
                    .ok_or_else(|| anyhow!("description is missing its 'README.md' index"))?;
                let (doc, doc_truncated) = entry_content(index)?;
                report.content = doc;
                report.truncated = doc_truncated;
            }
        }
        FetchedPayload::Artifact(kind) => match kind {
            // A hook joins the tar-unpack arm: `grim fetch` is use-not-install —
            // it downloads a layer and prints bytes, arming nothing and writing
            // nothing. Reading a published hook's `hook.toml` and handler
            // scripts BEFORE consenting to arm them is the single most valuable
            // thing a user can do with this kind, so refusing it would remove a
            // review surface while buying no safety at all.
            //
            // No feature-flag gate here for the same reason: the flag governs
            // arming, and a `gated` hook is one the user most wants to inspect.
            ArtifactKind::Hook | ArtifactKind::Skill | ArtifactKind::Rule | ArtifactKind::Agent | ArtifactKind::Mod => {
                // A mod ships harness code with no per-vendor index, so refuse before unpacking.
                if kind == ArtifactKind::Mod && vendor_client.is_some() {
                    return Err(anyhow!("mods have no vendor projection; fetch without a vendor"));
                }
                let entries = wrap(unpack_tar_in_memory(&fetched.blob, doc_limit as u64))?;
                report.files = entries
                    .iter()
                    .map(|e| FetchFileEntry {
                        path: path_to_slash(&e.path),
                        size: e.size,
                    })
                    .collect();

                let index_rel = match kind {
                    ArtifactKind::Skill => PathBuf::from(&fetched.name).join("SKILL.md"),
                    // A hook's index is its manifest, inside the payload dir —
                    // the skill shape, not the rule/agent single-file shape.
                    ArtifactKind::Hook => PathBuf::from(&fetched.name).join(crate::oci::hook::HOOK_MANIFEST_FILE),
                    ArtifactKind::Mod => PathBuf::from(&fetched.name).join("mod.toml"),
                    _ => PathBuf::from(format!("{}.md", fetched.name)),
                };

                if let Some(path) = path {
                    // One support file: UTF-8 text verbatim, or base64 for a
                    // non-UTF-8 (binary) file within the size limit.
                    let entry = entries
                        .iter()
                        .find(|e| e.path == std::path::Path::new(path))
                        .ok_or_else(|| anyhow!("no file '{path}' in this artifact (see the files listing)"))?;
                    let (content, truncated, encoding) = path_content(entry)?;
                    report.content = content;
                    report.truncated = truncated;
                    report.encoding = encoding;
                } else {
                    let index = entries
                        .iter()
                        .find(|e| e.path == index_rel)
                        .ok_or_else(|| anyhow!("artifact is missing its '{}' index", index_rel.display()))?;
                    let (doc, doc_truncated) = entry_content(index)?;
                    report.truncated = doc_truncated;
                    report.content = match vendor_client {
                        None => doc,
                        Some(client) => {
                            let projected = project_index(
                                kind,
                                &doc,
                                client,
                                &fetched.pinned,
                                RenderContext::preview(fetched.native_active, &scope.vendors, client),
                                &mut warnings,
                            )?;
                            match projected {
                                // `None` ⇒ the canonical bytes ARE the projection.
                                None => doc,
                                Some(rendered) => rendered,
                            }
                        }
                    };
                }
            }
            ArtifactKind::Mcp => {
                if path.is_some() {
                    return Err(anyhow!("mcp descriptors carry no support files; omit 'path'"));
                }
                let descriptor = McpDescriptor::from_layer_bytes(&fetched.blob)
                    .map_err(|e| anyhow!("invalid mcp descriptor layer: {e}"))?;
                match vendor_client {
                    None => {
                        let bytes = descriptor
                            .to_layer_bytes()
                            .map_err(|e| anyhow!("descriptor re-serialize failed: {e}"))?;
                        report.content = String::from_utf8_lossy(&bytes).into_owned();
                    }
                    Some(client) => {
                        let (pointer, value) = client
                            .vendor()
                            .mcp_entry(fetched.scope, &fetched.name, &descriptor)
                            .ok_or_else(|| {
                                anyhow!(
                                    "client '{}' cannot represent this descriptor at {} scope",
                                    client.as_str(),
                                    fetched.scope
                                )
                            })?;
                        report.pointer = Some(pointer);
                        report.content = serde_json::to_string_pretty(&value)
                            .map_err(|e| anyhow!("vendor entry serialize failed: {e}"))?;
                    }
                }
            }
            ArtifactKind::Bundle => {
                if vendor_client.is_some() {
                    return Err(anyhow!(
                        "bundles have no vendor projection (they expand into members); fetch a member instead"
                    ));
                }
                if path.is_some() {
                    return Err(anyhow!("bundles carry no support files; omit 'path'"));
                }
                // The layer IS the member-list document.
                report.content = String::from_utf8_lossy(&fetched.blob).into_owned();
            }
            ArtifactKind::Settings => {
                if vendor_client.is_some() {
                    return Err(anyhow!("settings have no vendor projection; fetch without a vendor"));
                }
                if path.is_some() {
                    return Err(anyhow!("settings carry no support files; omit 'path'"));
                }
                // The layer IS the document, one table per vendor.
                report.content = String::from_utf8_lossy(&fetched.blob).into_owned();
            }
        },
    }

    // Cap whatever content shape was produced (vendor projections and
    // descriptor documents can exceed the per-entry cap path). Base64
    // content is never capped: a truncated base64 payload can't decode back
    // to the original bytes, so an oversize binary errors upstream instead.
    if report.encoding.is_none() {
        let (content, capped) = cap_content(std::mem::take(&mut report.content), doc_limit);
        report.content = content;
        if capped {
            report.truncated = true;
        }
        if report.truncated && !report.content.ends_with(TRUNCATION_MARKER) {
            report.content.push_str(TRUNCATION_MARKER);
        }
    }
    report.warnings = warnings;
    Ok(report)
}

/// Resolve `reference` and retarget its repository to the reserved
/// `__grimoire` companion tag (dropping any caller-supplied tag/digest). The
/// tag is a grim internal — it is composed here, never typed by the consumer.
fn companion_reference(scope: &FetchScope, reference: &str) -> anyhow::Result<Identifier> {
    let id = wrap(crate::config::resolve_reference(
        reference,
        &scope.registries,
        &scope.short_id_default,
    ))?;
    Ok(id.clone_with_tag(crate::oci::description::DESC_TAG))
}

/// Read the support channels off a repository's companion manifest.
///
/// Best-effort by construction: any failure — a companion that vanished
/// between the tag listing and this call, a transport fault, an offline cache
/// miss — yields empty channels rather than failing the describe. Support
/// links are optional metadata; a describe that errors because an extra could
/// not be read would be worse than one that reports nothing for it.
///
/// Costs one manifest resolve + fetch, and is only ever called when the tag
/// listing already showed a companion exists.
async fn companion_support(
    scope: &FetchScope,
    access: &Arc<dyn OciAccess>,
    id: &Identifier,
) -> crate::oci::description::SupportLinks {
    let empty = crate::oci::description::SupportLinks::default;
    let Ok(companion) = companion_reference(scope, &id.without_tag().to_string()) else {
        return empty();
    };
    let Ok(Some(digest)) = access.resolve_digest(&companion, Operation::Query).await else {
        return empty();
    };
    let Ok(pinned) = PinnedIdentifier::try_from(companion.clone_with_digest(digest)) else {
        return empty();
    };
    match access.fetch_manifest(&pinned).await {
        Ok(Some(manifest)) => crate::oci::description::SupportLinks::from_annotations(&manifest.annotations),
        _ => empty(),
    }
}

/// Fetch the repository description companion at `reference`'s reserved
/// `__grimoire` tag, shaping every member inline. When `out` is `Some`, the
/// companion tree is also unpacked into that directory through install's
/// tar-materialize guard ([`DefaultMaterializer`]).
///
/// The repository is retargeted to the internal companion tag before
/// resolution; the result must be a `com.grimoire.kind: desc` companion.
/// Bounded by the 32 MiB layer gate — no per-file truncation, so the whole
/// companion returns in one call.
///
/// # Errors
///
/// A missing companion (not-found, 79 — parity with `grim fetch`), an
/// offline-uncached miss (81), a `__grimoire` manifest that is not a
/// companion or an empty companion (data error, 65), or a filesystem failure
/// writing `out`.
pub async fn fetch_description(
    scope: &FetchScope,
    access: &Arc<dyn OciAccess>,
    reference: &str,
    out: Option<&Path>,
) -> anyhow::Result<DescriptionReport> {
    let companion = companion_reference(scope, reference)?;
    let mut fetched = fetch_artifact(scope, access, &companion.to_string(), Some(FETCH_BLOB_SIZE_LIMIT)).await?;
    if fetched.payload != FetchedPayload::Description {
        // The `__grimoire` tag resolved to a non-companion manifest — bad
        // external data (65), the same tier as an empty companion below.
        return Err(anyhow::Error::from(crate::error::Error::from(
            AccessError::with_identifier(
                fetched.pinned.as_identifier().without_tag(),
                AccessErrorKind::InvalidManifest(format!("'{}' is not a description companion", fetched.pinned)),
            ),
        )));
    }
    let warnings = std::mem::take(&mut fetched.warnings);

    // The whole companion is bounded by the 32 MiB layer gate above, so a
    // per-file limit of that size never truncates a member. An empty
    // companion is rejected here (data error, 65) by the unpack guard.
    let entries = wrap(unpack_tar_in_memory(&fetched.blob, FETCH_BLOB_SIZE_LIMIT))?;
    let files = entries
        .iter()
        .map(|e| {
            let (content, _truncated, encoding) = path_content(e)?;
            Ok(DescriptionFile {
                path: path_to_slash(&e.path),
                size: e.size,
                content,
                encoding,
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;

    if let Some(dir) = out {
        // Reuse install's tar path guard (`safe_relative_path` inside
        // `DefaultMaterializer`) rather than hand-rolling one. The kind/name
        // are cosmetic here — the companion is a plain tar tree.
        wrap(DefaultMaterializer.materialize(ArtifactKind::Skill, &fetched.name, &fetched.blob, dir))?;
    }

    Ok(DescriptionReport {
        reference: fetched.identifier.to_string(),
        digest: fetched.pinned.strip_advisory().digest().to_string(),
        kind: crate::oci::description::DESC_KIND.to_string(),
        files,
        warnings,
    })
}

/// Resolve `reference` (retargeted to the `__grimoire` companion tag when
/// `description` is set) to a digest **without downloading** the manifest or
/// any blob — the extension's cache probe. One resolve, one `{ref, digest}`.
///
/// The reported digest equals the full fetch's manifest digest, so a matching
/// digest lets a consumer skip `describe` + `fetch` entirely.
///
/// # Errors
///
/// A missing reference (not-found, 79 — parity with `grim fetch`) or an
/// offline-uncached miss (81); resolution/transport faults keep their own
/// taxonomy.
pub async fn resolve_digest_only(
    scope: &FetchScope,
    access: &Arc<dyn OciAccess>,
    reference: &str,
    description: bool,
) -> anyhow::Result<DigestReport> {
    let warnings = scope.warnings.clone();
    let id = if description {
        companion_reference(scope, reference)?
    } else {
        wrap(crate::config::resolve_reference(
            reference,
            &scope.registries,
            &scope.short_id_default,
        ))?
        .or_latest()
    };

    // `Resolve` (not `Query`), like `describe`: an offline-uncached ref
    // surfaces `offline-blocked` (81) instead of a misleading not-found.
    let digest = wrap(access.resolve_digest(&id, Operation::Resolve).await)?.ok_or_else(|| not_found(&id))?;
    let pinned = PinnedIdentifier::try_from(id.clone_with_digest(digest))
        .map_err(|e| anyhow!("resolved digest did not pin '{id}': {e}"))?;

    Ok(DigestReport {
        reference: id.to_string(),
        digest: pinned.strip_advisory().digest().to_string(),
        warnings,
    })
}

/// Route a `grim fetch` invocation to the shape its flags select — the single
/// seam both the CLI (`grim fetch`) and the MCP `grim_fetch` tool call so the
/// three modes stay in lockstep. `out` (CLI-only; MCP passes `None`) unpacks a
/// `--description` companion to disk.
///
/// - `digest_only` ⇒ a resolve-only [`DigestReport`] (composes with
///   `description` — the companion tag is probed).
/// - `description` ⇒ the [`DescriptionReport`] bundle; with a `path` it
///   composes through the shared content core (returns that one member — a
///   works-but-undocumented convenience).
/// - otherwise ⇒ the shaped [`FetchReport`] content.
///
/// # Errors
///
/// See [`fetch_description`], [`resolve_digest_only`], and
/// [`fetch_with_limit`].
#[allow(clippy::too_many_arguments)]
pub async fn fetch_outcome(
    scope: &FetchScope,
    access: &Arc<dyn OciAccess>,
    reference: &str,
    vendor: Option<&str>,
    path: Option<&str>,
    description: bool,
    digest_only: bool,
    out: Option<&Path>,
    doc_limit: usize,
) -> anyhow::Result<FetchOutcome> {
    if digest_only {
        return Ok(FetchOutcome::Digest(
            resolve_digest_only(scope, access, reference, description).await?,
        ));
    }
    if description {
        if let Some(path) = path {
            // `--path` composes through the shared content core: pull one
            // companion member (works, not the documented contract).
            let companion = companion_reference(scope, reference)?;
            let report = fetch_with_limit(scope, access, &companion.to_string(), None, Some(path), doc_limit).await?;
            return Ok(FetchOutcome::Content(Box::new(report)));
        }
        return Ok(FetchOutcome::Description(
            fetch_description(scope, access, reference, out).await?,
        ));
    }
    let report = fetch_with_limit(scope, access, reference, vendor, path, doc_limit).await?;
    Ok(FetchOutcome::Content(Box::new(report)))
}

/// The `grim describe` report: manifest-level metadata for one artifact,
/// read without downloading the content layer.
///
/// A **single-object report** under the [null policy][crate]: every field is
/// always present, serializing as an explicit `null` when absent. The two
/// collection fields are the empty-collection form of that policy —
/// `keywords`/`tags` are `[]` when none (mirroring `grim context`'s
/// always-present arrays), and `annotations` is the verbatim manifest
/// annotation map (`{}` when empty).
#[derive(Debug, Serialize)]
pub struct DescribeReport {
    /// The fully-qualified resolved reference.
    #[serde(rename = "ref")]
    pub reference: String,
    /// The resolved manifest digest.
    pub digest: String,
    /// The artifact kind, or `null` for a foreign / non-Grimoire manifest
    /// (describe never hard-errors on one).
    pub kind: Option<String>,
    /// The artifact name (the reference's last path segment).
    pub name: String,
    /// `org.opencontainers.image.title`.
    pub title: Option<String>,
    /// `org.opencontainers.image.description`.
    pub description: Option<String>,
    /// Whether the repository carries a description companion at its reserved
    /// `__grimoire` tag (fetch it with `grim fetch <ref> --description`).
    /// Always present — the consumer skips a blind probe. Named to avoid
    /// colliding with the `description` text annotation above.
    pub has_description: bool,
    /// `com.grimoire.summary`, the short catalog blurb.
    pub summary: Option<String>,
    /// `org.opencontainers.image.version`.
    pub version: Option<String>,
    /// `org.opencontainers.image.licenses`.
    pub license: Option<String>,
    /// `org.opencontainers.image.source`, kept only when it is an HTTPS
    /// repository URL (same guard as `grim search`).
    pub repository: Option<String>,
    /// `org.opencontainers.image.revision` — the publishing commit SHA.
    pub revision: Option<String>,
    /// `org.opencontainers.image.created` — the publishing commit date.
    pub created: Option<String>,
    /// `org.opencontainers.image.authors` — who maintains the artifact.
    pub authors: Option<String>,
    /// `org.opencontainers.image.vendor` — the distributing organization.
    pub vendor: Option<String>,
    /// `org.opencontainers.image.url` — the project home page.
    pub url: Option<String>,
    /// `org.opencontainers.image.documentation` — where the docs live.
    pub documentation: Option<String>,
    /// `com.grimoire.compatibility` — the skill's authored editor/runtime
    /// hint. Always `null` for every other kind, which has no such field.
    pub compatibility: Option<String>,
    /// `com.grimoire.keywords` split on commas (trimmed, empties dropped);
    /// `[]` when none.
    pub keywords: Vec<String>,
    /// The `com.grimoire.deprecated` message, or `null` when not deprecated.
    pub deprecated: Option<String>,
    /// The `com.grimoire.replaced-by` successor reference, or `null`.
    pub replaced_by: Option<String>,
    /// Every tag on the repository, sorted; `[]` when none / unavailable.
    pub tags: Vec<String>,
    /// The verbatim manifest annotation map.
    pub annotations: BTreeMap<String, String>,
    /// Repository support channels, read from the description companion's
    /// manifest rather than this version's.
    ///
    /// Repository-level and mutable: the same values answer for every version
    /// in the repository, and a `grim publish` re-run changes them without a
    /// re-release. Every field `null` when the repository publishes no
    /// companion, or when the companion carries no support keys.
    pub support: crate::oci::description::SupportLinks,
    /// The single content layer's compression: `"none"`, `"gzip"`, or
    /// `null` when this grim cannot read the layer (a `+zstd` type, or not
    /// exactly one layer). Read off the manifest, so it costs no request.
    pub compression: Option<crate::oci::layer::Compression>,
    /// The artifact's declared dependencies, sorted by `(kind, name)` with ids
    /// exactly as published. `[]` when it has no requires layer; `null` for a
    /// foreign manifest or a layer layout this grim does not read.
    pub requires: Option<Vec<crate::oci::bundle::BundleMember>>,
    /// The harnesses a mod serves, from its manifest. `null` for every kind
    /// but a mod.
    pub serves: Option<Vec<String>>,
}

/// Read the requires layer of the artifact `manifest` describes.
///
/// `None` when the manifest is not a Grimoire artifact or its layer layout is
/// unknown to this grim (describe still reports the metadata then). Any
/// failure to read or validate a layer that is present fails the whole
/// describe, so a report never carries a partial list.
async fn read_requires(
    access: &Arc<dyn OciAccess>,
    pinned: &PinnedIdentifier,
    name: &str,
    manifest: &crate::oci::manifest::OciManifest,
) -> anyhow::Result<Option<Vec<crate::oci::bundle::BundleMember>>> {
    use crate::resolve::resolve_error::{ResolveError, ResolveErrorKind};

    let Some(kind) = crate::oci::annotations::kind_from_manifest(manifest) else {
        return Ok(None);
    };
    let Ok(layout) = manifest.layout(kind) else {
        return Ok(None);
    };
    let LayerLayout::ContentWithRequires { requires, .. } = layout else {
        return Ok(Some(Vec::new()));
    };
    let repo = pinned.as_identifier().without_tag();
    let fail = |kind_: ResolveErrorKind| match kind_ {
        // Keeps the access taxonomy: unreachable 69, offline 81, auth 80.
        ResolveErrorKind::RegistryUnreachable(e) => crate::error::Error::from(e),
        other => crate::error::Error::from(ResolveError::unidentified(kind, name, other)),
    };
    let document = crate::resolve::members::fetch_members_blob(access, &repo, requires)
        .await
        .map_err(fail)?;
    let mut members = document.members;
    for member in &members {
        let invalid = |what: String| {
            fail(ResolveErrorKind::BundleInvalid(format!(
                "requires entry '{}' is invalid: {what}",
                member.name
            )))
        };
        crate::skill::SkillName::parse(&member.name).map_err(|e| invalid(e.to_string()))?;
        crate::oci::member_ref::MemberRef::parse(&member.id).map_err(|e| invalid(e.to_string()))?;
    }
    members.sort_by(|a, b| (a.kind, a.name.as_str()).cmp(&(b.kind, b.name.as_str())));
    Ok(Some(members))
}

/// Resolve `reference` and read its manifest-level metadata — kind, curated
/// annotations, and tags — **without downloading the content layer**. Powers
/// the `grim describe` CLI and the MCP `grim_describe` tool.
///
/// Sequence: list the repository's tags, resolve the reference to a digest
/// (a missing repository errors with the same message as `grim fetch`), then
/// read the manifest annotations. A foreign / non-Grimoire manifest does NOT
/// hard-error — its `kind` is `null` and the curated fields fall to their
/// absent values.
///
/// # Errors
///
/// Reference parse failures, resolution/transport faults (their own
/// taxonomy: offline 81, auth 80, unreachable 69, …), or a missing tag or
/// manifest.
pub async fn describe_artifact(
    scope: &FetchScope,
    access: &Arc<dyn OciAccess>,
    reference: &str,
) -> anyhow::Result<DescribeReport> {
    let id = wrap(crate::config::resolve_reference(
        reference,
        &scope.registries,
        &scope.short_id_default,
    ))?;
    let id = id.or_latest();
    let name = id.name().to_string();

    // Tag listing (no blob), sorted for a stable report. `None` (endpoint
    // absent / repo has no tags) degrades to an empty list, not an error.
    let mut tags = wrap(access.list_tags(&id.without_tag()).await)?.unwrap_or_default();
    // Derive companion presence from the PRE-filter tag list — the reserved
    // `__grimoire` tag is visible here, before it is hidden below. Zero extra
    // network: the tag listing is already in hand.
    let has_description = tags.iter().any(|t| t == crate::oci::description::DESC_TAG);
    // Internal companions (`__grimoire`, …) are never user-facing tags.
    tags.retain(|t| !crate::oci::description::is_internal_tag(t));
    tags.sort();

    // Resolve to a digest with `Resolve` (not `Query`): online it delegates
    // identically, so a genuinely missing repository still errors with
    // fetch's "not found" message (error parity). Offline, an uncached ref
    // surfaces `offline-blocked` (81) here rather than the `Query` path's
    // misleading "not found" — the ref may well exist, the network is just
    // unreachable.
    let digest = wrap(access.resolve_digest(&id, Operation::Resolve).await)?.ok_or_else(|| not_found(&id))?;
    let pinned = PinnedIdentifier::try_from(id.clone_with_digest(digest))
        .map_err(|e| anyhow!("resolved digest did not pin '{id}': {e}"))?;

    let manifest = wrap(access.fetch_manifest(&pinned).await)?
        .ok_or_else(|| anyhow!("manifest for '{pinned}' not found on the registry"))?;

    let requires = read_requires(access, &pinned, &name, &manifest).await?;

    let a = &manifest.annotations;
    let get = |k: &str| a.get(k).cloned();
    let keywords = crate::oci::annotations::keywords_from_annotations(a);

    // Support channels live on the companion manifest, not this one — they
    // describe the repository, not the version. Only fetched when the tag
    // listing already proved a companion exists, so a repository without one
    // costs nothing, and a failure degrades to "no channels" rather than
    // failing a describe over optional metadata.
    let support = if has_description {
        companion_support(scope, access, &id).await
    } else {
        crate::oci::description::SupportLinks::default()
    };

    Ok(DescribeReport {
        reference: id.to_string(),
        digest: pinned.strip_advisory().digest().to_string(),
        // A foreign manifest yields `None` here rather than erroring.
        kind: crate::oci::annotations::kind_from_manifest(&manifest).map(|k| k.to_string()),
        name,
        title: get("org.opencontainers.image.title"),
        description: get("org.opencontainers.image.description"),
        has_description,
        summary: get(crate::oci::annotations::SUMMARY_ANNOTATION),
        version: get("org.opencontainers.image.version"),
        license: get("org.opencontainers.image.licenses"),
        // Same HTTPS guard as search: older artifacts carry a release ref here.
        repository: get("org.opencontainers.image.source").filter(|s| s.starts_with("https://")),
        revision: get("org.opencontainers.image.revision"),
        created: get("org.opencontainers.image.created"),
        authors: get("org.opencontainers.image.authors"),
        vendor: get("org.opencontainers.image.vendor"),
        url: get("org.opencontainers.image.url"),
        documentation: get("org.opencontainers.image.documentation"),
        compatibility: get(crate::oci::annotations::COMPATIBILITY_ANNOTATION),
        keywords,
        support,
        deprecated: crate::oci::annotations::deprecation_message(a),
        replaced_by: crate::oci::annotations::replacement_ref(a),
        tags,
        annotations: a.clone(),
        compression: crate::oci::layer::compression_of(&manifest),
        requires,
        serves: crate::oci::annotations::mod_clients_from_annotations(a).ok(),
    })
}

/// Project the index document for `client`; `Ok(None)` when the canonical
/// bytes should be returned verbatim (no tool-namespaced metadata).
fn project_index(
    kind: ArtifactKind,
    doc: &str,
    client: ClientTarget,
    pinned: &PinnedIdentifier,
    render: RenderContext,
    warnings: &mut Vec<String>,
) -> anyhow::Result<Option<String>> {
    let vendor = client.vendor();
    let pinned_str = pinned.strip_advisory().to_string();
    let rendered = match kind {
        // A hook has NO per-vendor index projection, and that is structural
        // rather than unimplemented: for every other kind the vendor-specific
        // artifact IS a rendered file, whereas a hook's vendor-specific artifact
        // is a REGISTRATION in the client's own config — not a projection of
        // `hook.toml` at all. `hook.toml` is byte-identical on every client, so
        // `--vendor` on a hook correctly returns the canonical bytes.
        //
        // Returning `Ok(None)` (canonical verbatim) rather than an error keeps
        // `grim fetch --vendor claude <hook>` useful instead of making the user
        // learn which kinds accept the flag.
        ArtifactKind::Hook => None,
        ArtifactKind::Skill => vendor
            .skill_index(doc, &render)
            .map_err(|e| anyhow!("skill projection failed: {e}"))?,
        ArtifactKind::Rule => {
            let parsed =
                crate::skill::rule_frontmatter::RuleFrontmatter::parse_doc(doc, std::path::Path::new("rule.md"))
                    .map_err(|e| anyhow!("rule parse failed: {e}"))?;
            vendor
                // A fetch is a use-not-install preview (content returned, no
                // install location), so the neutral project-scope render applies.
                .rule_index(
                    &parsed,
                    crate::config::scope::ConfigScope::Project,
                    &pinned_str,
                    &render,
                )
                .map_err(|e| anyhow!("rule projection failed: {e}"))?
        }
        ArtifactKind::Agent => {
            let parsed =
                crate::skill::agent_frontmatter::AgentFrontmatter::parse_doc(doc, std::path::Path::new("agent.md"))
                    .map_err(|e| anyhow!("agent parse failed: {e}"))?;
            vendor
                .agent_index(&parsed, &pinned_str, &render)
                .map_err(|e| anyhow!("agent projection failed: {e}"))?
        }
        ArtifactKind::Bundle | ArtifactKind::Mcp | ArtifactKind::Settings | ArtifactKind::Mod => {
            unreachable!("tar-backed kinds only")
        }
    };
    Ok(rendered.map(|r| {
        warnings.extend(r.warnings);
        r.document
    }))
}

/// A tar entry's bytes as UTF-8 text. A truncated entry may end mid
/// code-point; the partial tail character is dropped rather than erroring.
///
/// # Errors
///
/// Non-UTF-8 content (a binary support file) — the message names
/// `grim_render` as the way to get the file onto disk.
fn entry_content(entry: &TarEntryData) -> anyhow::Result<(String, bool)> {
    match std::str::from_utf8(&entry.bytes) {
        Ok(s) => Ok((s.to_string(), entry.truncated)),
        Err(e) if entry.truncated && entry.bytes.len() - e.valid_up_to() < 4 => {
            // The cap cut a multi-byte character; the prefix is valid.
            Ok((
                String::from_utf8_lossy(&entry.bytes[..e.valid_up_to()]).into_owned(),
                true,
            ))
        }
        Err(_) => Err(anyhow!(
            "'{}' is not UTF-8 text; use grim_render to write it to disk instead",
            entry.path.display()
        )),
    }
}

/// Shape a `--path` support file: UTF-8 text verbatim, or base64 for a
/// non-UTF-8 (binary) file that fits within the size limit. Returns
/// `(content, truncated, encoding)` where `encoding` is `Some("base64")`
/// only for the binary case.
///
/// A binary file large enough to be truncated by the layer/doc cap keeps
/// erroring: a base64 of a prefix can't round-trip back to the original
/// bytes, so partial binaries are refused rather than silently corrupted.
///
/// # Errors
///
/// A non-UTF-8 file that exceeds the size limit (its bytes were truncated).
fn path_content(entry: &TarEntryData) -> anyhow::Result<(String, bool, Option<String>)> {
    match std::str::from_utf8(&entry.bytes) {
        Ok(s) => Ok((s.to_string(), entry.truncated, None)),
        // The cap cut a multi-byte character mid-code-point; the valid
        // prefix is text (matches `entry_content`'s tolerance).
        Err(e) if entry.truncated && entry.bytes.len() - e.valid_up_to() < 4 => Ok((
            String::from_utf8_lossy(&entry.bytes[..e.valid_up_to()]).into_owned(),
            true,
            None,
        )),
        // A truncated (oversize) binary can't round-trip from a prefix.
        Err(_) if entry.truncated => Err(anyhow!(
            "'{}' is binary and exceeds the {}-byte size limit; use grim install to write it to disk",
            entry.path.display(),
            FETCH_DOC_SIZE_LIMIT
        )),
        // Non-UTF-8 within the size limit: base64 the exact bytes so a plain
        // `grim fetch … --path x > file` redirect round-trips byte-identical.
        Err(_) => Ok((BASE64.encode(&entry.bytes), false, Some("base64".to_string()))),
    }
}

/// Truncate `content` at `limit` bytes on a char boundary.
fn cap_content(content: String, limit: usize) -> (String, bool) {
    if content.len() <= limit {
        return (content, false);
    }
    let mut cut = limit;
    while !content.is_char_boundary(cut) {
        cut -= 1;
    }
    let mut capped = content;
    capped.truncate(cut);
    (capped, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::Context;
    use crate::oci::access::memory_registry::MemoryRegistry;
    use crate::oci::artifact_kind::KIND_ANNOTATION;
    use crate::oci::manifest::{Descriptor, OciManifest};

    /// Build an uncompressed tar from `(path, bytes)` pairs.
    fn tar_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (path, bytes) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, path, *bytes).unwrap();
        }
        builder.into_inner().unwrap()
    }

    /// Push `blob` as a single-layer artifact of `kind` at `reference`.
    async fn publish(reg: &MemoryRegistry, reference: &str, kind: &str, blob: &[u8]) {
        publish_layer(
            reg,
            reference,
            kind,
            blob,
            "application/vnd.grimoire.content.v1.tar",
            None,
        )
        .await;
    }

    /// Push `tar` as the gzip layer a `--compression gzip` release writes.
    async fn publish_gzip(reg: &MemoryRegistry, reference: &str, kind: &str, tar: &[u8]) {
        let (blob, desc) = crate::oci::layer::encode_layer(tar, crate::oci::layer::Compression::Gzip);
        publish_layer(reg, reference, kind, &blob, &desc.media_type, desc.annotations).await;
    }

    /// Push `blob` behind a layer descriptor with `media_type` and `annotations`.
    async fn publish_layer(
        reg: &MemoryRegistry,
        reference: &str,
        kind: &str,
        blob: &[u8],
        media_type: &str,
        annotations: Option<BTreeMap<String, String>>,
    ) {
        use crate::oci::access::OciAccess as _;
        let id = Identifier::parse(reference).unwrap();
        let digest = reg.push_blob(&id, blob).await.unwrap();
        let manifest = OciManifest {
            media_type: None,
            artifact_type: None,
            config_media_type: None,
            layers: vec![Descriptor {
                digest,
                media_type: media_type.to_string(),
                size: blob.len() as u64,
                annotations,
            }],
            annotations: std::iter::once((KIND_ANNOTATION.to_string(), kind.to_string())).collect(),
        };
        let mdigest = reg.push_manifest(&id, &manifest).await.unwrap();
        reg.put_tag(&id, id.tag().unwrap_or("latest"), &mdigest).await.unwrap();
    }

    /// A hermetic context + empty-workspace scope so resolution never
    /// depends on the developer machine's ambient configs. Resolves the
    /// neutral [`FetchScope`] + access seam the core takes.
    fn scope_and_access_from(
        access: impl OciAccess + 'static,
        home: &std::path::Path,
        workspace: &std::path::Path,
    ) -> (FetchScope, Arc<dyn OciAccess>) {
        let ctx = Context::with_access(home.to_path_buf(), access);
        let scope = crate::command::resolve_fetch_scope(&ctx, false, None, Some(workspace)).expect("scope");
        let access = crate::command::access_seam(&ctx).expect("access");
        (scope, access)
    }

    fn scope_and_access(
        reg: &MemoryRegistry,
        home: &std::path::Path,
        workspace: &std::path::Path,
    ) -> (FetchScope, Arc<dyn OciAccess>) {
        scope_and_access_from(reg.clone(), home, workspace)
    }

    /// Serves a manifest whose declared layer `size` lies about the actual
    /// blob size, so the pre-download oversize gate can be exercised without
    /// streaming an actually-oversize body. Mirrors the
    /// `OversizeDescriptorMock` pattern in `install/installer.rs`.
    struct OversizeDescriptorMock {
        blob: Vec<u8>,
        declared_size: u64,
    }

    #[async_trait::async_trait]
    impl OciAccess for OversizeDescriptorMock {
        async fn resolve_digest(
            &self,
            _id: &Identifier,
            _op: Operation,
        ) -> Result<Option<crate::oci::Digest>, AccessError> {
            Ok(Some(crate::oci::Algorithm::Sha256.hash(&self.blob)))
        }

        async fn fetch_manifest(&self, _id: &PinnedIdentifier) -> Result<Option<OciManifest>, AccessError> {
            Ok(Some(OciManifest {
                media_type: None,
                artifact_type: Some("application/vnd.grimoire.skill.v1".to_string()),
                config_media_type: None,
                layers: vec![Descriptor {
                    digest: crate::oci::Algorithm::Sha256.hash(&self.blob),
                    media_type: "application/vnd.grimoire.artifact.layer.v1.tar".to_string(),
                    size: self.declared_size,
                    annotations: None,
                }],
                annotations: std::collections::BTreeMap::new(),
            }))
        }

        async fn fetch_blob(
            &self,
            _repo: &Identifier,
            _digest: &crate::oci::Digest,
            _max_bytes: u64,
        ) -> Result<Option<Vec<u8>>, AccessError> {
            unreachable!("the pre-download oversize gate must reject before any blob fetch")
        }

        async fn list_tags(&self, _id: &Identifier) -> Result<Option<Vec<String>>, AccessError> {
            Ok(None)
        }

        async fn list_catalog(&self, _registry: &str) -> Result<crate::oci::access::CatalogListing, AccessError> {
            Ok(Vec::new().into())
        }

        async fn push_blob(&self, _repo: &Identifier, bytes: &[u8]) -> Result<crate::oci::Digest, AccessError> {
            Ok(crate::oci::Algorithm::Sha256.hash(bytes))
        }

        async fn push_manifest(
            &self,
            _repo: &Identifier,
            _manifest: &OciManifest,
        ) -> Result<crate::oci::Digest, AccessError> {
            Ok(crate::oci::Algorithm::Sha256.hash(b"m"))
        }

        async fn put_tag(
            &self,
            _repo: &Identifier,
            _tag: &str,
            _digest: &crate::oci::Digest,
        ) -> Result<(), AccessError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn fetch_skill_canonical_content_and_files() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let doc = b"---\nname: demo\ndescription: d\n---\n# Demo\n";
        let blob = tar_of(&[("demo/SKILL.md", doc), ("demo/scripts/run.sh", b"echo hi\n")]);
        publish(&reg, "test.registry/acme/skills/demo:latest", "skill", &blob).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let report = fetch_with_limit(
            &scope,
            &access,
            "test.registry/acme/skills/demo:latest",
            None,
            None,
            FETCH_DOC_SIZE_LIMIT,
        )
        .await
        .expect("fetch");
        assert_eq!(report.kind, "skill");
        assert_eq!(report.name, "demo");
        assert_eq!(report.vendor, "canonical");
        assert_eq!(report.content.as_bytes(), doc);
        assert!(!report.truncated);
        assert!(report.digest.starts_with("sha256:"));
        let files: Vec<&str> = report.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(files, vec!["demo/SKILL.md", "demo/scripts/run.sh"]);
    }

    #[tokio::test]
    async fn vendor_fetch_follows_the_permission_opt_out() {
        let reg = MemoryRegistry::new();
        let doc = b"---\nname: rev\ndescription: d\ntools: Read\n---\nBody\n";
        publish(
            &reg,
            "test.registry/acme/agents/rev:latest",
            "agent",
            &tar_of(&[("rev.md", doc)]),
        )
        .await;
        let mut contents = Vec::new();
        for config in ["", "[options.vendors.opencode]\nderive_permission = false\n"] {
            let tmp = tempfile::tempdir().unwrap();
            std::fs::write(tmp.path().join("grimoire.toml"), config).unwrap();
            let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());
            let report = fetch_with_limit(
                &scope,
                &access,
                "test.registry/acme/agents/rev:latest",
                Some("opencode"),
                None,
                FETCH_DOC_SIZE_LIMIT,
            )
            .await
            .expect("fetch");
            contents.push(report.content);
        }
        assert!(
            contents[0].contains("permissions:"),
            "derives by default: {}",
            contents[0]
        );
        assert!(
            !contents[1].contains("permission"),
            "opt-out kept a block: {}",
            contents[1]
        );
    }

    #[tokio::test]
    async fn vendor_fetch_outside_a_project_follows_the_global_permission_opt_out() {
        let reg = MemoryRegistry::new();
        let doc = b"---\nname: rev\ndescription: d\ntools: Read\n---\nBody\n";
        publish(
            &reg,
            "test.registry/acme/agents/rev:latest",
            "agent",
            &tar_of(&[("rev.md", doc)]),
        )
        .await;
        let home = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        std::fs::write(
            home.path().join("grimoire.toml"),
            "[options.vendors.opencode]\nderive_permission = false\n",
        )
        .unwrap();
        let (scope, access) = scope_and_access(&reg, home.path(), workspace.path());
        assert!(
            scope.warnings.iter().any(|w| w.contains("no scope resolved")),
            "{:?}",
            scope.warnings
        );
        let report = fetch_with_limit(
            &scope,
            &access,
            "test.registry/acme/agents/rev:latest",
            Some("opencode"),
            None,
            FETCH_DOC_SIZE_LIMIT,
        )
        .await
        .expect("fetch");
        assert!(
            !report.content.contains("permission"),
            "global opt-out kept a block: {}",
            report.content
        );
    }

    #[tokio::test]
    async fn fetch_path_returns_exact_support_file() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let blob = tar_of(&[("demo/SKILL.md", b"# d\n"), ("demo/ref/notes.md", b"note body\n")]);
        publish(&reg, "test.registry/acme/skills/demo:latest", "skill", &blob).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let report = fetch_with_limit(
            &scope,
            &access,
            "test.registry/acme/skills/demo:latest",
            None,
            Some("demo/ref/notes.md"),
            FETCH_DOC_SIZE_LIMIT,
        )
        .await
        .expect("fetch path");
        assert_eq!(report.content, "note body\n");
        assert_eq!(report.path.as_deref(), Some("demo/ref/notes.md"));

        // Unknown path is a clean error naming the files listing.
        let err = fetch_with_limit(
            &scope,
            &access,
            "test.registry/acme/skills/demo:latest",
            None,
            Some("demo/absent.md"),
            FETCH_DOC_SIZE_LIMIT,
        )
        .await
        .expect_err("missing path errors");
        assert!(err.to_string().contains("files listing"));
    }

    const MOD_REF: &str = "test.registry/acme/mods/demo:latest";
    const MOD_TOML: &[u8] = b"schema = 1\nname = \"demo\"\ndescription = \"d\"\n";

    async fn publish_demo_mod(reg: &MemoryRegistry) {
        let blob = tar_of(&[
            ("demo/mod.toml", MOD_TOML),
            ("demo/claude/index.js", b"export default {};\n"),
            ("demo/opencode/index.ts", b"export default {};\n"),
        ]);
        publish(reg, MOD_REF, "mod", &blob).await;
    }

    #[tokio::test]
    async fn fetch_mod_returns_mod_toml_and_lists_files() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        publish_demo_mod(&reg).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let report = fetch_with_limit(&scope, &access, MOD_REF, None, None, FETCH_DOC_SIZE_LIMIT)
            .await
            .expect("a mod fetches");
        assert_eq!(report.kind, "mod");
        assert_eq!(report.name, "demo");
        assert_eq!(report.content.as_bytes(), MOD_TOML);
        let files: Vec<&str> = report.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            files,
            vec!["demo/claude/index.js", "demo/mod.toml", "demo/opencode/index.ts"],
            "the listing is sorted by path, as for every tar kind"
        );
    }

    #[tokio::test]
    async fn fetch_mod_path_returns_one_file_and_refuses_a_missing_one() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        publish_demo_mod(&reg).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let report = fetch_with_limit(
            &scope,
            &access,
            MOD_REF,
            None,
            Some("demo/claude/index.js"),
            FETCH_DOC_SIZE_LIMIT,
        )
        .await
        .expect("a mod file fetches");
        assert_eq!(report.content, "export default {};\n");

        let err = fetch_with_limit(
            &scope,
            &access,
            MOD_REF,
            None,
            Some("demo/absent.js"),
            FETCH_DOC_SIZE_LIMIT,
        )
        .await
        .expect_err("missing path errors");
        assert!(err.to_string().contains("files listing"));
    }

    #[tokio::test]
    async fn fetch_mod_refuses_a_vendor() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        publish_demo_mod(&reg).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let err = fetch_with_limit(&scope, &access, MOD_REF, Some("claude"), None, FETCH_DOC_SIZE_LIMIT)
            .await
            .expect_err("a vendor is refused");
        assert_eq!(
            err.to_string(),
            "mods have no vendor projection; fetch without a vendor"
        );
    }

    #[tokio::test]
    async fn fetch_description_companion_indexes_readme_lists_files_and_rejects_vendor() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let readme = b"# Repo\n\nWhat this repo ships.\n";
        let logo: &[u8] = &[0x89, 0x50, 0x4e, 0x47, 0x00, 0xff];
        let blob = tar_of(&[("README.md", readme.as_slice()), ("logo.png", logo)]);
        // A description companion: kind "desc", published to the __grimoire tag.
        publish(&reg, "test.registry/acme/skills/demo:__grimoire", "desc", &blob).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());
        let reference = "test.registry/acme/skills/demo:__grimoire";

        // Default: the README.md index, with every file listed.
        let report = fetch_with_limit(&scope, &access, reference, None, None, FETCH_DOC_SIZE_LIMIT)
            .await
            .expect("fetch desc");
        assert_eq!(report.kind, "desc", "reported kind is 'desc', not the placeholder");
        assert_eq!(report.content.as_bytes(), readme);
        let files: Vec<&str> = report.files.iter().map(|f| f.path.as_str()).collect();
        assert!(files.contains(&"README.md"), "files: {files:?}");
        assert!(files.contains(&"logo.png"), "files: {files:?}");

        // --path pulls an asset (binary → base64, same shape as a skill).
        let asset = fetch_with_limit(&scope, &access, reference, None, Some("logo.png"), FETCH_DOC_SIZE_LIMIT)
            .await
            .expect("fetch desc path");
        assert_eq!(asset.encoding.as_deref(), Some("base64"));
        assert_eq!(BASE64.decode(asset.content.as_bytes()).unwrap(), logo);

        // A description has no vendor projection.
        let err = fetch_with_limit(&scope, &access, reference, Some("claude"), None, FETCH_DOC_SIZE_LIMIT)
            .await
            .expect_err("desc + vendor must error");
        assert!(err.to_string().contains("no vendor projection"), "{err}");
    }

    #[tokio::test]
    async fn fetch_description_inlines_all_members_and_out_unpacks_the_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let readme = b"# Repo\n\nWhat this repo ships.\n";
        let logo: &[u8] = &[0x89, 0x50, 0x4e, 0x47, 0x00, 0xff];
        let blob = tar_of(&[("README.md", readme.as_slice()), ("assets/logo.png", logo)]);
        // Retarget happens off the ARTIFACT ref, so publish the companion at
        // the reserved tag in the same repo.
        publish(&reg, "test.registry/acme/skills/demo:__grimoire", "desc", &blob).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());
        let artifact_ref = "test.registry/acme/skills/demo:latest";

        let out_dir = tmp.path().join("unpacked");
        let report = fetch_description(&scope, &access, artifact_ref, Some(&out_dir))
            .await
            .expect("fetch description");

        assert_eq!(report.kind, "desc");
        assert!(
            report.reference.ends_with(":__grimoire"),
            "companion ref: {}",
            report.reference
        );
        assert!(report.digest.starts_with("sha256:"));
        // Every member inline, sorted by path: text verbatim, binary base64.
        let readme_file = report
            .files
            .iter()
            .find(|f| f.path == "README.md")
            .expect("README member");
        assert_eq!(readme_file.content.as_bytes(), readme);
        assert!(readme_file.encoding.is_none(), "text member carries no encoding");
        let logo_file = report
            .files
            .iter()
            .find(|f| f.path == "assets/logo.png")
            .expect("logo member");
        assert_eq!(logo_file.encoding.as_deref(), Some("base64"));
        assert_eq!(BASE64.decode(logo_file.content.as_bytes()).unwrap(), logo);

        // --out unpacked the tree through install's guard.
        assert_eq!(std::fs::read(out_dir.join("README.md")).unwrap(), readme);
        assert_eq!(std::fs::read(out_dir.join("assets/logo.png")).unwrap(), logo);
    }

    #[tokio::test]
    async fn fetch_description_missing_companion_classifies_not_found() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        // An artifact with no companion at the __grimoire tag.
        publish(
            &reg,
            "test.registry/acme/skills/lonely:latest",
            "skill",
            &tar_of(&[("lonely/SKILL.md", b"# x\n")]),
        )
        .await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let err = fetch_description(&scope, &access, "test.registry/acme/skills/lonely:latest", None)
            .await
            .expect_err("missing companion must error");
        assert_eq!(
            crate::error::classify_error(&err),
            crate::cli::exit_code::ExitCode::NotFound,
            "a missing companion is not-found (79), parity with grim fetch"
        );
        assert_eq!(
            err.to_string(),
            "no description is published for test.registry/acme/skills/lonely"
        );
        assert!(!err.to_string().contains("__grimoire"), "{err}");
    }

    /// The two companion misses that do not go through `fetch_description`
    /// (`--digest-only --description`, `--description --path`) read the same
    /// text and never name the reserved tag.
    #[tokio::test]
    async fn companion_misses_through_digest_only_and_path_name_no_reserved_tag() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        publish(
            &reg,
            "test.registry/acme/skills/lonely:latest",
            "skill",
            &tar_of(&[("lonely/SKILL.md", b"# x\n")]),
        )
        .await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());
        let reference = "test.registry/acme/skills/lonely:latest";

        let digest_only = fetch_outcome(
            &scope,
            &access,
            reference,
            None,
            None,
            true,
            true,
            None,
            FETCH_DOC_SIZE_LIMIT,
        )
        .await
        .expect_err("--digest-only --description on a missing companion must error");
        let with_path = fetch_outcome(
            &scope,
            &access,
            reference,
            None,
            Some("README.md"),
            true,
            false,
            None,
            FETCH_DOC_SIZE_LIMIT,
        )
        .await
        .expect_err("--description --path on a missing companion must error");

        for err in [digest_only, with_path] {
            assert_eq!(
                crate::error::classify_error(&err),
                crate::cli::exit_code::ExitCode::NotFound,
                "{err}"
            );
            assert_eq!(
                err.to_string(),
                "no description is published for test.registry/acme/skills/lonely"
            );
            assert!(!err.to_string().contains("__grimoire"), "{err}");
        }
    }

    #[tokio::test]
    async fn fetch_missing_tag_names_no_kind_and_keeps_the_source() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        publish(
            &reg,
            "test.registry/acme/skills/present:latest",
            "skill",
            &tar_of(&[("present/SKILL.md", b"# x\n")]),
        )
        .await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let err = fetch_artifact(&scope, &access, "test.registry/acme/skills/present:nope", None)
            .await
            .expect_err("a missing tag must error");
        assert_eq!(
            crate::error::classify_error(&err),
            crate::cli::exit_code::ExitCode::NotFound
        );
        assert_eq!(
            err.to_string(),
            "'present' (test.registry/acme/skills/present:nope): tag not found"
        );
    }

    #[tokio::test]
    async fn fetch_description_non_companion_manifest_classifies_data_error() {
        // W6: the reserved `__grimoire` tag resolves to a real (skill) manifest
        // rather than a `com.grimoire.kind: desc` companion — malformed external
        // data (65), the same tier as an empty companion, NOT a not-found.
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        // A genuine skill manifest published AT the reserved companion tag.
        publish(
            &reg,
            "test.registry/acme/skills/demo:__grimoire",
            "skill",
            &tar_of(&[("demo/SKILL.md", b"# x\n")]),
        )
        .await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let err = fetch_description(&scope, &access, "test.registry/acme/skills/demo:latest", None)
            .await
            .expect_err("a non-companion manifest at the reserved tag must error");
        assert_eq!(
            crate::error::classify_error(&err),
            crate::cli::exit_code::ExitCode::DataError,
            "a __grimoire tag that is not a desc companion is a data error (65)"
        );
    }

    #[tokio::test]
    async fn fetch_description_empty_companion_classifies_data_error() {
        // W6: a desc companion whose tar layer carries no entries is malformed
        // external data (65) — the unpack guard rejects an empty archive.
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        // A desc-kind manifest at the reserved tag whose tar has no members.
        publish(&reg, "test.registry/acme/skills/demo:__grimoire", "desc", &tar_of(&[])).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let err = fetch_description(&scope, &access, "test.registry/acme/skills/demo:latest", None)
            .await
            .expect_err("an empty companion must error");
        assert_eq!(
            crate::error::classify_error(&err),
            crate::cli::exit_code::ExitCode::DataError,
            "an empty companion tar is a data error (65)"
        );
    }

    #[tokio::test]
    async fn digest_only_matches_full_fetch_digest_for_artifact_and_companion() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let skill = tar_of(&[("demo/SKILL.md", b"---\nname: demo\ndescription: d\n---\n# d\n")]);
        publish(&reg, "test.registry/acme/skills/demo:latest", "skill", &skill).await;
        let companion = tar_of(&[("README.md", b"# Repo\n")]);
        publish(&reg, "test.registry/acme/skills/demo:__grimoire", "desc", &companion).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());
        let reference = "test.registry/acme/skills/demo:latest";

        // Artifact: the probe digest equals the full fetch's digest.
        let full = fetch_with_limit(&scope, &access, reference, None, None, FETCH_DOC_SIZE_LIMIT)
            .await
            .expect("full fetch");
        let probe = resolve_digest_only(&scope, &access, reference, false)
            .await
            .expect("digest probe");
        assert_eq!(probe.digest, full.digest, "artifact probe digest == full fetch digest");
        assert!(!probe.reference.ends_with(":__grimoire"));

        // Companion: the probe digest equals the description bundle's digest.
        let desc = fetch_description(&scope, &access, reference, None)
            .await
            .expect("fetch description");
        let desc_probe = resolve_digest_only(&scope, &access, reference, true)
            .await
            .expect("companion digest probe");
        assert_eq!(
            desc_probe.digest, desc.digest,
            "companion probe digest == companion fetch digest"
        );
        assert!(desc_probe.reference.ends_with(":__grimoire"));
        assert_ne!(
            probe.digest, desc_probe.digest,
            "artifact and companion are distinct manifests"
        );
    }

    #[tokio::test]
    async fn describe_hides_internal_desc_tag_from_tags_list() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        // A real artifact whose repo also carries the internal __grimoire tag.
        publish_annotated(
            &reg,
            "test.registry/acme/skills/demo:latest",
            &[(KIND_ANNOTATION, "skill")],
            &["1.0.0", "__grimoire"],
        )
        .await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let d = describe_artifact(&scope, &access, "test.registry/acme/skills/demo:latest")
            .await
            .expect("describe");
        assert!(
            !d.tags.iter().any(|t| t == "__grimoire"),
            "internal tag must be hidden from describe tags[], got {:?}",
            d.tags
        );
        assert_eq!(d.tags, vec!["1.0.0", "latest"], "only user-facing tags remain, sorted");
        assert!(
            d.has_description,
            "the __grimoire companion tag is present ⇒ has_description"
        );
    }

    #[tokio::test]
    async fn fetch_bundle_rejects_vendor_and_oversize_layer_gates() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        publish(
            &reg,
            "test.registry/acme/bundles/stack:latest",
            "bundle",
            b"{\"members\":[]}",
        )
        .await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let err = fetch_with_limit(
            &scope,
            &access,
            "test.registry/acme/bundles/stack:latest",
            Some("claude"),
            None,
            FETCH_DOC_SIZE_LIMIT,
        )
        .await
        .expect_err("bundle+vendor must error");
        assert!(err.to_string().contains("no vendor projection"));

        // Oversize skill layer: gated by the descriptor size BEFORE download.
        let big = vec![b'x'; 32];
        let blob = tar_of(&[("huge/SKILL.md", big.as_slice())]);
        publish(&reg, "test.registry/acme/skills/huge:latest", "skill", &blob).await;
        // Cap far below the blob size to trip the pre-download gate. The
        // gate now returns the same `AccessErrorKind::OversizeBlob` the
        // streamed path uses (see `fetch_pre_download_oversize_gate_classifies_as_data_error`
        // for the exit-code contract this message change enables).
        let err = fetch_artifact(&scope, &access, "test.registry/acme/skills/huge:latest", Some(8))
            .await
            .expect_err("gate");
        assert!(err.to_string().contains("size cap"));
    }

    /// A settings layer is one document for every vendor and ships no files:
    /// a vendor or a path is refused by name, and without both it prints whole.
    #[tokio::test]
    async fn fetch_settings_refuses_a_vendor_and_a_path() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let reference = "test.registry/acme/settings/team:latest";
        let layer = b"{\"claude\":{\"model\":\"opus\"},\"description\":\"d\"}\n";
        publish(&reg, reference, "settings", layer).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let vendor = fetch_with_limit(&scope, &access, reference, Some("claude"), None, FETCH_DOC_SIZE_LIMIT)
            .await
            .expect_err("a vendor is refused");
        assert_eq!(
            vendor.to_string(),
            "settings have no vendor projection; fetch without a vendor"
        );
        let path = fetch_with_limit(&scope, &access, reference, None, Some("x"), FETCH_DOC_SIZE_LIMIT)
            .await
            .expect_err("a path is refused");
        assert_eq!(path.to_string(), "settings carry no support files; omit 'path'");

        let whole = fetch_with_limit(&scope, &access, reference, None, None, FETCH_DOC_SIZE_LIMIT)
            .await
            .unwrap();
        assert_eq!(whole.content.as_bytes(), layer);
    }

    /// A settings layer keeps its own cap on the fetch path too: with no
    /// caller cap the descriptor alone refuses it before any download.
    #[tokio::test]
    async fn a_settings_layer_is_gated_at_its_own_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let oversize = crate::oci::settings::SETTINGS_LAYER_SIZE_LIMIT as usize + 1;
        let reference = "test.registry/acme/settings/big:latest";
        publish(&reg, reference, "settings", &vec![b' '; oversize]).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let err = fetch_artifact(&scope, &access, reference, None)
            .await
            .expect_err("gate");
        assert!(err.to_string().contains("size cap"), "{err:#}");
    }

    #[tokio::test]
    async fn fetch_pre_download_oversize_gate_classifies_as_data_error() {
        // Regression test for the Codex cross-model gate finding: the
        // pre-download oversize reject used to be a bare `anyhow!(...)`,
        // which `classify_error` cannot special-case, so it fell through to
        // `ExitCode::Failure` (1) — contradicting the frozen 1.0 contract
        // (`docs/src/content/docs/commands.md`, `docs/src/content/docs/json-interface.md`, the ADR)
        // that says a pre-download oversize reject exits 65 (DataError),
        // the same tier as the streamed `OversizeBlob` path and the install
        // `OversizeLayer` path. Pre-fix, this assertion would have failed:
        // `classify_error` would have returned `ExitCode::Failure`, not
        // `ExitCode::DataError`.
        let tmp = tempfile::tempdir().unwrap();
        let mock = OversizeDescriptorMock {
            blob: vec![b'x'; 32],
            // Declared size lies far above the cap below; the actual body
            // (32 bytes) never gets close to it — the mock's `fetch_blob`
            // panics if reached, proving the gate fires before any transfer.
            declared_size: 1024,
        };
        let (scope, access) = scope_and_access_from(mock, tmp.path(), tmp.path());

        let err = fetch_artifact(&scope, &access, "test.registry/acme/skills/huge2:latest", Some(8))
            .await
            .expect_err("oversize descriptor must be pre-rejected");

        assert_eq!(
            crate::error::classify_error(&err),
            crate::cli::exit_code::ExitCode::DataError,
            "pre-download oversize gate must classify as DataError (65)"
        );
    }

    #[tokio::test]
    async fn fetch_with_limit_controls_truncation() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let body = format!("---\nname: demo\ndescription: d\n---\n{}", "x".repeat(512));
        let blob = tar_of(&[("demo/SKILL.md", body.as_bytes())]);
        publish(&reg, "test.registry/acme/skills/demo:latest", "skill", &blob).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());
        let reference = "test.registry/acme/skills/demo:latest";

        // A tiny cap truncates (with the marker appended)...
        let small = fetch_with_limit(&scope, &access, reference, None, None, 64)
            .await
            .expect("fetch");
        assert!(small.truncated);
        assert!(small.content.ends_with(TRUNCATION_MARKER));

        // ...while a large cap (the CLI's blob-gate limit) returns the
        // exact bytes — truncation unreachable below the layer gate.
        let full = fetch_with_limit(&scope, &access, reference, None, None, FETCH_BLOB_SIZE_LIMIT as usize)
            .await
            .expect("fetch");
        assert!(!full.truncated);
        assert_eq!(full.content, body);
    }

    /// Push a single-layer artifact carrying `annotations`, tagged `latest`
    /// plus any `extra_tags`, so the describe read path sees a real manifest
    /// and tag list.
    async fn publish_annotated(
        reg: &MemoryRegistry,
        reference: &str,
        annotations: &[(&str, &str)],
        extra_tags: &[&str],
    ) {
        use crate::oci::access::OciAccess as _;
        let id = Identifier::parse(reference).unwrap();
        let blob = tar_of(&[("x/SKILL.md", b"# x\n")]);
        let digest = reg.push_blob(&id, &blob).await.unwrap();
        let manifest = OciManifest {
            media_type: None,
            artifact_type: None,
            config_media_type: None,
            layers: vec![Descriptor {
                digest,
                media_type: "application/vnd.grimoire.content.v1.tar".to_string(),
                size: blob.len() as u64,
                annotations: None,
            }],
            annotations: annotations
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        };
        let mdigest = reg.push_manifest(&id, &manifest).await.unwrap();
        reg.put_tag(&id, "latest", &mdigest).await.unwrap();
        for tag in extra_tags {
            reg.put_tag(&id, tag, &mdigest).await.unwrap();
        }
    }

    #[tokio::test]
    async fn describe_reports_all_curated_fields_and_sorted_tags() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        publish_annotated(
            &reg,
            "test.registry/acme/skills/demo:latest",
            &[
                (KIND_ANNOTATION, "skill"),
                ("org.opencontainers.image.title", "demo"),
                ("org.opencontainers.image.description", "Demo skill."),
                ("com.grimoire.summary", "terse blurb"),
                ("org.opencontainers.image.version", "1.2.0"),
                ("org.opencontainers.image.licenses", "Apache-2.0"),
                ("org.opencontainers.image.source", "https://github.com/acme/demo"),
                ("org.opencontainers.image.revision", "abc123-dirty"),
                ("org.opencontainers.image.created", "2026-06-29T12:00:00+00:00"),
                ("com.grimoire.keywords", "review, quality"),
                ("com.grimoire.deprecated", "use acme/demo-2"),
                ("com.grimoire.replaced-by", "ghcr.io/acme/skills/demo-2"),
            ],
            &["1.2.0", "1.0.0"],
        )
        .await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let d = describe_artifact(&scope, &access, "test.registry/acme/skills/demo:latest")
            .await
            .expect("describe");
        assert_eq!(d.kind.as_deref(), Some("skill"));
        assert_eq!(d.name, "demo");
        assert_eq!(d.title.as_deref(), Some("demo"));
        assert_eq!(d.description.as_deref(), Some("Demo skill."));
        assert_eq!(d.summary.as_deref(), Some("terse blurb"));
        assert_eq!(d.version.as_deref(), Some("1.2.0"));
        assert_eq!(d.license.as_deref(), Some("Apache-2.0"));
        assert_eq!(d.repository.as_deref(), Some("https://github.com/acme/demo"));
        assert_eq!(d.revision.as_deref(), Some("abc123-dirty"));
        assert_eq!(d.created.as_deref(), Some("2026-06-29T12:00:00+00:00"));
        assert_eq!(d.keywords, vec!["review", "quality"], "split + trimmed");
        assert_eq!(d.deprecated.as_deref(), Some("use acme/demo-2"));
        assert_eq!(d.replaced_by.as_deref(), Some("ghcr.io/acme/skills/demo-2"));
        assert_eq!(d.tags, vec!["1.0.0", "1.2.0", "latest"], "tags sorted");
        assert!(
            !d.has_description,
            "no __grimoire companion tag ⇒ has_description false"
        );
        assert!(d.digest.starts_with("sha256:"));
        // The verbatim annotation map is carried whole.
        assert_eq!(d.annotations["com.grimoire.replaced-by"], "ghcr.io/acme/skills/demo-2");
    }

    #[tokio::test]
    async fn describe_bare_foreign_manifest_nulls_kind_not_error() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        // No grimoire/OCI annotations at all — a foreign manifest.
        publish_annotated(&reg, "test.registry/acme/misc/foreign:latest", &[], &[]).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let d = describe_artifact(&scope, &access, "test.registry/acme/misc/foreign:latest")
            .await
            .expect("describe must not hard-error on a foreign manifest");
        assert!(d.kind.is_none(), "foreign manifest ⇒ null kind");
        assert!(d.title.is_none());
        assert!(d.description.is_none());
        assert!(d.summary.is_none());
        assert!(d.deprecated.is_none());
        assert!(d.replaced_by.is_none());
        assert!(d.keywords.is_empty(), "no keywords ⇒ empty array");
        assert_eq!(d.tags, vec!["latest"]);
        assert_eq!(d.name, "foreign");
    }

    #[test]
    fn cap_content_is_char_boundary_safe() {
        // A multi-byte char straddling the cap must not split.
        let mut s = "a".repeat(FETCH_DOC_SIZE_LIMIT - 1);
        s.push('€'); // 3 bytes: crosses the cap boundary
        let (capped, truncated) = cap_content(s, FETCH_DOC_SIZE_LIMIT);
        assert!(truncated);
        assert_eq!(capped.len(), FETCH_DOC_SIZE_LIMIT - 1);
        assert!(capped.chars().all(|c| c == 'a'));

        let (untouched, truncated) = cap_content("short".to_string(), FETCH_DOC_SIZE_LIMIT);
        assert!(!truncated);
        assert_eq!(untouched, "short");
    }

    #[tokio::test]
    async fn fetch_path_base64_encodes_binary_and_round_trips() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        // A non-UTF-8 (PNG-signature) support file rides the layer tree.
        let logo: &[u8] = &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0xff, 0xfe];
        let blob = tar_of(&[("demo/SKILL.md", b"# d\n"), ("demo/assets/logo.png", logo)]);
        publish(&reg, "test.registry/acme/skills/demo:latest", "skill", &blob).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let report = fetch_with_limit(
            &scope,
            &access,
            "test.registry/acme/skills/demo:latest",
            None,
            Some("demo/assets/logo.png"),
            FETCH_DOC_SIZE_LIMIT,
        )
        .await
        .expect("fetch binary path");
        assert_eq!(report.encoding.as_deref(), Some("base64"));
        assert!(!report.truncated);
        // The content is the base64 of the exact bytes and decodes back.
        assert_eq!(report.content, BASE64.encode(logo));
        assert_eq!(BASE64.decode(report.content.as_bytes()).unwrap(), logo);

        // A UTF-8 support file is unchanged (no encoding field).
        let text = fetch_with_limit(
            &scope,
            &access,
            "test.registry/acme/skills/demo:latest",
            None,
            Some("demo/SKILL.md"),
            FETCH_DOC_SIZE_LIMIT,
        )
        .await
        .expect("fetch text path");
        assert_eq!(text.content, "# d\n");
        assert!(text.encoding.is_none(), "UTF-8 content carries no encoding field");
    }

    #[test]
    fn path_content_errors_on_oversize_binary_and_keeps_text_prefix() {
        // A truncated (oversize) binary is refused — a base64 of a prefix
        // would not round-trip.
        // A leading invalid start byte with a long invalid tail (not a cut
        // multi-byte char), so it is classified as binary, not truncated text.
        let binary = TarEntryData {
            path: PathBuf::from("big.bin"),
            size: FETCH_DOC_SIZE_LIMIT as u64 * 2,
            bytes: vec![0xff, 0xfe, 0xfd, 0xfc, 0xfb, 0xfa],
            truncated: true,
        };
        let err = path_content(&binary).expect_err("oversize binary must error");
        assert!(err.to_string().contains("exceeds"), "{err}");

        // A non-truncated binary within the limit base64-encodes.
        let ok = TarEntryData {
            path: PathBuf::from("logo.png"),
            size: 3,
            bytes: vec![0x89, 0x50, 0x4e],
            truncated: false,
        };
        let (content, truncated, encoding) = path_content(&ok).expect("binary within limit");
        assert_eq!(encoding.as_deref(), Some("base64"));
        assert!(!truncated);
        assert_eq!(BASE64.decode(content.as_bytes()).unwrap(), vec![0x89, 0x50, 0x4e]);
    }

    #[test]
    fn entry_content_drops_partial_utf8_tail_only_when_truncated() {
        // Truncated entry ending mid-char: valid prefix survives.
        let mut bytes = b"ok ".to_vec();
        bytes.extend_from_slice(&"€".as_bytes()[..2]); // partial 3-byte char
        let entry = TarEntryData {
            path: PathBuf::from("doc.md"),
            size: 100,
            bytes,
            truncated: true,
        };
        let (content, truncated) = entry_content(&entry).expect("partial tail tolerated");
        assert_eq!(content, "ok ");
        assert!(truncated);

        // A genuinely binary (non-truncated) entry errors, naming grim_render.
        let binary = TarEntryData {
            path: PathBuf::from("img.png"),
            size: 4,
            bytes: vec![0x89, 0x50, 0x4e, 0x47],
            truncated: false,
        };
        let err = entry_content(&binary).expect_err("binary must error");
        assert!(err.to_string().contains("grim_render"));
    }

    // ── compressed layers ──

    const ZSTD: &str = "application/vnd.oci.image.layer.v1.tar+zstd";

    #[tokio::test]
    async fn fetch_gzip_skill_matches_the_uncompressed_fetch() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let doc = b"---\nname: demo\ndescription: d\n---\n# Demo\n";
        let tar = tar_of(&[("demo/SKILL.md", doc), ("demo/scripts/run.sh", b"echo hi\n")]);
        publish(&reg, "test.registry/acme/skills/demo:latest", "skill", &tar).await;
        publish_gzip(&reg, "test.registry/gzip/skills/demo:latest", "skill", &tar).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let fetch = |reference: &'static str| {
            let (scope, access) = (&scope, &access);
            async move {
                fetch_with_limit(scope, access, reference, None, None, FETCH_BLOB_SIZE_LIMIT as usize)
                    .await
                    .expect("fetch")
            }
        };
        let raw = fetch("test.registry/acme/skills/demo:latest").await;
        let gz = fetch("test.registry/gzip/skills/demo:latest").await;
        assert_eq!(gz.content.as_bytes(), doc);
        assert!(!gz.truncated);
        let paths = |r: &FetchReport| r.files.iter().map(|f| (f.path.clone(), f.size)).collect::<Vec<_>>();
        assert_eq!(paths(&gz), paths(&raw));
    }

    #[tokio::test]
    async fn fetch_bundle_with_a_gzip_media_type_returns_the_stored_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let stored = b"not gzip at all, a bundle layer is never decoded";
        let media_type = crate::oci::layer::TAR_GZIP_LAYER_MEDIA_TYPE;
        publish_layer(
            &reg,
            "test.registry/acme/bundles/b:latest",
            "bundle",
            stored,
            media_type,
            None,
        )
        .await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let fetched = fetch_artifact(&scope, &access, "test.registry/acme/bundles/b:latest", None)
            .await
            .expect("bundle fetch");
        assert_eq!(fetched.blob, stored);
    }

    #[tokio::test]
    async fn fetch_description_gzip_companion_matches_the_uncompressed_one() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let tar = tar_of(&[("README.md", b"# Repo\n".as_slice())]);
        publish(&reg, "test.registry/acme/skills/raw:__grimoire", "desc", &tar).await;
        publish_gzip(&reg, "test.registry/acme/skills/gz:__grimoire", "desc", &tar).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        let raw = fetch_description(&scope, &access, "test.registry/acme/skills/raw", None)
            .await
            .expect("raw");
        let gz = fetch_description(&scope, &access, "test.registry/acme/skills/gz", None)
            .await
            .expect("gzip");
        let files = |r: &DescriptionReport| {
            r.files
                .iter()
                .map(|f| (f.path.clone(), f.content.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(files(&gz), files(&raw));
        assert!(!files(&gz).is_empty());
    }

    /// A gzip layer that decodes past the 32 MiB fetch cap is a data error on
    /// both tar read paths of `grim fetch`, never a truncated payload.
    #[tokio::test]
    async fn gzip_layer_decoding_past_the_fetch_cap_is_data_error() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let big = vec![0u8; FETCH_BLOB_SIZE_LIMIT as usize];
        let tar = tar_of(&[("demo/SKILL.md", big.as_slice())]);
        let (blob, desc) = crate::oci::layer::encode_layer(&tar, crate::oci::layer::Compression::Gzip);
        assert!(blob.len() < 64 * 1024, "stored size stays far under the cap");
        for (reference, kind) in [
            ("test.registry/acme/skills/demo:latest", "skill"),
            ("test.registry/acme/skills/demo:__grimoire", "desc"),
        ] {
            publish_layer(&reg, reference, kind, &blob, &desc.media_type, desc.annotations.clone()).await;
        }
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());
        let reference = "test.registry/acme/skills/demo:latest";

        let fetched = fetch_with_limit(&scope, &access, reference, None, None, FETCH_BLOB_SIZE_LIMIT as usize)
            .await
            .expect_err("fetch past the cap");
        let companion = fetch_description(&scope, &access, reference, None)
            .await
            .expect_err("companion past the cap");
        for err in [fetched, companion] {
            assert!(
                matches!(
                    err.downcast_ref::<crate::error::Error>(),
                    Some(crate::error::Error::Layer(
                        crate::oci::layer::LayerError::DecompressedTooLarge { .. }
                    ))
                ),
                "{err:#}"
            );
            let c = crate::error::classify(&err);
            assert_eq!((c.exit, c.reason), (crate::cli::exit_code::ExitCode::DataError, None));
        }
    }

    /// A raw layer past the former 8 MiB gate fetches whole on both tar read
    /// paths of `grim fetch`: the declared size clears the pre-download gate
    /// and nothing truncates.
    #[tokio::test]
    async fn layer_past_the_former_8_mib_gate_fetches_whole() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let head = "---\nname: demo\ndescription: d.\n---\n";
        let doc = format!("{head}{}", "x".repeat(8 * 1024 * 1024 + 1 - head.len()));
        let skill = tar_of(&[("demo/SKILL.md", doc.as_bytes())]);
        let companion = tar_of(&[("README.md", doc.as_bytes())]);
        assert!(
            skill.len() as u64 > 8 * 1024 * 1024,
            "declared size passes the old gate"
        );
        publish(&reg, "test.registry/acme/skills/demo:latest", "skill", &skill).await;
        publish(&reg, "test.registry/acme/skills/demo:__grimoire", "desc", &companion).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());
        let reference = "test.registry/acme/skills/demo:latest";

        let fetched = fetch_with_limit(&scope, &access, reference, None, None, FETCH_BLOB_SIZE_LIMIT as usize)
            .await
            .expect("fetch under the 32 MiB gate");
        assert!(!fetched.truncated);
        assert_eq!(fetched.content, doc);

        let description = fetch_description(&scope, &access, reference, None)
            .await
            .expect("companion under the 32 MiB gate");
        let readme = description
            .files
            .iter()
            .find(|f| f.path == "README.md")
            .expect("README.md");
        assert_eq!(readme.content, doc);
    }

    /// Every layer refusal reaches `fetch_artifact`'s anyhow caller as
    /// `Error::Layer`, so it exits 65 rather than 1; only `+zstd` carries a reason.
    #[tokio::test]
    async fn layer_refusals_exit_65_via_fetch_artifact() {
        use crate::cli::exit_code::ExitCode;
        use crate::error::ErrorReason;
        use crate::oci::layer::{Compression, TAR_GZIP_LAYER_MEDIA_TYPE, UNCOMPRESSED_DIGEST_ANNOTATION, encode_layer};

        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let tar = tar_of(&[("demo/SKILL.md", b"# d\n")]);
        let gz = encode_layer(&tar, Compression::Gzip).0;
        let bomb = encode_layer(&vec![0u8; 64 * 1024], Compression::Gzip).0;
        let claim = |v: &str| {
            Some(BTreeMap::from([(
                UNCOMPRESSED_DIGEST_ANNOTATION.to_string(),
                v.to_string(),
            )]))
        };
        let other = crate::oci::Algorithm::Sha256.hash(b"other").to_string();
        let cases = [
            (
                "zstd",
                tar.clone(),
                ZSTD,
                None,
                Some(ErrorReason::UnsupportedLayerMediaType),
            ),
            ("toolarge", bomb, TAR_GZIP_LAYER_MEDIA_TYPE, None, None),
            ("corrupt", tar, TAR_GZIP_LAYER_MEDIA_TYPE, None, None),
            ("mismatch", gz.clone(), TAR_GZIP_LAYER_MEDIA_TYPE, claim(&other), None),
            ("malformed", gz, TAR_GZIP_LAYER_MEDIA_TYPE, claim("sha256:abc"), None),
        ];
        for (name, blob, media_type, annotations, _) in &cases {
            let reference = format!("test.registry/acme/skills/{name}:latest");
            publish_layer(&reg, &reference, "skill", blob, media_type, annotations.clone()).await;
        }
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        for (name, _, _, _, reason) in cases {
            let reference = format!("test.registry/acme/skills/{name}:latest");
            // A 4 KiB cap admits every stored blob but not the 64 KiB decode.
            let err = fetch_artifact(&scope, &access, &reference, Some(4096))
                .await
                .expect_err(name);
            assert!(
                matches!(
                    err.downcast_ref::<crate::error::Error>(),
                    Some(crate::error::Error::Layer(_))
                ),
                "{name}: {err:#}"
            );
            let c = crate::error::classify(&err);
            assert_eq!((c.exit, c.reason), (ExitCode::DataError, reason), "{name}");
            let shown = format!("{err:#}");
            assert!(
                shown.starts_with("cannot read the layer of 'test.registry/"),
                "{name}: {shown}"
            );
        }
    }

    #[tokio::test]
    async fn describe_reports_layer_compression() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let tar = tar_of(&[("demo/SKILL.md", b"# d\n")]);
        publish(&reg, "test.registry/acme/skills/raw:latest", "skill", &tar).await;
        publish_gzip(&reg, "test.registry/acme/skills/gz:latest", "skill", &tar).await;
        publish_layer(&reg, "test.registry/acme/skills/zstd:latest", "skill", &tar, ZSTD, None).await;
        let (scope, access) = scope_and_access(&reg, tmp.path(), tmp.path());

        for (name, expected) in [
            ("raw", Some(crate::oci::layer::Compression::None)),
            ("gz", Some(crate::oci::layer::Compression::Gzip)),
            ("zstd", None),
        ] {
            let d = describe_artifact(&scope, &access, &format!("test.registry/acme/skills/{name}:latest"))
                .await
                .expect("describe");
            assert_eq!(d.compression, expected, "{name}");
            let json = serde_json::to_value(&d).unwrap();
            assert!(json.get("compression").is_some(), "{name}: always serialised");
        }
    }
}
