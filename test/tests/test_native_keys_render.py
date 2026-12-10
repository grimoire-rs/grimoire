# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""Native vendor keys reach the files each client writes.

An artifact carries a harness field grim does not type as a metadata key
``native.<client>.<path>``. The key is live for a path source whose metadata
holds one, and for a registry source only when its manifest lists the
``native-keys`` feature. These tests read the installed bytes.

The path-source rows run on grim alone. The registry rows need the install
gate that accepts the ``native-keys`` token, so they fail until it lands.
"""

from __future__ import annotations

import json
import re
import uuid
from pathlib import Path

import pytest
from src.helpers import make_artifact, write_config
from src.registry import REGISTRY_HOST
from test_mcp_fetch import _call_render, _payload

FEATURES_KEY = "com.grimoire.requires-features"
NATIVE_KEYS = "native-keys"


def _write(path: Path, body: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(body, encoding="utf-8", newline="\n")


def _config(project_dir: Path, clients: list[str] | None = None) -> None:
    """A project config that turns the native-keys option on."""
    lines = ["[options]"]
    if clients:
        quoted = ", ".join(f'"{c}"' for c in clients)
        lines.append(f"clients = [{quoted}]")
    lines += ["", "[options.experimental]", "native_keys = true", "", "[skills]", ""]
    _write(project_dir / "grimoire.toml", "\n".join(lines))


def _agent_source(project_dir: Path, name: str, metadata: str) -> Path:
    path = project_dir / "authored" / f"{name}.md"
    _write(
        path,
        f"---\nname: {name}\ndescription: An agent.\nmetadata:\n{metadata}---\n# {name}\nBody.\n",
    )
    return path


def _rule_source(project_dir: Path, name: str, metadata: str) -> Path:
    path = project_dir / "authored" / f"{name}.md"
    _write(path, f"---\nmetadata:\n{metadata}---\n# {name}\nBody.\n")
    return path


def _skill_source(project_dir: Path, name: str, metadata: str) -> Path:
    path = project_dir / "authored" / name
    _write(
        path / "SKILL.md",
        f"---\nname: {name}\ndescription: A skill.\nmetadata:\n{metadata}---\n# {name}\n",
    )
    return path


def _installed(root: Path, name: str) -> Path:
    """The one file named ``name`` or ``name.<ext>`` that an install wrote under ``root``."""
    found = [
        p
        for p in root.rglob("*")
        if p.is_file()
        and (p.name == name or p.stem == name or p.name.startswith(f"{name}."))
        and not {"authored", ".grimoire"} & set(p.relative_to(root).parts)
    ]
    assert len(found) == 1, f"expected one installed file for {name}: {found}"
    return found[0]


def _text(path: Path) -> str:
    return path.read_text(encoding="utf-8")


# ---------------------------------------------------------------------------
# Agents reach the file, per client
# ---------------------------------------------------------------------------

AGENT_CASES = [
    ("claude", "color", "blue", "color: blue"),
    ("opencode", "hidden", "true", "hidden: true"),
    ("copilot", "target", "vscode", "target: vscode"),
    ("cursor", "readonly", "true", "readonly: true"),
    ("codex", "model_reasoning_effort", "high", 'model_reasoning_effort = "high"'),
]


@pytest.mark.parametrize(
    ("client", "field", "value", "expected"),
    AGENT_CASES,
    ids=[c[0] for c in AGENT_CASES],
)
def test_a_native_key_reaches_the_agent_file(
    grim_at, project_dir: Path, client: str, field: str, value: str, expected: str
) -> None:
    _config(project_dir)
    src = _agent_source(
        project_dir, "nat-agent", f"  native.{client}.{field}: {value}\n"
    )
    runner = grim_at(project_dir)

    runner.run(
        "install", str(src), "--kind", "agent", "--client", client, "--trust-workspace"
    )

    assert expected in _text(_installed(project_dir, "nat-agent")), client


def test_a_native_key_leaves_no_trace_in_the_metadata(
    grim_at, project_dir: Path
) -> None:
    _config(project_dir)
    src = _agent_source(project_dir, "nat-agent", "  native.claude.color: blue\n")
    grim_at(project_dir).run(
        "install",
        str(src),
        "--kind",
        "agent",
        "--client",
        "claude",
        "--trust-workspace",
    )

    assert "native." not in _text(_installed(project_dir, "nat-agent"))


# ---------------------------------------------------------------------------
# Skills: own directory versus the shared pool
# ---------------------------------------------------------------------------


def test_native_keys_reach_a_claude_skill_and_a_cursor_skill(
    grim_at, project_dir: Path
) -> None:
    _config(project_dir)
    src = _skill_source(
        project_dir,
        "nat-skill",
        "  native.claude.effort: high\n  native.cursor.color: blue\n",
    )
    runner = grim_at(project_dir)

    runner.run("install", str(src), "--client", "claude", "--trust-workspace")
    runner.run("install", str(src), "--client", "cursor", "--trust-workspace")

    claude = _text(project_dir / ".claude/skills/nat-skill/SKILL.md")
    cursor = _text(project_dir / ".cursor/skills/nat-skill/SKILL.md")
    assert "effort: high" in claude
    assert "color: blue" in cursor


def test_a_pool_client_drops_the_native_key_and_warns(
    grim_at, project_dir: Path
) -> None:
    _config(project_dir)
    src = _skill_source(project_dir, "nat-skill", "  native.codex.custom: marker\n")

    result = grim_at(project_dir).run(
        "install", str(src), "--client", "codex", "--trust-workspace"
    )

    pooled = _text(project_dir / ".agents/skills/nat-skill/SKILL.md")
    assert "custom" not in pooled
    assert "native field 'custom' dropped" in result.stderr
    assert "shared .agents/skills file" in result.stderr


def test_pool_members_write_identical_skill_bytes(
    grim_at, project_dir: Path, tmp_path: Path
) -> None:
    """A native key never splits the shared skill file between its writers."""
    _config(project_dir)
    plain = _skill_source(project_dir, "nat-skill", "  keywords: a\n")
    runner = grim_at(project_dir)
    runner.run("install", str(plain), "--client", "codex")
    baseline = (project_dir / ".agents/skills/nat-skill/SKILL.md").read_bytes()
    runner.run("uninstall", "skill", "nat-skill")

    keyed = _skill_source(
        project_dir,
        "nat-skill",
        "  keywords: a\n  native.codex.custom: marker\n  native.zed.custom: marker\n",
    )
    runner.run("install", str(keyed), "--client", "codex", "--trust-workspace")

    assert (project_dir / ".agents/skills/nat-skill/SKILL.md").read_bytes() == baseline


def test_antigravity_pools_at_project_scope_and_not_at_global_scope(
    grim_at, project_dir: Path, tmp_path: Path
) -> None:
    _config(project_dir)
    src = _skill_source(
        project_dir, "nat-skill", "  native.antigravity.description: overridden\n"
    )
    runner = grim_at(project_dir)

    project = runner.run(
        "install", str(src), "--client", "antigravity", "--trust-workspace"
    )
    pooled = _text(project_dir / ".agents/skills/nat-skill/SKILL.md")
    assert "overridden" not in pooled
    assert "native field 'description' dropped" in project.stderr

    home_src = _skill_source(
        tmp_path, "nat-skill", "  native.antigravity.description: overridden\n"
    )
    runner.run(
        "--global",
        "install",
        str(home_src),
        "--client",
        "antigravity",
        "--trust-workspace",
    )
    own = _text(runner.home / ".gemini/config/skills/nat-skill/SKILL.md")
    assert "description: overridden" in own


def test_an_auto_joiner_drops_the_key_with_the_hint(grim_at, project_dir: Path) -> None:
    """Cursor reads the pool, so beside a pool writer it lands there and loses the key."""
    _config(project_dir, clients=["codex", "cursor"])
    src = _skill_source(project_dir, "nat-skill", "  native.cursor.color: blue\n")

    result = grim_at(project_dir).run("install", str(src), "--trust-workspace")

    assert "color" not in _text(project_dir / ".agents/skills/nat-skill/SKILL.md")
    assert (
        "set options.vendors.cursor.shared_skills = false to apply it" in result.stderr
    )


# ---------------------------------------------------------------------------
# Rules
# ---------------------------------------------------------------------------

RULE_CASES = [
    ("claude", "claude/rules/nat-rule.md"),
    ("cursor", "cursor/rules/nat-rule.mdc"),
    ("kiro", "kiro/steering/nat-rule.md"),
    ("antigravity", "agents/rules/nat-rule.md"),
    ("copilot", "github/instructions/nat-rule.instructions.md"),
]


@pytest.mark.parametrize(("client", "rel"), RULE_CASES, ids=[c[0] for c in RULE_CASES])
def test_a_native_key_reaches_the_rule_file(
    grim_at, project_dir: Path, client: str, rel: str
) -> None:
    _config(project_dir)
    src = _rule_source(project_dir, "nat-rule", f"  native.{client}.custom: marker\n")

    grim_at(project_dir).run(
        "install", str(src), "--kind", "rule", "--client", client, "--trust-workspace"
    )

    assert "custom: marker" in _text(project_dir / f".{rel}")


def test_a_copilot_rule_keeps_a_non_string_value(grim_at, project_dir: Path) -> None:
    _config(project_dir)
    src = _rule_source(project_dir, "nat-rule", "  native.copilot.priority: 3\n")

    grim_at(project_dir).run(
        "install",
        str(src),
        "--kind",
        "rule",
        "--client",
        "copilot",
        "--trust-workspace",
    )

    text = _text(project_dir / ".github/instructions/nat-rule.instructions.md")
    assert re.search(r"^priority: 3$", text, re.MULTILINE), text


@pytest.mark.parametrize(
    ("client", "rel"),
    [
        ("opencode", ".opencode/rules/nat-rule.md"),
        ("junie", ".junie/rules/nat-rule.md"),
    ],
)
def test_a_client_with_no_rule_frontmatter_drops_the_key(
    grim_at, project_dir: Path, client: str, rel: str
) -> None:
    _config(project_dir)
    src = _rule_source(project_dir, "nat-rule", f"  native.{client}.custom: marker\n")

    result = grim_at(project_dir).run(
        "install", str(src), "--kind", "rule", "--client", client, "--trust-workspace"
    )

    assert "custom" not in _text(project_dir / rel)
    assert "writes no frontmatter for rules" in result.stderr


# ---------------------------------------------------------------------------
# Merge order and golden bytes
# ---------------------------------------------------------------------------

PERMISSION_METADATA = (
    '  native.opencode.permission.bash: |\n    "*.env": ask\n    rm: "no"\n'
)


def test_a_permission_map_quotes_the_glob_key_and_writes_no_plain(
    grim_at, project_dir: Path
) -> None:
    """A key that needs quoting is quoted; the string ``no`` is written plain."""
    _config(project_dir)
    src = _agent_source(project_dir, "nat-agent", PERMISSION_METADATA)

    grim_at(project_dir).run(
        "install",
        str(src),
        "--kind",
        "agent",
        "--client",
        "opencode",
        "--trust-workspace",
    )

    text = _text(_installed(project_dir, "nat-agent"))
    assert re.search(r"""['"]\*\.env['"]: ask""", text), text
    assert re.search(r"^ +rm: no$", text, re.MULTILINE), text


