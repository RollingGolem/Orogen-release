# /// script
# requires-python = "==3.12.*"
# dependencies = ["numpy==2.2.6", "trimesh==5.2.5", "pillow==13.0.0", "scipy==1.18.1",
#                 "meshoptimizer==0.2.30a0", "opencv-python-headless==4.12.0.88", "ispc-texcomp==1.0.1"]
# ///
"""uv run assets/scans/pack.py [source cache]

Prepare static GLBs with source UVs and occlusion in the alpha of the vertex colours.
BC7 colour/occlusion, BC5 OpenGL normals and BC4 roughness, layer then mip.
"""

import hashlib
import json
import sys
import tomllib
from concurrent.futures import ProcessPoolExecutor
from ctypes import c_float, c_size_t, c_uint, c_void_p
from io import BytesIO
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.request import Request, urlopen
from zipfile import ZipFile

import cv2
import meshoptimizer
import numpy as np
import trimesh
from PIL import Image
from scipy.spatial import cKDTree

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT.parent))
from texture import SIDE, encode

# The Python package declares only the position-only simplifier's C signature.
_simplify = meshoptimizer.simplifier.lib.meshopt_simplifyWithAttributes
_simplify.restype = c_size_t
_simplify.argtypes = [c_void_p, c_void_p, c_size_t, c_void_p, c_size_t, c_size_t, c_void_p, c_size_t,
                      c_void_p, c_size_t, c_void_p, c_size_t, c_float, c_uint, c_void_p]


def fetch(url):
    request = Request(url, headers={"User-Agent": "asset-fetch/1.0"})
    with urlopen(request, timeout=90) as response:
        return response.read()


def sources(folder, name, digest):
    if name[0].isdigit():
        archive = folder / f"{name}.zip"
        model = f"{name}_SFM_Web-Resolution-Model_Coordinate-Registered"
        if not archive.exists():
            folder.mkdir(exist_ok=True, parents=True)
            root = "https://ares-a3d.s3.us-gov-east-1.amazonaws.com/samples"
            archive.write_bytes(fetch(f"{root}/{name}/2b_{model}/{model}.zip"))
        with ZipFile(archive) as files:
            data = [files.read(f"{model}.{ext}") for ext in ("obj", "jpg")]
        if hashlib.sha256(b"".join(data)).hexdigest() != digest:
            raise ValueError(f"{name} source files changed")
        return BytesIO(data[0]), BytesIO(data[1]), None, None
    gltf = folder / f"{name}.gltf"
    binary = folder / f"{name}.bin"
    textures = [folder / "textures" / f"{name}_{kind}_2k.jpg" for kind in ("diff", "arm", "nor_gl")]
    paths = gltf, binary, *textures
    if not all(path.exists() for path in paths):
        entry = json.loads(fetch(f"https://api.polyhaven.com/files/{name}"))["gltf"]["2k"]["gltf"]
        for path in paths:
            if not path.exists():
                file = entry if path == gltf else entry["include"][path.relative_to(folder).as_posix()]
                path.parent.mkdir(exist_ok=True, parents=True)
                path.write_bytes(fetch(file["url"]))
    if hashlib.sha256(b"".join(path.read_bytes() for path in paths)).hexdigest() != digest:
        raise ValueError(f"{name} source files changed")
    return gltf, *textures


def return_edges(mesh, uv):
    # Fold the scanned relief back under the slope before simplification.
    # A single cap vertex would pull the whole rim's normals towards the back.
    p = mesh.vertices
    height = mesh.extents[1]
    centre = mesh.bounds.mean(axis=0)
    x, y, z = ((p - centre) / height).T
    # Coincident UV seams are interior edges.
    points, weld = np.unique(p, axis=0, return_inverse=True)
    pairs = np.sort(weld[mesh.edges], axis=1)
    sides, counts = np.unique(pairs[:, 0] * len(points) + pairs[:, 1], return_counts=True)
    edge = np.unique(np.divmod(sides[counts == 1], len(points)))
    dist = cKDTree(points[edge]).query(p)[0] / height
    plane = np.stack((x, y, np.ones(len(x))), axis=1)
    relief = z - plane @ np.linalg.lstsq(plane, z, rcond=None)[0]
    rim = np.maximum(0, 1 - dist / 0.16) ** 2
    face = np.tanh(relief * 4.25)
    contact = -y * 0.78 - 0.26 + 0.037 * face * rim
    p[:, 2] = height * (contact + (1 - rim) * (0.356 + 0.28 * face))
    p[:, 0] = height * x * min(1.0, 2.15 * height / mesh.extents[0])
    inside = dist > 0
    back = p.copy()
    back[:, 2] = height * (contact - (1 - rim) * (0.19 + 0.044 * face))
    other = np.arange(len(p))
    other[inside] = len(p) + np.arange(inside.sum())
    mesh.vertices = np.vstack((p, back[inside]))
    mesh.faces = np.vstack((mesh.faces, other[mesh.faces[:, ::-1]]))
    return np.vstack((uv, uv[inside]))


