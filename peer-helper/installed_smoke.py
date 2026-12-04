"""Run two isolated installs from the executable extracted by release CI."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time


binary, counter = (Path(arg).resolve(strict=True) for arg in sys.argv[1:])
suffix = binary.suffix
fixture = Path(__file__).resolve().parent.parent / "tests/fixtures/stats/events.jsonl"
event = json.loads(fixture.read_text(encoding="utf-8").splitlines()[0])


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


class Install:
    def __init__(self, root, alias, install_id):
        self.profile = root / alias / "profile with spaces"
        self.profile.mkdir(parents=True)
        self.exe = self.profile.parent / ("kifune" + suffix)
        self.real = self.profile.parent / ("kifune-real" + suffix)
        shutil.copy2(binary, self.exe)
        self.environment = {**os.environ, "KIFUNE_HOME": str(self.profile)}
        self.environment.pop("KIFUNE_BOAT_API_KEY", None)
        self.environment["KIFUNE_ALLOWED_OWNERS"] = "[]"
        local_event = {**event, "install_id": install_id}
        (self.profile / "events.jsonl").write_text(json.dumps(local_event) + "\n", encoding="utf-8")
        name = hashlib.sha256(str(self.profile / "stats-peer").encode()).hexdigest()[:24]
        self.label = "com.kifune.stats." + name

    def run(self, *args, invitation=None, ok=True):
        executable = self.real if self.real.exists() else self.exe
        result = subprocess.run(
            [str(executable), *args], input=invitation, text=True, env=self.environment,
            capture_output=True, timeout=55,
        )
        if ok and result.returncode:
            details = result.stderr or (result.stdout if args[0] == "uninstall" else "")
            raise RuntimeError(f"{args!r} failed ({result.returncode}): {details}")
        return result

    def instrument(self):
        self.exe.rename(self.real)
        shutil.copy2(counter, self.exe)

    def count(self):
        path = self.profile / "requests"
        return len(path.read_text().splitlines()) if path.is_file() else 0

    def state(self, offline=False):
        flags = ["--offline"] if offline else []
        report = json.loads(self.run("stats", "--json", "--since", "all", *flags).stdout)
        return report["peers"][0]["state"]

    def registration(self, command):
        if sys.platform == "win32":
            ps = {
                "restart": (
                    f"Stop-ScheduledTask -TaskName '{self.label}'; "
                    f"for ($i=0; $i -lt 50 -and (Get-ScheduledTask -TaskName '{self.label}').State -eq 'Running'; $i++) "
                    "{ Start-Sleep -Milliseconds 100 }; "
                    f"Start-ScheduledTask -TaskName '{self.label}'"
                ),
                "exists": f"if (!(Get-ScheduledTask -TaskName '{self.label}' -ErrorAction SilentlyContinue)) {{ exit 1 }}",
            }
            args = ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command",
                    "$ErrorActionPreference='Stop'; " + ps[command]]
        elif sys.platform == "darwin":
            service = f"gui/{os.getuid()}/{self.label}"
            args = ["launchctl", "kickstart", "-k", service] if command == "restart" else ["launchctl", "print", service]
        else:
            verb = "restart" if command == "restart" else "is-enabled"
            args = ["systemctl", "--user", verb, self.label + ".service"]
        result = subprocess.run(args, env=self.environment, capture_output=True, timeout=25)
        return result.returncode == 0


with tempfile.TemporaryDirectory(prefix="kifune-release-stats-") as directory:
    # Resolve symlinks so the registration names agree with current_exe on macOS.
    root = Path(directory).resolve()
    a = Install(root, "a", "aaaaaaaaaaaaaaaa")
    b = Install(root, "b", "bbbbbbbbbbbbbbbb")
    try:
        invite_a = a.run("stats", "peer", "invite").stdout.strip()
        invite_b = b.run("stats", "peer", "invite").stdout.strip()
        require(not a.registration("exists"), "invite registered a login listener")
        require(a.run("stats", "peer", "pair", "b", invitation=invite_b, ok=False).returncode != 0,
                "pairing succeeded without consent")
        a.run("stats", "peer", "pair", "b", "--enable-listener", invitation=invite_b)
        b.run("stats", "peer", "pair", "a", "--enable-listener", invitation=invite_a)
        require(a.registration("exists") and b.registration("exists"), "login registrations missing")
        # The counter forwards to the actual release binary's export command.
        a.instrument()
        b.instrument()
        time.sleep(5)
        require((a.count(), b.count()) == (0, 0), "pairing or idle caused an export")
        a.run("stats", "--export")
        require(a.state(offline=True) == "missing", "offline fetched without a cache")
        require((a.count(), b.count()) == (0, 0), "export or offline caused a pull")
        require(a.state() == "live" and b.state() == "live", "online peers did not answer")
        require((a.count(), b.count()) == (1, 1), "explicit stats did not produce one request per peer")
        require(a.state(offline=True) == "stale", "offline did not use the cache")
        require((a.count(), b.count()) == (1, 1), "cached offline report caused a pull")
        require(b.registration("restart"), "registered listener could not restart")
        time.sleep(5)
        require((a.count(), b.count()) == (1, 1), "listener restart caused a pull")
        require(a.state() == "live" and b.count() == 2, "listener restart changed its identity")
        b.run("stats", "peer", "revoke", "a")
        require(not b.registration("exists"), "last revocation left a login registration")
        require(a.state() == "stale" and b.count() == 2, "revoked peer did not use last-good cache")
    finally:
        for install in (a, b):
            install.run("uninstall", "--yes")
            require(not install.registration("exists"), "uninstall left a login registration")
            require(not (install.profile / "stats-peer").exists(), "uninstall left peer identity files")
    print("Release archive counts: pairing/idle/export/offline 0, explicit stats 1 per peer, "
          "listener restart 0, explicit fetch after restart 1, revoked access 0")
