// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! `grim publish` output.
//!
//! Plain format: 5-column table (Kind | Ref | Digest | Tags | Status),
//! plus one stderr line per kept or repaired float of each entry; the announce outcome
//! stays human prose on stderr.
//!
//! JSON format: `{"items": [...], "descriptions": {...}, "announce": ...}`
//! (uniform `items` envelope, per subsystem-cli-api.md). `items` is the
//! per-entry array (`{kind, ref, digest, tags, status, pushed_to,
//! compression, floats_kept, floats_repaired, native_fields}` — `pushed_to` is always present and `null` unless a
//! `--push-registry` / manifest `push_registry` split was active;
//! `compression` is `"none"`/`"gzip"` for tar kinds, `null` for bundle,
//! mcp and failed entries; `floats_kept` is the release's `[{tag, version}]`,
//! `[]` for skipped and failed entries; `floats_repaired` is the release's
//! `[{tag, version}]` of floats moved onward to a higher release after the
//! push, `[]` for skipped and failed entries; `native_fields` is the artifact's
//! native vendor fields, `[{client, kind, key, field, class}]`, `[]` when none,
//! one stderr line per field in plain output); `descriptions` is a
//! sibling `{"items": [...]}` of published description companions
//! (`{ref, repository, digest, files}`, digest `null` under `--dry-run`);
//! `announce` is `{outcome, branch, url, fork}` when the `--announce` step
//! completed, else `null` (no `--announce`, dry run, fail-fast, or announce
//! failure). `fork` is `{repo, created}` when the branch was pushed to a
//! fork, else `null`.

use std::io::{self, Write};

use serde::{Serialize, Serializer};

use crate::api::build_report::print_native_field_lines;
use crate::api::release_report::{KeptFloat, RepairedFloat, kept_float_lines, repaired_float_lines};
use crate::cli::printer::{Printable, print_table};
use crate::install::native::NativeField;
use crate::oci::ArtifactKind;

/// The outcome of publishing one manifest entry.
///
/// Closed internal enum — the binary is the only consumer. `DryRun`
/// renders as `dry-run` in both plain and JSON output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishStatus {
    /// The artifact was pushed to the registry.
    Pushed,
    /// The exact-version tag already existed; the entry was skipped
    /// (default skip-existing behavior).
    Skipped,
    /// `--dry-run` was active; nothing was pushed.
    DryRun,
    /// The push failed; the batch was stopped.
    Failed,
}

impl std::fmt::Display for PublishStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Pushed => "pushed",
            Self::Skipped => "skipped",
            Self::DryRun => "dry-run",
            Self::Failed => "failed",
        })
    }
}

impl Serialize for PublishStatus {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

/// The outcome discriminant of a completed `--announce` step.
///
/// Closed internal enum — the binary is the only consumer. Renders
/// lowercase-hyphenated in both `Display` and JSON (`pull-request`,
/// `branch-pushed`, `up-to-date`), mirroring [`PublishStatus`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnounceStatus {
    /// A pull/merge request was opened.
    PullRequest,
    /// The topic branch was pushed; the MR/PR is still to be opened.
    BranchPushed,
    /// The index already carried exactly this metadata.
    UpToDate,
}

impl std::fmt::Display for AnnounceStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::PullRequest => "pull-request",
            Self::BranchPushed => "branch-pushed",
            Self::UpToDate => "up-to-date",
        })
    }
}

