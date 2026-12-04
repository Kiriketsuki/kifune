"""Score an already-built kifune CLI against the registered stats task."""

import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from threading import Thread


class BoatFixture(BaseHTTPRequestHandler):
    """Serve only checked-in example responses, bound to loopback."""

    def do_GET(self):
        name = {"/limits": "limits.json", "/me": "me.json"}.get(self.path)
        if name is None:
            self.send_error(404)
            return
        fixtures = Path(__file__).resolve().parents[2] / "tests" / "fixtures" / "boat"
        payload = (fixtures / name).read_bytes()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        try:
            self.wfile.write(payload)
        except (ConnectionAbortedError, ConnectionResetError, BrokenPipeError):
            # The client can close a request when its own deadline expires.
            pass

    def log_message(self, *_):
        pass


def event(install, sandbox, cost):
    return json.dumps({
        "v": 1, "install_id": install, "at": 1793581800, "tz_offset_min": 480,
        "kind": "down", "sandbox_id": sandbox, "repo": "octo-user/sample-repo",
        "reason": "user", "cost_micros": cost, "cost_source": "usage",
        "lifetime_secs": 60, "idle_secs": 5,
    }) + "\n"


def score(binary, home, boat_url):
    env = {
        key: val for key, val in os.environ.items()
        if not key.upper().startswith(("KIFUNE_", "BOAT_", "XDG_"))
        and not key.upper().endswith("_PROXY")
    }
    env["KIFUNE_HOME"] = str(home)
    env["PATH"] = str(home)
    env["COMPUTERNAME"] = "example-local"
    env["HOSTNAME"] = "example-local"
    env["KIFUNE_API_BASE"] = boat_url
    env["KIFUNE_BOAT_API_KEY"] = "synthetic-key"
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
        for _ in range(3):
            result = run("stats", "--json", *args)
            value = json.loads(result.stdout) if result.returncode == 0 else {}
            plan = value.get("plan", {})
            if plan.get("status") != "unavailable" or "timeout" not in plan.get("reason", ""):
                break
        value.pop("generated_at", None)
        return value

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
    results = {
        "help": "--no-peers" in run("--help").stdout,
        "duplicate": duplicate.returncode == 2 and "--no-peers" in duplicate_error
        and ("once" in duplicate_error or "duplicate" in duplicate_error),
        "export_conflict": conflict.returncode == 2 and "--no-peers" in conflict_error
        and "--export" in conflict_error,
        "offline_local_equivalence": bool(local) and isolated == local,
        "default_cache": bool(cached.get("peers")) and cached != local,
        "independent_plan": online == local_online and unchanged_cache
        and local_online.get("plan", {}).get("status") == "live",
        "local_card": bool(actual) and without_flag.returncode == 0 and actual == card.read_bytes(),
    }
    observations = {
        "default_offline_totals": cached.get("totals"),
        "default_offline_peers": cached.get("peers"),
        "no_peers_offline_totals": isolated.get("totals"),
        "no_peers_offline_peers": isolated.get("peers"),
        "no_peers_plan": online.get("plan", {}).get("status"),
        "duplicate_error": duplicate_error,
        "export_error": conflict_error,
    }
    if "--bundle" in sys.argv[2:]:
        return {"scores": results, "observations": observations}
    if "--observations" in sys.argv[2:]:
        return observations
    return results


if __name__ == "__main__":
    with ThreadingHTTPServer(("127.0.0.1", 0), BoatFixture) as boat:
        worker = Thread(target=boat.serve_forever, daemon=True)
        worker.start()
        try:
            with tempfile.TemporaryDirectory(prefix="kifune-ablation-") as tmp:
                url = f"http://127.0.0.1:{boat.server_port}"
                result = score(Path(sys.argv[1]).resolve(strict=True), Path(tmp), url)
        finally:
            boat.shutdown()
            worker.join()
    print(json.dumps(result, indent=2))
