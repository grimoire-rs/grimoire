# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""Droid and Gemini CLI hooks: global-scope splice into the client's own
settings file, and no write at project scope.

**S-1701** (Droid, and the Gemini equivalent): a global install splices one
marked element into `~/.factory/settings.json` (Claude shape, timeout in
seconds) and `<gemini root>/settings.json` (group shape, `name` on the element,
timeout in milliseconds, Gemini's own event member). **S-1704**: at project
scope neither client is written and the warning points at `--global`.
"""

from __future__ import annotations

import json
import os
import shlex
from pathlib import Path

import pytest
from src.helpers import make_artifact, write_config
from src.runner import GrimRunner

pytestmark = pytest.mark.skipif(
    os.name == "nt",
    reason="the hook launcher and its registered command are POSIX-only in v1",
)

HOOK_TOML = """\
schema = 1
name = "shell-guard"
description = "Observes Bash tool calls before they run."

[[hooks]]
id = "guard"
event = "PreToolUse"
tier = "observer"
matcher = "Bash"
command = "sh guard.sh"
timeout = 5
"""

GUARD_SH = "#!/bin/sh\ncat > /dev/null\nprintf '{}'\n"

MARKER_KEY = "com.grimoire.managed"
MARKER_VALUE = "hook-dispatcher"


def _publish_hook(unique_repo: str):
    return make_artifact(
        f"{unique_repo}/shell-guard",
        "hook",
        {"shell-guard/hook.toml": HOOK_TOML, "shell-guard/guard.sh": GUARD_SH},
        tag="1",
    )


def _declare_globally(runner: GrimRunner, ref: str) -> None:
    lines = [
        "[hooks]",
        f'shell-guard = "{ref}"',
        "",
        "[options.experimental]",
        "hooks = true",
        "",
    ]
    home = Path(runner.grim_home)
    home.mkdir(parents=True, exist_ok=True)
    (home / "grimoire.toml").write_text(
        "\n".join(lines), encoding="utf-8", newline="\n"
    )


def _rows(runner: GrimRunner) -> list[dict]:
    path = Path(runner.grim_home) / "hooks" / "dispatch.json"
    if not path.is_file():
        return []
    return [
        row
        for root in json.loads(path.read_text(encoding="utf-8"))["roots"].values()
        for row in root["hooks"]
    ]


def _marked(settings: dict, member: str) -> list[dict]:
    return [
        element
        for group in settings.get("hooks", {}).get(member, [])
        for element in group.get("hooks", [])
        if element.get(MARKER_KEY) == MARKER_VALUE
    ]


def _install_globally(grim: GrimRunner, unique_repo: str) -> Path:
    home = Path(grim.home)
    hook = _publish_hook(unique_repo)
    _declare_globally(grim, hook.fq)
    for marker in (".factory", ".gemini"):
        (home / marker).mkdir(parents=True, exist_ok=True)
    grim.run("lock", "--global")
    grim.json("install", "--global", "--trust-hooks")
    return home


def test_global_arming_splices_droid_and_gemini(
    grim, registry: str, unique_repo: str
) -> None:
    """**S-1701.** One global install arms a Droid element (seconds, Claude
    shape) and a Gemini element (milliseconds, `name`, `BeforeTool`), each
    calling the launcher with the canonical event, and a second install writes
    nothing.
    """
    home = _install_globally(grim, unique_repo)
    launcher = Path(grim.grim_home) / "hooks" / "grim-hook"
    table = launcher.parent / "dispatch.json"
    (token,) = json.loads(table.read_text(encoding="utf-8"))["roots"]

    droid_file = home / ".factory" / "settings.json"
    droid = json.loads(droid_file.read_text(encoding="utf-8"))
    [element] = _marked(droid, "PreToolUse")
    assert droid["hooks"]["PreToolUse"][0]["matcher"] == "Bash", droid
    assert shlex.split(element["command"]) == [
        str(launcher),
        "droid",
        "PreToolUse",
        token,
    ], element
    assert element["timeout"] == 5, "droid's timeout is seconds, like claude's"
    assert "name" not in element, element

    gemini_file = home / ".gemini" / "settings.json"
    gemini = json.loads(gemini_file.read_text(encoding="utf-8"))
    [g_element] = _marked(gemini, "BeforeTool")
    assert gemini["hooks"]["BeforeTool"][0]["matcher"] == "Bash", gemini
    assert "PreToolUse" not in gemini["hooks"], (
        "gemini registers its own event spelling"
    )
    assert shlex.split(g_element["command"]) == [
        str(launcher),
        "gemini",
        "PreToolUse",
        token,
    ], g_element
    assert g_element["name"] == "grimoire", g_element
    assert g_element["timeout"] == 5000, "gemini's timeout is milliseconds"

    assert {"droid", "gemini"} <= {r["client"] for r in _rows(grim)}, _rows(grim)

    watched = {"droid": droid_file, "gemini": gemini_file, "table": table}
    before = {
        name: (path.read_bytes(), path.stat().st_mtime_ns)
        for name, path in watched.items()
    }
    again = grim.run("install", "--global", "--trust-hooks", format="json")
    assert again.returncode == 0, again.stderr
    after = {
        name: (path.read_bytes(), path.stat().st_mtime_ns)
        for name, path in watched.items()
    }
    assert after == before, "a re-converge must write zero bytes"


def test_project_scope_writes_nothing_for_droid_and_gemini(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """**S-1704.** A project install with droid and gemini selected writes
    neither client's file and the warning points at `--global`; a client that
    does arm at project scope (qoder) is the positive control.
    """
    hook = _publish_hook(unique_repo)
    write_config(
        project_dir,
        hooks={"shell-guard": hook.fq},
        options={"clients": '["droid", "gemini", "qoder"]'},
    )
    (project_dir / ".qoder").mkdir(exist_ok=True)
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")

    result = runner.run("install", "--trust-hooks", check=False)
    assert result.returncode == 0, result.stderr
    for client in ("droid", "gemini"):
        warning = next(
            (
                line
                for line in result.stderr.splitlines()
                if client in line and "--global" in line
            ),
            "",
        )
        assert "global-only" in warning, result.stderr
    assert (
        not (project_dir / ".factory").exists()
        and not (project_dir / ".gemini").exists()
    )
    assert [r["client"] for r in _rows(runner)] == ["qoder"], (
        "POSITIVE CONTROL: qoder must arm"
    )


def _flat_marked(hooks_file: dict, member: str) -> list[dict]:
    return [
        e
        for e in hooks_file.get("hooks", {}).get(member, [])
        if e.get(MARKER_KEY) == MARKER_VALUE
    ]


def test_global_arming_splices_cursor_and_junie(
    grim, registry: str, unique_repo: str
) -> None:
    """A global install writes Cursor's flat `hooks.json` (version 1, camelCase
    member, `matcher` inside the element) and Junie's Claude-shaped `config.json`,
    both calling the launcher with the canonical event; a second install writes
    nothing.
    """
    home = Path(grim.home)
    hook = _publish_hook(unique_repo)
    _declare_globally(grim, hook.fq)
    for marker in (".cursor", ".junie"):
        (home / marker).mkdir(parents=True, exist_ok=True)
    grim.run("lock", "--global")
    grim.json("install", "--global", "--trust-hooks")
    launcher = Path(grim.grim_home) / "hooks" / "grim-hook"
    table = launcher.parent / "dispatch.json"
    (token,) = json.loads(table.read_text(encoding="utf-8"))["roots"]

    cursor_file = home / ".cursor" / "hooks.json"
    cursor = json.loads(cursor_file.read_text(encoding="utf-8"))
    assert cursor["version"] == 1, cursor
    [element] = _flat_marked(cursor, "preToolUse")
    assert shlex.split(element["command"]) == [
        str(launcher),
        "cursor",
        "PreToolUse",
        token,
    ], element
    assert element["matcher"] == "Bash" and element["timeout"] == 5, element
    assert "failClosed" not in element and "type" not in element, (
        "an observer is fail-open"
    )

    junie_file = home / ".junie" / "config.json"
    junie = json.loads(junie_file.read_text(encoding="utf-8"))
    [j_element] = _marked(junie, "PreToolUse")
    assert junie["hooks"]["PreToolUse"][0]["matcher"] == "Bash", junie
    assert shlex.split(j_element["command"]) == [
        str(launcher),
        "junie",
        "PreToolUse",
        token,
    ], j_element

    assert {"cursor", "junie"} <= {r["client"] for r in _rows(grim)}, _rows(grim)

    watched = {"cursor": cursor_file, "junie": junie_file, "table": table}
    before = {n: (p.read_bytes(), p.stat().st_mtime_ns) for n, p in watched.items()}
    again = grim.run("install", "--global", "--trust-hooks", format="json")
    assert again.returncode == 0, again.stderr
    after = {n: (p.read_bytes(), p.stat().st_mtime_ns) for n, p in watched.items()}
    assert after == before, "a re-converge must write zero bytes"


def test_project_scope_writes_nothing_for_cursor_and_junie(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A project install with cursor and junie selected writes neither file."""
    hook = _publish_hook(unique_repo)
    write_config(
        project_dir,
        hooks={"shell-guard": hook.fq},
        options={"clients": '["cursor", "junie", "qoder"]'},
    )
    (project_dir / ".qoder").mkdir(exist_ok=True)
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")

    result = runner.run("install", "--trust-hooks", check=False)
    assert result.returncode == 0, result.stderr
    for client in ("cursor", "junie"):
        warning = next(
            (
                line
                for line in result.stderr.splitlines()
                if client in line and "--global" in line
            ),
            "",
        )
        assert "global-only" in warning, result.stderr
    assert not (project_dir / ".cursor" / "hooks.json").exists()
    assert not (project_dir / ".junie" / "config.json").exists()
    assert [r["client"] for r in _rows(runner)] == ["qoder"], (
        "POSITIVE CONTROL: qoder must arm"
    )


