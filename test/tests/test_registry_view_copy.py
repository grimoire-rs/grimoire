# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""The registry command the site copies is plain text; grim must get it intact.

The site prints ``grim config registry add <alias> --index <url>
--include="<p>" ... --exclude="<p>" ...`` (and a ``--global`` form) for the
user to paste. Every pattern must reach grim verbatim through bash, cmd and
PowerShell, and the ``[[registries]]`` TOML snippet must load to the same
entry and browse the same rows. The cmd case runs only on Windows CI.
"""

from __future__ import annotations

import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any

import pytest
from src.helpers import write_config
from src.index_fixture import (
    KindedIndex,
    package,
    search_envelope,
    write_all_json,
)
from src.runner import GrimRunner

ALIAS = "a" * 31 + "b"
INCLUDES = [
    "acme/*",
    "acme/payments/**",
    "acme/team_1.x-y/?",
    "acme/[ab]x",
    "{acme/a,acme/b}/**",
    "ghcr.io:443/acme/*",
]
EXCLUDES = ["**/legacy-*"]
URL = "https://index.acme.example/"


def _flags() -> list[str]:
    return [f'--include="{p}"' for p in INCLUDES] + [
        f'--exclude="{p}"' for p in EXCLUDES
    ]


def _posix_command(grim: Path, scope: str, url: str) -> str:
    head = f"'{grim}' {scope}config registry add {ALIAS} --index {url}"
    return " ".join([head, *_flags()])


def _cmd_command(grim: Path, scope: str, url: str) -> str:
    head = f'"{grim}" {scope}config registry add {ALIAS} --index {url}'
    return " ".join([head, *_flags()])


def _run_shell(
    shell: str, grim: Path, scope: str, url: str, runner: GrimRunner
) -> subprocess.CompletedProcess[str]:
    cwd = runner.cwd
    if shell == "bash":
        if sys.platform == "win32":
            pytest.skip("POSIX bash case; Windows runs the cmd case")
        cmd = _posix_command(grim, scope, url)
        argv: str | list[str] = cmd
        kwargs: dict[str, Any] = {"shell": True, "executable": "/bin/bash"}
    elif shell == "cmd":
        if sys.platform != "win32":
            pytest.skip(
                "cmd.exe exists only on Windows; the Windows CI deep run covers this case"
            )
        argv = _cmd_command(grim, scope, url)
        kwargs = {"shell": True}
    else:
        pwsh = shutil.which("pwsh")
        if pwsh is None:
            pytest.skip("pwsh not on PATH")
        cmd = (
            f"& '{grim}' {scope}config registry add {ALIAS} --index {url} "
            + " ".join(_flags())
        )
        argv = [pwsh, "-NoProfile", "-Command", cmd]
        kwargs = {}
    return subprocess.run(
        argv,
        check=False,
        cwd=cwd,
        env=runner.env,
        capture_output=True,
        text=True,
        encoding="utf-8",
        stdin=subprocess.DEVNULL,
        **kwargs,
    )


SHELLS = ["bash", "cmd", "pwsh"]
SCOPES = [("project", ""), ("global", "--global ")]


def _show(runner: GrimRunner, scope: str) -> dict:
    flag = ("--global",) if scope == "global" else ()
    return runner.json(*flag, "config", "registry", "show", ALIAS)


@pytest.mark.parametrize("shell", SHELLS)
@pytest.mark.parametrize(("scope", "flag"), SCOPES)
def test_the_copied_command_stores_every_pattern_verbatim(
    shell: str, scope: str, flag: str, grim_at, grim_binary: Path, project_dir: Path
) -> None:
    write_config(project_dir)
    runner = grim_at(project_dir)
    if scope == "global":
        (runner.grim_home / "grimoire.toml").write_text(
            "[skills]\n\n[rules]\n", encoding="utf-8", newline="\n"
        )

    result = _run_shell(shell, grim_binary.resolve(), flag, URL, runner)

    assert result.returncode == 0, f"{shell} {scope}: stderr: {result.stderr}"
    shown = _show(runner, scope)
    assert shown["include"] == INCLUDES, f"{shell} {scope}: {shown!r}"
    assert shown["exclude"] == EXCLUDES, f"{shell} {scope}: {shown!r}"


def _toml_snippet(url: str) -> str:
    def arr(items: list[str]) -> str:
        return "[" + ", ".join(f'"{p}"' for p in items) + "]"

    return (
        "[[registries]]\n"
        f'alias = "{ALIAS}"\n'
        f'index = "{url}"\n'
        f"include = {arr(INCLUDES)}\n"
        f"exclude = {arr(EXCLUDES)}\n"
        "\n[skills]\n\n[rules]\n"
    )


def test_the_toml_snippet_matches_the_cli_entry_and_browses_the_same_rows(
    grim_at,
    grim_binary: Path,
    project_dir: Path,
    tmp_path: Path,
    kind_server: KindedIndex,
) -> None:
    write_all_json(
        kind_server.root,
        [
            package("pay", "skill", "ghcr.io/acme/payments/cards", "Shown"),
            package("old", "skill", "ghcr.io/acme/payments/legacy-cards", "Excluded"),
            package("other", "skill", "ghcr.io/other/tool", "Not included"),
        ],
    )
    cli_dir = project_dir
    toml_dir = tmp_path / "toml-project"
    toml_dir.mkdir()
    write_config(cli_dir)
    cli = grim_at(cli_dir)
    shell = "cmd" if sys.platform == "win32" else "bash"
    added = _run_shell(shell, grim_binary.resolve(), "", kind_server.base, cli)
    assert added.returncode == 0, added.stderr

    (toml_dir / "grimoire.toml").write_text(
        _toml_snippet(kind_server.base), encoding="utf-8", newline="\n"
    )
    snippet = grim_at(toml_dir)

    assert _show(snippet, "project") == _show(cli, "project")
    rows = {
        name: sorted(r["repo"] for r in search_envelope(runner)["items"])
        for name, runner in (("cli", cli), ("toml", snippet))
    }
    assert rows["cli"] == rows["toml"], rows
    assert rows["cli"] == ["ghcr.io/acme/payments/cards"], (
        f"the filter must admit one row and hide the other two: {rows}"
    )
