// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Goose's vendor strategy: shared-pool skills, own-directory agents; rules and MCP declined.
//!
//! Goose is Block's open-source agent (<https://goose-docs.ai>, repo
//! `aaif-goose/goose`, formerly `block/goose`), verified 2026-07-27, re-verified 2026-09-27
//! against v1.52.0 and 2026-11-16 against v1.59.2, each time against its own raw documentation.
//!
//! - **Skills**: the cross-vendor `.agents/skills` pool at BOTH scopes —
//!   `<ws>/.agents/skills` (project), `$HOME/.agents/skills` (global).
//!
//!   Goose is the one vendor in this batch that renders to the pool rather
//!   than to its own directory, and the reason is upstream's own wording: a
//!   `.goose/skills/` directory exists but Goose's docs label it
//!   **backward-compatibility**, while naming `.agents/skills` the
//!   **recommended** location. The owner principle prefers a vendor-specific
//!   directory wherever one exists — but not one the vendor itself calls
//!   legacy. Writing the recommended path is the honest read.
//! - **Full pool member, both scopes**, so it is on
//!   [`POOL_CAPABLE_VENDORS`](super::vendor) and passes the scope-blind rule
//!   that keeps Antigravity and Kilo off it. Its
//!   [`skill_fields`](Vendor::skill_fields) registry is empty, which is what
//!   makes one physical pool tree safe to share.
//! - **Rules**: **declined**. `.goosehints` / `AGENTS.md` are monolithic with
//!   no in-file scoping key, so a rule's `paths` has nowhere to land.
//! - **Agents**: `.goose/agents/<name>.md` (project), `~/.goose/agents/<name>.md`
//!   (global), verified 2026-09-27 against `discover_filesystem_sources` in
//!   `crates/goose/src/agents/platform_extensions/summon.rs`. Goose's docs
//!   recommend `.agents/agents/`, but that is Antigravity's project agent dir
//!   too, with a different field set — one physical file two clients read
//!   with different schemas. `.goose/agents/` is scanned first at both scopes
//!   and belongs to Goose alone, so grim writes there. Frontmatter is
//!   `name` (required, the identity), `description`, `model`; `tools` has no
//!   Goose field and drops with a warning. The `goose.*` registry is empty.
//!   `$GOOSE_PATH_ROOT` does not move it: Goose joins `.goose/agents` onto
//!   the real home directory.
//! - **MCP**: **declined**, and the reason is grim's side, not Goose's. Goose
//!   is heavily MCP-based ("extensions"), but its config is **YAML**
//!   (`config.yaml`) and grim splices only JSON and TOML. Adding a YAML splice
//!   engine that can add or remove one `extensions:` key without clobbering
//!   surrounding provider config is a real piece of work, and taking it on
//!   during a stabilization freeze is not this wave's job. Watchlisted.
//!
//! **The macOS config-directory question is deliberately left unresolved**,
//! because nothing grim *writes* depends on it. Goose's docs and its own
//! source disagree about whether the user config root is `~/.config/goose/` on
//! macOS or an Application Support path. That conflict only touches the config
//! file — MCP territory, declined here. Skills and agents are unambiguous at
//! both scopes. Detection OR-s the candidates instead of
//! picking a side: a write path must be exactly one location, but detection is
//! a boolean, so a false negative costs a missed autodetect and nothing else.

use crate::install::native::RenderContext;
use std::path::{Path, PathBuf};

use crate::config::scope::ConfigScope;
use crate::oci::ArtifactKind;
use crate::skill::agent_frontmatter::ParsedAgent;
use crate::skill::rule_frontmatter::ParsedRule;

use super::render::{self, RenderError, RenderedDoc};
use super::vendor::{KindSupport, Vendor, env_dir, global_skills_root, home_dir, provenance, xdg_config_dir};

/// Goose (Block).
pub struct GooseVendor;

