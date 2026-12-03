# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""`grim publish` acceptance tests — manifest-driven batch release.

Tests exercise the full publish path: manifest validation, entry ordering,
push/skip/dry-run/force semantics, --only filtering, --version channel tags,
JSON report shape, and error cases (missing manifest, unknown --only name,
--cascade on a channel). Each test uses unique_repo-prefixed names to isolate
on the shared registry.

Source layout mirrors the manifest path convention (ADR D2):
  skills/<name>/SKILL.md
  rules/<name>.md
  agents/<name>.md
  bundles/<name>.toml
"""

from __future__ import annotations

import json
import urllib.error
import urllib.request
import uuid
from pathlib import Path

import pytest

from src.registry import (
    REGISTRY_BASE,
    REGISTRY_HOST,
    fetch_manifest,
    list_tags,
    tag_digest,
)


# ---------------------------------------------------------------------------
# Source layout helpers
# ---------------------------------------------------------------------------


def _write(p: Path, body: str) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(body, encoding="utf-8", newline="\n")


def _make_skill_source(project_dir: Path, name: str) -> Path:
    """Write a minimal valid skill source directory."""
    skill_dir = project_dir / "skills" / name
    _write(
        skill_dir / "SKILL.md",
        f"---\nname: {name}\ndescription: A test skill for publish suite.\n"
        f"metadata:\n  keywords: test,publish\n---\n# {name}\n",
    )
    _write(skill_dir / "scripts/run.sh", "echo hi\n")
    return skill_dir


def _make_rule_source(project_dir: Path, name: str) -> Path:
    """Write a minimal valid rule source file."""
    rule_file = project_dir / "rules" / f"{name}.md"
    _write(
        rule_file,
        f"---\npaths: ['**/*.md']\n---\n# {name}\nRule body.\n",
    )
    return rule_file


def _make_agent_source(project_dir: Path, name: str) -> Path:
    """Write a minimal valid agent source file."""
    agent_file = project_dir / "agents" / f"{name}.md"
    _write(
        agent_file,
        f"---\nname: {name}\ndescription: A test agent for publish suite.\n---\n"
        f"You are a test agent.\n",
    )
    return agent_file


def _make_bundle_source(
    project_dir: Path,
    name: str,
    skill_ref: str,
) -> Path:
    """Write a minimal valid bundle source file referencing a skill member."""
    bundle_file = project_dir / "bundles" / f"{name}.toml"
    _write(
        bundle_file,
        f'[skills]\nskill-member = "{skill_ref}"\n',
    )
    return bundle_file


def _write_publish_manifest(
    project_dir: Path,
    registry: str,
    unique_prefix: str,
    *,
    include_rule: bool = False,
    include_agent: bool = False,
    include_bundle: bool = False,
    skill_ref_for_bundle: str = "",
    skill_version: str = "0.1.0",
    rule_version: str = "0.1.0",
    agent_version: str = "0.1.0",
    bundle_version: str = "0.1.0",
) -> Path:
    """Write a publish.toml manifest and all required source artifacts.

    The manifest uses unique_prefix to avoid collisions on the shared registry.
    Returns the path to the publish.toml.
    """
    skill_name = f"{unique_prefix}-skill"
    _make_skill_source(project_dir, skill_name)

    lines = [
        f'registry = "{registry}"',
        "",
        f"[skills.{skill_name}]",
        f'version = "{skill_version}"',
    ]

    if include_rule:
        rule_name = f"{unique_prefix}-rule"
        _make_rule_source(project_dir, rule_name)
        lines += [
            "",
            f"[rules.{rule_name}]",
            f'version = "{rule_version}"',
        ]

    if include_agent:
        agent_name = f"{unique_prefix}-agent"
        _make_agent_source(project_dir, agent_name)
        lines += [
            "",
            f"[agents.{agent_name}]",
            f'version = "{agent_version}"',
        ]

    if include_bundle and skill_ref_for_bundle:
        bundle_name = f"{unique_prefix}-bundle"
        _make_bundle_source(project_dir, bundle_name, skill_ref_for_bundle)
        lines += [
            "",
            f"[bundles.{bundle_name}]",
            f'version = "{bundle_version}"',
        ]

    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    return manifest_path


# ---------------------------------------------------------------------------
# Tests: happy paths
# ---------------------------------------------------------------------------


def test_publish_all_kinds_reports_pushed_and_exit_0(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Publishing skill+rule+agent from a catalog-shaped dir exits 0,
    all rows status=pushed. (ADR D1, D4, D6 — Testing Strategy row 1)"""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
        include_rule=True,
        include_agent=True,
    )

    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        format="json",
        check=False,
    )
    assert result.returncode == 0, (
        f"grim publish must exit 0 on success, got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )

    rows = json.loads(result.stdout)["items"]
    assert isinstance(rows, list), "entries must be a JSON array"
    assert len(rows) == 3, f"expected 3 rows (skill+rule+agent), got {rows}"

    statuses = {r["status"] for r in rows}
    assert statuses == {"pushed"}, f"all rows must be 'pushed', got {statuses}"


def test_publish_all_kinds_row_shape_has_required_keys(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Each JSON row must carry ref, kind, digest, tags, status (ADR D6)."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
    )

    rows = runner.json("publish", "--manifest", str(manifest_path))["items"]
    assert isinstance(rows, list), "entries must be a JSON array"
    assert len(rows) >= 1

    row = rows[0]
    assert "ref" in row, f"row must have 'ref' key: {row}"
    assert "kind" in row, f"row must have 'kind' key: {row}"
    assert "digest" in row, f"row must have 'digest' key: {row}"
    assert "tags" in row, f"row must have 'tags' key: {row}"
    assert "status" in row, f"row must have 'status' key: {row}"


def test_publish_kind_order_is_skills_rules_agents_bundles(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Report rows must appear in skills→rules→agents order (ADR D4)."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
        include_rule=True,
        include_agent=True,
    )

    rows = runner.json("publish", "--manifest", str(manifest_path))["items"]
    assert len(rows) == 3

    kinds = [r["kind"] for r in rows]
    assert kinds[0] == "skill", f"first row must be skill, got {kinds[0]}"
    assert kinds[1] == "rule", f"second row must be rule, got {kinds[1]}"
    assert kinds[2] == "agent", f"third row must be agent, got {kinds[2]}"


def test_publish_rerun_skips_existing_and_exits_0(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Second run with identical versions exits 0 with all rows 'skipped'
    (ADR D3 skip-existing default — Testing Strategy row 2)."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
    )

    # First run: push
    first = runner.json("publish", "--manifest", str(manifest_path))["items"]
    assert all(r["status"] == "pushed" for r in first), "first run must push"

    # Second run: skip
    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        format="json",
        check=False,
    )
    assert result.returncode == 0, (
        f"re-run must exit 0 (skip-existing default), got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )

    second = json.loads(result.stdout)["items"]
    statuses = {r["status"] for r in second}
    assert statuses == {"skipped"}, (
        f"all rows must be 'skipped' on re-run (ADR D3), got {statuses}"
    )


def test_publish_dry_run_pushes_nothing(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """--dry-run exits 0 and reports 'dry-run' status; nothing pushed
    (ADR D3 — Testing Strategy row 3)."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
    )

    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        "--dry-run",
        format="json",
        check=False,
    )
    assert result.returncode == 0, (
        f"--dry-run must exit 0, got {result.returncode}; stderr: {result.stderr.strip()}"
    )

    rows = json.loads(result.stdout)["items"]
    statuses = {r["status"] for r in rows}
    assert statuses == {"dry-run"}, (
        f"all rows must be 'dry-run' with --dry-run, got {statuses}"
    )

    # F5: dry-run rows must carry non-empty tags (Skipped-vs-DryRun distinction:
    # skipped rows have no tags to report, but dry-run rows still compute and
    # report the tags that *would* have been pushed).
    for row in rows:
        assert isinstance(row.get("tags"), list) and len(row["tags"]) > 0, (
            f"dry-run row must have non-empty 'tags' field "
            f"(distinguishes dry-run from skipped); got row: {row}"
        )

    # Nothing was pushed: verify no tag exists in registry
    skill_name = f"{prefix}-skill"
    # Attempt to resolve the tag; should be absent (would 404)
    try:
        # tag_digest raises on 404; if it does not raise, tag was pushed
        digest = tag_digest(f"skills/{skill_name}", "0.1.0")
        pytest.fail(f"--dry-run must not push; tag 0.1.0 resolved to {digest}")
    except urllib.error.HTTPError:
        pass  # expected: tag not found (404)


def test_publish_force_moves_existing_tag(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """--force re-publishes even when the version tag already exists, and
    the second push yields a different digest when content changed (ADR D3
    — Testing Strategy row 4)."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
    )

    # First publish
    first = runner.json("publish", "--manifest", str(manifest_path))["items"]
    first_digest = first[0]["digest"]
    assert first[0]["status"] == "pushed", (
        f"first publish must be 'pushed', got {first[0]['status']}"
    )
    assert first_digest is not None, "first push must have a non-null digest"

    # Modify SKILL.md content so the artifact layer differs on the second push
    skill_name = f"{prefix}-skill"
    skill_md = project_dir / "skills" / skill_name / "SKILL.md"
    original = skill_md.read_text(encoding="utf-8")
    skill_md.write_text(
        original + "\n## Updated\n\nForce-push test modification.\n",
        encoding="utf-8",
        newline="\n",
    )

    # --force must push (not skip) even though version already exists
    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        "--force",
        format="json",
        check=False,
    )
    assert result.returncode == 0, (
        f"--force re-publish must exit 0, got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )

    second = json.loads(result.stdout)["items"]
    assert all(r["status"] == "pushed" for r in second), (
        f"--force must push (not skip), got statuses {[r['status'] for r in second]}"
    )

    second_digest = second[0]["digest"]
    assert second_digest is not None, "second push must have a non-null digest"
    assert second_digest != first_digest, (
        f"--force with modified content must produce a different digest: "
        f"first={first_digest!r}, second={second_digest!r}"
    )


def test_publish_only_single_entry(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """--only NAME publishes exactly that entry (ADR D1 — Testing Strategy row 5)."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
        include_rule=True,
    )

    skill_name = f"{prefix}-skill"
    rows = runner.json(
        "publish",
        "--manifest",
        str(manifest_path),
        "--only",
        skill_name,
    )["items"]

    assert len(rows) == 1, f"--only {skill_name} must yield 1 row, got {rows}"
    assert rows[0]["kind"] == "skill"
    # Verify the reference contains the skill name
    assert skill_name in rows[0]["ref"], (
        f"ref must contain the skill name: {rows[0]['ref']}"
    )


def test_publish_only_unknown_name_exits_65(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """--only with an unknown name exits 65 (DataError, ADR D1 — Testing Strategy row 5)."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
    )

    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        "--only",
        "this-does-not-exist-in-manifest",
        check=False,
    )
    assert result.returncode == 65, (
        f"--only with unknown name must exit 65 (DataError), got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )


def test_publish_version_channel_uses_movable_tag_version_absent(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A non-semver `--version canary` publishes every entry under the channel
    tag with no cascade; the semver version tag is absent."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
    )

    rows = runner.json(
        "publish",
        "--manifest",
        str(manifest_path),
        "--version",
        "canary",
    )["items"]
    assert len(rows) >= 1
    assert rows[0]["status"] == "pushed", (
        f"--version canary must push, got status {rows[0]['status']}"
    )
    # A channel is not a cascade: exactly one tag published.
    assert rows[0]["tags"] == ["canary"], (
        f"channel --version must publish a single tag, got {rows[0]['tags']}"
    )

    skill_name = f"{prefix}-skill"
    # The ref must end with :canary
    assert rows[0]["ref"].endswith(":canary"), (
        f"ref must end with :canary, got {rows[0]['ref']}"
    )

    # canary tag must exist in registry
    canary_digest = tag_digest(f"skills/{skill_name}", "canary")
    assert canary_digest.startswith("sha256:"), (
        f"canary tag must resolve to a digest, got {canary_digest}"
    )

    # version tag (0.1.0) must NOT exist (fresh name, only canary was pushed)
    try:
        version_digest = tag_digest(f"skills/{skill_name}", "0.1.0")
        pytest.fail(
            f"--version canary must not push the version tag; 0.1.0 resolved to {version_digest}"
        )
    except urllib.error.HTTPError:
        pass  # expected: version tag absent (404)


def test_publish_channel_rerun_skips_then_force_moves(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Headline regression (ADR unify-publish-version-cascade): a channel
    `--version` no longer always-moves. A bare re-run (no --force) skips and
    leaves the channel tag pointed at the first digest; only `--force` moves
    it — the same uniform skip-existing/--force rule as every other value."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
    )
    skill_name = f"{prefix}-skill"

    # First publish under the channel: pushes.
    first = runner.json(
        "publish", "--manifest", str(manifest_path), "--version", "canary"
    )["items"]
    assert first[0]["status"] == "pushed", (
        f"first channel publish must be 'pushed', got {first[0]['status']}"
    )
    first_digest = tag_digest(f"skills/{skill_name}", "canary")

    # Mutate SKILL.md content so a re-push (if it happened) would differ.
    skill_md = project_dir / "skills" / skill_name / "SKILL.md"
    original = skill_md.read_text(encoding="utf-8")
    skill_md.write_text(
        original + "\n## Updated\n\nChannel rerun test modification.\n",
        encoding="utf-8",
        newline="\n",
    )

    # Re-run without --force: must skip, and the tag must stay unmoved.
    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        "--version",
        "canary",
        format="json",
        check=False,
    )
    assert result.returncode == 0, (
        f"channel re-run without --force must exit 0, got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )
    second = json.loads(result.stdout)["items"]
    assert second[0]["status"] == "skipped", (
        f"channel re-run without --force must be 'skipped', got {second[0]['status']}"
    )
    unmoved_digest = tag_digest(f"skills/{skill_name}", "canary")
    assert unmoved_digest == first_digest, (
        f"channel tag must NOT move on a bare re-run: "
        f"before={first_digest!r}, after={unmoved_digest!r}"
    )

    # Re-run with --force: must push, and the tag must move.
    forced = runner.json(
        "publish",
        "--manifest",
        str(manifest_path),
        "--version",
        "canary",
        "--force",
    )["items"]
    assert forced[0]["status"] == "pushed", (
        f"channel re-run with --force must be 'pushed', got {forced[0]['status']}"
    )
    moved_digest = tag_digest(f"skills/{skill_name}", "canary")
    assert moved_digest != first_digest, (
        f"--force must move the channel tag to a new digest: "
        f"before={first_digest!r}, after={moved_digest!r}"
    )


def test_publish_version_semver_cascade_and_no_cascade(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A semver --version overrides the manifest top-level version and
    cascades by default; --no-cascade suppresses the float tags entirely
    (test-cov A/W2 — ADR unify-publish-version-cascade).

    Entries omit their own `version` (unlike `_write_publish_manifest`'s
    default) so the CLI `--version` actually feeds every entry via the
    top-level-inherit path (`resolve_versions`) instead of being shadowed
    by a per-entry pinned version.
    """
    prefix = unique_repo.split("/")[-1]

    # --cascade: full rolling set for every entry.
    cascade_prefix = f"{prefix}-cascade"
    skill_name = f"{cascade_prefix}-skill"
    rule_name = f"{cascade_prefix}-rule"
    _make_skill_source(project_dir, skill_name)
    _make_rule_source(project_dir, rule_name)
    cascade_manifest = project_dir / "publish-cascade.toml"
    cascade_manifest.write_text(
        f'registry = "{registry}"\n\n[skills.{skill_name}]\n\n[rules.{rule_name}]\n',
        encoding="utf-8",
        newline="\n",
    )
    runner = grim_at(project_dir)
    rows = runner.json(
        "publish",
        "--manifest",
        str(cascade_manifest),
        "--version",
        "1.4.0",
        "--cascade",
    )["items"]
    assert len(rows) == 2, f"expected 2 rows, got {rows}"
    for row in rows:
        assert row["tags"] == ["1.4.0", "1.4", "1", "latest"], (
            f"--cascade must publish the full rolling set, got {row}"
        )

    # --no-cascade: exact tag only, fresh unique names on the same registry.
    plain_prefix = f"{prefix}-plain"
    plain_skill_name = f"{plain_prefix}-skill"
    plain_rule_name = f"{plain_prefix}-rule"
    _make_skill_source(project_dir, plain_skill_name)
    _make_rule_source(project_dir, plain_rule_name)
    plain_manifest = project_dir / "publish-plain.toml"
    plain_manifest.write_text(
        f'registry = "{registry}"\n\n'
        f"[skills.{plain_skill_name}]\n\n"
        f"[rules.{plain_rule_name}]\n",
        encoding="utf-8",
        newline="\n",
    )
    rows2 = runner.json(
        "publish",
        "--manifest",
        str(plain_manifest),
        "--version",
        "1.4.0",
        "--no-cascade",
    )["items"]
    assert len(rows2) == 2, f"expected 2 rows, got {rows2}"
    for row in rows2:
        assert row["tags"] == ["1.4.0"], (
            f"--no-cascade must publish only the exact tag, got {row}"
        )


def test_publish_tag_flag_removed_exits_nonzero(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Breaking-change regression (test-cov B): `--tag` was removed from
    `grim publish` — `--version` is the single version source now. The flag
    is accepted (hidden) only to emit a guiding migration error (usage, 64)
    pointing at `--version`, not clap's opaque 'unexpected argument'."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
    )

    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        "--tag",
        "canary",
        check=False,
    )
    assert result.returncode == 64, (
        f"--tag must be a usage error (64), got exit {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )
    # The migration error must name the removed flag AND its replacement.
    assert "--tag" in result.stderr and "--version" in result.stderr, (
        f"stderr must guide --tag -> --version, got: {result.stderr.strip()!r}"
    )


@pytest.mark.parametrize(
    "channel_value",
    [
        "latest",
        "1.2",
        "2",
        "1.2.3-rc.1",
        "feature/foo",
    ],
)
def test_publish_version_invalid_channel_values_exit_65(
    grim_at, project_dir: Path, registry: str, unique_repo: str, channel_value: str
) -> None:
    """Channel-value validation gate (Root A) rejects reserved cascade-float
    shapes (`latest`, `X`, `X.Y`), a prerelease/build-metadata version, and
    an illegal OCI tag charset (slash) — all BEFORE any push, exit 65."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
    )

    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        "--version",
        channel_value,
        check=False,
    )
    assert result.returncode == 65, (
        f"--version {channel_value!r} must exit 65 (DataError), got "
        f"{result.returncode}; stderr: {result.stderr.strip()}"
    )
    assert channel_value in result.stderr, (
        f"stderr must mention the offending value {channel_value!r}, "
        f"got: {result.stderr.strip()!r}"
    )

    # Nothing must have been pushed under this channel value.
    skill_name = f"{prefix}-skill"
    with pytest.raises(urllib.error.HTTPError):
        tag_digest(f"skills/{skill_name}", channel_value)