def test_a_native_value_wins_over_the_typed_one(grim_at, project_dir: Path) -> None:
    _config(project_dir)
    src = _agent_source(
        project_dir,
        "nat-agent",
        "  opencode.temperature: '0.2'\n  native.opencode.temperature: '0.9'\n",
    )

    grim_at(project_dir).run(
        "install",
        str(src),
        "--kind",
        "agent",
        "--client",
        "opencode",
        "--trust-workspace",
    )

    text = _text(_installed(project_dir, "nat-agent"))
    assert "temperature: 0.9" in text and "temperature: 0.2" not in text, text


def test_a_second_install_is_byte_identical(grim_at, project_dir: Path) -> None:
    _config(project_dir)
    src = _agent_source(project_dir, "nat-agent", PERMISSION_METADATA)
    runner = grim_at(project_dir)
    runner.run(
        "install",
        str(src),
        "--kind",
        "agent",
        "--client",
        "opencode",
        "--trust-workspace",
    )
    out = _installed(project_dir, "nat-agent")
    first = out.read_bytes()

    runner.run("update", "--client", "opencode", "--trust-workspace")

    assert out.read_bytes() == first


# ---------------------------------------------------------------------------
# A plain artifact is unchanged
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("client", ["claude", "opencode", "copilot", "codex"])
def test_a_plain_agent_installs_the_same_with_the_option_on_and_off(
    grim_at, project_dir: Path, client: str
) -> None:
    """The option alone, with no native key in the source, changes no byte."""
    src = _agent_source(project_dir, "nat-agent", "  keywords: a\n")
    runner = grim_at(project_dir)
    _write(project_dir / "grimoire.toml", "[skills]\n")
    runner.run("install", str(src), "--kind", "agent", "--client", client)
    off = _installed(project_dir, "nat-agent").read_bytes()
    runner.run("uninstall", "agent", "nat-agent")

    _config(project_dir)
    runner.run("install", str(src), "--kind", "agent", "--client", client)

    assert _installed(project_dir, "nat-agent").read_bytes() == off


