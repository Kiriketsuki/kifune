# Harbour Radio

Harbour Radio plays a kifune stats log as music. Each sandbox is a wooden
boat. Each step, job and teardown has its own short motif. Open
`index.html` in a browser and press **Cast off**. The page runs offline
with the browser's Web Audio API. It loads nothing from the network.
Headphones make each boat easier to follow.

## Listen first

The voyage suite and the screen recording ship with the v0.4.2 release,
not in the repository.

- [Voyage suite](https://github.com/Kiriketsuki/kifune/releases/download/v0.4.2/voyage-suite.ogg): a 75.6 s stereo recording of
  the four-boat [fixture](events.jsonl).
- [Screen recording](https://github.com/Kiriketsuki/kifune/releases/download/v0.4.2/harbour-session.mp4): 34 s of the page, with
  the matching part of the suite. It starts at 0:27 on the suite clock.
  A pass sounds at 0:32, a fail at 0:39 and a rollback squall at 0:41.
- Screenshots: [two boats under sail](media/twin-boats.png) and
  [a rollback crossing](media/crossing.png).

## Play your own log

```sh
kifune stats --export > events.jsonl
```

Drop the file on **Drop or browse JSONL**. The page reads the file in
memory and keeps nothing. It skips the `private_owners` line and any
`explicit` line in the export, because they hold no voyage. It also skips
other record kinds, other versions and malformed lines, and it shows the
count of skipped lines. The page shows boat numbers, not repository or
account names.

- The time slider moves the music and the boats together.
- **Next event** skips the silence between records, overnight gaps too.
- **Cadence** plays each outcome as a pass or a fail. **Follow log** goes
  back to the recorded outcomes. An outcome with no label stays open.
- The **Signal locker** plays the five UI cues from
  [`assets/sound/`](../../../assets/sound/README.md).

## How the score works

An `up` record holds its end time. The score subtracts `total_ms` to find
the start, then gives each step its logged time. A `delegate` phrase
spans the recorded thread activity. An outcome rings for 2.4 s before the
teardown. When a sandbox has more than one `down` record, the score uses
one. It prefers a record with a cost, then a reason other than gone, then
the earliest time.

| Step | Instrument and motif |
| --- | --- |
| guard | A hollow low knock answers itself a fifth up. |
| t3-version | A glass tuning fork climbs three pitches. |
| create | Four mallet pitches build the hull. |
| wait-ready | A reed swells, dips and rises. |
| install-t3 | A five-note wire arpeggio turns like a rigging wheel. |
| settings | Three short wooden notes step down. |
| serve | A low horn climbs a fourth and a fifth. |
| host | A flute calls across a perfect fifth. |
| pair | A wire string moves between two registers. |
| link | Bells climb a fifth and an octave. |
| probe-repo | A glass sounding line falls below its root. |
| gh-token | Four plucked pitches turn around the root. |
| rollback | Falling pitches, filtered noise, low hits and wire cracks cross the stereo field. |

The latest link time sets the pulse, from 104 down to 62 BPM. The pass
rate picks the third of the chord, and above 60 % it adds a higher voice.
A second launch on the same local day adds offbeat knocks. A fourth adds
a glass subdivision. Logged cost raises a low D drone. Each boat has its
own place in the stereo field. The sail moves through each step, the
cloud forms at create and breaks up at teardown, and the output level
lifts the water.

## Sources

All sounds are synthesised in the page. The rack uses oscillators, seeded
noise, filters, envelopes, stereo panning and one delayed reflection.
The sail is the kifune pixel-art mark. The harbour is drawn on a canvas.

To record the voyage suite again, run this in the page's developer
console. It saves a WAV file. Encode it with
`ffmpeg -i voyage-suite.wav -c:a libvorbis -q:a 5 voyage-suite.ogg`.

```js
const suite = Harbour.compile(Harbour.parse(document.getElementById('fixture').textContent).rows);
const wav = await suiteWave(suite);
const link = document.createElement('a');
link.href = URL.createObjectURL(wav);
link.download = 'voyage-suite.wav';
link.click();
```
