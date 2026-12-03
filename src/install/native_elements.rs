// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Identity of the native handler elements grim splices into a client's own
//! config (`prompt`, `agent`, `http`, `mcp_tool`).
//!
//! A command element is recognised by the launcher call it makes. A native
//! element makes none, so its identity is the ownership marker, and, because
//! Claude drops unknown members such as the marker when it rewrites its
//! settings, a machine-local record of each element's SHA-256 without the
//! marker. An element is grim's when the marker is present or its hash is
//! recorded. A hand-written element with identical content counts as grim's.
//!
//! The record is `$GRIM_HOME/hooks/native_elements/<workspace_key(surface)>`,
//! one sorted hash per line, written only under the dispatch lock.
//! The element is spliced first and the record written after, so a crash
//! between them leaves a marked element, which is still grim's. Own-file
//! surfaces need no record: the path is the ownership.

use std::collections::BTreeSet;
use std::io;
use std::path::Path;

use crate::oci::hook::HookRegistration;
use crate::store::atomic_write::atomic_write;

use super::hook_dispatch::{DispatchGuard, ensure_native_elements_dir, native_elements_record_path};
use super::json_splice::{self, NestedGroupPath, NestedHandlerPath, Splice};
use super::vendor::{HOOK_MARKER_KEY, HOOK_MARKER_VALUE, Vendor};

/// Whether `element` is a native handler rather than a command: it declares a
/// `type` other than `command`.
pub(super) fn is_native_shape(element: &serde_json::Value) -> bool {
    element
        .get("type")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|t| t != "command")
}

/// SHA-256 over `element`'s canonical JSON (keys sorted) without the marker.
fn element_hash(element: &serde_json::Value) -> String {
    let mut bare = element.clone();
    if let Some(members) = bare.as_object_mut() {
        members.remove(HOOK_MARKER_KEY);
    }
    super::hook_registrar::sha256_hex(canonical(&bare).as_bytes())
}

fn canonical(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Object(members) => {
            let sorted: std::collections::BTreeMap<&String, &serde_json::Value> = members.iter().collect();
            let body: Vec<String> = sorted
                .into_iter()
                .map(|(key, value)| format!("{}:{}", serde_json::Value::String(key.clone()), canonical(value)))
                .collect();
            format!("{{{}}}", body.join(","))
        }
        serde_json::Value::Array(items) => {
            let body: Vec<String> = items.iter().map(canonical).collect();
            format!("[{}]", body.join(","))
        }
        other => other.to_string(),
    }
}

fn marked(element: &serde_json::Value) -> bool {
    element.get(HOOK_MARKER_KEY).and_then(serde_json::Value::as_str) == Some(HOOK_MARKER_VALUE)
}

