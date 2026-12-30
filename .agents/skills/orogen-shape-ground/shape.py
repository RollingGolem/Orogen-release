#!/usr/bin/env python3
"""Reads the ground out of a photograph, as points for earth/shapes.txt.

shape.py look PHOTO OUT.jpg [X,Y,WIDTH,HEIGHT]
    The photo and our picture from its pose, or a part of both. Red is where our ground hides what lies behind it. Yellow are the lines of shapes.txt, each point under
    the number of its line in the file, hollow where the ground hides it.
shape.py points PHOTO SHAPE|LAT,LON,ALT|new [--faces LEFT,RIGHT] X,Y[@METRES | ^UP | ~] ...
    Pixels of the photo as points of a line: where they meet our ground, or so many metres away, or so high over the altitude of the shape, or, with ~, on an even climb
    between the points before and after. `new` begins a shape where our ground is at the first pixel.
shape.py map SHAPE|LAT,LON,ALT OUT.jpg [METRES] [EAST,NORTH ...]
    The ground from above, so many metres to each side, its heights as UP of the shape, with the lines, their reach (blue) and what each photo sees (green). Tells the
    height at the places given.
shape.py pose PHOTO X,Y=X,Y ...
    The pose at which the second pixel of each pair, one of our picture, comes to lie on the first, one of the photo. Four pairs or more, far apart.

PHOTO is a name in references/photos/poses.json. The longer side of a photo counts 1920 pixels, whatever its size. Metres away are over the ground."""
import json, math, os, subprocess, sys, tempfile
import cv2, numpy as np

ROOT = os.path.realpath(__file__ + "/../../../.."); PHOTOS = f"{ROOT}/references/photos"; PLANET = 6_371_000.0; DEGREE = PLANET * math.pi / 180
POSES = json.load(open(f"{PHOTOS}/poses.json")); RED, YELLOW, GREEN, BLUE, WHITE = (60, 60, 255), (0, 235, 255), (90, 230, 90), (255, 150, 40), (255, 255, 255)

class View:
    """The camera of a pose, in metres east and north of a place and above the sea."""
    def __init__(s, p, size, place):
        s.size, (w, h) = size, size
        b, t, r = np.radians([p["bearing"] - (p["lon"] - place[1]) * math.sin(math.radians(place[0])), p["pitch"], p.get("roll", 0)])
        ahead = np.array([math.sin(b) * math.cos(t), math.cos(b) * math.cos(t), math.sin(t)]); level = np.array([math.cos(b), -math.sin(b), 0]); upright = np.cross(level, ahead)
        focal = h / 2 / math.tan(math.radians(p["fov"]) / 2)
        s.axes = np.array([(level * math.cos(r) - upright * math.sin(r)) * focal, -(upright * math.cos(r) + level * math.sin(r)) * focal, ahead])
        s.eye = np.array([(p["lon"] - place[1]) * DEGREE * math.cos(math.radians(place[0])), (p["lat"] - place[0]) * DEGREE, p["alt"]])
    def ray(s, x, y):
        """The way of a pixel: east, north and up for each metre along the view."""
        return np.linalg.solve(s.axes, [x - s.size[0] / 2, y - s.size[1] / 2, 1])
    def at(s, x, y, far):
        """East, north and height of what a pixel shows so many metres away over the ground, which curves down from the ray."""
        r = s.ray(x, y); return s.eye + r * far / math.hypot(r[0], r[1]) + [0, 0, far * far / 2 / PLANET]
    def pixel(s, p):
        """Where a point shows, and how far along the view."""
        v = np.asarray(p, float) - s.eye; x, y, z = s.axes @ (v - [0, 0, (v[0] ** 2 + v[1] ** 2) / 2 / PLANET]); return x / z + s.size[0] / 2, y / z + s.size[1] / 2, z

