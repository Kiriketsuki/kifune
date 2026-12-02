const paint = {
  Released: "#f1ca83",
  Reaped: "#80c9bd",
  Passed: "#a9df9a",
  Failed: "#ed896b",
  Rollback: "#ff9c84",
  Cancelled: "#b49ed3",
  Open: "#98b6e2",
};
function readLog(text) {
  const groups = new Map();
  let skipped = 0,
    row = 0;
  for (const line of text.split(/\r?\n/)) {
    if (!line.trim()) continue;
    row++;
    let e;
    try {
      e = JSON.parse(line);
    } catch {
      skipped++;
      continue;
    }
    if (e?.kind === "private_owners" || e?.kind === "explicit") continue;
    if (
      !e ||
      (e.v !== undefined && e.v !== 1) ||
      !Number.isFinite(e.at) ||
      e.at < 0 ||
      e.at > 253402214400 ||
      !["up", "down", "delegate"].includes(e.kind)
    ) {
      skipped++;
      continue;
    }
    const key = JSON.stringify([e.install_id ?? "", e.sandbox_id || null, e.sandbox_id ? null : row]);
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(e);
  }
  const runs = [];
  const num = (value) => (Number.isFinite(value) && value >= 0 ? value : null);
  for (const events of groups.values()) {
    events.sort((a, b) => a.at - b.at);
    const up = events.find((e) => e.kind === "up"),
      job = events.find((e) => e.kind === "delegate");
    // Match the CLI's teardown tie-breaker: known cost, then a reason other than gone,
    // then the earliest timestamp (the array is already in timestamp order).
    const rank = (d) => (num(d.cost_micros) === null ? 2 : 0) + Number(d.reason === "gone");
    const down = events.filter((e) => e.kind === "down").sort((a, b) => rank(a) - rank(b))[0];
    const start = Math.max(
      0,
      up
        ? up.at - Math.floor((num(up.total_ms) ?? 0) / 1000)
        : down
          ? down.at - (num(down.lifetime_secs) ?? 0)
          : Math.min(job.at, num(job.first_activity) ?? job.at),
    );
    const end = Math.max(start, down?.at ?? events.at(-1).at);
    const tz = (up ?? job ?? down).tz_offset_min;
    const offset = Number.isInteger(tz) && Math.abs(tz) <= 840 ? tz : 0;
    const date = new Date((start + offset * 60) * 1000);
    const reason = down?.reason,
      storm = Boolean(up?.failed_step || reason === "rollback" || down?.outcome === "fail");
    let outcome = "Open";
    if (reason === "rollback") outcome = "Rollback";
    else if (storm) outcome = "Failed";
    else if (down?.outcome === "pass") outcome = "Passed";
    else if (down?.outcome === "cancel") outcome = "Cancelled";
    else if (down) outcome = reason === "user" ? "Released" : "Reaped";
    const first = num(job?.first_activity),
      last = num(job?.last_activity);
    const phases = [...(up ? [0] : []), ...(job || down?.outcome ? [1] : []), ...(down ? [2] : [])];
    runs.push({
      start,
      end,
      date,
      hour: date.getUTCHours() + date.getUTCMinutes() / 60,
      outcome,
      storm,
      phases,
      cost: num(down?.cost_micros),
      life: num(down?.lifetime_secs),
      work: first != null && last != null ? Math.max(0, last - first) : null,
      link: num(Array.isArray(up?.steps) ? up.steps.find((s) => s?.step === "link")?.ms : null),
      failedLink: !!up?.failed_step,
    });
  }
  runs.sort((a, b) => a.start - b.start);
  const convoys = [];
  for (const [index, r] of runs.entries()) {
    let group = convoys.at(-1);
    if (!group || r.start >= group.end) {
      group = { end: r.end, members: [] };
      convoys.push(group);
    }
    group.members.push(index);
    group.end = Math.max(group.end, r.end);
  }
  return { runs, convoys, skipped };
}