@pytest.mark.parametrize(
    "reserved_tag",
    [
        "__grimoire",
        "__grimoire.sbom",
    ],
)
def test_publish_version_reserved_tag_is_usage_error_before_network(
    grim_at, project_dir: Path, registry: str, unique_repo: str, reserved_tag: str
) -> None:
    """`grim publish --version __grimoire` (or any `__grimoire.<x>` family
    member) targets grim's reserved companion namespace. The reserved-tag write
    guard (`validate_user_tag`) refuses it as a *usage* error (64) — a distinct
    code from the 65-tier channel-shape gate (prerelease / cascade-float /
    charset) — and does so before any push, so a user can never overwrite or
    shadow a machine-owned companion tag. Mirrors the `grim release` guard
    (test_release.py::test_release_reserved_tag_is_usage_error_before_network).

    The 64-vs-65 split is load-bearing: drop the `validate_user_tag(channel)`
    call and `__grimoire` passes the remaining shape checks (it is a legal OCI
    tag), so it would publish (exit 0) instead of failing 64 — asserting the
    exact code pins the guard.
    """
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
    )

    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        "--version",
        reserved_tag,
        check=False,
    )
    assert result.returncode == 64, (
        f"a reserved-tag --version {reserved_tag!r} must be a usage error (64), "
        f"not the 65-tier channel gate, got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )

    # Refused before the push: the reserved tag must stay absent on the registry.
    skill_name = f"{prefix}-skill"
    with pytest.raises(urllib.error.HTTPError):
        tag_digest(f"skills/{skill_name}", reserved_tag)


def test_publish_version_valid_channel_still_exits_0(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Sanity companion to the invalid-channel gate: a legal channel name
    still publishes successfully (exit 0)."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
    )

    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        "--version",
        "canary",
        format="json",
        check=False,
    )
    assert result.returncode == 0, (
        f"--version canary must still exit 0, got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )


def test_publish_cascade_with_channel_version_exits_65(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """--cascade asserts a semver release; combining it with a non-semver
    --version channel is a DataError (65)."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
    )

    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        "--version",
        "canary",
        "--cascade",
        check=False,
    )
    assert result.returncode == 65, (
        f"--version canary --cascade must exit 65 (DataError), got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )


def test_publish_missing_manifest_exits_65(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Missing manifest file exits 65 (DataError, ADR D2 — Testing Strategy row 1).

    W1: stderr must mention 'manifest not found' so the operator can distinguish
    this error from other DataError causes without reading exit-code tables.
    """
    runner = grim_at(project_dir)
    manifest_path = str(project_dir / "nonexistent-publish.toml")

    result = runner.run(
        "publish",
        "--manifest",
        manifest_path,
        check=False,
    )
    assert result.returncode == 65, (
        f"missing manifest must exit 65 (DataError), got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )
    # W1: the human-readable error must identify the failure mode
    assert "manifest not found" in result.stderr, (
        f"stderr must contain 'manifest not found' for a missing --manifest path; "
        f"stderr: {result.stderr.strip()!r}"
    )


def test_publish_default_manifest_missing_exits_65(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Calling grim publish with no --manifest and no publish.toml in CWD
    exits 65 (no publish.toml in an empty project dir).

    W1: stderr must mention 'manifest not found' so the operator knows the
    default manifest lookup failed (vs. a malformed manifest or other DataError).
    """
    runner = grim_at(project_dir)
    # project_dir has no publish.toml — default path ./publish.toml is absent

    result = runner.run("publish", check=False)
    assert result.returncode == 65, (
        f"missing default publish.toml must exit 65, got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )
    # W1: the human-readable error must identify the failure mode
    assert "manifest not found" in result.stderr, (
        f"stderr must contain 'manifest not found' when default publish.toml is absent; "
        f"stderr: {result.stderr.strip()!r}"
    )


def test_publish_format_json_wrapper_object(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """--format json outputs the wrapper object {entries, announce} — announce
    is null when --announce was not passed (supersedes the ADR D6 bare array)."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
    )

    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        format="json",
        check=False,
    )
    assert result.returncode == 0

    parsed = json.loads(result.stdout)
    assert isinstance(parsed, dict), (
        f"--format json must produce a wrapper object, got {type(parsed).__name__}"
    )
    assert isinstance(parsed["items"], list)
    assert parsed["announce"] is None, "announce must be null without --announce"


def test_publish_plain_output_has_table_headers(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Plain (default) output has table headers Kind|Ref|Digest|Tags|Status."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
    )

    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        check=False,
    )
    assert result.returncode == 0
    out = result.stdout
    # Plain table must include the static column headers
    assert "Kind" in out, f"plain output must have 'Kind' header, got: {out[:200]}"
    assert "Status" in out, f"plain output must have 'Status' header, got: {out[:200]}"


# ---------------------------------------------------------------------------
# Tests: bundle published, member skills resolvable
# ---------------------------------------------------------------------------


def test_publish_bundle_after_member_skill_is_resolvable(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """After grim publish, the published bundle can be referenced (its member
    skill was also published in the same batch). Exercises skills→bundles
    ordering: skill goes first so bundle members resolve (ADR D4).

    Verification: lock the bundle reference; it must resolve without error.
    """
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_name = f"{prefix}-skill"
    bundle_name = f"{prefix}-bundle"
    skill_ref = f"{registry}/skills/{skill_name}:0.1.0"

    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
        include_bundle=True,
        skill_ref_for_bundle=skill_ref,
    )

    # Publish skill + bundle in one batch
    rows = runner.json("publish", "--manifest", str(manifest_path))["items"]
    assert len(rows) == 2, f"expected 2 rows (skill+bundle), got {rows}"

    skill_row = next((r for r in rows if r["kind"] == "skill"), None)
    bundle_row = next((r for r in rows if r["kind"] == "bundle"), None)
    assert skill_row is not None, "skill must appear in report"
    assert bundle_row is not None, "bundle must appear in report"
    assert skill_row["status"] == "pushed"
    assert bundle_row["status"] == "pushed"

    # The skill tag must exist in the registry (member was pushed before bundle)
    skill_tag_digest = tag_digest(f"skills/{skill_name}", "0.1.0")
    assert skill_tag_digest.startswith("sha256:"), (
        f"skill member must be in registry after publish, got {skill_tag_digest}"
    )


# ---------------------------------------------------------------------------
# Tests: error cases
# ---------------------------------------------------------------------------


def test_publish_empty_manifest_exits_65(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A publish.toml with registry but no entries exits 65 (ADR D2).

    Codex#3 / W1 variant: stderr must mention 'no packages declared in manifest'
    so the operator can distinguish an empty manifest from a missing one.
    """
    runner = grim_at(project_dir)

    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        f'registry = "{registry}"\n', encoding="utf-8", newline="\n"
    )

    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        check=False,
    )
    assert result.returncode == 65, (
        f"empty manifest must exit 65 (DataError), got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )
    # Codex#3: stderr must name the specific validation failure
    assert "no packages declared in manifest" in result.stderr, (
        f"stderr must contain 'no packages declared in manifest' for an empty manifest; "
        f"stderr: {result.stderr.strip()!r}"
    )


def test_publish_mid_batch_fail_fast(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """When a later entry fails during push, the batch stops, the report
    contains completed entries (status=pushed) plus the failed entry
    (status=failed, digest=null), and grim exits non-zero.

    Failure is injected by pointing the second entry at a non-existent
    source path — release will error when it tries to open the path.
    The first entry uses the normal skill source so it pushes successfully.
    (ADR D4 fail-fast — Testing Strategy row 8)
    """
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    # Write the first skill (fully valid source → will push successfully)
    skill_a = f"{prefix}-skill-a"
    _make_skill_source(project_dir, skill_a)

    # Create an empty directory for skill_b so that validate_manifest
    # sees the path as existing (passes the upfront validation), but the
    # skill builder will fail at push time because there is no SKILL.md
    # inside — injecting a deterministic in-band push-time failure.
    skill_b = f"{prefix}-skill-b"
    skill_b_dir = project_dir / "skills" / skill_b
    skill_b_dir.mkdir(parents=True, exist_ok=True)

    manifest_lines = [
        f'registry = "{registry}"',
        "",
        f"[skills.{skill_a}]",
        'version = "0.1.0"',
        "",
        f"[skills.{skill_b}]",
        'version = "0.1.0"',
    ]
    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        "\n".join(manifest_lines) + "\n", encoding="utf-8", newline="\n"
    )

    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        format="json",
        check=False,
    )

    assert result.returncode != 0, (
        f"mid-batch failure must exit non-zero, got {result.returncode}"
    )

    # Codex#3: builder must print the underlying release error chain to stderr
    # before emitting the partial JSON report. At least one stderr line must
    # start with "error:" so CI log scanners can identify the failure cause.
    stderr_lines = result.stderr.splitlines()
    assert any(line.lstrip().startswith("error:") for line in stderr_lines), (
        f"stderr must contain a line starting with 'error:' describing the "
        f"push failure; stderr: {result.stderr.strip()!r}"
    )

    rows = json.loads(result.stdout)["items"]
    assert isinstance(rows, list), (
        "entries must be a JSON array even on partial failure"
    )
    assert len(rows) >= 1, f"report must contain at least the failed entry, got {rows}"

    # First entry (skill_a) must have succeeded
    pushed_rows = [r for r in rows if r.get("status") == "pushed"]
    assert len(pushed_rows) >= 1, (
        f"at least one entry must be pushed before fail-fast; rows: {rows}"
    )
    assert any(skill_a in r["ref"] for r in pushed_rows), (
        f"skill_a must appear as pushed; rows: {rows}"
    )

    # Failed entry must appear in the report
    failed_rows = [r for r in rows if r.get("status") == "failed"]
    assert len(failed_rows) == 1, (
        f"exactly one failed entry must appear in report; rows: {rows}"
    )
    assert failed_rows[0]["digest"] is None, (
        f"failed entry must have null digest; got {failed_rows[0]['digest']!r}"
    )

    # No rows should appear after the failed entry (fail-fast)
    failed_idx = rows.index(failed_rows[0])
    assert failed_idx == len(rows) - 1, (
        f"failed entry must be the last row (fail-fast); rows: {rows}"
    )


def test_publish_only_and_channel_version_combined(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """--only NAME --version canary publishes only the named entry under the
    channel tag; the ref ends with :canary."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    # Multi-entry manifest: skill + rule
    manifest_path = _write_publish_manifest(
        project_dir,
        registry,
        prefix,
        include_rule=True,
    )

    skill_name = f"{prefix}-skill"
    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        "--only",
        skill_name,
        "--version",
        "canary",
        format="json",
        check=False,
    )
    assert result.returncode == 0, (
        f"--only + channel --version must exit 0, got {result.returncode}; stderr: {result.stderr.strip()}"
    )

    rows = json.loads(result.stdout)["items"]
    assert len(rows) == 1, f"--only {skill_name} must yield exactly 1 row, got {rows}"
    assert rows[0]["kind"] == "skill", f"row kind must be skill, got {rows[0]['kind']}"
    assert rows[0]["ref"].endswith(":canary"), (
        f"ref must end with :canary when --version canary, got {rows[0]['ref']}"
    )
    assert rows[0]["status"] == "pushed", (
        f"row status must be pushed, got {rows[0]['status']}"
    )

    # The rule must NOT have been published (--only filtered it out)
    rule_name = f"{prefix}-rule"
    try:
        rule_d = tag_digest(f"rules/{rule_name}", "canary")
        pytest.fail(
            f"--only {skill_name} must not push the rule; canary resolved to {rule_d}"
        )
    except urllib.error.HTTPError:
        pass  # expected: rule tag absent


def test_publish_pin_true_bundle_member_references_digest(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """pin=true on a bundle entry freezes member references to digest pins
    in the published bundle layer (ADR D2, D5 — Testing Strategy row 9).

    Verification: fetch the bundle manifest from the registry, then fetch
    the layer blob and parse the members JSON; every member id must contain
    '@sha256:'.
    """
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_name = f"{prefix}-skill"
    bundle_name = f"{prefix}-bundle"
    skill_ref = f"{registry}/skills/{skill_name}:0.1.0"

    # Build publish.toml with pin=true on the bundle
    _make_skill_source(project_dir, skill_name)
    _make_bundle_source(project_dir, bundle_name, skill_ref)

    manifest_lines = [
        f'registry = "{registry}"',
        "",
        f"[skills.{skill_name}]",
        'version = "0.1.0"',
        "",
        f"[bundles.{bundle_name}]",
        'version = "0.1.0"',
        "pin = true",
    ]
    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        "\n".join(manifest_lines) + "\n", encoding="utf-8", newline="\n"
    )

    rows = runner.json("publish", "--manifest", str(manifest_path))["items"]
    assert len(rows) == 2, f"expected skill+bundle, got {rows}"
    bundle_row = next((r for r in rows if r["kind"] == "bundle"), None)
    assert bundle_row is not None, "bundle must appear in report"
    assert bundle_row["status"] == "pushed", (
        f"bundle must be pushed, got {bundle_row['status']}"
    )

    # Fetch the OCI manifest for the published bundle
    oci_manifest = fetch_manifest(f"bundles/{bundle_name}", "0.1.0")
    layers = oci_manifest.get("layers", [])
    assert len(layers) == 1, (
        f"bundle OCI manifest must have exactly 1 layer; got {layers}"
    )

    layer_digest = layers[0]["digest"]
    assert layer_digest.startswith("sha256:"), (
        f"layer digest must be sha256:..., got {layer_digest}"
    )

    # Fetch the layer blob (the bundle members JSON)
    blob_url = f"{REGISTRY_BASE}/v2/bundles/{bundle_name}/blobs/{layer_digest}"
    req = urllib.request.Request(blob_url)
    with urllib.request.urlopen(req) as resp:
        members_doc = json.loads(resp.read())

    members = members_doc.get("members", [])
    assert len(members) >= 1, (
        f"bundle members layer must have at least 1 member; got {members_doc}"
    )

    for member in members:
        member_id = member.get("id", "")
        assert "@sha256:" in member_id, (
            f"pin=true must freeze member ref to digest pin; got id={member_id!r}"
        )


# ---------------------------------------------------------------------------
# Tests: repository_prefix / per-entry repository (issue #11 axis B)
# ---------------------------------------------------------------------------


def test_publish_nested_repository_prefix(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Headline regression for issue #11 axis B: a manifest `repository_prefix`
    nests the push under the registry's group/project path instead of the
    hardcoded `{kind-subdir}/{name}` — the reporter's GitLab case."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_name = f"{prefix}-skill"
    _make_skill_source(project_dir, skill_name)
    repo_prefix = f"{prefix}-ns/sub"
    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        f'registry = "{registry}"\n'
        f'repository_prefix = "{repo_prefix}"\n\n'
        f"[skills.{skill_name}]\n"
        f'version = "0.1.0"\n',
        encoding="utf-8",
        newline="\n",
    )

    rows = runner.json("publish", "--manifest", str(manifest_path))["items"]
    assert len(rows) == 1, f"expected 1 row, got {rows}"
    assert rows[0]["status"] == "pushed", f"skill must be pushed, got {rows[0]}"

    nested_repo = f"{repo_prefix}/{skill_name}"
    expected_ref = f"{registry}/{nested_repo}:0.1.0"
    assert rows[0]["ref"] == expected_ref, (
        f"entry must publish to the nested repo, got {rows[0]['ref']!r}"
    )
    # The artifact actually landed at the nested repo.
    assert tag_digest(nested_repo, "0.1.0") == rows[0]["digest"], (
        "nested repo must resolve to the published manifest digest"
    )
    # The conventional default path (`skills/<name>`) must NOT exist.
    with pytest.raises(urllib.error.HTTPError):
        tag_digest(f"skills/{skill_name}", "0.1.0")


def test_publish_per_entry_repository(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Issue #11 axis B: a per-entry `repository` is used verbatim (the entry
    name is NOT appended) and wins over the manifest `repository_prefix`."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_name = f"{prefix}-skill"
    _make_skill_source(project_dir, skill_name)
    full_repo = f"{prefix}-grp/proj/skill/{skill_name}"
    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        f'registry = "{registry}"\n'
        f'repository_prefix = "{prefix}-ignored/prefix"\n\n'
        f"[skills.{skill_name}]\n"
        f'version = "0.1.0"\n'
        f'repository = "{full_repo}"\n',
        encoding="utf-8",
        newline="\n",
    )

    rows = runner.json("publish", "--manifest", str(manifest_path))["items"]
    assert len(rows) == 1, f"expected 1 row, got {rows}"
    assert rows[0]["status"] == "pushed", f"skill must be pushed, got {rows[0]}"

    expected_ref = f"{registry}/{full_repo}:0.1.0"
    assert rows[0]["ref"] == expected_ref, (
        f"per-entry repository must be used verbatim, got {rows[0]['ref']!r}"
    )
    assert tag_digest(full_repo, "0.1.0") == rows[0]["digest"], (
        "per-entry repo must resolve to the published manifest digest"
    )
    # The prefix path must NOT have been used (per-entry repository wins).
    with pytest.raises(urllib.error.HTTPError):
        tag_digest(f"{prefix}-ignored/prefix/{skill_name}", "0.1.0")


