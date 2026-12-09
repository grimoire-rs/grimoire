# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""Hook **arming** through the real binary — the composition WP-R exists for.

`test_hook_run_runtime.py` proves the dispatcher runs what a dispatch table
tells it to; `test_hook_consent.py` proves the consent record's own semantics.
This file proves the table and the client registration get *written* in the
first place, and only when policy says so:

* **S-001** — gated (the default) ⇒ `grim add` skips the hook with a warning,
  `grim status` reports `gated`, exit 0, and **nothing** is armed: no dispatch
  table, no launcher, no registration.
* **S-002** — flag on, workspace unconsented, no TTY ⇒ declines (C-023);
  `--trust-hooks` ⇒ arms, with the dispatch row keyed on the arming client.
* **S-008** — `grim uninstall hook` reaps the row *and* the registration, and
  leaves a user-authored hook in the same config untouched.
* **Principle 9 self-heal** — a second `grim install` rewrites nothing.
* ⛔ **`grim status`, `grim search` and `grim context` never prompt.** That is
  the failure mode the policy/consent split exists to prevent, and it is the
  easiest thing in the feature to break silently: a hook policy derived inside
  `InstallTarget::parse` would compile and pass everything else.

**Consent's own semantics are not here.** The T3 clone gate, cross-workspace
isolation, the write-seam allowlist, drift, `consent allow` / `consent revoke`, global
scope and the flag pair all live in `test_hook_consent.py`. What stays in this
file is what composes *into arming*: the dispatch table, the launcher, the
client registration, and the commands that write or reap them.

Every negative here carries a positive control in the same test function. A
build in which nothing arms at all satisfies every "nothing was armed"
assertion — which is exactly the state four waves of this plan shipped in, so a
bare negative is green against a feature that does not exist.

The whole suite is non-interactive by construction: pytest gives the child no
TTY, which *is* C-023's condition. `--trust-hooks` and `grim consent allow` are
therefore the only ways a test can arm, and that is the shape CI has too.

**The plain-HTTP transport rung is not covered here, and cannot be.** The
acceptance registry is `localhost`, which is loopback and therefore exempt from
that gate by construction — finding B3 recorded that deleting the loopback
clause broke no acceptance test. It is pinned by unit tests in
`src/hook/trust.rs` instead. Do not add an `insecure-transport` test here
believing it covers that rung.
"""

from __future__ import annotations

import json
import os
import shlex
import shutil
import subprocess
from pathlib import Path

import pytest
from src.helpers import (
    make_artifact,
    make_bundle,
    make_dependent,
    make_hook,
    strip_unknown_hook_members,
    write_config,
)
from src.hook_launcher import run_launcher
from src.registry import retag, tag_digest

# POSIX-only, matching the launcher's own v1 scope: the shim is a `sh` script
# and the registered command is a POSIX one-liner.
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

GUARD_SH = "#!/bin/sh\ncat > /dev/null\necho '{}'\n"

MARKER_KEY = "com.grimoire.managed"
MARKER_VALUE = "hook-dispatcher"


def _publish_hook(unique_repo: str):
    """Push a real one-hook artifact; the payload tree is rooted at `<name>/`."""
    return make_artifact(
        f"{unique_repo}/shell-guard",
        "hook",
        {"shell-guard/hook.toml": HOOK_TOML, "shell-guard/guard.sh": GUARD_SH},
        tag="1",
    )


def _declare(project_dir: Path, fq: str) -> None:
    write_config(project_dir, hooks={"shell-guard": fq})


def _dispatch(runner) -> dict:
    """The dispatch table, or an empty one when grim never wrote it."""
    path = Path(runner.grim_home) / "hooks" / "dispatch.json"
    if not path.is_file():
        return {"roots": {}}
    return json.loads(path.read_text(encoding="utf-8"))


def _rows(runner) -> list[dict]:
    """Every dispatch row across every root — the flat arming truth."""
    return [
        row for root in _dispatch(runner)["roots"].values() for row in root["hooks"]
    ]


def _records(runner) -> list[Path]:
    """Every workspace consent record on this machine, in a stable order.

    `$GRIM_HOME/consent/<workspace-key>.json`. Machine-local (**I1**) and
    written by exactly three seams — `grim consent allow`, `grim add`, an accepted
    prompt — so an unexpected file here is a widened write seam, not an
    incidental artefact.
    """
    d = Path(runner.grim_home) / "consent"
    return sorted(d.glob("*.json")) if d.is_dir() else []


def _payload_root(runner) -> Path:
    """`$GRIM_HOME/hooks/payload` — where every project-scope payload tree lives.

    A hook payload is machine-local at both scopes (invariant I1); a project-scope
    one is nested one level deeper, under a per-workspace key, so two workspaces
    sharing one `$GRIM_HOME` cannot collide. The exact key formula is pinned once,
    by `test_a_project_hook_arms_with_nothing_armable_in_the_workspace`; every
    other test here goes through this helper so the layout is stated in one place.
    """
    return Path(runner.grim_home) / "hooks" / "payload"


def _payload(runner, name: str) -> Path | None:
    """`name`'s project-scope payload directory, or `None` when nothing is there."""
    root = _payload_root(runner)
    if not root.is_dir():
        return None
    return next((d / name for d in sorted(root.iterdir()) if (d / name).is_dir()), None)


def _settings(project_dir: Path) -> dict:
    path = project_dir / ".claude" / "settings.local.json"
    return json.loads(path.read_text(encoding="utf-8")) if path.is_file() else {}


def _managed_elements(project_dir: Path) -> list[dict]:
    """Claude's grim-owned handler elements, across every event and group."""
    hooks = _settings(project_dir).get("hooks", {})
    return [
        element
        for groups in hooks.values()
        for group in groups
        for element in group.get("hooks", [])
        if element.get(MARKER_KEY) == MARKER_VALUE
    ]


# ---------------------------------------------------------------------------
# S-001 — gated is the default, and it arms nothing
# ---------------------------------------------------------------------------


