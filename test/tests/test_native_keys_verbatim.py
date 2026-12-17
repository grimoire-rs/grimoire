# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""Top-level agent keys written verbatim for Claude and Qoder.

An agent's unmodelled top-level frontmatter keys are copied as authored into
the Claude and Qoder agent files. A key that makes the client run commands
(``hooks``, ``mcpServers``) or that grim does not classify is gated like a
native field: the client is skipped until the flag is on and the workspace has
consented. A known harmless key (``color``) installs ungated. Every skipped
scenario sits beside a run where the same agent installs, so a missing file is
the gate's doing.
"""

from __future__ import annotations

import json
from pathlib import Path

import pytest
from src.consent_driver import PROMPT, on_a_terminal
from src.helpers import make_artifact, write_config

NAME = "vg-agent"
FLAG = "options.experimental.native_keys"
GATED_CLIENTS = ("claude", "qoder")
CLIENTS = ("--client", "claude", "--client", "qoder", "--client", "opencode")
OPENCODE_FILE = Path(".opencode/agents") / f"{NAME}.md"

HOOKS = "hooks:\n  PreToolUse: []\n"
MCP = "mcpServers:\n  demo:\n    command: echo\n"
UNKNOWN = "frobnicate: x\n"
HARMLESS = "color: blue\n"


def _file(client: str) -> Path:
    return Path(f".{client}/agents") / f"{NAME}.md"


def _agent_text(top_level: str) -> str:
    return f"---\nname: {NAME}\ndescription: An agent.\n{top_level}---\nYou help.\n"


def _agent(project_dir: Path, top_level: str) -> Path:
    path = project_dir / "src-agents" / f"{NAME}.md"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(_agent_text(top_level), encoding="utf-8", newline="\n")
    return path


def _runner(grim_at, project_dir: Path, *, flag: bool = True):
    write_config(project_dir)
    runner = grim_at(project_dir)
    runner.env["GRIM_OFFLINE"] = "1"
    for client in (*GATED_CLIENTS, "opencode"):
        (project_dir / f".{client}").mkdir(exist_ok=True)
    if flag:
        runner.run("config", "set", FLAG, "true")
    return runner


def _install(runner, project_dir: Path, top_level: str, *flags: str):
    src = _agent(project_dir, top_level)
    return runner.run(
        "install", str(src), "--kind", "agent", *CLIENTS, *flags, format="json"
    )


def _row(result) -> dict:
    [row] = json.loads(result.stdout)["items"]
    return row


@pytest.mark.parametrize("top_level", [HOOKS, MCP, UNKNOWN])
def test_a_gated_top_level_key_skips_claude_and_qoder_only(
    grim_at, project_dir: Path, top_level: str
) -> None:
    runner = _runner(grim_at, project_dir)
    result = _install(runner, project_dir, top_level)
    row = _row(result)

    for client in GATED_CLIENTS:
        assert not (project_dir / _file(client)).exists()
    assert (project_dir / OPENCODE_FILE).is_file(), "the other clients install"
    assert row["status"] != "skipped"
    skipped = {s["client"]: s for s in row["clients_skipped"]}
    assert set(skipped) == set(GATED_CLIENTS)
    key = top_level.split(":")[0]
    for entry in skipped.values():
        assert entry["reason"] == "workspace-not-consented"
        assert entry["fields"] == [f"{entry['client']}.{key}"]
    assert "consent allow" in result.stderr or "--trust-workspace" in result.stderr


def test_an_unknown_key_is_reported_as_unclassified(grim_at, project_dir: Path) -> None:
    runner = _runner(grim_at, project_dir)
    result = _install(runner, project_dir, UNKNOWN)
    assert "top-level key 'frobnicate' (unknown)" in result.stderr


def test_a_command_running_key_is_reported_as_running_commands(
    grim_at, project_dir: Path
) -> None:
    runner = _runner(grim_at, project_dir)
    result = _install(runner, project_dir, HOOKS)
    assert "top-level key 'hooks' (command-running)" in result.stderr
    assert (
        "needs [options.experimental] native_keys and workspace consent"
        in result.stderr
    )


def test_a_harmless_key_installs_ungated(grim_at, project_dir: Path) -> None:
    runner = _runner(grim_at, project_dir, flag=False)
    row = _row(_install(runner, project_dir, HARMLESS))
    for client in GATED_CLIENTS:
        assert "color: blue" in (project_dir / _file(client)).read_text(
            encoding="utf-8"
        )
    assert row["clients_skipped"] == []

    # Positive control: the same flag state with a gated key skips.
    other = grim_at(project_dir)
    other.env["GRIM_OFFLINE"] = "1"
    row = _row(_install(other, project_dir, HOOKS, "--force"))
    assert {s["client"] for s in row["clients_skipped"]} == set(GATED_CLIENTS)


def test_the_flag_off_names_the_flag(grim_at, project_dir: Path) -> None:
    runner = _runner(grim_at, project_dir, flag=False)
    result = _install(runner, project_dir, HOOKS)
    skipped = _row(result)["clients_skipped"]

    assert {s["reason"] for s in skipped} == {"feature-flag-off"}
    assert "options.experimental.native_keys" in result.stderr
    for client in GATED_CLIENTS:
        assert not (project_dir / _file(client)).exists()


@pytest.mark.parametrize("top_level", [HOOKS, MCP, UNKNOWN])
def test_trust_workspace_installs_both_clients_verbatim(
    grim_at, project_dir: Path, top_level: str
) -> None:
    runner = _runner(grim_at, project_dir)
    row = _row(_install(runner, project_dir, top_level, "--trust-workspace"))

    key = top_level.split(":")[0]
    for client in GATED_CLIENTS:
        text = (project_dir / _file(client)).read_text(encoding="utf-8")
        assert f"{key}:" in text
    assert row["clients_skipped"] == []


def test_no_trust_workspace_skips_what_the_flag_pair_would_allow(
    grim_at, project_dir: Path
) -> None:
    runner = _runner(grim_at, project_dir)
    result = _install(runner, project_dir, HOOKS, "--no-trust-workspace")
    for client in GATED_CLIENTS:
        assert not (project_dir / _file(client)).exists()
    assert "--no-trust-workspace" in result.stderr


def test_build_lists_each_gated_key_and_not_a_harmless_one(
    grim_at, project_dir: Path
) -> None:
    path = _agent(project_dir, HOOKS + UNKNOWN + HARMLESS)
    result = grim_at(project_dir).run("build", str(path), "--kind", "agent")

    for client in GATED_CLIENTS:
        assert (
            f"native field {client} 'hooks' (command-running) in agent" in result.stderr
        )
        assert f"native field {client} 'frobnicate' (unknown) in agent" in result.stderr
    assert "'color'" not in result.stderr
    assert "native_keys and workspace consent" in result.stderr


# Registry source: the record is the consent.
FIELDS = {"claude": ["claude.hooks"], "qoder": ["qoder.hooks"]}


def _declared(grim_at, project_dir: Path, unique_repo: str):
    package = make_artifact(
        f"{unique_repo}/{NAME}", "agent", {f"{NAME}.md": _agent_text(HOOKS)}, "1"
    )
    write_config(project_dir, agents={NAME: package.fq})
    for client in (*GATED_CLIENTS, "opencode"):
        (project_dir / f".{client}").mkdir(exist_ok=True)
    runner = grim_at(project_dir)
    runner.run("config", "set", FLAG, "true")
    runner.run("lock")
    return runner


def test_consent_allow_then_install_writes_claude_and_qoder(
    grim_at, project_dir: Path, unique_repo: str
) -> None:
    runner = _declared(grim_at, project_dir, unique_repo)

    first = runner.run("install", *CLIENTS, format="json")
    for client in GATED_CLIENTS:
        assert not (project_dir / _file(client)).exists()
    assert (project_dir / OPENCODE_FILE).is_file()
    assert {s["client"]: s["fields"] for s in _row(first)["clients_skipped"]} == FIELDS

    runner.run("consent", "allow")
    runner.run("install", *CLIENTS)
    for client in GATED_CLIENTS:
        assert "hooks:" in (project_dir / _file(client)).read_text(encoding="utf-8")

    runner.run("consent", "revoke")
    runner.run("install", *CLIENTS)
    for client in GATED_CLIENTS:
        assert not (project_dir / _file(client)).exists()
    assert (project_dir / OPENCODE_FILE).is_file()


def test_one_prompt_covers_the_verbatim_key(
    grim_at, project_dir: Path, unique_repo: str
) -> None:
    runner = _declared(grim_at, project_dir, unique_repo)

    code, transcript = on_a_terminal(runner, "install", *CLIENTS, answer="y")
    assert code == 0, transcript
    assert transcript.count(PROMPT) == 1
    assert "hooks" in transcript
    for client in GATED_CLIENTS:
        assert (project_dir / _file(client)).is_file()


def test_an_unaffected_client_selection_asks_nothing(
    grim_at, project_dir: Path, grim_home: Path, unique_repo: str
) -> None:
    runner = _declared(grim_at, project_dir, unique_repo)
    records = grim_home / "consent"

    code, transcript = on_a_terminal(
        runner, "install", "--client", "opencode", answer="y"
    )
    assert code == 0, transcript
    assert transcript.count(PROMPT) == 0, transcript
    assert not list(records.glob("*.json")) if records.exists() else True

    code, transcript = on_a_terminal(
        runner, "install", "--client", "claude", answer="y"
    )
    assert code == 0, transcript
    assert transcript.count(PROMPT) == 1, transcript
    assert (project_dir / _file("claude")).is_file()