impl Serialize for AnnounceStatus {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

/// The `--announce` section of the publish report (JSON only — plain
/// output keeps the announce outcome as stderr prose).
///
/// `branch` is always present: the topic branch is deterministic and
/// known for every completed outcome, so CI can consume it without
/// grepping stderr. `url` is always present as a key and non-null only
/// for [`AnnounceStatus::PullRequest`]. `fork` is always present as a key
/// and non-null only when the branch was pushed to a fork.
#[derive(Debug, Serialize)]
pub struct PublishAnnounce {
    /// What the announce achieved.
    pub outcome: AnnounceStatus,
    /// The deterministic topic branch on the index repository.
    pub branch: String,
    /// The opened PR/MR URL; `null` unless the outcome is `pull-request`.
    pub url: Option<String>,
    /// The fork the announce branch was pushed to; `null` when it went
    /// straight to the upstream index. Additive always-present field.
    pub fork: Option<PublishFork>,
}

/// The fork an announce pushed its branch to (JSON only — plain output keeps
/// the announce outcome as stderr prose).
///
/// JSON format: `{repo, created}` — `repo` is the fork's canonical
/// `owner/repo`, `created` is `true` when this run created the fork and
/// `false` when an existing fork was reused.
#[derive(Debug, Serialize)]
pub struct PublishFork {
    /// The fork's canonical `owner/repo` the branch was pushed to.
    pub repo: String,
    /// Whether this run created the fork (`false` when reused).
    pub created: bool,
}

/// One published (or, under `--dry-run`, planned) description companion.
///
/// The companion re-points a repository's reserved `__grimoire` tag at a tar
/// of the repo's descriptive files (README, logo, changelog, extra assets).
#[derive(Debug, Serialize)]
pub struct PublishDescription {
    /// The companion reference (`registry/repo:__grimoire`).
    #[serde(rename = "ref")]
    pub reference: String,
    /// The target repository (`registry/repo`, no tag).
    pub repository: String,
    /// The pushed manifest digest; `null` under `--dry-run` (nothing pushed).
    pub digest: Option<String>,
    /// The packed file names, in on-wire (sorted) order.
    pub files: Vec<String>,
}

/// The `descriptions` section of the publish report: the description
/// companions published this run, one per distinct repository, in the uniform
/// `{"items": [...]}` envelope. Empty when no companion was resolved.
#[derive(Debug, Default, Serialize)]
pub struct PublishDescriptions {
    /// Per-repository companion outcomes, in publish order.
    items: Vec<PublishDescription>,
}

/// One row in the publish report: the outcome of a single manifest entry.
#[derive(Debug, Serialize)]
pub struct PublishEntry {
    /// The OCI reference that was (or would be) published
    /// (`registry/repo:version`).
    #[serde(rename = "ref")]
    pub reference: String,
    /// The artifact kind.
    #[serde(serialize_with = "serialize_kind")]
    pub kind: ArtifactKind,
    /// The manifest digest of the pushed artifact, if available.
    pub digest: Option<String>,
    /// The cascade tag set pointed at the manifest.
    pub tags: Vec<String>,
    /// The outcome of this entry.
    pub status: PublishStatus,
    /// The push-side reference actually used when a push/pull registry
    /// split (`push_registry` / `--push-registry`) was active; `null`
    /// when push == pull. Additive always-present field.
    pub pushed_to: Option<String>,
    /// Layer compression of the manifest the tag now points at; `null` for
    /// bundle, mcp and failed entries. Additive always-present field.
    pub compression: Option<crate::oci::layer::Compression>,
    /// The cascade floats this entry's release left on a newer version; `[]`
    /// for skipped and failed entries. Additive always-present field.
    pub floats_kept: Vec<KeptFloat>,
    /// The cascade floats this entry's release moved onward to a higher
    /// version after the push; `[]` for skipped and failed entries.
    /// Additive always-present field.
    pub floats_repaired: Vec<RepairedFloat>,
    /// The native vendor fields the artifact carries; `[]` when none.
    /// Additive always-present field.
    pub native_fields: Vec<NativeField>,
    /// The artifact's name, which the native-field stderr lines name; never serialized.
    #[serde(skip)]
    pub artifact: String,
    /// The version this entry released, which its kept-float stderr lines
    /// name; never serialized.
    #[serde(skip)]
    pub release: String,
}

fn serialize_kind<S: Serializer>(kind: &ArtifactKind, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&kind.to_string())
}

/// The result of a `grim publish` run: one row per manifest entry
/// processed (including the failed entry on fail-fast; entries not
/// reached are absent from the report).
#[derive(Debug, Serialize)]
pub struct PublishReport {
    /// Per-entry outcomes, in publish order.
    items: Vec<PublishEntry>,
    /// The description companions published this run (uniform `items`
    /// envelope); empty `items` when no companion was resolved.
    descriptions: PublishDescriptions,
    /// The completed `--announce` outcome; `None` when announce did not
    /// run to completion (not requested, dry run, fail-fast, failure).
    announce: Option<PublishAnnounce>,
}

impl PublishReport {
    /// Build from operation results (no companions, no completed announce).
    pub fn new(items: Vec<PublishEntry>) -> Self {
        Self {
            items,
            descriptions: PublishDescriptions::default(),
            announce: None,
        }
    }

    /// Attach the published description companions (consuming builder).
    #[must_use]
    pub fn with_descriptions(mut self, items: Vec<PublishDescription>) -> Self {
        self.descriptions = PublishDescriptions { items };
        self
    }

    /// Attach the completed `--announce` outcome (consuming builder).
    #[must_use]
    pub fn with_announce(mut self, announce: Option<PublishAnnounce>) -> Self {
        self.announce = announce;
        self
    }

