"""An independent count of every stat in events.jsonl.

It shares no code with the Rust stats module. README.md lists its output,
and the Rust golden test asserts the same values. Run it with
`python tests/fixtures/stats/oracle.py`.
"""

import json
import math
import pathlib

NOW = 1794841200  # 2026-11-16T23:00:00+08:00, the fixed clock of the test.
TZ = 480


def day(at, tz):
    return (at + tz * 60) // 86400


def rank(values, p):
    v = sorted(values)
    return v[max(1, math.ceil(p * len(v) / 100)) - 1] if v else None


def date(d):
    import datetime
    return str(datetime.date(1970, 1, 1) + datetime.timedelta(days=d))


def record(items, lowest):
    """items: (value, at, repo). The earliest line wins a tie."""
    key = (lambda t: (t[0], t[1])) if lowest else (lambda t: (-t[0], t[1]))
    v, at, repo = sorted(items, key=key)[0]
    return [v, date(day(at, TZ)), repo]


def main():
    lines = [json.loads(l) for l in (pathlib.Path(__file__).parent / "events.jsonl").read_text().splitlines()]
    all_ups = [l for l in lines if l["kind"] == "up"]
    refused = [u for u in all_ups if u["failed_step"] == "guard" and u["sandbox_id"] is None]
    ups = [u for u in all_ups if u not in refused]
    downs, dels = {}, {}
    down_rank = lambda l: (l.get("cost_micros") is None, l.get("reason") == "gone", l["at"])
    for l in sorted((l for l in lines if l["kind"] == "down"), key=down_rank):
        downs.setdefault(l["sandbox_id"], l)
    for l in sorted(lines, key=lambda l: l["at"]):
        if l["kind"] == "delegate":
            dels.setdefault(l["sandbox_id"], l)
    links = [u["total_ms"] for u in ups if u["failed_step"] is None]
    jobs = {k: d["last_activity"] - d["first_activity"] for k, d in dels.items()}
    fails = {}
    for u in ups:
        if u["failed_step"]:
            fails[u["failed_step"]] = fails.get(u["failed_step"], 0) + 1
    costed = [d for d in downs.values() if d["cost_micros"] is not None]
    cost = sum(d["cost_micros"] for d in costed)
    by_repo = {}
    for d in costed:
        by_repo[d["repo"]] = by_repo.get(d["repo"], 0) + d["cost_micros"]
    sources = {}
    for d in downs.values():
        sources[d["cost_source"]] = sources.get(d["cost_source"], 0) + 1
    reasons = {}
    for d in downs.values():
        reasons[d["reason"]] = reasons.get(d["reason"], 0) + 1
    idle = [d["idle_secs"] for d in downs.values() if d["reason"] in ("idle", "never_used")]
    days = {}
    punch = [[0] * 24 for _ in range(7)]
    for u in ups:
        s = u["at"] - u["total_ms"] // 1000
        dd = day(s, u["tz_offset_min"])
        days[dd] = days.get(dd, 0) + 1
        punch[(dd + 3) % 7][((s + u["tz_offset_min"] * 60) % 86400) // 3600] += 1
    ds = sorted(days)
    longest = cur = 1
    for a, b in zip(ds, ds[1:]):
        cur = cur + 1 if b == a + 1 else 1
        longest = max(longest, cur)
    today = day(NOW, TZ)
    current = 0
    if ds and ds[-1] in (today, today - 1):
        current = 1
        while current < len(ds) and ds[-1 - current] == ds[-1] - current:
            current += 1
    with_job = [(d["cost_micros"], jobs[k]) for k, d in downs.items()
                if k in jobs and d["cost_micros"] is not None]
    out = {
        "runs": len(ups),
        "refused": len(refused),
        "explicit_runs": sum(1 for l in lines if l["kind"] == "explicit"),
        "cost_sources": sources,
        "sandboxes_with_cost": len(costed),
        "linked": len(links),
        "failures_by_step": fails,
        "sandboxes_deleted": len(downs),
        "sandbox_seconds": sum(d["lifetime_secs"] for d in downs.values()),
        "cost_micros": cost,
        "cost_by_repo": by_repo,
        "link_ms": [rank(links, 50), rank(links, 95), max(links)],
        "job_secs": [len(jobs), rank(list(jobs.values()), 50), rank(list(jobs.values()), 95), max(jobs.values())],
        "fastest_link_ms": record([(u["total_ms"], u["at"] - u["total_ms"] // 1000, u["repo"])
                                   for u in ups if u["failed_step"] is None], True),
        "longest_job_secs": record([(jobs[k], d["at"], d["repo"]) for k, d in downs.items() if k in jobs], False),
        "cheapest_micros": record([(d["cost_micros"], d["at"], d["repo"]) for d in costed], True),
        "priciest_micros": record([(d["cost_micros"], d["at"], d["repo"]) for d in costed], False),
        "by_reason": reasons,
        "median_idle_secs": rank(idle, 50),
        "relief_secs": sum(jobs.values()),
        "cost_per_sandbox": round(cost / len(costed)),
        "cost_per_job_minute": round(sum(c for c, _ in with_job) * 60 / sum(j for _, j in with_job)),
        "active_days": len(ds),
        "streak_current_longest": [current, longest],
        "busiest_day": [date(k) for k, _ in [max(days.items(), key=lambda kv: (kv[1], -kv[0]))]]
        + [max(days.values())],
        "punch_sum": sum(map(sum, punch)),
        "punch_nonzero": {f"{w},{h}": n for w, row in enumerate(punch) for h, n in enumerate(row) if n},
    }
    print(json.dumps(out, indent=1, sort_keys=True))


if __name__ == "__main__":
    main()
