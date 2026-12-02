#!/usr/bin/env python3
"""Turn coloured `kifune stats` output into a static SVG for the README.

GitHub does not show ANSI colour in a code block, so the README shows
this SVG instead. The script reads the report from stdin and writes the
SVG to stdout. It knows the escape codes that `src/stats/paint.rs` writes:
reset, bold, dim, and 24-bit or 256-colour foreground.

    KIFUNE_HOME=<dir with events.jsonl> COLORTERM=truecolor \\
      kifune stats --offline --color always \\
      | python3 scripts/ansi_svg.py --sections Totals,Speed,Records,Health \\
      > assets/demo/stats.svg

--sections keeps the scope line and the named sections only.
"""

import argparse
import html
import re
import sys
from collections.abc import Iterator

State = tuple[str | None, bool, bool]

# The card panel colours, from src/stats/card_svg.rs.
NAVY = "#121c33"
BORDER = "#5fa8c4"
TEXT = "#e6edf3"

CELL_W = 8.4
LINE_H = 18
PAD = 16
FONT = "ui-monospace, SFMono-Regular, Menlo, Consolas, 'DejaVu Sans Mono', monospace"

SGR = re.compile(r"\x1b\[([0-9;]*)m")
HEADING = re.compile(r"^── (.+?) ─")


def xterm_256(n: int) -> str:
    """The RGB value of a 256-colour index."""
    if n >= 232:
        v = 8 + (n - 232) * 10
        return f"#{v:02x}{v:02x}{v:02x}"
    if n >= 16:
        n -= 16
        steps = [0, 95, 135, 175, 215, 255]
        r, g, b = steps[n // 36], steps[n // 6 % 6], steps[n % 6]
        return f"#{r:02x}{g:02x}{b:02x}"
    return TEXT


def apply(codes: str, state: State) -> State:
    """Return the new (colour, bold, dim) state after one SGR code list."""
    colour, bold, dim = state
    parts = [int(p) for p in codes.split(";") if p] or [0]
    i = 0
    while i < len(parts):
        p = parts[i]
        if p == 0:
            colour, bold, dim = None, False, False
        elif p == 1:
            bold = True
        elif p == 2:
            dim = True
        elif p == 38 and parts[i + 1 : i + 2] == [2]:
            r, g, b = parts[i + 2 : i + 5]
            colour = f"#{r:02x}{g:02x}{b:02x}"
            i += 4
        elif p == 38 and parts[i + 1 : i + 2] == [5]:
            colour = xterm_256(parts[i + 2])
            i += 2
        i += 1
    return colour, bold, dim


def spans(line: str) -> Iterator[tuple[int, str, State]]:
    """Yield (column, text, state) for each run of one style."""
    state: State = (None, False, False)
    col = 0
    at = 0
    for m in SGR.finditer(line):
        text = line[at : m.start()]
        if text:
            yield col, text, state
            col += len(text)
        state = apply(m.group(1), state)
        at = m.end()
    if line[at:]:
        yield col, line[at:], state


def keep(lines: list[str], sections: set[str]) -> list[str]:
    """Keep the scope line and the named sections."""
    if not sections:
        return lines
    out, on = lines[:1], False
    for line in lines[1:]:
        m = HEADING.match(SGR.sub("", line))
        if m:
            on = m.group(1) in sections
        if on:
            out.append(line)
    return out


def svg(lines: list[str]) -> str:
    width = max(len(SGR.sub("", l)) for l in lines)
    w = int(width * CELL_W + 2 * PAD)
    h = int(len(lines) * LINE_H + 2 * PAD)
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">',
        f'<rect width="{w}" height="{h}" rx="6" fill="{NAVY}" stroke="{BORDER}"/>',
        f'<g font-family="{FONT}" font-size="14" xml:space="preserve">',
    ]
    for row, line in enumerate(lines):
        y = PAD + (row + 1) * LINE_H - 5
        for col, text, (colour, bold, dim) in spans(line):
            if not text.strip():
                continue
            attrs = [f'x="{PAD + col * CELL_W:.1f}"', f'y="{y}"', f'fill="{colour or TEXT}"']
            attrs.append(f'textLength="{len(text) * CELL_W:.1f}"')
            if bold:
                attrs.append('font-weight="bold"')
            if dim:
                attrs.append('fill-opacity="0.6"')
            out.append(f"<text {' '.join(attrs)}>{html.escape(text)}</text>")
    out.append("</g></svg>")
    return "\n".join(out) + "\n"


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--sections", default="", help="comma-separated section titles")
    args = ap.parse_args()
    sections = {s for s in args.sections.split(",") if s}
    lines = sys.stdin.read().rstrip("\n").split("\n")
    sys.stdout.write(svg(keep(lines, sections)))


if __name__ == "__main__":
    main()
