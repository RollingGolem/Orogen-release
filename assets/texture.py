"""Linear mips for BC7 sRGB + occlusion, BC5 normals and BC4/5 roughness or roughness + height."""

import cv2
import ispc_texcomp as bc
import numpy as np

SIDE = 2048
BC7 = bc.BC7EncSettings.from_profile("alpha_slow")
cv2.setNumThreads(1)


def compress(pixels):
    size = len(pixels)
    if size < 4:
        pixels = np.pad(pixels, ((0, 4 - size), (0, 4 - size), (0, 0)), mode="edge")
    width, _, channels = pixels.shape
    raw = np.rint(pixels.clip(0, 1) * 255).astype(np.uint8).tobytes()
    # ISPC's BC4/5 kernels read tightly packed R/RG despite the surface type.
    src = bc.RGBASurface(raw, width, width, width * channels)
    if channels == 1:
        return bc.compress_blocks_bc4(src)
    return bc.compress_blocks_bc7(src, BC7) if channels == 4 else bc.compress_blocks_bc5(src)


def encode(mip):
    assert mip.shape[:2] == (SIDE, SIDE)
    color, normal, surface = bytearray(), bytearray(), bytearray()
    while True:
        rgb = mip[:, :, :3]
        srgb = np.where(rgb <= 0.0031308, rgb * 12.92, 1.055 * rgb ** (1 / 2.4) - 0.055)
        n = mip[:, :, 4:7]
        xy = n[:, :, :2] / np.linalg.norm(n, axis=2, keepdims=True)
        color.extend(compress(np.dstack((srgb, mip[:, :, 3]))))
        normal.extend(compress(xy * 0.5 + 0.5))
        surface.extend(compress(mip[:, :, 7:]))
        if len(mip) == 1:
            break
        mip = cv2.resize(mip, None, fx=0.5, fy=0.5, interpolation=cv2.INTER_AREA)
    return color, normal, surface
