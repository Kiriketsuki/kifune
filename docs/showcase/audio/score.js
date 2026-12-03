// Times are seconds on the event clock. Only the numeric projection leaves this parser.
const Harbour = (() => {
  const motifs = {
    guard: ["Bilge block", "wood", 50, [0, 7, 0], 0.8],
    "t3-version": ["Tuning fork", "glass", 69, [0, 2, 7], 0.7],
    create: ["Hull ribs", "wood", 50, [0, 7, 12, 16], 1],
    "wait-ready": ["Buoy swell", "reed", 57, [0, -2, 0, 5], 1.8],
    "install-t3": ["Rigging wheel", "wire", 62, [0, 4, 7, 12, 7], 0.65],
    settings: ["Peg turn", "wood", 69, [4, 2, 0], 0.6],
    serve: ["Fog horn", "reed", 50, [0, 5, 7], 1.5],
    host: ["Horizon call", "flute", 69, [0, 7, 2], 1.15],
    pair: ["Antiphon", "wire", 62, [0, 12, 7, 19], 0.8],
    link: ["Twin bells", "bell", 74, [0, 7, 12, 7], 1.3],
    "probe-repo": ["Sounding line", "glass", 74, [7, 4, 0, -5], 0.7],
    "gh-token": ["Key turn", "wire", 69, [2, 0, 7, 4], 0.6],
    rollback: ["Squall", "storm", 38, [0, -1, -5, -6], 0.75],
    delegate: ["Oar song", "wood", 57, [0, 7, 12, 9, 7, 4], 1.1],
    pass: ["Sunlit third", "bell", 62, [4, 7, 9, 12], 1],
    fail: ["Dark third", "reed", 62, [7, 3, 0, -5], 1],
    cancel: ["Open fifth", "glass", 62, [7, 0], 1.4],
    down: ["Ebb tide", "surf", 62, [12, 7, 2, 0, -12], 1.2],
    refused: ["Closed gate", "wood", 43, [0, 0, -5], 0.7],
    other: ["Lead line", "wire", 62, [0, 7, 2], 1],
  };
  function upper(list, t, key) {
    let lo = 0,
      hi = list.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (key(list[mid]) <= t) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }
  const QUIET_KINDS = ["private_owners", "explicit"];
  function parse(raw) {
    const rows = [];
    let skipped = 0;
    for (const [index, line] of raw.split(/\r?\n/).entries()) {
      if (!line.trim()) continue;
      try {
        const r = JSON.parse(line);
        // `kifune stats --export` starts with a private_owners line, and it
        // can hold explicit request lines. Neither has a voyage to score.
        if (r && QUIET_KINDS.includes(r.kind) && (r.v == null || r.v === 1))
          continue;
        if (
          !r ||
          (r.v != null && r.v !== 1) ||
          !Number.isSafeInteger(r.at) ||
          !["up", "down", "delegate"].includes(r.kind)
        )
          throw Error();
        rows.push({ ...r, sourceLine: index + 1 });
      } catch {
        skipped++;
      }
    }
    if (!rows.length) throw Error("No readable up, delegate or down events.");
    return { rows, skipped };
  }
  const positive = (x) => (Number.isFinite(x) && x >= 0 ? x : 0);
  function compile(rows, branch = "log") {
    const events = [],
      fleet = new Map(),
      downs = new Map(),
      changes = [];

    function boatFor(r, i) {
      const key = r.sandbox_id || "anonymous-" + i;
      if (!fleet.has(key)) {
        const n = fleet.size;
        fleet.set(key, {
          n,
          pan: [-0.58, 0.58, -0.2, 0.2, -0.83, 0.83, 0][n % 7],
          start: Infinity,
          end: -Infinity,
          steps: [],
        });
      }
      return fleet.get(key);
    }
    function add(start, duration, key, boat, line, label = key) {
      const e = {
        start,
        end: start + Math.max(0.001, duration),
        key,
        boat,
        line,
        label,
      };
      events.push(e);
      boat.start = Math.min(boat.start, start);
      boat.end = Math.max(boat.end, e.end);
      return e;
    }
    rows.forEach((r, i) => {
      const b = boatFor(r, i),
        line = r.sourceLine ?? i + 1;
      if (r.kind === "down") {
        const rank =
          (r.cost_micros == null ? 2 : 0) + (r.reason === "gone" ? 1 : 0);
        const old = downs.get(b);
        if (!old || rank < old.rank || (rank === old.rank && r.at < old.r.at))
          downs.set(b, { r, line, rank });
      } else if (r.kind === "up") {
        const total = positive(r.total_ms) / 1000;
        const start = r.at - total;
        let cursor = start;
        if (r.sandbox_id || r.failed_step !== "guard") {
          changes.push({ at: start, run: 1, offset: r.tz_offset_min || 0 });
        }
        for (const s of Array.isArray(r.steps) ? r.steps : []) {
          if (!s || typeof s.step !== "string") continue;
          const duration = positive(s.ms) / 1000;
          if (duration > 0)
            b.steps.push(
              add(
                cursor,
                duration,
                Object.hasOwn(motifs, s.step) ? s.step : "other",
                b,
                line,
                s.step,
              ),
            );
          cursor += duration;
        }
        if (!b.steps.length) add(start, total || 0.5, "other", b, line, "up");
        if (!r.failed_step) changes.push({ at: r.at, link: total });
        else if (!b.steps.some((s) => s.key === "rollback"))
          add(r.at, 1, "refused", b, line, r.failed_step + " failed");
      } else {
        const end = r.last_activity ?? r.at,
          start = r.first_activity ?? end;
        if (Number.isFinite(start) && Number.isFinite(end))
          add(start, Math.max(0.4, end - start), "delegate", b, line);
      }
    });
    for (const [b, { r, line }] of downs) {
      let end = r.at;
      if (["pass", "fail", "cancel"].includes(r.outcome)) {
        const outcome = branch === "log" ? r.outcome : branch;
        changes.push({ at: end, outcome });
        add(end, 2.4, outcome, b, line);
        end += 2.4;
      }
      changes.push({ at: r.at, cost: positive(r.cost_micros) });
      const storm =
        r.reason === "rollback" && !b.steps.some((s) => s.key === "rollback");
      b.dissolve = add(
        end,
        storm ? 4 : 3.8,
        storm ? "rollback" : "down",
        b,
        line,
        r.reason || "down",
      );
    }
    if (!events.length) throw Error("No timed events in this file.");
    events.sort((a, b) => a.start - b.start);
    const origin = events[0].start;
    for (const b of fleet.values()) {
      b.start -= origin;
      b.end -= origin;
    }
    let max = 0;
    for (const e of events) {
      e.start -= origin;
      e.end -= origin;
      max = Math.max(max, e.end);
      e.prefixEnd = max;
    }
    changes.sort((a, b) => a.at - b.at);
    let passed = 0,
      known = 0,
      cost = 0,
      link = 0;
    const history = changes.map((c) => {
      if (c.outcome === "pass" || c.outcome === "fail") {
        known++;
        passed += Number(c.outcome === "pass");
      }
      if (c.link !== undefined) link = c.link;
      cost += c.cost || 0;
      return { at: c.at - origin, passed, known, cost, link };
    });
    const launches = changes
      .filter((c) => c.run)
      .map((c) => ({
        at: c.at - origin,
        offset: c.offset,
        day: Math.floor((c.at + c.offset * 60) / 86400),
      }));
    const counts = new Map();
    for (const l of launches) {
      l.count = (counts.get(l.day) || 0) + 1;
      counts.set(l.day, l.count);
    }
    function stats(t) {
      const h = history[upper(history, t, (c) => c.at) - 1] || {
        passed: 0,
        known: 0,
        cost: 0,
        link: 0,
      };
      const l = launches[upper(launches, t, (c) => c.at) - 1];
      return {
        ...h,
        density:
          l && Math.floor((origin + t + l.offset * 60) / 86400) === l.day
            ? l.count
            : 0,
        rate: h.known ? h.passed / h.known : 0.5,
        bpm: Math.round(104 - Math.min(50, h.link) * 0.85),
      };
    }
    function during(a, z) {
      const found = [];
      for (
        let i = upper(events, z, (e) => e.start) - 1;
        i >= 0 && events[i].prefixEnd > a;
        i--
      ) {
        if (events[i].end > a && events[i].start < z) found.push(events[i]);
      }
      return found.reverse();
    }
    return {
      events,
      boats: [...fleet.values()],
      duration: max + 0.8,
      stats,
      during,
    };
  }
  return { motifs, parse, compile, upper };
})();