def test_publish_registry_flag_prefix_nests_all_entries(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A `--registry` value carrying a path after the host enforces the path
    as an outer namespace: the manifest `repository_prefix` composes UNDER
    it, and a verbatim per-entry `repository` nests too."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_a = f"{prefix}-a"
    skill_b = f"{prefix}-b"
    _make_skill_source(project_dir, skill_a)
    _make_skill_source(project_dir, skill_b)
    repo_prefix = f"{prefix}-ns"
    verbatim_repo = f"{prefix}-custom/path"
    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        f'registry = "ignored.example"\n'
        f'repository_prefix = "{repo_prefix}"\n\n'
        f"[skills.{skill_a}]\n"
        f'version = "0.1.0"\n\n'
        f"[skills.{skill_b}]\n"
        f'version = "0.1.0"\n'
        f'repository = "{verbatim_repo}"\n',
        encoding="utf-8",
        newline="\n",
    )

    cli_prefix = f"{prefix}-enforced/ns"
    rows = runner.json(
        "publish",
        "--registry",
        f"{registry}/{cli_prefix}",
        "--manifest",
        str(manifest_path),
    )["items"]
    assert len(rows) == 2, f"expected 2 rows, got {rows}"
    row_a, row_b = rows  # alpha within kind: {prefix}-a before {prefix}-b

    # Manifest repository_prefix composes UNDER the CLI prefix.
    nested_a = f"{cli_prefix}/{repo_prefix}/{skill_a}"
    assert row_a["ref"] == f"{registry}/{nested_a}:0.1.0", (
        f"manifest prefix must nest under the CLI prefix, got {row_a['ref']!r}"
    )
    assert tag_digest(nested_a, "0.1.0") == row_a["digest"], (
        "CLI-prefixed repo must resolve to the published manifest digest"
    )

    # A verbatim per-entry repository nests under the CLI prefix too.
    nested_b = f"{cli_prefix}/{verbatim_repo}"
    assert row_b["ref"] == f"{registry}/{nested_b}:0.1.0", (
        f"per-entry repository must nest under the CLI prefix, got {row_b['ref']!r}"
    )

    # Nothing escaped the enforced namespace.
    with pytest.raises(urllib.error.HTTPError):
        tag_digest(f"{repo_prefix}/{skill_a}", "0.1.0")
    with pytest.raises(urllib.error.HTTPError):
        tag_digest(verbatim_repo, "0.1.0")


