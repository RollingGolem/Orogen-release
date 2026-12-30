# /// script
# requires-python = "==3.12.*"
# dependencies = ["numpy==2.2.6", "opencv-python-headless==4.12.0.88", "ispc-texcomp==1.0.1"]
# ///
"""uv run assets/materials/pack.py [directory of cached downloads]

Headerless, layer then mip (2048 down to 1), top row first.
BC7 sRGB color + linear AO, BC5 UNORM OpenGL XY, BC5 UNORM roughness + height (white high).
Leaves use AO for transmission and height for silhouette coverage.
What sprays and leaves open into near the eye goes to engine/shaders/sprigs.slang.
The wide scans follow the others in files of their own.
"""

import hashlib
import json
import sys
import tomllib
from concurrent.futures import ProcessPoolExecutor
from io import BytesIO
from pathlib import Path
from urllib.request import Request, urlopen
from zipfile import ZipFile

import cv2
import numpy as np

ROOT = Path(__file__).resolve().parent
PASTURE = "rocky_terrain_02"
SPRIGS = 4
sys.path.insert(0, str(ROOT.parent))
from texture import SIDE, encode


def bleed(pixels, opacity):
    # Extend RGB and normals under transparent texels before filtering.
    solid = cv2.erode(opacity, None) >= 0.99
    _, nearest = cv2.distanceTransformWithLabels(
        (~solid).astype(np.uint8), cv2.DIST_L2, 5, labelType=cv2.DIST_LABEL_PIXEL
    )
    pixels = pixels[solid][nearest - 1]
    pixels[:, :, 8] = opacity
    return pixels


