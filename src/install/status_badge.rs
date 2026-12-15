// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! The single source of truth for an artifact's install badge.
//!
//! `search` and `tui` both annotate a catalog repository with how it
//! relates to the current scope's lock + install-state. The badge overlaps
//! `grim status`'s ladder (`status.rs::derive_state`) without being the
//! same one: `Pending` is badge-only and has no `ArtifactStatus`
//! counterpart, and `derive_state`'s `Stale` has no badge counterpart
//! either. This helper factors the lock/install-state comparison so the
//! badge is computed once, not duplicated. The catalog is keyed by
//! repository path (no config binding name), so this matches a
//! lock/install record by its pinned repository rather than by the
//! config key.

use crate::install::client_target::ClientTarget;
use crate::install::install_state::{ClientOutput, InstallState, active_outputs};
use crate::install::path_anchor::{AnchorRoots, Containment};
use crate::install::settings_phase::report_fence;
use crate::install::target::InstallTarget;
use crate::lock::grimoire_lock::GrimoireLock;
use crate::lock::locked_artifact::LockedArtifact;
use crate::lock::locked_bundle::LockedBundle;
use crate::oci::ArtifactKind;
use std::collections::BTreeSet;

/// The install status of a catalog repository relative to the scope.
///
/// Closed internal enum (the binary is the only consumer) — matches stay
/// total, no `#[non_exhaustive]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusBadge {
    /// Declared, locked, recorded, and on-disk content matches.
    Installed,
    /// Not declared/locked/installed in this scope.
    NotInstalled,
    /// Locked + installed, but the lock pin advanced past the install
    /// record (a newer digest is locked than what is on disk).
    Outdated,
    /// Installed but the on-disk content drifted from the recorded hash.
    Modified,
    /// Installed and intact at the locked pin, but an install would still
    /// write something, for either of two reasons: a client present that the
    /// record never covered, or a render-layout move. Materialization drift —
    /// `grim install` clears it. A deleted output is **not** pending: an
    /// absent file drops the badge to `NotInstalled` (`grim status` reports
    /// `missing`).
    Pending,
}

impl std::fmt::Display for StatusBadge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Installed => "installed",
            Self::NotInstalled => "not-installed",
            Self::Outdated => "outdated",
            Self::Modified => "modified",
            Self::Pending => "pending",
        })
    }
}

/// What a plain `grim install` records nothing for now: hook clients whose
/// verdict is a cause the install gate refuses on, and settings packages held
/// whole.
#[derive(Debug, Default)]
pub struct Held {
    hook_clients: BTreeSet<(String, String)>,
    settings: BTreeSet<String>,
}

impl Held {
    /// Hold `client` of the hook `name`.
    pub fn hold_hook_client(&mut self, name: &str, client: &str) {
        self.hook_clients.insert((name.to_string(), client.to_string()));
    }

    /// Hold the settings package `name` whole.
    pub fn hold_settings(&mut self, name: &str) {
        self.settings.insert(name.to_string());
    }

    /// Whether an install leaves `client` of this hook alone.
    pub fn client(&self, kind: ArtifactKind, name: &str, client: &str) -> bool {
        kind == ArtifactKind::Hook && self.hook_clients.contains(&(name.to_string(), client.to_string()))
    }

    /// Whether an install writes nothing of this artifact: a held settings
    /// package, or a hook every expected client of which is held.
    pub fn whole(&self, kind: ArtifactKind, name: &str, target: &InstallTarget) -> bool {
        match kind {
            ArtifactKind::Settings => self.settings.contains(name),
            ArtifactKind::Hook => {
                let clients = crate::install::expected_outputs::expected_clients(kind, name, target);
                !clients.is_empty() && clients.iter().all(|c| self.client(kind, name, c.as_str()))
            }
            _ => false,
        }
    }
}

/// Derive the badge for the repository `registry/repository` from the
/// scope's lock and install-state.
///
/// Precedence: no lock/install record ⇒ not-installed; a recorded output
/// that drifted ⇒ modified; the locked pin ahead of the recorded pin ⇒
/// outdated; an install would still write something ⇒ pending; otherwise
/// installed. Those rungs order as `status.rs::derive_state` does, but the
/// two ladders are not interchangeable: `pending` is appended here and has
/// no `derive_state` counterpart, and `derive_state`'s `Stale` (the lock's
/// declaration hash no longer matching the config) is not a badge at all.
///
/// `Pending` sits **last**, so it only ever replaces what would have been
/// `Installed`: a row that is modified or outdated has a louder problem, and
/// the remedy for those (`install --force`, `update`) re-materializes the
/// pending outputs anyway.
///
/// `target` is what `grim install` would resolve for this scope — a
/// different question from `active`, which is the permissive
/// "which clients might be present" set used to reconcile *recorded*
/// outputs. Passing `active` here would ask whether a detectable client has
/// files, which `adr_vendor_config_and_selection.md` D5 established is not
/// soundly answerable; `target` asks what an install would do, which is.
/// `None` skips the pending check entirely (callers without a resolvable
/// scope keep the pre-existing four-badge behaviour).
#[expect(
    clippy::too_many_arguments,
    reason = "the lock, the install state and the held verdicts each arrive whole"
)]
pub fn derive_badge(
    registry: &str,
    repository: &str,
    lock: Option<&GrimoireLock>,
    state: &InstallState,
    roots: &AnchorRoots,
    active: &[ClientTarget],
    target: Option<&InstallTarget>,
    held: &Held,
) -> StatusBadge {
    let Some(lock) = lock else {
        return StatusBadge::NotInstalled;
    };
    let Some(locked) = find_by_repo(lock, registry, repository) else {
        return find_bundle_by_repo(lock, registry, repository).map_or(StatusBadge::NotInstalled, |row| {
            let mut visited = BTreeSet::from([row.name.as_str()]);
            bundle_badge(lock, row, state, roots, active, target, held, &mut visited)
        });
    };
    artifact_badge(locked, registry, repository, state, roots, active, target, held)
}