def shapes():
    """Each shape's place, altitude, reach and lines, whose points carry their line numbers in the file."""
    out = {}
    for k, line in enumerate(open(f"{ROOT}/earth/shapes.txt"), 1):
        w = line.split("#")[0].split()
        if w[:1] == ["shape"]: last = out[w[1]] = dict(place=(float(w[2]), float(w[3])), alt=float(w[4]), reach=float(w[5]), lines=[])
        elif w[:1] == ["crest"]: last["lines"].append([])
        elif w and w[0] != "contact": last["lines"][-1].append((k, *map(float, w)))
    return out

def shoot(p, size):
    """Our picture at a pose, the metres along the view to what each pixel shows, 0 in the sky, and which show the ground."""
    with tempfile.TemporaryDirectory() as d:
        words = dict(pos=f"{p['lat']},{p['lon']},2", look=f"{p['bearing']},{p['pitch']}", size=f"{size[0]},{size[1]}", behind=f"{d}/behind")
        words |= {k: str(p[k]) for k in ("alt", "fov", "roll", "day", "hour", "weather", "wind") if k in p}
        said = subprocess.run([f"{ROOT}/target/orogen", "ctl", "shot", "--auto", *(w for k, v in words.items() for w in (f"--{k}", v)), f"{d}/a.png"], capture_output=True, text=True)
        if not said.stdout.startswith("OK"): sys.exit(said.stdout + said.stderr)
        raw = np.fromfile(f"{d}/behind", "<u4").reshape(size[1], size[0], 2); return cv2.imread(f"{d}/a.png"), raw[..., 0].copy().view("<f4"), raw[..., 1] >> 29 == 1

def photo(name):
    p = POSES.get(name) or sys.exit(f"{name} is not in {PHOTOS}/poses.json"); image = cv2.imread(f"{PHOTOS}/{name}.jpg"); h, w = image.shape[:2]
    if "alt" not in p: sys.exit(f"{name} needs an `alt` in poses.json: metres above the sea, so that the camera stays where it is while the ground changes")
    return p, image, tuple(round(n * 960 / max(w, h)) * 2 for n in (w, h))

def text(i, words, at, colour, size=0.5):
    for c, wide in (((0, 0, 0), 3), (colour, 1)): cv2.putText(i, words, (int(at[0]), int(at[1])), cv2.FONT_HERSHEY_SIMPLEX, size, c, wide, cv2.LINE_AA)
def even(span, many): return min((s * 10 ** e for e in range(-1, 5) for s in (1, 2, 5)), key=lambda s: abs(math.log(span / many / s)))

def named(shape):
    """A shape of the list, or none yet, about a place."""
    if "," not in shape: return shapes().get(shape) or sys.exit(f"earth/shapes.txt has no shape {shape}")
    lat, lon, alt = map(float, shape.split(",")); return dict(place=(lat, lon), alt=alt, reach=0, lines=[])