def unwrap_leaf(pixels, midrib):
    opacity = pixels[:, :, 3]
    rows = len(opacity)
    y = np.arange(rows)
    rib = np.interp(y, np.linspace(0, rows - 1, len(midrib)), midrib)
    _, labels = cv2.connectedComponents((opacity > 0.5).astype(np.uint8))
    opacity = opacity * (labels == labels[rows // 2, int(rib[rows // 2])])
    iy, ix = np.nonzero(opacity)
    half = np.abs(ix - rib[iy]).max() * 1.025

    pixels = bleed(pixels, opacity)
    pixels[:, :, 5] *= -1  # Flipping base to row zero also flips OpenGL Y.

    u = np.linspace(-1, 1, SIDE)
    v = np.linspace(rows - 1, -0.045 * rows, SIDE, dtype=np.float32)[:, None]
    x = np.interp(v, y, rib) + u * half
    blade = cv2.remap(pixels, x.astype(np.float32), np.broadcast_to(v, x.shape),
                      cv2.INTER_LINEAR, borderMode=cv2.BORDER_REPLICATE)
    blade[v[:, 0] < 0, :, 8] = 0

    # Estimate extinction along the pale, raised veins and tapering midrib.
    red, green, _, _, nx, ny, *_ = cv2.split(blade)
    def blur(a, sigma):
        return cv2.GaussianBlur(a, (0, 0), sigma * SIDE / 1024)
    contrast = (blur(red, 1.3) - blur(red, 9)) / (0.06 + blur(red, 9))
    hue = red / (green + 0.06)
    curve = np.gradient(blur(nx, 1.8), axis=1) - np.gradient(blur(ny, 1.8), axis=0)
    veins = 1.7 * contrast + 2.3 * (blur(hue, 1) - blur(hue, 9)) + 6 * abs(curve)
    rib = np.exp(-np.square(u / np.linspace(0.031, 0.004, SIDE)[:, None]))
    blade[:, :, 3] = np.maximum(0.15, 0.94 - 0.68 * veins.clip(0, 1) - 0.6 * rib)
    return blade


def strokes(seed):
    """The needles of a sprig in a spiral around its twig, from the farthest to the nearest, on a card 256 wide and 1024 long."""
    rng = np.random.default_rng(seed)
    u = rng.uniform
    count = rng.integers(72, 100)
    phase = np.arange(count) * 2.399963 + u(-0.2, 0.2, count)
    for i in np.argsort(np.append(np.sin(phase), 0)):
        if i == count:
            yield 0, 900, 0, 0, 0, 8, np.array([0.19, 0.13, 0.054]), 0, u(-0.17, 0.17)
            continue
        start = int(36 + i * 846 / count + u(-6, 6))
        end = min(int(start + u(82, 210)), int(u(946, 1016)))
        span = min(end / 370, (1024 - end) / 654)
        out = span * u(82, 126)
        reach = np.cos(phase[i]) * out
        tone = np.array([0.082, 0.17, 0.056]) * u(0.73, 1.24)
        tone *= (2.45, 0.78, 0.54) if u() < 0.038 else (u(0.75, 1.29), 1, u(0.68, 1.45))
        bend, front = reach * u(-0.6, 0.8), np.sin(phase[i])
        yield start, end, reach, front * out, bend, u(3.5, 6.6), tone, front, u(-0.17, 0.17)


def sprig(seed):
    """Project the tapered needles, base at row zero."""
    pixels = np.zeros((SIDE, SIDE // 4, 9), dtype=np.float32)
    scale = SIDE // 1024
    y, x = [(a + 0.5) / scale - 0.5 for a in np.ogrid[:SIDE, :SIDE // 4]]
    fleck = np.random.default_rng(seed + 41).standard_normal(pixels.shape[:2], dtype=np.float32)
    for start, end, reach, _, bend, width, tone, front, turn in strokes(seed):
        stem = start == 0
        rows = slice(start * scale, end * scale)
        t = np.maximum(0, (y[rows] - start) / (end - start))
        slope = (reach + bend * (1 - 2 * t)) / (end - start)
        radius = width * np.sqrt(1 + slope**2) * (1 - (0.7 * t if stem else 0.14 * t + 0.86 * t**8))
        root = 1 - np.minimum(t * 6, 1)
        if not stem:
            radius *= 1 - 0.62 * root**2
        offset = x - 127.5 - t * (reach + bend * (1 - t))
        q = (offset / radius).clip(-1, 1)
        alpha = ((radius - abs(offset)) * scale + 0.5).clip(0, 1)
        if not stem:
            alpha *= 1 - root**3
        roll = (0.78 * q + turn) / np.sqrt(1 + slope**2)
        layer = np.empty_like(pixels[rows])
        light = (0.59 + 0.53 * t + 0.21 * front) * (1 - 0.28 * q**2)
        light *= 1 + (0.17 if stem else 0.061) * fleck[rows]
        if not stem:
            # Pale stomatal bands on either side of the rib.
            light *= 1 + (0.36 - 0.18 * front) * np.exp(-48 * (abs(q) - 0.47)**2)
        layer[:, :, :3] = tone * light[:, :, None]
        layer[:, :, 3] = 0.05 if stem else 0.69 + 0.23 * t + 0.07 * q**2
        layer[:, :, 4] = roll
        layer[:, :, 5] = roll * slope + 0.16 * front + fleck[rows] * (0.17 if stem else 0.036)
        layer[:, :, 6] = np.sqrt(np.maximum(0.03, 1 - roll**2 * (1 + slope**2)))
        layer[:, :, 7] = 0.82 if stem else 0.42 + 0.12 * abs(q) + 0.11 * (1 - t)
        layer[:, :, 8] = 1
        pixels[rows] += (layer - pixels[rows]) * alpha[:, :, None]
    return bleed(pixels, pixels[:, :, 8])


RIM_ROWS = 64


def rims(layer):
    """How far a packed leaf reaches left and right of the middle of its scan in each row, as bytes."""
    offset = layer * sum(max(1, (SIDE >> k) + 3 >> 2)**2 * 16 for k in range(12))
    blocks = np.fromfile(ROOT / "surface.bc", np.uint8, SIDE * SIDE, offset=offset).reshape(SIDE // 4, SIDE // 4, 16)[:, :, 8:].astype(np.int32)
    a, b = blocks[:, :, 0:1], blocks[:, :, 1:2]
    codes = sum(blocks[:, :, 2 + k].astype(np.int64) << 8 * k for k in range(6))
    picks = np.stack([codes >> 3 * k & 7 for k in range(16)], 2)
    share = np.array([0, 7, 1, 2, 3, 4, 5, 6])[picks]
    few = np.where(picks == 0, a, np.where(picks == 1, b, ((6 - picks) * a + (picks - 1) * b) / 5))
    few = np.where(picks == 6, 0, np.where(picks == 7, 255, few))
    cover = np.where(a > b, ((7 - share) * a + share * b) / 7, few)
    cover = cover.reshape(SIDE // 4, SIDE // 4, 4, 4).transpose(0, 2, 1, 3).reshape(SIDE, SIDE) > 127.5
    rows = []
    for k in range(RIM_ROWS):
        across = np.nonzero(cover[min(int((k + 0.5) / RIM_ROWS * SIDE), SIDE - 1)])[0]
        left, right = (SIDE / 2 - across[0], across[-1] + 1 - SIDE / 2) if len(across) else (0, 0)
        rows += [int(round(min(max(x, 0) / (SIDE / 2), 1) * 255)) for x in (left, right)]
    return rows


def write_seeds(leaves):
    """What sprays and leaves open into close to the eye, for the shaders: the same strokes, and the outlines of the packed leaves."""
    half = lambda a, b: int(np.array([a, b], np.float16).view(np.uint32)[0])
    rows, first = [], [0]
    for seed in range(SPRIGS):
        for start, end, reach, depth, bend, width, tone, _, turn in strokes(seed):
            red, green, blue = (int(round(c / 0.32 * 1023)) for c in tone)
            rows.append((start | end << 10 | int(round(width * 64)) << 20, half(reach, depth), half(bend, turn), red | green << 10 | blue << 20))
        first.append(len(rows))
    lines = ["implementing orogen;", "", "// Written by assets/materials/pack.py: the needles in the pictures of the four sprigs, and where those of each begin.",
             f"static const uint SPRIG_FIRST[{SPRIGS + 1}] = {{ {', '.join(map(str, first))} }};", f"static const uint4 SPRIG_NEEDLES[{len(rows)}] = {{"]
    for k in range(0, len(rows), 3):
        lines.append("    " + " ".join("{ " + ", ".join(f"0x{w:x}" for w in row) + " }," for row in rows[k:k + 3]))
    rim = np.array([rims(leaf) for leaf in leaves], np.uint8).tobytes()
    words = np.frombuffer(rim, np.uint32)
    lines += ["};", "", "// How far each scanned leaf reaches left and right of its midrib, a byte each, in rows from its foot.",
              f"static const uint LEAF_ROWS = {RIM_ROWS};", f"static const uint LEAF_RIMS[{len(words)}] = {{"]
    lines += ["    " + " ".join(f"0x{w:x}," for w in words[k:k + 12]) for k in range(0, len(words), 12)]
    (ROOT.parents[1] / "engine/shaders/sprigs.slang").write_text("\n".join(lines + ["};", ""]))


def tiled_blur(image, sigma):
    pad = int(4 * sigma) + 1
    edges = ((pad, pad),) * 2 + ((0, 0),) * (image.ndim - 2)
    return cv2.GaussianBlur(np.pad(image, edges, mode="wrap"), (0, 0), sigma)[pad:-pad, pad:-pad]


def cleared(pixels):
    """Fill the stones of a tiling pasture with turf from elsewhere in it. Stone alone reflects blue."""
    stone = tiled_blur((pixels[:, :, 2] > 0.24 * pixels[:, :, 1]).astype(np.float32), 2) > 0.18
    stone = tiled_blur(stone.astype(np.float32), 4) > 0.1  # and the shade at its foot
    turf = (~stone)[:, :, None].astype(np.float32)
    mean = (pixels * turf).mean((0, 1)) / turf.mean()
    broad = (tiled_blur(pixels * turf, 24) + 0.1 * mean) / (tiled_blur(turf[:, :, 0], 24)[:, :, None] + 0.1)
    detail = pixels - broad
    rng = np.random.default_rng(1)
    while stone.any():
        shift = tuple(rng.integers(0, SIDE, 2))
        source = np.roll(stone, shift, (0, 1))
        filled = stone & ~source
        detail[filled] = np.roll(detail, shift, (0, 1))[filled]
        stone &= source
    return broad + detail


def fetch(url, name):
    if len(sys.argv) > 1:
        return (Path(sys.argv[1]) / name).read_bytes()
    with urlopen(Request(url, headers={"User-Agent": "asset-fetch/1.0"}), timeout=60) as res:
        return res.read()


def polyhaven(asset):
    files = json.loads(fetch(f"https://api.polyhaven.com/files/{asset}", f"{asset}.json"))
    urls = [files[kind]["2k"]["png"]["url"] for kind in ("Diffuse", "AO", "nor_gl", "Rough", "Displacement")]
    return [fetch(url, url.rsplit("/", 1)[1]) for url in urls]


def ambientcg(asset, size, blades):
    name = f"{asset}_{size // 1024}K-PNG"
    kinds = "Color", "Opacity" if blades else "AmbientOcclusion", "NormalGL", "Roughness", "Displacement"
    with ZipFile(BytesIO(fetch(f"https://ambientcg.com/get?file={name}.zip", f"{name}.zip"))) as archive:
        return [archive.read(f"{name}_{kind}.png") for kind in kinds]


def scans(asset, digest, blades):
    size = 4096 if blades else SIDE
    maps = polyhaven(asset) if asset.islower() else ambientcg(asset, size, blades)
    if hashlib.sha256(b"".join(maps)).hexdigest() != digest:
        raise ValueError(f"{asset} source maps changed")

    def decode(data):
        image = cv2.imdecode(np.frombuffer(data, np.uint8), cv2.IMREAD_UNCHANGED)
        if image.shape[:2] != (size, size):
            raise ValueError(f"{asset} expected {size} x {size}")
        return image

    def to_float(image):
        image = image.astype(np.float32) / np.iinfo(image.dtype).max
        return image[:, :, 2::-1] if image.ndim == 3 else image[:, :, None]

    images = list(map(decode, maps))
    for top, bottom, rib in blades or [(0, size - 1, [])]:
        left = max(0, min(rib) - size // 6) if rib else 0
        right = left + size // 3 if rib else size
        rgb, ao, normal, roughness, height = (to_float(im[top:bottom+1, left:right]) for im in images)
        ao, roughness, height = (image[:, :, :1] for image in (ao, roughness, height))
        linear = np.where(rgb <= 0.04045, rgb / 12.92, ((rgb + 0.055) / 1.055) ** 2.4)
        pixels = np.dstack((linear, ao, normal * 2 - 1, roughness, height))
        if asset == PASTURE:
            pixels = cleared(pixels)
        yield unwrap_leaf(pixels, np.asarray(rib) - left) if rib else pixels


def even(pixels):
    """Give every face one tone, without stains wider than a tenth of it, and one range of light and heights, so
    that one can run into another."""
    rgb = pixels[:, :, :3]
    rgb /= tiled_blur(rgb, SIDE / 24)
    light = np.log(rgb.mean(2, keepdims=True) + 0.02)
    rgb *= np.exp((0.38 / light.std() - 1) * (light - light.mean()))
    rgb *= 0.30 / rgb.mean((0, 1))
    shade = 1 - pixels[:, :, 3]
    pixels[:, :, 3] = 1 - (0.12 / shade.mean() * shade).clip(0, 1)
    height = pixels[:, :, 8]
    height[:] = (0.5 + 0.14 * (height - height.mean()) / height.std()).clip(0, 1)
    return pixels


def pack_layer(layer, face=False):
    label, asset, _, digest, *blades = layer
    print(label, flush=True)
    return [encode(even(pixels) if face else pixels) for pixels in scans(asset, digest, blades)]


def pack(layers, prefix="", generated=(), faces=()):
    with ProcessPoolExecutor(max_workers=5) as pool:
        jobs = [pool.submit(pack_layer, layer, True) for layer in faces] + [pool.submit(pack_layer, layer) for layer in layers]
        packed = [layer for job in jobs for layer in job.result()]
    packed += generated
    for name, data in zip(("color", "normal", "surface"), zip(*packed)):
        (ROOT / f"{prefix}{name}.bc").write_bytes(b"".join(data))


if __name__ == "__main__":
    manifest = tomllib.loads((ROOT / "manifest.toml").read_text())
    pack(manifest["layers"], generated=[encode(np.hstack([sprig(i) for i in range(SPRIGS)]))])
    pack(manifest["wide"]["layers"], "wide-", faces=manifest["wide"]["faces"])
    count = [len(layer[4:]) or 1 for layer in manifest["layers"]]
    first = next(k for k, layer in enumerate(manifest["layers"]) if len(layer) > 4)
    write_seeds(range(sum(count[:first]), sum(count[:first]) + 4))
