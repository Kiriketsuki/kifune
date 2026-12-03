"""Score an already-built kifune CLI against the registered stats task."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def event(install, sandbox, cost):
    return json.dumps({
        "v": 1, "install_id": install, "at": 1793581800, "tz_offset_min": 480,
        "kind": "down", "sandbox_id": sandbox, "repo": "octo-user/sample-repo",
        "reason": "user", "cost_micros": cost, "cost_source": "usage",
        "lifetime_secs": 60, "idle_secs": 5,
    }) + "\n"


def score(binary, home):
    env = {
        key: val for key, val in os.environ.items()
        if not key.upper().startswith(("KIFUNE_", "BOAT_", "XDG_"))
    }
    env["KIFUNE_HOME"] = str(home)
    env["PATH"] = str(home)
    (home / "peers").mkdir()
    config = home / "config.json"
    config.write_text(json.dumps({
        "version": 2, "allowed_owners": ["octo-user"], "github_user": "octo-user",
        "peers": ["example.invalid"],
    }))
    (home / "events.jsonl").write_text(event("aaaaaaaaaaaaaaaa", "bx_local", 100))
    cache = home / "peers" / "example.invalid.jsonl"
    cache.write_text(event("bbbbbbbbbbbbbbbb", "bx_peer", 200))
    original = cache.read_bytes()

    def run(*args):
        return subprocess.run(
            [str(binary), *args], env=env, cwd=home, capture_output=True,
            text=True, encoding="utf-8", errors="replace", timeout=20,
        )

    def report(*args):
        result = run("stats", "--json", *args)
        return json.loads(result.stdout) if result.returncode == 0 else {}

    flags = "--no-peers", "--offline"
    cached = report("--offline")
    isolated = report(*flags)
    online = report("--no-peers")
    card = home / "card.svg"
    with_flag = run("stats", *flags, "--card", str(card))
    actual = card.read_bytes() if with_flag.returncode == 0 and card.is_file() else b""
    unchanged_cache = cache.read_bytes() == original
    config.write_text(json.dumps({
        "version": 2, "allowed_owners": ["octo-user"], "github_user": "octo-user",
    }))
    local = report("--offline")
    local_online = report()
    without_flag = run("stats", "--offline", "--card", str(card))
    duplicate = run("stats", "--no-peers", "--no-peers")
    conflict = run("stats", "--export", "--no-peers")
    duplicate_error = duplicate.stderr.partition("\n")[0]
    conflict_error = conflict.stderr.partition("\n")[0]
    return {
        "help": "--no-peers" in run("--help").stdout,
        "duplicate": duplicate.returncode == 2 and "--no-peers" in duplicate_error
        and ("once" in duplicate_error or "duplicate" in duplicate_error),
        "export_conflict": conflict.returncode == 2 and "--no-peers" in conflict_error
        and "--export" in conflict_error,
        "offline_local_equivalence": bool(local) and isolated == local,
        "default_cache": bool(cached.get("peers")) and cached != local,
        "independent_plan": bool(local_online) and online == local_online and unchanged_cache,
        "local_card": bool(actual) and without_flag.returncode == 0 and actual == card.read_bytes(),
    }


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="kifune-ablation-") as tmp:
        result = score(Path(sys.argv[1]).resolve(strict=True), Path(tmp))
    print(json.dumps(result, indent=2))