    /// Per-entry outcomes, in publish order (read-only — the report is
    /// built once from operation results and never mutated).
    #[allow(
        dead_code,
        reason = "exercised directly by command/publish.rs tests; rendering goes through Serialize"
    )]
    pub fn items(&self) -> &[PublishEntry] {
        &self.items
    }

    /// The stderr lines of a plain run, one per kept float of each entry,
    /// prefixed with that entry's reference.
    pub fn kept_lines(&self) -> Vec<String> {
        self.items
            .iter()
            .flat_map(|entry| {
                kept_float_lines(&entry.release, &entry.floats_kept)
                    .into_iter()
                    .map(move |line| format!("{}: {line}", entry.reference))
            })
            .collect()
    }

    /// The stderr lines of a plain run, one per repaired float of each
    /// entry, prefixed with that entry's reference.
    pub fn repaired_lines(&self) -> Vec<String> {
        self.items
            .iter()
            .flat_map(|entry| {
                repaired_float_lines(&entry.release, &entry.floats_repaired)
                    .into_iter()
                    .map(move |line| format!("{}: {line}", entry.reference))
            })
            .collect()
    }
}

/// Truncate a digest for plain-text table display.
///
/// Renders as `sha256:` + first 12 hex characters (e.g.
/// `sha256:a1b2c3d4e5f6`). The JSON output retains the full digest;
/// truncation is presentation-only.
fn truncate_digest(digest: &str) -> String {
    if let Some(hex) = digest.strip_prefix("sha256:") {
        let short: String = hex.chars().take(12).collect();
        format!("sha256:{short}")
    } else {
        // Non-sha256 digest (unlikely): keep as-is.
        digest.to_string()
    }
}

impl Printable for PublishReport {
    fn print_plain(&self, w: &mut impl Write) -> io::Result<()> {
        let mut rows: Vec<Vec<String>> = self
            .items
            .iter()
            .map(|e| {
                vec![
                    e.kind.to_string(),
                    e.reference.clone(),
                    e.digest
                        .as_deref()
                        .map(truncate_digest)
                        .unwrap_or_else(|| "-".to_string()),
                    e.tags.join(","),
                    e.status.to_string(),
                ]
            })
            .collect();
        // Description companions share the single table as `desc` rows so a
        // plain `--dry-run` previews the planned fan-out (ADR risk
        // mitigation). No digest ⇒ nothing was pushed ⇒ dry-run.
        rows.extend(self.descriptions.items.iter().map(|d| {
            vec![
                "desc".to_string(),
                d.reference.clone(),
                d.digest
                    .as_deref()
                    .map(truncate_digest)
                    .unwrap_or_else(|| "-".to_string()),
                "-".to_string(), // files live in JSON; the companion tag is in the ref
                // Reuse the entry status Display so the desc-row string stays
                // single-sourced with the artifact rows (no digest ⇒ dry-run).
                if d.digest.is_some() {
                    PublishStatus::Pushed
                } else {
                    PublishStatus::DryRun
                }
                .to_string(),
            ]
        }));
        print_table(w, &["Kind", "Ref", "Digest", "Tags", "Status"], &rows)?;
        // Notes, not the result: a closed stderr must not fail a publish that happened.
        for line in self.kept_lines().into_iter().chain(self.repaired_lines()) {
            let _ = writeln!(io::stderr(), "{line}");
        }
        for entry in &self.items {
            print_native_field_lines(&entry.native_fields, &entry.artifact);
        }
        Ok(())
    }