def test_publish_wire_shape_empty_config(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Issue #11 axis A via the publish path: a batch-published manifest carries
    the OCI empty config type (GitLab-allowlist-safe) and the `com.grimoire.kind`
    annotation. Guards the publish path independently of `grim release` so a
    future change to how publish composes the manifest cannot silently
    reintroduce the custom config type."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_name = f"{prefix}-skill"
    _make_skill_source(project_dir, skill_name)
    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        f'registry = "{registry}"\n\n[skills.{skill_name}]\nversion = "0.1.0"\n',
        encoding="utf-8",
        newline="\n",
    )

    rows = runner.json("publish", "--manifest", str(manifest_path))["items"]
    assert rows[0]["status"] == "pushed", f"skill must be pushed, got {rows[0]}"

    manifest = fetch_manifest(f"skills/{skill_name}", "0.1.0")
    assert manifest["config"]["mediaType"] == "application/vnd.oci.empty.v1+json", (
        f"published config descriptor must be the OCI empty type, "
        f"got {manifest['config']['mediaType']!r}"
    )
    # No custom artifactType on the wire — GitLab rejects it.
    assert "artifactType" not in manifest, (
        f"published manifest must NOT carry a custom artifactType, "
        f"got {manifest.get('artifactType')!r}"
    )
    assert manifest.get("annotations", {}).get("com.grimoire.kind") == "skill", (
        f"published manifest must carry com.grimoire.kind=skill, "
        f"got {manifest.get('annotations', {})!r}"
    )