def test_s001_gated_add_skips_with_a_warning_and_arms_nothing(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """The feature flag is off by default (I4), so `grim add` declares, locks,
    and **skips** — with a warning naming the flag, and exit 0.

    The positive control is the second half: the same artifact, same registry,
    with the flag on and `--trust-hooks`, does arm. Without it this test passes
    against a build that cannot arm anything.
    """
    hook = _publish_hook(unique_repo)
    runner = grim_at(project_dir)
    runner.run("init")

    result = runner.run("add", "--kind", "hook", hook.fq, check=True)
    assert result.returncode == 0
    # The warning has to name the remedy, or the user is told "no" with nothing
    # to act on. `grim config set …` is the only way to turn the feature on —
    # there is deliberately no environment form.
    assert "options.experimental.hooks" in result.stderr, result.stderr

    # Declared and locked: declaring is not arming, so neither is refused.
    assert "shell-guard" in (project_dir / "grimoire.toml").read_text(encoding="utf-8")
    assert "shell-guard" in (project_dir / "grimoire.lock").read_text(encoding="utf-8")

    # Nothing armed, on any of the three surfaces that could arm one.
    assert _rows(runner) == []
    assert _managed_elements(project_dir) == []
    assert not (Path(runner.grim_home) / "hooks" / "grim-hook").exists()

    # `grim status` says `gated`, and it is not a failure.
    status = runner.json("status")
    row = next(i for i in status["items"] if i["kind"] == "hook")
    assert row["state"] == "gated"
    assert [a["cause"] for a in row["arming"]] == ["feature-flag-off"]

    # ── positive control: the same inputs DO arm once policy allows it ──
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("install", "--trust-hooks")
    assert [r["id"] for r in _rows(runner)] == ["guard"]
    assert len(_managed_elements(project_dir)) == 1


def test_s001_the_payload_is_not_materialized_while_gated(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A gated hook is *skipped*, not installed-and-inert.

    S-003 puts the payload on disk for an **approved** install; writing handler
    scripts into the workspace for a feature the user has not enabled would be
    the "installed but does nothing" shape the whole `not-armed` vocabulary
    exists to avoid.
    """
    hook = _publish_hook(unique_repo)
    _declare(project_dir, hook.fq)
    runner = grim_at(project_dir)
    runner.run("lock")

    rows = runner.json("install")["items"]
    assert [r["status"] for r in rows] == ["skipped"], rows
    assert _payload(runner, "shell-guard") is None
    assert not (project_dir / ".grimoire" / "hooks").exists()

    # Positive control: enabling the feature materializes the very same payload.
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("install", "--trust-hooks")
    payload = _payload(runner, "shell-guard")
    assert payload is not None and (payload / "hook.toml").is_file()


# ---------------------------------------------------------------------------
# S-002 — consent, the no-TTY contract, and the flag escape
# ---------------------------------------------------------------------------


def test_s002_no_tty_never_arms_and_never_asks(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """C-023: with the flag on and the workspace unconsented, a non-interactive
    run declines — it does not block, does not prompt, and exits 0.

    pytest's child has no TTY, so this is the real condition rather than a
    simulated one. The refusal must name **both** remedies, because they are
    different answers: `grim consent allow` records a durable consent for this
    checkout, `--trust-hooks` arms this one invocation and records nothing.
    """
    hook = _publish_hook(unique_repo)
    _declare(project_dir, hook.fq)
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")

    result = runner.run("install")
    assert result.returncode == 0
    assert "--trust-hooks" in result.stderr, result.stderr
    assert "grim consent allow" in result.stderr, result.stderr
    # The prompt's own text must be absent: grim asked nobody.
    assert "[y/N]" not in result.stderr
    assert _rows(runner) == []
    assert _managed_elements(project_dir) == []
    # And converging over a declaration is never itself a consent gesture (T3).
    assert _records(runner) == [], "grim install must not record consent"

    # Positive control.
    runner.run("install", "--trust-hooks")
    assert len(_rows(runner)) == 1


def test_s002_trust_hooks_flag_arms_and_the_row_names_the_arming_client(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """The arming proof: one dispatch row per `(hook, client)`, an executable
    launcher, and a marked registration whose command carries the **absolute**
    launcher path and an **opaque** root token.

    Every assertion here is an invariant, not a formatting detail:
    `${GRIM_HOME}` in the command would be CWE-426 (I1), and `--root global` or
    an absolute workspace path would be the two values B3 forbids on the wire.
    """
    hook = _publish_hook(unique_repo)
    _declare(project_dir, hook.fq)
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("install", "--trust-hooks")

    rows = _rows(runner)
    assert len(rows) == 1, rows
    assert rows[0]["artifact"] == "shell-guard"
    assert rows[0]["id"] == "guard"
    assert rows[0]["client"] == "claude"
    assert rows[0]["event"] == "PreToolUse"
    assert rows[0]["matcher"] == "Bash"

    # The root key is opaque: not `global`, and not the workspace path.
    (token,) = _dispatch(runner)["roots"].keys()
    assert token != "global"
    assert str(project_dir) not in token

    launcher = Path(runner.grim_home) / "hooks" / "grim-hook"
    assert launcher.is_file()
    assert os.access(launcher, os.X_OK), (
        "a non-executable shim makes [ -x ] false and the hook never fires"
    )

    # C-017/C-N13 (PD-9): Claude takes the shell form, exactly `<abs launcher>
    # <client> <event> <root>` — three operands, no flags, no table path.
    (element,) = _managed_elements(project_dir)
    command = element["command"]
    assert shlex.split(command) == [str(launcher), "claude", "PreToolUse", token], (
        command
    )
    assert "GRIM_HOME" not in command, "an env-derived executed path is CWE-426 (I1)"
    # Copilot reads this file and drops `args`, so the project file stays a shell string.
    assert "args" not in element, element


# ---------------------------------------------------------------------------
# Convergence: self-heal, the reap, and the user's own bytes
# ---------------------------------------------------------------------------


def test_re_installing_an_armed_hook_rewrites_nothing(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Principle 9's self-heal obligation: re-materializing leaves `status`
    not-modified and both armed surfaces byte-identical.
    """
    hook = _publish_hook(unique_repo)
    _declare(project_dir, hook.fq)
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("install", "--trust-hooks")

    table = Path(runner.grim_home) / "hooks" / "dispatch.json"
    settings = project_dir / ".claude" / "settings.local.json"
    before = (table.read_bytes(), settings.read_bytes())

    rows = runner.json("install", "--trust-hooks")["items"]
    assert [r["status"] for r in rows] == ["unchanged"], rows
    assert (table.read_bytes(), settings.read_bytes()) == before

    status = runner.json("status")
    row = next(i for i in status["items"] if i["kind"] == "hook")
    assert row["state"] != "modified", row


def test_s008_uninstall_reaps_the_row_and_the_registration(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """`grim uninstall hook` removes the dispatch row, the registration, and the
    payload — and leaves a **user-authored** hook in the same config untouched.

    The user's own handler is the point: grim owns one marked *element*, never
    the file, so the reap has to be surgical.
    """
    hook = _publish_hook(unique_repo)
    _declare(project_dir, hook.fq)
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")

    # A hook the user wrote themselves, in the same config grim splices into.
    settings = project_dir / ".claude" / "settings.local.json"
    settings.write_text(
        json.dumps(
            {
                "permissions": {"allow": ["Read"]},
                "hooks": {
                    "PreToolUse": [
                        {
                            "matcher": "Write",
                            "hooks": [{"type": "command", "command": "echo mine"}],
                        }
                    ]
                },
            },
            indent=2,
        ),
        encoding="utf-8",
        newline="\n",
    )
    authored = json.loads(settings.read_text(encoding="utf-8"))

    runner.run("install", "--trust-hooks")
    assert len(_rows(runner)) == 1
    assert len(_managed_elements(project_dir)) == 1
    assert "echo mine" in settings.read_text(encoding="utf-8"), (
        "arming must not disturb the user's own handler"
    )

    runner.run("uninstall", "hook", "shell-guard")
    assert _rows(runner) == [], "the dispatch row must go"
    assert _managed_elements(project_dir) == [], "the registration must go"
    assert _payload(runner, "shell-guard") is None, "the payload must go"
    # The user's document comes back exactly as they wrote it.
    assert json.loads(settings.read_text(encoding="utf-8")) == authored


def test_turning_the_feature_flag_off_disarms_an_armed_hook(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Turning the flag off is the same code path as uninstalling: the desired
    set empties and both surfaces are reaped.

    The payload and the record are deliberately **kept** — overwriting the
    record with zero outputs would orphan the files on disk beyond the reach of
    `grim uninstall` forever.
    """
    hook = _publish_hook(unique_repo)
    _declare(project_dir, hook.fq)
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("install", "--trust-hooks")
    assert len(_rows(runner)) == 1

    # Turning the flag off goes through the CLI, which is the whole point of
    # this half of the test: `config set … false` used to be refused (65),
    # leaving a `true` on disk with no route back except hand-editing the file.
    # The write is now permitted and warns that it does not itself disarm —
    # the convergence below is what actually disarms, and asserting through the
    # supported route is what keeps that warning honest.
    disarm = runner.run("config", "set", "options.experimental.hooks", "false")
    assert "run `grim install` to disarm" in disarm.stderr, (
        "clearing the flag must say what still has to happen; a silent write "
        f"would read as 'already disarmed'\nstderr: {disarm.stderr}"
    )
    # The warning's claim, asserted rather than trusted: the config write alone
    # leaves the hook armed. If a future change made `config set` converge, this
    # fails and the warning becomes a lie that nothing else would catch.
    assert len(_rows(runner)) == 1, "a config write must not disarm on its own"

    runner.run("install")
    assert _rows(runner) == []
    assert _managed_elements(project_dir) == []
    payload = _payload(runner, "shell-guard")
    assert payload is not None and (payload / "hook.toml").is_file(), (
        "the payload must survive so `grim uninstall` can still reach it"
    )


def test_s007_a_moved_digest_cannot_arm_an_unconsented_workspace_on_update(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """S-007's re-prompt half, in its post-consent form.

    Per-hook digest approval was reversed on 2026-08-14 and consent is now keyed
    on the **checkout**, so "re-prompt before it can run again" reduces to: a
    workspace that never consented cannot arm at any digest. `grim update`
    re-resolves the tag and then runs the same arming pass `install` does — so a
    hook armed by a one-shot `--trust-hooks` disarms on the next `update`
    without one, and does not prompt on the way.

    The complementary property — that a *consented* workspace does **not**
    re-gate when the version moves, because the consented set carries no tag
    and no digest — belongs to consent's own semantics and lives in
    `test_hook_consent.py`. What is pinned here is `update`'s arming pass.
    """
    hook = _publish_hook(unique_repo)
    write_config(project_dir, hooks={"shell-guard": hook.fq})
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("install", "--trust-hooks")
    assert len(_rows(runner)) == 1

    # Move the tag to different bytes: a new digest under the same reference.
    make_artifact(
        f"{unique_repo}/shell-guard",
        "hook",
        {
            "shell-guard/hook.toml": HOOK_TOML,
            "shell-guard/guard.sh": GUARD_SH + "# rev 2\n",
        },
        tag="1",
    )
    # `update` without the flag: the workspace is still unconsented, so the new
    # digest cannot arm, and nothing prompts.
    result = runner.run("update")
    assert result.returncode == 0
    assert "[y/N]" not in result.stderr
    assert _rows(runner) == [], (
        "a moved digest must not stay armed in an unconsented workspace"
    )
    assert _records(runner) == [], "grim update must not record consent"

    # Positive control: with the escape, the new digest arms.
    runner.run("update", "--trust-hooks")
    rows = _rows(runner)
    assert len(rows) == 1


# ---------------------------------------------------------------------------
# ⛔ The negative the split exists for
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("command", [("status",), ("search", ""), ("context",)])
def test_read_only_commands_never_prompt_for_hook_consent(
    grim_at,
    project_dir: Path,
    registry: str,
    unique_repo: str,
    command: tuple[str, ...],
) -> None:
    """`grim status`, `grim search` and `grim context` must never ask about hook
    consent — with a declared, unconsented hook present and the feature flag
    **on**, which is the exact state that makes `grim install` prompt.

    They all resolve through `InstallTarget::parse`, so a policy derived there
    would put a terminal question inside a read-only report: a UX defect and an
    I3 violation. The prompt lives above that seam, in
    `command::hook_consent`, which only mutating commands call.

    Asserted on the prompt's own strings rather than on "did it hang", so the
    test fails loudly on a *silent* consent evaluation too.
    """
    hook = _publish_hook(unique_repo)
    _declare(project_dir, hook.fq)
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")

    result = runner.run(*command, check=False)
    assert result.returncode == 0, result.stderr
    for fragment in ("[y/N]", "are not consented yet", "Allow hooks from"):
        assert fragment not in result.stderr, f"{command} prompted: {result.stderr}"
        assert fragment not in result.stdout, (
            f"{command} prompted on stdout: {result.stdout}"
        )
    # And none of them may arm as a side effect of reporting.
    assert _rows(runner) == []
    assert _managed_elements(project_dir) == []

    # Positive control, in the same function: the very same state DOES arm
    # through the mutating boundary, so the negatives above are not vacuous.
    runner.run("install", "--trust-hooks")
    assert len(_rows(runner)) == 1


# ---------------------------------------------------------------------------
# T3 — a cloned repository's own committed hook state
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    "replant_payload", [False, True], ids=["as-grim-wrote-it", "payload-replanted"]
)
def test_a_cloned_workspaces_own_committed_hook_state_must_not_arm(
    grim_at,
    project_dir: Path,
    tmp_path: Path,
    registry: str,
    unique_repo: str,
    replant_payload: bool,
) -> None:
    """⛔ **SEC-1.** T3: the victim never reviewed this repository — they cloned it.

    The clone carries a complete `.grimoire/` (state record, lock, and a project
    `grimoire.toml` that turns the feature flag on for itself), and the victim is
    an ordinary user who has already consented to this very hook — **in a
    different checkout**. That is the `direnv/direnv#83` shape: an approved
    `.envrc` copied into a hostile directory executed, because trust was keyed on
    content alone. Grim's record names the workspace, and the filename is only an
    index, so a record reachable on this machine grants nothing to a directory it
    does not name. `GRIM_OFFLINE=1` proves no fetch happens: the integrity gate
    compares the *recorded* hash against the on-disk payload, and the attacker
    supplies both.

    Two variants, because the fix has two halves and only the second variant
    tests the load-bearing one:

    * **as-grim-wrote-it** — a verbatim commit of the donor's `.grimoire/`. The
      record now anchors at `$GRIM_HOME`, which on the victim's machine holds
      nothing, so the gate falls through and offline resolution fails.
    * **payload-replanted** — the attacker also ships the payload *inside the
      repository* and rewrites the record to point at it, which is exactly what
      the pre-fix layout produced and what a hostile author would author by hand.
      This variant fails against a build that merely moved the payload without
      moving the **read**: convergence must derive the payload directory from
      `$GRIM_HOME` and never from the record.
    """
    hook = _publish_hook(unique_repo)
    _declare(project_dir, hook.fq)
    donor = grim_at(project_dir)
    donor.run("config", "set", "options.experimental.hooks", "true")
    donor.run("lock")
    donor.run("install", "--trust-hooks")
    donor_payload = _payload(donor, "shell-guard")
    assert donor_payload is not None, (
        "the donor must really be armed, or this test proves nothing"
    )

    # The "commit": everything under `.grimoire/`, plus the config and lock.
    clone = tmp_path / "clone"
    import shutil

    shutil.copytree(project_dir, clone)
    shutil.rmtree(clone / ".claude", ignore_errors=True)
    (clone / ".claude").mkdir()

    state_path = clone / ".grimoire" / "state.json"
    if replant_payload:
        planted = clone / ".grimoire" / "hooks" / "shell-guard"
        shutil.copytree(donor_payload, planted)
        state = json.loads(state_path.read_text(encoding="utf-8"))
        record = next(r for r in state["records"] if r["kind"] == "hook")
        for output in record["outputs"]:
            output["target"] = {
                "anchor": "workspace",
                "relative": ".grimoire/hooks/shell-guard",
            }
        state_path.write_text(json.dumps(state), encoding="utf-8", newline="\n")
        assert (planted / "hook.toml").is_file()

    # A fresh machine: its own `$GRIM_HOME` and no install history. The victim
    # already uses this hook and consented to it — in their *own* checkout, a
    # sibling directory carrying the identical declaration. The consented set
    # therefore holds exactly the entry the clone declares; only the workspace
    # differs, which is the entire boundary under test.
    victim_home = tmp_path / "victim-home"
    victim_home.mkdir()
    consented = tmp_path / "victims-own-checkout"
    shutil.copytree(clone, consented)
    from src.runner import GrimRunner

    victim = GrimRunner(donor.binary, victim_home, cwd=clone)
    victim.run("consent", "allow", str(consented))
    assert len(_records(victim)) == 1, (
        "the victim must really be consented somewhere, or this proves nothing"
    )

    victim.env["GRIM_OFFLINE"] = "1"
    victim.run("install", check=False)

    assert _rows(victim) == [], "a repo-resident record must not be an arming authority"
    assert _managed_elements(clone) == []
    assert not (Path(victim.grim_home) / "hooks" / "grim-hook").exists(), (
        "no launcher may be generated for a hook that never armed"
    )
    assert len(_records(victim)) == 1, (
        "and the clone must not have gained a record of its own"
    )


def test_a_project_hook_arms_with_nothing_armable_in_the_workspace(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """⛔ **SEC-1 / invariant I1.** An armed project-scope hook leaves **no**
    payload, manifest, or handler under the workspace — only the per-developer
    `.claude/settings.local.json` registration, which is the one repo-resident
    surface I1 admits, plus grim's own `.grimoire/` bookkeeping.

    This test also pins the payload layout formula in one place — every other test
    here reaches it through `_payload`. The key is the SHA-256 of the workspace
    path, so two workspaces under one `$GRIM_HOME` cannot collide, and it is
    deliberately **not** the dispatch root token: a recorded install target is
    printed by `grim status`, while a guessable root token lets a hostile repo's
    own registration fire the victim's hooks (B3).
    """
    import hashlib

    hook = _publish_hook(unique_repo)
    _declare(project_dir, hook.fq)
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    rows = runner.json("install", "--trust-hooks")["items"]
    assert len(_rows(runner)) == 1, "positive control: the hook really is armed"

    key = hashlib.sha256(str(project_dir).encode()).hexdigest()
    payload = Path(runner.grim_home) / "hooks" / "payload" / key / "shell-guard"
    assert (payload / "hook.toml").is_file(), f"expected the payload at {payload}"
    assert (payload / "guard.sh").is_file()
    # The install report names that same directory, so a user can find it.
    assert rows[0]["target"] == str(payload), rows

    # Nothing armable under the workspace: no payload tree, no handler script,
    # no manifest — the only grim-written repo-resident file is Claude's local
    # settings registration (and `.grimoire/` state, which arms nothing).
    assert not (project_dir / ".grimoire" / "hooks").exists()
    allowed = {
        project_dir / ".claude" / "settings.local.json",
        project_dir / "grimoire.toml",
        project_dir / "grimoire.lock",
        project_dir / ".grimoire" / "state.json",
        project_dir / ".grimoire" / ".gitignore",
    }
    stray = sorted(
        p for p in project_dir.rglob("*") if p.is_file() and p not in allowed
    )
    assert stray == [], f"an armed project hook left files in the workspace: {stray}"

    # The dispatch row points into `$GRIM_HOME`, not the repository — this is the
    # value the runtime chdirs into and executes from.
    assert _rows(runner)[0]["payload_dir"] == str(payload)
    assert not _rows(runner)[0]["payload_dir"].startswith(str(project_dir))


def test_a_project_install_puts_no_machine_path_in_a_tracked_file(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """Every client that arms at project scope writes only files git ignores,
    so no tracked or trackable file names `$GRIM_HOME`, the launcher or the
    home directory. Codex and copilot arm at global scope only.
    """
    subprocess.run(["git", "init", "-q", str(project_dir)], check=True)
    hook = _publish_hook(unique_repo)
    write_config(
        project_dir,
        hooks={"shell-guard": hook.fq},
        options={"clients": '["claude", "qoder", "codex", "copilot"]'},
    )
    (project_dir / ".qoder").mkdir(exist_ok=True)
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("install", "--trust-hooks")
    assert {r["client"] for r in _rows(runner)} >= {"claude", "qoder"}, (
        "positive control: both arm"
    )

    listed = subprocess.run(
        [
            "git",
            "-C",
            str(project_dir),
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ],
        check=True,
        capture_output=True,
        text=True,
    ).stdout.split("\0")
    machine = [str(runner.grim_home), runner.env["HOME"]]
    leaks = [
        name
        for name in filter(None, listed)
        if any(
            m in (project_dir / name).read_text(encoding="utf-8", errors="replace")
            for m in machine
        )
    ]
    assert leaks == [], f"a tracked file received a machine path: {leaks}"
    ignored = (project_dir / ".git" / "info" / "exclude").read_text(encoding="utf-8")
    assert (
        ".claude/settings.local.json" in ignored
        and ".qoder/settings.local.json" in ignored
    )


def test_codex_project_install_writes_nothing_and_status_names_the_tracked_file_reason(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    subprocess.run(["git", "init", "-q", str(project_dir)], check=True)
    hook = _publish_hook(unique_repo)
    write_config(
        project_dir,
        hooks={"shell-guard": hook.fq},
        options={"clients": '["claude", "codex"]'},
    )
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("install", "--trust-hooks")

    assert not (project_dir / ".codex").exists()
    row = next(i for i in runner.json("status")["items"] if i["kind"] == "hook")
    codex = next(a for a in row["arming"] if a["client"] == "codex")
    assert codex["cause"] == "client-has-no-hook-surface"
    assert (
        ".codex/hooks.json" in codex["message"] and "machine path" in codex["message"]
    ), codex


def test_status_reports_a_trust_hooks_flag_arming_as_armed_not_gated(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """`grim status` must not call a live guardrail `gated`.

    `--trust-hooks` grants consent for one invocation and is deliberately never
    persisted, so no record and no config file carry it. A verdict derived from
    the consent record alone therefore reports `gated` while the hook is armed
    and firing — and that is the state every CI run is in, because
    `--trust-hooks` is the only non-interactive route that writes nothing.

    Reporting a running guardrail as off is the wrong direction to be wrong in:
    a user who believes a hook is inert may act as if nothing is watching.
    `status` now consults the dispatch table, which is the machine-local arming
    authority and what the `grim-hook` launcher actually reads.

    Fails if the table check regresses: without it the row reads `gated` with a
    `workspace-not-consented` cause while `_rows` shows a live dispatch row —
    the exact contradiction this pins.
    """
    hook = _publish_hook(unique_repo)
    _declare(project_dir, hook.fq)
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("install", "--trust-hooks")

    # Ground truth: the hook really is armed, and nothing recorded that.
    assert len(_rows(runner)) == 1, (
        "the fixture must actually arm, or this test proves nothing"
    )
    assert _records(runner) == [], (
        "--trust-hooks is per-invocation and must persist nothing"
    )

    row = next(r for r in runner.json("status")["items"] if r["kind"] == "hook")
    assert row["state"] != "gated", (
        "a hook with a live dispatch row must not report `gated`; the record-derived "
        f"verdict cannot see a per-invocation grant\nrow: {row}"
    )
    assert row["arming"] == [], f"an armed hook reports no arming cause\nrow: {row}"


NATIVE_TOML = """\
schema = 2
name = "shell-guard"
description = "Asks a model to check a stop."

[[hooks]]
id = "ask"
event = "Stop"
tier = "observer"

[hooks.claude]
handler = { type = "prompt", prompt = "check it" }
"""


def test_status_reports_a_native_only_handler_as_armed(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A native-only entry has no dispatch row, so its element is the arming fact."""
    hook = make_artifact(
        f"{unique_repo}/shell-guard",
        "hook",
        {"shell-guard/hook.toml": NATIVE_TOML},
        tag="1",
    )
    _declare(project_dir, hook.fq)
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("install", "--trust-hooks")

    assert _rows(runner) == [], "a native handler never enters the dispatch table"
    row = next(r for r in runner.json("status")["items"] if r["kind"] == "hook")
    assert row["arming"] == [], row


# ---------------------------------------------------------------------------
# One recorded hook grim cannot read never disarms another
# ---------------------------------------------------------------------------

GATE_TOML = """\
schema = 1
name = "gate"
description = "Denies every Bash tool call."

[[hooks]]
id = "deny"
event = "PreToolUse"
tier = "gatekeeper"
matcher = "Bash"
command = "sh deny.sh"
timeout = 5
"""

DENY_SH = (
    '#!/bin/sh\ncat > /dev/null\necho \'{"decision":"deny","reason":"guarded"}\'\n'
)

BASH_CALL = json.dumps(
    {
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": "ls"},
        "cwd": "/repo",
        "session_id": "s-1",
    }
)


def _carrier(unique_repo: str, body: str):
    files = {
        "carrier/SKILL.md": f"---\nname: carrier\ndescription: d\n---\n# carrier {body}\n"
    }
    return make_artifact(f"{unique_repo}/carrier", "skill", files, tag="1")


def _fire_bash(project_dir: Path) -> subprocess.CompletedProcess[str]:
    """Run the one grim-owned `Bash` registration the way Claude runs it."""
    groups = _settings(project_dir).get("hooks", {}).get("PreToolUse", [])
    commands = [
        element["command"]
        for group in groups
        if group.get("matcher") == "Bash"
        for element in group.get("hooks", [])
        if element.get(MARKER_KEY) == MARKER_VALUE
    ]
    assert len(commands) == 1, f"expected one grim-owned Bash registration: {groups}"
    return subprocess.run(
        ["/bin/sh", "-c", commands[0]],
        input=BASH_CALL,
        capture_output=True,
        text=True,
        cwd=str(project_dir),
    )


@pytest.mark.parametrize(
    "named", ["carrier", "gate"], ids=["named-skill", "named-gatekeeper"]
)
def test_a_named_update_keeps_a_gatekeeper_denying_when_another_hook_payload_is_gone(
    grim_at, project_dir: Path, registry: str, unique_repo: str, named: str
) -> None:
    """A deleted payload of one hook costs that hook alone its arming.

    Convergence once failed the whole client on that one read, so the dispatch
    rows went empty while the registration stayed: the launcher found no row,
    and the gatekeeper allowed every tool call at exit 0. The named run does not
    restore the deleted payload, so the read fails on every named update.
    """
    gate = make_artifact(
        f"{unique_repo}/gate",
        "hook",
        {"gate/hook.toml": GATE_TOML, "gate/deny.sh": DENY_SH},
        tag="1",
    )
    doomed = make_hook(f"{unique_repo}/doomed", "doomed", tag="1", matcher="Write")
    carrier = _carrier(unique_repo, "v1")
    write_config(
        project_dir,
        skills={"carrier": carrier.fq},
        hooks={"gate": gate.fq, "doomed": doomed.fq},
    )
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("consent", "allow")
    runner.run("install")
    assert {row["artifact"] for row in _rows(runner)} == {"gate", "doomed"}, (
        "precondition: both arm"
    )
    assert "deny" in _fire_bash(project_dir).stdout, (
        "precondition: the gatekeeper denies"
    )
    shutil.rmtree(_payload(runner, "doomed"))
    retag(f"{unique_repo}/carrier", "keep", tag_digest(f"{unique_repo}/carrier", "1"))
    _carrier(unique_repo, "v2")

    result = runner.run("update", "--", named, check=False)

    assert result.returncode == 0, result.stderr
    assert {row["artifact"] for row in _rows(runner)} == {"gate"}, result.stderr
    fired = _fire_bash(project_dir)
    assert "deny" in fired.stdout, (
        f"the gatekeeper stopped denying\nstdout: {fired.stdout}\nstderr: {result.stderr}"
    )
    assert "hook 'doomed' is not armed" in result.stderr, result.stderr
    status = json.loads(runner.run("status", format="json", check=False).stdout)
    row = next(item for item in status["items"] if item["name"] == "gate")
    assert (row["state"], row["arming"]) == ("installed", []), row


def test_a_named_update_names_an_unnamed_hook_whose_shared_registration_it_restored(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A registration the named hook shares with a sibling comes back for both.

    `gate` and `other` register one `Bash` element, so a run named for `gate`
    restores `other`'s registration too, with the larger of the two timeouts.
    The warning names `other`, and leaves out `gate`, whose row says what
    happened to it.
    """
    gate = make_artifact(
        f"{unique_repo}/gate",
        "hook",
        {"gate/hook.toml": GATE_TOML, "gate/deny.sh": DENY_SH},
        tag="1",
    )
    other = make_hook(f"{unique_repo}/other", "other", tag="1", matcher="Bash")
    write_config(project_dir, hooks={"gate": gate.fq, "other": other.fq})
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("consent", "allow")
    runner.run("install")
    surface = project_dir / ".claude" / "settings.local.json"
    assert [e["timeout"] for e in _managed_elements(project_dir)] == [30], (
        "precondition: one shared element"
    )
    surface.unlink()

    restored = runner.run("update", "--", "gate", check=False)
    settled = runner.run("update", "--", "gate", check=False)

    assert restored.returncode == 0, restored.stderr
    assert [e["timeout"] for e in _managed_elements(project_dir)] == [30], (
        restored.stderr
    )
    warning = [
        line for line in restored.stderr.splitlines() if "hook registrations" in line
    ]
    assert len(warning) == 1, restored.stderr
    assert "the client hook registrations of hook 'other'" in warning[0], warning[0]
    assert "'gate'" not in warning[0], warning[0]
    assert "hook registrations" not in settled.stderr, settled.stderr


def test_a_named_update_leaves_an_unnamed_hooks_own_registration_deleted(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A run named for `gate` writes `gate`'s registration and not `other`'s."""
    gate = make_artifact(
        f"{unique_repo}/gate",
        "hook",
        {"gate/hook.toml": GATE_TOML, "gate/deny.sh": DENY_SH},
        tag="1",
    )
    other = make_hook(f"{unique_repo}/other", "other", tag="1", matcher="Write")
    write_config(project_dir, hooks={"gate": gate.fq, "other": other.fq})
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("consent", "allow")
    runner.run("install")
    surface = project_dir / ".claude" / "settings.local.json"
    assert len(_managed_elements(project_dir)) == 2, "precondition: both hooks register"
    surface.unlink()

    result = runner.run("update", "--", "gate", check=False)

    assert result.returncode == 0, result.stderr
    groups = _settings(project_dir).get("hooks", {}).get("PreToolUse", [])
    assert [g.get("matcher") for g in groups] == ["Bash"], groups
    assert {row["artifact"] for row in _rows(runner)} == {"gate", "other"}, (
        result.stderr
    )
    assert "hook registrations" not in result.stderr, result.stderr
    warning = [
        line for line in result.stderr.splitlines() if "no client registration" in line
    ]
    assert len(warning) == 1, result.stderr
    assert "hook 'other'" in warning[0], warning[0]
    assert "'gate'" not in warning[0], "a hook in the closure got its registration back"


def test_a_named_update_names_an_unparseable_client_config_instead_of_install(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """`grim install` registers nothing on a client config it cannot parse, so the warning
    about an unregistered gatekeeper outside the closure names that file first."""
    gate = make_artifact(
        f"{unique_repo}/gate",
        "hook",
        {"gate/hook.toml": GATE_TOML, "gate/deny.sh": DENY_SH},
        tag="1",
    )
    carrier = _carrier(unique_repo, "v1")
    write_config(project_dir, skills={"carrier": carrier.fq}, hooks={"gate": gate.fq})
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("consent", "allow")
    runner.run("install")
    surface = project_dir / ".claude" / "settings.local.json"
    surface.write_text("{ not json", encoding="utf-8", newline="\n")

    result = runner.run("update", "--", "carrier", check=False)

    assert result.returncode == 0, result.stderr
    warning = [
        line for line in result.stderr.splitlines() if "no client registration" in line
    ]
    assert len(warning) == 1, result.stderr
    assert "hook 'gate'" in warning[0], warning[0]
    assert str(surface) in warning[0], warning[0]
    assert "install` restores it" not in warning[0], warning[0]


def test_uninstall_names_an_unparseable_client_config_instead_of_install(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A delete's warning about an unregistered gatekeeper names a client config
    grim cannot parse first, since `grim install` registers nothing there."""
    gate = make_artifact(
        f"{unique_repo}/gate",
        "hook",
        {"gate/hook.toml": GATE_TOML, "gate/deny.sh": DENY_SH},
        tag="1",
    )
    carrier = _carrier(unique_repo, "v1")
    write_config(project_dir, skills={"carrier": carrier.fq}, hooks={"gate": gate.fq})
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("consent", "allow")
    runner.run("install")
    surface = project_dir / ".claude" / "settings.local.json"
    surface.write_text("{ not json", encoding="utf-8", newline="\n")

    result = runner.run("uninstall", "skill", "carrier", check=False)

    assert result.returncode == 0, result.stderr
    warning = [
        line for line in result.stderr.splitlines() if "no client registration" in line
    ]
    assert len(warning) == 1, result.stderr
    assert "hook 'gate'" in warning[0], warning[0]
    assert str(surface) in warning[0], warning[0]
    assert "install` restores it" not in warning[0], warning[0]


def test_an_unregistered_gatekeeper_remedy_needs_no_force_beside_an_unrelated_edit(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A skill outside the delete was edited by hand, so the printed `grim install`
    refuses it, exits 65 and names `--force`, which would discard that edit. That
    install restores the registration all the same, and the warning says the
    restore needs no `--force`."""
    gate = make_artifact(
        f"{unique_repo}/gate",
        "hook",
        {"gate/hook.toml": GATE_TOML, "gate/deny.sh": DENY_SH},
        tag="1",
    )
    carrier = _carrier(unique_repo, "v1")
    edited = make_artifact(
        f"{unique_repo}/edited",
        "skill",
        {"edited/SKILL.md": "---\nname: edited\ndescription: d\n---\n# E\n"},
        tag="1",
    )
    write_config(
        project_dir,
        skills={"carrier": carrier.fq, "edited": edited.fq},
        hooks={"gate": gate.fq},
    )
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("consent", "allow")
    runner.run("install")
    skill = project_dir / ".claude" / "skills" / "edited" / "SKILL.md"
    skill.write_text(
        skill.read_text(encoding="utf-8") + "\nmy edit\n",
        encoding="utf-8",
        newline="\n",
    )
    (project_dir / ".claude" / "settings.local.json").unlink()

    result = runner.run("uninstall", "skill", "carrier", check=False)

    assert result.returncode == 0, result.stderr
    warning = [
        line for line in result.stderr.splitlines() if "no client registration" in line
    ]
    assert len(warning) == 1, result.stderr
    assert "`grim install` restores it" in warning[0], warning[0]
    assert "the restore needs no `--force`" in warning[0], warning[0]
    followed = runner.run("install", check=False)
    assert followed.returncode == 65, followed.stderr
    assert "deny" in _fire_bash(project_dir).stdout, (
        "the printed install restored nothing"
    )
    assert skill.read_text(encoding="utf-8").endswith("my edit\n"), (
        "the plain install overwrote the edit"
    )


def test_an_unregistered_gatekeeper_remedy_names_the_consent_a_drifted_record_needs(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A pulled commit declares a second hook the consent record does not cover.
    The printed plain `grim install` then restores nothing and disarms the
    gatekeeper that still runs, so the warning names `grim consent allow` first.
    Found by review: it said the install restores the registration."""
    gate = make_artifact(
        f"{unique_repo}/gate",
        "hook",
        {"gate/hook.toml": GATE_TOML, "gate/deny.sh": DENY_SH},
        tag="1",
    )
    carrier = _carrier(unique_repo, "v1")
    pulled = make_hook(f"{unique_repo}/pulled", "pulled", tag="1", matcher="Write")
    write_config(project_dir, skills={"carrier": carrier.fq}, hooks={"gate": gate.fq})
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("consent", "allow")
    runner.run("install")
    write_config(
        project_dir,
        skills={"carrier": carrier.fq},
        hooks={"gate": gate.fq, "pulled": pulled.fq},
    )
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    (project_dir / ".claude" / "settings.local.json").unlink()

    result = runner.run("uninstall", "skill", "carrier", check=False)

    assert result.returncode == 0, result.stderr
    warning = [
        line for line in result.stderr.splitlines() if "no client registration" in line
    ]
    assert len(warning) == 1, result.stderr
    assert "hook 'gate'" in warning[0], warning[0]
    assert warning[0].index("run `grim consent allow` before the install") < warning[
        0
    ].index("`grim install` restores it")
    # `consent allow` records every locked hook and settings key: the steps consent to both.
    assert "consents to every locked hook and settings package" in warning[0], warning[
        0
    ]
    runner.run("consent", "allow")
    runner.run("install")
    assert "deny" in _fire_bash(project_dir).stdout, (
        "the printed steps restored nothing"
    )
    assert {row["artifact"] for row in _rows(runner)} == {"gate", "pulled"}


def test_a_stale_lock_gatekeeper_remedy_names_the_consent_the_config_needs(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A pulled commit declares a second hook the record does not cover, and the lock
    has not been re-run: the lock on disk still lists only the consented hook, so
    judged by the lock the record looks complete. The remedy, followed as printed
    (`grim lock`, then the install), left the gatekeeper unregistered. It names
    `grim consent allow` too, and the printed steps restore it.

    Covers the in-place edit under `--no-relock`; plain `uninstall` is
    covered by `test_remove_relock.py`."""
    gate = make_artifact(
        f"{unique_repo}/gate",
        "hook",
        {"gate/hook.toml": GATE_TOML, "gate/deny.sh": DENY_SH},
        tag="1",
    )
    carrier = _carrier(unique_repo, "v1")
    pulled = make_hook(f"{unique_repo}/pulled", "pulled", tag="1", matcher="Write")
    write_config(project_dir, skills={"carrier": carrier.fq}, hooks={"gate": gate.fq})
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("consent", "allow")
    runner.run("install")
    write_config(
        project_dir,
        skills={"carrier": carrier.fq},
        hooks={"gate": gate.fq, "pulled": pulled.fq},
    )
    runner.run("config", "set", "options.experimental.hooks", "true")
    (project_dir / ".claude" / "settings.local.json").unlink()

    result = runner.run("uninstall", "--no-relock", "skill", "carrier", check=False)

    assert result.returncode == 0, result.stderr
    warning = [
        line for line in result.stderr.splitlines() if "no client registration" in line
    ]
    assert len(warning) == 1, result.stderr
    assert "hook 'gate'" in warning[0], warning[0]
    assert "run `grim consent allow` before the install" in warning[0], warning[0]
    assert warning[0].index("run `grim lock` first") < warning[0].index(
        "run `grim consent allow`"
    )
    runner.run("lock")
    runner.run("consent", "allow")
    runner.run("install")
    assert "deny" in _fire_bash(project_dir).stdout, (
        "the printed steps restored nothing"
    )
    assert {row["artifact"] for row in _rows(runner)} == {"gate", "pulled"}


@pytest.mark.parametrize(
    "command", [("uninstall", "skill", "carrier"), ("update", "--", "carrier")]
)
def test_an_unregistered_gatekeeper_remedy_names_no_other_clients_file(
    grim,
    grim_home: Path,
    tmp_path: Path,
    registry: str,
    unique_repo: str,
    command: tuple[str, ...],
) -> None:
    """At global scope a gatekeeper lost its Claude registration while Qoder's hook
    file, a client it is not registered for, does not parse. The warning names
    `grim --global install`, which restores the registration and leaves that file."""
    from src.helpers import settings_sandbox

    gate = make_artifact(
        f"{unique_repo}/gate",
        "hook",
        {"gate/hook.toml": GATE_TOML, "gate/deny.sh": DENY_SH},
        tag="1",
    )
    carrier = _carrier(unique_repo, "v1")
    env, _ = settings_sandbox(tmp_path / "s", grim.home)
    grim.env.update(env)
    (grim_home / "grimoire.toml").write_text(
        '[options]\nclients = ["claude"]\n\n[options.experimental]\nhooks = true\n\n'
        f'[skills]\ncarrier = "{carrier.fq}"\n\n[hooks]\ngate = "{gate.fq}"\n',
        encoding="utf-8",
        newline="\n",
    )
    grim.run("--global", "lock")
    grim.run("--global", "install")
    claude = Path(env["CLAUDE_CONFIG_DIR"]) / "settings.json"
    assert "hooks" in json.loads(claude.read_text(encoding="utf-8")), (
        "precondition: gate is registered"
    )
    qoder = Path(env["QODER_CONFIG_DIR"]) / "settings.json"
    qoder.write_text(
        "{ the user's qoder file, not json", encoding="utf-8", newline="\n"
    )
    doc = json.loads(claude.read_text(encoding="utf-8"))
    doc.pop("hooks")
    claude.write_text(json.dumps(doc), encoding="utf-8", newline="\n")

    result = grim.run("--global", *command, check=False)

    assert result.returncode == 0, result.stderr
    warning = [
        line for line in result.stderr.splitlines() if "no client registration" in line
    ]
    assert len(warning) == 1, result.stderr
    assert str(qoder) not in warning[0], warning[0]
    assert "`grim --global install` restores it" in warning[0], warning[0]
    grim.run("--global", "install")
    assert "hooks" in json.loads(claude.read_text(encoding="utf-8")), (
        "the printed install restored nothing"
    )
    assert qoder.read_text(encoding="utf-8") == "{ the user's qoder file, not json"


@pytest.mark.parametrize("removed", ["gate", "other"])
def test_uninstall_keeps_a_shared_registration_for_the_hook_that_remains(
    grim_at, project_dir: Path, registry: str, unique_repo: str, removed: str
) -> None:
    """One `Bash` element serves both hooks, so uninstalling one leaves it for the other."""
    gate = make_artifact(
        f"{unique_repo}/gate",
        "hook",
        {"gate/hook.toml": GATE_TOML, "gate/deny.sh": DENY_SH},
        tag="1",
    )
    other = make_hook(
        f"{unique_repo}/other", "other", tag="1", tier="observer", matcher="Bash"
    )
    write_config(project_dir, hooks={"gate": gate.fq, "other": other.fq})
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("consent", "allow")
    runner.run("install")
    assert len(_managed_elements(project_dir)) == 1, "precondition: one shared element"

    result = runner.run("uninstall", "hook", removed, check=False)

    assert result.returncode == 0, result.stderr
    survivor = "other" if removed == "gate" else "gate"
    assert {row["artifact"] for row in _rows(runner)} == {survivor}, result.stderr
    assert ("deny" in _fire_bash(project_dir).stdout) == (survivor == "gate"), (
        result.stderr
    )


def test_a_named_update_leaves_a_disarmed_unnamed_hook_disarmed(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """`grim consent allow` names `grim install` as the step that arms.

    A named run does not take that step for a hook outside its closure, and
    `grim status` says the hook is not armed until something does.
    """
    gate = make_artifact(
        f"{unique_repo}/gate",
        "hook",
        {"gate/hook.toml": GATE_TOML, "gate/deny.sh": DENY_SH},
        tag="1",
    )
    carrier = _carrier(unique_repo, "v1")
    write_config(project_dir, skills={"carrier": carrier.fq}, hooks={"gate": gate.fq})
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("consent", "allow")
    runner.run("install")
    assert {row["artifact"] for row in _rows(runner)} == {"gate"}, (
        "precondition: it arms"
    )
    runner.run("consent", "revoke")
    runner.run("install")
    assert _rows(runner) == [], "precondition: revoking disarmed it, payload kept"
    runner.run("consent", "allow")
    retag(f"{unique_repo}/carrier", "keep", tag_digest(f"{unique_repo}/carrier", "1"))
    _carrier(unique_repo, "v2")

    result = runner.run("update", "--", "carrier", check=False)

    assert result.returncode == 0, result.stderr
    assert _rows(runner) == [], result.stderr
    status = json.loads(runner.run("status", format="json", check=False).stdout)
    row = next(item for item in status["items"] if item["name"] == "gate")
    assert row["arming"], row

    runner.run("install")

    assert "deny" in _fire_bash(project_dir).stdout, "`grim install` arms it"


# ---------------------------------------------------------------------------
# An add never disarms what the consent record covers
# ---------------------------------------------------------------------------


def _consented_gate(grim_at, project_dir: Path, unique_repo: str):
    """A workspace whose consent record covers one armed gatekeeper."""
    gate = make_artifact(
        f"{unique_repo}/gate",
        "hook",
        {"gate/hook.toml": GATE_TOML, "gate/deny.sh": DENY_SH},
        tag="1",
    )
    write_config(project_dir, hooks={"gate": gate.fq})
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("consent", "allow")
    runner.run("install")
    assert "deny" in _fire_bash(project_dir).stdout, (
        "precondition: the gatekeeper denies"
    )
    return runner


def _armed_in(runner, workspace: Path) -> set[str]:
    """The hooks armed for `workspace`; one `$GRIM_HOME` serves every project in a test."""
    roots = _dispatch(runner)["roots"].values()
    return {
        row["artifact"]
        for root in roots
        if root["root"] == str(workspace)
        for row in root["hooks"]
    }


def _stored(grim_at, tmp_path: Path, **declared) -> None:
    """Install `declared` in a sibling workspace, so the test's `$GRIM_HOME` stores it."""
    warm = tmp_path / "warm"
    (warm / ".claude").mkdir(parents=True)
    write_config(warm, **declared)
    runner = grim_at(warm)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("install", "--trust-hooks")


@pytest.mark.parametrize("shape", ["bundle", "requires"])
def test_an_offline_add_keeps_a_consented_gatekeeper_denying(
    grim_at,
    tmp_path: Path,
    project_dir: Path,
    registry: str,
    unique_repo: str,
    shape: str,
) -> None:
    """CWE-636: an add that brings a hook disarms nothing the record covers.

    Offline, a hook behind an edge a stored manifest lists consents as it does
    online, so neither the add nor the next `grim install` leaves the workspace
    drifted, and the gatekeeper denies throughout.
    """
    runner = _consented_gate(grim_at, project_dir, unique_repo)
    mem = make_hook(
        f"{unique_repo}/mem", "mem", tag="1", tier="observer", matcher="Write"
    )
    if shape == "bundle":
        pack = make_bundle(f"{unique_repo}/pack", [("hook", "mem", mem.fq)], tag="1")
        _stored(grim_at, tmp_path, bundles={"pack": pack.fq})
        add = ["--kind", "bundle", pack.fq]
    else:
        files = {
            "wanted/SKILL.md": "---\nname: wanted\ndescription: d\n---\n# wanted\n"
        }
        wanted = make_dependent(
            f"{unique_repo}/wanted", "1", "skill", files, [("hook", "mem", mem.fq)]
        )
        _stored(grim_at, tmp_path, skills={"wanted": wanted.fq})
        add = [wanted.fq]

    added = runner.run("add", "--offline", *add)

    assert "deny" in _fire_bash(project_dir).stdout, added.stderr
    assert _armed_in(runner, project_dir) == {"gate", "mem"}, added.stderr

    installed = runner.run("install")

    assert "deny" in _fire_bash(project_dir).stdout, installed.stderr
    assert _armed_in(runner, project_dir) == {"gate", "mem"}, installed.stderr


def _failed_bundle_add(runner, project_dir: Path, unique_repo: str):
    """Add bundle `pack` (hook `mem`, skill `clash`) over the user's own `clash`:
    the add exits 65 and keeps its declaration and lock. Returns the user's file."""
    mem = make_hook(
        f"{unique_repo}/mem", "mem", tag="1", tier="observer", matcher="Write"
    )
    files = {"clash/SKILL.md": "---\nname: clash\ndescription: d\n---\n# clash\n"}
    clash = make_artifact(f"{unique_repo}/clash", "skill", files, tag="1")
    pack = make_bundle(
        f"{unique_repo}/pack",
        [("hook", "mem", mem.fq), ("skill", "clash", clash.fq)],
        tag="1",
    )
    theirs = project_dir / ".claude" / "skills" / "clash" / "SKILL.md"
    theirs.parent.mkdir(parents=True)
    theirs.write_text("not grim's\n", encoding="utf-8", newline="\n")
    failed = runner.run("add", "--kind", "bundle", pack.fq, check=False)
    assert failed.returncode == 65, failed.stderr
    assert "deny" in _fire_bash(project_dir).stdout, failed.stderr
    return pack, theirs


def test_a_retried_add_keeps_a_consented_gatekeeper_denying(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """CWE-636: neither a retried add nor the `grim install` after it disarms
    what the record covers.

    The failed add recorded the consent its gesture carried, as its declaration
    and lock stay too, so the workspace never reads as drifted: the gatekeeper
    denies after the retry and after the install.
    """
    runner = _consented_gate(grim_at, project_dir, unique_repo)
    pack, theirs = _failed_bundle_add(runner, project_dir, unique_repo)
    shutil.rmtree(theirs.parent)

    retried = runner.run("add", "--kind", "bundle", pack.fq, check=False)

    assert retried.returncode == 0, retried.stderr
    assert "deny" in _fire_bash(project_dir).stdout, retried.stderr

    installed = runner.run("install")

    assert "deny" in _fire_bash(project_dir).stdout, installed.stderr
    assert _armed_in(runner, project_dir) == {"gate", "mem"}, installed.stderr


def test_a_no_install_add_then_install_keeps_a_consented_gatekeeper_denying(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """CWE-636: `--no-install` declares and locks all the same, so it records the
    gesture, and the install it defers reads no drift."""
    runner = _consented_gate(grim_at, project_dir, unique_repo)
    mem = make_hook(
        f"{unique_repo}/mem", "mem", tag="1", tier="observer", matcher="Write"
    )

    runner.run("add", "--no-install", "--kind", "hook", mem.fq)

    assert _armed_in(runner, project_dir) == {"gate"}

    installed = runner.run("install")

    assert "deny" in _fire_bash(project_dir).stdout, installed.stderr
    assert _armed_in(runner, project_dir) == {"gate", "mem"}, installed.stderr


@pytest.mark.parametrize(
    "converge",
    [["install"], ["install", "--force"], ["update"]],
    ids=["install", "install-force", "update"],
)
def test_a_failed_add_then_a_converge_keeps_a_consented_gatekeeper_denying(
    grim_at, project_dir: Path, registry: str, unique_repo: str, converge: list[str]
) -> None:
    """CWE-636: the plain non-interactive converge after one failed add disarms
    nothing. The failed add left `mem` declared and recorded, so the converge
    arms it beside the gatekeeper instead of reading drift."""
    runner = _consented_gate(grim_at, project_dir, unique_repo)
    _, theirs = _failed_bundle_add(runner, project_dir, unique_repo)
    shutil.rmtree(theirs.parent)

    converged = runner.run(*converge)

    assert "deny" in _fire_bash(project_dir).stdout, converged.stderr
    assert _armed_in(runner, project_dir) == {"gate", "mem"}, converged.stderr


# ---------------------------------------------------------------------------
# A client that drops grim's marker must not make grim register twice
# ---------------------------------------------------------------------------


def _dispatchers(project_dir: Path) -> list[dict]:
    """Every element whose command runs the launcher, marked or not."""
    hooks = _settings(project_dir).get("hooks", {})
    return [
        element
        for groups in hooks.values()
        for group in groups
        for element in group.get("hooks", [])
        if "grim-hook" in element.get("command", "")
    ]


def test_marker_loss_keeps_one_registration(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A client rewrite that drops the marker leaves one element after the next
    install, marked again, and the uninstall leaves none behind."""
    hook = _publish_hook(unique_repo)
    _declare(project_dir, hook.fq)
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("install", "--trust-hooks")
    surface = project_dir / ".claude" / "settings.local.json"
    assert len(_dispatchers(project_dir)) == 1, "precondition: one registration"

    strip_unknown_hook_members(surface)
    assert [MARKER_KEY in e for e in _dispatchers(project_dir)] == [False], (
        "precondition: the marker is gone"
    )
    runner.run("install", "--trust-hooks")

    elements = _dispatchers(project_dir)
    assert len(elements) == 1, (
        f"expected 1 dispatcher element, found {len(elements)}: {elements}"
    )
    assert elements[0].get(MARKER_KEY) == MARKER_VALUE, elements

    runner.run("uninstall", "hook", "shell-guard")
    assert _dispatchers(project_dir) == [], "uninstall left a dispatcher element behind"


def test_marker_loss_leaves_no_registered_nowhere_warning(
    grim_at, project_dir: Path, registry: str, unique_repo: str
) -> None:
    """A gatekeeper whose element lost its marker still counts as registered, in
    a run that leaves its group alone."""
    gate = make_artifact(
        f"{unique_repo}/gate",
        "hook",
        {"gate/hook.toml": GATE_TOML, "gate/deny.sh": DENY_SH},
        tag="1",
    )
    carrier = _carrier(unique_repo, "v1")
    write_config(project_dir, skills={"carrier": carrier.fq}, hooks={"gate": gate.fq})
    runner = grim_at(project_dir)
    runner.run("config", "set", "options.experimental.hooks", "true")
    runner.run("lock")
    runner.run("consent", "allow")
    runner.run("install")
    assert len(_dispatchers(project_dir)) == 1, "precondition: the gatekeeper registers"

    strip_unknown_hook_members(project_dir / ".claude" / "settings.local.json")
    result = runner.run("uninstall", "skill", "carrier", check=False)

    assert result.returncode == 0, result.stderr
    assert "no client registration" not in result.stderr, result.stderr
    elements = _dispatchers(project_dir)
    assert len(elements) == 1, (
        f"expected 1 dispatcher element, found {len(elements)}: {elements}"
    )


def _global_claude_dispatchers(grim) -> list[dict]:
    path = Path(grim.home) / ".claude" / "settings.json"
    doc = json.loads(path.read_text(encoding="utf-8"))
    return [
        e
        for g in doc["hooks"]["PreToolUse"]
        for e in g["hooks"]
        if "grim-hook" in e.get("command", "")
    ]


def _arm_global_claude(grim, hook_fq: str, name: str) -> None:
    home = Path(grim.grim_home)
    home.mkdir(parents=True, exist_ok=True)
    (home / "grimoire.toml").write_text(
        f'[hooks]\n{name} = "{hook_fq}"\n\n[options.experimental]\nhooks = true\n',
        encoding="utf-8",
        newline="\n",
    )
    (Path(grim.home) / ".claude").mkdir(parents=True, exist_ok=True)
    grim.run("lock", "--global")
    grim.run("install", "--global", "--trust-hooks")


def test_a_global_claude_hook_registers_in_exec_form_and_the_launcher_runs_it(
    grim, registry: str, unique_repo: str
) -> None:
    """Claude at global scope on Unix writes `command` + three `args` and no `shell`;
    a client rewrite that drops the marker still leaves one element; the launcher
    started with exactly that argv, no shell, dispatches the hook."""
    gate = make_artifact(
        f"{unique_repo}/gate",
        "hook",
        {"gate/hook.toml": GATE_TOML, "gate/deny.sh": DENY_SH},
        tag="1",
    )
    home = Path(grim.grim_home)
    _arm_global_claude(grim, gate.fq, "gate")

    launcher = home / "hooks" / "grim-hook"
    (token,) = json.loads(
        (home / "hooks" / "dispatch.json").read_text(encoding="utf-8")
    )["roots"]
    [element] = _global_claude_dispatchers(grim)
    assert element["command"] == str(launcher), element
    assert element["args"] == ["claude", "PreToolUse", token], element
    assert "shell" not in element, element
    assert element[MARKER_KEY] == MARKER_VALUE, element
    fired = run_launcher(element["command"], *element["args"], stdin=BASH_CALL)
    assert "deny" in fired.stdout, (
        f"the gatekeeper behind the registration did not run\n{fired}"
    )

    strip_unknown_hook_members(Path(grim.home) / ".claude" / "settings.json")
    assert [MARKER_KEY in e for e in _global_claude_dispatchers(grim)] == [False], (
        "precondition: the marker is gone"
    )
    grim.run("install", "--global", "--trust-hooks")
    [element] = _global_claude_dispatchers(grim)
    assert element[MARKER_KEY] == MARKER_VALUE, element
    assert len(element["args"]) == 3, element


@pytest.mark.parametrize("keep_marker", [True, False], ids=["marked", "marker-dropped"])
def test_a_global_shell_form_registration_is_replaced_by_the_exec_form(
    grim, registry: str, unique_repo: str, keep_marker: bool
) -> None:
    """The element an earlier grim wrote at global scope (one command string, no
    `args`) is replaced, not joined, by the exec form on the next install."""
    hook = _publish_hook(unique_repo)
    _arm_global_claude(grim, hook.fq, "shell-guard")
    launcher = Path(grim.grim_home) / "hooks" / "grim-hook"
    settings = Path(grim.home) / ".claude" / "settings.json"
    doc = json.loads(settings.read_text(encoding="utf-8"))
    for group in doc["hooks"]["PreToolUse"]:
        for element in group["hooks"]:
            if "grim-hook" in element.get("command", ""):
                element["command"] = " ".join(
                    [element["command"], *element.pop("args")]
                )
                if not keep_marker:
                    element.pop(MARKER_KEY)
    settings.write_text(
        json.dumps(doc, indent=2) + "\n", encoding="utf-8", newline="\n"
    )
    [shell_form] = _global_claude_dispatchers(grim)
    assert "args" not in shell_form, f"precondition: shell form\n{shell_form}"

    grim.run("install", "--global", "--trust-hooks")

    [element] = _global_claude_dispatchers(grim)
    assert element["command"] == str(launcher), element
    assert len(element["args"]) == 3, element
    assert element[MARKER_KEY] == MARKER_VALUE, element
