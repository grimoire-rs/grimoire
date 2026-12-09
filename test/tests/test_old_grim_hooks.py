# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""Hooks armed by grim 0.17.0 and by the grim under test, on one machine.

``GRIM_OLD_BIN_0_17_0`` is the v0.17.0 release binary, checked by
``src.old_grim``; the module skips when it is unset.  Three directions:

* old writer, new reader: hooks 0.17.0 armed survive a newer ``install``
  byte for byte, and the new launcher still answers a Codex deny;
* the new grim adds a field-bearing hook beside them without touching them;
* new writer, old reader: the 0.17.0 launcher and the 0.17.0 commands meet
  elements and dispatch rows they have no word for.

The 0.17.0 launcher is the one a 0.17.0 install wrote, copied beside a copy of
the current table, because a launcher reads the table next to itself.
"""

from __future__ import annotations

import json
import os
import shlex
import shutil
import subprocess
from pathlib import Path

import pytest
from src.helpers import make_artifact, write_config
from src.hook_launcher import run_launcher
from src.old_grim import OLD_BIN_0_17_0, checked_old_grim_0_17_0
from src.registry import REGISTRY_HOST
from src.runner import GrimRunner

pytestmark = [
    pytest.mark.skipif(
        not OLD_BIN_0_17_0, reason="GRIM_OLD_BIN_0_17_0 names no grim 0.17.0 binary"
    ),
    pytest.mark.skipif(
        os.name == "nt",
        reason="the 0.17.0 release binary and the hook launcher are POSIX-only",
    ),
]

MARKER_KEY = "com.grimoire.managed"

GATE_TOML = """\
schema = 1
name = "gate"
description = "Denies every write."

[[hooks]]
id = "deny"
event = "PreToolUse"
tier = "gatekeeper"
matcher = "Read|Write"
command = "sh deny.sh"
timeout = 5
"""
DENY_SH = (
    '#!/bin/sh\ncat > /dev/null\necho \'{"decision":"deny","reason":"guarded"}\'\n'
)

PARTITION_TOML = """\
schema = 1
name = "status"
description = "Observes writes with a status message."

[[hooks]]
id = "watch"
event = "PreToolUse"
tier = "observer"
matcher = "Read|Write"
command = "sh watch.sh"
timeout = 5

[hooks.claude]
statusMessage = "checking"
"""

NATIVE_EVENT_TOML = """\
schema = 1
name = "prompt"
description = "Observes prompts at the client's own event."

[[hooks]]
id = "ask"
event = "PreToolUse"
tier = "observer"
command = "sh watch.sh"
timeout = 5

[hooks.claude]
event = "UserPromptSubmit"
"""

HANDLER_TOML = """\
schema = 2
name = "ask"
description = "Asks a model to check a stop."

[[hooks]]
id = "ask"
event = "Stop"
tier = "observer"

[hooks.claude]
handler = { type = "prompt", prompt = "check it" }
"""

OBSERVER_TOML = """\
schema = 1
name = "all"
description = "Observes writes on every client."