# ---------------------------------------------------------------------------
# Tests: catalog-wide version ref (issue #29)
# ---------------------------------------------------------------------------


def test_publish_top_level_version_inherited_and_placeholder(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Entries without a version — or with the literal ${version} — inherit
    the manifest's top-level version; an explicit per-entry version wins."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_name = f"{prefix}-skill"
    rule_name = f"{prefix}-rule"
    agent_name = f"{prefix}-agent"
    _make_skill_source(project_dir, skill_name)
    _make_rule_source(project_dir, rule_name)
    _make_agent_source(project_dir, agent_name)
    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        f'registry = "{registry}"\n'
        f'version = "0.9.0"\n\n'
        f"[skills.{skill_name}]\n\n"
        f"[rules.{rule_name}]\n"
        f'version = "${{version}}"\n\n'
        f"[agents.{agent_name}]\n"
        f'version = "0.2.0"\n',
        encoding="utf-8",
        newline="\n",
    )

    rows = runner.json("publish", "--manifest", str(manifest_path), "--dry-run")[
        "items"
    ]
    by_ref = {r["ref"]: r for r in rows}
    assert any(ref.endswith(f"skills/{skill_name}:0.9.0") for ref in by_ref), (
        f"omitted version must inherit the top-level 0.9.0, got {list(by_ref)}"
    )
    assert any(ref.endswith(f"rules/{rule_name}:0.9.0") for ref in by_ref), (
        f"${{version}} must resolve to the top-level 0.9.0, got {list(by_ref)}"
    )
    assert any(ref.endswith(f"agents/{agent_name}:0.2.0") for ref in by_ref), (
        f"explicit per-entry version must win, got {list(by_ref)}"
    )


