# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""Native vendor keys: the contract-wave names (config keys, token, JSON fields).

The behaviour lands in later waves; this file pins the names every later wave
and every consumer builds on, so a rename fails here first.
"""

from __future__ import annotations

from pathlib import Path

from src.helpers import write_config
from src.registry import fetch_manifest

DERIVE_KEY = "options.vendors.{}.derive_permission"
FORMAT_KEY = "options.vendors.{}.format"
NATIVE_KEYS_KEY = "options.experimental.native_keys"


def _write(p: Path, body: str) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(body, encoding="utf-8", newline="\n")


def test_derive_permission_refused_on_a_client_without_the_block(
    grim_at, project_dir: Path
) -> None:
    """`config set` of derive_permission on a non-OpenCode/Kilo client exits 65."""
    write_config(project_dir)
    runner = grim_at(project_dir)
    result = runner.run(
        "config", "set", DERIVE_KEY.format("claude"), "false", check=False
    )
    assert result.returncode == 65, (
        f"derive_permission on claude must exit 65, got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )


def test_derive_permission_hand_written_on_a_client_without_the_block_exits_78(
    grim_at, project_dir: Path
) -> None:
    cfg = write_config(project_dir)
    with cfg.open("a", encoding="utf-8", newline="\n") as fh:
        fh.write("\n[options.vendors.claude]\nderive_permission = false\n")
    result = grim_at(project_dir).run("config", "list", check=False)
    assert result.returncode == 78, (
        f"a hand-written derive_permission on claude must exit 78, "
        f"got {result.returncode}; stderr: {result.stderr.strip()}"
    )


def test_derive_permission_row_listed_once_the_vendor_is_named(
    grim_at, project_dir: Path
) -> None:
    write_config(project_dir)
    runner = grim_at(project_dir)
    key = DERIVE_KEY.format("opencode")
    runner.run("config", "set", key, "false")
    rows = {r["key"]: r for r in runner.json("config", "list", "--all")["items"]}
    assert key in rows, f"config list --all must carry {key}; got {sorted(rows)}"
    assert rows[key]["type"] == "boolean"


def test_format_set_get_round_trip_on_opencode(grim_at, project_dir: Path) -> None:
    write_config(project_dir)
    runner = grim_at(project_dir)
    key = FORMAT_KEY.format("opencode")
    runner.run("config", "set", key, "v2")
    got = runner.run("config", "get", key)
    assert got.stdout.strip() == "v2", got.stdout


def test_format_outside_the_closed_set_exits_65(grim_at, project_dir: Path) -> None:
    write_config(project_dir)
    result = grim_at(project_dir).run(
        "config", "set", FORMAT_KEY.format("opencode"), "v3", check=False
    )
    assert result.returncode == 65, (
        f"format v3 must exit 65, got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )


def test_format_refused_on_a_client_without_generations(
    grim_at, project_dir: Path
) -> None:
    write_config(project_dir)
    result = grim_at(project_dir).run(
        "config", "set", FORMAT_KEY.format("kilo"), "v1", check=False
    )
    assert result.returncode == 65, (
        f"format on kilo must exit 65, got {result.returncode}; "
        f"stderr: {result.stderr.strip()}"
    )


def test_format_hand_written_on_a_client_without_generations_exits_78(
    grim_at, project_dir: Path
) -> None:
    cfg = write_config(project_dir)
    with cfg.open("a", encoding="utf-8", newline="\n") as fh:
        fh.write('\n[options.vendors.kilo]\nformat = "v1"\n')
    result = grim_at(project_dir).run("config", "list", check=False)
    assert result.returncode == 78, (
        f"a hand-written format on kilo must exit 78, "
        f"got {result.returncode}; stderr: {result.stderr.strip()}"
    )


def test_format_row_listed_once_the_vendor_is_named(grim_at, project_dir: Path) -> None:
    write_config(project_dir)
    runner = grim_at(project_dir)
    key = FORMAT_KEY.format("opencode")
    runner.run("config", "set", key, "v1")
    rows = {r["key"]: r for r in runner.json("config", "list", "--all")["items"]}
    assert key in rows, f"config list --all must carry {key}; got {sorted(rows)}"
    assert rows[key]["type"] == "string"


def test_contract_wave_names(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """The token name and the JSON names of the native-keys contract."""
    write_config(project_dir)
    runner = grim_at(project_dir)

    runner.run("config", "set", DERIVE_KEY.format("opencode"), "false")
    keys = {r["key"] for r in runner.json("config", "list", "--all")["items"]}
    assert NATIVE_KEYS_KEY in keys
    assert DERIVE_KEY.format("opencode") in keys

    skill = project_dir / "code-review"
    _write(
        skill / "SKILL.md",
        "---\nname: code-review\ndescription: Review code.\n---\n# Body\n",
    )
    built = runner.json("build", str(skill))
    assert built["native_fields"] == []

    tokened = project_dir / "native-review"
    _write(
        tokened / "SKILL.md",
        "---\nname: native-review\ndescription: Review code.\nmetadata:\n"
        "  native.claude.effort: high\n---\n# Body\n",
    )
    runner.run("release", str(tokened), f"{registry}/{unique_repo}/native-review:1")
    manifest = fetch_manifest(f"{unique_repo}/native-review", "1")
    assert manifest["annotations"]["com.grimoire.requires-features"] == "native-keys"
