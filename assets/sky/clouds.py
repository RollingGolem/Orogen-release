# /// script
# requires-python = "==3.12.*"
# dependencies = ["numpy==2.2.6", "scipy==1.16.1", "torch==2.8.0"]
# ///
"""uv run assets/sky/clouds.py

Simulates the fair-weather clouds once, in about a quarter of an hour on a graphics card:
cumulus.bc: BC5 volume, a large-eddy simulation of moist air over warm ground (after the BOMEX case).
    Red is vapour above saturation from -1.5 to 1.5 g/kg, green the share of the sky each point sees.
cirrus.bc: BC4 with mips, ice falling out of high cells through sheared wind; the root of density / 4.
Both tile.
"""

import math
from pathlib import Path

import numpy as np
import torch
from scipy import ndimage

torch.set_grad_enabled(False)
D = torch.device("cuda")
G, CP, L, RV, RD, T0 = 9.81, 1005.0, 2.5e6, 461.5, 287.0, 300.0
LAYERS = 80
HERE = Path(__file__).resolve().parent


def rand(*shape):
    return torch.rand(*shape, device=D, generator=DICE)


def randn(*shape):
    return torch.randn(*shape, device=D, generator=DICE)


class Field:
    """Boussinesq flow on a staggered grid (z, y, x), periodic sideways, with a fifth-order upwind scheme."""

    STATE = ("u", "v", "w", "heat", "water")

    def __init__(self, n, layers, dx, shear):
        self.n, self.layers, self.dx = n, layers, dx
        z = (torch.arange(layers, device=D) + 0.5) * dx

        def profile(heights, values):
            line = np.interp(z.cpu().numpy(), heights, values)
            return torch.tensor(line, dtype=torch.float32, device=D)[:, None, None]

        self.heat0 = profile([0, 520, 1480, 2000, 3000], [298.7, 298.7, 302.4, 308.2, 311.85]) - T0
        self.water0 = profile([0, 520, 1480, 2000, 3000], [17e-3, 16.3e-3, 10.7e-3, 4.2e-3, 3e-3])
        self.pressure = (101500 * (1 - G * z / (CP * 299)) ** (CP / RD))[:, None, None]
        self.exner = (self.pressure / 1e5) ** (RD / CP)
        self.wind = (shear * (z - 700) / 1000).clamp(-3, 6)[:, None, None]
        shape, low = (layers, n, n), (z < 1000)[:, None, None]
        self.heat = self.heat0 + low * 0.1 * (2 * rand(shape) - 1)
        self.water = self.water0 + low * 2.5e-5 * (2 * rand(shape) - 1)
        self.u = self.wind.expand(shape).clone()
        self.v, self.w = torch.zeros(shape, device=D), torch.zeros(shape, device=D)
        self.setup()

    def setup(self):
        """The spectrum of the discrete Laplacian, and a sponge under the lid."""
        n, layers = self.n, self.layers

        def eigen(k, period):
            return 2 * (1 - torch.cos(2 * math.pi * k / period))

        rows = torch.arange(layers, device=D)
        kx, ky = torch.arange(n // 2 + 1, device=D), torch.arange(n, device=D)
        self.laplace = -(eigen(rows, 2 * layers)[:, None, None] + eigen(ky, n)[:, None] + eigen(kx, n)) / self.dx**2
        self.laplace[0, 0, 0] = 1
        self.cosines = torch.cos(math.pi * rows[:, None] * (rows + 0.5) / layers) * math.sqrt(2 / layers)
        self.cosines[0] *= math.sqrt(0.5)
        self.sponge = (((rows / layers - 0.85) / 0.15).clamp(0, 1) ** 2 / 60)[:, None, None]

    def surplus(self):
        """Cloud water where positive: vapour above saturation less what condensing it warms."""
        t = (self.heat + T0) * self.exner
        steam = 611.2 * torch.exp(17.67 * (t - 273.15) / (t - 29.65))
        full = 0.622 * steam / (self.pressure - 0.378 * steam)
        return (self.water - full) / (1 + L * L * full / (CP * RV * t * t))

    def project(self):
        """Takes out the pressure gradient that keeps the flow free of divergence."""
        below = torch.cat([torch.zeros_like(self.w[:1]), self.w[:-1]])
        spectrum = torch.fft.rfft2((self.u - self.u.roll(1, 2) + self.v - self.v.roll(1, 1) + self.w - below) / self.dx)

        def across(matrix, a):
            return torch.complex(torch.tensordot(matrix, a.real, 1), torch.tensordot(matrix, a.imag, 1))

        spectrum = across(self.cosines, spectrum) / self.laplace
        spectrum[0, 0, 0] = 0
        p = torch.fft.irfft2(across(self.cosines.T, spectrum), s=(self.n, self.n))
        self.u -= (p.roll(-1, 2) - p) / self.dx
        self.v -= (p.roll(-1, 1) - p) / self.dx
        self.w[:-1] -= (p[1:] - p[:-1]) / self.dx
        self.w[-1] = 0

    def carry(self, a, speed, axis):
        if axis:
            at = lambda k: a.roll(-k, axis)
        else:
            rows = torch.arange(self.layers, device=D)
            at = lambda k: a[(rows + k).clamp(0, self.layers - 1)]
        one, back, two, back2, three = at(1), at(-1), at(2), at(-2), at(3)
        flux = speed * (37 * (a + one) - 8 * (back + two) + back2 + three)
        flux -= speed.abs() * (10 * (one - a) - 5 * (two - back) + three - back2)
        flux /= 60 * self.dx
        if axis:
            return flux.roll(1, axis) - flux
        flux[-1] = 0
        out = -flux
        out[1:] += flux[:-1]
        return out

    def advect(self, a, u, v, w):
        return self.carry(a, u, 2).add_(self.carry(a, v, 1)).add_(self.carry(a, w, 0))

    def change(self, sensible, latent):
        u, v, w = self.u, self.v, self.w
        up = lambda a: torch.cat([a[1:], a[-1:]])
        mid = lambda axis: [0.5 * (a + (a.roll(-1, axis) if axis else up(a))) for a in (u, v, w)]
        cloud = self.surplus().clamp(min=0)
        warm = self.heat + T0 + L / (CP * self.exner) * cloud
        lift = warm * (1 + 0.61 * (self.water - cloud) - cloud)
        lift = G / T0 * (lift - lift.mean((1, 2), keepdim=True))
        out = [self.advect(u, *mid(2)), self.advect(v, *mid(1)), self.advect(w, *mid(0))]
        out[2] += 0.5 * (lift + up(lift)) - self.sponge * w
        drag = (u[0] ** 2 + v[0] ** 2 + 0.25).sqrt() * 1.5e-3 / self.dx
        out[0][0] -= drag * u[0]
        out[1][0] -= drag * v[0]
        out[0] += (self.wind - u.mean((1, 2), keepdim=True)) / 1800
        for a, rest, source in ((self.heat, self.heat0, sensible), (self.water, self.water0, latent)):
            d = self.advect(a, u, v, w) - self.sponge * (a - rest)
            d[0] += source / self.dx
            out.append(d)
        return out

    def run(self, seconds, sensible, latent):
        while seconds > 0:
            top = max(self.u.abs().max() + self.v.abs().max(), 1.5 * self.w.abs().max())
            dt = min(0.8 * self.dx / float(top), 0.2 * self.dx, seconds)
            old = [getattr(self, name).clone() for name in self.STATE]
            for part in (1 / 3, 1 / 2, 1):
                for name, was, d in zip(self.STATE, old, self.change(sensible, latent)):
                    setattr(self, name, d.mul_(part * dt).add_(was))
                self.w[-1] = 0
                self.project()
            seconds -= dt

    def refine(self):
        """Halves the cells."""
        for name in self.STATE:
            a = getattr(self, name)
            for axis in range(3):
                a = a.repeat_interleave(2, axis)
            for axis in (1, 2):
                a = 0.25 * (a.roll(1, axis) + 2 * a + a.roll(-1, axis))
            setattr(self, name, a)
        self.n, self.layers, self.dx = 2 * self.n, 2 * self.layers, self.dx / 2
        for name in ("heat0", "water0", "pressure", "exner", "wind"):
            line = getattr(self, name).view(1, 1, -1)
            line = torch.nn.functional.interpolate(line, size=self.layers, mode="linear")
            setattr(self, name, line.view(-1, 1, 1))
        self.setup()
        self.project()


def openness(cloud, dx):
    """The share of the sky's light that reaches each cell from above."""
    # Droplets of 10 um scatter forward, so light carries on for about seven free paths.
    extinction = 0.15 * 150 * cloud
    out, total = torch.zeros_like(cloud), 0
    for ring, rise in enumerate((0.25, 0.5, 0.75, 0.95)):
        for k in range(10):
            angle, run = 2 * math.pi * (k + 0.5 * ring) / 10, math.sqrt(1 - rise * rise) / rise
            x, y = run * math.cos(angle), run * math.sin(angle)
            i, j = math.floor(x), math.floor(y)
            depth = torch.zeros_like(cloud[0])
            for layer in range(len(cloud) - 1, -1, -1):
                half = extinction[layer] * dx / rise / 2
                depth = depth + half
                out[layer] += rise * torch.exp(-depth)
                depth = depth + half
                depth = sum(
                    depth.roll((-j - b, -i - a), (0, 1)) * abs(1 - a - x + i) * abs(1 - b - y + j)
                    for a in (0, 1)
                    for b in (0, 1)
                )
            total += rise
    return out / total


def bc4(a):
    """The blocks of slices (z, y, x) in 0..1."""
    a = (a.clamp(0, 1) * 255).round()
    slices, h, w = a.shape
    a = a.view(slices, h // 4, 4, w // 4, 4).permute(0, 1, 3, 2, 4).reshape(-1, 16)
    high, low = a.amax(1), a.amin(1)
    step = ((a - low[:, None]) / (high - low).clamp(min=1)[:, None] * 7).round().long()
    code = torch.tensor([1, 7, 6, 5, 4, 3, 2, 0], device=a.device)[step] * (high > low)[:, None]
    bits = (code << (3 * torch.arange(16, device=a.device))).sum(1)
    rows = [high.byte(), low.byte()] + [((bits >> (8 * i)) & 255).byte() for i in range(6)]
    return torch.stack(rows, 1)


def cumulus():
    field = Field(256, 64, 40.0, 1.2)
    field.run(2.2 * 3600, 0.02, 6.5e-5)
    field.refine()
    torch.cuda.empty_cache()
    field.run(0.35 * 3600, 0.02, 6.5e-5)
    pack_cumulus(field.surplus(), field.dx)


def solid(surplus, least=1500, sag=6):
    """Smooths over the grid, keeps the clouds of at least `least` cells and rests the clouds on one flat base."""

    def smooth(a):
        for axis in (1, 2):
            a = 0.25 * (a.roll(1, axis) + 2 * a + a.roll(-1, axis))
        return a

    surplus = smooth(surplus)
    # Clouds that cross the edge of the tile count whole.
    core = np.pad((surplus > 0).cpu().numpy(), ((0, 0), (128, 128), (128, 128)), mode="wrap")
    labels, _ = ndimage.label(core)
    whole = np.bincount(labels.ravel()) >= least
    whole[0] = False
    near = ndimage.binary_dilation(whole[labels], iterations=5)[:, 128:-128, 128:-128]
    surplus = torch.where(torch.from_numpy(near).to(surplus.device), surplus, surplus.clamp(max=-7e-4))
    # The updraft condenses at one height. What the coarse cells lost to mixing below `sag` layers is given back.
    for _ in range(sag):
        surplus[1:-1] = torch.maximum(surplus[1:-1], surplus[2:] - 9e-5)
    return surplus


EDGE = 16  # Cells that wrap around, more than an eddy moves any.


def billow(surplus, swell=1.6, flat=0.62):
    """Swells the clouds out in all directions by eddies of a few cells, which the grid is too coarse to hold. The sky shows its layers `flat`."""
    layers, n = surplus.shape[:2]
    high, wide, long = torch.fft.fftfreq(2 * layers, flat), torch.fft.fftfreq(n), torch.fft.rfftfreq(n)
    k = torch.sqrt(high[:, None, None] ** 2 + wide[:, None] ** 2 + long**2).to(D)
    weight = torch.where((k > 1 / 22) & (k < 1 / 4), k.clamp(min=0.01) ** -2.5, 0.0)
    rows = [torch.arange(size, device=D, dtype=torch.float32) for size in (layers, n, n)]
    grid = []
    for axis, at in enumerate(torch.meshgrid(*rows, indexing="ij")):
        eddy = torch.fft.irfftn(torch.fft.rfftn(randn(2 * layers, n, n)) * weight)[:layers]
        size = surplus.shape[axis] + (EDGE * 2 if axis else 0)
        moved = at + (EDGE if axis else 0) + eddy / eddy.std() * swell / (1 if axis else flat) * (0.3 + 3 * rows[0] / layers).clamp(max=1)[:, None, None]
        grid.insert(0, moved * 2 / (size - 1) - 1)
    around = torch.cat([surplus[:, -EDGE:], surplus, surplus[:, :EDGE]], 1)
    around = torch.cat([around[..., -EDGE:], around, around[..., :EDGE]], 2)
    swollen = torch.nn.functional.grid_sample(around[None, None], torch.stack(grid, -1)[None], padding_mode="border", align_corners=True)[0]
    # What reading between the cells evened out.
    return (swollen + 0.3 * (swollen - torch.nn.functional.avg_pool3d(swollen, 3, 1, 1, count_include_pad=False)))[0]


def pack_cumulus(surplus, dx):
    cloudy = torch.nonzero((surplus > 1e-5).float().mean((1, 2)) > 1e-4)[:, 0]
    base = int(cloudy[0]) - 1
    assert int(cloudy[-1]) < base + LAYERS, "the towers rise above the volume"
    surplus = billow(solid(surplus[base : base + LAYERS]))
    sky = openness(surplus.clamp(min=0), dx)
    blocks = torch.cat([bc4(0.5 + 0.5 * surplus / 1.5e-3), bc4(sky)], 1)
    blocks.cpu().numpy().tofile(HERE / "cumulus.bc")


SPAN = 32768.0


def noise(low, high, slope=-1.6, stretch=1.0, n=512):
    """Periodic, with wavelengths from `low` to `high` metres and unit variance."""
    k = torch.fft.fftfreq(n, device=D) * n
    r = torch.sqrt(k**2 + (k[:, None] * stretch) ** 2)
    weight = torch.where((r >= SPAN / high) & (r <= SPAN / low), r.clamp(min=1) ** slope, 0.0)
    a = torch.fft.ifft2(torch.fft.fft2(randn(n, n)) * weight).real
    return (a - a.mean()) / a.std()


def corners(p, n):
    """The four texels around positions in metres, with their weights."""
    q = p / SPAN * n - 0.5
    cell = q.floor()
    f, cell = q - cell, cell.long()
    for x in (0, 1):
        for y in (0, 1):
            weight = (f[:, 0] if x else 1 - f[:, 0]) * (f[:, 1] if y else 1 - f[:, 1])
            yield ((cell[:, 1] + y) % n) * n + (cell[:, 0] + x) % n, weight


def at(a, p):
    return sum(a.view(-1)[index] * weight for index, weight in corners(p, len(a)))


def cirrus(side=2048, cells=3000, threads=22):
    moist = noise(5000, 20000, -1.2, 1.7) + 0.55 * noise(900, 5000, -1.2)
    head = rand(400000, 2) * SPAN
    wet = at(moist, head)
    head = head[torch.multinomial(torch.exp(2.1 * wet) * (wet > 0.35), cells, generator=DICE)]
    size, length = 50 * torch.exp(0.7 * randn(cells)), 3300 * torch.exp(0.65 * randn(cells))
    heading = 0.45 + 0.33 * at(noise(9000, 33000), head) + 0.10 * randn(cells)
    bend = -0.5 + 0.27 * randn(cells)
    start = randn(cells, threads, 2) * size[:, None, None]
    strength = torch.exp(0.9 * randn(cells, threads))
    reach = length[:, None] * (0.45 + 0.55 * rand(cells, threads))
    phase = 40 * rand(cells, threads)
    eddies = [(noise(1500, 7000), noise(1500, 7000), 210), (noise(260, 1500, -1.3), noise(260, 1500, -1.3), 20)]
    share = torch.exp(0.8 * randn(cells)) * size.clamp(max=300) ** 0.5 * length**0.6
    out = torch.zeros(side * side, device=D)
    n = 1_500_000
    for _ in range(60):
        i = torch.multinomial(share, n, replacement=True, generator=DICE)
        j = torch.randint(threads, (n,), device=D, generator=DICE)
        # Trails hook below the cell and run straight along the shear further down, where the ice dries up.
        age = rand(n) ** 1.35
        fallen, angle = reach[i, j] * age, heading[i] + bend[i] * (1 - age)
        p = head[i] + start[i, j] * (1 + 1.2 * age)[:, None]
        p += fallen[:, None] * torch.stack([torch.cos(angle), torch.sin(angle)], 1)
        veil = rand(n) < 0.5
        spread = torch.where(veil, 50 + 330 * age * rand(n), 7 + 34 * age * (0.4 + rand(n)))
        p += randn(n, 2) * spread[:, None]
        for x, y, size_ in eddies:
            p += size_ * (0.35 + age)[:, None] * torch.stack([at(x, p), at(y, p)], 1)
        puffs = 0.5 + 0.5 * torch.sin(phase[i, j] + fallen / 260) * torch.sin(1.7 * phase[i, j] + fallen / 610)
        mass = strength[i, j] * (1 - age) ** 0.8 * (age * 9).clamp(max=1) * torch.where(veil, 0.55, 0.25 + puffs)
        for index, weight in corners(p, side):
            out.index_add_(0, index, mass * weight)
    out = out.view(side, side)
    out /= torch.quantile(out[::4, ::4].flatten(), 0.985)
    with open(HERE / "cirrus.bc", "wb") as file:
        while True:
            full = out.repeat(max(1, 4 // len(out)), max(1, 4 // len(out)))
            bc4((full[None] / 4).clamp(max=1).sqrt()).cpu().numpy().tofile(file)
            if len(out) == 1:
                break
            out = torch.nn.functional.avg_pool2d(out[None], 2)[0]


if __name__ == "__main__":
    DICE = torch.Generator(device=D)
    DICE.manual_seed(7)
    cirrus()
    cumulus()
