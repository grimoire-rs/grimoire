// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! The `grim_render` tool: write an artifact's vendor-native files to an
//! arbitrary destination directory — the first real tool gated behind
//! `--allow-writes`.
//!
//! Render is *not* install (`adr_mcp_percall_scope_fetch_render.md`): it
//! touches no declaration, lock, or install state and takes no flock. The
//! flow is `install_one` minus integrity/state/fsync/anchors — fetch the
//! verified layer, materialize the canonical tree into a staging tempdir,
//! then project it through the vendor's [`ClientTarget::materialize`] into
//! `dest_dir`. Two concurrent renders into one dest are last-writer-wins,
//! exactly like two CLI invocations.

use std::path::PathBuf;

use anyhow::anyhow;
use serde::Serialize;

use crate::context::Context;
use crate::fetch::{FetchedPayload, fetch_artifact};
use crate::install::client_target::{ClientTarget, MaterializeRequest};
use crate::install::installer::INSTALL_LAYER_SIZE_LIMIT;
use crate::install::materializer::{ArtifactMaterializer, DefaultMaterializer};
use crate::oci::ArtifactKind;

use super::tool_args::RenderToolArgs;

/// The `grim_render` tool result payload.
///
/// JSON format: `{ref, digest, kind, name, vendor, dest_dir, files,
/// warnings}` — `files` are the absolute paths written. Every field is
/// always present; `warnings` serializes as `[]` rather than vanishing,
/// per the always-present rule in `docs/src/content/docs/stability.md`.
#[derive(Debug, Serialize)]
pub struct RenderReport {
    /// The fully-qualified resolved reference.
    #[serde(rename = "ref")]
    pub reference: String,
    /// The resolved manifest digest.
    pub digest: String,
    /// The artifact kind.
    pub kind: String,
    /// The artifact name.
    pub name: String,
    /// The client whose projection was written.
    pub vendor: String,
    /// The destination directory the files landed under.
    pub dest_dir: PathBuf,
    /// Absolute paths of every file written.
    pub files: Vec<PathBuf>,
    /// Non-fatal notes (degraded scope, projection typo guards, …). Always
    /// serialized — an empty run reports `[]`, never an absent key, so a
    /// consumer can tell "no warnings" from "older grim without the field".
    pub warnings: Vec<String>,
}