impl Vendor for GooseVendor {
    fn name(&self) -> &'static str {
        "goose"
    }

    fn root_dir(&self) -> &'static str {
        ".goose"
    }

    fn kind_support(&self, kind: ArtifactKind) -> KindSupport {
        match kind {
            ArtifactKind::Rule | ArtifactKind::Mcp => KindSupport::Declined,
            // Only Claude and OpenCode host a mod.
            ArtifactKind::Mod => KindSupport::Declined,
            _ => KindSupport::Native,
        }
    }

    fn detect(&self, workspace: &Path, scope: ConfigScope) -> bool {
        match scope {
            // `.goose` is Goose's product-specific project marker. NEVER key on
            // `.agents/` — and that matters most here, precisely because Goose
            // is a genuine pool member: keying on the pool it writes would make
            // it detect itself after its own first install.
            ConfigScope::Project => workspace.join(".goose").exists(),
            // Permissive OR over the contested global roots. Detection writes
            // nothing, so this cannot land a file anywhere wrong.
            ConfigScope::Global => goose_config_roots(env_dir("GOOSE_PATH_ROOT"), xdg_config_dir(), home_dir())
                .iter()
                .any(|p| p.exists()),
        }
    }

    fn skills_root(&self, workspace: &Path, scope: ConfigScope) -> PathBuf {
        match scope {
            ConfigScope::Project => workspace.join(".agents").join("skills"),
            ConfigScope::Global => {
                global_skills_root(home_dir()).unwrap_or_else(|| workspace.join(".agents").join("skills"))
            }
        }
    }

    fn rule_path(&self, workspace: &Path, scope: ConfigScope, name: &str) -> PathBuf {
        // Dead path: `kind_support` declines `Rule`. Defensive location —
        // deliberately under `.goose`, never the shared pool.
        scope_root(workspace, scope).join("rules").join(format!("{name}.md"))
    }

    fn agent_path(&self, workspace: &Path, scope: ConfigScope, name: &str) -> PathBuf {
        scope_root(workspace, scope).join("agents").join(format!("{name}.md"))
    }

    fn skill_index(&self, doc: &str, ctx: &RenderContext) -> Result<Option<RenderedDoc>, RenderError> {
        // Vendor-aware renderer, NOT `render_universal_skill_doc`, even though
        // Goose renders into the shared pool. With an empty registry the two
        // emit byte-identical documents — pinned by
        // `every_pool_capable_vendor_renders_the_universal_skill_bytes`, which
        // compares `.document` — so nothing can leak into the shared file.
        //
        // The difference is warnings: the universal renderer drops every
        // namespaced key SILENTLY, so a `goose.*` key would vanish with no
        // diagnostic. Adding this client reserved the `goose.` prefix, which
        // means a key that used to be plain pass-through data now disappears —
        // silently doing that is the defect, so Goose takes the path that
        // names the key and the client.
        render::render_skill_doc(doc, self, ctx)
    }

    fn rule_index(
        &self,
        _parsed: &ParsedRule,
        _scope: ConfigScope,
        _pinned: &str,
        _ctx: &RenderContext,
    ) -> Result<Option<RenderedDoc>, RenderError> {
        // Never called: rules are skipped at the `kind_support` gate.
        Ok(None)
    }

    fn agent_index(
        &self,
        parsed: &ParsedAgent,
        pinned: &str,
        ctx: &RenderContext,
    ) -> Result<Option<RenderedDoc>, RenderError> {
        // Always a transform: Goose reads `name`, `description` and `model`
        // only. The registry is empty, so nothing is lifted.
        let projection = render::project_agent_with(&parsed.frontmatter, self, ctx)?;
        let mut warnings = projection.warnings;
        if projection.cleaned.tools.is_some() {
            warnings.push(render::tools_cannot_limit_warning(
                projection.cleaned.name.as_str(),
                self.name(),
            ));
        }

        let mut natives: Vec<(&'static str, serde_yaml::Value)> = vec![
            ("name", serde_yaml::Value::String(projection.cleaned.name.to_string())),
            (
                "description",
                serde_yaml::Value::String(projection.cleaned.description.to_string()),
            ),
        ];
        if let Some(model) = &projection.cleaned.model {
            natives.push(("model", serde_yaml::Value::String(model.clone())));
        }

        let mut document = render::agent_frontmatter_block(
            natives,
            projection.lifted,
            &projection.native,
            self.name(),
            &[],
            &mut warnings,
        )?;
        document.push_str(&provenance(pinned));
        document.push_str(&parsed.body);
        Ok(Some(RenderedDoc { document, warnings }))
    }
}

/// Goose's own `.goose` dir for a scope: agents root here, and so does the
/// defensive dead rule path. Skills do NOT — they follow the shared
/// `.agents/skills` pool.
fn scope_root(workspace: &Path, scope: ConfigScope) -> PathBuf {
    match scope {
        ConfigScope::Project => workspace.join(".goose"),
        ConfigScope::Global => goose_root(home_dir()).unwrap_or_else(|| workspace.join(".goose")),
    }
}

/// Goose's user-level `~/.goose`, where its global agents live. The
/// [`PathAnchor`](super::path_anchor) `goose-root` anchor is rooted here.
pub(crate) fn goose_root(home: Option<PathBuf>) -> Option<PathBuf> {
    home.map(|h| h.join(".goose"))
}

