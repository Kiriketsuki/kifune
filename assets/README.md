# Assets

Each asset is original work. Run `bash scripts/assets.sh` to rebuild every generated file from its source. The script needs `resvg`, Python 3.11 or later with Pillow, and the kiconmaker CLI (set `KICONMAKER` to its path).

| Asset | What it is | Source | How the build makes it |
|---|---|---|---|
| `brand/boat.txt` | The kifune boat sprite, a 32x32 character map. | Hand-drawn. | Edit it by hand. |
| `brand/build.py` | The brand generator: palette, pixel font, banner timeline. | Hand-written. | Edit it by hand. |
| `brand/mark.svg` | The kifune mark: a wooden boat with plank boards, a raised bow and one lug sail. | `brand/boat.txt` | `build.py` writes one path per colour. |
| `brand/banner.svg` | Animated pixel banner, 1280x320, 8 s loop. A boat links to a sandbox cloud, runs one job, and the cloud dissolves. | `brand/build.py`, `brand/boat.txt` | `build.py` writes CSS keyframes with `steps()` timing. |
| `brand/banner.gif` | The same banner as a GIF, 20 frames per second. Use it where SVG animation does not run. | `brand/build.py`, `brand/boat.txt` | `build.py` draws each frame with Pillow from the same timeline. |
| `brand/social.svg` | Source of the social preview card, 1280x640. The text is pixel geometry, so the card needs no font. | `brand/build.py`, `brand/boat.txt` | `build.py` writes it. |
| `brand/social.png` | The social preview card. Upload it in the repository settings. | `brand/social.svg` | `resvg` renders it. |
| `icons/icons.toml` | Style file for the feature icons. | Hand-written. | Edit it by hand. |
| `icons/src/*.svg` | Feature icon sources: sandbox, idle-timer, allowlist, install, link, doctor. | Hand-drawn geometry. | Edit them by hand. Check with `kiconmaker lint`. |
| `icons/build/*.svg` | Built icons that use `currentColor`. | `icons/src/*.svg` | `kiconmaker build` writes them. |
| `icons/build/light/*.svg` | Icons with the dark wood ink `#3d2412`, for the light theme. | `icons/build/*.svg` | `assets.sh` replaces `currentColor`. |
| `icons/build/dark/*.svg` | Icons with the sail cream ink `#f4e8cc`, for the dark theme. | `icons/build/*.svg` | `assets.sh` replaces `currentColor`. |