fn read_record(grim_home: &Path, surface: &Path) -> BTreeSet<String> {
    crate::store::read_regular_to_string(&native_elements_record_path(grim_home, surface))
        .map(|text| {
            text.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Whether grim recorded a native element for `surface`.
pub(super) fn recorded(grim_home: &Path, surface: &Path) -> bool {
    !read_record(grim_home, surface).is_empty()
}

/// The `(group, element)` pairs under `doc["hooks"][event]`, in the shape the
/// client writes: nested (an entry holds `hooks: [element…]`, Codex) or flat
/// (the entry is the element, Copilot).
fn own_file_elements<'a>(
    doc: &'a serde_json::Value,
    event: &str,
) -> Vec<(&'a serde_json::Value, &'a serde_json::Value)> {
    let Some(entries) = doc["hooks"][event].as_array() else {
        return Vec::new();
    };
    entries
        .iter()
        .flat_map(|entry| match entry["hooks"].as_array() {
            Some(nested) => nested.iter().map(|element| (entry, element)).collect(),
            None => vec![(entry, entry)],
        })
        .collect()
}

/// A group's own fields (its `matcher`), without the element list. A flat
/// entry is its own element, so both sides read the same.
fn group_fields(group: &serde_json::Value) -> serde_json::Value {
    let mut fields = group.clone();
    if let Some(map) = fields.as_object_mut() {
        map.remove("hooks");
    }
    fields
}

/// Whether `surface` holds the element `registration` yields and grim owns it:
/// on a spliced surface the marker is present or the hash is recorded; an
/// own-file surface needs only the element.
pub(crate) fn armed(vendor: &dyn Vendor, grim_home: &Path, surface: &Path, registration: &HookRegistration) -> bool {
    let Ok(text) = crate::store::read_regular_to_string(surface) else {
        return false;
    };
    let Some(shape) = vendor.hook_splice_shape() else {
        let Some(rendered) = vendor.hook_file_document(std::slice::from_ref(registration)) else {
            return false;
        };
        let Some((wanted_group, wanted)) = own_file_elements(&rendered, &registration.event).into_iter().next() else {
            return false;
        };
        return serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .is_some_and(|doc| {
                own_file_elements(&doc, &registration.event)
                    .into_iter()
                    .any(|(group, element)| element == wanted && group_fields(group) == group_fields(wanted_group))
            });
    };
    let Some(handler) = vendor.hook_spliced_handler(registration) else {
        return false;
    };
    let hash = element_hash(&handler.element);
    let group = NestedGroupPath {
        container: shape.container,
        member: &handler.member,
        group_key: shape.group_key,
        elements_key: shape.elements_key,
    };
    let recorded_hashes = read_record(grim_home, surface);
    json_splice::owned_nested_handlers(&text, &group, |e| is_native_shape(e) && element_hash(e) == hash)
        .iter()
        .any(|(group_value, element)| {
            *group_value == handler.group_value && (marked(element) || recorded_hashes.contains(&hash))
        })
}

/// Converge `surface` on `natives`: splice each wanted element, remove every
/// owned element no longer wanted, then write the record. `true` when the
/// surface changed. Without a `guard` the record is left as it stands: a stale
/// hash there only keeps a removed element recognisable.
///
/// # Errors
///
/// An I/O failure, or a surface grim cannot parse while something is being
/// added. A removal over an unparsable surface is tolerated.
pub(crate) fn converge(
    vendor: &dyn Vendor,
    grim_home: &Path,
    surface: &Path,
    natives: &[HookRegistration],
    confine: Option<&Path>,
    guard: Option<&DispatchGuard>,
) -> io::Result<bool> {
    let Some(shape) = vendor.hook_splice_shape() else {
        return Ok(false);
    };
    let original = match crate::store::read_regular_to_string(surface) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let mut text = original.clone();
    let recorded_hashes = read_record(grim_home, surface);
    let wanted: Vec<_> = natives
        .iter()
        .filter_map(|registration| vendor.hook_spliced_handler(registration))
        .map(|handler| {
            let hash = element_hash(&handler.element);
            (handler, hash)
        })
        .collect();

    for (handler, hash) in &wanted {
        let ours = |element: &serde_json::Value| is_native_shape(element) && element_hash(element) == *hash;
        let path = NestedHandlerPath {
            group: NestedGroupPath {
                container: shape.container,
                member: &handler.member,
                group_key: shape.group_key,
                elements_key: shape.elements_key,
            },
            group_value: &handler.group_value,
            owned: &ours,
        };
        if let Splice::Changed(next) = json_splice::upsert_nested_handler(&text, &path, &handler.element)? {
            text = next;
        }
    }

    let owned = |element: &serde_json::Value| {
        is_native_shape(element) && (marked(element) || recorded_hashes.contains(&element_hash(element)))
    };
    for member in json_splice::container_members(&text, shape.container) {
        let group = NestedGroupPath {
            container: shape.container,
            member: &member,
            group_key: shape.group_key,
            elements_key: shape.elements_key,
        };
        for (group_value, element) in json_splice::owned_nested_handlers(&text, &group, owned) {
            let hash = element_hash(&element);
            if wanted
                .iter()
                .any(|(h, wanted_hash)| *wanted_hash == hash && h.member == member && h.group_value == group_value)
            {
                continue;
            }
            let this = |candidate: &serde_json::Value| is_native_shape(candidate) && element_hash(candidate) == hash;
            let path = NestedHandlerPath {
                group,
                group_value: &group_value,
                owned: &this,
            };
            // Remove-tolerant, as the command reap is.
            match json_splice::remove_nested_handler(&text, &path, &element) {
                Ok(Splice::Changed(next)) => text = next,
                Ok(Splice::Unchanged) => {}
                Err(e) => tracing::debug!(error = %e, "native hook element reap skipped one element"),
            }
        }
    }

    let changed = text != original;
    if changed {
        let target = super::hook_registrar::confined_target(surface, confine)?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        atomic_write(&target, text.as_bytes())?;
    }
    if let Some(guard) = guard {
        write_record(
            guard,
            grim_home,
            surface,
            wanted.iter().map(|(_, hash)| hash.clone()).collect(),
        )?;
    }
    Ok(changed)
}

fn write_record(_guard: &DispatchGuard, grim_home: &Path, surface: &Path, hashes: BTreeSet<String>) -> io::Result<()> {
    let record = native_elements_record_path(grim_home, surface);
    if hashes.is_empty() {
        return std::fs::remove_file(&record).or_else(super::hook_registrar::tolerate_not_found);
    }
    let body: String = hashes.iter().map(|hash| format!("{hash}\n")).collect();
    if crate::store::read_regular_to_string(&record).is_ok_and(|held| held == body) {
        return Ok(());
    }
    ensure_native_elements_dir(grim_home)?;
    atomic_write(&record, body.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::client_target::ClientTarget;
    use crate::oci::hook::{HookCommand, HookSurface};

    fn native(kind: &str) -> HookRegistration {
        let table = match kind {
            "http" => serde_json::json!({"type": "http", "url": "https://example.invalid/hook"}),
            "mcp_tool" => serde_json::json!({"type": "mcp_tool", "server": "s", "tool": "t"}),
            other => serde_json::json!({"type": other, other: "check it"}),
        };
        HookRegistration {
            event: "SessionStart".to_owned(),
            matcher: None,
            command: HookCommand::Native(table.as_object().unwrap().clone()),
            shell: None,
            timeout: None,
            fields: std::collections::BTreeMap::new(),
        }
    }

    /// Every client with a hook surface: its native element is written by its own
    /// renderer, read back armed, and read not armed once the element is gone.
    /// A client that lists no native handler type is skipped.
    #[test]
    fn every_native_capable_renderer_reads_its_own_element_armed() {
        let mut covered = Vec::new();
        for client in ClientTarget::ALL {
            let vendor = client.vendor();
            let Some(surface_kind) = vendor.hook_surface() else {
                continue;
            };
            let Some(kind) = vendor.native_handler_types().first().copied() else {
                continue; // skipped: the client runs no native handler type
            };
            let registration = native(kind);
            let home = tempfile::tempdir().unwrap();
            let surface = home.path().join("surface.json");
            match surface_kind {
                HookSurface::OwnFile => {
                    let doc = vendor.hook_file_document(std::slice::from_ref(&registration)).unwrap();
                    std::fs::write(&surface, doc.to_string()).unwrap();
                }
                _ => {
                    let guard = DispatchGuard::try_acquire(home.path()).unwrap();
                    converge(
                        vendor,
                        home.path(),
                        &surface,
                        std::slice::from_ref(&registration),
                        None,
                        Some(&guard),
                    )
                    .unwrap();
                }
            }
            assert!(
                armed(vendor, home.path(), &surface, &registration),
                "{client:?}: installed native element reads not armed"
            );
            std::fs::write(&surface, "{}").unwrap();
            assert!(
                !armed(vendor, home.path(), &surface, &registration),
                "{client:?}: removed native element reads armed"
            );
            covered.push(client);
        }
        assert!(covered.contains(&ClientTarget::Copilot), "{covered:?}");
        assert!(covered.contains(&ClientTarget::Codex), "{covered:?}");
        assert!(covered.contains(&ClientTarget::Claude), "{covered:?}");
    }

    /// A Codex element under a group whose matcher differs from the one the
    /// renderer writes now is not armed, in both directions.
    #[test]
    fn own_file_element_under_a_different_group_matcher_reads_not_armed() {
        let vendor = ClientTarget::Codex.vendor();
        let home = tempfile::tempdir().unwrap();
        let surface = home.path().join("hooks.json");
        let mut registration = native("mcp_tool");
        registration.matcher = Some("Bash".to_owned());
        let write = |reg: &HookRegistration| {
            let doc = vendor.hook_file_document(std::slice::from_ref(reg)).unwrap();
            std::fs::write(&surface, doc.to_string()).unwrap();
        };
        write(&registration);
        assert!(armed(vendor, home.path(), &surface, &registration));
        for (written, wanted) in [(Some("Edit"), Some("Bash")), (None, Some("Bash")), (Some("Bash"), None)] {
            let mut on_disk = registration.clone();
            on_disk.matcher = written.map(str::to_owned);
            write(&on_disk);
            let mut want = registration.clone();
            want.matcher = wanted.map(str::to_owned);
            assert!(
                !armed(vendor, home.path(), &surface, &want),
                "{written:?} on disk, {wanted:?} wanted reads armed"
            );
        }
    }
}
