---
name: orogen-worldgen-assets
description: >-
  Invariants, seam checks, and fast iteration workflow for editing `worldgen`,
  `assets`, and `catalog` in Orogen (the measured Earth, finer relief, rivers, ecology,
  placement, procedural trees/understory, and scanned rocks).
---

# Orogen Worldgen, Ecology & Procedural Asset Workflow

## 1. Fast iteration

See `orogen-hot-loop`: `target/orogen ctl shot --auto ... OUT.png` rebuilds and shows any edit to `worldgen`, `assets`, `catalog` or `earth/edits.txt` in seconds. After an edit to a rule in `earth/` run `target/orogen bake`.

- `target/orogen sheet /tmp/species 1 3` draws every species in catalog order, one picture for each of these variants, without the GPU.

## 2. Hard worldgen invariants

1. **Zero tile-boundary seams (parent-only determinism):**
   - Every tile must depend strictly on its parent tile and deterministic world-space coordinates/hashes, never on tile-local indices or a fallback index `0`.
   - Files count as the parent: a baked record must read to the same bits from both sides of an edge, so bakers resample with one filter for all tiles of a level.
   - Run `cargo test --release` after edits to terrain or to a baker.
2. **Terrain, water, and vegetation must share one water surface:**
   - Never propagate water elevations asymmetrically between terrain amplification, water rendering, and ecology placement: whoever takes the highest water of the neighbours must do so in all three.
3. **Landform-coupled ecology & shade responses:**
   - Avoid blanket `1 - shade` culls that kill shade-loving understory (ferns, fallen logs, saplings) under closed canopies.
   - Distinguish coastal shores from inland riverbanks/floodplains so flat inland lowlands don't turn into beach sand blobs.
4. **Noise & animation wrap continuity:**
   - Keep noise/parcel periods aligned to whole cycles of `DETAIL_PERIOD` and `CLOUD_PERIOD` so scrolling/animation never pops.

## 3. Asset & catalog invariants

- **Geometry pitfalls to inspect in close-ups:** flat horizontal root-flare shelves at tree bases, stubby 45° branches, sawtooth leaf-to-bark vertex transitions, thin trunk collision radii, and smeared fallen-log UVs.
- **Adding a species or a biome:** follow the checklists in `ARCHITECTURE.md`.
- **Determinism checks:** run `worldhash` twice, and `modelhash` twice with `rm -r target/orogen-cache/{models,shapes}` in between, for it hashes the models that it finds there. A refactor must keep both hashes.
