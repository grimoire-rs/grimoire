# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""A locked path source that carries ``native.*`` metadata across the upgrade.

A path source is live for native keys on presence alone, so a skill an earlier
grim copied verbatim is rendered differently by this one. The new render must
settle: the next ``update`` rewrites nothing and ``status`` never reports the
output as modified. A key naming no client stays plain metadata and installs
byte-identical.
"""

from __future__ import annotations

from pathlib import Path


def _write(path: Path, body: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(body, encoding="utf-8", newline="\n")


def _project(project_dir: Path, metadata: str) -> Path:
    skill = project_dir / "skills" / "up-skill"
    _write(
        skill / "SKILL.md",
        f"---\nname: up-skill\ndescription: A skill.\nmetadata:\n{metadata}---\n# Up\n",
    )
    _write(project_dir / "grimoire.toml", '[skills]\nup-skill = "./skills/up-skill"\n')
    return skill


def _state(runner, name: str) -> str:
    items = runner.json("status")["items"]
    return next(e["state"] for e in items if e["name"] == name)


def test_a_rendered_native_key_settles_on_the_next_update(
    grim_at, project_dir: Path
) -> None:
    _project(project_dir, "  native.claude.effort: high\n")
    runner = grim_at(project_dir)
    runner.env["GRIM_OFFLINE"] = "1"
    runner.run("lock")
    runner.run("install", "--client", "claude")
    installed = project_dir / ".claude/skills/up-skill/SKILL.md"
    first = installed.read_bytes()

    assert b"effort: high" in first
    assert _state(runner, "up-skill") == "installed"

    runner.run("update", "--client", "claude")

    assert installed.read_bytes() == first
    assert _state(runner, "up-skill") == "installed"


def test_a_key_for_no_known_client_stays_plain_metadata(
    grim_at, project_dir: Path
) -> None:
    skill = _project(project_dir, "  native.nobody.effort: high\n")
    runner = grim_at(project_dir)
    runner.env["GRIM_OFFLINE"] = "1"
    runner.run("lock")

    runner.run("install", "--client", "claude")

    installed = project_dir / ".claude/skills/up-skill/SKILL.md"
    assert installed.read_bytes() == (skill / "SKILL.md").read_bytes()
    assert _state(runner, "up-skill") == "installed"


def test_removing_the_key_returns_the_skill_to_its_plain_bytes(
    grim_at, project_dir: Path
) -> None:
    skill = _project(project_dir, "  native.claude.effort: high\n")
    runner = grim_at(project_dir)
    runner.env["GRIM_OFFLINE"] = "1"
    runner.run("lock")
    runner.run("install", "--client", "claude")

    _write(
        skill / "SKILL.md",
        "---\nname: up-skill\ndescription: A skill.\n---\n# Up\n",
    )
    runner.run("update", "--client", "claude")

    installed = project_dir / ".claude/skills/up-skill/SKILL.md"
    assert installed.read_bytes() == (skill / "SKILL.md").read_bytes()
    assert _state(runner, "up-skill") == "installed"