[[hooks]]
id = "all"
event = "PreToolUse"
tier = "observer"
matcher = "Read|Write"
command = "sh watch.sh"
timeout = 5
"""


def _watch_sh(marker: Path) -> str:
    return f"#!/bin/sh\ncat > /dev/null\ntouch '{marker}'\nprintf '{{}}'\n"


def _publish(unique_repo: str, name: str, toml: str, **files: str):
    tree = {
        f"{name}/hook.toml": toml,
        **{f"{name}/{n}": body for n, body in files.items()},
    }
    return make_artifact(f"{unique_repo}/{name}", "hook", tree, tag="1")


def _declare_global(grim_home: Path, hooks: dict[str, str]) -> None:
    grim_home.mkdir(parents=True, exist_ok=True)
    lines = ["[hooks]", *(f'{name} = "{ref}"' for name, ref in hooks.items())]
    lines += ["", "[options.experimental]", "hooks = true", ""]
    (grim_home / "grimoire.toml").write_text(
        "\n".join(lines), encoding="utf-8", newline="\n"
    )


def _declare_project(runner: GrimRunner, hooks: dict[str, str]) -> None:
    write_config(runner.cwd, hooks=hooks)
    runner.run("config", "set", "options.experimental.hooks", "true")


def _converge(runner: GrimRunner, allow: tuple[str, ...] = ("hook", "allow")) -> None:
    runner.run("lock", "--global")
    runner.run("install", "--global", "--trust-workspace")
    runner.run("lock")
    runner.run("install", "--trust-workspace")
    runner.run(*allow)


class World:
    """One machine: an isolated home and GRIM_HOME, a project, and both grims."""

    def __init__(self, tmp_path: Path, old_bin: Path, new_bin: Path) -> None:
        self.grim_home = tmp_path / "grim-home"
        self.grim_home.mkdir()
        self.project = tmp_path / "project"
        (self.project / ".claude").mkdir(parents=True)
        self.old = GrimRunner(old_bin, self.grim_home, cwd=self.project)
        self.new = GrimRunner(new_bin, self.grim_home, cwd=self.project)
        self.home = self.old.home
        self.table = self.grim_home / "hooks" / "dispatch.json"
        self.launcher = self.grim_home / "hooks" / "grim-hook"
        self.scratch = tmp_path / "scratch"
        self.scratch.mkdir()

    def detect(self, *markers: str) -> None:
        for marker in markers:
            (self.home / marker).mkdir(parents=True, exist_ok=True)

    def snapshot(self) -> dict[str, bytes]:
        files = {
            "dispatch.json": self.table,
            "claude-global": self.home / ".claude" / "settings.json",
            "claude-project": self.project / ".claude" / "settings.local.json",
            "codex": self.home / ".codex" / "hooks.json",
            "copilot": self.home / ".copilot" / "hooks" / "grim.json",
        }
        return {
            name: path.read_bytes() for name, path in files.items() if path.is_file()
        }

    def roots(self) -> dict:
        return json.loads(self.table.read_text(encoding="utf-8"))["roots"]

    def rows(self) -> list[dict]:
        return [row for root in self.roots().values() for row in root["hooks"]]

    def marked(self, path: Path) -> list[dict]:
        return self.marked_json(path.read_bytes())

    @staticmethod
    def marked_json(raw: bytes) -> list[dict]:
        doc = json.loads(raw)
        return [
            e
            for groups in doc["hooks"].values()
            for g in groups
            for e in g["hooks"]
            if MARKER_KEY in e
        ]


@pytest.fixture(scope="module")
def old_bin(tmp_path_factory: pytest.TempPathFactory) -> Path:
    return checked_old_grim_0_17_0(tmp_path_factory.mktemp("old-grim-identity"))


@pytest.fixture()
def world(old_bin: Path, grim_binary: Path, tmp_path: Path, registry: str) -> World:
    return World(tmp_path, old_bin, grim_binary)


def _old_arms_the_gate(world: World, unique_repo: str) -> None:
    gate = _publish(unique_repo, "gate", GATE_TOML, **{"deny.sh": DENY_SH})
    world.detect(".claude", ".codex", ".copilot/skills")
    _declare_global(world.grim_home, {"gate": gate.fq})
    _declare_project(world.old, {"gate": gate.fq})
    _converge(world.old)


def _codex_operands(world: World) -> list[str]:
    doc = json.loads((world.home / ".codex" / "hooks.json").read_text(encoding="utf-8"))
    return shlex.split(doc["hooks"]["PreToolUse"][0]["hooks"][0]["command"])


def _states(runner: GrimRunner, *scope: str) -> dict[str, str]:
    return {
        item["name"]: item["state"] for item in runner.json(*scope, "status")["items"]
    }


def _fire(
    operands: list[str], event: str = "PreToolUse", tool: str = "Write"
) -> subprocess.CompletedProcess[str]:
    payload = {
        "hook_event_name": event,
        "tool_name": tool,
        "tool_input": {"file_path": "x"},
        "cwd": "/repo",
        "session_id": "s-1",
    }
    return run_launcher(operands[0], *operands[1:], stdin=json.dumps(payload))


def test_what_0_17_0_armed_survives_a_newer_install_and_still_denies(
    world: World, unique_repo: str
) -> None:
    _old_arms_the_gate(world, unique_repo)
    before = world.snapshot()
    assert set(before) == {
        "dispatch.json",
        "claude-global",
        "claude-project",
        "codex",
        "copilot",
    }, before.keys()
    old_states = (_states(world.old, "--global"), _states(world.old))

    world.new.run("install", "--global", "--trust-workspace")
    world.new.run("install", "--trust-workspace")

    after = world.snapshot()
    unchanged = {name for name in before if after[name] == before[name]}
    # 0.17.0 wrote the global Claude command as one shell string; the grim under test writes
    # the exec form. That rewrite is the only byte that moves, and the element otherwise stays.
    assert unchanged == set(before) - {"claude-global"}, unchanged
    [old_element] = world.marked_json(before["claude-global"])
    [new_element] = world.marked_json(after["claude-global"])
    assert (
        new_element["command"] == str(world.launcher)
        and " ".join([new_element["command"], *new_element["args"]])
        == old_element["command"]
    )
    assert {k: v for k, v in new_element.items() if k not in ("command", "args")} == {
        k: v for k, v in old_element.items() if k != "command"
    }
    assert (_states(world.new, "--global"), _states(world.new)) == old_states
    assert old_states[1] == {"gate": "installed"}
    assert _states(world.new) == {"gate": "installed"}

    denied = _fire(_codex_operands(world))
    assert denied.returncode == 0, denied.stderr
    answer = json.loads(denied.stdout)["hookSpecificOutput"]
    assert (
        answer["permissionDecision"] == "deny"
        and answer["permissionDecisionReason"] == "guarded"
    ), answer


def test_a_newer_field_bearing_hook_leaves_the_0_17_0_elements_alone(
    world: World, unique_repo: str
) -> None:
    _old_arms_the_gate(world, unique_repo)
    world.new.run("install", "--global", "--trust-workspace")
    settled = world.snapshot()
    [original] = world.marked(world.home / ".claude" / "settings.json")
    status = _publish(
        unique_repo,
        "status",
        PARTITION_TOML,
        **{"watch.sh": _watch_sh(world.scratch / "watch")},
    )
    gate_ref = f"{REGISTRY_HOST}/{unique_repo}/gate:1"
    _declare_global(world.grim_home, {"gate": gate_ref, "status": status.fq})

    world.new.run("lock", "--global")
    world.new.run("install", "--global", "--trust-workspace")

    after = world.snapshot()
    for name in ("codex", "copilot", "claude-project"):
        assert after[name] == settled[name], name
    elements = world.marked(world.home / ".claude" / "settings.json")
    assert original in elements and len(elements) == 2, elements
    [added] = [e for e in elements if e != original]
    assert added["statusMessage"] == "checking" and added["args"][:2] == [
        "claude",
        "PreToolUse",
    ], added
    assert added["args"][2] != original["args"][2], (
        "the partition has a root of its own"
    )
    old_roots = json.loads(settled["dispatch.json"])["roots"]
    new_roots = world.roots()
    for token, root in old_roots.items():
        assert all(row in new_roots[token]["hooks"] for row in root["hooks"]), (
            "the original rows stay as they were"
        )
    assert len(new_roots) == len(old_roots) + 1


NEW_CLIENT_MARKERS = (".factory", ".cursor", ".junie", ".gemini/config", ".kiro")


def _new_writer(world: World, unique_repo: str) -> dict[str, Path]:
    """0.17.0 arms the gate, then the grim under test arms every kind of hook 0.17.0 has no word for."""
    _old_arms_the_gate(world, unique_repo)
    old_dir = world.scratch / "old-hooks"
    old_dir.mkdir()
    shutil.copy2(world.launcher, old_dir / "grim-hook")
    marks = {
        name: world.scratch / f"ran-{name}" for name in ("status", "prompt", "all")
    }
    status = _publish(
        unique_repo,
        "status",
        PARTITION_TOML,
        **{"watch.sh": _watch_sh(marks["status"])},
    )
    prompt = _publish(
        unique_repo,
        "prompt",
        NATIVE_EVENT_TOML,
        **{"watch.sh": _watch_sh(marks["prompt"])},
    )
    every = _publish(
        unique_repo, "all", OBSERVER_TOML, **{"watch.sh": _watch_sh(marks["all"])}
    )
    handler = _publish(unique_repo, "ask", HANDLER_TOML)
    world.detect(*NEW_CLIENT_MARKERS)
    gate_ref = f"{REGISTRY_HOST}/{unique_repo}/gate:1"
    _declare_global(
        world.grim_home,
        {"gate": gate_ref, "status": status.fq, "prompt": prompt.fq, "all": every.fq},
    )
    _declare_project(world.new, {"gate": gate_ref, "ask": handler.fq})
    _converge(world.new, ("consent", "allow"))
    shutil.copy2(world.table, old_dir / "dispatch.json")
    return marks


def _roots_of(world: World) -> tuple[str, str]:
    """The base global root token (it carries the native-event row) and the partition root token."""
    roots = world.roots()
    base = next(
        t
        for t, r in roots.items()
        if any(h["event"] == "UserPromptSubmit" for h in r["hooks"])
    )
    partition = next(
        t for t, r in roots.items() if [h["artifact"] for h in r["hooks"]] == ["status"]
    )
    return base, partition


@pytest.fixture()
def mixed(world: World, unique_repo: str) -> tuple[World, dict[str, Path]]:
    return world, _new_writer(world, unique_repo)


def _ran(marks: dict[str, Path]) -> set[str]:
    return {name for name, path in marks.items() if path.exists()}


def test_the_0_17_0_launcher_skips_a_native_event_row_and_runs_one_partition_only(
    mixed,
) -> None:
    world, marks = mixed
    old = str(world.scratch / "old-hooks" / "grim-hook")
    base, partition = _roots_of(world)

    native = _fire([old, "claude", "UserPromptSubmit", base], event="UserPromptSubmit")
    assert (native.returncode, native.stdout, native.stderr) == (0, "", ""), native
    assert _ran(marks) == set(), "the native-event row must spawn nothing"

    shared = _fire([old, "claude", "PreToolUse", base])
    assert "deny" in shared.stdout, (
        "positive control: the base root still runs its gatekeeper"
    )
    assert _ran(marks) == {"all"}, "the partition's hook never runs from the base root"
    marks["all"].unlink()

    only = _fire([old, "claude", "PreToolUse", partition])
    assert only.returncode == 0, only.stderr
    assert _ran(marks) == {"status"}


def test_the_0_17_0_launcher_exits_clean_and_silent_for_the_new_client_operands(
    mixed,
) -> None:
    world, marks = mixed
    old = str(world.scratch / "old-hooks" / "grim-hook")
    base, _ = _roots_of(world)

    control = _fire([old, "codex", "PreToolUse", base])
    assert "deny" in control.stdout and "all" in _ran(marks), (
        "positive control: the launcher runs a client it knows"
    )
    for mark in marks.values():
        mark.unlink(missing_ok=True)

    for client in ("droid", "cursor", "junie", "antigravity", "gemini", "kiro"):
        result = _fire([old, client, "PreToolUse", base])
        assert (result.returncode, result.stdout, result.stderr) == (0, "", ""), (
            client,
            result,
        )
    assert _ran(marks) == set(), (
        "a client the 0.17.0 launcher does not know runs no hook at all"
    )


def test_0_17_0_status_and_install_leave_the_new_writer_elements_in_place_but_for_the_documented_residue(
    mixed,
) -> None:
    world, _ = mixed
    new_client_files = {
        "droid": world.home / ".factory" / "settings.json",
        "cursor": world.home / ".cursor" / "hooks.json",
        "junie": world.home / ".junie" / "config.json",
        "gemini": world.home / ".gemini" / "settings.json",
        "antigravity": world.home / ".gemini" / "config" / "hooks.json",
        "kiro": world.home / ".kiro" / "hooks" / "grimoire.json",
    }

    def snapshot() -> dict[str, bytes]:
        return {
            **world.snapshot(),
            **{k: v.read_bytes() for k, v in new_client_files.items() if v.is_file()},
        }

    full = snapshot()
    assert set(new_client_files) <= set(full), (
        "precondition: the grim under test armed all six new clients"
    )

    for scope in (["--global"], []):
        assert world.old.run(*scope, "status", check=False).returncode == 0
    world.old.run("install", "--global", "--trust-workspace")
    world.old.run("install", "--trust-workspace")

    mid = snapshot()
    changed = {name for name in full if mid[name] != full[name]}
    assert changed == {"dispatch.json", "claude-global", "claude-project"}, changed

    # A 0.17.0 install does not reap the field-bearing element or its root; it also folds the
    # hook into the base root, where it has no override.
    global_elements = world.marked_json(mid["claude-global"])
    assert [e["statusMessage"] for e in global_elements if "statusMessage" in e] == [
        "checking"
    ]
    roots = json.loads(mid["dispatch.json"])["roots"]
    assert [[h["artifact"] for h in r["hooks"]] for r in roots.values()].count(
        ["status"]
    ) == 1
    # It converges the base root its own way: no native-event row survives, so the prompt hook runs
    # at the canonical event, and the project's native handler element is reaped.
    assert not [
        h
        for r in roots.values()
        for h in r["hooks"]
        if h["event"] == "UserPromptSubmit"
    ]
    assert "Stop" not in json.loads(mid["claude-project"])["hooks"]

    world.new.run("install", "--global", "--trust-workspace")
    world.new.run("install", "--trust-workspace")
    end = snapshot()
    assert {n for n in full if end[n] != full[n]} <= {"claude-global"}, (
        "the grim under test restores every other file"
    )
    assert sorted(world.marked_json(end["claude-global"]), key=json.dumps) == sorted(
        world.marked_json(full["claude-global"]), key=json.dumps
    )


def test_0_17_0_refuses_a_schema_two_manifest_with_its_schema_error(mixed) -> None:
    world, _ = mixed
    ask = world.scratch / "ask"
    ask.mkdir()
    (ask / "hook.toml").write_text(HANDLER_TOML, encoding="utf-8", newline="\n")

    built = world.old.run("build", "--kind", "hook", str(ask), check=False)
    assert built.returncode == 65, built
    assert "schema version 2 is not supported" in built.stderr, built.stderr

    installed = world.old.run("install", "--trust-workspace", check=False)
    assert "schema version 2 is not supported" in installed.stderr, installed.stderr
    assert _states(world.old) == {"ask": "not-armed", "gate": "installed"}


@pytest.mark.parametrize("matcher", ["a||b", "|a", "a|"])
def test_an_empty_matcher_branch_builds_on_0_17_0_and_is_refused_by_the_new_build(
    world: World, matcher: str
) -> None:
    pkg = world.scratch / "branchy"
    pkg.mkdir()
    (pkg / "hook.toml").write_text(
        'schema = 1\nname = "branchy"\ndescription = "d"\n\n[[hooks]]\n'
        'id = "x"\nevent = "PreToolUse"\ntier = "gatekeeper"\n'
        f'matcher = "{matcher}"\ncommand = "sh x.sh"\ntimeout = 5\n',
        encoding="utf-8",
        newline="\n",
    )
    (pkg / "x.sh").write_text("echo '{}'\n", encoding="utf-8", newline="\n")

    world.old.run("build", "--kind", "hook", str(pkg))
    refused = world.new.run("build", "--kind", "hook", str(pkg), check=False)
    assert refused.returncode == 65, refused
    assert "empty '|' branch" in refused.stderr, refused.stderr
