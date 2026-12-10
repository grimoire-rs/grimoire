// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! `grim build` — validate + pack a local skill/rule, no push.
//!
//! Auto-detects the kind: a directory containing `SKILL.md` is a skill;
//! a single `.md` file is a rule (`--kind` overrides). The artifact is
//! validated against the Agent Skills standard, packed into the exact
//! uncompressed-tar layout the installer extracts, and the OCI
//! annotations are computed. Nothing is pushed — `build` is the local
//! pre-flight for `release`.

use std::path::Path;

use clap::Args;

use crate::api::build_report::BuildReport;
use crate::cli::exit_code::ExitCode;
use crate::context::Context;
use crate::oci::ArtifactKind;
use crate::oci::annotations::{
    annotations_for_agent, annotations_for_hook, annotations_for_mod, annotations_for_rule, annotations_for_settings,
    annotations_for_skill,
};
use crate::oci::bundle::BundleMember;
use crate::oci::git_provenance::{GitMode, GitProvenance};
use crate::oci::settings::SettingsDocument;
use crate::skill::local_pack::check_native_keys;
use crate::skill::rule_frontmatter::RuleFrontmatter;
use crate::skill::{
    SkillName, pack_agent_file, pack_rule_file, pack_skill_dir, validate_agent_file, validate_rule_file,
    validate_skill_dir,
};

/// The descriptor a mod directory carries; its presence makes the kind `mod`.
const MOD_MANIFEST_FILE: &str = "mod.toml";

/// `grim build` arguments.
#[derive(Debug, Args)]
pub struct BuildArgs {
    /// Path to a skill or hook directory, a rule or agent `.md` file, or a
    /// bundle, MCP server, or settings `.toml` file.
    pub path: std::path::PathBuf,

    /// Force the artifact kind instead of auto-detecting it.
    //
    // `hook` is **appended** to the accepted list, never inserted: the value set
    // is a frozen CLI surface and widening it is the additive direction
    // (Principle 9). Accepting `hook` here is what makes `grim build --kind
    // hook` reachable at all — before this, `Hook` could only arrive from a
    // registry-controlled string, which is why every pre-hook seam could treat
    // it as unreachable.
    #[arg(long, value_parser = ["skill", "rule", "agent", "bundle", "mcp", "hook", "settings", "mod"])]
    pub kind: Option<String>,

    /// Require git provenance and additionally embed the `origin` remote as
    /// `org.opencontainers.image.source`. Revision and date are derived
    /// anyway; this asserts they are available (a non-git path fails, 65) and
    /// opts into disclosing the remote URL.
    #[arg(long, overrides_with = "no_git")]
    pub git: bool,

    /// Suppress every derived provenance annotation (revision, date, and the
    /// `origin` remote). Use when the manifest must not disclose anything
    /// about where it was built.
    #[arg(long, overrides_with = "git")]
    pub no_git: bool,

    /// Metadata for annotations the artifact file does not author.
    #[command(flatten)]
    pub metadata: MetadataArgs,
}

impl BuildArgs {
    /// The provenance mode these flags select.
    pub fn git_mode(&self) -> GitMode {
        GitMode::from_flags(self.git, self.no_git)
    }
}

/// Metadata flags shared by `build`, `release`, and `publish`.
///
/// Each fills the matching annotation when the artifact file does not author
/// one. Flattened into all three arg structs so the surface is identical
/// everywhere and cannot drift; `publish.toml`'s `[metadata]` table is the
/// same set again, one tier lower.
#[derive(Debug, Default, Args)]
pub struct MetadataArgs {
    /// SPDX license expression (e.g. `Apache-2.0`) for artifacts that do not
    /// author a `license` of their own.
    #[arg(long, value_name = "SPDX")]
    pub license: Option<String>,

    /// HTTPS source-repository URL for artifacts that do not author a
    /// `repository`. Still wins over any git-derived remote.
    #[arg(long, value_name = "URL")]
    pub repository: Option<String>,

    /// Maintainer contact. Prefer a team name or alias over a personal
    /// mailbox — a manifest is readable by anyone who can pull it.
    #[arg(long, value_name = "WHO")]
    pub authors: Option<String>,

    /// Distributing organization. Defaults to the release repository's
    /// namespace.
    #[arg(long, value_name = "NAME")]
    pub vendor: Option<String>,

    /// Project home page. Defaults to the repository URL.
    #[arg(long, value_name = "URL")]
    pub url: Option<String>,

    /// Documentation URL. Defaults to `<repository>#readme`.
    #[arg(long, value_name = "URL")]
    pub documentation: Option<String>,
}

impl MetadataArgs {
    /// Rebuild the flag struct from resolved defaults — the inverse of
    /// [`Self::defaults`]. `grim publish` uses it to hand `release` an
    /// already-merged tier chain through the same field set.
    pub fn from_defaults(d: crate::oci::annotations::MetadataDefaults) -> Self {
        Self {
            license: d.license,
            repository: d.repository,
            authors: d.authors,
            vendor: d.vendor,
            url: d.homepage,
            documentation: d.documentation,
        }
    }

    /// Project into the annotation-layer defaults.
    pub fn defaults(&self) -> crate::oci::annotations::MetadataDefaults {
        crate::oci::annotations::MetadataDefaults {
            license: self.license.clone(),
            repository: self.repository.clone(),
            authors: self.authors.clone(),
            vendor: self.vendor.clone(),
            homepage: self.url.clone(),
            documentation: self.documentation.clone(),
        }
    }
}

/// The validated + packed artifact, shared by `build` and `release`.
#[derive(Debug)]
pub struct PackedArtifact {
    /// Skill or rule.
    pub kind: ArtifactKind,
    /// The artifact name (skill dir name / rule file stem).
    pub name: String,
    /// The uncompressed-tar layer bytes.
    pub tar: Vec<u8>,
    /// The OCI annotations for `version`.
    pub annotations: std::collections::BTreeMap<String, String>,
    /// The native vendor fields the artifact carries, sorted by key.
    pub native_fields: Vec<crate::install::native::NativeField>,
}

/// Detect the artifact kind from `path` and an optional `--kind`.
pub fn detect_kind(path: &Path, forced: Option<&str>) -> anyhow::Result<ArtifactKind> {
    if let Some(k) = forced {
        // The value_parser above constrains k to a known kind string;
        // from_kind_str never returns None here.
        return Ok(ArtifactKind::from_kind_str(k).unwrap_or(ArtifactKind::Rule));
    }
    if path.is_dir() && path.join("SKILL.md").is_file() {
        // Checked BEFORE the hook arm (WP-01 review B2): a skill that ships a
        // `hook.toml` — even one its `.grimignore` excludes — built as a skill
        // on every release before hooks existed, and must keep doing so
        // (Principle 9). A hook author with a stray `SKILL.md` passes
        // `--kind hook`; the reverse order would silently re-kind a shipped
        // skill with no flag that could restore it.
        Ok(ArtifactKind::Skill)
    } else if path.is_dir() && path.join(crate::oci::hook::HOOK_MANIFEST_FILE).is_file() {
        // A hook dir and a bundle `.toml` FILE cannot collide: this arm
        // requires `is_dir()`, the bundle arm requires `is_file()`.
        Ok(ArtifactKind::Hook)
    } else if path.is_dir() && path.join(MOD_MANIFEST_FILE).is_file() {
        // After `SKILL.md` and `hook.toml` were both found absent, so a shipped
        // skill or hook that also carries a `mod.toml` keeps its kind.
        Ok(ArtifactKind::Mod)
    } else if path.is_file() && path.extension().is_some_and(|e| e == "toml") {
        // A `.toml` source file lists bundle members
        // ([skills]/[rules]/[agents]/[mcp]).
        Ok(ArtifactKind::Bundle)
    } else if path.is_file() && path.extension().is_some_and(|e| e == "md") {
        Ok(ArtifactKind::Rule)
    } else {
        Err(crate::error::Error::from(crate::skill::SkillError::new(
            path,
            crate::skill::SkillErrorKind::MissingSkillMd,
        ))
        .into())
    }
}

/// Validate and pack the hook directory at `path` (C-001).
///
/// Reads `hook.toml`, runs [`crate::oci::hook::HookManifest::validate`] against
/// the directory (every `grim build` rule, exit 65 on failure), packs the whole
/// payload tree into one tar layer, and stamps
/// [`crate::oci::annotations::annotations_for_hook`].
///
/// Validation runs **before** packing, so a manifest that fails a rule never
/// produces bytes: `grim build` is the release dry run, and a packed-but-invalid
/// artifact would be a tempting thing to push by hand.
///
/// # Errors
///
/// A data error (65) when `hook.toml` is absent, does not parse, names a schema
/// version this grim does not understand, or fails any validation rule; an I/O
/// error when the directory cannot be read.
fn pack_hook_dir(
    path: &Path,
    version: &str,
    fallback_source: Option<&str>,
    git: Option<&GitProvenance>,
    defaults: &crate::oci::annotations::MetadataDefaults,
) -> anyhow::Result<PackedArtifact> {
    let manifest_path = path.join(crate::oci::hook::HOOK_MANIFEST_FILE);
    // A read failure — absent `hook.toml`, unreadable directory — is attributed
    // to the manifest path, not to the artifact directory: `grim build ./my-hook`
    // reporting "no such file: ./my-hook" would send the author looking at the
    // wrong thing.
    let source = std::fs::read_to_string(&manifest_path).map_err(|e| {
        crate::error::Error::from(crate::skill::SkillError::new(
            &manifest_path,
            crate::skill::SkillErrorKind::Io(e),
        ))
    })?;
    let manifest = super::grim(crate::oci::hook::HookManifest::from_toml_str(&source))?;
    // Validate BEFORE packing: `grim build` is the release dry run, and a
    // packed-but-invalid artifact is a tempting thing to push by hand. Every
    // `grim build` rule lives in `validate` (exit 65) — the matcher allowlist and
    // length cap, tier/event validity, unique ids, reserved client-name keys,
    // `name` == directory stem, and the reserved `bin`/`dispatch.json` names.
    super::grim(manifest.validate(path))?;
    validate_requires(path, ArtifactKind::Hook, &manifest.name, manifest.declared_requires())?;
    // The same deterministic directory packer a skill uses: a hook genuinely is
    // a payload tree in one uncompressed tar layer, keyed on the directory name,
    // and `pack_skill_dir` requires no `SKILL.md` — it walks whatever is there in
    // sorted order. A second hook-specific walker would be a second set of
    // packing bounds and a second sort order to keep byte-identical.
    // `pack_hook_payload_dir` differs only in never ignoring `hook.toml` (C-160).
    let tar = super::grim(crate::skill::skill_package::pack_hook_payload_dir(path))?;
    let annotations = annotations_for_hook(&manifest, version, fallback_source, git, defaults);
    Ok(PackedArtifact {
        kind: ArtifactKind::Hook,
        // The manifest `name`, which `validate` has just proven equal to the
        // directory stem — reporting the operation's result rather than the CLI
        // argument, and the two cannot disagree by the time we are here.
        name: manifest.name,
        tar,
        annotations,
        native_fields: Vec::new(),
    })
}