    fn print_json(&self, w: &mut impl Write) -> io::Result<()> {
        crate::cli::printer::write_json_pretty(w, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_and_serialize_agree() {
        assert_eq!(PublishStatus::Pushed.to_string(), "pushed");
        assert_eq!(PublishStatus::Skipped.to_string(), "skipped");
        assert_eq!(PublishStatus::DryRun.to_string(), "dry-run");
        assert_eq!(PublishStatus::Failed.to_string(), "failed");
        assert_eq!(serde_json::to_string(&PublishStatus::DryRun).unwrap(), "\"dry-run\"");
    }

    #[test]
    fn plain_single_table() {
        let r = PublishReport::new(vec![PublishEntry {
            reference: "registry.example/acme/code-review:1.0.0".to_string(),
            kind: ArtifactKind::Skill,
            // Full 64-hex digest; plain output should truncate to first 12 chars.
            digest: Some("sha256:a1b2c3d4e5f6aabbccddeeff001122334455667788990011223344556677889900".to_string()),
            tags: vec![
                "1.0.0".to_string(),
                "1.0".to_string(),
                "1".to_string(),
                "latest".to_string(),
            ],
            status: PublishStatus::Pushed,
            pushed_to: None,
            compression: None,
            floats_kept: Vec::new(),
            floats_repaired: Vec::new(),
            release: String::new(),
            native_fields: Vec::new(),
            artifact: String::new(),
        }]);
        let mut buf = Vec::new();
        r.print_plain(&mut buf).unwrap();
        let out = String::from_utf8(buf).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("Kind"));
        assert!(lines[1].contains("pushed"));
        assert!(lines[1].contains("code-review"));
        // Plain output must truncate to sha256: + 12 hex chars.
        assert!(
            lines[1].contains("sha256:a1b2c3d4e5f6"),
            "plain digest must be truncated, got: {}",
            lines[1]
        );
        assert!(
            !lines[1].contains("a1b2c3d4e5f6aabbccddeeff"),
            "plain digest must not contain full hex, got: {}",
            lines[1]
        );
    }

    #[test]
    fn plain_appends_description_rows_to_the_single_table() {
        let r = PublishReport::new(vec![PublishEntry {
            reference: "registry.example/acme/s:1.0.0".to_string(),
            kind: ArtifactKind::Skill,
            digest: None,
            tags: vec![],
            status: PublishStatus::DryRun,
            pushed_to: None,
            compression: None,
            floats_kept: Vec::new(),
            floats_repaired: Vec::new(),
            release: String::new(),
            native_fields: Vec::new(),
            artifact: String::new(),
        }])
        .with_descriptions(vec![PublishDescription {
            reference: "registry.example/acme/s:__grimoire".to_string(),
            repository: "registry.example/acme/s".to_string(),
            digest: None,
            files: vec!["README.md".to_string()],
        }]);
        let mut buf = Vec::new();
        r.print_plain(&mut buf).unwrap();
        let out = String::from_utf8(buf).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 3, "header + entry + companion row");
        assert!(lines[2].starts_with("desc"));
        assert!(lines[2].contains(":__grimoire"));
        assert!(lines[2].contains("dry-run"));
    }

    #[test]
    fn truncate_digest_sha256() {
        assert_eq!(truncate_digest("sha256:a1b2c3d4e5f6aabbccdd"), "sha256:a1b2c3d4e5f6");
    }

    #[test]
    fn truncate_digest_non_sha256_passthrough() {
        assert_eq!(truncate_digest("md5:abc"), "md5:abc");
    }

    #[test]
    fn announce_status_display_and_serialize_agree() {
        assert_eq!(AnnounceStatus::PullRequest.to_string(), "pull-request");
        assert_eq!(AnnounceStatus::BranchPushed.to_string(), "branch-pushed");
        assert_eq!(AnnounceStatus::UpToDate.to_string(), "up-to-date");
        assert_eq!(
            serde_json::to_string(&AnnounceStatus::PullRequest).unwrap(),
            "\"pull-request\""
        );
    }