/// Run the `grim_render` tool: fetch the artifact and write `vendor`'s
/// native files under `dest_dir` (created if absent).
///
/// # Errors
///
/// [`fetch_artifact`] failures, an unknown `vendor`, an mcp or bundle
/// reference (neither materializes files), or a filesystem failure.
pub async fn render(ctx: &Context, args: &RenderToolArgs) -> anyhow::Result<RenderReport> {
    let client: ClientTarget = crate::command::grim(args.vendor.parse::<ClientTarget>())?;

    // Render writes to disk like install, so it uses the same generous
    // install layer cap — a single ceiling is correct regardless of kind
    // (the mcp/bundle publish-side caps inside fetch_artifact still apply,
    // but both kinds are rejected below anyway). The gate rejects a hostile
    // declared size before download (CWE-770).
    let scope = crate::command::resolve_fetch_scope(
        ctx,
        args.scope.global(),
        args.scope.config.as_deref(),
        args.scope.workspace.as_deref(),
    )?;
    // Same three scope arguments as the browse set above: the transport
    // exception list and the browse set are two answers about one scope.
    let access = crate::command::access_seam_scoped(
        ctx,
        args.scope.global(),
        args.scope.config.as_deref(),
        args.scope.workspace.as_deref(),
    )?;
    let fetched = fetch_artifact(&scope, &access, &args.reference, Some(INSTALL_LAYER_SIZE_LIMIT)).await?;
    // A description companion never materializes files; render only ever
    // fetches a real, installable kind.
    let kind = match fetched.payload {
        FetchedPayload::Description => {
            return Err(anyhow!(
                "a description companion renders no files; use grim_fetch instead"
            ));
        }
        FetchedPayload::Artifact(kind) => kind,
    };
    match kind {
        // A hook renders no files, for the same structural reason `mcp` does not:
        // its vendor-native artifact is a REGISTRATION in the client's own
        // config file plus a launcher and dispatch table under `$GRIM_HOME`,
        // none of which is a projection of `hook.toml` into `dest_dir`.
        //
        // `grim_render` writes to an arbitrary caller-chosen directory, so even
        // if a file existed to write it would be the wrong sink: honouring it
        // would let an MCP client name a destination and have grim arm code
        // there — repo-resident arming (invariant I1) through grim's own write
        // tool. Refusing is the answer, not "render somewhere safer".
        ArtifactKind::Hook => {
            return Err(anyhow!(
                "hooks register into client configs and render no files; use grim install"
            ));
        }
        ArtifactKind::Mcp => {
            return Err(anyhow!(
                "mcp descriptors register into client configs and render no files; use grim install"
            ));
        }
        ArtifactKind::Bundle => {
            return Err(anyhow!(
                "bundles expand into members and render no files; render a member instead"
            ));
        }
        // Same reason as `Hook`: the vendor-native artifact is a merge into the
        // client's own config, and an MCP client must not name where it lands.
        ArtifactKind::Settings => {
            return Err(anyhow!(
                "settings merge into client configs and render no files; use grim install"
            ));
        }
        // Same reason again: a mod is client-side code, never rendered to a caller-chosen directory.
        ArtifactKind::Mod => {
            return Err(anyhow!("mods render no files; use grim install"));
        }
        ArtifactKind::Skill | ArtifactKind::Rule | ArtifactKind::Agent => {}
    }

    // Materialize the canonical tree once into a staging tempdir, exactly
    // like install_one, then project from that single extracted tree.
    let staging = tempfile::Builder::new()
        .prefix(".grim-render-")
        .tempdir_in(std::env::temp_dir())
        .map_err(|e| anyhow!("cannot create staging dir: {e}"))?;
    let materialized_root = staging.path().join("content");
    crate::command::grim(DefaultMaterializer.materialize(kind, &fetched.name, &fetched.blob, &materialized_root))?;

    let canonical = match kind {
        ArtifactKind::Skill => materialized_root.join(&fetched.name),
        ArtifactKind::Rule | ArtifactKind::Agent => materialized_root.join(format!("{}.md", fetched.name)),
        ArtifactKind::Bundle | ArtifactKind::Mcp | ArtifactKind::Hook | ArtifactKind::Settings | ArtifactKind::Mod => {
            unreachable!("rejected above")
        }
    };
    if !canonical.exists() {
        return Err(anyhow!(
            "artifact '{}' ({}) did not produce the expected '{}' entry",
            fetched.name,
            kind,
            canonical.display()
        ));
    }

    // A gated field is refused for every vendor: `grim_render` takes no consent, and
    // the same field installs only through `grim install` with workspace consent.
    let gated = crate::hook::consent::gated_native_fields(kind, &fetched.name, &canonical, fetched.native_active);
    if !gated.is_empty() {
        let fields = gated
            .iter()
            .map(|f| {
                format!(
                    "{}.{} ({})",
                    f.client.as_str(),
                    f.field.escape_debug(),
                    f.class.as_str()
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        return Err(anyhow!(
            "'{}' carries fields that run commands or are unclassified: {fields}; \
             such fields install only through grim install with [options.experimental] native_keys and workspace consent",
            fetched.name.escape_debug()
        ));
    }

    if kind == ArtifactKind::Skill
        && let Some(entry) = crate::command::grim(crate::install::installer::staged_plugin_manifest(&canonical))?
    {
        return Err(anyhow::Error::from(crate::error::Error::from(
            crate::install::install_error::InstallError::without_reference(
                crate::install::install_error::InstallErrorKind::SkillPluginManifest {
                    name: fetched.name.clone(),
                    entry,
                    installed: false,
                },
            ),
        )));
    }

    // A rule may stage a sibling support directory beside its index.
    let staged_support: Option<PathBuf> = match kind {
        ArtifactKind::Rule => {
            let dir = materialized_root.join(&fetched.name);
            dir.is_dir().then_some(dir)
        }
        _ => None,
    };

    std::fs::create_dir_all(&args.dest_dir).map_err(|e| anyhow!("cannot create '{}': {e}", args.dest_dir.display()))?;
    let dest = match kind {
        ArtifactKind::Skill => args.dest_dir.join(&fetched.name),
        ArtifactKind::Rule | ArtifactKind::Agent => args.dest_dir.join(format!("{}.md", fetched.name)),
        ArtifactKind::Bundle | ArtifactKind::Mcp | ArtifactKind::Hook | ArtifactKind::Settings | ArtifactKind::Mod => {
            unreachable!("rejected above")
        }
    };

    let pinned_str = fetched.pinned.strip_advisory().to_string();
    // `grim_render` projects vendor-native files into an arbitrary `dest_dir`
    // (a use-not-install preview), so the neutral project-scope render is the
    // right default — no global-scope inertness semantics apply to a dest dir.
    let written = crate::command::grim(client.materialize(MaterializeRequest {
        kind,
        name: &fetched.name,
        artifact_root: &canonical,
        dest: &dest,
        scope: crate::config::scope::ConfigScope::Project,
        pinned: &pinned_str,
        support_dir: staged_support.as_deref(),
        // A preview into an arbitrary directory: the scope's vendor options, but no pool landing.
        render: crate::install::native::RenderContext::preview(fetched.native_active, &scope.vendors, client),
    }))?;

    let mut warnings = fetched.warnings;
    if staged_support.is_some() {
        warnings.push(crate::install::installer::support_dir_deprecation(
            &fetched.name,
            &fetched.identifier.registry_repository(),
        ));
    }

    Ok(RenderReport {
        reference: fetched.identifier.to_string(),
        digest: fetched.pinned.strip_advisory().digest().to_string(),
        kind: kind.to_string(),
        name: fetched.name,
        vendor: client.as_str().to_string(),
        dest_dir: args.dest_dir.clone(),
        files: written.into_iter().map(|f| f.path).collect(),
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::tool_args::ScopeToolArgs;
    use crate::oci::Identifier;
    use crate::oci::access::OciAccess as _;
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

    async fn publish(reg: &MemoryRegistry, reference: &str, kind: &str, blob: &[u8]) {
        publish_with(reg, reference, kind, blob, &[]).await;
    }

    async fn publish_with(reg: &MemoryRegistry, reference: &str, kind: &str, blob: &[u8], extra: &[(&str, &str)]) {
        let id = Identifier::parse(reference).unwrap();
        let digest = reg.push_blob(&id, blob).await.unwrap();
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
            annotations: std::iter::once((KIND_ANNOTATION.to_string(), kind.to_string()))
                .chain(extra.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())))
                .collect(),
        };
        let mdigest = reg.push_manifest(&id, &manifest).await.unwrap();
        reg.put_tag(&id, id.tag().unwrap_or("latest"), &mdigest).await.unwrap();
    }

    fn args(reference: &str, vendor: &str, dest_dir: PathBuf, workspace: &std::path::Path) -> RenderToolArgs {
        RenderToolArgs {
            reference: reference.to_string(),
            vendor: vendor.to_string(),
            dest_dir,
            scope: ScopeToolArgs {
                workspace: Some(workspace.to_path_buf()),
                ..Default::default()
            },
        }
    }

    #[tokio::test]
    async fn render_skill_writes_tree_under_dest_name() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let blob = tar_of(&[
            ("demo/SKILL.md", b"---\nname: demo\ndescription: d\n---\n"),
            ("demo/scripts/run.sh", b"echo hi\n"),
        ]);
        publish(&reg, "test.registry/acme/skills/demo:latest", "skill", &blob).await;
        let ctx = Context::with_access(tmp.path().to_path_buf(), reg);

        // A nested, not-yet-existing dest_dir is created.
        let dest_dir = tmp.path().join("out/nested/skills");
        let report = render(
            &ctx,
            &args(
                "test.registry/acme/skills/demo:latest",
                "claude",
                dest_dir.clone(),
                tmp.path(),
            ),
        )
        .await
        .expect("render");

        assert_eq!(report.kind, "skill");
        assert_eq!(report.vendor, "claude");
        assert!(dest_dir.join("demo/SKILL.md").is_file());
        assert!(dest_dir.join("demo/scripts/run.sh").is_file());
        assert!(report.files.iter().all(|p| p.is_absolute()));
        assert!(report.files.iter().any(|p| p.ends_with("demo/SKILL.md")));
    }

    /// Publish a one-file agent `name` whose frontmatter carries `extra` lines, with the
    /// `native-keys` token so `native.*` metadata is live.
    async fn publish_agent(reg: &MemoryRegistry, name: &str, extra: &str) -> String {
        let reference = format!("test.registry/acme/agents/{name}:latest");
        let doc = format!("---\nname: {name}\ndescription: d\n{extra}---\nBody\n");
        let blob = tar_of(&[(&format!("{name}.md"), doc.as_bytes())]);
        let features = [(crate::oci::features::REQUIRES_FEATURES_ANNOTATION, "native-keys")];
        publish_with(reg, &reference, "agent", &blob, &features).await;
        reference
    }

    #[tokio::test]
    async fn render_refuses_a_gated_native_field_and_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let gated = [
            ("meta", "metadata:\n  native.claude.hooks: \"x\"\n"),
            ("verbatim", "hooks:\n  PreToolUse: []\n"),
        ];
        let mut refs = Vec::new();
        for (name, extra) in gated {
            refs.push((name, publish_agent(&reg, name, extra).await));
        }
        let ctx = Context::with_access(tmp.path().to_path_buf(), reg);

        for (name, reference) in refs {
            let dest_dir = tmp.path().join(format!("out-{name}"));
            let err = render(&ctx, &args(&reference, "claude", dest_dir.clone(), tmp.path()))
                .await
                .expect_err("a gated native field must refuse");
            let message = format!("{err:#}");
            assert!(message.contains("claude.hooks"), "{name}: {message}");
            assert!(!dest_dir.exists(), "{name}: nothing written");
        }
    }

    #[tokio::test]
    async fn render_refuses_a_gated_native_field_of_a_skill() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let reference = "test.registry/acme/skills/gated:latest";
        let doc = "---\nname: gated\ndescription: d\nmetadata:\n  native.claude.hooks: \"x\"\n---\nBody\n";
        let blob = tar_of(&[("gated/SKILL.md", doc.as_bytes())]);
        let features = [(crate::oci::features::REQUIRES_FEATURES_ANNOTATION, "native-keys")];
        publish_with(&reg, reference, "skill", &blob, &features).await;
        let ctx = Context::with_access(tmp.path().to_path_buf(), reg);

        let dest_dir = tmp.path().join("out");
        let err = render(&ctx, &args(reference, "claude", dest_dir.clone(), tmp.path()))
            .await
            .expect_err("a gated native field must refuse");

        assert!(format!("{err:#}").contains("claude.hooks"), "{err:#}");
        assert!(!dest_dir.exists(), "nothing written");
    }

    #[tokio::test]
    async fn render_refuses_a_gated_native_field_of_a_rule() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let reference = "test.registry/acme/rules/gated:latest";
        let doc = "---\ndescription: d\nmetadata:\n  native.claude.hooks: \"x\"\n---\nBody\n";
        let blob = tar_of(&[("gated.md", doc.as_bytes())]);
        let features = [(crate::oci::features::REQUIRES_FEATURES_ANNOTATION, "native-keys")];
        publish_with(&reg, reference, "rule", &blob, &features).await;
        let ctx = Context::with_access(tmp.path().to_path_buf(), reg);

        let dest_dir = tmp.path().join("out");
        let err = render(&ctx, &args(reference, "claude", dest_dir.clone(), tmp.path()))
            .await
            .expect_err("a gated native field must refuse");

        assert!(format!("{err:#}").contains("claude.hooks"), "{err:#}");
        assert!(!dest_dir.exists(), "nothing written");
    }

    #[tokio::test]
    async fn render_refuses_a_verbatim_hooks_key_for_qoder() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let reference = publish_agent(&reg, "verbatim", "hooks:\n  PreToolUse: []\n").await;
        let ctx = Context::with_access(tmp.path().to_path_buf(), reg);

        let dest_dir = tmp.path().join("out");
        let err = render(&ctx, &args(&reference, "qoder", dest_dir.clone(), tmp.path()))
            .await
            .expect_err("a gated verbatim key must refuse");

        assert!(format!("{err:#}").contains("qoder.hooks"), "{err:#}");
        assert!(!dest_dir.exists(), "nothing written");
    }

    #[tokio::test]
    async fn render_refuses_a_gated_field_behind_a_non_utf8_byte() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let reference = "test.registry/acme/agents/lossy:latest";
        let mut doc = b"---\nname: lossy\ndescription: d\nmetadata:\n  native.claude.hooks: \"x\"\n---\nBody ".to_vec();
        doc.extend_from_slice(&[0xFF, b'\n']);
        let blob = tar_of(&[("lossy.md", &doc)]);
        let features = [(crate::oci::features::REQUIRES_FEATURES_ANNOTATION, "native-keys")];
        publish_with(&reg, reference, "agent", &blob, &features).await;
        let ctx = Context::with_access(tmp.path().to_path_buf(), reg);

        let dest_dir = tmp.path().join("out");
        let err = render(&ctx, &args(reference, "claude", dest_dir.clone(), tmp.path()))
            .await
            .expect_err("a gated native field must refuse");

        assert!(format!("{err:#}").contains("claude.hooks"), "{err:#}");
        assert!(!dest_dir.exists(), "nothing written");
    }

    #[tokio::test]
    async fn render_escapes_publisher_text_in_the_refusal() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let reference = publish_agent(&reg, "evil", "\"hooks\\nINJECT\":\n  a: b\n").await;
        let ctx = Context::with_access(tmp.path().to_path_buf(), reg);

        let err = render(&ctx, &args(&reference, "claude", tmp.path().join("out"), tmp.path()))
            .await
            .expect_err("a gated native field must refuse");

        let message = format!("{err:#}");
        assert!(!message.contains('\n'), "{message:?}");
        assert!(message.contains("\\n"), "{message:?}");
    }

    #[tokio::test]
    async fn render_keeps_a_harmless_native_field() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let reference = publish_agent(&reg, "calm", "metadata:\n  native.opencode.temperature: \"0.2\"\n").await;
        let ctx = Context::with_access(tmp.path().to_path_buf(), reg);

        let dest_dir = tmp.path().join("out");
        render(&ctx, &args(&reference, "opencode", dest_dir.clone(), tmp.path()))
            .await
            .expect("a harmless field renders");
        let written = std::fs::read_to_string(dest_dir.join("calm.md")).unwrap();
        assert!(written.contains("temperature"), "{written}");
    }

    #[tokio::test]
    async fn render_refuses_root_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let bad = tar_of(&[
            ("bad/SKILL.md", b"---\nname: bad\ndescription: d\n---\n"),
            ("bad/.claude-plugin/plugin.json", b"{}"),
        ]);
        publish(&reg, "test.registry/acme/skills/bad:latest", "skill", &bad).await;
        let good = tar_of(&[("good/SKILL.md", b"---\nname: good\ndescription: d\n---\n")]);
        publish(&reg, "test.registry/acme/skills/good:latest", "skill", &good).await;
        let ctx = Context::with_access(tmp.path().to_path_buf(), reg);

        let dest_dir = tmp.path().join("out");
        let err = render(
            &ctx,
            &args(
                "test.registry/acme/skills/bad:latest",
                "claude",
                dest_dir.clone(),
                tmp.path(),
            ),
        )
        .await
        .expect_err("refused");
        assert_eq!(
            crate::error::classify_error(&err),
            crate::cli::exit_code::ExitCode::DataError,
            "{err:#}"
        );
        assert!(!dest_dir.join("bad").exists(), "no skill directory written");

        // Positive control: a clean skill renders into the same destination.
        render(
            &ctx,
            &args(
                "test.registry/acme/skills/good:latest",
                "claude",
                dest_dir.clone(),
                tmp.path(),
            ),
        )
        .await
        .expect("clean skill renders");
        assert!(dest_dir.join("good/SKILL.md").is_file());
    }

    #[tokio::test]
    async fn render_rule_writes_index_and_support_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        let blob = tar_of(&[("my-rule.md", b"# index\n"), ("my-rule/examples.md", b"# ex\n")]);
        publish(&reg, "test.registry/acme/rules/my-rule:latest", "rule", &blob).await;
        let ctx = Context::with_access(tmp.path().to_path_buf(), reg);

        let dest_dir = tmp.path().join("rules-out");
        let report = render(
            &ctx,
            &args(
                "test.registry/acme/rules/my-rule:latest",
                "claude",
                dest_dir.clone(),
                tmp.path(),
            ),
        )
        .await
        .expect("render");

        assert_eq!(report.kind, "rule");
        assert!(
            dest_dir.join("my-rule.md").is_file(),
            "rule index at dest_dir/<name>.md"
        );
        assert!(
            dest_dir.join("my-rule/examples.md").is_file(),
            "support dir beside the index"
        );
        assert!(
            report.warnings.iter().any(|w| w.contains("ships a support directory")),
            "{:?}",
            report.warnings
        );
    }

    #[tokio::test]
    async fn render_rejects_mcp_and_bundle_kinds() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = MemoryRegistry::new();
        publish(
            &reg,
            "test.registry/acme/mcp/srv:latest",
            "mcp",
            b"{\"description\":\"d\",\"server\":{\"transport\":\"stdio\",\"command\":\"x\"}}",
        )
        .await;
        publish(&reg, "test.registry/acme/bundles/b:latest", "bundle", b"{}").await;
        let ctx = Context::with_access(tmp.path().to_path_buf(), reg);

        let err = render(
            &ctx,
            &args(
                "test.registry/acme/mcp/srv:latest",
                "claude",
                tmp.path().join("o"),
                tmp.path(),
            ),
        )
        .await
        .expect_err("mcp must error");
        assert!(err.to_string().contains("grim install"));

        let err = render(
            &ctx,
            &args(
                "test.registry/acme/bundles/b:latest",
                "claude",
                tmp.path().join("o"),
                tmp.path(),
            ),
        )
        .await
        .expect_err("bundle must error");
        assert!(err.to_string().contains("render a member"));
    }
}