/// Every plausible Goose user-level config root, for **detection only**.
///
/// Returned as a list rather than a single path on purpose: upstream's docs
/// and source disagree about the macOS location, and grim writes none of these
/// (skills live in the shared pool, agents under [`goose_root`]; its config
/// is YAML and declined).
/// A boolean "is Goose present" may safely OR over candidates, where a write
/// path may not. `$GOOSE_PATH_ROOT` relocates all of them when set.
///
/// No [`PathAnchor`](super::path_anchor) is rooted here — Goose's anchor is
/// [`goose_root`], which none of these candidates is.
pub(crate) fn goose_config_roots(
    path_root: Option<PathBuf>,
    xdg_config: Option<PathBuf>,
    home: Option<PathBuf>,
) -> Vec<PathBuf> {
    if let Some(root) = path_root {
        return vec![root];
    }
    let mut roots = Vec::new();
    if let Some(xdg) = xdg_config {
        roots.push(xdg.join("goose"));
    }
    if let Some(home) = home {
        // The macOS Application Support location the env-var guide names,
        // added unconditionally — an absent directory simply never matches.
        roots.push(home.join("Library").join("Application Support").join("goose"));
    }
    roots
}

#[cfg(test)]
mod tests {
    //! Specification tests for Goose — shared-pool skills, own-directory agents.
    use super::*;

    #[test]
    fn kind_support_hosts_skills_and_agents_and_declines_the_rest() {
        assert_eq!(GooseVendor.kind_support(ArtifactKind::Skill), KindSupport::Native);
        assert_eq!(GooseVendor.kind_support(ArtifactKind::Agent), KindSupport::Native);
        for kind in [ArtifactKind::Rule, ArtifactKind::Mcp] {
            assert_eq!(GooseVendor.kind_support(kind), KindSupport::Declined, "{kind:?}");
        }
        assert!(
            GooseVendor
                .mcp_config_path(Path::new("/w"), ConfigScope::Project)
                .is_none(),
            "Goose's MCP config is YAML; grim splices only JSON and TOML"
        );
    }

    #[test]
    fn agent_path_is_gooses_own_dir_never_the_shared_agents_pool() {
        // `.agents/agents/` is Antigravity's project agent dir; Goose also
        // reads `.goose/agents/` at both scopes (summon.rs, v1.52.0), so grim
        // writes that Goose-only path and the two clients never share a file.
        let ws = Path::new("/w");
        assert_eq!(
            GooseVendor.agent_path(ws, ConfigScope::Project, "rev"),
            ws.join(".goose/agents/rev.md")
        );
        assert_eq!(
            GooseVendor.agent_path(ws, ConfigScope::Global, "rev"),
            goose_root(home_dir())
                .unwrap_or_else(|| ws.join(".goose"))
                .join("agents/rev.md")
        );
        assert_eq!(goose_root(Some(PathBuf::from("/h"))), Some(PathBuf::from("/h/.goose")));
        assert_eq!(goose_root(None), None);
    }

    fn agent(doc: &str) -> ParsedAgent {
        crate::skill::agent_frontmatter::AgentFrontmatter::parse_doc(doc, Path::new("rev.md")).expect("valid agent")
    }

    #[test]
    fn agent_index_emits_name_description_model_and_warns_it_cannot_limit_tools() {
        let parsed = agent("---\nname: rev\ndescription: d\nmodel: gpt-5\ntools: Read, Grep\n---\nbody\n");
        let out = GooseVendor
            .agent_index(&parsed, "pin", &RenderContext::default())
            .expect("empty registry ⇒ no render error")
            .expect("agents always transform");
        let doc = &out.document;
        assert!(
            doc.starts_with("---\nname: rev\ndescription: d\nmodel: gpt-5\n---\n"),
            "{doc}"
        );
        assert!(!doc.contains("tools"), "Goose has no tools field: {doc}");
        assert!(doc.contains("generated by grim from pin"), "{doc}");
        assert!(doc.ends_with("body\n"), "{doc}");
        assert_eq!(
            out.warnings,
            vec!["agent 'rev' for goose: cannot limit tools; installed with every tool"]
        );
    }

    #[test]
    fn agent_index_without_tools_warns_nothing_and_is_deterministic() {
        let parsed = agent("---\nname: rev\ndescription: d\n---\nbody\n");
        let a = GooseVendor
            .agent_index(&parsed, "pin", &RenderContext::default())
            .unwrap()
            .unwrap();
        assert!(a.warnings.is_empty(), "{:?}", a.warnings);
        assert!(!a.document.contains("model"), "{}", a.document);
        assert_eq!(
            Some(a),
            GooseVendor
                .agent_index(&parsed, "pin", &RenderContext::default())
                .unwrap()
        );
    }