    #[test]
    fn json_wraps_items_with_null_announce() {
        let r = PublishReport::new(vec![PublishEntry {
            reference: "registry.example/acme/my-rule:0.1.0".to_string(),
            kind: ArtifactKind::Rule,
            digest: None,
            tags: vec![],
            status: PublishStatus::DryRun,
            pushed_to: None,
            compression: None,
            floats_kept: Vec::new(),
            floats_repaired: Vec::new(),
            release: String::new(),
            native_fields: Vec::new(),
            artifact: String::new(),
        }]);
        let mut buf = Vec::new();
        r.print_json(&mut buf).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&buf).unwrap();
        assert!(v.is_object());
        assert!(v["announce"].is_null());
        assert!(v.get("entries").is_none(), "legacy `entries` key must be gone");
        assert_eq!(v["items"][0]["ref"], "registry.example/acme/my-rule:0.1.0");
        assert_eq!(v["items"][0]["status"], "dry-run");
        assert!(v["items"][0]["digest"].is_null());
    }

    #[test]
    fn floats_kept_is_always_present_and_empty_without_the_cascade_on_publish() {
        let r = PublishReport::new(vec![PublishEntry {
            reference: "registry.example/acme/s:1.0.0".to_string(),
            kind: ArtifactKind::Skill,
            digest: None,
            tags: vec![],
            status: PublishStatus::Failed,
            pushed_to: None,
            compression: None,
            floats_kept: Vec::new(),
            floats_repaired: Vec::new(),
            release: String::new(),
            native_fields: Vec::new(),
            artifact: String::new(),
        }]);
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["items"][0]["floats_kept"], serde_json::json!([]));
        assert_eq!(v["items"][0]["floats_repaired"], serde_json::json!([]));
    }

    #[test]
    fn json_announce_object_carries_branch_and_conditional_url() {
        let entry = || PublishEntry {
            reference: "registry.example/acme/s:1.0.0".to_string(),
            kind: ArtifactKind::Skill,
            digest: None,
            tags: vec![],
            status: PublishStatus::Pushed,
            pushed_to: None,
            compression: None,
            floats_kept: Vec::new(),
            floats_repaired: Vec::new(),
            release: String::new(),
            native_fields: Vec::new(),
            artifact: String::new(),
        };
        let pr = PublishReport::new(vec![entry()]).with_announce(Some(PublishAnnounce {
            outcome: AnnounceStatus::PullRequest,
            branch: "announce/acme-12345678".to_string(),
            url: Some("https://gitlab.example.com/g/index/-/merge_requests/7".to_string()),
            fork: None,
        }));
        let v = serde_json::to_value(&pr).unwrap();
        assert_eq!(v["announce"]["outcome"], "pull-request");
        assert_eq!(v["announce"]["branch"], "announce/acme-12345678");
        assert_eq!(
            v["announce"]["url"],
            "https://gitlab.example.com/g/index/-/merge_requests/7"
        );

        let pushed = PublishReport::new(vec![entry()]).with_announce(Some(PublishAnnounce {
            outcome: AnnounceStatus::BranchPushed,
            branch: "announce/acme-12345678".to_string(),
            url: None,
            fork: None,
        }));
        let v = serde_json::to_value(&pushed).unwrap();
        assert_eq!(v["announce"]["outcome"], "branch-pushed");
        assert_eq!(v["announce"]["branch"], "announce/acme-12345678");
        let url = v["announce"].get("url").expect("url key must always be present");
        assert!(url.is_null(), "url must be explicit null off the pull-request outcome");
    }

    #[test]
    fn json_announce_fork_is_always_present_null_or_populated() {
        let entry = || PublishEntry {
            reference: "registry.example/acme/s:1.0.0".to_string(),
            kind: ArtifactKind::Skill,
            digest: None,
            tags: vec![],
            status: PublishStatus::Pushed,
            pushed_to: None,
            compression: None,
            floats_kept: Vec::new(),
            floats_repaired: Vec::new(),
            release: String::new(),
            native_fields: Vec::new(),
            artifact: String::new(),
        };
        // Upstream push (no fork): the key is present and explicit null.
        let no_fork = PublishReport::new(vec![entry()]).with_announce(Some(PublishAnnounce {
            outcome: AnnounceStatus::BranchPushed,
            branch: "announce/acme-12345678".to_string(),
            url: None,
            fork: None,
        }));
        let v = serde_json::to_value(&no_fork).unwrap();
        assert!(
            v["announce"]
                .get("fork")
                .expect("fork key must always be present")
                .is_null(),
            "fork must be explicit null on an upstream push"
        );

        // Cross-repository push: the fork object carries repo + created.
        let forked = PublishReport::new(vec![entry()]).with_announce(Some(PublishAnnounce {
            outcome: AnnounceStatus::PullRequest,
            branch: "announce/acme-12345678".to_string(),
            url: Some("https://github.com/acme/index/pull/7".to_string()),
            fork: Some(PublishFork {
                repo: "forkuser/index".to_string(),
                created: true,
            }),
        }));
        let v = serde_json::to_value(&forked).unwrap();
        assert_eq!(v["announce"]["fork"]["repo"], "forkuser/index");
        assert_eq!(v["announce"]["fork"]["created"], true);
    }

    #[test]
    fn plain_output_unchanged_with_announce_set() {
        let r = PublishReport::new(vec![PublishEntry {
            reference: "registry.example/acme/s:1.0.0".to_string(),
            kind: ArtifactKind::Skill,
            digest: None,
            tags: vec![],
            status: PublishStatus::Pushed,
            pushed_to: None,
            compression: None,
            floats_kept: Vec::new(),
            floats_repaired: Vec::new(),
            release: String::new(),
            native_fields: Vec::new(),
            artifact: String::new(),
        }])
        .with_announce(Some(PublishAnnounce {
            outcome: AnnounceStatus::UpToDate,
            branch: "announce/acme-12345678".to_string(),
            url: None,
            fork: None,
        }));
        let mut buf = Vec::new();
        r.print_plain(&mut buf).unwrap();
        let out = String::from_utf8(buf).unwrap();
        // Single entries table; the announce outcome stays stderr prose.
        assert_eq!(out.lines().count(), 2);
        assert!(!out.contains("announce"));
    }
}
