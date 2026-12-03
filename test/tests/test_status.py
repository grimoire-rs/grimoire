# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""`grim status` acceptance tests — state is data, always exit 0."""

from __future__ import annotations

import re
import shutil
from pathlib import Path

from src.helpers import make_artifact, make_bundle, make_dependent, write_config
from src.registry import REGISTRY_HOST, PublishedArtifact, retag

DEPRECATED = "com.grimoire.deprecated"
REPLACED_BY = "com.grimoire.replaced-by"
_PINNED_TAG = re.compile(r'(?m)^(pinned = "[^"@]*):[^/"@]+(@sha256:)')


def test_status_json_is_array_and_exit_0(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    repo = f"{unique_repo}/s"
    make_artifact(repo, "skill", {"s/SKILL.md": "v\n"}, tag="stable")
    write_config(project_dir, skills={"s": f"{registry}/{repo}:stable"})
    runner = grim_at(project_dir)

    result = runner.run("--format", "json", "status", check=False)
    assert result.returncode == 0
    import json

    arr = json.loads(result.stdout)["items"]
    assert isinstance(arr, list)
    assert arr[0]["name"] == "s"


def test_status_missing_then_installed(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    repo = f"{unique_repo}/s"
    make_artifact(repo, "skill", {"s/SKILL.md": "v1\n"}, tag="stable")
    write_config(project_dir, skills={"s": f"{registry}/{repo}:stable"})
    runner = grim_at(project_dir)

    runner.run("lock", check=False)
    rows = runner.json("status")["items"]
    assert rows[0]["state"] == "missing"

    runner.run("install", check=False)
    rows = runner.json("status")["items"]
    assert rows[0]["state"] == "installed"


def test_status_stale_when_config_changed(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    a_repo = f"{unique_repo}/a"
    make_artifact(a_repo, "rule", {"a.md": "a\n"}, tag="latest")
    write_config(project_dir, rules={"a": f"{registry}/{a_repo}:latest"})
    runner = grim_at(project_dir)
    runner.run("lock", check=False)
    runner.run("install", check=False)

    # Add a rule without re-locking ⇒ lock declaration hash drifts.
    b_repo = f"{unique_repo}/b"
    make_artifact(b_repo, "rule", {"b.md": "b\n"}, tag="latest")
    write_config(
        project_dir,
        rules={
            "a": f"{registry}/{a_repo}:latest",
            "b": f"{registry}/{b_repo}:latest",
        },
    )
    result = runner.run("--format", "json", "status", check=False)
    assert result.returncode == 0
    import json

    rows = json.loads(result.stdout)["items"]
    assert all(r["state"] == "stale" for r in rows)


def test_status_json_includes_installed_outputs(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """`outputs` carries per-client `{client, path}` for an installed
    artifact; a declared-but-not-installed artifact gets `outputs: []`."""
    repo = f"{unique_repo}/s"
    make_artifact(repo, "skill", {"s/SKILL.md": "v\n"}, tag="stable")
    write_config(project_dir, skills={"s": f"{registry}/{repo}:stable"})
    runner = grim_at(project_dir)
    runner.run("lock", check=False)
    runner.run("install", check=False)

    # Declare a second skill and re-lock so the config matches the lock
    # (not stale) without installing it — declared-but-not-installed.
    repo2 = f"{unique_repo}/s2"
    make_artifact(repo2, "skill", {"s2/SKILL.md": "v\n"}, tag="stable")
    write_config(
        project_dir,
        skills={
            "s": f"{registry}/{repo}:stable",
            "s2": f"{registry}/{repo2}:stable",
        },
    )
    runner.run("lock", check=False)

    rows = runner.json("status")["items"]
    installed = next(r for r in rows if r["name"] == "s")
    not_installed = next(r for r in rows if r["name"] == "s2")

    assert installed["state"] == "installed"
    assert len(installed["outputs"]) > 0
    for output in installed["outputs"]:
        assert set(output.keys()) == {"client", "path", "element"}
        assert Path(output["path"]).exists()

    assert not_installed["state"] == "missing"
    assert not_installed["outputs"] == []


def test_status_item_carries_client_drift_fields(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Every status item carries the always-present `clients_missing` /
    `clients_extra` / `clients_unresolved` arrays alongside the existing
    6-key shape, plus the `--check`-shaped `deprecated` / `replaced_by` /
    `update_available` — the frozen key set is 12, and every new field
    defaults to empty/null without `--check`."""
    repo = f"{unique_repo}/s"
    make_artifact(repo, "skill", {"s/SKILL.md": "v\n"}, tag="stable")
    write_config(project_dir, skills={"s": f"{registry}/{repo}:stable"})
    runner = grim_at(project_dir)
    # A single-client config, installed, gives desired == recorded == {claude}
    # — the no-drift case (an undeclared/uninstalled row instead has a
    # nonempty `clients_missing`, exercised by the narrow/widen test below).
    runner.run("config", "set", "options.clients", "claude", check=False)
    runner.run("lock", check=False)
    runner.run("install", check=False)

    result = runner.json("status")
    assert result["checked"] is False, "no --check ⇒ checked is false"
    rows = result["items"]
    # 18 since `serves`; 17 since `moved_nested_bundles`; 16 since dependencies appended `direct` and `required_by`; 14 since the hook kind: `arming` is appended, always-present, and `[]`
    # for every non-hook kind — the shape below. A hook's arming state is
    # per-(hook, client), so it cannot be one row-level token; `[]` therefore
    # means "nothing to report", never "unknown". Appending is permitted under
    # the additive-only policy; this assertion is the tripwire that makes the
    # addition a decision rather than a drift, so extend the list and the count
    # together and never relax it to a subset check.
    assert set(rows[0].keys()) == {
        "kind",
        "name",
        "source",
        "pinned",
        "state",
        "outputs",
        "outputs_pending",
        "clients_missing",
        "clients_extra",
        "clients_unresolved",
        "deprecated",
        "replaced_by",
        "update_available",
        "arming",
        "direct",
        "required_by",
        "moved_nested_bundles",
        "serves",
    }, (
        f"status item must carry exactly the 18 frozen fields; got: {sorted(rows[0].keys())}"
    )
    assert rows[0]["arming"] == [], "a skill reports no hook arming state"
    assert rows[0]["clients_missing"] == []
    assert rows[0]["clients_extra"] == []
    # Freshly installed into the only configured client — an install would
    # write nothing new.
    assert rows[0]["outputs_pending"] == []
    # A healthy row resolves every output — the key is a report about a
    # failure grim tolerated, not an echo of the client set.
    assert rows[0]["clients_unresolved"] == []
    assert rows[0]["deprecated"] is None
    assert rows[0]["replaced_by"] is None
    assert rows[0]["update_available"] is None
    assert rows[0]["moved_nested_bundles"] is None
    assert rows[0]["serves"] is None


def test_status_reports_pending_outputs_for_a_client_added_after_install(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """The materialization-drift case no other field can see.

    A client that appears *after* the install has no install record, so
    `footprint` has nothing to check and the row stays `installed` — while
    `grim install` would in fact write new files for it. Under autodetect
    `clients_missing` is deliberately always `[]`, so before
    `outputs_pending` this was completely invisible.

    Remediation is `grim install` (not `update`), and running it must clear
    the field — the two are derived from one seam, so a non-empty
    `outputs_pending` is a promise that an install has work to do.
    """
    repo = f"{unique_repo}/s"
    make_artifact(repo, "skill", {"s/SKILL.md": "v\n"}, tag="stable")
    write_config(project_dir, skills={"s": f"{registry}/{repo}:stable"})
    runner = grim_at(project_dir)
    # Autodetect (no `options.clients`): only claude is present at install.
    (project_dir / ".claude").mkdir(exist_ok=True)
    runner.run("lock", check=False)
    runner.run("install", check=False)

    row = next(r for r in runner.json("status")["items"] if r["name"] == "s")
    assert row["state"] == "installed"
    assert row["outputs_pending"] == [], "nothing pending right after install"

    # The user installs a second client. Nothing about the artifact changed.
    (project_dir / ".cursor").mkdir(exist_ok=True)

    row = next(r for r in runner.json("status")["items"] if r["name"] == "s")
    assert row["state"] == "installed", (
        "the artifact is byte-intact at the locked pin — pending outputs are "
        "not a modification and must not move `state`"
    )
    pending_clients = {o["client"] for o in row["outputs_pending"]}
    assert "cursor" in pending_clients, (
        f"a newly-present client is pending work; got {row['outputs_pending']}"
    )
    for output in row["outputs_pending"]:
        assert set(output.keys()) == {"client", "path", "element"}
    # Autodetect ⇒ the config-drift fields stay silent, by design.
    assert row["clients_missing"] == []

    # `grim install` is the remedy, and it clears the field.
    installed = runner.run("install", check=False)
    assert installed.returncode == 0, installed.stderr
    row = next(r for r in runner.json("status")["items"] if r["name"] == "s")
    assert row["outputs_pending"] == [], (
        f"install must clear what status promised it would write; got "
        f"{row['outputs_pending']}"
    )
    assert "cursor" in {o["client"] for o in row["outputs"]}


def test_status_reports_missing_after_output_deleted(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """S-002: a materialized output deleted out from under grim reads
    `state: missing` — not a pending write. `outputs_pending`'s "deleted
    file" cause names install-time drift that a fresh install would
    correct; the record still covers the client (nothing about the
    recorded layout changed), so `outputs_pending` must stay `[]` and the
    signal for "the file is gone" is `state`, not this field. Fixture:
    `test_status_reports_pending_outputs_for_a_client_added_after_install`
    minus its second-client step."""
    repo = f"{unique_repo}/s"
    make_artifact(repo, "skill", {"s/SKILL.md": "v\n"}, tag="stable")
    write_config(project_dir, skills={"s": f"{registry}/{repo}:stable"})
    runner = grim_at(project_dir)
    # Autodetect (no `options.clients`): only claude is present at install.
    (project_dir / ".claude").mkdir(exist_ok=True)
    runner.run("lock", check=False)
    runner.run("install", check=False)

    row = next(r for r in runner.json("status")["items"] if r["name"] == "s")
    assert row["state"] == "installed"
    assert row["outputs_pending"] == [], "nothing pending right after install"

    # Delete the materialized output out from under grim.
    output_path = Path(row["outputs"][0]["path"])
    if output_path.is_dir():
        shutil.rmtree(output_path)
    else:
        output_path.unlink()

    row = next(r for r in runner.json("status")["items"] if r["name"] == "s")
    assert row["state"] == "missing", (
        f"a deleted output must read missing, not pending; got {row['state']}"
    )
    assert row["outputs_pending"] == [], (
        "a deleted output is not a materialization-drift pending write; got "
        f"{row['outputs_pending']}"
    )


def test_status_client_drift_narrow_then_widen(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """`clients_missing`/`clients_extra` report client-set drift entirely
    from local state (config + install record), no network: narrowing
    `options.clients` below what's installed names the dropped client in
    `clients_extra`; widening beyond what's installed names the new
    client in `clients_missing`."""
    repo = f"{unique_repo}/s"
    make_artifact(repo, "skill", {"s/SKILL.md": "v\n"}, tag="stable")
    write_config(project_dir, skills={"s": f"{registry}/{repo}:stable"})
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.clients", "claude,opencode", check=False)
    runner.run("lock", check=False)
    runner.run("install", check=False)

    # Narrow to just claude: opencode's recorded output is now extra.
    runner.run("config", "set", "options.clients", "claude", check=False)
    row = runner.json("--offline", "status")["items"][0]
    assert row["clients_missing"] == []
    assert row["clients_extra"] == ["opencode"]

    # Widen to include codex, never installed: it's now missing, and the
    # still-present opencode output is no longer extra.
    runner.run("config", "set", "options.clients", "claude,opencode,codex", check=False)
    row = runner.json("--offline", "status")["items"][0]
    assert row["clients_missing"] == ["codex"]
    assert row["clients_extra"] == []


def test_status_no_client_drift_reported_without_explicit_clients(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """No `[options].clients` (autodetect): status must never report client
    drift sourced from live detection disagreeing with what was recorded —
    a client's marker directory disappearing (e.g. the user deletes
    `.opencode/`) is a detection-environment change, not a config change,
    and must not surface as `clients_missing`/`clients_extra`.

    This leaves the ADR-D5 orphan hole open: an autodetect user who
    uninstalls a client is never told about the files grim left behind.
    Reporting `recorded - detected` as `clients_extra` was implemented and
    reverted — detection is unsound in both directions. False positives: at
    project scope copilot installs skills to `.github/skills` but detects on
    `.github/instructions`, and codex/gemini/zed/amp install to
    `.agents/skills` but detect on their own dirs, so a healthy first
    install reports phantom orphans. False negatives: claude and opencode
    detect on the very MCP/config files grim writes outside their marker
    dir, so their real orphans keep the client "detected". See
    `client_drift` in `src/command/status.rs`."""
    repo = f"{unique_repo}/s"
    make_artifact(repo, "skill", {"s/SKILL.md": "v\n"}, tag="stable")
    write_config(project_dir, skills={"s": f"{registry}/{repo}:stable"})  # no [options]
    # Pre-create both clients' markers so autodetection finds exactly
    # {claude, opencode}, not the empty-detection all-clients fallback.
    (project_dir / ".claude").mkdir(parents=True, exist_ok=True)
    (project_dir / ".opencode").mkdir(parents=True, exist_ok=True)
    runner = grim_at(project_dir)
    runner.run("lock", check=False)
    runner.run("install", check=False)

    # Detection drift: the opencode marker directory disappears.
    shutil.rmtree(project_dir / ".opencode")

    rows = runner.json("--offline", "status")["items"]
    assert rows, "expected at least one status row"
    for row in rows:
        assert row["clients_missing"] == [], row
        assert row["clients_extra"] == [], row


def test_status_outdated_when_lock_advances(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    # Pin by explicit digest so re-locking observes the new pin without a
    # tag-cache round-trip: install v1, then point the config at v2's
    # digest and re-lock (without reinstalling). The lock pin now differs
    # from the install-state record ⇒ outdated.
    repo = f"{unique_repo}/s"
    v1 = make_artifact(repo, "skill", {"s/SKILL.md": "v1\n"}, tag="1.0.0")
    v2 = make_artifact(repo, "skill", {"s/SKILL.md": "v2\n"}, tag="2.0.0")
    assert v1.digest != v2.digest

    write_config(project_dir, skills={"s": v1.pinned})
    runner = grim_at(project_dir)
    runner.run("lock", check=False)
    runner.run("install", check=False)

    write_config(project_dir, skills={"s": v2.pinned})
    runner.run("lock", check=False)

    rows = runner.json("status")["items"]
    assert rows[0]["state"] == "outdated"


# ── --check: live catalog re-check (issue #43, C3) ─────────────────────


def _install_deprecated_skill(grim_at, project_dir: Path, unique_repo: str) -> tuple:
    """Publish a deprecated, replaced skill and declare/lock/install it.

    Reuses the `com.grimoire.deprecated` / `com.grimoire.replaced-by`
    annotation fixtures from the search deprecation suite
    (`test_deprecation.py`). Returns the runner and the registry namespace
    the catalog check must be scoped to (`--registry`) so the browse set
    hits this test's throwaway repo instead of the global default.
    """
    repo = f"{unique_repo}/old-skill"
    make_artifact(
        repo,
        "skill",
        {"old-skill/SKILL.md": "---\nname: old-skill\n---\n# old\n"},
        tag="stable",
        annotations={
            DEPRECATED: "use new-skill instead",
            REPLACED_BY: "ghcr.io/acme/new-skill",
        },
    )
    write_config(project_dir, skills={"old-skill": f"{REGISTRY_HOST}/{repo}:stable"})
    runner = grim_at(project_dir)
    runner.run("lock", check=False)
    runner.run("install", check=False)
    return runner


def test_status_check_populates_deprecation_fields(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """`--check` runs one coordinated catalog load and fills in
    `deprecated` / `replaced_by` on the matching registry-sourced row;
    the top-level `checked` reports `true`."""
    runner = _install_deprecated_skill(grim_at, project_dir, unique_repo)

    result = runner.json(
        "--registry", f"{REGISTRY_HOST}/{unique_repo}", "status", "--check"
    )
    assert result["checked"] is True
    row = next(r for r in result["items"] if r["name"] == "old-skill")
    assert row["deprecated"] == "use new-skill instead"
    assert row["replaced_by"] == "ghcr.io/acme/new-skill"
    # The skill is locked at its only tag, so the fresh re-resolution finds
    # nothing newer ⇒ a completed re-resolve reports `false`, never `null`.
    assert row["update_available"] is False
    assert row["moved_nested_bundles"] == []


def test_status_default_run_leaves_remote_fields_null(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Contract guard: without `--check` grim never touches the network, so
    `checked` is `false` and `deprecated`/`replaced_by` stay `null` even for
    an artifact the registry has since marked deprecated — proving the
    fields are not populated by accident from some other local source."""
    runner = _install_deprecated_skill(grim_at, project_dir, unique_repo)

    result = runner.json("status")
    assert result["checked"] is False
    row = next(r for r in result["items"] if r["name"] == "old-skill")
    assert row["deprecated"] is None
    assert row["replaced_by"] is None
    assert row["update_available"] is None


def test_status_check_offline_degrades(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """`--check --offline` never touches the network: exits 0, `checked`
    stays `false`, remote fields stay `null`, and a warning explains why."""
    runner = _install_deprecated_skill(grim_at, project_dir, unique_repo)

    result = runner.run(
        "--offline",
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "status",
        "--check",
        format="json",
        check=False,
    )
    assert result.returncode == 0, result.stderr
    assert "requires network access" in result.stderr, result.stderr

    import json

    doc = json.loads(result.stdout)
    assert doc["checked"] is False
    row = next(r for r in doc["items"] if r["name"] == "old-skill")
    assert row["deprecated"] is None
    assert row["replaced_by"] is None
    # `--check --offline` never re-resolves ⇒ update_available stays null.
    assert row["update_available"] is None
    assert row["moved_nested_bundles"] is None


# ── --check: fresh per-artifact update availability (issue #43, C4) ─────


def test_status_check_reports_update_available(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """`--check` re-resolves each directly-declared, registry-locked row's
    **declared** reference fresh (issue #43/#21) and reports
    `update_available`: `true` when that reference now points at a different
    digest than the lock pin, and `null` for a path-sourced row (no registry
    pin)."""
    repo = f"{unique_repo}/s"
    v1 = make_artifact(repo, "skill", {"s/SKILL.md": "v1\n"}, tag="stable")

    # A local path-sourced skill carries no registry pin ⇒ never re-resolved.
    local = project_dir / "skills" / "local"
    local.mkdir(parents=True)
    (local / "SKILL.md").write_text(
        "---\nname: local\ndescription: Local demo skill.\n---\n# local\n",
        encoding="utf-8",
        newline="\n",
    )

    write_config(
        project_dir,
        skills={"s": f"{registry}/{repo}:stable", "local": "./skills/local"},
    )
    runner = grim_at(project_dir)
    runner.run("lock", check=False)
    runner.run("install", check=False)

    # The declared tag itself moves on to a new release.
    v2 = make_artifact(repo, "skill", {"s/SKILL.md": "v2\n"}, tag="stable")
    assert v1.digest != v2.digest

    result = runner.json(
        "--registry", f"{REGISTRY_HOST}/{unique_repo}", "status", "--check"
    )
    assert result["checked"] is True
    rows = {r["name"]: r for r in result["items"]}
    assert rows["s"]["update_available"] is True, rows["s"]
    assert rows["local"]["update_available"] is None, rows["local"]


def test_status_check_ignores_releases_outside_the_declared_reference(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Regression: `update_available` answers "would `grim update` move this
    pin?", so a release the declared reference does not point at is not an
    available update.

    An earlier revision re-discovered the repository's highest tag instead of
    resolving the declared one, which left every narrower declaration — an
    exact `:1.0.0` version, a digest pin — reporting `true` forever once a
    higher tag shipped, while `grim update` left the pin exactly where it was.
    """
    repo = f"{unique_repo}/s"
    v1 = make_artifact(repo, "skill", {"s/SKILL.md": "v1\n"}, tag="1.0.0")

    write_config(
        project_dir,
        skills={"exact": f"{registry}/{repo}:1.0.0", "frozen": v1.pinned},
    )
    runner = grim_at(project_dir)
    runner.run("lock", check=False)
    runner.run("install", check=False)

    # A strictly higher release lands in the same repository. Neither
    # declaration points at it.
    v2 = make_artifact(repo, "skill", {"s/SKILL.md": "v2\n"}, tag="2.0.0")
    assert v1.digest != v2.digest

    result = runner.json(
        "--registry", f"{REGISTRY_HOST}/{unique_repo}", "status", "--check"
    )
    assert result["checked"] is True
    rows = {r["name"]: r for r in result["items"]}
    assert rows["exact"]["update_available"] is False, rows["exact"]
    assert rows["frozen"]["update_available"] is False, rows["frozen"]


def test_status_check_installed_at_latest_reports_false(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """An artifact already locked at the registry's highest tag re-resolves
    to the same digest ⇒ `update_available` is `false` (a completed
    re-resolve that finds nothing newer, never `null`)."""
    repo = f"{unique_repo}/s"
    make_artifact(repo, "skill", {"s/SKILL.md": "v1\n"}, tag="1.0.0")
    v2 = make_artifact(repo, "skill", {"s/SKILL.md": "v2\n"}, tag="2.0.0")

    write_config(project_dir, skills={"s": v2.pinned})
    runner = grim_at(project_dir)
    runner.run("lock", check=False)
    runner.run("install", check=False)

    row = runner.json(
        "--registry", f"{REGISTRY_HOST}/{unique_repo}", "status", "--check"
    )["items"][0]
    assert row["update_available"] is False, row


def test_status_check_answers_for_a_row_only_requires_reaches(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """W-12: a pure dependency answers "would `grim update` move this pin?".

    `moved` re-resolves the tag its pin carries, or on a pre-change lock, whose
    pins carry none, the edge its parent recorded. `frozen` is required by
    digest, so `grim update` cannot move it although its tag moved as well.
    """

    def skill(name: str, body: str = "v1") -> PublishedArtifact:
        text = f"---\nname: {name}\ndescription: d\n---\n# {body}\n"
        return make_artifact(
            f"{unique_repo}/{name}", "skill", {f"{name}/SKILL.md": text}, tag="1"
        )

    skill("moved")
    skill("still")
    frozen = skill("frozen")
    parent = make_dependent(
        f"{unique_repo}/parent",
        "1",
        "skill",
        {"parent/SKILL.md": "---\nname: parent\ndescription: d\n---\n# v1\n"},
        [
            ("skill", "frozen", f"./frozen:1@{frozen.digest}"),
            ("skill", "moved", "./moved:1"),
            ("skill", "still", "./still:1"),
        ],
    )
    write_config(project_dir, skills={"parent": parent.fq})
    runner = grim_at(project_dir)
    runner.run("lock")
    skill("moved", "v2")
    skill("frozen", "v2")

    def answers() -> dict[str, bool | None]:
        result = runner.json(
            "--registry", f"{REGISTRY_HOST}/{unique_repo}", "status", "--check"
        )
        assert result["checked"] is True
        return {r["name"]: r["update_available"] for r in result["items"]}

    expected = {"parent": False, "moved": True, "frozen": False, "still": False}
    assert answers() == expected

    lock = project_dir / "grimoire.lock"
    lock.write_text(
        _PINNED_TAG.sub(r"\1\2", lock.read_text(encoding="utf-8")),
        encoding="utf-8",
        newline="\n",
    )
    assert answers() == expected

    runner.run("update")
    assert answers() == dict.fromkeys(expected, False)


def test_status_check_reports_a_nested_bundle_tag_move(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A nested bundle has no row, so the row that reaches it lists its moved tag.

    `update_available` stays that row's own answer, because a named update of
    the row cannot clear what moved under it; the listing names the bundle a
    named update can. Plain output says the same on stderr.
    """

    def skill(name: str) -> PublishedArtifact:
        files = {f"{name}/SKILL.md": f"---\nname: {name}\ndescription: d\n---\n# v1\n"}
        return make_artifact(f"{unique_repo}/{name}", "skill", files, tag="1")

    stays = skill("stays")
    gained = skill("gained")
    inner = make_bundle(f"{unique_repo}/inner", [("skill", "stays", stays.fq)], tag="1")
    outer = make_bundle(
        f"{unique_repo}/outer", [("bundle", "inner", inner.fq)], tag="1"
    )
    write_config(project_dir, bundles={"outer": outer.fq})
    runner = grim_at(project_dir)
    runner.run("lock")
    source = ("--registry", f"{REGISTRY_HOST}/{unique_repo}")

    def answers() -> dict[str, tuple[bool | None, list[dict[str, str]] | None]]:
        result = runner.json(*source, "status", "--check")
        assert result["checked"] is True
        return {
            r["name"]: (r["update_available"], r["moved_nested_bundles"])
            for r in result["items"]
        }

    assert answers() == {"outer": (False, []), "stays": (False, [])}

    retag(f"{unique_repo}/inner", "keep", inner.digest)
    make_bundle(
        f"{unique_repo}/inner",
        [("skill", "stays", stays.fq), ("skill", "gained", gained.fq)],
        tag="1",
    )

    moved = [{"name": "inner", "reference": inner.fq}]
    assert answers() == {"outer": (False, moved), "stays": (False, [])}
    plain = runner.run(*source, "status", "--check", check=False)
    assert plain.returncode == 0, plain.stderr
    assert "bundle 'inner'" in plain.stderr, plain.stderr
    assert "`grim update -- inner`" in plain.stderr, plain.stderr

    lock = project_dir / "grimoire.lock"
    before = lock.read_text(encoding="utf-8")
    runner.run("update", "--", "outer")
    assert lock.read_text(encoding="utf-8") == before, (
        "the row's own pin held, so a named update moves nothing"
    )
    assert answers() == {"outer": (False, moved), "stays": (False, [])}

    runner.run("update", "--", "inner")

    assert answers()["outer"] == (False, [])


def test_a_global_check_note_names_the_global_flag(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A global note without `--global` names a command that moves a project pin.

    With no project in the working directory that command exits 79 instead.
    """

    def skill(body: str) -> PublishedArtifact:
        files = {"x/SKILL.md": f"---\nname: x\ndescription: d\n---\n# {body}\n"}
        return make_artifact(f"{unique_repo}/x", "skill", files, tag="1")

    old = skill("v1")
    runner = grim_at(project_dir)
    runner.run("--global", "add", "--no-install", old.fq)
    retag(f"{unique_repo}/x", "keep", old.digest)
    skill("v2")

    plain = runner.run(
        "--registry",
        f"{REGISTRY_HOST}/{unique_repo}",
        "--global",
        "status",
        "--check",
        check=False,
    )

    assert plain.returncode == 0, plain.stderr
    assert (
        "`grim --global update -- x` moves its pin, or says why it cannot"
        in plain.stderr
    ), plain.stderr


def test_status_json_lists_new_vendor_client_name_additively(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A skill installed for a wave-1 vendor (Cursor) surfaces the new client
    name inside the existing ``outputs`` array — additive, no shape change.

    Contract: adr_vendor_wave_expansion.md "Compatibility" — new client-name
    strings appear inside already-frozen JSON shapes; the per-item key set is
    unchanged.
    """

    repo = f"{unique_repo}/s"
    make_artifact(
        repo,
        "skill",
        {"s/SKILL.md": "---\nname: s\ndescription: d\n---\n# body\n"},
        tag="v1",
    )
    write_config(project_dir, skills={"s": f"{registry}/{repo}:v1"})
    runner = grim_at(project_dir)
    runner.run("lock", check=False)
    runner.json("install", "--client", "cursor")

    row = runner.json("status")["items"][0]
    assert row["state"] == "installed", row
    # The per-item shape is unchanged (frozen 8-key set + drift arrays).
    assert set(row.keys()) >= {
        "kind",
        "name",
        "source",
        "pinned",
        "state",
        "outputs",
        "clients_missing",
        "clients_extra",
    }, f"status item shape must be additive-only: {sorted(row)}"
    # The new vendor name appears inside the existing outputs array.
    clients = {o["client"] for o in row["outputs"]}
    assert "cursor" in clients, (
        f"the new vendor client name must surface in outputs: {clients}"
    )
    for output in row["outputs"]:
        assert set(output.keys()) == {"client", "path", "element"}, output