def look(name, out, cut=None):
    p, image, size = photo(name); ours, far, ground = shoot(p, size)
    left, top, w, h = map(float, cut.split(",")) if cut else (0, 0, *size); k = min(1920 / w, 1920 / h); wide, tall = round(w * k), round(h * k)
    part = lambda i: cv2.warpAffine(i, np.array([[k * size[0] / i.shape[1], 0, -left * k], [0, k * size[1] / i.shape[0], -top * k]]), (wide, tall), flags=cv2.INTER_AREA)
    full = image.shape[1] / size[0]; both = [part(image if full < 1.5 / k else cv2.resize(image, None, fx=1 / full * k, fy=1 / full * k, interpolation=cv2.INTER_AREA)), part(ours)]
    away = np.where(far > 0, far, 1e9); edge = np.zeros(far.shape, bool)
    for axis in (0, 1):
        for step in (1, -1): edge |= ground & (np.roll(away, step, axis) > 1.05 * away)
    edge[[0, -1]] = edge[:, [0, -1]] = False
    for y, x in np.argwhere(edge): cv2.circle(both[0], (round((x + 0.5 - left) * k), round((y + 0.5 - top) * k)), 1, RED, -1)
    step = even(w, 12)
    for i in both:
        for x in np.arange(math.ceil(left / step) * step, left + w, step): cv2.line(i, (round((x - left) * k), 0), (round((x - left) * k), 8), WHITE, 2); text(i, f"{x:g}", ((x - left) * k + 3, 20), WHITE)
        for y in np.arange(math.ceil(top / step) * step, top + h, step): cv2.line(i, (0, round((y - top) * k)), (8, round((y - top) * k)), WHITE, 2); text(i, f"{y:g}", (12, (y - top) * k + 5), WHITE)
        for s in shapes().values():
            view = View(p, size, s["place"])
            if math.hypot(*view.eye[:2]) > 1e5: continue
            for line in s["lines"]:
                seen = [(n, *view.pixel((e, north, s["alt"] + up))) for n, e, north, up, *_ in line]; seen = [(n, x, y, z) for n, x, y, z in seen if z > 1]
                dots = [(round((x - left) * k), round((y - top) * k)) for _, x, y, _ in seen]
                for a, b in zip(dots, dots[1:]): cv2.line(i, a, b, YELLOW, 1, cv2.LINE_AA)
                for (n, x, y, z), dot in zip(seen, dots):
                    if not (0 <= dot[0] < wide and 0 <= dot[1] < tall): continue
                    # A little above the ground, for a crest is sharper than the cells that show it.
                    behind = far[min(max(int(y) - 2, 0), size[1] - 1), min(max(int(x), 0), size[0] - 1)]; hidden = 0 < behind < 0.97 * z
                    cv2.circle(i, dot, 4, YELLOW, 1 if hidden else -1, cv2.LINE_AA); text(i, str(n), (dot[0] + 7, dot[1] + 4), YELLOW, 0.45)
    cv2.imwrite(out, (np.vstack if wide >= tall else np.hstack)(both), [cv2.IMWRITE_JPEG_QUALITY, 92])

def points(name, shape, *words):
    faces = "30 30"
    if words[0] == "--faces": faces, words = words[1].replace(",", " "), words[2:]
    p, _, size = photo(name); far = None; found = []
    if shape == "new":
        view = View(p, size, (p["lat"], p["lon"])); x, y = map(float, words[0].split(",")); r = view.ray(x, y); far = shoot(p, size)[1]
        e, n, z = view.at(x, y, float(far[int(y), int(x)]) * math.hypot(r[0], r[1])); lat = p["lat"] + n / DEGREE
        shape = f"{lat:.6f},{p['lon'] + e / DEGREE / math.cos(math.radians(lat)):.6f},{z:.0f}"; print(f"shape new {shape.replace(',', ' ')} 300\ncrest")
    s = named(shape); view = View(p, size, s["place"])
    for word in words:
        where, how = next(((a, c + b) for c in "@^~" for a, mark, b in [word.partition(c)] if mark), (word, "")); x, y = map(float, where.split(",")); r = view.ray(x, y); level = math.hypot(r[0], r[1])
        if how[:1] == "@": away = float(how[1:])
        elif how[:1] == "^":
            rise, slope = s["alt"] + float(how[1:]) - view.eye[2], r[2] / level; away = rise / slope
            for _ in range(8): away = (rise - away * away / 2 / PLANET) / slope
            if not away > 0: sys.exit(f"{word}: the view does not come to that height")
        elif how == "~": away = None
        else:
            if far is None: far = shoot(p, size)[1]
            away = float(far[int(y), int(x)]) * level or sys.exit(f"{word}: sky in our picture. Give it a distance, @METRES")
        found.append([where, x, y, away])
    fixed = [k for k, f in enumerate(found) if f[3]]
    for k, f in enumerate(found):
        if f[3]: continue
        a, b = max((n for n in fixed if n < k), default=None), min((n for n in fixed if n > k), default=None)
        if a is None or b is None: sys.exit(f"{f[0]}~ lies between no two points")
        (d0, h0), (d1, h1) = ((found[n][3], view.at(*found[n][1:])[2]) for n in (a, b)); t = np.linspace(0, 1, 4001)
        over = np.array([view.at(f[1], f[2], d)[2] for d in d0 + t * (d1 - d0)]) - (h0 + t * (h1 - h0)); turn = np.flatnonzero(over[:-1] * over[1:] <= 0)
        if not len(turn): sys.exit(f"{f[0]}~ lies {'above' if over[0] > 0 else 'below'} any even climb from {found[a][0]} to {found[b][0]}")
        f.append(d0 + t[turn[0]] * (d1 - d0))
    last = None
    for where, x, y, *away in found:
        e, n, z = view.at(x, y, away[-1]); climb = f", climbs {math.degrees(math.atan2(z - last[2], math.hypot(e - last[0], n - last[1]))):.0f}°" if last is not None else ""
        print(f"{e:.0f} {n:.0f} {z - s['alt']:.1f} {faces}   # {where}, {away[-1]:.0f} m away{climb}"); last = (e, n, z)