/// The badge of one locked artifact: the ladder [`derive_badge`] documents.
#[expect(
    clippy::too_many_arguments,
    reason = "the lock, the install state and the held verdicts each arrive whole"
)]
fn artifact_badge(
    locked: &LockedArtifact,
    registry: &str,
    repository: &str,
    state: &InstallState,
    roots: &AnchorRoots,
    active: &[ClientTarget],
    target: Option<&InstallTarget>,
    held: &Held,
) -> StatusBadge {
    let Some(record) = state.iter_records().find(|r| {
        r.source
            .pinned()
            .is_some_and(|p| p.registry() == registry && p.repository() == repository)
    }) else {
        return StatusBadge::NotInstalled;
    };

    // Reconcile against the active client set: an output for a client removed
    // since install is ignored. With no output for any active client the
    // repository is not installed here.
    let mut outputs: Vec<&ClientOutput> = active_outputs(&record.outputs, active).collect();
    // A file the fence refuses is left out unread: the repository may have
    // placed it, and a read of it can block the browse for good.
    if let Some(fence) = report_fence(record, state) {
        outputs.retain(|out| !fence.refuses(out, roots));
    }
    // A record that holds no output at all, for a kind no selected client hosts,
    // is what an install leaves; it reads as installed rather than as absent.
    let installed_unhosted = record.outputs.is_empty()
        && target.is_some_and(|t| crate::install::expected_outputs::unhosted(record.kind, &record.name, t));
    if outputs.is_empty() && !installed_unhosted {
        return StatusBadge::NotInstalled;
    }

    // An unresolvable anchored target (corrupt `relative`, anchor root
    // absent on this machine) absorbs to NotInstalled — a read-only badge
    // never `?`-propagates an `AnchorError`. Entry outputs (MCP config
    // registrations) count as present only when the managed entry resolves.
    for out in &outputs {
        match out.is_present(record.kind, roots, Containment::AllowRelocatedAncestor) {
            Ok(true) => {}
            Ok(false) | Err(_) => return StatusBadge::NotInstalled,
        }
    }
    for out in &outputs {
        match out.current_hash(record.kind, roots, Containment::AllowRelocatedAncestor) {
            Ok(actual) if actual != out.content_hash => return StatusBadge::Modified,
            Ok(_) => {}
            Err(_) => return StatusBadge::NotInstalled,
        }
    }
    if !record.source.eq_content(&locked.source) {
        return StatusBadge::Outdated;
    }
    // Intact and at the locked pin — the only thing left that an install
    // would still do is materialize an output the record never covered.
    let pending = target.is_some_and(|t| {
        crate::install::expected_outputs::pending_outputs(Some(record), record.kind, &record.name, t, roots, None)
            .iter()
            .any(|(client, _)| !held.client(record.kind, &record.name, client.as_str()))
            || mod_client_unwritten(record, locked, t)
    });
    if pending {
        StatusBadge::Pending
    } else {
        StatusBadge::Installed
    }
}

/// Whether a mod row serves a client the target names that has no recorded
/// output and that an install would write. `pending_outputs` knows nothing of a mod, whose store
/// record this reads.
pub(crate) fn mod_client_unwritten(
    record: &crate::install::install_state::InstallRecord,
    locked: &LockedArtifact,
    target: &InstallTarget,
) -> bool {
    use crate::install::mod_phase::{ModHosting, mod_hosting};
    record.kind == ArtifactKind::Mod
        && target.clients().iter().any(|client| {
            !record.outputs.iter().any(|o| o.client == client.as_str())
                && matches!(
                    mod_hosting(
                        *client,
                        &locked.name,
                        &locked.clients,
                        target.plugin_api(),
                        target.workspace(),
                        target.scope(),
                    ),
                    ModHosting::Hosted
                )
        })
}

/// A bundle has no install record: its badge is its members', through nested
/// bundle rows. Any `modified` member wins, then `outdated`, then a member an
/// install would still write (`not-installed` or `pending`) gives `pending`.
/// `visited` ends a malformed cyclic lock.
#[expect(
    clippy::too_many_arguments,
    reason = "the lock, the install state and the held verdicts each arrive whole"
)]
fn bundle_badge<'a>(
    lock: &'a GrimoireLock,
    row: &'a LockedBundle,
    state: &InstallState,
    roots: &AnchorRoots,
    active: &[ClientTarget],
    target: Option<&InstallTarget>,
    held: &Held,
    visited: &mut BTreeSet<&'a str>,
) -> StatusBadge {
    let (mut modified, mut outdated, mut pending) = (false, false, false);
    for member in &row.members {
        let badge = if member.kind == ArtifactKind::Bundle {
            match lock.bundles.iter().find(|b| b.name == member.name) {
                Some(nested) if visited.insert(nested.name.as_str()) => {
                    bundle_badge(lock, nested, state, roots, active, target, held, visited)
                }
                Some(_) => continue,
                None => StatusBadge::NotInstalled,
            }
        } else {
            match lock
                .iter_artifacts()
                .find(|a| a.kind == member.kind && a.name == member.name)
            {
                Some(artifact) => match artifact.source.pinned() {
                    Some(p) => {
                        let badge = artifact_badge(
                            artifact,
                            p.registry(),
                            p.repository(),
                            state,
                            roots,
                            active,
                            target,
                            held,
                        );
                        if badge == StatusBadge::NotInstalled
                            && target.is_some_and(|t| held.whole(member.kind, &member.name, t))
                        {
                            continue;
                        }
                        badge
                    }
                    None => continue,
                },
                None => StatusBadge::NotInstalled,
            }
        };
        match badge {
            StatusBadge::Modified => modified = true,
            StatusBadge::Outdated => outdated = true,
            StatusBadge::NotInstalled | StatusBadge::Pending => pending = true,
            StatusBadge::Installed => {}
        }
    }
    if modified {
        StatusBadge::Modified
    } else if outdated {
        StatusBadge::Outdated
    } else if pending {
        StatusBadge::Pending
    } else {
        StatusBadge::Installed
    }
}

