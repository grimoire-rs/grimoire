"""A hook armed on a client's own event runs there and answers in the client's shape."""

from __future__ import annotations

import json
import os
from pathlib import Path

import pytest

from src.hook_launcher import run_launcher
from src.stdio_drivers import ROOT
from src.stdio_drivers import entry as _entry
from src.stdio_drivers import payload as _payload
from src.stdio_drivers import write_table as _write_table

pytestmark = pytest.mark.skipif(
    os.name == "nt",
    reason="the payload fixtures are POSIX shell scripts (v1 launcher scope)",
)

PROMPT = json.dumps(
    {
        "hook_event_name": "UserPromptSubmit",
        "prompt": "hi",
        "cwd": "/repo",
        "session_id": "s-1",
    }
)
BLOCK = json.dumps({"vendor": {"claude": {"decision": "block", "reason": "no"}}})


@pytest.fixture(autouse=True)
def _installed_launcher(launcher: Path) -> Path:
    return launcher


def _fire(grim, event: str, *, client: str = "claude"):
    launcher = Path(grim.grim_home) / "hooks" / "grim-hook"
    return run_launcher(launcher, client, event, ROOT, stdin=PROMPT)


def test_a_native_event_gatekeeper_answers_with_its_vendor_object(
    grim, grim_home, tmp_path
):
    handler, marker, payload_dir = _payload(tmp_path, "prompt", BLOCK)
    _write_table(
        grim_home,
        [
            _entry(
                id="prompt",
                handler=handler,
                payload_dir=payload_dir,
                event="UserPromptSubmit",
                tier="gatekeeper",
                matcher=None,
            )
        ],
    )

    result = _fire(grim, "UserPromptSubmit")

    assert result.returncode == 0, result.stderr
    assert json.loads(result.stdout) == {"decision": "block", "reason": "no"}
    envelope = json.loads(marker.read_text(encoding="utf-8"))
    assert envelope["event"] == envelope["native_event"] == "UserPromptSubmit"


def test_a_native_event_hook_stays_silent_at_other_events_and_clients(
    grim, grim_home, tmp_path
):
    handler, marker, payload_dir = _payload(tmp_path, "prompt", BLOCK)
    _write_table(
        grim_home,
        [
            _entry(
                id="prompt",
                handler=handler,
                payload_dir=payload_dir,
                event="UserPromptSubmit",
                tier="gatekeeper",
                matcher=None,
            )
        ],
    )

    for event, client in (("PreToolUse", "claude"), ("UserPromptSubmit", "codex")):
        result = _fire(grim, event, client=client)
        assert result.returncode == 0, result.stderr
        assert result.stdout == ""
    assert not marker.exists()
