---
name: orogen-shape-ground
description: >-
  Reshape the ground of a place in Orogen through `earth/shapes.txt` while the engine
  runs, above all to match a photograph: find its camera, turn its pixels into points of
  a crest, a valley or a wall, and compare. Use when asked to edit a location, dune,
  ridge, peak, cliff, valley or skyline, or to make a place look like a picture of it.
---

# Orogen Shaping the Ground of a Place

The head of `earth/shapes.txt` tells how a shape is written; `ARCHITECTURE.md`, Shaping the ground, how it grows. Nothing is baked or built: a save shows within a second or so. All pictures below come from [`shape.py`](shape.py), whose head describes its four commands. Build once with `./play.sh build`; the script starts the engine itself.

```bash
S=.agents/skills/orogen-shape-ground/shape.py
```

## 1. Choose the right tool

- A survey finer than 30 m exists for the place: add it to `earth/sights.txt` instead. It beats any drawing.
- Lakes, rivers and their banks: `earth/edits.txt`.
- Colour, rock, snow, trees and light follow from rules, not from a shape. Judge a shape by its outlines and by where light turns to shadow.

## 2. Fix the camera first

A wrong camera cannot be mended by moving ground. The photo goes to `references/photos/NAME.jpg`, its source to `SOURCES.md`, and its pose to `poses.json`: `lat`, `lon`, `alt` (metres above the sea, which holds the camera still while the ground changes), `bearing`, `pitch`, `roll`, `fov` (vertical: `2·atan(12 / focal length)` for a level picture, in mm of 35 mm film), `day`, `hour` by the shadows, `weather`.

1. Guess it from the metadata, the caption or the map. Then `python3 $S look NAME /tmp/look.jpg`, and look at the picture.
2. If red outlines lie beside the same ridges in the photo, pair four or more far-off features, spread over the whole frame. Use ground that the survey has right, not the part to be reshaped: `python3 $S pose NAME 1044,666=916,611 1594,1159=1483,1048 ...`, first the photo's pixel, then ours.
3. Put the pose it prints into `poses.json`, and repeat until distant ridges coincide. A pair that stays far off is a wrong pair, or ground that differs.

## 3. See what stands there

- `python3 $S look NAME /tmp/look.jpg 380,340,560,315` enlarges a part. Read pixels off such parts, never off the whole frame.
- `python3 $S map LAT,LON,ALT /tmp/map.jpg 1300` shows the ground from above, with heights. It tells how far away a ridge is, which one stands in the way, and what a reach would swallow.
- Keep both as they were before the first edit.

## 4. Draw it

```bash
python3 $S points NAME new 655,395 690,440                             # begins a shape, its first point on our ground
python3 $S points NAME dune-45 --faces 29,30 862,802@560 1016,493~ 1060,443~ 937,312@1220
```

A pixel is only a ray; the skill lies in saying how far along it the ground is. From the surest to the least sure:

- **Nothing:** our ground is right there. **`@METRES`:** read off the map, or off a neighbouring pixel's answer. A skyline across the view lies about as far away as the ground just below it.
- **`~`:** a crest that climbs away from the camera. Fix its foot and its top, and each bend that the map shows; the pixels between find their place on an even climb.
- **`^UP`:** a foot on a plain of known height. At a grazing view one pixel is a hundred metres, so check it against the map.

Then paste the points without their remarks, save, `look`, and correct. Faces lie to the left and right of whoever walks the line in the order of its points.

| Wanted | How |
|---|---|
| Dune | One crest from the foot to the top and down behind, faces 29 to 32. |
| Shoulders on the skyline | Further crests of the same shape that begin at its top, faces 20 to 25. |
| Horn, cliff, mesa | First a broad crest for its pedestal, faces 35 to 40, then the skyline as a crest with faces 70 to 80. |
| Old ground before or behind it | A valley (both faces negative) as the first line, so that the crests after it stand. |
| Even plain | A shape whose line runs well below the ground, faces 1: only its smooth base shows. |

- **REACH takes away everything within it** and puts in a smooth base from the heights at its rim. Wide enough to swallow the old lumps at the foot, narrow enough to spare the neighbours, for whatever is lost must be drawn again. The outer third blends into the old ground, which therefore still stands there.
- **Run each line on** past what is seen and into the ground. Its ends blend over its reach, or a third of its length if that is less.
- **Behind a peak the crest must sink below the line of sight**, or the peak shows a flat top. Points hidden by the ground are hollow in `look`.
- **No crest may climb as steeply as its faces fall.** `points` tells each climb. For a sheer end, end the line there or make the faces steeper.
- Five to twenty points draw a crest. More of them only copy the errors of reading.

## 5. When it does not fit

Compare the red outline with the photo's, and look at the map with the shape on it.

- The outline does not move: other ground stands before it. Find it on the map along the green lines of the photo's view, then widen the reach or cut a valley.
- The outline fits, but light and shadow part elsewhere: the crest is too near or too far. Move its points along their rays with another `@METRES`.
- Nothing changes at all: `target/orogen.log` tells of a mistake as `earth/shapes.txt:LINE`, where LINE is that of its shape. The ground stays as it was until that is mended.

## 6. Finish

- Look at it from elsewhere too: from above, from behind and on foot (`orogen-hot-loop`), for a photo hides its far side. The edge of the reach must not show.
- `python3 references/photos/compare.py /tmp/all.jpg NAME` lays the two side by side without marks.
- Commit `earth/shapes.txt` with a comment above the shape that says what it is and after which photo. Commit its pose and source too. Git ignores the photo itself, for it is not ours to publish: bring it over with `land references/photos/NAME.jpg`.

By hand, F3 in the window adds the ground in the middle of the view to the last line of the file. Write a new `crest` first, or it continues the old one.
