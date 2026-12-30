#!/usr/bin/env python3
"""compare.py OUT.jpg [NAME ...]: takes the views of poses.json with target/orogen and lays each beside its photograph. Tells how far apart the two are in
blocks a sixteenth of the frame wide: rms of L*, a* and b*, and how colourful ours is against the photograph."""
import json, os, subprocess, sys, tempfile
import cv2, numpy as np

HERE = os.path.dirname(os.path.abspath(__file__)); ROOT = os.path.dirname(os.path.dirname(HERE)); WIDE = 960

def shoot(p, size, out):
    words = dict(pos=f"{p['lat']},{p['lon']},{p.get('above', 2)}", look=f"{p['bearing']},{p['pitch']}", size=f"{size[0]},{size[1]}")
    words |= {k: str(p[k]) for k in ("alt", "fov", "roll", "day", "hour", "weather", "wind") if k in p}
    said = subprocess.run([f"{ROOT}/target/orogen", "ctl", "shot", *(w for k, v in words.items() for w in (f"--{k}", v)), out], capture_output=True, text=True)
    if not said.stdout.startswith("OK"): sys.exit(said.stdout + said.stderr)
    return cv2.imread(out)

def blocks(i): return cv2.resize(cv2.cvtColor(i.astype(np.float32) / 255, cv2.COLOR_BGR2LAB), (16, max(9, round(16 * i.shape[0] / i.shape[1]))), interpolation=cv2.INTER_AREA)

poses = json.load(open(f"{HERE}/poses.json")); rows, told = [], []
for name in sys.argv[2:] or poses:
    photo = cv2.imread(f"{HERE}/{name}.jpg"); size = (WIDE, round(WIDE * photo.shape[0] / photo.shape[1] / 2) * 2); photo = cv2.resize(photo, size, interpolation=cv2.INTER_AREA)
    with tempfile.TemporaryDirectory() as d: ours = shoot(poses[name], size, f"{d}/ours.png")
    a, b = blocks(photo), blocks(ours); colour = lambda i: np.hypot(i[..., 1], i[..., 2]).mean()
    told.append([*np.sqrt(((b - a) ** 2).mean((0, 1))), colour(b) / colour(a)]); rows.append(np.hstack([photo, ours]))
    print(f"{name:11s} L* {told[-1][0]:5.1f}  a* {told[-1][1]:5.1f}  b* {told[-1][2]:5.1f}  colour {told[-1][3]:4.2f}", flush=True)
cv2.imwrite(sys.argv[1], np.vstack(rows), [cv2.IMWRITE_JPEG_QUALITY, 90]); all = np.array(told)
print("all         L* {:5.1f}  a* {:5.1f}  b* {:5.1f}  colour {:4.2f}".format(*np.sqrt((all[:, :3] ** 2).mean(0)), all[:, 3].mean()))