def test_a_plain_skill_installs_byte_identical(grim_at, project_dir: Path) -> None:
    _config(project_dir)
    src = _skill_source(project_dir, "nat-skill", "  keywords: a\n")
    grim_at(project_dir).run("install", str(src), "--client", "claude")

    installed = project_dir / ".claude/skills/nat-skill/SKILL.md"
    assert installed.read_bytes() == (src / "SKILL.md").read_bytes()


# ---------------------------------------------------------------------------
# Registry sources: the manifest token decides
# ---------------------------------------------------------------------------

REGISTRY_AGENT = (
    "---\nname: reg-agent\ndescription: An agent.\nmetadata:\n"
    "  native.opencode.hidden: 'true'\n---\n# reg-agent\nBody.\n"
)


def _registry_install(grim_at, project_dir: Path, fq: str, *extra: str):
    write_config(project_dir, agents={"reg-agent": fq})
    runner = grim_at(project_dir)
    runner.run("lock", check=False)
    runner.run("install", "--client", "opencode", *extra, check=False)
    return runner


def test_an_untokened_manifest_installs_the_key_as_plain_metadata(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    ref = make_artifact(
        f"{unique_repo}/reg-agent", "agent", {"reg-agent.md": REGISTRY_AGENT}, tag="v1"
    )

    _registry_install(grim_at, project_dir, ref.fq)

    assert "hidden" not in _text(_installed(project_dir, "reg-agent"))


def test_the_token_alone_decides_whether_the_key_renders(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """The same bytes in two manifests render differently, also from a warm cache and offline."""
    plain = make_artifact(
        f"{unique_repo}/reg-agent", "agent", {"reg-agent.md": REGISTRY_AGENT}, tag="v1"
    )
    tokened = make_artifact(
        f"{unique_repo}/reg-agent",
        "agent",
        {"reg-agent.md": REGISTRY_AGENT},
        tag="v2",
        annotations={FEATURES_KEY: NATIVE_KEYS},
    )
    runner = _registry_install(grim_at, project_dir, plain.fq)
    out = _installed(project_dir, "reg-agent")
    assert "hidden" not in _text(out)

    write_config(project_dir, agents={"reg-agent": tokened.fq})
    runner.run("update", "--client", "opencode", "--trust-workspace")
    assert "hidden: true" in _text(out)

    runner.env["GRIM_OFFLINE"] = "1"
    runner.run("install", "--client", "opencode", "--trust-workspace", "--force")
    assert "hidden: true" in _text(out)


def test_a_value_one_client_cannot_hold_skips_that_client_only(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A published value the opencode file cannot carry costs opencode alone."""
    bad = (
        "---\nname: reg-agent\ndescription: An agent.\nmetadata:\n"
        "  native.opencode.color: '['\n---\n# reg-agent\nBody.\n"
    )
    ref = make_artifact(
        f"{unique_repo}/reg-agent",
        "agent",
        {"reg-agent.md": bad},
        tag="v1",
        annotations={FEATURES_KEY: NATIVE_KEYS},
    )
    write_config(project_dir, agents={"reg-agent": ref.fq})
    for client in ("claude", "opencode"):
        (project_dir / f".{client}").mkdir(exist_ok=True)
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.native_keys", "true")
    runner.run("lock")

    result = runner.run(
        "install", "--client", "claude", "--client", "opencode", format="json"
    )

    [row] = json.loads(result.stdout)["items"]
    assert row["clients_skipped"] == [
        {
            "client": "opencode",
            "reason": "native-value-invalid",
            "fields": ["opencode.color"],
        }
    ]
    assert (project_dir / ".claude/agents/reg-agent.md").is_file()
    assert not (project_dir / ".opencode/agents/reg-agent.md").exists()
    assert "native key 'native.opencode.color'" in result.stderr, result.stderr


def test_previews_follow_the_permission_opt_out(grim_at, project_dir: Path) -> None:
    ref = f"{REGISTRY_HOST}/grim-test/{uuid.uuid4().hex[:12]}/preview-agent:latest"
    make_artifact(
        ref.removeprefix(f"{REGISTRY_HOST}/").removesuffix(":latest"),
        "agent",
        {
            "preview-agent.md": "---\nname: preview-agent\ndescription: An agent.\ntools: Read, Grep\n---\nBody.\n"
        },
    )
    _write(
        project_dir / "grimoire.toml",
        "[options.vendors.opencode]\nderive_permission = false\n\n[agents]\n",
    )
    runner = grim_at(project_dir)
    runner.json("add", ref, "--kind", "agent")
    runner.run("install", "--client", "opencode")
    installed = _text(project_dir / ".opencode/agents/preview-agent.md")
    assert "permission" not in installed

    fetched = runner.json("fetch", ref, "--vendor", "opencode")["content"]
    assert fetched == installed

    dest = project_dir / "render-out"
    call = _call_render(
        runner,
        project_dir,
        {"ref": ref, "vendor": "opencode", "dest_dir": str(dest)},
    )
    _payload(call)
    assert _text(dest / "preview-agent.md") == installed
