# /// script
# requires-python = "==3.12.*"
# dependencies = ["numpy==2.2.6"]
# ///
"""uv run assets/sky/stars.py

Lays out the stars that the naked eye sees, as `starsAt` in engine/shaders/night.slang reads them, from the Bright Star Catalogue, 5th revised
edition (Hoffleit & Warren 1991, public domain): 9,096 stars down to magnitude 7.96.
stars.bin: a table of pairs of 32-bit words in rows of 256. The first ones hold for each cell of a cube, in
    galactic axes, where its stars begin and how many there are. A star near the edge of a cell is in the next one too. Then come the stars:
    the octahedral code of the direction in 24 bits an axis, above the magnitude and the colour in 8 bits each.
"""

import gzip
import urllib.request
from pathlib import Path

import numpy as np

SOURCE = "http://tdc-www.harvard.edu/catalogs/bsc5.dat.gz"
CELLS, ROW, MARGIN = 24, 256, 0.004  # Cells a side of each face of the cube, and radians that the image of a star may reach.
TYPICAL = {"B": -0.08, "A": 0.09, "F": 0.42, "G": 0.92, "K": 1.2, "M": 1.62}  # The middle B - V of the stars of each class, for those without one.
KM_S = 1.0227e-6  # Parsecs a year.


def direction(ra, dec):
    ra, dec = np.radians(ra), np.radians(dec)
    return np.stack([np.cos(dec) * np.cos(ra), np.cos(dec) * np.sin(ra), np.sin(dec)], -1)


def catalogue():
    """Directions, how they change in a year for lack of any force, magnitudes and B - V, all of J2000."""

    def number(line, first, last):
        return float(line[first:last].strip() or 0)

    rows = []
    for line in gzip.decompress(urllib.request.urlopen(SOURCE).read()).decode("latin1").splitlines():
        if line[75:83].strip() and line[102:107].strip():
            ra = 15 * (int(line[75:77]) + int(line[77:79]) / 60 + float(line[79:83]) / 3600)
            dec = (int(line[84:86]) + int(line[86:88]) / 60 + int(line[88:90]) / 3600) * (-1 if line[83] == "-" else 1)
            colour = float(line[109:114].strip() or TYPICAL.get(line[129], 0))
            rows.append([ra, dec, number(line, 102, 107), colour] + [number(line, *at) for at in ((148, 154), (154, 160), (161, 166), (166, 170))])
    ra, dec, magnitude, colour, east, north, parallax, speed = np.array(rows).T
    at = direction(ra, dec)
    aside = np.stack([-np.sin(np.radians(ra)), np.cos(np.radians(ra)), 0 * ra], -1)
    second = np.radians(1 / 3600)
    motion = second * (east[:, None] * aside + north[:, None] * np.cross(at, aside)) + (speed * parallax * KM_S)[:, None] * at
    return at, motion, magnitude, colour


def octahedral(d):
    xy = d[:, :2] / np.abs(d).sum(1, keepdims=True)
    under = (1 - np.abs(xy[:, ::-1])) * np.where(xy >= 0, 1, -1)
    return np.round((np.where(d[:, 2:] < 0, under, xy) * 0.5 + 0.5) * (2**24 - 1)).astype(np.uint32)


def table(at, magnitude, colour):
    code = octahedral(at) << 8
    code[:, 0] |= np.clip(np.round((magnitude + 2) / 0.04), 0, 255).astype(np.uint32)
    code[:, 1] |= np.clip(np.round((colour + 0.4) / 0.01), 0, 255).astype(np.uint32)
    cells = [[] for _ in range(6 * CELLS * CELLS)]
    for k, d in enumerate(at):
        for face in range(6):
            axis, side = face // 2, 1 - 2 * (face % 2)
            if d[axis] * side <= 0.3:
                continue
            uv = np.delete(d, axis) / (d[axis] * side)
            low, high = (np.floor((uv + s * 3 * MARGIN) * CELLS / 2 + CELLS / 2).astype(int) for s in (-1, 1))
            for v in range(max(low[1], 0), min(high[1], CELLS - 1) + 1):
                for u in range(max(low[0], 0), min(high[0], CELLS - 1) + 1):
                    cells[(face * CELLS + v) * CELLS + u].append(k)
    counts = np.array([len(c) for c in cells])
    first = len(cells) + np.concatenate([[0], np.cumsum(counts)[:-1]])
    print(f"{len(at)} stars, {counts.sum()} entries, up to {counts.max()} in a cell")
    return np.concatenate([np.stack([first, counts], -1), code[np.concatenate(cells).astype(int)]]).astype(np.uint32)


at, motion, magnitude, colour = catalogue()
pole, centre = direction(192.85948, 27.12825), direction(266.40499, -28.93617)
galactic = np.stack([centre, np.cross(pole, centre), pole])
moved = (at + motion * (2026 - 2000)) @ galactic.T
told = table(moved / np.linalg.norm(moved, axis=1, keepdims=True), magnitude, colour)
rows = -(-len(told) // ROW)
out = np.zeros((rows * ROW, 2), np.uint32)
out[: len(told)] = told
path = Path(__file__).resolve().parent / "stars.bin"
path.write_bytes(out.tobytes())
print(f"{rows} rows of {ROW}, {path.stat().st_size} bytes")
