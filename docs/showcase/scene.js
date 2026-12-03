const $ = (id) => document.getElementById(id);
const sources = { fixture: readLog(eventLog), incident: readLog(incidentLog) };
const chapters = [
  ["Outbound", "passage", "The machine links a fresh sandbox."],
  ["Under", "cloud", "The agent hands off its work. Rain traces the recorded activity."],
  ["After the", "tide", "The sandbox closes and its cloud dissolves."],
];
const pad = (n) => String(n).padStart(3, "0");
let runVersion = 0,
  data,
  index = 0,
  phase = 0,
  atSea = false,
  elapsed = 0,
  time = 0,
  approach = 0,
  scale = 1,
  renderer;
let playing = !matchMedia("(prefers-reduced-motion: reduce)").matches;
function metrics(entries) {
  $("stats").replaceChildren(
    ...entries.map(([k, v]) => {
      const cell = document.createElement("span"),
        key = document.createElement("small"),
        val = document.createElement("b");
      key.textContent = k;
      val.textContent = v;
      cell.append(key, val);
      return cell;
    }),
  );
}
function chart() {
  atSea = false;
  $("sea").hidden = true;
  $("chart").hidden = false;
  $("board").hidden = false;
  drawFleet($("map"), data, index, board);
  const types = [...new Set(data.runs.map((r) => r.outcome))];
  $("legend").innerHTML =
    types.map((k) => '<span style="color:' + paint[k] + '">▲ ' + k + "</span>").join("") +
    "<span>Larger sail · higher cost</span>";
  $("phases").textContent = data.runs.length + " passages · Earliest at centre";
  const convoyCount = data.convoys.filter((g) => g.members.length > 1).length;
  const known = data.runs.filter((r) => r.cost !== null);
  metrics([
    ["First sailing", data.runs[0].date.toISOString().slice(0, 10)],
    ["Last sailing", data.runs.at(-1).date.toISOString().slice(0, 10)],
    ["Convoys", convoyCount],
    ["Known cost", known.length ? "$" + (known.reduce((v, r) => v + r.cost, 0) / 1e6).toFixed(4) : "—"],
  ]);
}
function describe() {
  const r = data.runs[index],
    c = chapters[phase],
    date = r.date.toISOString();
  $("plate").textContent = "PASSAGE " + pad(index + 1) + "  /  " + date.slice(11, 16) + " LOCAL";
  $("heading").innerHTML = c[0] + "<br><em>" + c[1] + "</em>";
  $("caption").textContent =
    r.failedLink && phase === 0
      ? "The launch failed before the sandbox could take the job."
      : phase === 2 && r.outcome === "Rollback"
        ? "Setup failed. Kifune rolled back the sandbox."
        : c[2];
  $("signal").textContent = "◇ " + r.outcome + "  /  " + date.slice(0, 10);
  $("phases").replaceChildren(
    ...r.phases.map((i) => {
      const btn = document.createElement("button");
      btn.textContent = ["01 Link", "02 Work", "03 Release"][i];
      btn.setAttribute("aria-pressed", i === phase);
      btn.onclick = () => {
        phase = i;
        elapsed = 0;
        approach = 0;
        describe();
      };
      return btn;
    }),
  );
  const fmt = (n, k) => (n === null ? "—" : n + k);
  metrics([
    ["Link step", fmt(r.link === null ? null : r.link / 1000, " s")],
    ["Work span", fmt(r.work, " s")],
    ["Lifetime", fmt(r.life, " s")],
    ["Cost", r.cost === null ? "—" : "$" + (r.cost / 1e6).toFixed(4)],
  ]);
}
function board(i) {
  if (!renderer) {
    try {
      renderer = createOcean($("water"));
    } catch (e) {
      $("notice").textContent = e.message;
      return;
    }
  }
  index = i;
  $("voyage").value = i;
  phase = data.runs[i].phases[0];
  elapsed = 0;
  approach = playing ? 1 : 0;
  atSea = true;
  $("sea").hidden = false;
  $("chart").hidden = true;
  $("board").hidden = true;
  describe();
}
function load(next) {
  if (!next.runs.length) throw Error("No voyages found. Choose a Kifune events.jsonl or stats export.");
  data = next;
  runVersion++;
  index = 0;
  $("voyage").replaceChildren(...data.runs.map((_, i) => new Option(pad(i + 1), i)));
  chart();
  $("notice").textContent = next.skipped
    ? next.skipped + " unsupported or malformed lines skipped."
    : "";
}
$("source").onchange = () => load(sources[$("source").value]);
$("voyage").onchange = () => {
  index = Number($("voyage").value);
  if (atSea) board(index);
  else chart();
};
$("back").onclick = chart;
$("home").onclick = (e) => {
  e.preventDefault();
  chart();
};
$("board").onclick = () => board(index);
function playback() {
  document.body.classList.toggle("paused", !playing);
  $("pause").textContent = playing ? "Pause" : "Play";
}
$("pause").onclick = () => {
  playing = !playing;
  playback();
};
const overlay = $("drop");
function openDrop() {
  overlay.classList.add("open");
  $("browse").focus();
}
function closeDrop() {
  overlay.classList.remove("open");
  $("import").focus();
}
$("import").onclick = openDrop;
$("close").onclick = closeDrop;
$("browse").onclick = () => $("file").click();
let ticket = 0;
async function importFile(file) {
  const current = ++ticket;
  closeDrop();
  if (!file) return;
  try {
    const bytes = await file.arrayBuffer();
    const sig = new Uint8Array(bytes, 0, Math.min(2, bytes.byteLength));
    const encoding =
      sig[0] === 255 && sig[1] === 254
        ? "utf-16le"
        : sig[0] === 254 && sig[1] === 255
          ? "utf-16be"
          : "utf-8";
    const text = new TextDecoder(encoding).decode(bytes);
    if (current !== ticket) return;
    const atlas = readLog(text);
    load(atlas);
    sources.local = atlas;
    if (!$("source").querySelector("[value=local]"))
      $("source").add(new Option("Imported log", "local"));
    $("source").value = "local";
  } catch (err) {
    $("notice").textContent = err.message;
  }
}
$("file").onchange = (e) => {
  importFile(e.target.files[0]);
  e.target.value = "";
};
window.ondragover = (e) => {
  if (e.dataTransfer.types.includes("Files")) {
    e.preventDefault();
    overlay.classList.add("open");
  }
};
window.ondrop = (e) => {
  e.preventDefault();
  importFile(e.dataTransfer.files[0]);
};
window.onkeydown = (e) => {
  if (e.key === "Escape" && overlay.classList.contains("open")) closeDrop();
  if (e.key.toLowerCase() === "f" && !e.ctrlKey && !e.metaKey) $("fps").hidden = !$("fps").hidden;
};
new ResizeObserver(() => {
  if (!atSea && data) chart();
}).observe($("chart"));
let frameCount = 0,
  lastReport = 0,
  last = 0,
  lastView = "";