def test_publish_cli_version_overrides_and_strips_v_prefix(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """--version wins over the manifest top-level version, and the default
    'v' prefix is stripped — a CI git tag like v0.2.0 publishes 0.2.0."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_name = f"{prefix}-skill"
    _make_skill_source(project_dir, skill_name)
    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        f'registry = "{registry}"\nversion = "0.1.0"\n\n[skills.{skill_name}]\n',
        encoding="utf-8",
        newline="\n",
    )

    rows = runner.json(
        "publish", "--manifest", str(manifest_path), "--dry-run", "--version", "v0.2.0"
    )["items"]
    assert rows[0]["ref"].endswith(":0.2.0"), (
        f"--version v0.2.0 must publish tag 0.2.0, got {rows[0]['reference']}"
    )


def test_publish_custom_version_prefix(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A manifest version_prefix replaces the default 'v' for stripping."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_name = f"{prefix}-skill"
    _make_skill_source(project_dir, skill_name)
    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        f'registry = "{registry}"\n'
        f'version = "release-1.2.3"\n'
        f'version_prefix = "release-"\n\n'
        f"[skills.{skill_name}]\n",
        encoding="utf-8",
        newline="\n",
    )

    rows = runner.json("publish", "--manifest", str(manifest_path), "--dry-run")[
        "items"
    ]
    assert rows[0]["ref"].endswith(":1.2.3"), (
        f"'release-' prefix must be stripped, got {rows[0]['reference']}"
    )


def test_publish_missing_version_everywhere_exits_65(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """An entry without a version and no top-level/--version is a data error
    (65) naming the entry."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_name = f"{prefix}-skill"
    _make_skill_source(project_dir, skill_name)
    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        f'registry = "{registry}"\n\n[skills.{skill_name}]\n',
        encoding="utf-8",
        newline="\n",
    )

    result = runner.run(
        "publish", "--manifest", str(manifest_path), "--dry-run", check=False
    )
    assert result.returncode == 65, (
        f"missing version must exit 65, got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )
    assert skill_name in result.stderr, (
        f"error must name the entry, got: {result.stderr.strip()}"
    )


# ---------------------------------------------------------------------------
# Tests: push/pull registry split (issue #39)
# ---------------------------------------------------------------------------

# The canonical PULL name baked into references/annotations/reports. The
# `.invalid` TLD is reserved (RFC 2606) and never resolvable — any network
# call that mistakenly targets the pull name fails loudly instead of
# silently passing against a real host.
PULL_HOST = "pull.invalid"


def test_publish_push_registry_pushes_to_endpoint_and_bakes_pull_refs(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """With `push_registry` set, the bytes land ONLY on the push endpoint
    while every baked/reported name keeps the manifest `registry` (the pull
    name): the report `ref`, the source-annotation fallback, and the
    description-companion report item. `pushed_to` carries the push side."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_name = f"{prefix}-skill"
    _make_skill_source(project_dir, skill_name)
    # A conventional README so the description companion publishes too.
    _write(project_dir / "README.md", "# split readme\n")
    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        f'registry = "{PULL_HOST}"\n'
        f'push_registry = "{registry}"\n\n'
        f"[skills.{skill_name}]\n"
        f'version = "0.1.0"\n',
        encoding="utf-8",
        newline="\n",
    )

    result = runner.run(
        "publish", "--manifest", str(manifest_path), format="json", check=False
    )
    assert result.returncode == 0, (
        f"publish with push_registry must exit 0, got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )
    report = json.loads(result.stdout)
    row = report["items"][0]
    assert row["status"] == "pushed", f"entry must push, got {row}"
    assert row["ref"] == f"{PULL_HOST}/skills/{skill_name}:0.1.0", (
        f"report ref must keep the pull name, got {row['ref']!r}"
    )
    assert row["pushed_to"] == f"{registry}/skills/{skill_name}:0.1.0", (
        f"pushed_to must carry the push-side reference, got {row['pushed_to']!r}"
    )

    # The artifact is live on the push endpoint under the pull repository path.
    manifest = fetch_manifest(f"skills/{skill_name}", "0.1.0")
    annotations = manifest.get("annotations") or {}
    assert annotations.get("org.opencontainers.image.source") == (
        f"{PULL_HOST}/skills/{skill_name}"
    ), (
        "the source-annotation fallback must bake the PULL registry/repository, "
        f"got {annotations.get('org.opencontainers.image.source')!r}"
    )

    # The description companion landed on the push endpoint too, while its
    # report item keeps the pull name.
    assert tag_digest(f"skills/{skill_name}", "__grimoire"), (
        "the description companion must exist on the push registry"
    )
    desc = report["descriptions"]["items"][0]
    assert desc["repository"] == f"{PULL_HOST}/skills/{skill_name}", (
        f"the companion report item must keep the pull name, got {desc['repository']!r}"
    )


def test_publish_push_registry_flag_overrides_manifest(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """--push-registry beats the manifest `push_registry` field. The manifest
    names an unresolvable endpoint; only the flag winning lets the push
    succeed against the live fixture registry."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_name = f"{prefix}-skill"
    _make_skill_source(project_dir, skill_name)
    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        f'registry = "{PULL_HOST}"\n'
        f'push_registry = "push-manifest.invalid"\n\n'
        f"[skills.{skill_name}]\n"
        f'version = "0.1.0"\n',
        encoding="utf-8",
        newline="\n",
    )

    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        "--push-registry",
        registry,
        format="json",
        check=False,
    )
    assert result.returncode == 0, (
        f"--push-registry must win over the manifest field, got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )
    row = json.loads(result.stdout)["items"][0]
    assert row["pushed_to"] == f"{registry}/skills/{skill_name}:0.1.0"
    assert tag_digest(f"skills/{skill_name}", "0.1.0") == row["digest"], (
        "the artifact must land on the flag's push endpoint"
    )


def test_publish_push_registry_rerun_skip_existing(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A second run with the knob set exits 0 with status=skipped —
    skip-existing consults the PUSH registry, not the (unreachable) pull
    name."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_name = f"{prefix}-skill"
    _make_skill_source(project_dir, skill_name)
    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        f'registry = "{PULL_HOST}"\n'
        f'push_registry = "{registry}"\n\n'
        f"[skills.{skill_name}]\n"
        f'version = "0.1.0"\n',
        encoding="utf-8",
        newline="\n",
    )

    first = runner.json("publish", "--manifest", str(manifest_path))["items"]
    assert first[0]["status"] == "pushed", f"first run must push, got {first}"

    result = runner.run(
        "publish", "--manifest", str(manifest_path), format="json", check=False
    )
    assert result.returncode == 0, (
        f"re-run must exit 0 (skip-existing via the push endpoint), got "
        f"{result.returncode}; stderr: {result.stderr.strip()}"
    )
    second = json.loads(result.stdout)["items"]
    assert second[0]["status"] == "skipped", (
        f"re-run must skip (the tag exists on the push registry), got {second}"
    )


def test_publish_pin_bundle_under_push_registry_bakes_pull_member_ids(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A pinned bundle under the split bakes PULL-named absolute
    digest-pinned member ids; the digests were resolved via the push
    endpoint (the pull host is unresolvable)."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_name = f"{prefix}-skill"
    bundle_name = f"{prefix}-bundle"
    # The member reference is PULL-named — the only name a consumer sees.
    member_ref = f"{PULL_HOST}/skills/{skill_name}:0.1.0"
    _make_skill_source(project_dir, skill_name)
    _make_bundle_source(project_dir, bundle_name, member_ref)
    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        f'registry = "{PULL_HOST}"\n'
        f'push_registry = "{registry}"\n\n'
        f"[skills.{skill_name}]\n"
        f'version = "0.1.0"\n\n'
        f"[bundles.{bundle_name}]\n"
        f'version = "0.1.0"\n'
        f"pin = true\n",
        encoding="utf-8",
        newline="\n",
    )

    rows = runner.json("publish", "--manifest", str(manifest_path))["items"]
    assert {r["status"] for r in rows} == {"pushed"}, (
        f"both entries must push, got {rows}"
    )

    # Read the bundle layer back from the PUSH registry.
    oci_manifest = fetch_manifest(f"bundles/{bundle_name}", "0.1.0")
    layer_digest = oci_manifest["layers"][0]["digest"]
    blob_url = f"{REGISTRY_BASE}/v2/bundles/{bundle_name}/blobs/{layer_digest}"
    with urllib.request.urlopen(urllib.request.Request(blob_url)) as resp:
        members_doc = json.loads(resp.read())
    member_id = members_doc["members"][0]["id"]
    assert member_id.startswith(f"{member_ref}@sha256:"), (
        "the pinned member id must keep the PULL name with the digest resolved "
        f"via the push endpoint, got {member_id!r}"
    )


def test_publish_push_registry_invalid_value_exits_65(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A malformed `push_registry` (empty, bad prefix charset — manifest
    field or flag) aborts with 65 before any push."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_name = f"{prefix}-skill"
    _make_skill_source(project_dir, skill_name)
    manifest_path = project_dir / "publish.toml"

    for bad in ["", f"{registry}/UPPER/prefix", f"{registry}/p//q"]:
        manifest_path.write_text(
            f'registry = "{registry}"\n'
            f'push_registry = "{bad}"\n\n'
            f"[skills.{skill_name}]\n"
            f'version = "0.1.0"\n',
            encoding="utf-8",
            newline="\n",
        )
        result = runner.run("publish", "--manifest", str(manifest_path), check=False)
        assert result.returncode == 65, (
            f"push_registry {bad!r} must exit 65, got {result.returncode}; "
            f"stderr: {result.stderr.strip()}"
        )

    # The flag form fails the same way (empty host).
    manifest_path.write_text(
        f'registry = "{registry}"\n\n[skills.{skill_name}]\nversion = "0.1.0"\n',
        encoding="utf-8",
        newline="\n",
    )
    result = runner.run(
        "publish",
        "--manifest",
        str(manifest_path),
        "--push-registry",
        "/x",
        check=False,
    )
    assert result.returncode == 65, (
        f"--push-registry '/x' must exit 65, got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )

    # Nothing was pushed by any of the refused runs.
    try:
        digest = tag_digest(f"skills/{skill_name}", "0.1.0")
        pytest.fail(f"refused runs must push nothing; tag resolved to {digest}")
    except urllib.error.HTTPError as exc:
        assert exc.code == 404


def test_publish_dry_run_reports_pushed_to(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """The dry-run JSON shows the push-side reference in `pushed_to` when
    the knob is set — and an explicit null when it is unset (additive-field
    lock for older consumers)."""
    prefix = unique_repo.split("/")[-1]
    runner = grim_at(project_dir)

    skill_name = f"{prefix}-skill"
    _make_skill_source(project_dir, skill_name)
    manifest_path = project_dir / "publish.toml"
    manifest_path.write_text(
        f'registry = "{PULL_HOST}"\n'
        f'push_registry = "{registry}"\n\n'
        f"[skills.{skill_name}]\n"
        f'version = "0.1.0"\n',
        encoding="utf-8",
        newline="\n",
    )
    row = runner.json("publish", "--manifest", str(manifest_path), "--dry-run")[
        "items"
    ][0]
    assert row["status"] == "dry-run"
    assert row["pushed_to"] == f"{registry}/skills/{skill_name}:0.1.0", (
        f"dry-run must preview the push-side reference, got {row['pushed_to']!r}"
    )

    manifest_path.write_text(
        f'registry = "{registry}"\n\n[skills.{skill_name}]\nversion = "0.1.0"\n',
        encoding="utf-8",
        newline="\n",
    )
    row = runner.json("publish", "--manifest", str(manifest_path), "--dry-run")[
        "items"
    ][0]
    assert "pushed_to" in row, (
        "pushed_to must always be present (additive-field policy)"
    )
    assert row["pushed_to"] is None, (
        f"pushed_to must be explicit null when the knob is unset, got {row['pushed_to']!r}"
    )


def test_publish_backport_entry_keeps_newer_floats(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A backport entry leaves `X` and `latest` on the newer release, reports
    them in `floats_kept`, and in plain output names its reference in one
    stderr line per kept float."""
    prefix = unique_repo.split("/")[-1]
    skill_name = f"{prefix}-skill"
    repo_path = f"skills/{skill_name}"
    kept = [{"tag": "2", "version": "2.9.0"}, {"tag": "latest", "version": "2.9.0"}]
    runner = grim_at(project_dir)

    def manifest(version: str) -> str:
        return str(
            _write_publish_manifest(
                project_dir, registry, prefix, skill_version=version
            )
        )

    newer = runner.json("publish", "--manifest", manifest("2.9.0"))["items"][0]

    plain = runner.run("publish", "--manifest", manifest("2.3.7"))
    reference = f"{registry}/{repo_path}:2.3.7"
    assert [
        line for line in plain.stderr.splitlines() if "above this release" in line
    ] == [
        f"{reference}: kept '2' on 2.9.0, above this release 2.3.7",
        f"{reference}: kept 'latest' on 2.9.0, above this release 2.3.7",
    ], plain.stderr

    row = runner.json("publish", "--manifest", manifest("2.3.8"))["items"][0]
    assert row["status"] == "pushed"
    assert row["tags"] == ["2.3.8", "2.3"], "kept floats are not in `tags`"
    assert row["floats_kept"] == kept
    assert tag_digest(repo_path, "2.3") == row["digest"]
    for tag in ("2", "latest"):
        assert tag_digest(repo_path, tag) == newer["digest"], tag

    rerun = runner.json("publish", "--manifest", manifest("2.3.8"))["items"][0]
    assert rerun["status"] == "skipped"
    assert rerun["floats_kept"] == [], "a skipped entry judges no float"


def test_publish_dry_run_backport_plans_kept_floats_and_moves_nothing(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A `--dry-run` backport, with and without `--force`, plans `X` and
    `latest` as kept and moves no tag. Offline it cannot read the floats, so
    it keeps exit 0, plans every float moving and warns once."""
    prefix = unique_repo.split("/")[-1]
    repo_path = f"skills/{prefix}-skill"
    kept = [{"tag": "2", "version": "2.9.0"}, {"tag": "latest", "version": "2.9.0"}]
    runner = grim_at(project_dir)

    def manifest(version: str) -> str:
        return str(
            _write_publish_manifest(
                project_dir, registry, prefix, skill_version=version
            )
        )

    newer = runner.json("publish", "--manifest", manifest("2.9.0"))["items"][0]

    for flags in ([], ["--force"]):
        row = runner.json(
            "publish", "--manifest", manifest("2.3.7"), "--dry-run", *flags
        )["items"][0]
        assert row["status"] == "dry-run", flags
        assert row["tags"] == ["2.3.7", "2.3"], flags
        assert row["floats_kept"] == kept, flags

        offline = runner.run(
            "--offline",
            "publish",
            "--manifest",
            manifest("2.3.7"),
            "--dry-run",
            *flags,
            format="json",
        )
        row = json.loads(offline.stdout)["items"][0]
        assert row["status"] == "dry-run", flags
        assert row["tags"] == ["2.3.7", "2.3", "2", "latest"], flags
        assert row["floats_kept"] == [], flags
        warnings = [
            line
            for line in offline.stderr.splitlines()
            if "could not check the floats" in line
        ]
        assert len(warnings) == 1, offline.stderr

    for tag in ("2.9.0", "2", "latest"):
        assert tag_digest(repo_path, tag) == newer["digest"], tag
    for tag in ("2.3.7", "2.3"):
        with pytest.raises(urllib.error.HTTPError):
            tag_digest(repo_path, tag)


@pytest.mark.parametrize("kind", ["rules", "agents"])
def test_publish_refused_support_files_push_nothing(
    grim_at, project_dir: Path, registry: str, unique_repo: str, kind: str
) -> None:
    """A rule or agent that ships a support file is refused (65) before the
    first push: the good skill listed ahead of it is never pushed."""
    prefix = unique_repo.split("/")[-1]
    skill = f"{prefix}-skill"
    bad = f"{prefix}-bad"
    _make_skill_source(project_dir, skill)
    (_make_rule_source if kind == "rules" else _make_agent_source)(project_dir, bad)
    _write(project_dir / kind / bad / "extra.md", "support\n")
    manifest = project_dir / "publish.toml"
    manifest.write_text(
        f'registry = "{registry}"\nversion = "1.0.0"\n[skills.{skill}]\n[{kind}.{bad}]\n',
        encoding="utf-8",
        newline="\n",
    )

    result = grim_at(project_dir).run(
        "publish", "--manifest", str(manifest), check=False
    )

    assert result.returncode == 65, (
        f"got {result.returncode}; stderr: {result.stderr.strip()}"
    )
    with pytest.raises(urllib.error.HTTPError):
        list_tags(f"skills/{skill}")
