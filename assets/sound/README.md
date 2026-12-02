# kifune sound cues

Five short UI cues. Each one is about 3.4 s long, stereo, 24 kHz Ogg Vorbis.

| File | Cue | Sound |
|---|---|---|
| `start.ogg` | A run starts | Three wooden knocks climb a fifth and an octave |
| `link.ogg` | The sandbox links | Two bells, a fifth apart |
| `pass.ogg` | The job passes | Four bright bells climb a major chord and step back |
| `fail.ogg` | The job fails | Three wooden knocks fall to the root |
| `reap.ogg` | The sandbox goes away | Four falling knocks over a wash of surf |

[docs/sound.md](../../docs/sound.md) describes how a future `--sound` flag uses them.

## Build the cues again

`synth.py` makes each cue from code. It needs Python 3.9 or later and numpy.

```sh
python assets/sound/synth.py
```

With ffmpeg on PATH, the script writes the five `.ogg` files next to
itself. The same inputs give the same bytes. Without ffmpeg, it writes WAV
files. Encode each one with this command:

```sh
ffmpeg -i start.wav -c:a libvorbis -q:a 4 -map_metadata -1 -fflags +bitexact -flags:a +bitexact start.ogg
```

## Licence

The cues use no recorded samples and no outside sound sources. `synth.py`
makes them from sine waves, triangle waves and seeded noise.

The sound files in this folder are dedicated to the public domain under
[CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/). You can copy,
change and use them for any purpose, with no permission and no credit.
`synth.py` is code, and it uses the licence of the kifune repository
(see [LICENSE](../../LICENSE)).
