// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Validate + pack a local path source into its canonical layer bytes at
//! lock/install time.
//!
//! The install-time counterpart of `command::build::validate_and_pack`,
//! minus the publish-only concerns (annotations, `repository` URL gate):
//! a declared path dependency is packed with the same deterministic
//! packers, so the SHA-256 of these bytes is the content pin recorded in
//! the lock. Bundles pack on the resolver's dedicated path (canonical
//! JSON members layer), and MCP descriptors do not support path sources —
//! neither reaches this function.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::install::client_target::ClientTarget;
use crate::install::native::{self, NativeError, NativeField};
use crate::install::native_verbatim::verbatim_warnings;
use crate::oci::ArtifactKind;

use super::skill_error::{SkillError, SkillErrorKind};
use super::skill_package::{
    pack_agent_file, pack_rule_file, pack_skill_dir, validate_agent_file, validate_rule_file, validate_skill_dir,
};

/// The errors half of [`check_native_keys`]: the scan with its refusals raised
/// and nothing logged, so a caller can check an artifact before it is built.
fn refuse_native_keys(
    path: &Path,
    kind: ArtifactKind,
    name: &str,
    metadata: &BTreeMap<String, String>,
) -> Result<native::NativeScan, SkillError> {
    let refuse = |e: NativeError| SkillError::new(path, SkillErrorKind::MetadataInvalid(Box::new(e)));
    let scan = native::scan(kind, name, metadata);
    if let Some(e) = scan.errors.first() {
        return Err(refuse(e.clone()));
    }
    // A Codex agent is TOML: the YAML values must convert (scan only parses them).
    for field in scan
        .fields
        .iter()
        .filter(|f| f.client == ClientTarget::Codex && f.kind == ArtifactKind::Agent)
    {
        if let Some(raw) = metadata.get(&field.key) {
            let value = native::second_parse(&field.key, raw).map_err(refuse)?;
            native::toml_representable(&field.key, &value).map_err(refuse)?;
        }
    }
    Ok(scan)
}