/// Validate and pack the mod directory at `path`.
///
/// Reads `mod.toml` (build mode), walks the tree under the mod caps, checks
/// the layout ([`resolve_mod_layout`]) and writes the packed `mod.toml` with
/// every served harness's resolved entry.
///
/// # Errors
///
/// A data error (65) for an unreadable or invalid `mod.toml`, a refused tree
/// or a symlink; an I/O error when the directory cannot be read.
fn pack_mod(
    path: &Path,
    version: &str,
    fallback_source: Option<&str>,
    git: Option<&GitProvenance>,
    defaults: &crate::oci::annotations::MetadataDefaults,
) -> anyhow::Result<PackedArtifact> {
    use crate::oci::mod_manifest::{MAX_MOD_TOML_BYTES, ModError, ModManifest};
    let io_error = |p: &Path, e| {
        anyhow::Error::from(crate::error::Error::from(crate::skill::SkillError::new(
            p,
            crate::skill::SkillErrorKind::Io(e),
        )))
    };
    let manifest_path = path.join(MOD_MANIFEST_FILE);
    let len = std::fs::metadata(&manifest_path)
        .map_err(|e| io_error(&manifest_path, e))?
        .len();
    if len > MAX_MOD_TOML_BYTES as u64 {
        super::grim(Err::<(), _>(ModError::TooLarge {
            len: usize::try_from(len).unwrap_or(usize::MAX),
            max: MAX_MOD_TOML_BYTES,
        }))?;
    }
    let source = std::fs::read_to_string(&manifest_path).map_err(|e| io_error(&manifest_path, e))?;
    let stem = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let manifest = super::grim(ModManifest::from_build_toml(&source, &stem))?;
    validate_requires(path, ArtifactKind::Mod, &manifest.name, manifest.declared_requires())?;

    let mut clients = Vec::new();
    let tar = super::grim(crate::skill::skill_package::pack_mod_dir(path, |rels| {
        let (entries, served) = resolve_mod_layout(&manifest, rels)?;
        check_claude_sidecar(path, &manifest)?;
        clients = served;
        manifest.to_packed_toml(&entries).map_err(|e| e.to_string())
    }))?;
    let annotations = annotations_for_mod(&manifest, &clients, version, fallback_source, git, defaults);
    Ok(PackedArtifact {
        kind: ArtifactKind::Mod,
        name: manifest.name,
        tar,
        annotations,
        native_fields: Vec::new(),
    })
}