def chart(shape, out, *words):
    s = named(shape); ends = [abs(v) for l in s["lines"] for q in l for v in q[1:3]]; half = float(words[0]) if words and "," not in words[0] else 1.1 * (max(ends) + s["reach"]) if ends else 1000.0
    up, n, m = 4 * half, 1600, 1500; (lat, lon), alt = s["place"], s["alt"]; fov = math.degrees(2 * math.atan(1.1 / 4))
    far = shoot(dict(lat=lat, lon=lon, alt=alt + up, bearing=0, pitch=-90, fov=fov, weather="off"), (n, n))[1]; focal = n / 2 / math.tan(math.radians(fov) / 2)
    side = (np.arange(m) + 0.5) / m * 2 * half - half; east, north = np.meshgrid(side, -side); drop = (east ** 2 + north ** 2) / 2 / PLANET; z = np.zeros((m, m))
    # From above, high ground leans away from the middle.
    for _ in range(5): k = focal / (up - z + drop); z = up + drop - cv2.remap(far, (n / 2 + east * k - 0.5).astype("f4"), (n / 2 - north * k - 0.5).astype("f4"), cv2.INTER_LINEAR, borderMode=cv2.BORDER_REPLICATE)
    gy, gx = np.gradient(z, 2 * half / m); shade = (0.6 * gx - 0.6 * gy + 0.55) / np.sqrt(gx * gx + gy * gy + 1); image = np.repeat(np.clip(60 + 190 * shade, 0, 255)[..., None], 3, 2).astype(np.uint8)
    step = even(np.ptp(np.percentile(z, (1, 99))), 25)
    for every, colour in ((step, (90, 130, 190)), (5 * step, (30, 70, 200))):
        level = np.floor(z / every); line = np.zeros((m, m), bool); line[:-1] |= level[:-1] != level[1:]; line[:, :-1] |= level[:, :-1] != level[:, 1:]; image[line] = colour
    dot = lambda e, north: (round((e + half) / 2 / half * m), round((half - north) / 2 / half * m)); height = lambda e, north: z[tuple(np.clip(dot(e, north)[::-1], 0, m - 1))]
    if s["lines"]:
        clear = np.full((m, m), 255, np.uint8)
        for l in s["lines"]: cv2.polylines(clear, [np.array([dot(*q[1:3]) for q in l])], False, 0)
        reach = (cv2.distanceTransform(clear, cv2.DIST_L2, 5) < s["reach"] / 2 / half * m).astype(np.uint8); cv2.drawContours(image, cv2.findContours(reach, cv2.RETR_EXTERNAL, cv2.CHAIN_APPROX_NONE)[0], -1, BLUE, 2)
    for name, p in POSES.items():
        if "alt" not in p or not os.path.exists(f"{PHOTOS}/{name}.jpg"): continue
        size = photo(name)[2]; view = View(p, size, (lat, lon))
        if math.hypot(*view.eye[:2]) > 20 * half: continue
        for x in (0, size[0] / 2, size[0]): cv2.line(image, dot(*view.eye[:2]), dot(*view.at(x, size[1] / 2, 40 * half)[:2]), GREEN, 1, cv2.LINE_AA)
    grid = even(2 * half, 10)
    for e in np.arange(math.ceil(-half / grid) * grid, half, grid):
        text(image, f"{e:g}", (dot(e, 0)[0] - 15, 14), WHITE); text(image, f"{e:g}", (3, dot(0, e)[1] + 4), WHITE)
        for north in np.arange(math.ceil(-half / grid) * grid, half, grid): cv2.circle(image, dot(e, north), 2, WHITE, -1); text(image, f"{height(e, north):.0f}", (dot(e, north)[0] + 5, dot(e, north)[1] + 4), WHITE, 0.42)
    for l in s["lines"]:
        cv2.polylines(image, [np.array([dot(*q[1:3]) for q in l])], False, YELLOW, 1, cv2.LINE_AA)
        for q in l: cv2.circle(image, dot(*q[1:3]), 3, YELLOW, -1); text(image, str(q[0]), (dot(*q[1:3])[0] + 6, dot(*q[1:3])[1] - 5), YELLOW, 0.42)
    cv2.imwrite(out, image, [cv2.IMWRITE_JPEG_QUALITY, 92]); print(f"{2 * half:.0f} m wide, north up, a contour every {step:g} m, UP over {alt:g} m")
    for w in words:
        if "," in w: e, north = map(float, w.split(",")); print(f"{e:g} {north:g} {height(e, north):.1f}")

