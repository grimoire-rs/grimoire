# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""`grim build` and the native hook handler table (`handler = { type = ... }`).

A native handler is a client's own hook type (prompt, agent, http, mcp_tool)
and needs `schema = 2`. The command form stays the launcher's.
"""

from __future__ import annotations

from pathlib import Path

HOOK_TOML = """\
schema = {schema}
name = "native-ask"
description = "Asks a model to check a stop."

[[hooks]]
id = "ask"
event = "Stop"
tier = "observer"

[hooks.claude]
handler = {handler}
"""

PROMPT = '{ type = "prompt", prompt = "check it" }'


def _hook_dir(root: Path, schema: int, handler: str) -> Path:
    hook = root / "native-ask"
    hook.mkdir()
    (hook / "hook.toml").write_text(
        HOOK_TOML.format(schema=schema, handler=handler), encoding="utf-8", newline="\n"
    )
    return hook


def test_build_refuses_a_handler_at_schema_one(grim_at, project_dir: Path) -> None:
    runner = grim_at(project_dir)

    refused = runner.run("build", str(_hook_dir(project_dir, 1, PROMPT)), check=False)

    assert refused.returncode == 65, refused.stderr
    assert "schema = 2" in refused.stderr, refused.stderr


def test_build_accepts_a_native_only_handler_at_schema_two(
    grim_at, project_dir: Path
) -> None:
    runner = grim_at(project_dir)

    assert (
        runner.json("build", str(_hook_dir(project_dir, 2, PROMPT)))["kind"] == "hook"
    )


def test_build_refuses_a_command_type_handler(grim_at, project_dir: Path) -> None:
    runner = grim_at(project_dir)

    refused = runner.run(
        "build",
        str(_hook_dir(project_dir, 2, '{ type = "command", command = "x" }')),
        check=False,
    )

    assert refused.returncode == 65, refused.stderr
