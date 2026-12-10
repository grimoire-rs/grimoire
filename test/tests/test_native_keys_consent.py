# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""Workspace consent for native vendor keys: what installs, what is skipped.

A skill, rule or agent whose ``native.<client>.<field>`` keys are gated is
installed for every client its fields do not concern and skipped for the one
they do, until the workspace consents. The scenarios here install a path source,
which a record cannot name, so ``--trust-workspace`` is the consent for a run.
The registry-source scenarios at the end need the install gate that reads the
``native-keys`` token on a manifest, which lands with the build wave.

Every "skipped" assertion sits beside a run where the same package installs, so
a missing file is the gate's doing and not a stale fixture.
"""

from __future__ import annotations

import json
import shutil
from pathlib import Path

import pytest
from src.consent_driver import PROMPT, on_a_terminal
from src.helpers import make_artifact, write_config
from src.registry import REGISTRY_HOST

NAME = "nk-agent"
FLAG = "options.experimental.native_keys"
CLAUDE_FILE = Path(".claude/agents") / f"{NAME}.md"
OPENCODE_FILE = Path(".opencode/agents") / f"{NAME}.md"
CLIENTS = ("--client", "claude", "--client", "opencode")


def _metadata(entries: dict[str, str]) -> str:
    lines = ["metadata:"] + [f"  {key}: {json.dumps(v)}" for key, v in entries.items()]
    return "\n".join(lines) + "\n"


def _agent_text(entries: dict[str, str]) -> str:
    return (
        f"---\nname: {NAME}\ndescription: An agent.\n{_metadata(entries)}---\n"
        "You help.\n"
    )


def _agent(project_dir: Path, entries: dict[str, str]) -> Path:
    path = project_dir / "src-agents" / f"{NAME}.md"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(_agent_text(entries), encoding="utf-8", newline="\n")
    return path


def _runner(grim_at, project_dir: Path, *, flag: bool, clients=("claude", "opencode")):
    write_config(project_dir)
    runner = grim_at(project_dir)
    runner.env["GRIM_OFFLINE"] = "1"
    for client in clients:
        (project_dir / f".{client}").mkdir(exist_ok=True)
    if flag:
        runner.run("config", "set", FLAG, "true")
    return runner


def _install(runner, project_dir: Path, entries: dict[str, str], *flags: str):
    src = _agent(project_dir, entries)
    return runner.run(
        "install", str(src), "--kind", "agent", *CLIENTS, *flags, format="json"
    )


def _row(result) -> dict:
    [row] = json.loads(result.stdout)["items"]
    return row


HOOKS = {"native.claude.hooks": "PreToolUse: []\n"}
HARMLESS = {"native.claude.color": "blue"}
UNKNOWN = {"native.claude.frobnicate": "1"}


def test_a_harmless_field_installs_with_the_flag_off(
    grim_at, project_dir: Path
) -> None:
    runner = _runner(grim_at, project_dir, flag=False)
    row = _row(_install(runner, project_dir, HARMLESS))
    assert (project_dir / CLAUDE_FILE).is_file()
    assert (project_dir / OPENCODE_FILE).is_file()
    assert row["clients_skipped"] == []

    # Positive control: a gated field with the same flag state skips, so the
    # install above was not simply ungated.
    other = grim_at(project_dir)
    other.env["GRIM_OFFLINE"] = "1"
    [skipped] = _row(_install(other, project_dir, HOOKS, "--force"))["clients_skipped"]
    assert skipped["client"] == "claude"


def test_a_command_running_field_is_skipped_for_its_client_only(
    grim_at, project_dir: Path
) -> None:
    runner = _runner(grim_at, project_dir, flag=True)
    result = _install(runner, project_dir, HOOKS)
    row = _row(result)

    assert not (project_dir / CLAUDE_FILE).exists()
    assert (project_dir / OPENCODE_FILE).is_file(), "the other client installs"
    assert row["status"] != "skipped", "one client installed, so the row is not skipped"
    assert row["clients_skipped"] == [
        {
            "client": "claude",
            "reason": "workspace-not-consented",
            "fields": ["claude.hooks"],
        }
    ]
    assert "run commands" in result.stderr
    assert "consent allow" in result.stderr or "--trust-workspace" in result.stderr


def test_the_same_field_names_the_flag_when_the_feature_is_off(
    grim_at, project_dir: Path
) -> None:
    runner = _runner(grim_at, project_dir, flag=False)
    result = _install(runner, project_dir, HOOKS)
    [skipped] = _row(result)["clients_skipped"]

    assert skipped["reason"] == "feature-flag-off"
    assert "options.experimental.native_keys" in result.stderr
    assert (project_dir / OPENCODE_FILE).is_file()
    assert not (project_dir / CLAUDE_FILE).exists()


def test_an_unclassified_field_is_skipped_with_its_own_wording(
    grim_at, project_dir: Path
) -> None:
    runner = _runner(grim_at, project_dir, flag=True)
    result = _install(runner, project_dir, UNKNOWN)

    assert not (project_dir / CLAUDE_FILE).exists()
    assert "not classified" in result.stderr
    assert "run commands" not in result.stderr
    assert (project_dir / OPENCODE_FILE).is_file()


def test_trust_workspace_installs_the_gated_client(grim_at, project_dir: Path) -> None:
    runner = _runner(grim_at, project_dir, flag=True)
    row = _row(_install(runner, project_dir, HOOKS, "--trust-workspace"))
    assert (project_dir / CLAUDE_FILE).is_file()
    assert (project_dir / OPENCODE_FILE).is_file()
    assert row["clients_skipped"] == []


def test_no_trust_workspace_skips_what_the_flag_pair_would_allow(
    grim_at, project_dir: Path
) -> None:
    runner = _runner(grim_at, project_dir, flag=True)
    result = _install(runner, project_dir, HOOKS, "--no-trust-workspace")
    assert not (project_dir / CLAUDE_FILE).exists()
    assert "--no-trust-workspace" in result.stderr
    assert _row(result)["clients_skipped"][0]["client"] == "claude"


def test_withdrawn_consent_removes_the_unmodified_output(
    grim_at, project_dir: Path
) -> None:
    runner = _runner(grim_at, project_dir, flag=True)
    _install(runner, project_dir, HOOKS, "--trust-workspace")
    written = project_dir / CLAUDE_FILE
    assert written.is_file()

    result = _install(runner, project_dir, HOOKS, "--no-trust-workspace")
    assert not written.exists(), "an unmodified output goes when consent ends"
    assert (project_dir / OPENCODE_FILE).is_file()
    assert _row(result)["clients_skipped"][0]["client"] == "claude"

    # Idempotent: the next run has nothing left to remove and says nothing new.
    again = _install(runner, project_dir, HOOKS, "--no-trust-workspace")
    assert not written.exists()
    assert _row(again)["status"] != "updated"


def test_withdrawn_consent_keeps_a_locally_modified_output(
    grim_at, project_dir: Path
) -> None:
    runner = _runner(grim_at, project_dir, flag=True)
    _install(runner, project_dir, HOOKS, "--trust-workspace")
    written = project_dir / CLAUDE_FILE
    written.write_text(
        written.read_text(encoding="utf-8") + "\nmine\n",
        encoding="utf-8",
        newline="\n",
    )

    result = _install(runner, project_dir, HOOKS, "--no-trust-workspace")
    assert written.is_file(), "a hand edit is never deleted"
    assert "mine" in written.read_text(encoding="utf-8")
    assert "changed locally" in result.stderr


def test_turning_the_flag_off_withdraws_the_gated_output(
    grim_at, project_dir: Path
) -> None:
    runner = _runner(grim_at, project_dir, flag=True)
    _install(runner, project_dir, HOOKS, "--trust-workspace")
    written = project_dir / CLAUDE_FILE
    assert written.is_file()

    runner.run("config", "set", FLAG, "false")
    result = _install(runner, project_dir, HOOKS, "--trust-workspace")
    assert not written.exists()
    assert _row(result)["clients_skipped"][0]["reason"] == "feature-flag-off"


def test_status_reads_gated_when_every_client_is_gated(
    grim_at, project_dir: Path
) -> None:
    runner = _runner(grim_at, project_dir, flag=True, clients=("claude",))
    src = _agent(project_dir, HOOKS)
    runner.run("install", str(src), "--kind", "agent", "--client", "claude")

    [row] = [e for e in runner.json("status")["items"] if e["name"] == NAME]
    assert row["state"] == "gated"
    assert [a["client"] for a in row["arming"]] == ["claude"]
    assert row["arming"][0]["cause"] == "workspace-not-consented"


def test_status_does_not_list_a_gated_client_as_pending(
    grim_at, project_dir: Path
) -> None:
    runner = _runner(grim_at, project_dir, flag=True)
    src = _agent(project_dir, HOOKS)
    runner.run("install", str(src), "--kind", "agent", "--client", "claude")

    [row] = [e for e in runner.json("status")["items"] if e["name"] == NAME]
    assert [a["client"] for a in row["arming"]] == ["claude"]
    # Positive control: opencode was never installed and is pending; claude is
    # skipped by the gate, so an install would not write it either.
    assert [p["client"] for p in row["outputs_pending"]] == ["opencode"]


# Registry sources: the install gate reads the ``native-keys`` token from the
# manifest, so these scenarios pass once the build wave lands.

TOKEN = {"com.grimoire.requires-features": "native-keys"}


def _published(unique_repo: str, entries: dict[str, str], tag: str = "1"):
    return make_artifact(
        f"{unique_repo}/{NAME}",
        "agent",
        {f"{NAME}.md": _agent_text(entries)},
        tag,
        annotations=TOKEN,
    )


def _declared(grim_at, project_dir: Path, package, *, flag: bool = True):
    write_config(project_dir, agents={NAME: package.fq})
    for client in ("claude", "opencode"):
        (project_dir / f".{client}").mkdir(exist_ok=True)
    runner = grim_at(project_dir)
    if flag:
        runner.run("config", "set", FLAG, "true")
    runner.run("lock")
    return runner


def test_consent_allow_then_install_writes_both_clients(
    grim_at, project_dir: Path, unique_repo: str
) -> None:
    package = _published(unique_repo, HOOKS)
    runner = _declared(grim_at, project_dir, package)

    first = runner.run("install", *CLIENTS, format="json")
    assert not (project_dir / CLAUDE_FILE).exists()
    assert (project_dir / OPENCODE_FILE).is_file()
    assert _row(first)["clients_skipped"][0]["client"] == "claude"

    runner.run("consent", "allow")
    runner.run("install", *CLIENTS)
    assert (project_dir / CLAUDE_FILE).is_file()
    assert (project_dir / OPENCODE_FILE).is_file()

    # Revoking withdraws the output the consent made possible.
    runner.run("consent", "revoke")
    runner.run("install", *CLIENTS)
    assert not (project_dir / CLAUDE_FILE).exists()
    assert (project_dir / OPENCODE_FILE).is_file()


def test_one_prompt_covers_the_native_package(
    grim_at, project_dir: Path, unique_repo: str
) -> None:
    package = _published(unique_repo, HOOKS)
    runner = _declared(grim_at, project_dir, package)

    code, transcript = on_a_terminal(runner, "install", *CLIENTS, answer="y")
    assert code == 0, transcript
    assert transcript.count(PROMPT) == 1
    assert NAME in transcript
    assert "claude.hooks" in transcript or "hooks" in transcript
    assert (project_dir / CLAUDE_FILE).is_file()

    # A second run is covered by the record and does not ask.
    runner.run("install", *CLIENTS)
    code, transcript = on_a_terminal(runner, "install", *CLIENTS)
    assert code == 0 and PROMPT not in transcript, transcript


def test_a_new_gated_field_asks_again_and_an_unchanged_set_does_not(
    grim_at, project_dir: Path, unique_repo: str
) -> None:
    v1 = _published(unique_repo, HOOKS, "1")
    runner = _declared(grim_at, project_dir, v1)
    code, transcript = on_a_terminal(runner, "install", *CLIENTS, answer="y")
    assert code == 0, transcript

    same = _published(unique_repo, {**HOOKS, **HARMLESS}, "2")
    write_config(project_dir, agents={NAME: same.fq})
    runner.run("config", "set", FLAG, "true")
    runner.run("update")
    code, transcript = on_a_terminal(runner, "install", *CLIENTS)
    assert PROMPT not in transcript, "the gated set did not change"

    wider = _published(unique_repo, {**HOOKS, "native.claude.mcpServers": "{}"}, "3")
    write_config(project_dir, agents={NAME: wider.fq})
    runner.run("config", "set", FLAG, "true")
    runner.run("update", check=False)
    code, transcript = on_a_terminal(runner, "install", *CLIENTS, answer="y")
    assert PROMPT in transcript, f"a new gated field is a new question:\n{transcript}"
    assert REGISTRY_HOST in (project_dir / "grimoire.toml").read_text(encoding="utf-8")


@pytest.mark.parametrize(
    ("cause", "relative"),
    [("grim-home-in-workspace", False), ("grim-home-relative", True)],
)
def test_a_refused_grim_home_withholds_native_consent(
    grim_at, project_dir: Path, unique_repo: str, cause: str, relative: bool
) -> None:
    """A record under a home the repository could supply consents to nothing."""
    package = _published(unique_repo, HOOKS)
    runner = _declared(grim_at, project_dir, package)
    runner.run("install", *CLIENTS)
    runner.run("consent", "allow")
    runner.run("install", *CLIENTS)
    assert (project_dir / CLAUDE_FILE).is_file(), "the real home's record consents"
    (project_dir / CLAUDE_FILE).unlink()
    assert not (project_dir / CLAUDE_FILE).exists()

    home = runner.env["GRIM_HOME"]
    nested = project_dir / ".grim-home"
    shutil.copytree(Path(home) / "consent", nested / "consent")
    runner.env["GRIM_HOME"] = ".grim-home" if relative else str(nested)

    for flags in ((), ("--trust-workspace",)):
        result = runner.run("install", *CLIENTS, *flags, format="json")
        assert not (project_dir / CLAUDE_FILE).exists(), flags
        [skipped] = _row(result)["clients_skipped"]
        assert skipped["client"] == "claude"
        assert skipped["reason"] == cause, result.stderr
    assert (project_dir / OPENCODE_FILE).is_file(), "the other client installs"

    # Positive control: the same workspace under the real home installs it.
    runner.env["GRIM_HOME"] = home
    runner.run("install", *CLIENTS)
    assert (project_dir / CLAUDE_FILE).is_file()


def test_consent_allow_on_an_unfetched_package_says_so_and_creates_no_store(
    grim_at, project_dir: Path, unique_repo: str
) -> None:
    package = _published(unique_repo, HOOKS)
    runner = _declared(grim_at, project_dir, package)
    blobs = Path(runner.env["GRIM_HOME"]) / "blobs"
    shutil.rmtree(blobs)

    result = runner.run("consent", "allow")

    assert "not in the local store" in result.stderr, result.stderr
    assert f"agent '{NAME}'" in result.stderr
    assert "install" in result.stderr
    assert not blobs.exists(), "an allow on a home that never fetched creates no store"

    # Positive control: fetched, the package is recorded and nothing is reported.
    runner.run("install", *CLIENTS)
    again = runner.run("consent", "allow")
    assert "not in the local store" not in again.stderr, again.stderr


def test_add_reports_the_client_it_skipped(
    grim_at, project_dir: Path, unique_repo: str
) -> None:
    package = _published(unique_repo, HOOKS)
    write_config(project_dir)
    for client in ("claude", "opencode"):
        (project_dir / f".{client}").mkdir(exist_ok=True)
    runner = grim_at(project_dir)
    runner.run("config", "set", FLAG, "true")

    result = runner.run("add", "--no-trust-workspace", package.fq, format="json")

    assert not (project_dir / CLAUDE_FILE).exists()
    assert (project_dir / OPENCODE_FILE).is_file(), "the other client installs"
    assert json.loads(result.stdout)["clients_skipped"] == [
        {
            "client": "claude",
            "reason": "workspace-not-consented",
            "fields": ["claude.hooks"],
        }
    ]


# Skills and rules take the same gate as agents: the claude copy is skipped
# until the workspace consents, and it then carries the field verbatim.

SKILL = "nk-skill"
RULE = "nk-rule"
CLAUDE_SKILL_FILE = Path(".claude/skills") / SKILL / "SKILL.md"
CLAUDE_RULE_FILE = Path(".claude/rules") / f"{RULE}.md"
SKILL_HOOKS = {"native.claude.hooks": "PreToolUse: []\n"}
RULE_UNKNOWN = {"native.claude.some_field": "1"}


def _skill_text(entries: dict[str, str]) -> str:
    return (
        f"---\nname: {SKILL}\ndescription: A skill.\n{_metadata(entries)}---\n"
        f"# {SKILL}\n"
    )


def _rule_text(entries: dict[str, str]) -> str:
    return f"---\npaths: ['**/*.md']\n{_metadata(entries)}---\n# {RULE}\nBody.\n"


def _claude_only(grim_at, project_dir: Path):
    return _runner(grim_at, project_dir, flag=True, clients=("claude",))


def _install_path(runner, source: Path, kind: str, *flags: str):
    return runner.run(
        "install",
        str(source),
        "--kind",
        kind,
        "--client",
        "claude",
        *flags,
        format="json",
    )


def test_a_skill_with_a_command_running_field_is_skipped_until_consent(
    grim_at, project_dir: Path
) -> None:
    runner = _claude_only(grim_at, project_dir)
    source = project_dir / "src-skills" / SKILL / "SKILL.md"
    source.parent.mkdir(parents=True)
    source.write_text(_skill_text(SKILL_HOOKS), encoding="utf-8", newline="\n")

    result = _install_path(runner, source.parent, "skill")
    assert not (project_dir / CLAUDE_SKILL_FILE).exists()
    assert _row(result)["clients_skipped"] == [
        {
            "client": "claude",
            "reason": "workspace-not-consented",
            "fields": ["claude.hooks"],
        }
    ]

    row = _row(_install_path(runner, source.parent, "skill", "--trust-workspace"))
    assert "hooks" in (project_dir / CLAUDE_SKILL_FILE).read_text(encoding="utf-8")
    assert row["clients_skipped"] == []


def test_a_rule_with_an_unclassified_field_is_skipped_until_consent(
    grim_at, project_dir: Path
) -> None:
    runner = _claude_only(grim_at, project_dir)
    source = project_dir / "src-rules" / f"{RULE}.md"
    source.parent.mkdir(parents=True)
    source.write_text(_rule_text(RULE_UNKNOWN), encoding="utf-8", newline="\n")

    result = _install_path(runner, source, "rule")
    assert not (project_dir / CLAUDE_RULE_FILE).exists()
    assert "not classified" in result.stderr
    assert _row(result)["clients_skipped"] == [
        {
            "client": "claude",
            "reason": "workspace-not-consented",
            "fields": ["claude.some_field"],
        }
    ]

    row = _row(_install_path(runner, source, "rule", "--trust-workspace"))
    assert "some_field" in (project_dir / CLAUDE_RULE_FILE).read_text(encoding="utf-8")
    assert row["clients_skipped"] == []


@pytest.mark.parametrize(
    ("kind", "output", "text", "field"),
    [
        ("skill", CLAUDE_SKILL_FILE, _skill_text(SKILL_HOOKS), "claude.hooks"),
        ("rule", CLAUDE_RULE_FILE, _rule_text(RULE_UNKNOWN), "claude.some_field"),
    ],
)
def test_consent_allow_installs_a_skill_or_rule_package(
    grim_at,
    project_dir: Path,
    unique_repo: str,
    kind: str,
    output: Path,
    text: str,
    field: str,
) -> None:
    name = SKILL if kind == "skill" else RULE
    files = {f"{name}/SKILL.md": text} if kind == "skill" else {f"{name}.md": text}
    package = make_artifact(
        f"{unique_repo}/{name}", kind, files, "1", annotations=TOKEN
    )
    write_config(project_dir, **{f"{kind}s": {name: package.fq}})
    (project_dir / ".claude").mkdir(exist_ok=True)
    runner = grim_at(project_dir)
    runner.run("config", "set", FLAG, "true")
    runner.run("lock")

    first = runner.run("install", "--client", "claude", format="json")
    assert not (project_dir / output).exists()
    [skipped] = _row(first)["clients_skipped"]
    assert skipped["client"] == "claude"
    assert skipped["fields"] == [field]

    runner.run("consent", "allow")
    again = runner.run("install", "--client", "claude", format="json")
    assert (project_dir / output).is_file()
    assert _row(again)["clients_skipped"] == []
