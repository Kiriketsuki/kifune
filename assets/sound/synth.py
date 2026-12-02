#!/usr/bin/env python3
"""Build the five kifune UI cues from code.

The script synthesises each cue as stereo PCM, adds three short harbour
reflections, and writes one file per cue. With ffmpeg on PATH it writes
Ogg Vorbis files. Without ffmpeg it writes WAV files, and you encode them
with the command in README.md. It needs Python 3.9 or later and numpy.

Usage: synth.py [OUT_DIR]

OUT_DIR defaults to the folder that holds this script.
"""
from __future__ import annotations

import argparse
import shutil
import subprocess
import tempfile
import wave
from pathlib import Path

import numpy as np

RATE = 24000
CUE_SECONDS = 3.4
# The seed keeps the surf noise in the reap cue the same on each run.
SEED = 81
# Each cue is a short motif of MIDI notes, 0.19 s apart.
MOTIFS = {
    "start": [50, 57, 62],
    "link": [81, 88],
    "pass": [69, 73, 76, 74],
    "fail": [69, 65, 62],
    "reap": [74, 69, 64, 50],
}
BELL_CUES = ("link", "pass")
REFLECTIONS = [(0.119, 0.18), (0.243, 0.11), (0.419, 0.065)]


def voice(buf: np.ndarray, rng: np.random.Generator, at: float, midi: int,
          length: float, tone: str, amp: float, pan: float) -> None:
    """Adds one note to buf. The tone is wood, bell or surf."""
    start = round(at * RATE)
    t = np.arange(min(round(length * RATE), len(buf) - start)) / RATE
    phase = 2 * np.pi * 440 * 2 ** ((midi - 69) / 12) * t
    if tone == "surf":
        noise = np.convolve(rng.normal(size=len(t)), np.ones(32) / 8, mode="same")
        s = noise * np.sin(np.pi * t / length) ** 2
    else:
        ratio = 2.71 if tone == "bell" else 3.98
        s = (np.sin(phase) + 0.55 * np.sin(ratio * phase) * np.exp(-6 * t)
             + 0.16 * np.sin(6.1 * phase) * np.exp(-15 * t))
        s *= np.exp(-5 * t / length) * np.minimum(1, t / 0.006)
    gains = np.sqrt([(1 - pan) / 2, (1 + pan) / 2])
    buf[start:start + len(t)] += (amp * s)[:, None] * gains


def render(name: str) -> np.ndarray:
    """Returns the stereo samples of one cue, in the range -1 to 1."""
    rng = np.random.default_rng(SEED)
    buf = np.zeros((int(RATE * CUE_SECONDS), 2))
    tone = "bell" if name in BELL_CUES else "wood"
    for j, note in enumerate(MOTIFS[name]):
        voice(buf, rng, 0.08 + j * 0.19, note, 1.5, tone, 0.25, j * 0.2 - 0.3)
    if name == "reap":
        voice(buf, rng, 0.08, 0, 2.8, "surf", 0.22, 0)
    # Each reflection crosses to the other channel.
    for delay, gain in REFLECTIONS:
        n = int(delay * RATE)
        buf[n:] += gain * buf[:-n, ::-1]
    fade = RATE // 8
    buf[-fade:] *= np.linspace(1, 0, fade)[:, None]
    return np.tanh(buf * 1.7)


def write_wav(path: Path, samples: np.ndarray) -> None:
    with wave.open(str(path), "wb") as out:
        out.setparams((2, 2, RATE, 0, "NONE", ""))
        out.writeframes((samples * 31500).astype("<i2").tobytes())


def encode_ogg(ffmpeg: str, wav: Path, ogg: Path) -> None:
    subprocess.run(
        [ffmpeg, "-v", "error", "-y", "-i", str(wav), "-c:a", "libvorbis",
         "-q:a", "4", "-map_metadata", "-1", "-fflags", "+bitexact",
         "-flags:a", "+bitexact", str(ogg)],
        check=True,
    )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("out_dir", nargs="?", default=Path(__file__).resolve().parent,
                        type=Path)
    out_dir = parser.parse_args().out_dir
    out_dir.mkdir(parents=True, exist_ok=True)
    ffmpeg = shutil.which("ffmpeg")
    with tempfile.TemporaryDirectory() as tmp:
        for name in MOTIFS:
            wav = Path(tmp) / f"{name}.wav"
            write_wav(wav, render(name))
            if ffmpeg:
                encode_ogg(ffmpeg, wav, out_dir / f"{name}.ogg")
            else:
                shutil.copyfile(wav, out_dir / f"{name}.wav")
    kind = "ogg" if ffmpeg else "wav (ffmpeg not found)"
    print(f"synth.py: wrote {len(MOTIFS)} cues as {kind} to {out_dir}")


if __name__ == "__main__":
    main()