/// The `[[bundle]]` row whose pin is in `registry/repository`, declared or nested.
fn find_bundle_by_repo<'a>(lock: &'a GrimoireLock, registry: &str, repository: &str) -> Option<&'a LockedBundle> {
    lock.bundles.iter().find(|b| {
        b.pinned()
            .is_some_and(|p| p.registry() == registry && p.repository() == repository)
    })
}

/// Find the locked artifact whose pin is in `registry/repository`.
///
/// Iterates **every** kind through [`GrimoireLock::iter_artifacts`] rather
/// than chaining the lists by hand, so an installed artifact of any kind is
/// not incorrectly reported as `NotInstalled` (SC-04 was the agent case; the
/// hook case shipped the same defect).
///
/// The hand-maintained chain is deliberately gone. It omitted `hooks`, and
/// that is the **fifth** time in this codebase that a per-kind fan-out
/// silently missed a kind — the others were `prune`'s declared set, the
/// `remove`/`uninstall` kind match, `drop_from_lock`, and
/// `evict_bundle_members`. Each was invisible until someone exercised the
/// missing kind, because a chain that compiles cannot say what it forgot.
/// `iter_artifacts` cannot drift, so adding a sixth kind never has to
/// remember this file.
fn find_by_repo<'a>(lock: &'a GrimoireLock, registry: &str, repository: &str) -> Option<&'a LockedArtifact> {
    lock.iter_artifacts().find(|a| {
        a.source
            .pinned()
            .is_some_and(|p| p.registry() == registry && p.repository() == repository)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::content_hash::content_hash;
    use crate::install::install_state::{ClientOutput, InstallRecord};
    use crate::install::path_anchor::{AnchorRoots, AnchoredPath, PathAnchor};
    use crate::lock::grimoire_lock::LockMetadata;
    use crate::lock::lock_version::LockVersion;
    use crate::lock::locked_bundle::{LockedBundle, LockedBundleSource};
    use crate::oci::bundle::BundleMember;
    use crate::oci::pinned_identifier::PinnedIdentifier;
    use crate::oci::{Algorithm, ArtifactKind, Digest, Identifier};
    use std::path::PathBuf;

    fn pinned(repo: &str, byte: char) -> PinnedIdentifier {
        let id = Identifier::new_registry(repo, "localhost:5000")
            .clone_with_digest(Digest::Sha256(std::iter::repeat_n(byte, 64).collect()));
        PinnedIdentifier::try_from(id).unwrap()
    }

    /// Build `AnchorRoots` with `workspace` set to `ws`, other roots absent.
    fn roots(ws: &std::path::Path) -> AnchorRoots {
        AnchorRoots {
            workspace: ws.to_path_buf(),
            grim_home: ws.to_path_buf(),
            vendor_roots: Default::default(),
            opencode_skills: None,
            claude_user_dir: None,
            agents_skills: None,
        }
    }

    fn lock_with(repo: &str, byte: char) -> GrimoireLock {
        GrimoireLock {
            hooks: vec![],
            settings: vec![],
            metadata: LockMetadata {
                lock_version: LockVersion::V1,
                declaration_hash_version: 1,
                declaration_hash: format!("sha256:{}", "d".repeat(64)),
                generated_by: "grim test".to_string(),
                generated_at: "2026-01-01T00:00:00Z".to_string(),
            },
            skills: vec![LockedArtifact::direct(
                "x".to_string(),
                ArtifactKind::Skill,
                pinned(repo, byte),
            )],
            rules: vec![],
            agents: vec![],
            mcp: vec![],
            bundles: vec![],
            mods: Vec::new(),
        }
    }

    /// **Every kind the lock can hold is reachable by `find_by_repo`.**
    ///
    /// The regression this pins is the hand-maintained chain that searched
    /// `skills → rules → agents → mcp` and omitted `hooks`, so every installed
    /// hook badged `NotInstalled` in `grim search`, the TUI search rows, and
    /// the deprecated-row filter. Asserting per-kind rather than only for
    /// `hooks` is the point: a chain can forget any kind, and this loop fails
    /// for whichever one a future edit drops. It also fails if a **new** kind
    /// is added to `ArtifactKind` and not to the lock's own iterator, because
    /// the match below is total.
    #[test]
    fn every_locked_kind_is_findable_by_repo() {
        for kind in crate::oci::ArtifactKind::ALL {
            // A bundle is a `[[bundle]]` row, not a locked artifact, so
            // `find_by_repo` has nothing to find; `find_bundle_by_repo` does.
            if kind == crate::oci::ArtifactKind::Bundle {
                continue;
            }
            let repo = "acme/thing";
            let artifact = LockedArtifact::direct("x".to_string(), kind, pinned(repo, 'a'));
            let mut lock = lock_with(repo, 'a');
            lock.skills.clear();
            match kind {
                crate::oci::ArtifactKind::Skill => lock.skills.push(artifact),
                crate::oci::ArtifactKind::Rule => lock.rules.push(artifact),
                crate::oci::ArtifactKind::Agent => lock.agents.push(artifact),
                crate::oci::ArtifactKind::Mcp => lock.mcp.push(artifact),
                crate::oci::ArtifactKind::Hook => lock.hooks.push(artifact),
                crate::oci::ArtifactKind::Settings => lock.settings.push(artifact),
                crate::oci::ArtifactKind::Mod => lock.mods.push(artifact),
                crate::oci::ArtifactKind::Bundle => unreachable!("skipped above"),
            }
            assert!(
                find_by_repo(&lock, "localhost:5000", repo).is_some(),
                "a locked {kind:?} must be findable by repo; a per-kind chain that omits it \
                 badges every installed artifact of that kind as NotInstalled"
            );
        }
    }

    fn bundle_row(name: &str, repo: &str, members: &[(ArtifactKind, &str)], transitive: bool) -> LockedBundle {
        LockedBundle {
            name: name.to_string(),
            source: LockedBundleSource::Registry {
                repo: format!("localhost:5000/{repo}"),
                tag: "1".to_string(),
                pinned: pinned(repo, 'c'),
            },
            members: members
                .iter()
                .map(|(kind, member)| BundleMember {
                    kind: *kind,
                    name: (*member).to_string(),
                    id: format!("localhost:5000/acme/{member}:1"),
                })
                .collect(),
            transitive,
        }
    }

    fn bundle_badge(lock: &GrimoireLock, st: &InstallState, ws: &std::path::Path, repo: &str) -> StatusBadge {
        derive_badge(
            "localhost:5000",
            repo,
            Some(lock),
            st,
            &roots(ws),
            &[ClientTarget::Claude],
            None,
            &Held::default(),
        )
    }

    /// A bundle has a `[[bundle]]` row and no install record: its badge is its
    /// members', so a declared bundle whose members are installed reads
    /// `installed`, and one member missing from the install state reads
    /// `pending`.
    #[test]
    fn a_declared_bundle_takes_its_members_badge() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        std::fs::write(ws.join("x.md"), b"canonical\n").unwrap();
        let st = state_with("acme/x", 'a', ws, "x.md");
        let mut lock = lock_with("acme/x", 'a');
        lock.bundles
            .push(bundle_row("suite", "acme/suite", &[(ArtifactKind::Skill, "x")], false));

        assert_eq!(bundle_badge(&lock, &st, ws, "acme/suite"), StatusBadge::Installed);

        let empty = InstallState::empty(std::path::Path::new("/tmp/s.json"));
        assert_eq!(bundle_badge(&lock, &empty, ws, "acme/suite"), StatusBadge::Pending);

        std::fs::write(ws.join("x.md"), b"hand edited\n").unwrap();
        assert_eq!(bundle_badge(&lock, &st, ws, "acme/suite"), StatusBadge::Modified);
    }

    /// A rule no selected client hosts installs as a record with zero outputs;
    /// that reads `installed` once install has run, and `pending` before.
    #[test]
    fn a_rule_no_client_hosts_reads_installed_with_a_record() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let target = InstallTarget::new(
            ws,
            crate::config::scope::ConfigScope::Project,
            vec![ClientTarget::Codex],
        );
        let mut lock = lock_with("acme/x", 'a');
        lock.skills.clear();
        lock.rules.push(LockedArtifact::direct(
            "x".to_string(),
            ArtifactKind::Rule,
            pinned("acme/x", 'a'),
        ));
        lock.bundles
            .push(bundle_row("suite", "acme/suite", &[(ArtifactKind::Rule, "x")], false));
        let badge = |st: &InstallState, repo: &str| {
            derive_badge(
                "localhost:5000",
                repo,
                Some(&lock),
                st,
                &roots(ws),
                &[ClientTarget::Codex],
                Some(&target),
                &Held::default(),
            )
        };

        let mut recorded = InstallState::empty(std::path::Path::new("/tmp/s.json"));
        recorded.record(InstallRecord {
            kind: ArtifactKind::Rule,
            name: "x".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned("acme/x", 'a')),
            dev: false,
            outputs: vec![],
        });
        assert_eq!(badge(&recorded, "acme/x"), StatusBadge::Installed, "the rule row");
        assert_eq!(badge(&recorded, "acme/suite"), StatusBadge::Installed, "the bundle row");

        let empty = InstallState::empty(std::path::Path::new("/tmp/s.json"));
        assert_eq!(badge(&empty, "acme/x"), StatusBadge::NotInstalled);
        assert_eq!(
            badge(&empty, "acme/suite"),
            StatusBadge::Pending,
            "no record stays pending"
        );
    }

    /// A nested bundle row (`transitive`) answers through its own members, and
    /// a cyclic lock ends.
    #[test]
    fn a_nested_bundle_answers_through_its_members() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        std::fs::write(ws.join("x.md"), b"canonical\n").unwrap();
        let st = state_with("acme/x", 'a', ws, "x.md");
        let mut lock = lock_with("acme/x", 'a');
        lock.bundles.push(bundle_row(
            "suite",
            "acme/suite",
            &[(ArtifactKind::Bundle, "mid"), (ArtifactKind::Bundle, "suite")],
            false,
        ));
        lock.bundles
            .push(bundle_row("mid", "acme/mid", &[(ArtifactKind::Skill, "x")], true));

        assert_eq!(bundle_badge(&lock, &st, ws, "acme/suite"), StatusBadge::Installed);
        assert_eq!(bundle_badge(&lock, &st, ws, "acme/mid"), StatusBadge::Installed);

        std::fs::write(ws.join("x.md"), b"hand edited\n").unwrap();
        assert_eq!(bundle_badge(&lock, &st, ws, "acme/suite"), StatusBadge::Modified);
    }

    /// `client`'s recorded settings value `m` at `pointer` in `relative`.
    fn settings_output(client: &str, root: &'static str, relative: &str, pointer: &str) -> ClientOutput {
        ClientOutput {
            client: client.to_string(),
            target: AnchoredPath {
                anchor: PathAnchor::VendorRoot(root),
                relative: relative.to_string(),
            },
            content_hash: crate::install::install_state::settings_value_hash(&serde_json::json!("m")),
            support_dir: None,
            entry: Some(pointer.to_string()),
            adopted: false,
            element: None,
        }
    }

    /// A global settings output the root fence refuses is left out unread, like
    /// an inactive client's: the badge has no rung for a refused file, and the
    /// intact rest still answers.
    #[test]
    fn a_settings_output_the_fence_refuses_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        std::fs::write(ws.join("settings.json"), r#"{"model": "m"}"#).unwrap();
        let mut roots = roots(ws);
        roots.vendor_roots.insert("copilot", ws.to_path_buf());
        roots.vendor_roots.insert("kiro", PathBuf::from("kiro-rel"));
        let repo = "acme/team";
        let mut lock = lock_with(repo, 'a');
        let locked = lock.skills.remove(0);
        lock.settings.push(LockedArtifact::direct(
            locked.name,
            ArtifactKind::Settings,
            pinned(repo, 'a'),
        ));
        // `empty` keeps settings records inline, as a global state does.
        let mut state = InstallState::empty(&ws.join("global.json"));
        state.record(InstallRecord {
            kind: ArtifactKind::Settings,
            name: "x".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned(repo, 'a')),
            dev: false,
            outputs: vec![
                settings_output("copilot", "copilot", "settings.json", "/model"),
                settings_output("kiro", "kiro", "settings/cli.json", "/chat.defaultModel"),
            ],
        });
        let active = [ClientTarget::Copilot, ClientTarget::Kiro];

        let badge = derive_badge(
            "localhost:5000",
            repo,
            Some(&lock),
            &state,
            &roots,
            &active,
            None,
            &Held::default(),
        );

        assert_eq!(badge, StatusBadge::Installed);
    }

    /// Build an `InstallState` with one `Workspace`-anchored `ClientOutput`.
    /// `target_rel` is the relative path under `workspace`; `workspace` is
    /// the absolute root (needed so `content_hash` can read the actual file).
    fn state_with(repo: &str, byte: char, workspace: &std::path::Path, target_rel: &str) -> InstallState {
        let abs = workspace.join(target_rel);
        let mut st = InstallState::empty(std::path::Path::new("/tmp/s.json"));
        st.record(InstallRecord {
            kind: ArtifactKind::Skill,
            name: "x".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(pinned(repo, byte)),
            dev: false,
            outputs: vec![ClientOutput {
                client: "claude".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: target_rel.to_string(),
                },
                content_hash: content_hash(&abs).unwrap(),
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        });
        st
    }

    /// `Pending` replaces `Installed` and nothing else. A row with a louder
    /// problem keeps reporting it — and the remedy for those re-materializes
    /// the pending outputs anyway, so promoting `Pending` over them would
    /// hide the actionable state behind the advisory one.
    #[test]
    fn pending_only_ever_replaces_installed() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let target_rel = "x.md";
        let file = ws.join(target_rel);
        std::fs::write(&file, b"canonical\n").unwrap();
        let st = state_with("acme/x", 'a', ws, target_rel);
        let roots = roots(ws);
        // The record covers claude only; an install targeting claude AND
        // copilot would still write copilot's output.
        let target = InstallTarget::new(
            ws,
            crate::config::scope::ConfigScope::Project,
            vec![ClientTarget::Claude, ClientTarget::Copilot],
        );
        let badge = |lock_byte: char| {
            derive_badge(
                "localhost:5000",
                "acme/x",
                Some(&lock_with("acme/x", lock_byte)),
                &st,
                &roots,
                &[ClientTarget::Claude],
                Some(&target),
                &Held::default(),
            )
        };

        assert_eq!(badge('a'), StatusBadge::Pending, "intact + uncovered client ⇒ pending");
        assert_eq!(badge('b'), StatusBadge::Outdated, "an advanced pin still wins");

        std::fs::write(&file, b"hand edited\n").unwrap();
        assert_eq!(badge('a'), StatusBadge::Modified, "a local edit still wins");
    }

    fn hook_target(ws: &std::path::Path) -> InstallTarget {
        InstallTarget::new(
            ws,
            crate::config::scope::ConfigScope::Global,
            vec![ClientTarget::Claude, ClientTarget::Codex],
        )
    }

    fn hook_lock() -> GrimoireLock {
        let mut lock = lock_with("acme/x", 'a');
        lock.skills.clear();
        lock.hooks.push(LockedArtifact::direct(
            "x".to_string(),
            ArtifactKind::Hook,
            pinned("acme/x", 'a'),
        ));
        lock
    }

    fn held_hook(clients: &[&str]) -> Held {
        let mut held = Held::default();
        for client in clients {
            held.hold_hook_client("x", client);
        }
        held
    }

    /// A bundle whose only unwritten member is a hook every expected client of
    /// which is held is no install work; the same lock without the hold is.
    #[test]
    fn a_bundle_of_a_fully_held_hook_reads_installed() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let target = hook_target(ws);
        let mut lock = hook_lock();
        lock.bundles
            .push(bundle_row("suite", "acme/suite", &[(ArtifactKind::Hook, "x")], false));
        let empty = InstallState::empty(std::path::Path::new("/tmp/s.json"));
        let badge = |held: &Held| {
            derive_badge(
                "localhost:5000",
                "acme/suite",
                Some(&lock),
                &empty,
                &roots(ws),
                &[ClientTarget::Claude],
                Some(&target),
                held,
            )
        };

        assert_eq!(badge(&held_hook(&["claude", "codex"])), StatusBadge::Installed);
        assert_eq!(badge(&Held::default()), StatusBadge::Pending);
        assert_eq!(
            badge(&held_hook(&["claude"])),
            StatusBadge::Pending,
            "one client still writes"
        );
    }

    /// A hook recorded for Claude whose other expected client is held has no
    /// pending output left.
    #[test]
    fn a_held_client_of_a_recorded_hook_is_not_pending() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        std::fs::write(ws.join("x.md"), b"canonical\n").unwrap();
        let target = hook_target(ws);
        let mut record = state_with("acme/x", 'a', ws, "x.md")
            .iter_records()
            .next()
            .unwrap()
            .clone();
        record.kind = ArtifactKind::Hook;
        let mut st = InstallState::empty(std::path::Path::new("/tmp/s.json"));
        st.record(record);
        let lock = hook_lock();
        let badge = |held: &Held| {
            derive_badge(
                "localhost:5000",
                "acme/x",
                Some(&lock),
                &st,
                &roots(ws),
                &[ClientTarget::Claude],
                Some(&target),
                held,
            )
        };

        assert_eq!(badge(&Held::default()), StatusBadge::Pending);
        assert_eq!(badge(&held_hook(&["codex"])), StatusBadge::Installed);
    }

    #[test]
    fn whole_needs_every_expected_client_held_and_only_a_hook_or_settings() {
        let dir = tempfile::tempdir().unwrap();
        let target = hook_target(dir.path());

        assert!(held_hook(&["claude", "codex"]).whole(ArtifactKind::Hook, "x", &target));
        assert!(!held_hook(&["claude"]).whole(ArtifactKind::Hook, "x", &target));
        assert!(!held_hook(&["claude", "codex"]).whole(ArtifactKind::Skill, "x", &target));
        let mut settings = Held::default();
        settings.hold_settings("x");
        assert!(settings.whole(ArtifactKind::Settings, "x", &target));
        assert!(!settings.whole(ArtifactKind::Hook, "x", &target));
    }

    /// A mod lock row serving `served`, recorded with a Claude output only.
    fn mod_fixture(ws: &std::path::Path, served: &[&str]) -> (GrimoireLock, InstallState) {
        let mut lock = lock_with("acme/x", 'a');
        let mut row = lock.skills.remove(0);
        row.kind = ArtifactKind::Mod;
        row.clients = served.iter().map(|c| (*c).to_string()).collect();
        lock.mods.push(row);
        let mut rec = state_with("acme/x", 'a', ws, "x.md")
            .iter_records()
            .next()
            .unwrap()
            .clone();
        rec.kind = ArtifactKind::Mod;
        rec.outputs[0].content_hash =
            crate::install::install_state::own_file_hash(&std::fs::read(ws.join("x.md")).unwrap());
        let mut st = InstallState::empty(std::path::Path::new("/tmp/s.json"));
        st.record(rec);
        (lock, st)
    }

    fn mod_badge(
        lock: &GrimoireLock,
        st: &InstallState,
        ws: &std::path::Path,
        clients: &[&str],
        api: Option<&str>,
    ) -> StatusBadge {
        let mut vendors = std::collections::BTreeMap::new();
        if let Some(api) = api {
            vendors.insert(
                "opencode".to_string(),
                crate::config::declaration::VendorOptions {
                    plugin_api: Some(api.to_string()),
                    ..Default::default()
                },
            );
        }
        let names: Vec<String> = clients.iter().map(|c| (*c).to_string()).collect();
        let target = InstallTarget::parse_with_global(
            ws,
            crate::config::scope::ConfigScope::Project,
            &names,
            &[],
            &[],
            &vendors,
        )
        .unwrap();
        derive_badge(
            "localhost:5000",
            "acme/x",
            Some(lock),
            st,
            &roots(ws),
            &[ClientTarget::Claude],
            Some(&target),
            &Held::default(),
        )
    }

    /// A mod written for Claude only reads `Pending` when the target also names
    /// a served client an install would write; a `v1` opt-out is not pending.
    /// `pending_outputs` knows nothing of a mod.
    #[test]
    fn a_mod_with_an_unwritten_served_client_reads_pending_unless_opted_out() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        std::fs::write(ws.join("x.md"), b"canonical\n").unwrap();
        let (lock, st) = mod_fixture(ws, &["claude", "opencode"]);
        assert_eq!(
            mod_badge(&lock, &st, ws, &["claude", "opencode"], Some("v2")),
            StatusBadge::Pending,
            "plugin_api v2"
        );
        assert_eq!(
            mod_badge(&lock, &st, ws, &["claude", "opencode"], None),
            StatusBadge::Pending,
            "plugin_api unset: opencode hosts"
        );
        assert_eq!(
            mod_badge(&lock, &st, ws, &["claude", "opencode"], Some("v1")),
            StatusBadge::Installed,
            "plugin_api v1: a chosen opt-out is not pending"
        );
    }

    #[test]
    fn a_mod_never_reads_pending_for_a_client_it_does_not_serve() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        std::fs::write(ws.join("x.md"), b"canonical\n").unwrap();
        let (lock, st) = mod_fixture(ws, &["claude"]);
        assert_eq!(
            mod_badge(&lock, &st, ws, &["claude", "opencode"], Some("v2")),
            StatusBadge::Installed,
            "the lock row serves claude only"
        );
        let (lock, st) = mod_fixture(ws, &["claude", "opencode"]);
        assert_eq!(
            mod_badge(&lock, &st, ws, &["claude"], Some("v2")),
            StatusBadge::Installed,
            "the target names claude only"
        );
    }

    #[test]
    fn a_mod_keeps_a_louder_badge_over_pending() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let file = ws.join("x.md");
        std::fs::write(&file, b"canonical\n").unwrap();
        let (mut lock, st) = mod_fixture(ws, &["claude", "opencode"]);
        let advanced = pinned("acme/x", 'b');
        lock.mods[0].source = crate::lock::locked_source::LockedSource::Registry(advanced);
        assert_eq!(
            mod_badge(&lock, &st, ws, &["claude", "opencode"], Some("v2")),
            StatusBadge::Outdated
        );
        let (lock, st) = mod_fixture(ws, &["claude", "opencode"]);
        std::fs::write(&file, b"hand edited\n").unwrap();
        assert_eq!(
            mod_badge(&lock, &st, ws, &["claude", "opencode"], Some("v2")),
            StatusBadge::Modified
        );
    }

    /// Without a target the badge cannot ask the question, and must fall back
    /// to exactly the four-badge behaviour it had before.
    #[test]
    fn no_target_never_yields_pending() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        std::fs::write(ws.join("x.md"), b"canonical\n").unwrap();
        let st = state_with("acme/x", 'a', ws, "x.md");
        assert_eq!(
            derive_badge(
                "localhost:5000",
                "acme/x",
                Some(&lock_with("acme/x", 'a')),
                &st,
                &roots(ws),
                &[ClientTarget::Claude],
                None,
                &Held::default(),
            ),
            StatusBadge::Installed
        );
    }

    #[test]
    fn not_installed_without_lock_or_record() {
        let dir = tempfile::tempdir().unwrap();
        let roots = roots(dir.path());
        let st = InstallState::empty(std::path::Path::new("/tmp/s.json"));
        assert_eq!(
            derive_badge(
                "localhost:5000",
                "acme/x",
                None,
                &st,
                &roots,
                &[ClientTarget::Claude],
                None,
                &Held::default()
            ),
            StatusBadge::NotInstalled
        );
        let lk = lock_with("acme/x", 'a');
        assert_eq!(
            derive_badge(
                "localhost:5000",
                "acme/x",
                Some(&lk),
                &st,
                &roots,
                &[ClientTarget::Claude],
                None,
                &Held::default(),
            ),
            StatusBadge::NotInstalled
        );
    }

    #[test]
    fn installed_outdated_modified_matrix() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        let target_rel = "x.md";
        let target = ws.join(target_rel);
        std::fs::write(&target, b"canonical\n").unwrap();
        let st = state_with("acme/x", 'a', ws, target_rel);
        let roots = roots(ws);

        // Same pin, intact content ⇒ installed.
        assert_eq!(
            derive_badge(
                "localhost:5000",
                "acme/x",
                Some(&lock_with("acme/x", 'a')),
                &st,
                &roots,
                &[ClientTarget::Claude],
                None,
                &Held::default(),
            ),
            StatusBadge::Installed
        );
        // Lock advanced to a different digest ⇒ outdated.
        assert_eq!(
            derive_badge(
                "localhost:5000",
                "acme/x",
                Some(&lock_with("acme/x", 'b')),
                &st,
                &roots,
                &[ClientTarget::Claude],
                None,
                &Held::default(),
            ),
            StatusBadge::Outdated
        );
        // Tamper ⇒ modified.
        std::fs::write(&target, b"hand edited\n").unwrap();
        assert_eq!(
            derive_badge(
                "localhost:5000",
                "acme/x",
                Some(&lock_with("acme/x", 'a')),
                &st,
                &roots,
                &[ClientTarget::Claude],
                None,
                &Held::default(),
            ),
            StatusBadge::Modified
        );
        let _ = Algorithm::Sha256;
        let _ = PathBuf::new();
    }

    #[test]
    fn display_is_lowercase_kebab() {
        assert_eq!(StatusBadge::Installed.to_string(), "installed");
        assert_eq!(StatusBadge::NotInstalled.to_string(), "not-installed");
        assert_eq!(StatusBadge::Outdated.to_string(), "outdated");
        assert_eq!(StatusBadge::Modified.to_string(), "modified");
    }

    // SC-04 regression: find_by_repo must search lock.agents so that an
    // installed agent is not incorrectly badged as NotInstalled.
    #[test]
    fn installed_agent_derives_installed_badge() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();

        // Write a fake agent file so resolved_target().exists() is true
        // and content_hash matches the recorded value.
        let target_rel = ".claude/agents/my-agent.md";
        let target_abs = ws.join(target_rel);
        std::fs::create_dir_all(target_abs.parent().unwrap()).unwrap();
        std::fs::write(&target_abs, b"# agent\n").unwrap();

        use crate::install::content_hash::content_hash;
        let hash = content_hash(&target_abs).unwrap();

        // Build state with Agent kind, Workspace anchor.
        let p = pinned("acme/my-agent", 'a');
        let mut st = InstallState::empty(std::path::Path::new("/tmp/s.json"));
        st.record(InstallRecord {
            kind: ArtifactKind::Agent,
            name: "my-agent".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(p.clone()),
            dev: false,
            outputs: vec![ClientOutput {
                client: "claude".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: target_rel.to_string(),
                },
                content_hash: hash,
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        });

        // Lock lists the agent — ONLY in the agents array.
        let lk = GrimoireLock {
            hooks: vec![],
            settings: vec![],
            metadata: LockMetadata {
                lock_version: LockVersion::V1,
                declaration_hash_version: 1,
                declaration_hash: format!("sha256:{}", "d".repeat(64)),
                generated_by: "grim test".to_string(),
                generated_at: "2026-01-01T00:00:00Z".to_string(),
            },
            skills: vec![],
            rules: vec![],
            agents: vec![LockedArtifact::direct("my-agent".to_string(), ArtifactKind::Agent, p)],
            mcp: vec![],
            bundles: vec![],
            mods: Vec::new(),
        };

        let roots = roots(ws);
        // Before the SC-04 fix, find_by_repo only searched skills+rules and
        // returned NotInstalled. After the fix it must return Installed.
        assert_eq!(
            derive_badge(
                "localhost:5000",
                "acme/my-agent",
                Some(&lk),
                &st,
                &roots,
                &[ClientTarget::Claude],
                None,
                &Held::default(),
            ),
            StatusBadge::Installed,
            "an installed agent must badge as Installed, not NotInstalled"
        );
    }

    // Regression: `find_by_repo` chained skills+rules+agents but not `mcp`,
    // so an installed MCP server always badged NotInstalled in `grim search`
    // and the TUI — the same class of omission SC-04 fixed for agents.
    #[test]
    fn installed_mcp_server_derives_installed_badge() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();

        // An mcp artifact materializes as a managed member inside a shared
        // config file, so its output is `entry`-typed and its recorded hash
        // is the member value's semantic hash.
        let cfg = ws.join(".mcp.json");
        std::fs::write(
            &cfg,
            "{\n  \"mcpServers\": {\n    \"grim\": {\"command\": \"grim\"}\n  }\n}\n",
        )
        .unwrap();
        let hash = crate::install::install_state::entry_value_hash(&serde_json::json!({"command": "grim"})).unwrap();

        let p = pinned("acme/grim", 'a');
        let mut st = InstallState::empty(std::path::Path::new("/tmp/s.json"));
        st.record(InstallRecord {
            kind: ArtifactKind::Mcp,
            name: "grim".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry(p.clone()),
            dev: false,
            outputs: vec![ClientOutput {
                client: "claude".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::Workspace,
                    relative: ".mcp.json".to_string(),
                },
                content_hash: hash,
                support_dir: None,
                entry: Some("/mcpServers/grim".to_string()),
                adopted: false,
                element: None,
            }],
        });

        // The lock lists the server ONLY in the mcp array.
        let lk = GrimoireLock {
            hooks: vec![],
            settings: vec![],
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
            mcp: vec![LockedArtifact::direct("grim".to_string(), ArtifactKind::Mcp, p)],
            bundles: vec![],
            mods: Vec::new(),
        };

        assert_eq!(
            derive_badge(
                "localhost:5000",
                "acme/grim",
                Some(&lk),
                &st,
                &roots(ws),
                &[ClientTarget::Claude],
                None,
                &Held::default(),
            ),
            StatusBadge::Installed,
            "an installed MCP server must badge as Installed, not NotInstalled"
        );
    }

    // T10 spec: derive_badge with an unresolvable AnchoredPath (anchor root absent)
    // must return NotInstalled, never propagate AnchorError.
    #[test]
    fn unresolvable_anchor_root_returns_not_installed() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();

        // Build state anchored to the claude vendor root, which roots does not resolve.
        let mut st = InstallState::empty(std::path::Path::new("/tmp/s.json"));
        st.record(InstallRecord {
            kind: ArtifactKind::Skill,
            name: "x".to_string(),
            source: crate::lock::locked_source::LockedSource::Registry({
                let id = Identifier::new_registry("acme/x", "localhost:5000")
                    .clone_with_digest(Digest::Sha256("a".repeat(64)));
                PinnedIdentifier::try_from(id).unwrap()
            }),
            dev: false,
            outputs: vec![ClientOutput {
                client: "claude".to_string(),
                target: AnchoredPath {
                    anchor: PathAnchor::VendorRoot("claude"),
                    relative: "skills/x".to_string(),
                },
                content_hash: Digest::Sha256("a".repeat(64)),
                support_dir: None,
                entry: None,
                adopted: false,
                element: None,
            }],
        });

        // Roots with no claude vendor root: resolved_target → AnchorRootAbsent.
        let no_claude_roots = AnchorRoots {
            workspace: ws.to_path_buf(),
            grim_home: ws.to_path_buf(),
            vendor_roots: Default::default(),
            opencode_skills: None,
            claude_user_dir: None,
            agents_skills: None,
        };

        let lk = lock_with("acme/x", 'a');
        // Contract: AnchorError must be absorbed, returning NotInstalled (never `?`-propagated).
        let badge = derive_badge(
            "localhost:5000",
            "acme/x",
            Some(&lk),
            &st,
            &no_claude_roots,
            &[ClientTarget::Claude],
            None,
            &Held::default(),
        );
        assert_eq!(
            badge,
            StatusBadge::NotInstalled,
            "unresolvable anchor root must degrade to NotInstalled, not error"
        );
    }
}
