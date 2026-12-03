const sea = document.querySelector("#sea"),
  ink = sea.getContext("2d");
const sail = new Image();
sail.src = "boat.svg";
function harbourScene(score, t, level, active, boats) {
  const box = (x, y, w, h, c) => {
    ink.fillStyle = c;
    ink.fillRect(Math.floor(x), Math.floor(y), w, h);
  };
  const noise = (n) => {
    const z = Math.sin(n * 127.1 + 311.7) * 43758.5453;
    return z - Math.floor(z);
  };
  const storm = active.some((e) => e.key === "rollback");
  const sky = storm
    ? ["#293345", "#363949", "#48434b", "#685355", "#886765"]
    : ["#15333f", "#1d404a", "#284b51", "#385a59", "#6a7463"];
  const bands = [0, 30, 54, 72, 84, 98];
  for (let i = 0; i < sky.length; i++)
    box(0, bands[i], 720, bands[i + 1] - bands[i], sky[i]);
  for (let i = 0; i < 144; i++) {
    let x = noise(i) * 720,
      y = noise(i + 320) * 70;
    box(x, y, i % 18 === 0 ? 2 : 1, 1, i % 4 === 0 ? "#ddd1a5" : "#719394");
  }
  for (let y = -13; y <= 13; y++) {
    let r = Math.floor(Math.sqrt(176 - y * y));
    box(542 - r, 28 + y, 2 * r, 1, "#efd69f");
  }
  for (let i = 0; i < 4; i++)
    box(518 + i * 4, 31 + i * 3, 44 - i * 6, 1, sky[1]);
  for (let layer = 0; layer < 2; layer++) {
    for (let x = 0; x < 720; x += 2) {
      let y =
        80 +
        layer * 9 +
        Math.sin(x * 0.021 + layer * 3) * 7 +
        Math.cos(x * 0.051) * 3 +
        noise(x >> 3) * 2;
      box(x, y, 2, 101 - y, layer ? "#2a494b" : "#486564");
      if (layer && x % 6 === 0) box(x, y - 2, 2, 4, "#2a494b");
    }
  }
  box(0, 98, 720, 57, "#14383e");
  box(0, 99, 720, 1, "#6f8980");
  for (let i = 0; i < 490; i++) {
    const y = 100 + noise(i + 200) * 55;
    const x = (noise(i) * 725 + t * (0.5 + noise(i + 10)) * 0.65) % 725;
    const wave = Math.sin(x * 0.045 + t * 2 + y * 0.2) * (1 + level * 10);
    const glow = Math.abs(x - 542) < (y - 89) * 0.5 && i % 3 !== 0;
    box(
      x,
      y + wave,
      2 + noise(i + 57) * (y - 98) * 0.24,
      1,
      glow ? "#a99b76" : i % 4 === 0 ? "#4b7471" : "#235057",
    );
  }
  // The harbour light casts a stepped beam across the shoal.
  for (let i = 0; i < 16; i++)
    box(53 + i * 6, 71 - i * 0.34, 6, 1 + i * 0.7, "rgba(244,210,150,.07)");
  for (let x = 0; x < 92; x += 2) {
    let height = 12 + Math.sin(x * 0.061) * 6 - x * 0.094;
    box(x, 102 - height, 2, height + 3, "#213d3e");
  }
  box(43, 65, 7, 26, "#dec699");
  box(48, 65, 2, 26, "#a39277");
  box(43, 76, 7, 5, "#945c49");
  box(42, 63, 9, 3, "#373e3d");
  box(44, 58, 5, 5, "#f1d292");
  box(42, 57, 9, 2, "#304548");
  box(45, 55, 3, 2, "#304548");
  const sorted = boats.slice().sort((a, b) => (a.n % 4) - (b.n % 4));
  for (const b of sorted) {
    const lane = b.n % 4;
    const e = active.find((e) => e.boat === b);
    const stepIndex = Harbour.upper(b.steps, t, (s) => s.start) - 1;
    const step = b.steps[stepIndex];
    const fraction = step
      ? Math.min(1, (t - step.start) / (step.end - step.start))
      : 0;
    const progress =
      (Math.max(0, stepIndex) + fraction) / Math.max(1, b.steps.length);
    const x = 90 + lane * 95 + progress * 165 + Math.sin(t * 0.24 + b.n) * 3;
    const y = 108 + lane * 9 + Math.sin(t * 1.8 + b.n) * (1 + level * 4);
    const create = b.steps.find((s) => s.key === "create") || b.steps[0];
    const formed = create
      ? Math.max(
          0,
          Math.min(1, (t - create.start) / (create.end - create.start)),
        )
      : 1;
    const dissolve = b.dissolve
      ? Math.max(
          0,
          Math.min(
            1,
            (t - b.dissolve.start) / (b.dissolve.end - b.dissolve.start),
          ),
        )
      : 0;
    const cloudX = x + 44,
      cloudY = 43 + lane * 9;
    for (let iy = 0; iy < 9; iy++)
      for (let ix = 0; ix < 21; ix++) {
        const inCloud =
          ((ix - 6) / 5) ** 2 + ((iy - 5) / 3.6) ** 2 < 1 ||
          ((ix - 11) / 5) ** 2 + ((iy - 4) / 4.3) ** 2 < 1 ||
          ((ix - 16) / 4.5) ** 2 + ((iy - 5.5) / 3) ** 2 < 1;
        const seed = noise(ix + iy * 25 + b.n);
        if (inCloud && seed <= formed && seed >= dissolve) {
          box(
            cloudX + 2 * ix + dissolve * seed * 22,
            cloudY + 2 * iy - dissolve * 15,
            2,
            2,
            iy >= 6 ? "#819b99" : storm ? "#9ca9a3" : "#c7d3bb",
          );
        }
      }
    if (e?.key === "link" || e?.key === "delegate")
      for (let j = 0; j < 10; j++)
        box(x + 23 + j * 5, y - 30 - j * 3, 2, 1, "#e6c27e");
    if (sail.complete && sail.naturalWidth) {
      ink.imageSmoothingEnabled = false;
      ink.globalAlpha = 1 - dissolve * 0.8;
      ink.drawImage(sail, Math.floor(x), Math.floor(y - 42), 44, 44);
      ink.globalAlpha = 1;
    }
    if (storm && e?.key === "rollback") {
      for (let i = 0; i < 40; i++)
        box(x + noise(i) * 80, ((i * 9 + t * 90) % 85) + 45, 1, 3, "#9cb7b9");
    }
  }
}
