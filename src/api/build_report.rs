// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! `grim build` output.
//!
//! Plain format: a single-row 5-column table
//! (Kind | Name | Path | Layer Digest | Status), plus one stderr line per
//! native field.
//!
//! JSON format: a single object
//! `{kind, name, path, layer_digest, annotation_count, status, native_fields}`
//! (not an array — `build` always concerns exactly one local artifact).

use std::io::{self, Write};
use std::path::PathBuf;

use serde::Serialize;

use crate::cli::printer::{Printable, print_table};
use crate::install::native::{NativeClass, NativeField};
use crate::oci::ArtifactKind;

/// What `grim build` did. Building always succeeds when it returns a
/// report (a validation/pack failure surfaces as an error), so the only
/// status is `built`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BuildStatus {
    /// The artifact validated and packed.
    Built,
}

impl std::fmt::Display for BuildStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Built => "built",
        })
    }
}

/// The result of validating + packing one local skill/rule.
#[derive(Debug, Serialize)]
pub struct BuildReport {
    #[serde(serialize_with = "serialize_kind")]
    pub kind: ArtifactKind,
    pub name: String,
    pub path: PathBuf,
    pub layer_digest: String,
    pub annotation_count: usize,
    pub status: BuildStatus,
    /// The native vendor fields the artifact carries; `[]` when none.
    /// Additive always-present field.
    pub native_fields: Vec<NativeField>,
}

fn serialize_kind<S: serde::Serializer>(kind: &ArtifactKind, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&kind.to_string())
}

impl BuildReport {
    /// Build from operation results.
    pub fn new(kind: ArtifactKind, name: String, path: PathBuf, layer_digest: String, annotation_count: usize) -> Self {
        Self {
            kind,
            name,
            path,
            layer_digest,
            annotation_count,
            status: BuildStatus::Built,
            native_fields: Vec::new(),
        }
    }
}

/// The stderr line naming one native field of the artifact `name` (spec C10).
///
/// A `command-running` or `unknown` field adds the consent note: its consumers
/// need the opt-in and workspace consent.
pub fn native_field_line(field: &NativeField, name: &str) -> String {
    let mut line = format!(
        "native field {} '{}' ({}) in {} '{}'",
        field.client.as_str(),
        field.field.escape_debug(),
        field.class.as_str(),
        field.kind,
        name.escape_debug()
    );
    if field.class != NativeClass::Harmless {
        line.push_str(": consumers need [options.experimental] native_keys and workspace consent");
    }
    line
}

/// Write the native-field lines for `name` to stderr: notes, not the result, so
/// a closed stderr must not fail a build that happened.
pub fn print_native_field_lines(fields: &[NativeField], name: &str) {
    for field in fields {
        let _ = writeln!(io::stderr(), "{}", native_field_line(field, name));
    }
}

impl BuildReport {
    /// Attach the native fields the artifact carries (consuming builder).
    #[must_use]
    pub fn with_native_fields(mut self, native_fields: Vec<NativeField>) -> Self {
        self.native_fields = native_fields;
        self
    }
}

impl Printable for BuildReport {
    fn print_plain(&self, w: &mut impl Write) -> io::Result<()> {
        print_table(
            w,
            &["Kind", "Name", "Path", "Layer Digest", "Status"],
            &[vec![
                self.kind.to_string(),
                self.name.clone(),
                self.path.display().to_string(),
                self.layer_digest.clone(),
                self.status.to_string(),
            ]],
        )?;
        print_native_field_lines(&self.native_fields, &self.name);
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
    fn plain_is_single_table() {
        let r = BuildReport::new(
            ArtifactKind::Skill,
            "code-review".to_string(),
            PathBuf::from("/w/code-review"),
            "sha256:abc".to_string(),
            7,
        );
        let mut buf = Vec::new();
        r.print_plain(&mut buf).unwrap();
        let out = String::from_utf8(buf).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("Kind"));
        assert!(lines[1].contains("code-review"));
        assert!(lines[1].contains("built"));
    }

    #[test]
    fn json_is_object() {
        let r = BuildReport::new(
            ArtifactKind::Rule,
            "rust-style".to_string(),
            PathBuf::from("/w/rust-style.md"),
            "sha256:def".to_string(),
            3,
        );
        let mut buf = Vec::new();
        r.print_json(&mut buf).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&buf).unwrap();
        assert_eq!(v["kind"], "rule");
        assert_eq!(v["annotation_count"], 3);
        assert_eq!(v["status"], "built");
        assert_eq!(v["layer_digest"], "sha256:def");
    }

    fn field(class: NativeClass) -> NativeField {
        NativeField {
            client: crate::install::client_target::ClientTarget::OpenCode,
            kind: ArtifactKind::Agent,
            key: "native.opencode.permission".to_string(),
            field: "permission".to_string(),
            class,
        }
    }

    #[test]
    fn a_native_field_line_names_client_path_class_kind_and_artifact() {
        assert_eq!(
            native_field_line(&field(NativeClass::Harmless), "reviewer"),
            "native field opencode 'permission' (harmless) in agent 'reviewer'"
        );
    }

    #[test]
    fn a_gated_native_field_line_adds_the_consent_note() {
        for class in [NativeClass::CommandRunning, NativeClass::Unknown] {
            let line = native_field_line(&field(class), "reviewer");
            assert!(
                line.ends_with(": consumers need [options.experimental] native_keys and workspace consent"),
                "{line}"
            );
        }
    }

    #[test]
    fn json_lists_native_fields_and_is_empty_without() {
        let report = || {
            BuildReport::new(
                ArtifactKind::Agent,
                "a".into(),
                PathBuf::from("a.md"),
                "sha256:a".into(),
                1,
            )
        };
        assert_eq!(
            serde_json::to_value(report()).unwrap()["native_fields"],
            serde_json::json!([])
        );
        let v = serde_json::to_value(report().with_native_fields(vec![field(NativeClass::Harmless)])).unwrap();
        assert_eq!(
            v["native_fields"],
            serde_json::json!([{
                "client": "opencode", "kind": "agent", "key": "native.opencode.permission",
                "field": "permission", "class": "harmless"
            }])
        );
    }
}