/// Refuse a local skill, rule or agent whose native keys a build would refuse
/// (`E1` to `E7`), without logging a warning or packing: the publish pass that
/// must fail before any entry is pushed.
///
/// # Errors
///
/// As [`check_native_keys`]; a source that does not validate passes here.
pub(crate) fn precheck_native_keys(kind: ArtifactKind, path: &Path) -> Result<(), SkillError> {
    // A source that does not validate is left to its push-time error, so the
    // batch report keeps the entries pushed before it.
    match kind {
        ArtifactKind::Skill => {
            if let Ok(fm) = validate_skill_dir(path) {
                refuse_native_keys(path, kind, fm.name.as_str(), &fm.metadata)?;
            }
        }
        ArtifactKind::Rule => {
            if let Ok(fm) = validate_rule_file(path) {
                let name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "rule".to_string());
                refuse_native_keys(path, kind, &name, &fm.metadata)?;
            }
        }
        ArtifactKind::Agent => {
            if let Ok(fm) = validate_agent_file(path) {
                refuse_native_keys(path, kind, fm.name.as_str(), &fm.metadata)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Scan one artifact's metadata for native keys, the shared build and path-source gate.
///
/// Logs the scan's warnings and, for an agent, the warnings of its verbatim
/// frontmatter (`verbatim`) once each. Returns the native fields, sorted by key.
///
/// # Errors
///
/// [`SkillErrorKind::MetadataInvalid`] (exit 65) carrying the first refused key:
/// a grammar, YAML, tag, reserved-field or TOML error.
pub(crate) fn check_native_keys(
    path: &Path,
    kind: ArtifactKind,
    name: &str,
    metadata: &BTreeMap<String, String>,
    verbatim: Option<&BTreeMap<String, serde_yaml::Value>>,
) -> Result<Vec<NativeField>, SkillError> {
    let scan = refuse_native_keys(path, kind, name, metadata)?;
    let mut warnings = scan.warnings;
    if let Some(extra) = verbatim {
        for client in [ClientTarget::Claude, ClientTarget::Qoder] {
            for w in verbatim_warnings(client, extra) {
                if !warnings.contains(&w) {
                    warnings.push(w);
                }
            }
        }
    }
    for warning in warnings {
        tracing::warn!("{}: {warning}", path.display());
    }
    Ok(scan.fields)
}

/// Validate the local artifact at `path` and pack it into the canonical
/// uncompressed-tar layer. Returns the artifact's intrinsic name (skill
/// dir name / file stem) and the layer bytes.
///
/// `kind` comes from the declaring config table (`[skills]` / `[rules]` /
/// `[agents]`) — never shape-detected here.
///
/// # Errors
///
/// A missing path surfaces as a path-attributed
/// [`SkillErrorKind::Io`] not-found; validation failures propagate the
/// respective [`SkillErrorKind`]; a known tool-namespaced metadata key
/// with a bad literal fails via [`SkillErrorKind::MetadataInvalid`]
/// (same gate as publish, so a path dep cannot install what a registry
/// would reject).
pub fn pack_local_artifact(kind: ArtifactKind, path: &Path) -> Result<(String, Vec<u8>), SkillError> {
    if !path.exists() {
        return Err(SkillError::new(
            path,
            SkillErrorKind::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "local source does not exist",
            )),
        ));
    }
    let metadata_invalid =
        |e: crate::install::render::RenderError| SkillError::new(path, SkillErrorKind::MetadataInvalid(Box::new(e)));
    match kind {
        // A hook has no path source: `grim add` refuses `--kind hook` on a path
        // and dev-install refuses hooks (`command::install`), and `grim build
        // --kind hook` packs through `build::pack_hook_dir`. The one way here is
        // a hand-edited `state.json` carrying `dev = true` on a hook record —
        // external input, so an error rather than a panic (C-111).
        ArtifactKind::Hook => Err(SkillError::new(
            path,
            SkillErrorKind::ValidationFailed("hooks have no path source and cannot be packed from one".to_string()),
        )),
        // The same one way here, the same answer: `[settings]` takes no path value.
        ArtifactKind::Settings => Err(SkillError::new(
            path,
            SkillErrorKind::ValidationFailed("settings have no path source and cannot be packed from one".to_string()),
        )),
        // A mod has no path source either: `[mods]` takes no path value.
        ArtifactKind::Mod => Err(SkillError::new(
            path,
            SkillErrorKind::ValidationFailed("mods have no path source and cannot be packed from one".to_string()),
        )),
        ArtifactKind::Skill => {
            let fm = validate_skill_dir(path)?;
            let warnings = crate::install::render::validate_namespaced_metadata(&fm).map_err(metadata_invalid)?;
            for warning in warnings {
                tracing::warn!("{}: {warning}", path.display());
            }
            check_native_keys(path, kind, fm.name.as_str(), &fm.metadata, None)?;
            let tar = pack_skill_dir(path)?;
            Ok((fm.name.to_string(), tar))
        }
        ArtifactKind::Rule => {
            let fm = validate_rule_file(path)?;
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "rule".to_string());
            let warnings = crate::install::render::validate_rule_metadata(&fm, &name).map_err(metadata_invalid)?;
            for warning in warnings {
                tracing::warn!("{}: {warning}", path.display());
            }
            check_native_keys(path, kind, &name, &fm.metadata, None)?;
            let tar = pack_rule_file(path)?;
            Ok((name, tar))
        }
        ArtifactKind::Agent => {
            let fm = validate_agent_file(path)?;
            let warnings = crate::install::render::validate_agent_metadata(&fm).map_err(metadata_invalid)?;
            for warning in warnings {
                tracing::warn!("{}: {warning}", path.display());
            }
            check_native_keys(path, kind, fm.name.as_str(), &fm.metadata, Some(&fm.extra))?;
            let tar = pack_agent_file(path)?;
            Ok((fm.name.to_string(), tar))
        }
        // Bundles pack on the resolver's dedicated path (JSON members
        // layer); MCP descriptors reject path sources at config parse.
        ArtifactKind::Bundle => unreachable!("bundles pack via the resolver's bundle path, not pack_local_artifact"),
        ArtifactKind::Mcp => unreachable!("mcp path sources are rejected at config parse"),
    }
}