/// Parse the Claude manifest sidecar `mod.toml` names, with the rules install applies.
fn check_claude_sidecar(path: &Path, manifest: &crate::oci::mod_manifest::ModManifest) -> Result<(), String> {
    use std::io::Read as _;
    let Some(name) = manifest.claude.as_ref().and_then(|c| c.manifest.as_deref()) else {
        return Ok(());
    };
    let file = path.join("claude").join(name);
    let mut bytes = Vec::new();
    std::fs::File::open(&file)
        .and_then(|f| {
            f.take(crate::oci::mod_manifest::MAX_MOD_LAYER_BYTES + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|e| format!("cannot read claude/{name}: {e}"))?;
    if bytes.len() as u64 > crate::oci::mod_manifest::MAX_MOD_LAYER_BYTES {
        return Err(format!("claude/{name} is larger than the mod layer cap"));
    }
    crate::oci::mod_manifest::parse_claude_manifest(&bytes)
        .map(drop)
        .map_err(|why| format!("claude/{name} {why}"))
}

/// Check a mod's file list (`/`-joined paths below the root, `mod.toml`
/// excluded) against the layer rules and resolve every served harness's entry.
///
/// Returns the harness name to entry map and the served harness names, sorted.
/// The rules mirror what install refuses, so a layer that builds also installs:
/// only `claude/` and `opencode/` at the top level (one at least), a code
/// extension on every file, portable path segments, no two paths that differ
/// only in case, and an entry that names one existing file.
///
/// # Errors
///
/// The reason the tree is refused.
fn resolve_mod_layout(
    manifest: &crate::oci::mod_manifest::ModManifest,
    rels: &[String],
) -> Result<(std::collections::BTreeMap<String, String>, Vec<String>), String> {
    use crate::oci::mod_manifest::{
        KNOWN_HARNESSES, case_insensitive_collision, code_extension, code_stem, is_opencode_entry, segment_refusal,
    };
    let sidecar = manifest
        .claude
        .as_ref()
        .and_then(|c| c.manifest.as_deref())
        .map(|name| format!("claude/{name}"));
    if let Some(rel) = &sidecar
        && !rels.contains(rel)
    {
        return Err(format!(
            "mod.toml names the Claude manifest '{rel}' but the file is missing"
        ));
    }
    let mut served: Vec<String> = Vec::new();
    for rel in rels {
        let top = rel.split('/').next().unwrap_or_default();
        if !rel.contains('/') || !KNOWN_HARNESSES.contains(&top) {
            return Err(format!(
                "'{rel}' is outside a harness directory; a mod holds mod.toml and the directories {} only",
                KNOWN_HARNESSES.join(", ")
            ));
        }
        if !served.iter().any(|s| s == top) {
            served.push(top.to_string());
        }
        for segment in rel.split('/') {
            if let Some(why) = segment_refusal(segment) {
                return Err(format!("path '{rel}' is refused: segment '{segment}': {why}"));
            }
        }
        let file = rel.rsplit('/').next().unwrap_or_default();
        if code_extension(file).is_none() && sidecar.as_ref() != Some(rel) {
            return Err(format!(
                "'{rel}' is not a code file; a harness directory holds files ending in .js .mjs .cjs .jsx .ts .mts .cts .tsx only"
            ));
        }
    }
    served.sort();
    if served.is_empty() {
        return Err(format!(
            "a mod needs at least one harness directory ({}) holding code files",
            KNOWN_HARNESSES.join(", ")
        ));
    }
    if let Some((a, b)) = case_insensitive_collision(rels.iter().map(String::as_str)) {
        return Err(format!("paths '{a}' and '{b}' differ only in case"));
    }

    // Per harness: whether mod.toml has the table, and its authored entry.
    let tables = [
        ("claude", manifest.claude.as_ref().map(|t| t.entry.as_deref())),
        ("opencode", manifest.opencode.as_ref().map(|t| t.entry.as_deref())),
    ];
    for (harness, table) in tables {
        if table.is_some() && !served.iter().any(|s| s == harness) {
            return Err(format!(
                "mod.toml has a [{harness}] table but the mod has no {harness}/ directory"
            ));
        }
    }
    let mut entries = std::collections::BTreeMap::new();
    for (harness, table) in tables {
        if !served.iter().any(|s| s == harness) {
            continue;
        }
        let prefix = format!("{harness}/");
        let entry = match table.flatten() {
            Some(entry) => entry.to_string(),
            None => {
                let mut candidates = rels
                    .iter()
                    .filter_map(|r| r.strip_prefix(&prefix))
                    .filter(|f| !f.contains('/') && code_stem(f) == Some(manifest.name.as_str()));
                match (candidates.next(), candidates.next()) {
                    (Some(only), None) => only.to_string(),
                    (None, _) => {
                        return Err(format!(
                            "{harness}/ has no entry: set entry in [{harness}] or add one top-level file named {}.<ext>",
                            manifest.name
                        ));
                    }
                    (Some(_), Some(_)) => {
                        return Err(format!(
                            "{harness}/ has several files named {}.<ext>; set entry in [{harness}]",
                            manifest.name
                        ));
                    }
                }
            }
        };
        if !rels.iter().any(|r| *r == format!("{prefix}{entry}")) {
            return Err(format!("the {harness} entry '{entry}' is not a file under {harness}/"));
        }
        // Install keeps the sidecar out of the file map, so it can never be the entry there.
        if sidecar.as_deref() == Some(format!("{prefix}{entry}").as_str()) {
            return Err(format!(
                "the {harness} entry '{entry}' is the manifest file; an entry is a code file"
            ));
        }
        if harness == "opencode" {
            let file = entry.rsplit('/').next().unwrap_or_default();
            if !is_opencode_entry(file) {
                return Err(format!("the opencode entry '{entry}' must end in .ts or .js"));
            }
            let dir = format!("{prefix}{}", entry.rsplit_once('/').map_or("", |(d, _)| d));
            let stem = code_stem(file);
            let same_stem = rels
                .iter()
                .filter(|r| {
                    r.rsplit_once('/').is_some_and(|(d, f)| {
                        d.trim_end_matches('/') == dir.trim_end_matches('/') && code_stem(f) == stem
                    })
                })
                .count();
            if same_stem > 1 {
                return Err(format!(
                    "the opencode entry '{entry}' shares its stem with another file in its directory"
                ));
            }
        }
        entries.insert(harness.to_string(), entry);
    }
    Ok((entries, served))
}

/// Validate, pack, and compute annotations for the artifact at `path`.
///
/// `version` is the release version used in the annotations (`build`
/// passes a placeholder; `release` passes the real version).
/// `fallback_source` is the release reference for the source annotation,
/// used only when the artifact has no authored `repository` URL. `git`, when
/// supplied (`--git`), adds the revision/created annotations and a source URL
/// below the authored value.
pub fn validate_and_pack(
    path: &Path,
    kind: ArtifactKind,
    version: &str,
    fallback_source: Option<&str>,
    git: Option<&GitProvenance>,
    defaults: &crate::oci::annotations::MetadataDefaults,
) -> anyhow::Result<PackedArtifact> {
    match kind {
        // C-001: a hook packs like a skill — one tar layer holding the whole
        // payload directory — and validates through `HookManifest::validate`,
        // which owns every `grim build` rule (exit 65): the matcher allowlist
        // and length cap (C-018), tier/event validity, unique ids, reserved
        // client-name keys, `name` == directory stem, and the reserved
        // `bin`/`dispatch.json` names.
        //
        // It reaches this shared validator rather than a dedicated path (the
        // shape `Bundle` and `Mcp` take) because it genuinely is a directory
        // tree in a tar layer, so `PackedArtifact` describes it exactly.
        ArtifactKind::Hook => pack_hook_dir(path, version, fallback_source, git, defaults),
        // Bundles are packed on a dedicated path (`pack_bundle`); the
        // skill/rule validator never receives one.
        ArtifactKind::Bundle => unreachable!("bundles are packed via the bundle path, not validate_and_pack"),
        // MCP descriptors ship as a JSON layer (`read_mcp_descriptor`), not
        // a tar layer; they never reach the skill/rule validator either.
        ArtifactKind::Mcp => unreachable!("mcp descriptors are packed via the mcp path, not validate_and_pack"),
        // Settings documents ship as a JSON layer too (`read_settings_source`).
        ArtifactKind::Settings => unreachable!("settings are packed via the settings path, not validate_and_pack"),
        ArtifactKind::Mod => pack_mod(path, version, fallback_source, git, defaults),
        ArtifactKind::Skill => {
            let fm = super::grim(validate_skill_dir(path))?;
            // Publish-time gate for the per-client projection: a known
            // tool-namespaced metadata key with a bad literal fails here,
            // before the artifact can reach a registry; typo-guard
            // warnings surface on stderr.
            let warnings =
                super::grim(crate::install::render::validate_namespaced_metadata(&fm).map_err(metadata_invalid(path)))?;
            for warning in warnings {
                tracing::warn!("{}: {warning}", path.display());
            }
            let native_fields = super::grim(check_native_keys(path, kind, fm.name.as_str(), &fm.metadata, None))?;
            validate_repository(path, fm.metadata.get("repository").map(String::as_str))?;
            validate_replaced_by(path, fm.metadata.get("replaced-by").map(String::as_str))?;
            refuse_repeated_requires_key(&path.join("SKILL.md"))?;
            validate_requires(
                path,
                kind,
                fm.name.as_str(),
                crate::oci::requires_decl::from_metadata(&fm.metadata),
            )?;
            let tar = super::grim(pack_skill_dir(path))?;
            let annotations = annotations_for_skill(&fm, version, fallback_source, git, defaults);
            Ok(PackedArtifact {
                kind,
                name: fm.name.to_string(),
                tar,
                annotations,
                native_fields,
            })
        }
        ArtifactKind::Rule => {
            let fm = super::grim(validate_rule_file(path))?;
            // Same gate for rules (`copilot.exclude-agent` today).
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let warnings = super::grim(
                crate::install::render::validate_rule_metadata(&fm, &stem).map_err(metadata_invalid(path)),
            )?;
            for warning in warnings {
                tracing::warn!("{}: {warning}", path.display());
            }
            let doc = std::fs::read_to_string(path).map_err(|e| {
                crate::error::Error::from(crate::skill::SkillError::new(path, crate::skill::SkillErrorKind::Io(e)))
            })?;
            let parsed = super::grim(RuleFrontmatter::parse_doc(&doc, path))?;
            // Heuristic: if the extra frontmatter keys contain both "name" and
            // "description", this file looks like an agent definition. Warn so
            // the author knows to pass `--kind agent` to publish it correctly.
            if parsed.frontmatter.extra.contains_key("name") && parsed.frontmatter.extra.contains_key("description") {
                tracing::warn!(
                    "'{}' looks like an agent definition; pass --kind agent to publish it as one",
                    path.display()
                );
            }
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "rule".to_string());
            let native_fields = super::grim(check_native_keys(path, kind, &name, &fm.metadata, None))?;
            validate_repository(
                path,
                crate::oci::annotations::string_from_extra(&fm, "repository").as_deref(),
            )?;
            validate_replaced_by(
                path,
                crate::oci::annotations::string_from_extra(&fm, "replaced-by").as_deref(),
            )?;
            refuse_repeated_requires_key(path)?;
            validate_requires(
                path,
                kind,
                &name,
                crate::oci::requires_decl::from_metadata(&fm.metadata),
            )?;
            let tar = super::grim(pack_rule_file(path))?;
            let annotations = annotations_for_rule(&name, &fm, &parsed.body, version, fallback_source, git, defaults);
            Ok(PackedArtifact {
                kind,
                name,
                tar,
                annotations,
                native_fields,
            })
        }
        ArtifactKind::Agent => {
            let fm = super::grim(validate_agent_file(path))?;
            // Same gate for agents: a bad vendor literal fails the publish.
            let warnings =
                super::grim(crate::install::render::validate_agent_metadata(&fm).map_err(metadata_invalid(path)))?;
            for warning in warnings {
                tracing::warn!("{}: {warning}", path.display());
            }
            let native_fields = super::grim(check_native_keys(
                path,
                kind,
                fm.name.as_str(),
                &fm.metadata,
                Some(&fm.extra),
            ))?;
            validate_repository(path, fm.metadata.get("repository").map(String::as_str))?;
            validate_replaced_by(path, fm.metadata.get("replaced-by").map(String::as_str))?;
            refuse_repeated_requires_key(path)?;
            validate_requires(
                path,
                kind,
                fm.name.as_str(),
                crate::oci::requires_decl::from_metadata(&fm.metadata),
            )?;
            let tar = super::grim(pack_agent_file(path))?;
            let annotations = annotations_for_agent(&fm, version, fallback_source, git, defaults);
            Ok(PackedArtifact {
                kind,
                name: fm.name.to_string(),
                tar,
                annotations,
                native_fields,
            })
        }
    }
}

/// Derive build provenance for `path` under `mode`, mapping a `--git` failure
/// to a path-attributed data error (65, via `SkillErrorKind::GitProvenance`).
///
/// Only [`GitMode::Force`] can fail: the user asked for provenance, so not
/// getting it is an error rather than a silent omission. [`GitMode::Auto`]
/// degrades to whatever is available and [`GitMode::Off`] to nothing. Shared
/// by `build` and `release` so the failure semantics are one source of truth.
pub async fn derive_git_provenance(path: &Path, mode: GitMode) -> anyhow::Result<Option<GitProvenance>> {
    GitProvenance::resolve(path, mode).await.map_err(|e| {
        anyhow::Error::from(crate::error::Error::from(crate::skill::SkillError::new(
            path,
            crate::skill::SkillErrorKind::GitProvenance(e),
        )))
    })
}

/// Wrap a metadata-validation failure as a path-attributed `SkillError`
/// (`MetadataInvalid` ⇒ DataError 65).
fn metadata_invalid<E>(path: &Path) -> impl Fn(E) -> crate::skill::SkillError + use<'_, E>
where
    E: std::error::Error + Send + Sync + 'static,
{
    move |e| crate::skill::SkillError::new(path, crate::skill::SkillErrorKind::MetadataInvalid(Box::new(e)))
}

/// Refuse an edge that names the artifact being built.
///
/// The resolver keys every node by `(kind, name)`, so an edge into the
/// declaring artifact's own key is a self-edge whatever its id says. Whether
/// an absolute id points at the same repository is only knowable against a
/// release target, so that half of the check belongs to `grim release`.
///
/// # Errors
///
/// A path-attributed `MetadataInvalid` (65) naming the offending entry.
pub fn refuse_self_reference(
    path: &Path,
    kind: ArtifactKind,
    name: &str,
    declared: &[crate::oci::bundle::BundleMember],
) -> anyhow::Result<()> {
    if declared.iter().any(|m| m.kind == kind && m.name == name) {
        let inner: Box<dyn std::error::Error + Send + Sync> =
            Box::<dyn std::error::Error + Send + Sync>::from(format!("{kind} '{name}' requires itself"));
        return Err(crate::error::Error::from(crate::skill::SkillError::new(
            path,
            crate::skill::SkillErrorKind::MetadataInvalid(inner),
        ))
        .into());
    }
    Ok(())
}

/// Offline gate for a parsed `requires` declaration: the grammar, then
/// [`refuse_self_reference`]. Both refuse 65.
/// Refuse a repeated `grim.requires.*` key in the frontmatter of `file` (65).
/// Build-time only, so installing an older package that repeats one still works.
fn refuse_repeated_requires_key(file: &Path) -> anyhow::Result<()> {
    let Ok(doc) = std::fs::read_to_string(file) else {
        return Ok(());
    };
    let Ok((yaml, _body)) = crate::skill::SkillFrontmatter::split(&doc, file) else {
        return Ok(());
    };
    super::grim(crate::oci::requires_decl::refuse_repeated_keys(&yaml).map_err(metadata_invalid(file)))
}

fn validate_requires<E>(
    path: &Path,
    kind: ArtifactKind,
    name: &str,
    declared: Result<Vec<crate::oci::bundle::BundleMember>, E>,
) -> anyhow::Result<()>
where
    E: std::error::Error + Send + Sync + 'static,
{
    let declared = super::grim(declared.map_err(metadata_invalid(path)))?;
    refuse_self_reference(path, kind, name, &declared)
}

/// Publish-time gate for an authored `repository` metadata value: present
/// but not an HTTPS URL ⇒ path-attributed DataError (65). Absent ⇒ Ok.
fn validate_repository(path: &Path, repository: Option<&str>) -> anyhow::Result<()> {
    if let Some(url) = repository {
        super::grim(crate::oci::annotations::validate_repository_url(url).map_err(metadata_invalid(path)))?;
    }
    Ok(())
}

/// Publish-time gate for an authored `replaced-by` metadata value: present
/// but not a parseable artifact reference ⇒ path-attributed DataError (65).
/// Absent or whitespace-only ⇒ Ok. Mirrors [`validate_repository`] so a bad
/// successor reference can never reach a registry.
fn validate_replaced_by(path: &Path, replaced_by: Option<&str>) -> anyhow::Result<()> {
    if let Some(value) = replaced_by.map(str::trim).filter(|v| !v.is_empty()) {
        super::grim(
            crate::oci::Identifier::parse(value)
                .map(|_| ())
                .map_err(metadata_invalid(path)),
        )?;
    }
    Ok(())
}

/// Whether a TOML document is shaped like a `grim publish` manifest
/// rather than a bundle: a publish manifest carries a top-level
/// `registry` string key, which no bundle source file has (ADR D7
/// disambiguation guard, `adr_grim_publish.md`).
fn looks_like_publish_manifest(content: &str) -> bool {
    // Cheap parse: check for a top-level `registry` string key without
    // loading the full manifest schema. A bundle source file never carries
    // a `registry` key at the top level; a publish manifest requires it.
    let Ok(val) = toml::from_str::<toml::Value>(content) else {
        return false;
    };
    val.get("registry").is_some_and(|v| v.as_str().is_some())
}

/// Parse a bundle source file (a `grimoire.toml`-shaped document whose
/// `[skills]`/`[rules]` tables are the members, with optional top-level
/// `summary`/`keywords`/`description`) into its name, member list, and
/// catalog metadata. The bundle name is the file stem.
///
/// # Errors
///
/// A config parse/validation failure (78/79/74) or an I/O error.
pub fn read_bundle_members(
    path: &Path,
) -> anyhow::Result<(
    String,
    Vec<crate::oci::bundle::BundleMember>,
    crate::config::project_config::BundleMetadata,
)> {
    use crate::oci::bundle::BundleMember;

    let content = std::fs::read_to_string(path).map_err(|e| {
        crate::error::Error::from(crate::skill::SkillError::new(path, crate::skill::SkillErrorKind::Io(e)))
    })?;
    // D7 guard: a TOML with a top-level `registry` key is shaped like a
    // `grim publish` manifest, not a bundle source file. Emit a friendly
    // hint before the bundle parse produces a cryptic type-mismatch error.
    if looks_like_publish_manifest(&content) {
        let inner: Box<dyn std::error::Error + Send + Sync> =
            Box::<dyn std::error::Error + Send + Sync>::from(format!(
                "'{}' looks like a publish manifest (has a top-level 'registry' key); \
                 use `grim publish` to publish from a manifest",
                path.display()
            ));
        return Err(anyhow::Error::from(crate::error::Error::from(
            crate::skill::SkillError::new(path, crate::skill::SkillErrorKind::MetadataInvalid(inner)),
        )));
    }
    // Same guard for the other `.toml`-shaped artifact: a `[server]` table
    // marks an MCP descriptor, which needs `--kind mcp` (mirrors the
    // agent-shaped-rule nudge — `.toml` stays bundle by shape).
    if toml::from_str::<toml::Value>(&content).is_ok_and(|v| v.get("server").is_some()) {
        let inner: Box<dyn std::error::Error + Send + Sync> =
            Box::<dyn std::error::Error + Send + Sync>::from(format!(
                "'{}' looks like an MCP server descriptor (has a [server] table); pass --kind mcp to publish it as one",
                path.display()
            ));
        return Err(anyhow::Error::from(crate::error::Error::from(
            crate::skill::SkillError::new(path, crate::skill::SkillErrorKind::MetadataInvalid(inner)),
        )));
    }
    let source = super::grim(crate::config::project_config::BundleSource::from_toml_str(&content))?;
    // Same publish-time gate as skills/rules/agents: a non-HTTPS authored
    // repository (and an unparseable `replaced-by`) hard-fail before
    // anything can reach a registry.
    validate_repository(path, source.metadata.repository.as_deref())?;
    validate_replaced_by(path, source.metadata.replaced_by.as_deref())?;

    let mut members = Vec::new();
    for (name, id) in &source.skills {
        members.push(BundleMember {
            kind: ArtifactKind::Skill,
            name: name.clone(),
            id: id.to_string(),
        });
    }
    for (name, id) in &source.rules {
        members.push(BundleMember {
            kind: ArtifactKind::Rule,
            name: name.clone(),
            id: id.to_string(),
        });
    }
    for (name, id) in &source.agents {
        members.push(BundleMember {
            kind: ArtifactKind::Agent,
            name: name.clone(),
            id: id.to_string(),
        });
    }
    // A hook is a first-class bundle member: the resolver expands it, the lock
    // holds it in `[[hook]]`, `effective_set` lists `(Hook, set.hooks)`, and
    // `bundle_members_lock` projects it. Only the authoring side was missing,
    // which is why a `[hooks]` table used to be a hard config error (78).
    //
    // Push order is irrelevant to the wire bytes — `BundleManifest::new` sorts
    // by `(kind, name)` — so this loop's position is readability only, and an
    // unchanged bundle's layer digest cannot move. The same holds for `[mcp]`.
    for (name, id) in &source.hooks {
        members.push(BundleMember {
            kind: ArtifactKind::Hook,
            name: name.clone(),
            id: id.to_string(),
        });
    }
    for (name, id) in &source.mcp {
        members.push(BundleMember {
            kind: ArtifactKind::Mcp,
            name: name.clone(),
            id: id.to_string(),
        });
    }
    // A bundle may group another bundle; the resolver expands it.
    for (name, id) in &source.bundles {
        members.push(BundleMember {
            kind: ArtifactKind::Bundle,
            name: name.clone(),
            id: id.to_string(),
        });
    }
    for (name, id) in &source.settings {
        members.push(BundleMember {
            kind: ArtifactKind::Settings,
            name: name.clone(),
            id: id.to_string(),
        });
    }
    for (name, id) in &source.mods {
        members.push(BundleMember {
            kind: ArtifactKind::Mod,
            name: name.clone(),
            id: id.to_string(),
        });
    }

    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "bundle".to_string());
    refuse_self_reference(path, ArtifactKind::Bundle, &name, &members)?;
    Ok((name, members, source.metadata))
}