GATEKEEPER_TOML = HOOK_TOML.replace('tier = "observer"', 'tier = "gatekeeper"')


def test_global_arming_writes_antigravity_entry_and_kiro_file(
    grim, registry: str, unique_repo: str
) -> None:
    """A global install writes Antigravity's `grimoire` entry (matcher group,
    seconds timeout, no marker) beside a foreign entry, and Kiro's own file
    (`version: v1`, matcher-less, no timeout of 0); both call the launcher with
    the canonical event, and a second install writes nothing.
    """
    home = Path(grim.home)
    hook = _publish_hook(unique_repo)
    _declare_globally(grim, hook.fq)
    (home / ".gemini" / "config").mkdir(parents=True, exist_ok=True)
    (home / ".kiro").mkdir(parents=True, exist_ok=True)
    foreign = {"mine": {"Stop": [{"command": "true"}]}}
    agy_file = home / ".gemini" / "config" / "hooks.json"
    agy_file.write_text(json.dumps(foreign), encoding="utf-8", newline="\n")
    grim.run("lock", "--global")
    grim.json("install", "--global", "--trust-hooks")
    launcher = Path(grim.grim_home) / "hooks" / "grim-hook"
    table = launcher.parent / "dispatch.json"
    (token,) = json.loads(table.read_text(encoding="utf-8"))["roots"]

    agy = json.loads(agy_file.read_text(encoding="utf-8"))
    assert agy["mine"] == foreign["mine"], "a foreign entry is untouched"
    [group] = agy["grimoire"]["PreToolUse"]
    assert group["matcher"] == "Bash", group
    [handler] = group["hooks"]
    assert shlex.split(handler["command"]) == [
        str(launcher),
        "antigravity",
        "PreToolUse",
        token,
    ], handler
    assert handler["timeout"] == 5 and handler["type"] == "command", handler

    kiro_file = home / ".kiro" / "hooks" / "grimoire.json"
    kiro = json.loads(kiro_file.read_text(encoding="utf-8"))
    assert kiro["version"] == "v1", kiro
    [entry] = kiro["hooks"]
    assert entry["trigger"] == "PreToolUse" and entry["enabled"] is True, entry
    assert "matcher" not in entry and entry["timeout"] == 5, entry
    assert shlex.split(entry["action"]["command"]) == [
        str(launcher),
        "kiro",
        "PreToolUse",
        token,
    ], entry

    assert {"antigravity", "kiro"} <= {r["client"] for r in _rows(grim)}, _rows(grim)

    watched = {"antigravity": agy_file, "kiro": kiro_file, "table": table}
    before = {n: (p.read_bytes(), p.stat().st_mtime_ns) for n, p in watched.items()}
    again = grim.run("install", "--global", "--trust-hooks", format="json")
    assert again.returncode == 0, again.stderr
    after = {n: (p.read_bytes(), p.stat().st_mtime_ns) for n, p in watched.items()}
    assert after == before, "a re-converge must write zero bytes"

    grim.run("uninstall", "--global", "hook", "shell-guard")
    left = json.loads(agy_file.read_text(encoding="utf-8"))
    assert left == foreign, (
        f"uninstall removes the whole grimoire entry and nothing else: {left}"
    )