/// [`pack_local_artifact`] on the blocking pool: every call site does the
/// same `std::fs` I/O off the async worker thread (mirrors
/// `resolver::resolve_path_entries` / `tui::app::perform_local_dev`), then
/// joins the blocking task. `panic_ctx` names the panicking context for the
/// join-boundary `.expect()` (quality-rust.md permits `.expect()` there);
/// the inner `Result` is returned unpropagated so each caller keeps its own
/// `?`-vs-match handling.
pub async fn pack_local_artifact_blocking(
    kind: ArtifactKind,
    abs: PathBuf,
    panic_ctx: &'static str,
) -> Result<(String, Vec<u8>), SkillError> {
    #[allow(clippy::expect_used)]
    tokio::task::spawn_blocking(move || pack_local_artifact(kind, &abs))
        .await
        .expect(panic_ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oci::Algorithm;

    fn write(p: &Path, body: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    /// C-111: a tampered `state.json` can name a dev hook record; packing it
    /// is an error, never a panic.
    #[test]
    fn a_hook_is_refused_not_panicked_on() {
        let tmp = tempfile::tempdir().unwrap();
        write(&tmp.path().join("guard/hook.toml"), "schema = 1\n");
        let err = pack_local_artifact(ArtifactKind::Hook, &tmp.path().join("guard")).expect_err("no path source");
        assert!(matches!(err.kind, SkillErrorKind::ValidationFailed(_)), "{err:?}");
    }

    #[test]
    fn packs_skill_dir_and_names_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("code-review");
        write(
            &dir.join("SKILL.md"),
            "---\nname: code-review\ndescription: d\n---\n# Body\n",
        );
        let (name, tar) = pack_local_artifact(ArtifactKind::Skill, &dir).expect("pack");
        assert_eq!(name, "code-review");
        assert!(!tar.is_empty());
    }

    fn skill_with(tmp: &Path, metadata: &str) -> PathBuf {
        let dir = tmp.join("s");
        write(
            &dir.join("SKILL.md"),
            &format!("---\nname: s\ndescription: d\nmetadata:\n{metadata}---\n"),
        );
        dir
    }

    #[test]
    fn a_refused_native_key_exits_as_invalid_metadata_for_each_kind() {
        let tmp = tempfile::tempdir().unwrap();
        let bad = [
            "  native.opencode: x\n",
            "  native.opencode..x: x\n",
            "  native.opencode.x: |\n    a: [\n",
            "  native.opencode.x: |\n    !tag a\n",
            "  native.claude.name: x\n",
        ];
        for metadata in bad {
            let dir = skill_with(tmp.path(), metadata);
            let err = pack_local_artifact(ArtifactKind::Skill, &dir).expect_err(metadata);
            assert!(
                matches!(err.kind, SkillErrorKind::MetadataInvalid(_)),
                "{metadata}: {err:?}"
            );
        }
        let rule = tmp.path().join("r.md");
        write(&rule, "---\nmetadata:\n  native.opencode: x\n---\n# R\n");
        let err = pack_local_artifact(ArtifactKind::Rule, &rule).expect_err("rule");
        assert!(matches!(err.kind, SkillErrorKind::MetadataInvalid(_)), "{err:?}");
        let agent = tmp.path().join("a.md");
        write(
            &agent,
            "---\nname: a\ndescription: d\nmetadata:\n  native.opencode: x\n---\nbody\n",
        );
        let err = pack_local_artifact(ArtifactKind::Agent, &agent).expect_err("agent");
        assert!(matches!(err.kind, SkillErrorKind::MetadataInvalid(_)), "{err:?}");
    }

    #[test]
    fn a_codex_agent_value_toml_cannot_hold_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let agent = tmp.path().join("a.md");
        write(
            &agent,
            "---\nname: a\ndescription: d\nmetadata:\n  native.codex.x: \"~\"\n---\nbody\n",
        );
        let err = pack_local_artifact(ArtifactKind::Agent, &agent).expect_err("null");
        assert!(matches!(err.kind, SkillErrorKind::MetadataInvalid(_)), "{err:?}");
        write(
            &agent,
            "---\nname: a\ndescription: d\nmetadata:\n  native.opencode.x: \"~\"\n---\nbody\n",
        );
        pack_local_artifact(ArtifactKind::Agent, &agent).expect("null is fine outside Codex");
    }

    #[test]
    fn native_fields_come_back_sorted_by_key() {
        let tmp = tempfile::tempdir().unwrap();
        let metadata = BTreeMap::from([
            ("native.opencode.permission".to_string(), "ask: allow".to_string()),
            ("native.codex.sandbox_mode".to_string(), "read-only".to_string()),
            ("keywords".to_string(), "a".to_string()),
        ]);
        let fields = check_native_keys(tmp.path(), ArtifactKind::Agent, "a", &metadata, None).unwrap();
        let keys: Vec<&str> = fields.iter().map(|f| f.key.as_str()).collect();
        assert_eq!(keys, ["native.codex.sandbox_mode", "native.opencode.permission"]);
        assert!(
            check_native_keys(tmp.path(), ArtifactKind::Agent, "a", &BTreeMap::new(), None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn packs_rule_and_agent_files() {
        let tmp = tempfile::tempdir().unwrap();
        let rule = tmp.path().join("rust-style.md");
        write(&rule, "---\npaths: [\"**/*.rs\"]\n---\n# Rust\n");
        let (name, _) = pack_local_artifact(ArtifactKind::Rule, &rule).expect("rule");
        assert_eq!(name, "rust-style");

        let agent = tmp.path().join("reviewer.md");
        write(&agent, "---\nname: reviewer\ndescription: d\n---\nbody\n");
        let (name, _) = pack_local_artifact(ArtifactKind::Agent, &agent).expect("agent");
        assert_eq!(name, "reviewer");
    }

    #[test]
    fn missing_path_is_not_found_io() {
        let tmp = tempfile::tempdir().unwrap();
        let err = pack_local_artifact(ArtifactKind::Skill, &tmp.path().join("absent")).expect_err("missing");
        assert!(matches!(err.kind, SkillErrorKind::Io(ref e) if e.kind() == std::io::ErrorKind::NotFound));
    }

    #[test]
    fn invalid_skill_propagates_validation_error() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("code-review");
        write(&dir.join("SKILL.md"), "---\nname: other\ndescription: d\n---\n");
        let err = pack_local_artifact(ArtifactKind::Skill, &dir).expect_err("name mismatch");
        assert!(matches!(err.kind, SkillErrorKind::NameMismatch { .. }));
    }

    #[test]
    fn repack_yields_identical_hash() {
        // The content-pin contract for path deps: packing the same source
        // twice must hash identically.
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("s");
        write(&dir.join("SKILL.md"), "---\nname: s\ndescription: d\n---\n");
        write(&dir.join("a/one.txt"), "1");
        let (_, first) = pack_local_artifact(ArtifactKind::Skill, &dir).unwrap();
        let (_, second) = pack_local_artifact(ArtifactKind::Skill, &dir).unwrap();
        assert_eq!(
            Algorithm::Sha256.hash(&first).to_string(),
            Algorithm::Sha256.hash(&second).to_string()
        );
    }
}
