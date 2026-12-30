---
name: orogen-hot-loop
description: >-
  Fast edit-reload-screenshot loop for Orogen: `ctl` starts a server when it needs
  one, which reloads shaders in place, becomes its own new build for any other edit,
  and takes pictures. Use whenever iterating on shaders, assets, worldgen, or
  engine visuals instead of cold-booting `--shot`.
---

# Orogen Hot-Reload & Fast Iteration Loop

## 1. Build once

`./play.sh build`. There is no server to start or to stop: `ctl shot`, `film`, `pose` and `forecast` start one if none answers, in a second or two. It leaves 30 s after its last command, for it holds some 7 GB of video memory and 2 GB of RAM.

- Each copy of the project has its own, on `target/orogen.sock`, which logs to `target/orogen.log`.
- Engines share the GPU by themselves, so write no locks or queues around them. A benchmark waits until it is alone, pictures wait for it to end, and an engine that finds too little video memory waits up to two minutes for others to leave. Two fit at once.
- A new server knows nothing of an earlier `ctl pose`. Give each shot its whole pose.

For a window you control, run `./play.sh --watch`: shaders reload as you save them, and `F8` toggles that. `F5` takes in whatever was edited, as `--auto` does below. Shapes of the ground need neither.

## 2. Edit, then take a picture

```bash
target/orogen ctl shot --auto --pos 36.0617,-112.1077,250 --look -14,-13 --weather off /tmp/canyon.png
```

`--auto` compares the sources with what runs and does the least that brings it up to date:

| Edited | What happens |
|---|---|
| `engine/shaders/*.slang` | Those that the edit reaches are compiled and swapped in: under a second for a function of one pass, a few for one that most use. |
| Any Rust or C source, a scan or a texture | `play.sh build`, then the program becomes the new one at the same pose, about four seconds in all. An edit in `assets` takes a second or two more for the models that it changes, and one that shapes all clusters (`SHAPING` in `engine/main.rs`) five. |
| `earth/shapes.txt` | The tiles about what changed grow again in place, in half a second. The engine notices the save by itself, and tells how long it took. |
| `earth/edits.txt` | The patches around what changed are baked, in four seconds, and the program starts again on them at the same pose. The streams that this changes follow 15 seconds later: ask again, or run with `--watch`. `target/bake.log` tells how far they are. |

A build that fails leaves the old program running and answers with the compiler's complaint.

## 3. `ctl` commands

- `--light NAME` in any pose chooses the way of lighting (`ARCHITECTURE.md`, Lighting).
- `ctl reload` brings the program up to date without a picture.
- `ctl pose` moves the camera, with the arguments of a pose from `README.md`: `--pos`, `--alt`, `--look`, `--fov`, `--roll`, `--day`, `--hour`, `--weather`, `--wind`, `--light`. What you leave out of a new place is as the server was started, not as the last pose had it. Without a place, look, `--fov` or `--roll` the present view stays.
- `ctl shot [--auto] [POSE...] [--settle N] [--walk s] [--size w,h] [--cut l,t,w,h] [--develop ...] [--grade ...] [--behind FILE] OUT.png` waits for streaming and 64 settled frames, or N. The same pose always gives the same picture. `--light paths --settle 1000` shows what the light should be. `--behind` writes what each pixel shows: metres along the view as an f32, 0 in the sky, and the visibility id as a u32.
- `ctl shot --bench S ...` times S seconds of a moving camera instead, so one warm server measures many views. The report ends with the GPU milliseconds of each pass: the mean, the longest and those of the slowest frame. With `--fly V` it flies ahead at V m/s and keeps its height over the ground. Given a path too, it takes steps of 1/120 s and saves the last frame, so that two builds can be compared in motion. On foot (height 0) it goes where the keys held by `ctl press` lead, so that a wade or a jump can be filmed.
- `ctl film --bench S --rate R [--pan begins,lasts,bearing,pitch,fov] POSE... FOLDER` keeps every frame of S seconds, R of them to a second, as `10001.png` and on. The same pose and time give the same drops and lightning. `--lead N` first runs N frames that it does not keep: 60 let the exposure settle. `--track FILE` moves the camera, a line for each frame: `latitude,longitude,elevation,bearing,pitch,fov,hour` in degrees, metres above the sea and hours. Where the hours race, use `--light streamed`, for the other ways gather light too slowly, and a rate K times higher with `--every K`, which keeps one frame in K: shadow maps are drawn a part at a time and would show it.
- `ctl forecast` tells the climate and the rock at the camera, and its weather of the next two days.
- `ctl tap|press|release KEY`, `ctl point|click X,Y`, `ctl drag X,Y,X,Y`, `ctl scroll NOTCHES` are real input to a server that runs (`ctl pose` starts one), for testing flight, the menu and the map. `tap f1` turns on the readout, which `--serve` starts without.
- `ctl tap f2`, `ctl type TEXT`, `ctl tap enter` file a feedback report (see `ARCHITECTURE.md`).
- `ctl status` prints the title bar, `ctl quit` ends the server.

A server stops drawing 5 s after its last command and leaves after 30 s, unless a key is held or it was started with `--watch`.

## 4. Failure modes to avoid

- **`cargo check` does not compile shaders.** `target/orogen shaders` does.
- **Batch poses through `ctl`**, not `--shot`, which starts the engine for each picture.
- **Always give a nested compositor its own D-Bus session:** `dbus-run-session -- kwin_wayland --virtual --socket NAME ...`. On the desktop's bus, its exit deactivates every KWin shortcut of the live session, Alt+Tab included.