/// Parse + validate an MCP descriptor source file (`mcp/<name>.toml`).
/// The descriptor name is the file stem.
///
/// # Errors
///
/// A parse/validation failure as a path-attributed `SkillError`
/// (`MetadataInvalid` ⇒ DataError 65) or an I/O error.
pub fn read_mcp_descriptor(path: &Path) -> anyhow::Result<(String, crate::oci::mcp::McpDescriptor)> {
    let (name, descriptor, _requires) = read_mcp_source(path)?;
    Ok((name, descriptor))
}

/// [`read_mcp_descriptor`] plus the validated `[requires.*]` declaration,
/// sorted by `(kind, name)`. A self-reference refuses 65.
///
/// # Errors
///
/// As [`read_mcp_descriptor`], plus a malformed or self-referencing
/// declaration.
pub fn read_mcp_source(
    path: &Path,
) -> anyhow::Result<(
    String,
    crate::oci::mcp::McpDescriptor,
    Vec<crate::oci::bundle::BundleMember>,
)> {
    let content = std::fs::read_to_string(path).map_err(|e| {
        crate::error::Error::from(crate::skill::SkillError::new(path, crate::skill::SkillErrorKind::Io(e)))
    })?;
    let (descriptor, requires) = super::grim(
        crate::oci::mcp::McpDescriptor::from_toml_str_with_requires(&content).map_err(metadata_invalid(path)),
    )?;
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mcp".to_string());
    refuse_self_reference(path, ArtifactKind::Mcp, &name, &requires)?;
    Ok((name, descriptor, requires))
}

/// Parse + validate a settings source file (`settings/<name>.toml`), splitting
/// off its `[requires.*]` declaration, sorted by `(kind, name)`. The artifact
/// name is the file stem.
///
/// # Errors
///
/// A path-attributed `SkillError` (65): a document the author gate refuses, a
/// stem `grim add` would refuse, a bad `replaced-by`, or a self-reference. An
/// unreadable file is an I/O error.
pub fn read_settings_source(path: &Path) -> anyhow::Result<(String, SettingsDocument, Vec<BundleMember>)> {
    let content = std::fs::read_to_string(path).map_err(|e| {
        crate::error::Error::from(crate::skill::SkillError::new(path, crate::skill::SkillErrorKind::Io(e)))
    })?;
    let (document, requires) =
        super::grim(SettingsDocument::from_toml_str_with_requires(&content).map_err(metadata_invalid(path)))?;
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    super::grim(
        SkillName::parse(&name)
            .map_err(|e| crate::skill::SkillError::new(path, crate::skill::SkillErrorKind::NameInvalid(e))),
    )?;
    validate_replaced_by(path, document.replaced_by.as_deref())?;
    refuse_self_reference(path, ArtifactKind::Settings, &name, &requires)?;
    Ok((name, document, requires))
}

