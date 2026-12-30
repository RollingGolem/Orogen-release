---
name: orogen-visual-review
description: >-
  Screenshot-driven visual review, before/after comparison, and artifact-fixing
  workflow for Orogen. Use when inspecting renders, fixing visual bugs, tuning
  biomes/materials/lighting/water/flora, or preparing before/after review shots.
---

# Orogen Visual Review & Artifact-Fixing Workflow

Use `orogen-hot-loop` (`ctl shot --auto`) so every capture iteration takes seconds instead of a cold start.

## 1. Lock a baseline before editing

1. Capture matched "before" PNGs for every target pose (from `ARCHITECTURE.md` plus any user-provided coordinates) before making edits.
2. Save comparison sets cleanly (e.g. `/tmp/orogen-review/{before,after}/` during iteration; move final sets to `target/captures/` only when presenting them).

## 2. Always verify across four scales

One altitude hides most artifacts.

- **Close-up (1.8–5 m above ground):** catches square distant-plant dots, ribbon-like grass, paving-stone rock chips, bark/leaf silhouette flaws, root-flare shelves, and shoreline gravel/water seams.
- **Mid-oblique (25–120 m):** catches stand density, mid-story voids, river-bank color bleeding, water creases, and lighting/fog transitions.
- **High overview (200–400 m):** catches polka-dot tree grids, flat inland sand blobs, unnatural tint carpets, angular river bends, and canopy-shell mismatches.
- **From the air and from space (3, 30, 400 and 20,000 km):** catches seams between levels, forests with hard edges, wrong far colours, haze and exposure.

## 3. Run cross-biome regression checks

A fix for one biome often breaks another. Capture a wet forest, a dry canyon, snow and a coast from the views of `ARCHITECTURE.md` as well.

## 4. Failure modes to avoid

- **Look at the PNGs themselves.** Never declare a visual fix done from hashes, logs, or compile success alone.
- **Obstructed reference cameras after ecology edits:** Changing placement or re-rolling vegetation can put a trunk or branch directly in front of a saved pose. Keep the exact matched pose for apples-to-apples comparison AND add a nearby clear angle so the subject is visible.
- **Shifted ground height after terrain edits:** `--pos latitude,longitude,height` sets height *above ground*. Hold the camera above the sea with `--alt` when the ground below it changes.
- **Frozen-frame blind spots:** `--shot` holds clock, wind, and animation at zero. If you changed water ripples, wind sway, clouds, or temporal reprojection, check a live or moving-camera run too.
- **Color/value over-saturation:** Avoid uniform yellow-green lawns, flat smoothstep sand/turf blobs, solid-color regional tint carpets, and salt-and-pepper species noise.