function frame(now) {
  const dt = Math.min(0.12, (now - last) / 1000);
  last = now;
  if (atSea) {
    if (playing) {
      elapsed += dt;
      time += dt;
      approach = Math.max(0, approach - dt * 0.65);
      if (elapsed >= 8) {
        const phases = data.runs[index].phases,
          next = phases.indexOf(phase) + 1;
        if (next >= phases.length) board((index + 1) % data.runs.length);
        else {
          phase = phases[next];
          elapsed = 0;
          describe();
        }
      }
    }
    const view = playing
      ? ""
      : [runVersion, index, phase, elapsed, $("water").clientWidth, $("water").clientHeight, scale].join(
          "/",
        );
    if (playing || view !== lastView)
      renderer({
        run: data.runs[index],
        index,
        phase,
        p: elapsed / 8,
        time,
        approach: approach * approach,
        scale,
      });
    lastView = view;
  }
  frameCount++;
  if (now - lastReport >= 1000) {
    const fps = (frameCount * 1000) / (now - lastReport);
    $("fps").textContent = Math.round(fps) + " FPS · " + Math.round(scale * 100) + "%";
    if (atSea && fps < 54) scale = Math.max(0.55, scale - 0.08);
    if (atSea && fps > 59) scale = Math.min(1, scale + 0.01);
    frameCount = 0;
    lastReport = now;
  }
  requestAnimationFrame(frame);
}
load(sources.fixture);
playback();
requestAnimationFrame(frame);
