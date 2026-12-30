---
name: orogen-vulkan-perf
description: >-
  Vulkan validation, Slang shader hygiene, 60 FPS / native 4K benchmarking, and
  pre-push verification checklist for Orogen. Use when modifying GPU passes,
  descriptors, barriers, shaders, or finalizing work before committing/pushing.
---

# Orogen Vulkan Validation, Shader Hygiene & 60 FPS Gate

## 1. Shader & Vulkan traps to avoid

- **Each shader has a SPIR-V module of its own:** `slangc` miscompiles mesh shaders that share one, and `spirv-val` finds nothing wrong with them.
- **Look at stone after an edit to `Scan`:** a sixth field in that struct turned every stone black, without a complaint from `slangc` or the validation layers. Keep what a layer needs besides in a table of its own.
- **One source for layouts and records:** `catalog/passes.rs`, `layout.rs`, `records.rs` and `shared.rs` give Rust, C and Slang the same sizes, records and slots. `engine/build.rs` writes the header for C. Still synced by hand, among others: the order of the fields in the ground word, the canopy texel, the rock atlas UV, and `catalog/joints.rs` with `joints.slang`.
- **Global names** are one of a kind across all shader files, or `slangc` reports a conflict where a shader reaches both.
- **New shader entry points** are found by themselves in `engine/shaders/*.slang`. A pipeline for one is a line in the table of `engine/native/gpu.h`.
- **Vulkan features:** `create_device` in `engine/native/device.c` enables exactly those listed there. Test with the validation layers before relying on another.
- **A pass lasts as long as its longest chain:** rays that a thread sends one after another keep a few waves busy and all others waiting, and the time shows in the passes behind it. Give each ray a lane, as `lightCells` does.
- **Leaving:** the program ends with `_exit`, which skips exit handlers. The driver's own do not survive while its threads still compile.

## 2. Validation & verification gate

```bash
# 1. Fast checks (seconds)
cargo check
cargo test --release
./play.sh build && target/orogen shaders

# 2. Vulkan validation (whenever passes, barriers, bindings or image formats changed)
# Needs Fedora's vulkan-validation-layers. Without it the loader skips the layer and the run looks clean.
VK_INSTANCE_LAYERS=VK_LAYER_KHRONOS_validation target/orogen \
  --pos 36.0617,-112.1077,250 --look -14,-13 --weather off --shot /tmp/val.png

# 3. Native 4K 60 FPS performance gate (moving camera)
target/orogen --pos -3.1,-60.0,30 --look 60,-8 --weather off --size 3840,2160 --bench 10
```

Target on the RTX 5080 at native 4K: **a solid 60 FPS** (no frame over 16.6 ms). Report average FPS, median, p99, max, and frames exceeding 16.6 ms. Watch `PAIRS`, `SLABS` (`1024`), chunk limits, and `detailWeight` fade distances (bark ≤ 15 m, leaf scans ≤ 10 m) when close-up frame times rise.

A bench waits for a turn alone among Orogen's engines. See that nothing else computes on the GPU either (`nvidia-smi pmon -c 1`): another job makes every pass slower, and a bench may never settle. Bench once per merge, all views from one server (`ctl shot --bench S`), not per edit.
