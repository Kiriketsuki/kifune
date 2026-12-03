# Passage atlas

Explore when sandbox work happened, which voyages overlapped and how each ended. Open `index.html` directly in a modern browser. The fleet chart runs offline and the voyage view uses WebGL.

## Open an export

```sh
kifune stats --export > events.jsonl
```

Drop the file anywhere on the atlas or choose **Import log**. The browser reads it locally and keeps the projected readings in memory until you close or reload the page. The same reader accepts a local events.jsonl. It skips export metadata, explicit requests and malformed lines. The chart uses passage numbers in place of repository and account names.

## Read the chart

Follow the spiral from the earliest departure at its centre. Each sail represents a sandbox history or an individual launch attempt. Overlapping observed lifetimes form a convoy and share a station. Larger sails indicate higher cost within the selected log. The legend gives each recorded outcome a colour. Older logs supply a teardown reason, so the chart can show **Released** or **Reaped** even when the job outcome is unknown.

Select a sail, or choose a passage number and **Board**. The camera descends to the hull for link, holds over the swells during work and rises as the sandbox dissolves. Each available chapter plays for eight seconds. Event-local time sets the daylight. A failed launch, failed job or rollback brings a storm. The footer shows the measured link step, activity span, sandbox lifetime and USD cost. A dash marks a missing measurement. **F** toggles frame rate and render scale. **Pause** freezes the scene. Reduced-motion preferences start it paused.

## Fixtures and adoption

The bundled fleet contains the 58 histories with up, delegate and down records from the stats test fixture. The incident folio contains the six failed launches. Importing the full fixture export also shows partial histories and teardown-only records. Duplicate teardowns follow the CLI's preference for a known cost, then a reason other than gone, then the earliest timestamp.

The viewer can ship as a static directory alongside the stats documentation. It needs no server, package installation, changes to the export format or access to a running sandbox. `records.js` joins the version 1 JSON lines, `fleet.js` plots the chart, and `ocean.js` renders the camera, wave mesh, sky and hull. The screenshots in `media/` show the bundled fixture. A 17 s H.264 recording of one passage ships with the v0.4.2 release, not in the repository.

[Watch the passage](https://github.com/Kiriketsuki/kifune/releases/download/v0.4.2/passage.mp4) (v0.4.2 release asset) · [Fleet chart](media/fleet.png) · [Link](media/link.png) · [Work](media/work.png) · [Release](media/release.png) · [Storm](media/storm.png)

## Harbour Radio

[Harbour Radio](audio/README.md) plays the same export as music. Each sandbox is a boat, and each step has its own motif. Open `audio/index.html`.