def pose(name, *pairs):
    from scipy.optimize import least_squares
    p, _, size = photo(name); home = (p["lat"], p["lon"]); view = View(p, size, home); far = shoot(p, size)[1]; want, world = [], []
    for pair in pairs:
        (a, b), (x, y) = (map(float, q.split(",")) for q in pair.split("=")); d = float(far[int(y), int(x)]) or sys.exit(f"{x:g},{y:g} is sky in our picture"); r = view.ray(x, y)
        want.append((a, b)); world.append(view.at(x, y, d * math.hypot(r[0], r[1])))
    # Degrees of bearing, pitch, roll and field of view, then metres east, north and up, and how far each may well be off.
    loose = np.array([20, 10, 5, 15, 100, 100, 20.0])
    def moved(v):
        v = v * loose; return p | dict(bearing=p["bearing"] + v[0], pitch=p["pitch"] + v[1], roll=p.get("roll", 0) + v[2], fov=p["fov"] + v[3], lat=home[0] + v[5] / DEGREE,
            lon=home[1] + v[4] / DEGREE / math.cos(math.radians(home[0])), alt=p["alt"] + v[6])
    def off(v): seen = View(moved(v), size, home); return np.array([np.subtract(seen.pixel(w)[:2], a) for w, a in zip(world, want)])
    v = least_squares(lambda v: [*off(v).ravel(), *v], np.zeros(7), loss="soft_l1", f_scale=5).x
    for pair, before, after in zip(pairs, off(np.zeros(7)), off(v)): print(f"{pair}: {math.hypot(*before):.0f} pixels off, now {math.hypot(*after):.1f}")
    print(json.dumps({name: {k: round(n, 7) if isinstance(n, float) else n for k, n in moved(v).items() if k != "above"}}))

tasks = dict(look=look, points=points, map=chart, pose=pose)
if len(sys.argv) < 4 + (sys.argv[1:2] == ["points"]) or sys.argv[1] not in tasks: sys.exit(__doc__)
tasks[sys.argv[1]](*sys.argv[2:])
