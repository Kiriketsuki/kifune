"""Writes events.jsonl, the fixed 200-line stats fixture.

Run it from the repo root with `python tests/fixtures/stats/generate.py`.
The rules below are the source of truth for README.md. Every value there
follows from these rules by hand arithmetic.
"""

import json
import pathlib

INSTALL = "0123456789abcdef"
TZ = 480  # UTC+08:00 on every line.
DAY0 = 20759  # 2026-11-02, a Monday, as a local day number.
HOURS = [9, 11, 14, 16, 21]
REPOS = ["octo-user/sample-repo", "octo-user/other-repo", "octo-org/tool-repo"]
REASONS = ["user"] * 5 + ["idle"] * 3 + ["ttl", "never_used"]
GUARD = {5, 23}
ROLLBACK = {11: "clone", 41: "clone", 17: "serve", 59: "serve"}


def day_off(k):
    """Five runs a day over days 0..8 and 10..14. Day 9 has none. Run 69
    moves to day 3, so day 3 has six runs."""
    if k == 69:
        return 3
    d = k // 5
    return d if d < 9 else d + 1


def start(k):
    local = (DAY0 + day_off(k)) * 86400 + HOURS[k % 5] * 3600 + (7 * k % 60) * 60
    return local - TZ * 60


def sid(k):
    return f"bx_fix{k:05d}"


def line(at, body):
    return {"v": 1, "install_id": INSTALL, "at": at, "tz_offset_min": TZ, **body}


def run_lines(k):
    s = start(k)
    failed = "guard" if k in GUARD else ROLLBACK.get(k)
    total = 1000 * (k % 7 + 1) if failed else 30000 + (k % 8) * 2500 + (k % 3) * 100
    half = total // 2
    up = {
        "kind": "up",
        "sandbox_id": None if k in GUARD else sid(k),
        "repo": REPOS[k % 3],
        "git_ref": None,
        "sandbox_type": "default",
        "steps": [{"step": "create", "ms": half}, {"step": "link", "ms": total - half}],
        "total_ms": total,
        "failed_step": failed,
    }
    out = [line(s + total // 1000, up)]
    if k in GUARD:
        return out
    if failed:
        down = {"kind": "down", "sandbox_id": sid(k), "repo": REPOS[k % 3],
                "reason": "rollback", "cost_micros": 300, "cost_source": "usage",
                "lifetime_secs": 30, "idle_secs": 30}
        return out + [line(s + 30, down)]
    reason = REASONS[k % 10]
    life = 600 + 60 * (k % 5)
    end = s + life
    if reason != "never_used":
        first = s + 60
        job = 120 * (k % 6 + 1)
        out.append(line(end, {"kind": "delegate", "sandbox_id": sid(k), "repo": REPOS[k % 3],
                              "first_activity": first, "last_activity": first + job}))
    idle = 600 + k if reason in ("idle", "never_used") else 30
    # Every seventh sandbox has only the list cost. Run 63 has no cost.
    source = "none" if k == 63 else ("list" if k % 7 == 0 else "usage")
    cost = None if source == "none" else 10 * life + k
    out.append(line(end, {"kind": "down", "sandbox_id": sid(k), "repo": REPOS[k % 3],
                          "reason": reason, "cost_micros": cost, "cost_source": source,
                          "lifetime_secs": life, "idle_secs": idle}))
    return out


def extra_lines():
    """Two retried downs that the reader must ignore, and two untracked
    sandboxes that the reaper deleted."""
    out = []
    for k in (0, 1):
        at = start(k) + 600 + 60 * (k % 5) + 5
        out.append(line(at, {"kind": "down", "sandbox_id": sid(k), "repo": None,
                             "reason": "user", "cost_micros": 999999,
                             "cost_source": "usage", "lifetime_secs": 9999,
                             "idle_secs": 1}))
    for n in (1, 2):
        at = (DAY0 + 7) * 86400 + 12 * 3600 + n * 60 - TZ * 60
        out.append(line(at, {"kind": "down", "sandbox_id": f"bx_orph000{n}",
                             "repo": "octo-user/sample-repo", "reason": "untracked",
                             "cost_micros": 5000, "cost_source": "usage",
                             "lifetime_secs": 900, "idle_secs": 900}))
    return out


def main():
    lines = [l for k in range(70) for l in run_lines(k)] + extra_lines()
    lines.sort(key=lambda l: l["at"])
    assert len(lines) == 200, len(lines)
    text = "".join(json.dumps(l, separators=(",", ":")) + "\n" for l in lines)
    here = pathlib.Path(__file__).parent
    (here / "events.jsonl").write_bytes(text.encode())


if __name__ == "__main__":
    main()