/// The canonical JSON layer of a document read from `path`.
///
/// # Errors
///
/// A document past the layer cap, as a path-attributed `SkillError` (65).
pub fn settings_layer(path: &Path, document: &SettingsDocument) -> anyhow::Result<Vec<u8>> {
    super::grim(document.to_layer_bytes().map_err(metadata_invalid(path)))
}

/// Run `grim build`.
///
/// # Errors
///
/// A validation / packaging failure surfaces as a `SkillError`
/// (DataError 65) or an I/O error (74).
pub async fn run(_ctx: &Context, args: &BuildArgs) -> anyhow::Result<(BuildReport, ExitCode)> {
    let kind = detect_kind(&args.path, args.kind.as_deref())?;

    if kind == ArtifactKind::Bundle {
        // A bundle build emits no annotations, but the `--git` "never a silent
        // skip" contract still applies: a non-git path with `--git` fails (65).
        derive_git_provenance(&args.path, args.git_mode()).await?;
        let (name, members, _metadata) = read_bundle_members(&args.path)?;
        let manifest = crate::oci::bundle::BundleManifest::new(members);
        let layer = manifest
            .to_layer_bytes()
            .map_err(|e| anyhow::anyhow!("failed to serialize bundle layer: {e}"))?;
        let layer_digest = crate::oci::Algorithm::Sha256.hash(&layer).to_string();
        // Member count stands in for the annotation count in the report.
        let report = BuildReport::new(kind, name, args.path.clone(), layer_digest, manifest.members.len());
        return Ok((report, ExitCode::Success));
    }

    if kind == ArtifactKind::Mcp {
        let git = derive_git_provenance(&args.path, args.git_mode()).await?;
        let (name, descriptor) = read_mcp_descriptor(&args.path)?;
        let layer = super::grim(descriptor.to_layer_bytes().map_err(|e| {
            crate::skill::SkillError::new(&args.path, crate::skill::SkillErrorKind::MetadataInvalid(Box::new(e)))
        }))?;
        let layer_digest = crate::oci::Algorithm::Sha256.hash(&layer).to_string();
        let annotations = crate::oci::annotations::annotations_for_mcp(
            &name,
            &descriptor,
            "0.0.0-build",
            None,
            git.as_ref(),
            &args.metadata.defaults(),
        );
        let report = BuildReport::new(kind, name, args.path.clone(), layer_digest, annotations.len());
        return Ok((report, ExitCode::Success));
    }

    if kind == ArtifactKind::Settings {
        let git = derive_git_provenance(&args.path, args.git_mode()).await?;
        let (name, document, _requires) = read_settings_source(&args.path)?;
        let layer = settings_layer(&args.path, &document)?;
        let layer_digest = crate::oci::Algorithm::Sha256.hash(&layer).to_string();
        let annotations = annotations_for_settings(
            &name,
            &document,
            "0.0.0-build",
            None,
            git.as_ref(),
            &args.metadata.defaults(),
        );
        let report = BuildReport::new(kind, name, args.path.clone(), layer_digest, annotations.len());
        return Ok((report, ExitCode::Success));
    }

    // `build` is a local pre-flight: the version is a placeholder, no
    // source — `release` recomputes annotations with the real version.
    // `--git` is honored here too so the preflight reflects the published
    // annotation set (and fails early on a non-git path).
    let git = derive_git_provenance(&args.path, args.git_mode()).await?;
    let packed = validate_and_pack(
        &args.path,
        kind,
        "0.0.0-build",
        None,
        git.as_ref(),
        &args.metadata.defaults(),
    )?;
    let layer_digest = crate::oci::Algorithm::Sha256.hash(&packed.tar).to_string();
    let report = BuildReport::new(
        packed.kind,
        packed.name,
        args.path.clone(),
        layer_digest,
        packed.annotations.len(),
    )
    .with_native_fields(packed.native_fields);
    Ok((report, ExitCode::Success))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, body: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    #[test]
    fn detect_kind_skill_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("code-review");
        write(&dir.join("SKILL.md"), "---\nname: code-review\ndescription: d\n---\n");
        assert_eq!(detect_kind(&dir, None).unwrap(), ArtifactKind::Skill);
        assert_eq!(detect_kind(&dir, Some("rule")).unwrap(), ArtifactKind::Rule);
    }

    #[test]
    fn a_settings_source_is_named_after_its_stem_and_keeps_its_requires() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("team-defaults.toml");
        write(&f, "description = \"d\"\n[requires.skills]\ns = \"ghcr.io/acme/s:1\"\n");
        let (name, document, requires) = read_settings_source(&f).unwrap();
        assert_eq!(name, "team-defaults");
        assert_eq!(document.description, "d");
        assert_eq!(
            requires,
            vec![BundleMember {
                kind: ArtifactKind::Skill,
                name: "s".into(),
                id: "ghcr.io/acme/s:1".into(),
            }]
        );
        assert!(!settings_layer(&f, &document).unwrap().is_empty());
    }

    #[test]
    fn a_settings_stem_outside_the_binding_grammar_exits_65() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("Team_Defaults.toml");
        write(&f, "description = \"d\"\n");
        let err = read_settings_source(&f).unwrap_err();
        assert_eq!(
            crate::error::classify_error(&err),
            crate::cli::exit_code::ExitCode::DataError
        );
        assert!(err.to_string().contains("Team_Defaults"), "{err:#}");
    }

    #[test]
    fn an_oversized_settings_layer_exits_65_naming_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("big.toml");
        write(&f, "description = \"d\"\n");
        let (_, mut document, _) = read_settings_source(&f).unwrap();
        document.description = "x".repeat(70_000);
        let err = settings_layer(&f, &document).unwrap_err();
        assert_eq!(
            crate::error::classify_error(&err),
            crate::cli::exit_code::ExitCode::DataError
        );
        assert!(format!("{err:#}").contains("big.toml"), "{err:#}");
    }

    #[test]
    fn read_bundle_members_keeps_a_nested_bundle_member_and_refuses_self() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("outer.toml");
        write(&f, "[bundles]\ninner = \"ghcr.io/acme/bundles/inner:1\"\n");
        let (_, members, _) = read_bundle_members(&f).unwrap();
        assert_eq!(
            members,
            vec![crate::oci::bundle::BundleMember {
                kind: ArtifactKind::Bundle,
                name: "inner".into(),
                id: "ghcr.io/acme/bundles/inner:1".into(),
            }]
        );
        let own = tmp.path().join("own.toml");
        write(&own, "[bundles]\nown = \"./own:1\"\n");
        assert!(read_bundle_members(&own).is_err());
    }

    #[test]
    fn read_mcp_source_splits_requires_and_leaves_descriptor_bytes_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let base = "description = \"d\"\n[server]\ntransport = \"stdio\"\ncommand = \"grim\"\n";
        let plain = tmp.path().join("plain.toml");
        let declared = tmp.path().join("declared.toml");
        write(&plain, base);
        write(
            &declared,
            &format!("{base}\n[requires.skills]\nhelper = \"ghcr.io/acme/helper:1\"\n"),
        );
        let (_, a, none) = read_mcp_source(&plain).unwrap();
        let (_, b, some) = read_mcp_source(&declared).unwrap();
        assert!(none.is_empty());
        assert_eq!(some.len(), 1);
        assert_eq!(a.to_layer_bytes().unwrap(), b.to_layer_bytes().unwrap());
    }

    #[test]
    fn read_bundle_members_covers_every_member_table() {
        // Regression: the [agents] table was parsed by BundleSource but
        // silently dropped here — an authored bundle published without its
        // agent members. `[hooks]` and `[mcp]` were the same shape one step
        // earlier: `[hooks]` was parsed but dropped here, and `[mcp]` did not
        // exist at all, so a descriptor could not be bundled even though every
        // consumer treats an mcp member as first-class.
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("stack.toml");
        write(
            &f,
            "[skills]\ncr = \"ghcr.io/acme/cr:1\"\n\n[rules]\nrs = \"ghcr.io/acme/rs:1\"\n\n\
             [agents]\nrv = \"ghcr.io/acme/rv:1\"\n\n[hooks]\ngd = \"ghcr.io/acme/gd:1\"\n\n\
             [mcp]\nsrv = \"ghcr.io/acme/mcp/srv:1\"\n",
        );
        let (name, members, _meta) = read_bundle_members(&f).unwrap();
        assert_eq!(name, "stack");
        let kinds: Vec<(ArtifactKind, &str)> = members.iter().map(|m| (m.kind, m.name.as_str())).collect();
        assert_eq!(
            kinds,
            vec![
                (ArtifactKind::Skill, "cr"),
                (ArtifactKind::Rule, "rs"),
                (ArtifactKind::Agent, "rv"),
                (ArtifactKind::Hook, "gd"),
                (ArtifactKind::Mcp, "srv"),
            ],
            "every member table maps onto the wire, agents, hooks and mcp included"
        );
    }

    #[test]
    fn read_bundle_members_appends_a_settings_member_to_every_older_kind() {
        let tmp = tempfile::tempdir().unwrap();
        let shipped = "[skills]\ncr = \"ghcr.io/acme/cr:1\"\n\n[mcp]\nsrv = \"ghcr.io/acme/srv:1\"\n\n[hooks]\ngd = \"ghcr.io/acme/gd:1\"\n";
        let before = tmp.path().join("before.toml");
        write(&before, shipped);
        let after = tmp.path().join("after.toml");
        write(
            &after,
            &format!("[settings]\nteam = \"ghcr.io/acme/team:1\"\n\n{shipped}"),
        );

        let sorted = |path: &std::path::Path| {
            let (_, members, _) = read_bundle_members(path).unwrap();
            crate::oci::bundle::BundleManifest::new(members).members
        };
        let shipped_members = sorted(&before);
        let members = sorted(&after);

        assert_eq!(members[..shipped_members.len()], shipped_members[..]);
        assert_eq!(members.len(), shipped_members.len() + 1);
        let last = members.last().unwrap();
        assert_eq!(last.kind, ArtifactKind::Settings);
        assert_eq!((last.name.as_str(), last.id.as_str()), ("team", "ghcr.io/acme/team:1"));
    }

    #[test]
    fn read_bundle_members_resolves_a_mods_table_and_sorts_it_last() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("b.toml");
        write(
            &src,
            "[mods]\nband = \"ghcr.io/acme/band:1\"\n\n[settings]\nteam = \"ghcr.io/acme/team:1\"\n\n[skills]\ncr = \"ghcr.io/acme/cr:1\"\n",
        );
        let (_, members, _) = read_bundle_members(&src).unwrap();
        let sorted = crate::oci::bundle::BundleManifest::new(members).members;
        assert_eq!(sorted.last().unwrap().kind, ArtifactKind::Mod);
        assert_eq!(sorted.len(), 3);
    }

    #[test]
    fn read_bundle_members_hook_member_is_deterministic_and_leaves_others_byte_identical() {
        // Two Principle-9 obligations in one test. (a) A re-read of the same
        // source produces byte-identical layer bytes, so a re-build of an
        // unchanged bundle keeps its digest. (b) Adding a `[hooks]` table
        // APPENDS to the layer: the pre-hook members keep their exact relative
        // order and bytes, because `ArtifactKind::Hook` sorts after them and
        // `BundleManifest::new` sorts by its derived `Ord`. If someone reorders
        // that enum, this test is what fails.
        let tmp = tempfile::tempdir().unwrap();
        let legacy_toml = "[skills]\ncr = \"ghcr.io/acme/cr:1\"\n\n[rules]\nrs = \"ghcr.io/acme/rs:1\"\n\n[agents]\nrv = \"ghcr.io/acme/rv:1\"\n";
        let legacy = tmp.path().join("legacy.toml");
        write(&legacy, legacy_toml);
        let withhook = tmp.path().join("withhook.toml");
        write(
            &withhook,
            &format!("{legacy_toml}\n[hooks]\ngd = \"ghcr.io/acme/gd:1\"\n"),
        );

        let bytes_of = |p: &std::path::Path| {
            let (_, members, _) = read_bundle_members(p).unwrap();
            crate::oci::bundle::BundleManifest::new(members)
                .to_layer_bytes()
                .unwrap()
        };

        assert_eq!(
            bytes_of(&legacy),
            bytes_of(&legacy),
            "a re-build must be byte-identical"
        );

        let legacy_bytes = bytes_of(&legacy);
        let hook_bytes = bytes_of(&withhook);
        assert_ne!(legacy_bytes, hook_bytes, "the hook member must reach the wire");
        // The legacy layer minus its closing `]\n}\n` is the prefix of the new
        // one: proof the hook was appended rather than interleaved.
        let (_, legacy_members, _) = read_bundle_members(&legacy).unwrap();
        let (_, hook_members, _) = read_bundle_members(&withhook).unwrap();
        let sorted = |m: Vec<crate::oci::bundle::BundleMember>| crate::oci::bundle::BundleManifest::new(m).members;
        let legacy_sorted = sorted(legacy_members);
        let hook_sorted = sorted(hook_members);
        assert_eq!(
            hook_sorted[..legacy_sorted.len()],
            legacy_sorted[..],
            "adding a hook member must not reorder the pre-hook members"
        );
        assert_eq!(
            hook_sorted.last().map(|m| m.kind),
            Some(ArtifactKind::Hook),
            "a hook member sorts last, so it appends to the layer"
        );
    }

    #[test]
    fn detect_kind_prefers_skill_md_over_hook_toml() {
        // WP-01 review B2: a skill dir carrying a `hook.toml` stays a skill,
        // exactly as it did before the hook kind existed.
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hookish");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "---\nname: hookish\n---\n").unwrap();
        std::fs::write(dir.join(crate::oci::hook::HOOK_MANIFEST_FILE), "command = \"x\"\n").unwrap();
        assert_eq!(detect_kind(&dir, None).unwrap(), ArtifactKind::Skill);
        assert_eq!(
            detect_kind(&dir, Some("hook")).unwrap(),
            ArtifactKind::Hook,
            "--kind hook still wins"
        );
        std::fs::remove_file(dir.join("SKILL.md")).unwrap();
        assert_eq!(
            detect_kind(&dir, None).unwrap(),
            ArtifactKind::Hook,
            "hook.toml alone is a hook"
        );
    }

    #[test]
    fn detect_kind_rule_file() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("rust-style.md");
        write(&f, "# rule\n");
        assert_eq!(detect_kind(&f, None).unwrap(), ArtifactKind::Rule);
    }

    #[test]
    fn detect_kind_rejects_unknown() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("notes.txt");
        write(&f, "x");
        assert!(detect_kind(&f, None).is_err());
    }

    #[test]
    fn validate_and_pack_skill_round_trips() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("code-review");
        write(
            &dir.join("SKILL.md"),
            "---\nname: code-review\ndescription: Review code.\nmetadata:\n  keywords: a,b\n---\n# Body\n",
        );
        let packed = validate_and_pack(
            &dir,
            ArtifactKind::Skill,
            "1.2.3",
            Some("src"),
            None,
            &Default::default(),
        )
        .unwrap();
        assert_eq!(packed.name, "code-review");
        assert!(!packed.tar.is_empty());
        assert_eq!(packed.annotations["org.opencontainers.image.version"], "1.2.3");
        assert_eq!(packed.annotations["org.opencontainers.image.title"], "code-review");
        // The kind rides on the OCI artifactType AND is mirrored into the
        // `com.grimoire.kind` annotation (`adr_oci_empty_config_compat.md`).
        assert_eq!(packed.annotations["com.grimoire.kind"], "skill");
    }

    #[test]
    fn validate_and_pack_bad_skill_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("code-review");
        write(&dir.join("SKILL.md"), "---\nname: wrong-name\ndescription: d\n---\n");
        assert!(validate_and_pack(&dir, ArtifactKind::Skill, "1.0.0", None, None, &Default::default()).is_err());
    }

    #[test]
    fn validate_and_pack_rejects_bad_namespaced_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("s");
        write(
            &dir.join("SKILL.md"),
            "---\nname: s\ndescription: d\nmetadata:\n  claude.user-invocable: \"maybe\"\n---\n",
        );
        let err = validate_and_pack(&dir, ArtifactKind::Skill, "1.0.0", None, None, &Default::default()).unwrap_err();
        assert_eq!(crate::error::classify_error(&err), ExitCode::DataError);
        assert!(format!("{err:#}").contains("claude.user-invocable"), "{err:#}");
    }

    #[test]
    fn validate_and_pack_rejects_non_https_repository() {
        // Skill: authored via the metadata map.
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("s");
        write(
            &dir.join("SKILL.md"),
            "---\nname: s\ndescription: d\nmetadata:\n  repository: git@github.com:acme/s.git\n---\n",
        );
        let err = validate_and_pack(&dir, ArtifactKind::Skill, "1.0.0", None, None, &Default::default()).unwrap_err();
        assert_eq!(crate::error::classify_error(&err), ExitCode::DataError);
        assert!(format!("{err:#}").contains("expected an https:// URL"), "{err:#}");

        // Rule: authored as a top-level frontmatter key.
        let f = tmp.path().join("r.md");
        write(
            &f,
            "---\npaths: [\"a\"]\nrepository: http://github.com/acme/r\n---\nbody\n",
        );
        let err = validate_and_pack(&f, ArtifactKind::Rule, "1.0.0", None, None, &Default::default()).unwrap_err();
        assert_eq!(crate::error::classify_error(&err), ExitCode::DataError);

        // Agent: authored via the metadata map.
        let a = tmp.path().join("rv.md");
        write(
            &a,
            "---\nname: rv\ndescription: d\nmetadata:\n  repository: ssh://git@x/y\n---\nbody\n",
        );
        let err = validate_and_pack(&a, ArtifactKind::Agent, "1.0.0", None, None, &Default::default()).unwrap_err();
        assert_eq!(crate::error::classify_error(&err), ExitCode::DataError);
    }

    #[test]
    fn validate_and_pack_accepts_https_repository() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("s");
        write(
            &dir.join("SKILL.md"),
            "---\nname: s\ndescription: d\nmetadata:\n  repository: https://github.com/acme/s\n---\n",
        );
        let packed = validate_and_pack(
            &dir,
            ArtifactKind::Skill,
            "1.0.0",
            Some("ghcr.io/acme/s"),
            None,
            &Default::default(),
        )
        .unwrap();
        assert_eq!(
            packed.annotations["org.opencontainers.image.source"],
            "https://github.com/acme/s"
        );
    }

    #[test]
    fn validate_and_pack_rejects_unparseable_replaced_by() {
        // A `replaced-by` value that does not parse as an artifact reference
        // hard-fails the build (65) before anything reaches a registry.
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("s");
        write(
            &dir.join("SKILL.md"),
            "---\nname: s\ndescription: d\nmetadata:\n  replaced-by: \"not a valid ref\"\n---\n",
        );
        let err = validate_and_pack(&dir, ArtifactKind::Skill, "1.0.0", None, None, &Default::default()).unwrap_err();
        assert_eq!(crate::error::classify_error(&err), ExitCode::DataError);

        // A well-formed fully-qualified reference is accepted and emitted.
        let ok = tmp.path().join("s2");
        write(
            &ok.join("SKILL.md"),
            "---\nname: s2\ndescription: d\nmetadata:\n  replaced-by: ghcr.io/acme/skills/s3\n---\n",
        );
        let packed = validate_and_pack(&ok, ArtifactKind::Skill, "1.0.0", None, None, &Default::default()).unwrap();
        assert_eq!(
            packed.annotations[crate::oci::annotations::REPLACED_BY_ANNOTATION],
            "ghcr.io/acme/skills/s3"
        );
    }

    #[test]
    fn read_bundle_members_rejects_unparseable_replaced_by() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("stack.toml");
        write(
            &f,
            "replaced-by = \"not a valid ref\"\n\n[skills]\ncr = \"ghcr.io/acme/cr:1\"\n",
        );
        let err = read_bundle_members(&f).unwrap_err();
        assert_eq!(crate::error::classify_error(&err), ExitCode::DataError);
    }

    #[test]
    fn read_bundle_members_rejects_non_https_repository() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("stack.toml");
        write(
            &f,
            "repository = \"git@github.com:acme/stack.git\"\n\n[skills]\ncr = \"ghcr.io/acme/cr:1\"\n",
        );
        let err = read_bundle_members(&f).unwrap_err();
        assert_eq!(crate::error::classify_error(&err), ExitCode::DataError);
        assert!(format!("{err:#}").contains("expected an https:// URL"), "{err:#}");
    }

    #[test]
    fn validate_and_pack_rejects_bad_rule_exclude_agent() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("r.md");
        write(
            &f,
            "---\npaths: [\"a\"]\nmetadata:\n  copilot.exclude-agent: everything\n---\nbody\n",
        );
        let err = validate_and_pack(&f, ArtifactKind::Rule, "1.0.0", None, None, &Default::default()).unwrap_err();
        assert_eq!(crate::error::classify_error(&err), ExitCode::DataError);
        assert!(format!("{err:#}").contains("copilot.exclude-agent"), "{err:#}");
    }

    #[test]
    fn validate_and_pack_agent_round_trips() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("code-reviewer.md");
        write(
            &f,
            "---\nname: code-reviewer\ndescription: Reviews diffs.\n---\nYou are a code reviewer.\n",
        );
        let packed = validate_and_pack(
            &f,
            ArtifactKind::Agent,
            "1.0.0",
            Some("acme/code-reviewer"),
            None,
            &Default::default(),
        )
        .unwrap();
        assert_eq!(packed.kind, ArtifactKind::Agent);
        assert_eq!(packed.name, "code-reviewer");
        assert!(!packed.tar.is_empty());
        assert_eq!(packed.annotations["org.opencontainers.image.version"], "1.0.0");
        assert_eq!(packed.annotations["org.opencontainers.image.title"], "code-reviewer");
        assert_eq!(
            packed.annotations["org.opencontainers.image.source"],
            "acme/code-reviewer"
        );
    }

    #[test]
    fn agent_shaped_md_without_kind_flag_detects_as_rule() {
        // An agent-shaped .md (has `name` + `description` in frontmatter) without
        // `--kind agent` still auto-detects as a Rule (shape-based contract: any
        // single .md file is a rule unless forced). The heuristic warning fires on
        // the validate_and_pack Rule path but does not change the detected kind.
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("code-reviewer.md");
        write(
            &f,
            "---\nname: code-reviewer\ndescription: Reviews diffs.\n---\nYou are a code reviewer.\n",
        );
        // auto-detect resolves to Rule for a plain .md
        assert_eq!(detect_kind(&f, None).unwrap(), ArtifactKind::Rule);
        // forced to agent => kind is agent
        assert_eq!(detect_kind(&f, Some("agent")).unwrap(), ArtifactKind::Agent);
    }

    // ── ADR D7 guard: read_bundle_members rejects publish-manifest-shaped TOML ──

    #[test]
    fn read_bundle_members_rejects_publish_manifest_shaped_toml_with_hint() {
        // A TOML with a top-level `registry` key is shaped like a `grim publish`
        // manifest, not a bundle source file. The D7 guard in read_bundle_members
        // must catch this before the bundle parse and emit a hint toward
        // `grim publish`. (ADR D7 "guard rail in read_bundle_members")
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("publish.toml");
        write(
            &f,
            // Publish-manifest shape: top-level registry key
            "registry = \"registry.example\"\n\n[skills.grim-usage]\nversion = \"0.1.1\"\n",
        );
        let err = read_bundle_members(&f)
            .expect_err("publish-manifest-shaped TOML must be rejected by read_bundle_members (ADR D7)");
        let msg = format!("{:#}", err);
        assert!(
            msg.contains("grim publish") || msg.contains("publish"),
            "error must hint at `grim publish` (ADR D7 guard), got: {msg}"
        );
    }

    #[test]
    fn looks_like_publish_manifest_true_for_registry_keyed_doc() {
        // A document with a top-level `registry = "..."` string key is a
        // publish manifest (ADR D7 structural disambiguation)
        let content = "registry = \"registry.example\"\n\n[skills.grim-usage]\nversion = \"0.1.1\"\n";
        assert!(
            looks_like_publish_manifest(content),
            "document with registry key must be detected as publish manifest (ADR D7)"
        );
    }

    #[test]
    fn looks_like_publish_manifest_false_for_bundle_shaped_doc() {
        // A bundle source TOML (flat name=ref string values, no registry key)
        // must NOT be detected as a publish manifest (ADR D7)
        let content = "[skills]\ncr = \"ghcr.io/acme/cr:1\"\n\n[rules]\nrs = \"ghcr.io/acme/rs:1\"\n";
        assert!(
            !looks_like_publish_manifest(content),
            "bundle-shaped document must NOT be detected as publish manifest (ADR D7)"
        );
    }

    #[test]
    fn looks_like_publish_manifest_false_for_empty_doc() {
        assert!(
            !looks_like_publish_manifest(""),
            "empty document must not look like a publish manifest"
        );
    }

    #[test]
    fn looks_like_publish_manifest_false_for_doc_without_registry_key() {
        // A document with other top-level keys but no `registry` is not a publish manifest
        let content = "summary = \"A bundle\"\n\n[skills]\ncr = \"ghcr.io/acme/cr:1\"\n";
        assert!(
            !looks_like_publish_manifest(content),
            "document without registry key must not be detected as publish manifest"
        );
    }

    const MOD_TOML: &str = "schema = 1\nname = \"band\"\ndescription = \"d\"\n";

    fn mod_dir(root: &Path, files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = root.join("band");
        write(&dir.join("mod.toml"), MOD_TOML);
        for (rel, body) in files {
            write(&dir.join(rel), body);
        }
        dir
    }

    fn layout(
        toml_tail: &str,
        rels: &[&str],
    ) -> Result<(std::collections::BTreeMap<String, String>, Vec<String>), String> {
        let manifest =
            crate::oci::mod_manifest::ModManifest::from_build_toml(&format!("{MOD_TOML}{toml_tail}"), "band").unwrap();
        let rels: Vec<String> = rels.iter().map(ToString::to_string).collect();
        resolve_mod_layout(&manifest, &rels)
    }

    #[test]
    fn default_entry_table() {
        let one = layout("", &["claude/band.tsx", "claude/lib/x.ts"]).unwrap();
        assert_eq!(one.0["claude"], "band.tsx");
        assert_eq!(one.1, ["claude"]);
        assert!(layout("", &["claude/other.ts"]).unwrap_err().contains("no entry"));
        assert!(
            layout("", &["claude/band.ts", "claude/band.tsx"])
                .unwrap_err()
                .contains("several")
        );
        // A candidate only in a subfolder is not a top-level file.
        assert!(layout("", &["claude/lib/band.ts"]).unwrap_err().contains("no entry"));
        // `x.d.ts` and `x.ts` have different stems, so the entry stays unique.
        let d = layout(
            "[opencode]\nentry = \"band.ts\"\n",
            &["opencode/band.ts", "opencode/band.d.ts"],
        )
        .unwrap();
        assert_eq!(d.0["opencode"], "band.ts");
        // An OpenCode `.mjs` entry, defaulted or named, is refused.
        assert!(layout("", &["opencode/band.mjs"]).unwrap_err().contains(".ts or .js"));
        assert!(
            layout("[opencode]\nentry = \"a.mjs\"\n", &["opencode/a.mjs"])
                .unwrap_err()
                .contains(".ts or .js")
        );
        // Same stem twice in the OpenCode directory.
        assert!(
            layout(
                "[opencode]\nentry = \"band.ts\"\n",
                &["opencode/band.ts", "opencode/band.js"]
            )
            .unwrap_err()
            .contains("shares its stem")
        );
        // The same `.mjs` entry serves Claude.
        assert_eq!(
            layout("[claude]\nentry = \"a.mjs\"\n", &["claude/a.mjs"]).unwrap().0["claude"],
            "a.mjs"
        );
    }

    #[test]
    fn layout_refuses_what_install_refuses() {
        for bad in [
            "claude/+page.ts",
            "claude/[id].ts",
            "claude/my file.ts",
            "claude/con.ts",
            "claude/.hidden.ts",
        ] {
            assert!(layout("", &["claude/band.ts", bad]).is_err(), "{bad}");
        }
        assert!(
            layout("", &["claude/band.ts", "claude/data.json"])
                .unwrap_err()
                .contains("not a code file")
        );
        assert!(
            layout("", &["claude/band.ts", "README.ts"])
                .unwrap_err()
                .contains("outside a harness")
        );
        assert!(
            layout("", &["claude/band.ts", "amp/x.ts"])
                .unwrap_err()
                .contains("outside a harness")
        );
        assert!(layout("", &[]).unwrap_err().contains("at least one harness"));
        assert!(
            layout("", &["claude/band.ts", "claude/Lib/a.ts", "claude/lib/b.ts"])
                .unwrap_err()
                .contains("only in case")
        );
        assert!(
            layout("[opencode]\n", &["claude/band.ts"])
                .unwrap_err()
                .contains("no opencode/")
        );
        assert!(
            layout("[claude]\nentry = \"gone.ts\"\n", &["claude/band.ts"])
                .unwrap_err()
                .contains("not a file")
        );
    }

    #[test]
    fn layout_exempts_only_the_named_sidecar_from_the_code_rule() {
        let tail = "[claude]\nmanifest = \"plugin.json\"\n";
        assert!(layout(tail, &["claude/band.ts", "claude/plugin.json"]).is_ok());
        assert!(
            layout("", &["claude/band.ts", "claude/plugin.json"])
                .unwrap_err()
                .contains("not a code file")
        );
        assert!(
            layout(tail, &["claude/band.ts", "claude/other.json"])
                .unwrap_err()
                .contains("is missing")
        );
        assert!(
            layout(tail, &["claude/band.ts", "claude/plugin.json", "claude/other.json"])
                .unwrap_err()
                .contains("not a code file")
        );
        assert!(
            layout(
                tail,
                &["claude/band.ts", "claude/plugin.json", "claude/lib/plugin.json"]
            )
            .unwrap_err()
            .contains("not a code file")
        );
        assert!(
            layout(
                "[claude]\nentry = \"plugin.json\"\nmanifest = \"plugin.json\"\n",
                &["claude/band.ts", "claude/plugin.json"]
            )
            .unwrap_err()
            .contains("is the manifest file")
        );
    }

    fn sidecar_dir(root: &Path, toml_tail: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = mod_dir(root, files);
        write(&dir.join("mod.toml"), &format!("{MOD_TOML}{toml_tail}"));
        dir
    }

    const SIDECAR_TOML: &str = "[claude]\nmanifest = \"plugin.json\"\n";

    #[test]
    fn a_named_sidecar_packs_byte_for_byte_and_stamps_the_token() {
        let tmp = tempfile::tempdir().unwrap();
        let body = "{\"userConfig\": {}}\n";
        let dir = sidecar_dir(
            tmp.path(),
            SIDECAR_TOML,
            &[("claude/band.ts", "a"), ("claude/plugin.json", body)],
        );
        let packed = pack(&dir).unwrap();
        let entries = tar_entries(&packed.tar);
        let sidecar = entries.iter().find(|(p, _)| p == "band/claude/plugin.json").unwrap();
        assert_eq!(sidecar.1, body);
        let toml = entries.iter().find(|(p, _)| p == "band/mod.toml").unwrap();
        assert!(toml.1.contains("manifest = \"plugin.json\""), "{}", toml.1);
        assert_eq!(
            packed.annotations["com.grimoire.requires-features"],
            "mod-claude-manifest"
        );
    }

    #[test]
    fn a_sidecar_the_toml_does_not_name_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = sidecar_dir(tmp.path(), "", &[("claude/band.ts", "a"), ("claude/plugin.json", "{}")]);
        assert!(pack(&dir).is_err());
    }

    #[test]
    fn a_named_sidecar_that_is_missing_or_bad_is_refused() {
        for files in [
            vec![("claude/band.ts", "a")],
            vec![("claude/band.ts", "a"), ("claude/plugin.json", "{\"hooks\": {}}")],
            vec![("claude/band.ts", "a"), ("claude/plugin.json", "[]")],
            vec![("claude/band.ts", "a"), ("claude/plugin.json", "{")],
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = sidecar_dir(tmp.path(), SIDECAR_TOML, &files);
            assert!(pack(&dir).is_err(), "{files:?}");
        }
    }

    #[test]
    fn detect_kind_infers_a_mod_only_after_skill_and_hook() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = mod_dir(tmp.path(), &[("claude/band.ts", "x")]);
        assert_eq!(detect_kind(&dir, None).unwrap(), ArtifactKind::Mod);
        write(&dir.join("hook.toml"), "x");
        assert_eq!(detect_kind(&dir, None).unwrap(), ArtifactKind::Hook);
        write(&dir.join("SKILL.md"), "x");
        assert_eq!(detect_kind(&dir, None).unwrap(), ArtifactKind::Skill);
        assert_eq!(detect_kind(&dir, Some("mod")).unwrap(), ArtifactKind::Mod);
    }

    fn pack(dir: &Path) -> anyhow::Result<PackedArtifact> {
        validate_and_pack(
            dir,
            ArtifactKind::Mod,
            "0.0.0",
            None,
            None,
            &crate::oci::annotations::MetadataDefaults::default(),
        )
    }

    fn tar_entries(tar: &[u8]) -> Vec<(String, String)> {
        let mut archive = tar::Archive::new(tar);
        archive
            .entries()
            .unwrap()
            .map(|e| {
                let mut e = e.unwrap();
                let path = e.path().unwrap().to_string_lossy().into_owned();
                let mut body = String::new();
                std::io::Read::read_to_string(&mut e, &mut body).unwrap();
                (path, body)
            })
            .collect()
    }

    #[test]
    fn packed_mod_toml_is_byte_identical_across_two_builds() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = mod_dir(
            tmp.path(),
            &[
                ("claude/band.tsx", "a"),
                ("opencode/band.ts", "b"),
                ("opencode/lib/h.ts", "c"),
            ],
        );
        let first = pack(&dir).unwrap();
        let second = pack(&dir).unwrap();
        assert_eq!(first.tar, second.tar);
        assert_eq!(first.annotations["com.grimoire.mod.clients"], "claude,opencode");
        let entries = tar_entries(&first.tar);
        assert_eq!(entries[0], ("band/claude/band.tsx".to_string(), "a".to_string()));
        let packed = entries.iter().find(|(p, _)| p == "band/mod.toml").unwrap();
        assert_eq!(
            packed.1,
            "schema = 1\nname = \"band\"\ndescription = \"d\"\n\n[claude]\nentry = \"band.tsx\"\n\n[opencode]\nentry = \"band.ts\"\n"
        );
        // The author's file stays as written.
        assert_eq!(std::fs::read_to_string(dir.join("mod.toml")).unwrap(), MOD_TOML);
    }

    #[test]
    fn mod_pack_refuses_a_symlink_and_keeps_mod_toml_through_grimignore() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = mod_dir(tmp.path(), &[("claude/band.ts", "a"), (".grimignore", "*.toml\n")]);
        assert!(pack(&dir).is_ok(), "positive control: mod.toml survives *.toml");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("claude/band.ts"), dir.join("claude/link.ts")).unwrap();
            let err = pack(&dir).unwrap_err();
            assert!(err.to_string().contains("symlink"), "{err}");
        }
    }

    #[test]
    fn mod_pack_refuses_a_mod_toml_above_the_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = mod_dir(tmp.path(), &[("claude/band.ts", "a")]);
        let big = format!("{MOD_TOML}# {}\n", "x".repeat(70_000));
        std::fs::write(dir.join("mod.toml"), big).unwrap();
        assert!(pack(&dir).unwrap_err().to_string().contains("limit"));
    }

    /// The layer, run through the validator install applies to it.
    fn assert_installs(packed: &PackedArtifact) {
        let clients_annotation = &packed.annotations["com.grimoire.mod.clients"];
        let clients: std::collections::BTreeSet<String> = clients_annotation.split(',').map(String::from).collect();
        crate::install::mod_validate::validate_layer(&packed.tar, Some(clients_annotation), &clients)
            .unwrap_or_else(|e| panic!("a layer that builds must install: {e}"));
    }

    #[test]
    fn mod_pack_file_cap_counts_mod_toml_and_the_layer_it_packs_installs() {
        let tmp = tempfile::tempdir().unwrap();
        let cap = crate::oci::mod_manifest::MAX_MOD_FILES;
        let dir = mod_dir(tmp.path(), &[("claude/band.ts", "a")]);
        // mod.toml and claude/band.ts are two of the cap.
        for i in 0..cap - 2 {
            write(&dir.join(format!("claude/f{i}.ts")), "x");
        }
        let packed = pack(&dir).expect("exactly the cap, mod.toml included, packs");
        assert_eq!(tar_entries(&packed.tar).len(), cap);
        assert_installs(&packed);

        write(&dir.join("claude/over.ts"), "x");
        let err = pack(&dir).unwrap_err().to_string();
        assert!(err.contains("file count") && err.contains("limit"), "{err}");
    }

    #[test]
    fn mod_pack_depth_cap_holds_at_the_install_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let max = crate::oci::mod_manifest::MAX_MOD_DEPTH;
        let dir = mod_dir(tmp.path(), &[("claude/band.ts", "a")]);
        // `claude/` + (max - 2) directories + the file is `max` segments below the root.
        let at_cap = format!("claude/{}x.ts", "d/".repeat(max - 2));
        write(&dir.join(&at_cap), "x");
        let packed = pack(&dir).expect("`MAX_MOD_DEPTH` segments below the root packs");
        assert!(tar_entries(&packed.tar).iter().any(|(p, _)| p.ends_with(&at_cap)));
        assert_installs(&packed);

        write(&dir.join(format!("claude/{}x.ts", "d/".repeat(max - 1))), "x");
        let err = pack(&dir).unwrap_err().to_string();
        assert!(err.contains("depth") && err.contains("limit"), "{err}");
    }

    #[test]
    fn mod_pack_byte_cap_is_what_the_install_validator_counts() {
        let tmp = tempfile::tempdir().unwrap();
        let cap = crate::oci::mod_manifest::MAX_MOD_LAYER_BYTES;
        let dir = mod_dir(tmp.path(), &[("claude/band.ts", "a")]);
        let body_sum = |p: &PackedArtifact| tar_entries(&p.tar).iter().map(|(_, b)| b.len() as u64).sum::<u64>();
        // The packed mod.toml replaces the author's, so measure the packed sum, not the source.
        write(&dir.join("claude/filler.ts"), "x");
        let overhead = body_sum(&pack(&dir).unwrap()) - 1;
        let max_filler = usize::try_from(cap - overhead).unwrap();

        write(&dir.join("claude/filler.ts"), &"x".repeat(max_filler));
        let packed = pack(&dir).expect("the largest tree the install validator accepts builds");
        assert_eq!(body_sum(&packed), cap);
        assert_installs(&packed);

        write(&dir.join("claude/filler.ts"), &"x".repeat(max_filler + 1));
        let err = pack(&dir).unwrap_err().to_string();
        assert!(err.contains("size") && err.contains("limit"), "{err}");
    }
}
