const get = (id) => document.getElementById(id);
const bundled = get("fixture").textContent.trim();
let log = Harbour.parse(bundled),
  score = Harbour.compile(log.rows);
const transport = new Transport(score);
const seek = get("seek"),
  branch = get("branch"),
  toggle = get("play");
seek.max = score.duration;
const clock = (t) => {
  const seconds = Math.floor(t);
  return [
    Math.floor(seconds / 3600),
    Math.floor(seconds / 60) % 60,
    seconds % 60,
  ]
    .slice(seconds < 3600 ? 1 : 0)
    .map((n) => String(n).padStart(2, "0"))
    .join(":");
};
function rebuild(data, position) {
  const compiled = Harbour.compile(data.rows, branch.value);
  log = data;
  score = compiled;
  transport.score = score;
  seek.max = score.duration;
  transport.seek(position);
}
function sourceLabel(name) {
  get("source").textContent =
    name +
    " · " +
    log.rows.length +
    " records" +
    (log.skipped ? " · " + log.skipped + " skipped" : "");
}
sourceLabel("Suite fixture");
toggle.onclick = async () => {
  if (transport.running) transport.pause();
  else
    try {
      await transport.start();
    } catch {
      get("source").textContent =
        "Audio output unavailable. Press Cast off to retry.";
    }
};
branch.onchange = () => rebuild(log, transport.time);
seek.oninput = () => transport.seek(Number(seek.value));
get("next").onclick = () => {
  const i = Harbour.upper(score.events, transport.time + 0.015, (e) => e.start);
  transport.seek(score.events[i]?.start ?? score.duration);
};
let revision = 0;
async function importLog(file) {
  if (!file) return;
  const request = ++revision;
  try {
    const data = Harbour.parse(await file.text());
    if (request !== revision) return;
    rebuild(data, 0);
    sourceLabel("Local log");
    get("reset").hidden = false;
    await transport.start();
  } catch (err) {
    if (request === revision) get("source").textContent = err.message;
  }
}
const drop = get("drop");
drop.ondragover = (e) => {
  e.preventDefault();
  drop.classList.add("over");
};
drop.ondragleave = () => drop.classList.remove("over");
drop.ondrop = (e) => {
  e.preventDefault();
  drop.classList.remove("over");
  importLog(e.dataTransfer.files[0]);
};
get("file").onchange = (e) => {
  importLog(e.target.files[0]);
  e.target.value = "";
};
get("reset").onclick = () => {
  revision++;
  branch.value = "log";
  rebuild(Harbour.parse(bundled), 0);
  get("reset").hidden = true;
  sourceLabel("Suite fixture");
};
const sample = new Audio();
for (const [name, symbol] of Object.entries({
  Start: "⌁",
  Link: "♢",
  Pass: "↗",
  Fail: "↘",
  Reap: "≈",
})) {
  const button = document.createElement("button"),
    icon = document.createElement("span");
  icon.textContent = symbol;
  icon.setAttribute("aria-hidden", "true");
  button.append(icon, name);
  button.onclick = () => {
    sample.src = "../../../assets/sound/" + name.toLowerCase() + ".ogg";
    sample.play().catch(() => {
      get("source").textContent = "Signal playback unavailable.";
    });
  };
  get("keys").append(button);
}
const signal = new Float32Array(512);
let previous = -100,
  level = 0;
function paint(timestamp) {
  requestAnimationFrame(paint);
  if (timestamp - previous < 32) return;
  previous = timestamp;
  const t = transport.time,
    active = score.during(t, t + 0.00001),
    stats = score.stats(t);
  const boats = score.boats.filter((b) => b.start <= t && b.end > t);
  if (transport.rack) {
    transport.rack.analyser.getFloatTimeDomainData(signal);
    let sum = 0;
    for (const sample of signal) sum += sample * sample;
    level = level * 0.62 + Math.sqrt(sum / signal.length) * 0.38;
  }
  harbourScene(score, t, level, active, boats);
  const describe = (e) =>
    "Boat " +
    String(e.boat.n + 1).padStart(2, "0") +
    " · " +
    e.label +
    " / " +
    Harbour.motifs[e.key][0];
  get("event").textContent =
    active.map(describe).join("　·　") ||
    (t >= score.duration
      ? "Moored · voyage complete"
      : "Open water · between events");
  get("voices").textContent =
    boats.length +
    " afloat" +
    (active.length ? " · row " + active.map((e) => e.line).join(", ") : "");
  get("mode").textContent = transport.running
    ? "LIVE TRANSMISSION"
    : "ON STANDBY";
  toggle.textContent = transport.running
    ? "Ⅱ Pause"
    : t > 0 && t < score.duration
      ? "▶ Resume"
      : "▶ Cast off";
  seek.value = t;
  get("time").textContent = clock(t) + " / " + clock(score.duration);
  get("link").textContent = stats.link ? stats.link.toFixed(1) + " s" : "—";
  get("rate").textContent = stats.known
    ? Math.round(stats.rate * 100) + "%"
    : "—";
  get("density").textContent = stats.density;
  get("cost").textContent = "$" + (stats.cost / 1e6).toFixed(4);
}
requestAnimationFrame(paint);
