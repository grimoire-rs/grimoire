# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""Dev-install: `grim install <path>` renders a local source one-off.

The config and lock stay byte-untouched; the record is dev-marked so
status lists it, update refreshes it, prune spares it, uninstall removes
it. Fully offline.
"""

from __future__ import annotations

import json
import shutil
import sys
from pathlib import Path

import pytest


def _write(p: Path, body: str) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(body, encoding="utf-8", newline="\n")


def _project(project_dir: Path) -> Path:
    _write(project_dir / "grimoire.toml", "[skills]\n")
    d = project_dir / "dev-skill"
    _write(
        d / "SKILL.md",
        "---\nname: dev-skill\ndescription: Dev.\n---\n# Dev v1\n",
    )
    return d


def _offline(runner):
    runner.env["GRIM_OFFLINE"] = "1"
    return runner


def test_dev_install_leaves_config_and_lock_untouched(
    grim_at, project_dir: Path
) -> None:
    _project(project_dir)
    runner = _offline(grim_at(project_dir))
    runner.run("lock")
    cfg_before = (project_dir / "grimoire.toml").read_bytes()
    lock_before = (project_dir / "grimoire.lock").read_bytes()

    runner.run("install", "./dev-skill", "--client", "claude")

    assert (project_dir / "grimoire.toml").read_bytes() == cfg_before
    assert (project_dir / "grimoire.lock").read_bytes() == lock_before
    rendered = project_dir / ".claude" / "skills" / "dev-skill" / "SKILL.md"
    assert rendered.is_file()

    state = (project_dir / ".grimoire" / "state.json").read_text(encoding="utf-8")
    assert '"dev"' in state and "true" in state


def test_dev_install_visible_in_status(grim_at, project_dir: Path) -> None:
    _project(project_dir)
    runner = _offline(grim_at(project_dir))
    runner.run("install", "./dev-skill", "--client", "claude")

    items = runner.json("status")["items"]
    dev = [e for e in items if e["name"] == "dev-skill"]
    assert dev, f"dev-install must appear in status: {items}"
    assert dev[0]["source"] == "path: ./dev-skill (dev)"
    assert dev[0]["state"] == "installed"


def test_update_refreshes_drifted_dev_install(grim_at, project_dir: Path) -> None:
    d = _project(project_dir)
    runner = _offline(grim_at(project_dir))
    runner.run("lock")
    runner.run("install", "./dev-skill", "--client", "claude")

    _write(
        d / "SKILL.md",
        "---\nname: dev-skill\ndescription: Dev.\n---\n# Dev v2\n",
    )
    assert runner.json("status")["items"][-1]["state"] == "outdated", (
        "source drift must flag the dev record outdated"
    )

    runner.run("update", "--client", "claude")
    rendered = project_dir / ".claude" / "skills" / "dev-skill" / "SKILL.md"
    assert "# Dev v2" in rendered.read_text(encoding="utf-8")
    # The record survives the update (never pruned) and stays dev-marked.
    items = runner.json("status")["items"]
    dev = [e for e in items if e["name"] == "dev-skill"]
    assert dev and dev[0]["source"].endswith("(dev)")
    assert dev[0]["state"] == "installed"


def test_uninstall_removes_dev_install(grim_at, project_dir: Path) -> None:
    _project(project_dir)
    runner = _offline(grim_at(project_dir))
    runner.run("install", "./dev-skill", "--client", "claude")
    runner.run("uninstall", "skill", "dev-skill")
    assert not (project_dir / ".claude" / "skills" / "dev-skill").exists()
    items = runner.json("status")["items"]
    assert not [e for e in items if e["name"] == "dev-skill"]


def test_global_dev_install_renders_to_native_home(
    grim_at, grim_home: Path, tmp_path: Path
) -> None:
    # Global dev-install writes into every vendor's native user-level dir
    # (isolated $HOME, nothing detected → all clients), records dev state
    # in global.json, and the lifecycle (status, uninstall) works there.
    src = tmp_path / "dev-skill"
    _write(
        src / "SKILL.md",
        "---\nname: dev-skill\ndescription: Dev.\n---\n# Global dev\n",
    )
    runner = _offline(grim_at(tmp_path))
    # The three vendors this test asserts on must be *detected* globally;
    # an unmarked home resolves to the generic `agents` client instead.
    for marker in (".claude", ".config/opencode/skills", ".copilot/skills"):
        (runner.home / marker).mkdir(parents=True, exist_ok=True)
    runner.run("--global", "install", str(src))

    outputs = (
        runner.home / ".claude" / "skills" / "dev-skill" / "SKILL.md",
        runner.home / ".config" / "opencode" / "skills" / "dev-skill" / "SKILL.md",
        runner.home / ".copilot" / "skills" / "dev-skill" / "SKILL.md",
    )
    for out in outputs:
        assert out.is_file(), f"missing vendor output: {out}"
        assert "# Global dev" in out.read_text(encoding="utf-8")

    state = (grim_home / "state" / "global.json").read_text(encoding="utf-8")
    assert '"dev"' in state

    items = runner.json("--global", "status")["items"]
    dev = [e for e in items if e["name"] == "dev-skill"]
    assert dev and dev[0]["source"].endswith("(dev)")

    runner.run("--global", "uninstall", "skill", "dev-skill")
    for out in outputs:
        assert not out.exists(), f"vendor output must be removed: {out}"


@pytest.mark.parametrize(
    ("client", "env_var", "default_root"),
    [
        ("claude", "CLAUDE_CONFIG_DIR", ".claude"),
        ("copilot", "COPILOT_HOME", ".copilot"),
        ("opencode", "OPENCODE_CONFIG_DIR", ".config/opencode"),
    ],
)
def test_global_dev_install_honors_vendor_env_override(
    grim_at, tmp_path: Path, client: str, env_var: str, default_root: str
) -> None:
    # Each vendor's env override replaces its native global root; the
    # default $HOME location must stay untouched when the override is set.
    src = tmp_path / "dev-skill"
    _write(
        src / "SKILL.md",
        "---\nname: dev-skill\ndescription: Dev.\n---\n# Override\n",
    )
    override = tmp_path / f"{client}-config"
    runner = _offline(grim_at(tmp_path))
    runner.env[env_var] = str(override)
    runner.run("--global", "install", str(src), "--client", client)

    assert (override / "skills" / "dev-skill" / "SKILL.md").is_file()
    assert not (runner.home / default_root / "skills" / "dev-skill").exists(), (
        f"default {default_root} must stay untouched with {env_var} set"
    )


def test_bare_word_positional_is_64(grim_at, project_dir: Path) -> None:
    _project(project_dir)
    runner = _offline(grim_at(project_dir))
    result = runner.run("install", "bogus", check=False)
    assert result.returncode == 64, result.stderr
    assert "grim add" in result.stderr


def test_dev_install_status_flags_missing_source_as_problem(
    grim_at, project_dir: Path
) -> None:
    # F6: `derive_dev_state`'s Err arm (source missing/unpackable) must
    # surface a problem — not silently report `installed` — matching the
    # declared-path arm's behavior for the same failure mode.
    d = _project(project_dir)
    runner = _offline(grim_at(project_dir))
    runner.run("install", "./dev-skill", "--client", "claude")

    shutil.rmtree(d)

    items = runner.json("status")["items"]
    dev = [e for e in items if e["name"] == "dev-skill"]
    assert dev, f"dev-install must appear in status: {items}"
    assert dev[0]["state"] != "installed", (
        "a deleted dev source must surface a problem (missing/outdated), "
        "not report installed"
    )


@pytest.mark.skipif(
    sys.platform == "win32", reason="POSIX symlinked-directory semantics"
)
def test_dev_install_status_installed_under_symlinked_project_dir(
    grim_at, tmp_path: Path
) -> None:
    # F2: the dev record's path is stored relative to the CANONICAL config
    # dir but resolved (at status/update) against the RAW config dir. Under
    # a symlinked project directory the two anchors must agree so a fresh
    # dev-install — with no source edit — reports `installed`, never a
    # spurious `outdated` or pack failure.
    #
    # The symlinked config dir is exercised via `--config <link>/…`: a
    # subprocess `cwd` set to a symlink is canonicalized by `getcwd`, so
    # only an explicit config path preserves the symlink at read time.
    real = tmp_path / "real"
    (real / ".claude").mkdir(parents=True)
    _write(real / "grimoire.toml", "[skills]\n")
    _write(
        real / "dev-skill" / "SKILL.md",
        "---\nname: dev-skill\ndescription: Dev.\n---\n# Dev v1\n",
    )
    link = tmp_path / "link"
    link.symlink_to(real, target_is_directory=True)
    cfg = str(link / "grimoire.toml")

    runner = _offline(grim_at(link))
    runner.run("install", "./dev-skill", "--config", cfg, "--client", "claude")

    items = runner.json("status", "--config", cfg)["items"]
    dev = [e for e in items if e["name"] == "dev-skill"]
    assert dev, f"dev-install must appear in status: {items}"
    assert dev[0]["state"] == "installed", (
        "a dev-install under a symlinked project dir must report installed, "
        f"not {dev[0]['state']}"
    )


def test_dev_install_state_record_has_exactly_one_dev_true_record(
    grim_at, project_dir: Path
) -> None:
    # F1: a dev-install writes exactly one persisted record, and that
    # record carries `dev: true` — checked via the PARSED state.json, not a
    # substring match.
    _project(project_dir)
    runner = _offline(grim_at(project_dir))
    runner.run("install", "./dev-skill", "--client", "claude")

    state = json.loads(
        (project_dir / ".grimoire" / "state.json").read_text(encoding="utf-8")
    )
    records = state["records"]
    assert len(records) == 1, (
        f"exactly one record expected after dev-install: {records}"
    )
    assert records[0]["name"] == "dev-skill"
    assert records[0]["dev"] is True


def test_dev_install_name_collision_with_declared_binding_is_rejected(
    grim_at, project_dir: Path
) -> None:
    # B2 (post /swarm-review 2026-07-11, plan_local_bundles_tui_group.md):
    # `uninstall.rs` undeclares unconditionally, so a dev-install whose
    # intrinsic (kind, name) collides with an existing DECLARED binding
    # silently overlays the install-state record for that name — a later
    # `grim uninstall skill foo` then drops the real declaration, never
    # having owned it (data loss). Root-cause fix: reject the COLLIDING
    # dev-install itself at `grim install <path>` time (exit 64, guidance),
    # keeping dev records disjoint from declared bindings so this can never
    # happen downstream. The declared binding must survive the rejection
    # untouched.
    declared = project_dir / "skills" / "foo"
    _write(
        declared / "SKILL.md",
        "---\nname: foo\ndescription: Declared.\n---\n# Declared v1\n",
    )
    _write(project_dir / "grimoire.toml", '[skills]\nfoo = "./skills/foo"\n')

    runner = _offline(grim_at(project_dir))
    runner.run("lock")
    runner.run("install", "--client", "claude")
    cfg_before = (project_dir / "grimoire.toml").read_text(encoding="utf-8")

    # A DIFFERENT local directory whose SKILL.md ALSO declares `name: foo`
    # (the skill-dir validator requires the frontmatter name to match the
    # directory's own basename, so the leaf component must be `foo` too) —
    # the intrinsic (kind, name) collides with the declared binding even
    # though it lives at a distinct path from `./skills/foo`.
    colliding = project_dir / "elsewhere" / "foo"
    _write(
        colliding / "SKILL.md",
        "---\nname: foo\ndescription: Colliding dev copy.\n---\n# Dev copy\n",
    )

    result = runner.run("install", str(colliding), "--client", "claude", check=False)
    assert result.returncode == 64, result.stderr

    cfg_after = (project_dir / "grimoire.toml").read_text(encoding="utf-8")
    assert cfg_after == cfg_before, (
        "a rejected dev-install collision must leave the declared binding "
        f"untouched in grimoire.toml:\nbefore={cfg_before!r}\nafter={cfg_after!r}"
    )


def test_dev_install_no_collision_when_declared_binding_name_differs(
    grim_at, project_dir: Path
) -> None:
    # B2 false-positive regression: the collision guard keys on `(kind,
    # name)` equality, not "some binding is already declared". A
    # dev-install of a DIFFERENT-named local skill must succeed even
    # though `foo` is already declared in grimoire.toml.
    declared = project_dir / "skills" / "foo"
    _write(
        declared / "SKILL.md",
        "---\nname: foo\ndescription: Declared.\n---\n# Declared v1\n",
    )
    _write(project_dir / "grimoire.toml", '[skills]\nfoo = "./skills/foo"\n')

    runner = _offline(grim_at(project_dir))
    runner.run("lock")
    runner.run("install", "--client", "claude")

    # A DIFFERENT-named, unrelated local skill.
    other = project_dir / "elsewhere" / "bar"
    _write(
        other / "SKILL.md",
        "---\nname: bar\ndescription: Unrelated dev skill.\n---\n# Dev v1\n",
    )

    result = runner.run("install", str(other), "--client", "claude", check=False)
    assert result.returncode == 0, result.stderr


def test_add_declaration_after_dev_install_same_name_is_rejected(
    grim_at, project_dir: Path
) -> None:
    # C2 (re-review of 48e2087, plan_local_bundles_tui_group.md): B2 guarded
    # the dev-install/declaration collision only at `grim install <path>`
    # time. The REVERSE order — `grim add <path>` after a dev-install with the
    # same (kind, name) — was unguarded, so the dev record and the new
    # declaration coexisted; a later `grim uninstall skill <name>` then
    # undeclared the real binding (data loss). Fix: `grim add` rejects (exit
    # 64) a declaration whose (kind, name) collides with an existing dev
    # record, keeping the two keyspaces disjoint at BOTH creation paths.
    _write(project_dir / "grimoire.toml", "[skills]\n")

    dev = project_dir / "dev-skill"
    _write(
        dev / "SKILL.md",
        "---\nname: dev-skill\ndescription: Dev.\n---\n# Dev v1\n",
    )

    runner = _offline(grim_at(project_dir))
    runner.run("lock")
    runner.run("install", "./dev-skill", "--client", "claude")
    cfg_before = (project_dir / "grimoire.toml").read_text(encoding="utf-8")

    # A different local skill dir whose intrinsic name is also `dev-skill`.
    other = project_dir / "elsewhere" / "dev-skill"
    _write(
        other / "SKILL.md",
        "---\nname: dev-skill\ndescription: Would-be declaration.\n---\n# Decl\n",
    )

    result = runner.run(
        "add", str(other), "--kind", "skill", "--no-install", check=False
    )
    assert result.returncode == 64, result.stderr

    cfg_after = (project_dir / "grimoire.toml").read_text(encoding="utf-8")
    assert cfg_after == cfg_before, (
        "a declaration colliding with a dev record must be rejected, leaving "
        f"grimoire.toml untouched:\nbefore={cfg_before!r}\nafter={cfg_after!r}"
    )


def test_dev_install_name_collision_with_declared_rule_binding_is_rejected(
    grim_at, project_dir: Path
) -> None:
    # T1 (re-review of 48e2087): the B2 install-side collision guard matches
    # on (kind, name) for skill/rule/agent, but only the skill arm had
    # coverage. A dev-install of a RULE whose stem collides with a declared
    # rule binding must be rejected (exit 64) too.
    _write(
        project_dir / "rules" / "foo.md",
        "---\ndescription: Declared rule.\n---\n# Declared v1\n",
    )
    _write(project_dir / "grimoire.toml", '[rules]\nfoo = "./rules/foo.md"\n')

    runner = _offline(grim_at(project_dir))
    runner.run("lock")
    runner.run("install", "--client", "claude")
    cfg_before = (project_dir / "grimoire.toml").read_text(encoding="utf-8")

    # A different local rule file whose stem is also `foo`.
    colliding = project_dir / "elsewhere" / "foo.md"
    _write(colliding, "---\ndescription: Colliding dev rule.\n---\n# Dev copy\n")

    result = runner.run("install", str(colliding), "--client", "claude", check=False)
    assert result.returncode == 64, result.stderr

    cfg_after = (project_dir / "grimoire.toml").read_text(encoding="utf-8")
    assert cfg_after == cfg_before, (
        "a rejected dev-install rule collision must leave the declared binding "
        f"untouched:\nbefore={cfg_before!r}\nafter={cfg_after!r}"
    )


def test_add_declaration_aborts_on_unreadable_state(grim_at, project_dir: Path) -> None:
    # C2 fail-closed (Codex round-2): the dev-collision guard must NOT swallow
    # a state-read error. A corrupt `.grimoire/state.json` must abort `grim
    # add` before it writes the declaration — swallowing the error would skip
    # the guard and re-open the data-loss path it exists to prevent. (A MISSING
    # state file is `Ok(empty)` and still declares fine — covered by every
    # other add test that runs without prior install state.)
    _write(project_dir / "grimoire.toml", "[skills]\n")
    cfg_before = (project_dir / "grimoire.toml").read_text(encoding="utf-8")

    # Corrupt the project install-state file.
    _write(project_dir / ".grimoire" / "state.json", "{ this is not valid json")

    to_add = project_dir / "to-add"
    _write(
        to_add / "SKILL.md",
        "---\nname: to-add\ndescription: Fresh.\n---\n# Fresh v1\n",
    )

    runner = _offline(grim_at(project_dir))
    result = runner.run(
        "add", str(to_add), "--kind", "skill", "--no-install", check=False
    )
    assert result.returncode != 0, "a corrupt state file must abort add, not fail open"

    cfg_after = (project_dir / "grimoire.toml").read_text(encoding="utf-8")
    assert cfg_after == cfg_before, (
        "a fail-closed abort must leave grimoire.toml untouched (no declaration "
        f"written):\nbefore={cfg_before!r}\nafter={cfg_after!r}"
    )


def test_dev_record_survives_update_prune_with_real_orphan(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    # F1: `install_and_persist` threads the install intent through in one
    # write, so a dev record's `dev: true` marker is never re-stamped —
    # and `prune_orphans` (gated on `!r.dev`) must reap a REAL orphaned
    # declared artifact while sparing the dev record.
    from src.helpers import make_artifact, write_config

    _project(project_dir)
    a_repo = f"{unique_repo}/a"
    make_artifact(a_repo, "rule", {"a.md": "a1\n"}, tag="latest")
    write_config(project_dir, rules={"a": f"{registry}/{a_repo}:latest"})

    runner = grim_at(project_dir)
    runner.run("lock", check=False)
    runner.run("install", check=False)
    runner.run("install", "./dev-skill", "--client", "claude")

    # Undeclare "a" so the next full update reaps it as a genuine orphan.
    write_config(project_dir, rules={})
    runner.run("lock", check=False)

    rows = runner.json("update")["items"]
    by_name = {r["name"]: r for r in rows}
    assert by_name["a"]["action"] == "removed", (
        "the undeclared rule must be reaped as an orphan"
    )

    items = runner.json("status")["items"]
    dev = [e for e in items if e["name"] == "dev-skill"]
    assert dev, "dev record must survive the prune pass"
    assert dev[0]["source"].endswith("(dev)")


# A dev-install and an artifact the lock brings in through a bundle or a
# dependency share one `(kind, name)` install key. Whichever ran last used to
# replace the other, exit 0, no message.


def _local_review(project_dir: Path) -> Path:
    d = project_dir / "local" / "review"
    _write(d / "SKILL.md", "---\nname: review\ndescription: Local.\n---\n# LOCAL\n")
    return d


def _published_review(unique_repo: str):
    from src.helpers import make_artifact

    return make_artifact(
        f"{unique_repo}/review",
        "skill",
        {
            "review/SKILL.md": "---\nname: review\ndescription: Published.\n---\n# PUBLISHED\n"
        },
        tag="1",
    )


def _review_bundle(unique_repo: str):
    from src.helpers import make_bundle

    member = _published_review(unique_repo)
    return make_bundle(
        f"{unique_repo}/stack", [("skill", "review", member.fq)], tag="1"
    )


def _installed_review(project_dir: Path) -> str:
    rendered = project_dir / ".claude" / "skills" / "review" / "SKILL.md"
    return rendered.read_text(encoding="utf-8")


def _dev_names(project_dir: Path) -> list[str]:
    state = project_dir / ".grimoire" / "state.json"
    records = json.loads(state.read_text(encoding="utf-8"))["records"]
    # A record that is not a dev install carries no `dev` key.
    return [r["name"] for r in records if r.get("dev")]


def _workspace(project_dir: Path) -> None:
    from src.helpers import write_config

    write_config(project_dir)
    # `grim add` has no --client; a client dir makes claude the detected target.
    (project_dir / ".claude").mkdir(parents=True, exist_ok=True)


def test_dev_install_over_bundle_member_is_rejected(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    _workspace(project_dir)
    runner = grim_at(project_dir)
    runner.run("add", _review_bundle(unique_repo).fq)
    assert "# PUBLISHED" in _installed_review(project_dir)

    result = runner.run(
        "install", str(_local_review(project_dir)), "--client", "claude", check=False
    )

    assert result.returncode == 64, result.stderr
    assert "# PUBLISHED" in _installed_review(project_dir)
    assert not _dev_names(project_dir)


def test_dev_install_over_dependency_is_rejected(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    from src.helpers import make_dependent

    _workspace(project_dir)
    _published_review(unique_repo)
    planner = make_dependent(
        f"{unique_repo}/planner",
        "1",
        "skill",
        {
            "planner/SKILL.md": "---\nname: planner\ndescription: Plans.\n---\n# planner\n"
        },
        [("skill", "review", "./review:1")],
    )
    runner = grim_at(project_dir)
    runner.run("add", planner.fq)
    assert "# PUBLISHED" in _installed_review(project_dir)

    result = runner.run(
        "install", str(_local_review(project_dir)), "--client", "claude", check=False
    )

    assert result.returncode == 64, result.stderr
    assert "# PUBLISHED" in _installed_review(project_dir)
    assert not _dev_names(project_dir)


def test_dev_install_over_locked_uninstalled_member_is_rejected(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    # The member is locked but was never installed, so no install record
    # exists yet: the lock is the only thing that names it.
    _workspace(project_dir)
    runner = grim_at(project_dir)
    runner.run("add", "--no-install", _review_bundle(unique_repo).fq)

    result = runner.run(
        "install", str(_local_review(project_dir)), "--client", "claude", check=False
    )

    assert result.returncode == 64, result.stderr
    assert not (project_dir / ".claude" / "skills" / "review").exists()


def test_add_bundle_over_dev_install_member_is_rejected(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    _workspace(project_dir)
    runner = grim_at(project_dir)
    runner.run("lock")
    runner.run("install", str(_local_review(project_dir)), "--client", "claude")
    cfg_before = (project_dir / "grimoire.toml").read_bytes()
    lock_before = (project_dir / "grimoire.lock").read_bytes()

    result = runner.run("add", _review_bundle(unique_repo).fq, check=False)

    assert result.returncode == 64, result.stderr
    assert (project_dir / "grimoire.toml").read_bytes() == cfg_before
    assert (project_dir / "grimoire.lock").read_bytes() == lock_before
    assert "# LOCAL" in _installed_review(project_dir)


def test_install_refuses_to_replace_dev_record(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    # A hand-edited grimoire.toml never passes through `grim add`, so the
    # installer itself has to refuse the replacement.
    from src.helpers import write_config

    _workspace(project_dir)
    runner = grim_at(project_dir)
    runner.run("install", str(_local_review(project_dir)), "--client", "claude")

    write_config(project_dir, bundles={"stack": _review_bundle(unique_repo).fq})
    runner.run("lock")
    result = runner.run("install", "--client", "claude", check=False)

    assert result.returncode == 64, result.stderr
    assert "# LOCAL" in _installed_review(project_dir)
    assert _dev_names(project_dir) == ["review"]

    # The refusal names its way out, and that way works.
    assert "--force" in result.stderr
    runner.run("install", "--client", "claude", "--force")
    assert "# PUBLISHED" in _installed_review(project_dir)
    assert not _dev_names(project_dir)


def test_dev_install_over_installed_record_without_lock_entry_is_rejected(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    # The bundle left the lock but its member's files and record are still
    # installed, so only the installer can see the collision.
    from src.helpers import write_config

    _workspace(project_dir)
    runner = grim_at(project_dir)
    runner.run("add", _review_bundle(unique_repo).fq)
    write_config(project_dir)
    runner.run("lock")

    result = runner.run(
        "install", str(_local_review(project_dir)), "--client", "claude", check=False
    )

    assert result.returncode == 64, result.stderr
    assert "# PUBLISHED" in _installed_review(project_dir)
    assert not _dev_names(project_dir)