def pack(params):
    name, source, diffuse, arm, normal = params
    if arm:
        raw = trimesh.load_scene(source, process=False).to_geometry()
    else:
        raw = trimesh.load_mesh(source, file_type="obj", process=False, skip_materials=True)
    # Keep the fractured end of the long coastal shelf at its natural aspect.
    if name == "coastal_cliff_04":
        raw.update_faces(raw.triangles_center[:, 0] > 14)
        raw.remove_unreferenced_vertices()
    raw.merge_vertices(merge_tex=False, merge_norm=True)
    cliff = "face" in name or "cliff" in name or name == "mountainside"
    uv = return_edges(raw, raw.visual.uv) if cliff else raw.visual.uv
    indices = np.ascontiguousarray(raw.faces.ravel(), dtype=np.uint32)
    vertices = np.ascontiguousarray(raw.vertices, dtype=np.float32)
    out = np.empty_like(indices)
    count = meshoptimizer.simplify_with_attributes(
        out, indices, vertices, np.ascontiguousarray(uv, dtype=np.float32), np.array([0.5, 0.5], np.float32),
        target_index_count=min(len(indices), 3 * (36000 if cliff else 9000)),
        target_error=1.0
    )
    used, faces = np.unique(out[:count], return_inverse=True)
    mesh = trimesh.Trimesh(vertices[used], faces.reshape(-1, 3), process=False)
    uv = uv[used]

    # Recompute normals after fitting the scan, sharing them across atlas seams.
    points, weld = np.unique(mesh.vertices, axis=0, return_inverse=True)
    normals = np.zeros_like(points)
    for side in mesh.faces.T:
        np.add.at(normals, weld[side], mesh.triangles_cross)
    mesh.vertex_normals = trimesh.util.unitize(normals)[weld]

    rgb = np.asarray(Image.open(diffuse).resize((SIDE, SIDE)), np.float32)[:, :, :3] / 255
    rgb = np.where(rgb <= 0.04045, rgb / 12.92, ((rgb + 0.055) / 1.055) ** 2.4)
    # Preserve the mineral pattern while the shared bedrock sets the regional colour.
    rgb *= 0.16 / rgb.mean(axis=(0, 1), dtype=np.float64)
    if arm:
        arm = np.asarray(Image.open(arm), np.float32) / 255
        ao, rough = arm[:, :, 0], arm[:, :, 1]
        n = np.asarray(Image.open(normal), np.float32)[:, :, :3] / 127.5 - 1
    else:
        # The Apollo photos have no material maps. Isolate pores from broad lighting.
        value = rgb.mean(axis=2)
        grain = np.log((value + 0.06) / (cv2.GaussianBlur(value, (0, 0), 6) + 0.06))
        dy, dx = np.gradient(cv2.GaussianBlur(grain, (0, 0), 0.8))
        n = np.dstack((-1.6 * dx, 1.6 * dy, np.ones_like(dx)))
        ao, rough = 0.93 + 0.32 * grain, 0.73 - 0.17 * grain
    pixels = np.dstack((rgb, ao, n, rough))
    i, j = np.int32(np.mod(uv * [1, -1], 1) * SIDE).T
    mesh.visual = trimesh.visual.TextureVisuals(uv=uv, material=trimesh.visual.material.PBRMaterial())
    mesh.visual.vertex_attributes["color"] = np.uint8(np.rint(pixels[j, i, :4].clip(0, 1) * 255))
    print(name, len(mesh.faces), flush=True)
    (ROOT / f"{name}.glb").write_bytes(mesh.export(file_type="glb", include_normals=True))
    return encode(pixels)


if __name__ == "__main__":
    models = tomllib.loads((ROOT / "manifest.toml").read_text())["models"]
    with TemporaryDirectory() as scratch:
        cache = Path(sys.argv[1] if len(sys.argv) > 1 else scratch)
        jobs = [(name, *sources(cache / name, name, digest)) for name, digest in models.items()]
        with ProcessPoolExecutor(max_workers=4) as pool:
            packed = list(pool.map(pack, jobs))
        for name, data in zip(("color", "normal", "roughness"), zip(*packed)):
            (ROOT / f"{name}.bc").write_bytes(b"".join(data))