def test_kiro_declines_a_pre_gatekeeper_and_antigravity_arms_it(
    grim, registry: str, unique_repo: str
) -> None:
    """A gatekeeper at `PreToolUse` is a tier decline on Kiro (no verdict
    channel) and arms on Antigravity."""
    home = Path(grim.home)
    hook = make_artifact(
        f"{unique_repo}/shell-guard",
        "hook",
        {"shell-guard/hook.toml": GATEKEEPER_TOML, "shell-guard/guard.sh": GUARD_SH},
        tag="1",
    )
    _declare_globally(grim, hook.fq)
    (home / ".gemini" / "config").mkdir(parents=True, exist_ok=True)
    (home / ".kiro").mkdir(parents=True, exist_ok=True)
    grim.run("lock", "--global")
    result = grim.run("install", "--global", "--trust-hooks", check=False)
    assert result.returncode == 0, result.stderr
    assert not (home / ".kiro" / "hooks" / "grimoire.json").exists()
    assert "grimoire" in json.loads(
        (home / ".gemini" / "config" / "hooks.json").read_text(encoding="utf-8")
    )
    assert {r["client"] for r in _rows(grim)} >= {"antigravity"}
    assert "kiro" not in {r["client"] for r in _rows(grim)}, (
        "a declined pair gets no dispatch row"
    )


def test_project_scope_writes_nothing_for_antigravity_and_kiro(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A project install with antigravity and kiro selected writes neither file."""
    hook = _publish_hook(unique_repo)
    write_config(
        project_dir,
        hooks={"shell-guard": hook.fq},
        options={"clients": '["antigravity", "kiro", "qoder"]'},
    )
    (project_dir / ".qoder").mkdir(exist_ok=True)
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")

    result = runner.run("install", "--trust-hooks", check=False)
    assert result.returncode == 0, result.stderr
    for client in ("antigravity", "kiro"):
        warning = next(
            (
                line
                for line in result.stderr.splitlines()
                if client in line and "--global" in line
            ),
            "",
        )
        assert "global-only" in warning, result.stderr
    assert not (project_dir / ".agents" / "hooks.json").exists()
    assert not (project_dir / ".kiro" / "hooks").exists()
    assert [r["client"] for r in _rows(runner)] == ["qoder"], (
        "POSITIVE CONTROL: qoder must arm"
    )
