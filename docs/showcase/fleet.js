// The spiral is a chronological route. Overlapping intervals occupy a shared station.
function drawFleet(container, data, selected, onBoard) {
  const { runs, convoys } = data;
  const w = Math.max(320, container.clientWidth),
    h = Math.max(320, container.clientHeight);
  const narrow = w < 680,
    cx = w * (narrow ? 0.51 : 0.652),
    cy = h * (narrow ? 0.57 : 0.5);
  const rx = w * (narrow ? 0.43 : 0.297),
    ry = h * (narrow ? 0.315 : 0.395);
  const bits = [];
  const line = (d, color, width = 0.8, extra = "") =>
    bits.push(`<path d="${d}" fill="none" stroke="${color}" stroke-width="${width}" ${extra}/>`);
  const label = (x, y, text, color = "#97b5ae") =>
    bits.push(`<text x="${x}" y="${y}" fill="${color}" text-anchor="middle"
      font-family="monospace" letter-spacing="1" font-size="10">${text}</text>`);
  const circle = (x, y, r, color) =>
    bits.push(`<circle cx="${x}" cy="${y}" r="${r}" fill="${color}"/>`);
  // Fine bathymetric contours are drawn once. SVG groups move only the ships.
  for (let k = 0; k < 45; k++) {
    const points = [];
    for (let j = 0; j <= 110; j++) {
      const x = (j * w) / 110,
        y =
          h *
            (0.73 +
              0.1 * Math.sin((x / w) * 8 + k * 0.038) +
              0.13 * Math.cos((x / w) * 5.1 - k * 0.04)) +
          (k - 16) * 5.5;
      points.push(x.toFixed(1) + " " + y.toFixed(1));
    }
    line("M" + points.join(" L"), k % 5 ? "#214047" : "#37565a", k % 5 ? 0.55 : 1);
  }
  for (let i = 1; i < 145; i++)
    circle(
      ((((Math.sin(i * 43.7) * 43129) % 1) + 1) % 1) * w,
      ((((Math.cos(i * 81.1) * 7823) % 1) + 1) % 1) * h,
      i % 6 === 0 ? 1.2 : 0.65,
      "#7f9a90",
    );
  const polar = (theta, rad) => [cx + rx * rad * Math.cos(theta), cy + ry * rad * Math.sin(theta)];
  for (let i = 0; i < 96; i++) {
    const a = (i * Math.PI) / 48;
    line("M" + polar(a, 1.08) + "L" + polar(a, i % 8 ? 1.09 : 1.12), i % 8 ? "#4a6360" : "#c1ab81");
  }
  bits.push(
    '<ellipse cx="' +
      cx +
      '" cy="' +
      cy +
      '" rx="' +
      rx * 1.08 +
      '" ry="' +
      ry * 1.08 +
      '" fill="none" stroke="#536d68"/>',
  );
  function station(f) {
    const radius = Math.sqrt(0.035 + 0.965 * f),
      angle = radius * 17 - 2.1;
    return polar(angle, radius);
  }
  const route = Array.from({ length: 501 }, (_, i) => station(i / 500));
  line("M" + route.join(" L"), "#bda784", 0.9, 'stroke-dasharray="2 4"');
  if (!narrow) {
    const x = 0.14 * w,
      y = 0.59 * h,
      R = Math.min(0.068 * w, 0.128 * h);
    for (let i = 0; i < 3; i++)
      bits.push(
        '<circle cx="' +
          x +
          '" cy="' +
          y +
          '" r="' +
          (R - i * 4) +
          '" fill="none" stroke="#627974" stroke-width=".6"/>',
      );
    for (let i = 0; i < 16; i++) {
      const a = (i * Math.PI) / 8,
        r = i % 2 ? R * 0.32 : i % 4 ? R * 0.66 : R * 1.04;
      const tip = [x + Math.sin(a) * r, y - Math.cos(a) * r],
        base = [x + Math.cos(a) * R * 0.1, y + Math.sin(a) * R * 0.1];
      bits.push(
        '<path d="M' +
          tip +
          " L" +
          base +
          " L" +
          x +
          " " +
          y +
          'Z" fill="' +
          (i % 2 ? "#608482" : "#e2bd82") +
          '"/>',
      );
      line("M" + tip + " L" + [2 * x - base[0], 2 * y - base[1]] + " L" + x + " " + y, "#c3b299", 0.55);
    }
    label(x, y - R - 10, "N", "#e1c598");
    label(x, y + R + 24, "OBSERVED PASSAGES");
  }
  const maxCost = runs.reduce((v, r) => Math.max(v, r.cost || 0), 1);
  let count = 0;
  for (const group of convoys) {
    const f = (count + (group.members.length - 1) / 2) / Math.max(1, runs.length - 1),
      [gx, gy] = station(f);
    count += group.members.length;
    group.members.forEach((index, j) => {
      const r = runs[index],
        s = (narrow ? 0.53 : 0.8) * (7 + 11 * Math.sqrt((r.cost ?? 0) / maxCost));
      const radius = j ? Math.sqrt(j) * s * 1.35 : 0,
        x = gx + Math.cos(j * 2.4) * radius,
        y = gy + Math.sin(j * 2.4) * radius;
      const name = "Passage " + String(index + 1).padStart(3, "0") + " · " + r.outcome;
      const color = paint[r.outcome];
      bits.push(`<g class="ship${index === selected ? " selected" : ""}" role="button" tabindex="0"
        aria-label="${name}" data-index="${index}" transform="translate(${x} ${y})">
        <title>${name}</title>
        <circle r="${Math.max(10, s * .82)}" fill="transparent"/>
        <circle class="ring" r="${s * .87 + 2}" fill="none" stroke="#fff1cc" stroke-dasharray="2 3"/>
        <g transform="scale(${s / 20})"><g class="sail" style="animation-delay:-${f * 5}s" fill="${color}">
          <path d="M-9 3 Q-4 4 0 4 L10 2 6 7 -6 7Z"/>
          <path d="M0 -10 L-7 1 0 1Z M2 -8 8 1 2 1Z"/><path d="M1 -11V4" stroke="#ecdec0"/>
        </g></g></g>`);
    });
  }
  container.innerHTML = `<svg viewBox="0 0 ${w} ${h}" role="group" aria-label="Chronological fleet chart">
    ${bits.join("")}</svg>`;
  container.onclick = (e) => {
    const ship = e.target.closest(".ship");
    if (ship) onBoard(+ship.dataset.index);
  };
  container.onkeydown = (e) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      e.target.closest(".ship")?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    }
  };
}
