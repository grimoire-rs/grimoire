# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""Warnings for a tool limit a client cannot apply.

An agent with ``tools`` installs with every tool on Codex, Cursor and Goose, and
four harnesses take the names as written without a run showing they limit them.
A skill with ``claude.disallowed-tools`` loses the limit on every client but
Claude. None of these skips an install: the build and each install warn.
"""

from __future__ import annotations

import re
from pathlib import Path

import pytest
from src.helpers import write_config

CANNOT_LIMIT = ("codex", "cursor", "goose")
UNVERIFIED = ("copilot", "gemini", "droid", "antigravity")


def _write(path: Path, body: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(body, encoding="utf-8", newline="\n")


def _agent(project_dir: Path) -> Path:
    write_config(project_dir)
    path = project_dir / "authored" / "rev.md"
    _write(
        path,
        "---\nname: rev\ndescription: Reviews code.\ntools: Read, Grep\n---\n# rev\nbody\n",
    )
    return path


def _skill(project_dir: Path) -> Path:
    write_config(project_dir)
    path = project_dir / "authored" / "lim-skill"
    _write(
        path / "SKILL.md",
        "---\nname: lim-skill\ndescription: A skill.\nmetadata:\n"
        "  claude.disallowed-tools: Bash\n---\n# lim-skill\n",
    )
    return path


def _cannot_limit(client: str) -> str:
    return f"agent 'rev' for {client}: cannot limit tools; installed with every tool"


def _unverified(client: str) -> str:
    return (
        f"agent 'rev' for {client}: tool names are passed as written; "
        f"{client} may not limit them"
    )


def test_build_names_every_client_that_cannot_limit_an_agents_tools(
    grim_at, project_dir: Path
) -> None:
    result = grim_at(project_dir).run(
        "build", str(_agent(project_dir)), "--kind", "agent"
    )

    for client in CANNOT_LIMIT:
        assert _cannot_limit(client) in result.stderr, client
    for client in UNVERIFIED:
        assert _unverified(client) in result.stderr, client


@pytest.mark.parametrize("client", CANNOT_LIMIT)
def test_install_warns_when_a_client_cannot_limit_tools(
    grim_at, project_dir: Path, client: str
) -> None:
    result = grim_at(project_dir).run(
        "install", str(_agent(project_dir)), "--kind", "agent", "--client", client
    )

    assert _cannot_limit(client) in result.stderr, result.stderr


@pytest.mark.parametrize("client", UNVERIFIED)
def test_install_warns_when_a_harness_may_not_limit_tools(
    grim_at, project_dir: Path, client: str
) -> None:
    result = grim_at(project_dir).run(
        "install", str(_agent(project_dir)), "--kind", "agent", "--client", client
    )

    assert _unverified(client) in result.stderr, result.stderr


def test_an_agent_without_tools_warns_nothing_about_limits(
    grim_at, project_dir: Path
) -> None:
    write_config(project_dir)
    path = project_dir / "authored" / "rev.md"
    _write(path, "---\nname: rev\ndescription: d\n---\n# rev\nbody\n")

    result = grim_at(project_dir).run(
        "install", str(path), "--kind", "agent", "--client", "codex"
    )

    assert "cannot limit tools" not in result.stderr


def test_build_lists_the_clients_a_skill_limit_does_not_reach(
    grim_at, project_dir: Path
) -> None:
    result = grim_at(project_dir).run("build", str(_skill(project_dir)))

    lines = [
        line
        for line in result.stderr.splitlines()
        if "'claude.disallowed-tools' has no equivalent" in line
    ]
    assert len(lines) == 1, result.stderr
    assert lines[0].count("skill 'lim-skill' for ") == 1, lines[0]
    assert "codex" in lines[0] and "cursor" in lines[0], lines[0]
    assert "claude," not in lines[0] and "for claude" not in lines[0], lines[0]


def test_install_warns_per_non_claude_client_and_not_for_claude(
    grim_at, project_dir: Path
) -> None:
    src = _skill(project_dir)
    runner = grim_at(project_dir)

    cursor = runner.run("install", str(src), "--client", "cursor")
    assert (
        "skill 'lim-skill' for cursor: 'claude.disallowed-tools' has no equivalent; "
        "installed without the limit" in cursor.stderr
    ), cursor.stderr

    # A dev install packs the source first, so the build's client list prints
    # too; what must never appear is Claude among the named clients.
    claude = runner.run("install", str(src), "--client", "claude")
    assert not re.search(
        r"skill 'lim-skill' for [^:]*\bclaude\b[^:]*: 'claude\.disallowed-tools'",
        claude.stderr,
    ), claude.stderr


def test_dev_install_names_only_the_selected_clients(
    grim_at, project_dir: Path
) -> None:
    src = _skill(project_dir)
    runner = grim_at(project_dir)
    needle = "'claude.disallowed-tools' has no equivalent"

    claude = runner.run("install", str(src), "--client", "claude")
    assert needle not in claude.stderr, claude.stderr

    cursor = runner.run("install", str(src), "--client", "cursor", "--force")
    lines = [ln for ln in cursor.stderr.splitlines() if needle in ln]
    assert len(lines) == 1 and "for cursor:" in lines[0], cursor.stderr
    assert "codex" not in lines[0], lines[0]