    #[test]
    fn skills_root_is_the_shared_pool_at_both_scopes() {
        let ws = Path::new("/w");
        assert_eq!(
            GooseVendor.skills_root(ws, ConfigScope::Project),
            ws.join(".agents/skills")
        );
        assert_eq!(
            GooseVendor.skills_root(ws, ConfigScope::Global),
            global_skills_root(home_dir()).unwrap_or_else(|| ws.join(".agents/skills")),
            "global lands in the same $HOME-keyed pool the other members share"
        );
    }

    #[test]
    fn is_a_full_pool_member_with_no_skill_fields() {
        // Both halves of the pool contract: on the roster AND declaring no
        // own-namespace skill fields. A fields-declaring member would rewrite
        // the shared file and invalidate every sibling's stored content_hash.
        assert!(GooseVendor.pool_capable());
        assert!(GooseVendor.skill_fields().is_empty());
    }

    #[test]
    fn skill_index_bytes_match_the_universal_render() {
        // Byte-identical DOCUMENT to what the other pool members write — they
        // all share one physical file, so any divergence would be a write
        // conflict. Only `.document` is compared: warnings are advisory and
        // never reach disk, which is what lets Goose take the vendor-aware
        // renderer for its diagnostics without leaving the pool.
        let doc = "---\nname: s\ndescription: d\nmetadata:\n  keywords: a,b\n  claude.model: opus\n---\n# body\n";
        let mine = GooseVendor
            .skill_index(doc, &RenderContext::default())
            .expect("no registry ⇒ no render error")
            .expect("namespaced metadata ⇒ rendered");
        let universal =
            render::render_universal_skill_doc(doc, &RenderContext::default()).expect("namespaced metadata ⇒ rendered");
        assert_eq!(mine.document, universal.document);
    }

    #[test]
    fn an_own_namespace_skill_key_warns_by_name_instead_of_vanishing() {
        // Adding this client reserved the `goose.` prefix, so a key that was
        // plain pass-through data under earlier grim versions now drops. The
        // drop is unavoidable; doing it silently is not — a user would read it
        // as a bug. The universal pool renderer emits no warnings at all, which
        // is exactly why Goose does not use it.
        let doc = "---\nname: s\ndescription: d\nmetadata:\n  goose.made-up: x\n---\n# body\n";
        let out = GooseVendor
            .skill_index(doc, &RenderContext::default())
            .expect("empty registry ⇒ no render error")
            .expect("namespaced metadata ⇒ rendered");
        assert!(
            out.warnings
                .iter()
                .any(|w| w.contains("goose.made-up") && w.contains("goose")),
            "the warning must name the dropped key and the client: {:?}",
            out.warnings
        );
        assert!(
            !out.document.contains("goose.made-up"),
            "and the key must still be dropped: {}",
            out.document
        );
        // The silent path, for contrast — this is what the switch avoids.
        assert!(
            render::render_universal_skill_doc(doc, &RenderContext::default())
                .expect("rendered")
                .warnings
                .is_empty(),
            "pool renderer is silent by construction; that is the defect Goose sidesteps"
        );
    }

    #[test]
    fn detect_project_follows_dot_goose_never_the_pool_it_writes() {
        // The trap this closes: Goose renders INTO `.agents/skills`, so keying
        // detection on that dir would make its own first install turn
        // detection on permanently.
        let tmp = tempfile::tempdir().unwrap();
        let w = tmp.path();
        assert!(!GooseVendor.detect(w, ConfigScope::Project));
        std::fs::create_dir_all(w.join(".agents/skills")).unwrap();
        assert!(
            !GooseVendor.detect(w, ConfigScope::Project),
            "the pool Goose itself writes must never make it detected"
        );
        std::fs::create_dir_all(w.join(".goose")).unwrap();
        assert!(GooseVendor.detect(w, ConfigScope::Project));
    }

    #[test]
    fn goose_config_roots_ors_candidates_and_path_root_overrides_all() {
        let home = PathBuf::from("/home/u");
        let xdg = PathBuf::from("/home/u/.config");

        let roots = goose_config_roots(None, Some(xdg.clone()), Some(home.clone()));
        assert!(roots.contains(&xdg.join("goose")), "XDG candidate present: {roots:?}");
        assert!(
            roots.contains(&home.join("Library/Application Support/goose")),
            "macOS candidate present: {roots:?}"
        );

        // `$GOOSE_PATH_ROOT` relocates everything — it replaces the candidate
        // set rather than joining it, so a user who set it is not also probed
        // at the default locations.
        assert_eq!(
            goose_config_roots(Some(PathBuf::from("/ovr")), Some(xdg), Some(home)),
            vec![PathBuf::from("/ovr")]
        );
        assert!(goose_config_roots(None, None, None).is_empty());
    }
}
