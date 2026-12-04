"""Exercise an extracted helper with synthetic data and isolated identities."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


helper, exporter = (str(Path(arg).resolve(strict=True)) for arg in sys.argv[1:])

with tempfile.TemporaryDirectory(prefix="kifune-peer-smoke-") as directory:
    root = Path(directory)
    server, client, stranger = (root / name for name in ("server", "client", "stranger"))
    allowlist = root / "allow.json"
    requests = root / "requests"
    env = {**os.environ, "KIFUNE_SMOKE_REQUESTS": str(requests)}

    def run(command, profile, data=None, *, check=True):
        return subprocess.run(
            [helper, command, str(profile)],
            input=data,
            capture_output=True,
            text=True,
            timeout=20,
            check=check,
        )

    def count():
        return requests.read_text().count("export") if requests.exists() else 0

    def allow(keys):
        temporary = root / "allow.next"
        temporary.write_text(json.dumps([{"key": key} for key in keys]), encoding="utf-8")
        temporary.replace(allowlist)

    destination = json.loads(run("identity", server).stdout)
    identity = json.loads(run("identity", client).stdout)
    run("identity", stranger)
    assert count() == 0
    address = json.dumps(destination["address"])

    for expected in (1, 2):
        allow([identity["key"]])
        listener = subprocess.Popen(
            [helper, "serve", str(server), str(allowlist), exporter],
            env=env,
            stdin=subprocess.DEVNULL,
        )
        try:
            time.sleep(2)
            assert listener.poll() is None, "listener exited during startup"
            assert count() == expected - 1, "idle listener read stats"
            assert run("fetch", client, address).stdout.strip() == '{"synthetic":true}'
            assert count() == expected, "explicit fetch did not produce one export"
            if expected == 1:
                assert run("fetch", stranger, address, check=False).returncode != 0
                allow([])
                assert run("fetch", client, address, check=False).returncode != 0
                assert count() == expected, "unauthorized fetch triggered an export"
        finally:
            listener.terminate()
            listener.wait(timeout=10)

    assert json.loads(run("identity", server).stdout) == destination
    print("Verified idle, explicit fetch, unknown key, revocation and restart")
