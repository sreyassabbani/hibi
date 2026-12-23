# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy", "opencv-python-headless", "pillow"]
# ///
"""Record the clips in the README, without opening a window.

    cargo build --release -p hibi-native
    uv run tools/demo/record.py target/release/hibi-native [clip ...]

Rune plays each clip's script against the real app and captures the bare window at 3x. This
file then adds what a screen recorder would: a backdrop, the traffic lights, a pointer, a
display of the keys pressed and a camera. It needs ffmpeg. The clips themselves are in clips.py.

Names ending in -still become one picture. Each other clip becomes a WebP for the README and a sharper 60 fps MP4, which Git ignores.
"""

import bisect
import functools
import json
import math
import os
import random
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageFont

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
FPS = 60
SRC = 3  # capture pixels per point
WINDOW = (1050, 720)  # points
CANVAS = (1250, 860)  # points: the window and the backdrop around it
OUT = (1600, 1100)  # pixels
SUPER = 2  # frames are drawn this much larger, then averaged down
SETUP = 5.0  # seconds that open the workspace, before the recording starts
FADE = 0.45  # the end dissolves into the first frame, so the loop has no cut
ORIGIN = ((CANVAS[0] - WINDOW[0]) / 2, (CANVAS[1] - WINDOW[1]) / 2 - 4)

KEYCAPS = {"cmd": "⌘", "shift": "⇧", "alt": "⌥", "ctrl": "⌃", "Enter": "↩", "Escape": "esc", "Down": "↓", "Up": "↑"}


def minimum_jerk(u):
    """How a hand moves: no jump in speed or acceleration at either end."""
    return u * u * u * (u * (6 * u - 15) + 10)


class Clip:
    """One recording, written as what a person does. `t` is when the next thing happens."""

    def __init__(self, app, work, theme=None, open_note="Meadow walk.md", setup=(), blank=False):
        self.app, self.work, self.theme = app, work, theme
        self.notes = work / "Field notebook"
        self.blank = self.notes / open_note if blank else None
        self.random = random.Random(7)
        self.events, self.path, self.clicks, self.keys, self.shots = [], [], [], [], []
        self.typing = []
        self.at = (620.0, 470.0)
        self.t = 0.2
        self._key("o", cmd=True, shift=True)
        self.t = 0.6
        self.event(type="file-dialog", path=str(self.notes))
        self.t = 1.2
        self._key("p", cmd=True)
        self.t = 1.5
        self.event(type="type", text=Path(open_note).stem, every=0.01)
        self.t = 2.0
        self._key("Enter")
        self.t = 2.3
        for step in setup:
            step(self)
            self.t += 0.1
        assert self.t <= SETUP, "the setup runs into the recording"
        self.t = SETUP
        self.path.append((self.t, *self.at))
        self.event(type="move", x=self.at[0], y=self.at[1])

    def event(self, t=None, **what):
        self.events.append({"t": round(self.t if t is None else t, 4), **what})

    def _key(self, name, **mods):
        self.event(type="key", name=name, **mods)

    def run(self, *args):
        # The app saves as it goes, so every run starts from the notes as they were.
        shutil.rmtree(self.notes, ignore_errors=True)
        shutil.copytree(HERE / "notes", self.notes)
        if self.blank:
            self.blank.write_text("")
        script = self.work / "script.json"
        script.write_text(json.dumps(sorted(self.events, key=lambda e: e["t"])))
        env = {**os.environ, "HIBI_NATIVE_DATA_DIR": str(self.work)}
        env.pop("HIBI_THEME", None)
        if self.theme:
            env["HIBI_THEME"] = self.theme
        command = [self.app, "--script", script, "--fps", FPS, *args]
        done = subprocess.run([str(c) for c in command], env=env, capture_output=True, text=True)
        if done.returncode:
            sys.exit(done.stderr)

    # Where things are

    def find(self, key):
        """The rectangle of the element with this key, in window points, as of now."""
        tree = self.work / "tree.json"
        self.run("--tree", tree, "--at", round(self.t, 3), "--scale", 1)
        found = []

        def walk(node):
            if isinstance(node, dict):
                if node.get("key") == key and node.get("rect"):
                    found.append(node["rect"])
                node = node.values()
            elif not isinstance(node, list):
                return
            for child in node:
                walk(child)

        walk(json.loads(tree.read_text()))
        if not found:
            sys.exit(f"nothing has the key {key!r} at {self.t:.2f} s")
        return found[0]

    def point(self, target, dx=None, dy=None):
        """A key's centre, or `dx`, `dy` points in from its top left. Points pass through."""
        if not isinstance(target, str):
            return target
        x, y, w, h = self.find(target)
        return (x + (w / 2 if dx is None else dx), y + (h / 2 if dy is None else dy))

    # What the person does

    def wait(self, seconds):
        self.t += seconds

    def move(self, target, dx=None, dy=None, seconds=None):
        (x0, y0), (x1, y1) = self.at, self.point(target, dx, dy)
        far = math.hypot(x1 - x0, y1 - y0)
        if far < 1:
            return
        seconds = seconds or 0.38 + far / 1500
        bow = min(far * 0.05, 16)  # hands swing in a slight arc
        steps = max(2, round(seconds * FPS))
        for i in range(1, steps + 1):
            u = minimum_jerk(i / steps)
            side = bow * math.sin(math.pi * u)
            x = x0 + (x1 - x0) * u + (y1 - y0) / far * side
            y = y0 + (y1 - y0) * u - (x1 - x0) / far * side
            t = self.t + seconds * i / steps
            self.path.append((t, x, y))
            self.event(t, type="move", x=x, y=y)
        self.t += seconds
        self.at = (x1, y1)

    def click(self, target=None, dx=None, dy=None):
        if target is not None:
            self.move(target, dx, dy)
            self.wait(0.12)
        self.keys.append((self.t, "mouse", "click"))
        self.event(type="down", x=self.at[0], y=self.at[1])
        self.event(self.t + 0.09, type="up", x=self.at[0], y=self.at[1])
        self.clicks.append((self.t, self.t + 0.09))
        self.wait(0.12)

    def drag(self, target, dx=None, dy=None, seconds=1.0):
        start = self.t
        self.keys.append((self.t, "mouse", "drag"))
        self.event(type="down", x=self.at[0], y=self.at[1])
        self.wait(0.15)
        self.move(target, dx, dy, seconds)
        self.wait(0.2)
        self.event(type="up", x=self.at[0], y=self.at[1])
        self.clicks.append((start, self.t))
        self.wait(0.05)

    def type(self, text, pace=0.062):
        start = self.t
        for c in text:
            self.keys.append((self.t, "text", KEYCAPS["Enter"] if c == "\n" else c))
            if c == "\n":
                self._key("Enter")
            else:
                self.event(type="type", text=c)
            slow = 2.6 if c in ".,\n" else 1.5 if c == " " else 1.0
            self.t += pace * slow * self.random.uniform(0.7, 1.3)
        self.typing.append((start, self.t))

    def press(self, *keys):
        """`press("cmd", "p")`."""
        *mods, name = keys
        labels = tuple(KEYCAPS.get(k, k.upper()) for k in keys)
        self.keys.append((self.t, "chord", labels) if mods else (self.t, "text", labels[0]))
        self._key(name, **{m: True for m in mods})
        self.typing.append((self.t - 0.05, self.t + 0.05))
        self.wait(0.1)

    # The camera

    def zoom(self, level, target=(525, 360), dx=None, dy=None, lead=0.35):
        """Head for `level` times life size around a target, starting `lead` seconds early."""
        x, y = self.point(target, dx, dy)
        w, h = CANVAS[0] / level, CANVAS[1] / level
        x = min(max(x + ORIGIN[0], w / 2), CANVAS[0] - w / 2)
        y = min(max(y + ORIGIN[1], h / 2), CANVAS[1] - h / 2)
        self.shots.append((self.t - lead, x, y, w))

    def wide(self, lead=0.0):
        self.zoom(1.0, lead=lead)


def camera(shots, frames):
    """Centre and width of the view on each frame.

    Four low-pass filters in a row chase the current shot. Speed, acceleration and jerk all stay
    continuous, so moves ease in, ease out, and bend into each other when they overlap. Filtering
    the view's rectangle, not its zoom level, keeps one point of the picture still in each move.
    """
    times = [s[0] for s in shots]
    wide = np.array([CANVAS[0] / 2, CANVAS[1] / 2, CANVAS[0]])
    stages, substeps, rate = [wide.copy() for _ in range(4)], 8, 7.5
    blend = 1 - math.exp(-rate / FPS / substeps)
    out = []
    for frame in range(frames):
        now = bisect.bisect_right(times, SETUP + frame / FPS) - 1
        goal = np.array(shots[now][1:]) if now >= 0 else wide
        for _ in range(substeps):
            follow = goal
            for stage in stages:
                stage += (follow - stage) * blend
                follow = stage
        out.append(stages[-1].copy())
    return out


# Drawing. Colours are BGR, as OpenCV reads them.


def bgr(rgb):
    return np.array([rgb & 255, rgb >> 8 & 255, rgb >> 16 & 255], np.float32)


def blurred(mask, sigma):
    """A wide Gaussian blur, done small."""
    small = cv2.resize(mask, None, fx=1 / 6, fy=1 / 6, interpolation=cv2.INTER_AREA)
    small = cv2.GaussianBlur(small, (0, 0), sigma / 6)
    return cv2.resize(small, mask.shape[::-1], interpolation=cv2.INTER_CUBIC)


def rounded(w, h, radius):
    mask = Image.new("L", (w * 4, h * 4))
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, w * 4 - 1, h * 4 - 1), radius * 4, fill=255)
    return np.asarray(mask.resize((w, h), Image.LANCZOS), np.float32) / 255


def mesh(colors, w, h):
    """A soft blend of colours."""
    y, x = np.mgrid[0 : h // 10, 0 : w // 10].astype(np.float32)
    x, y = x / (w // 10), y / (h // 10)
    total = np.zeros((*x.shape, 3), np.float32)
    weight = np.full((*x.shape, 1), 1e-6, np.float32)
    for color, cx, cy, spread in colors:
        near = np.exp(-((x - cx) ** 2 + (y - cy) ** 2) / (2 * spread**2))[..., None]
        total += near * bgr(color)
        weight += near
    return cv2.resize(total / weight, (w, h), interpolation=cv2.INTER_CUBIC)


def backdrop(colors):
    """The mesh with the window's shadow on it, at capture size."""
    w, h = CANVAS[0] * SRC, CANVAS[1] * SRC
    image = mesh(colors, w, h)
    ox, oy = (round(v * SRC) for v in ORIGIN)
    ww, wh = WINDOW[0] * SRC, WINDOW[1] * SRC
    for sigma, drop, strength in ((30, 24, 0.42), (5, 3, 0.22)):
        mask = np.zeros((h, w), np.float32)
        top = oy + drop * SRC
        mask[top : top + wh, ox : ox + ww] = strength
        image *= 1 - blurred(mask, sigma * SRC)[..., None] * (1 - bgr(0x1A1838) / 255)
    noise = np.random.default_rng(1).uniform(-0.5, 0.5, (h, w, 1))
    return np.clip(image + noise + 0.5, 0, 255).astype(np.uint8)


def traffic_lights(frame):
    size = 14 * SRC
    for x, color in ((12, 0xFF5F57), (35, 0xFEBC2E), (58, 0x28C840)):
        disc = rounded(size, size, size / 2)[..., None]
        spot = frame[11 * SRC : 11 * SRC + size, x * SRC : x * SRC + size]
        spot[:] = spot * (1 - disc) + bgr(color) * disc


@functools.cache
def pointer():
    """The macOS arrow at 16 pixels a point, its tip at (3, 3) points."""
    k = 16
    arrow = [(0, 0), (0, 16.2), (3.7, 12.7), (6.1, 18.3), (8.7, 17.2), (6.3, 11.7), (11.5, 11.7)]
    shape = [((x + 3) * k, (y + 3) * k) for x, y in arrow]
    size = (18 * k, 27 * k)
    rim, body = Image.new("L", size), Image.new("L", size)
    ImageDraw.Draw(body).polygon(shape, fill=255)
    pen = ImageDraw.Draw(rim)
    pen.polygon(shape, fill=255)
    pen.line([*shape, shape[0], shape[1]], fill=255, width=round(2.3 * k), joint="curve")
    rim, body = (np.asarray(m, np.float32) / 255 for m in (rim, body))
    shade = cv2.GaussianBlur(np.roll(rim, round(1.2 * k), 0), (0, 0), 1.3 * k) * 0.4
    alpha = rim + shade * (1 - rim)
    white = np.maximum(rim - body, 0) / np.maximum(alpha, 1e-6)
    return np.dstack([alpha, white]), k


def paint(frame, layer, matrix, opacity=1.0):
    """Blend an (alpha, white) layer into the frame, placed to a fraction of a pixel."""
    h, w = layer.shape[:2]
    ends = matrix @ np.array([[0, w], [0, h], [1, 1]], np.float64)
    x0, y0 = np.maximum(np.floor(ends.min(1)).astype(int) - 1, 0)
    x1, y1 = np.minimum(np.ceil(ends.max(1)).astype(int) + 1, (frame.shape[1], frame.shape[0]))
    if x0 >= x1 or y0 >= y1:
        return
    local = matrix.copy()
    local[:, 2] -= (x0, y0)
    shrink = 1 / matrix[0, 0]
    if shrink > 2:  # average first, or thin edges break up
        layer = cv2.GaussianBlur(layer, (0, 0), shrink * 0.35)
    got = cv2.warpAffine(layer, local, (int(x1 - x0), int(y1 - y0)), flags=cv2.INTER_LINEAR)
    alpha = got[..., :1] * opacity
    spot = frame[y0:y1, x0:x1]
    spot[:] = spot * (1 - alpha) + 255 * got[..., 1:] * alpha


def pressed(clip, t):
    """What the key display holds at `t`: the last shortcut, click, or run of typing."""
    shown, last = ("idle", ""), -math.inf
    for at, kind, what in clip.keys:
        if at > t:
            break
        if at < SETUP:
            continue
        typing = kind == "text" and shown[0] == "text" and at - last < 1.2
        shown, last = (kind, shown[1] + what if typing else what), at
    return shown


@functools.cache
def key_display(kind, what):
    """A panel of one size, so it stays put while what it holds changes."""
    k = SUPER * OUT[0] / CANVAS[0]
    pad, w, h = round(20 * k), round(300 * k), round(44 * k)
    whole = (w + pad * 2, h + pad * 2)
    alpha, white, shade = (Image.new("L", whole) for _ in range(3))
    box = (pad, pad, pad + w, pad + h)
    for layer, value in ((shade, 110), (alpha, 236), (white, 30)):
        ImageDraw.Draw(layer).rounded_rectangle(box, round(13 * k), fill=value)
    ImageDraw.Draw(white).rounded_rectangle(box, round(13 * k), outline=72, width=round(k))

    face = ImageFont.truetype(str(ROOT / "assets/fonts/GeistMono-Variable.ttf"), round(19 * k))
    face.set_variation_by_axes([500])
    symbols = ImageFont.truetype("/System/Library/Fonts/SFNS.ttf", round(19 * k))
    font = lambda label: symbols if label in "⌘⇧⌥⌃" else face  # noqa: E731
    ink = Image.new("L", whole)
    draw, middle, center = ImageDraw.Draw(ink), pad + h / 2, pad + w / 2
    if kind == "chord":
        size, gap = round(28 * k), round(6 * k)
        widths = [max(size, round(font(s).getlength(s) + 16 * k)) for s in what]
        x = center - (sum(widths) + gap * (len(widths) - 1)) / 2
        for label, wide in zip(what, widths):
            key = (x, middle - size / 2, x + wide, middle + size / 2)
            draw.rounded_rectangle(key, round(7 * k), outline=120, width=round(1.2 * k))
            draw.text((x + wide / 2, middle), label, 245, font(label), anchor="mm")
            x += wide + gap
    elif kind == "text":
        # Monospace cells, so the letters already there don't move until the panel is full.
        cell, room = face.getlength("0"), w - 2 * round(16 * k)
        left = pad + round(16 * k) + min(0, room - cell * len(what))
        for i, c in enumerate(what):
            draw.text((left + cell * (i + 0.5), middle), c, 245, font(c), anchor="mm")
        ramp = np.clip((np.arange(whole[0]) - pad - 8 * k) / (30 * k), 0, 1)
        if room >= cell * len(what):
            ramp[:] = 1
        ink = Image.fromarray((np.asarray(ink) * ramp).astype(np.uint8))
    elif kind == "mouse":
        draw.text((center, middle), what, 200, face, anchor="mm")
    else:  # a keyboard, before anything is pressed
        u, line = 1.1 * k, dict(fill=130, width=round(1.6 * k))
        draw.rounded_rectangle((center - 10 * u, middle - 8 * u, center + 10 * u, middle + 8 * u),
                               2 * u, outline=130, width=round(1.6 * k))  # fmt: skip
        for x, y in ((-6, -4), (-2, -4), (2, -4), (6, -4), (-4, 0), (0, 0), (4, 0)):
            dot = 0.9 * u
            draw.ellipse((center + x * u - dot, middle + y * u - dot,
                          center + x * u + dot, middle + y * u + dot), fill=130)  # fmt: skip
        draw.line((center - 5 * u, middle + 4 * u, center + 5 * u, middle + 4 * u), **line)

    alpha, white, shade, ink = (np.asarray(m, np.float32) / 255 for m in (alpha, white, shade, ink))
    white = np.maximum(white, ink)
    shade = cv2.GaussianBlur(np.roll(shade, round(4 * k), 0), (0, 0), 6 * k)
    both = alpha + shade * (1 - alpha)
    return np.dstack([both, white * alpha / np.maximum(both, 1e-6)])


def smooth(u):
    u = min(max(u, 0.0), 1.0)
    return u * u * (3 - 2 * u)


def pointer_at(clip, t):
    """Where the pointer is, how large, and how visible. Typing hides it, as macOS does."""
    i = max(bisect.bisect_right([p[0] for p in clip.path], t) - 1, 0)
    (t0, x, y), after = clip.path[i], clip.path[min(i + 1, len(clip.path) - 1)]
    if after[0] > t > t0 and after[0] - t0 < 0.05:
        u = (t - t0) / (after[0] - t0)
        x, y = x + (after[1] - x) * u, y + (after[2] - y) * u
    press = max((smooth((t - a + 0.05) / 0.07) * smooth((b + 0.16 - t) / 0.16) for a, b in clip.clicks), default=0)
    hidden_since = max((a for a, _ in clip.typing if a <= t), default=None)
    shown = 1.0
    if hidden_since is not None:
        moved = next((p[0] for p in clip.path if p[0] > hidden_since), math.inf)
        shown = max(1 - smooth((t - hidden_since) / 0.18), smooth((t - moved) / 0.15))
    return x, y, 1 - 0.12 * press, shown


class Stage:
    """The backdrop with the window on it, and views of the two together."""

    def __init__(self, colors):
        self.scene = backdrop(colors)
        self.size = w, h = WINDOW[0] * SRC, WINDOW[1] * SRC
        ox, oy = (round(v * SRC) for v in ORIGIN)
        self.window = self.scene[oy : oy + h, ox : ox + w]
        self.behind = self.window.copy()
        corner = 12 * SRC
        self.mask = rounded(w, h, corner)[..., None]
        ends = slice(None, corner), slice(-corner, None)
        self.corners = [(a, b) for a in ends for b in ends]

    def show(self, frame):
        traffic_lights(frame)
        for at in self.corners:
            frame[at] = frame[at] * self.mask[at] + self.behind[at] * (1 - self.mask[at])
        self.window[:] = frame

    def view(self, cx, cy, w):
        """The picture `w` points wide around a point, with its pixels per point and offset."""
        big = (OUT[0] * SUPER, OUT[1] * SUPER)
        k = big[0] / w
        shift = (big[0] / 2 - cx * k, big[1] / 2 - cy * k)
        matrix = np.array([[k / SRC, 0, shift[0]], [0, k / SRC, shift[1]]])
        return cv2.warpAffine(self.scene, matrix, big, flags=cv2.INTER_CUBIC,
                              borderMode=cv2.BORDER_REPLICATE), k, shift  # fmt: skip


def still(clips, colors, out):
    """One picture. Several clips share the window, cut on a slant."""
    shots = []
    for clip in clips:
        snap = clip.work / "snap.png"
        clip.run("--snap", snap, "--at", round(clip.t, 3), "--scale", SRC)
        shots.append(cv2.imread(str(snap)).astype(np.float32))
    stage = Stage(colors)
    w, h = stage.size
    y, x = np.mgrid[0:h, 0:w].astype(np.float32)
    lean = x + (y - h / 2) * 0.26
    frame = shots[0]
    for i, shot in enumerate(shots[1:], 1):
        after = np.clip(lean - w * i / len(shots) + 0.5, 0, 1)[..., None]
        frame = frame * (1 - after) + shot * after
    stage.show(frame := np.clip(frame + 0.5, 0, 255).astype(np.uint8))
    view, *_ = stage.view(CANVAS[0] / 2, CANVAS[1] / 2, CANVAS[0])
    view = cv2.cvtColor(cv2.resize(view, OUT, interpolation=cv2.INTER_AREA), cv2.COLOR_BGR2RGB)
    Image.fromarray(view).save(out.with_suffix(".webp"), quality=90, method=6)


def render(clip, colors, out):
    seconds = clip.t - SETUP
    frames = round(seconds * FPS)
    raw, master = clip.work / "raw.mp4", clip.work / "master.mkv"
    clip.run("--start", SETUP, "--frames", frames, "--scale", SRC, "--video", raw, "--crf", 6)

    stage = Stage(colors)
    size = stage.size
    reader = subprocess.Popen(
        ["ffmpeg", "-v", "error", "-i", raw, "-f", "rawvideo", "-pix_fmt", "bgr24", "-"],
        stdout=subprocess.PIPE,
    )
    writer = subprocess.Popen(
        ["ffmpeg", "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "bgr24", "-s", "%dx%d" % OUT,
         "-r", str(FPS), "-i", "-", "-c:v", "libx264rgb", "-qp", "0", "-preset", "ultrafast", master],
        stdin=subprocess.PIPE,
    )  # fmt: skip
    views = camera(clip.shots, frames)
    first = None
    for i in range(frames):
        data = reader.stdout.read(size[0] * size[1] * 3)
        if len(data) < size[0] * size[1] * 3:
            sys.exit(f"the capture stopped at frame {i} of {frames}")
        stage.show(np.frombuffer(data, np.uint8).reshape(size[1], size[0], 3).copy())
        t = SETUP + i / FPS
        view, k, shift = stage.view(*views[i])

        x, y, scale, shown = pointer_at(clip, t)
        if shown > 0:
            layer, per = pointer()
            s = 1.35 * scale * math.sqrt(k * SUPER * OUT[0] / CANVAS[0]) / per
            tip = ((x + ORIGIN[0]) * k + shift[0], (y + ORIGIN[1]) * k + shift[1])
            paint(view, layer, np.array([[s, 0, tip[0] - 3 * per * s], [0, s, tip[1] - 3 * per * s]]), shown)
        # In the wide shot this sits in the gap under the window.
        layer = key_display(*pressed(clip, t))
        gap = (ORIGIN[1] + WINDOW[1] + CANVAS[1]) / 2 * SUPER * OUT[0] / CANVAS[0]
        left = (view.shape[1] - layer.shape[1]) / 2
        paint(view, layer, np.array([[1.0, 0, left], [0, 1.0, gap - layer.shape[0] / 2]]))

        view = cv2.resize(view, OUT, interpolation=cv2.INTER_AREA)
        first = view if first is None else first
        left = (frames - 1 - i) / FPS
        if left < FADE:
            u = smooth(1 - left / FADE)
            view = cv2.addWeighted(view, 1 - u, first, u, 0)
        writer.stdin.write(view.tobytes())
    writer.stdin.close()
    if writer.wait() or reader.wait():
        sys.exit("ffmpeg failed")
    raw.unlink()
    encode(master, out)


def encode(master, out):
    """An MP4 at full size, and a smaller looping WebP that GitHub plays inline."""
    ffmpeg = ["ffmpeg", "-v", "error", "-y", "-i", master]
    subprocess.run(
        [*ffmpeg, "-c:v", "libx264", "-crf", "17", "-preset", "slow", "-pix_fmt", "yuv420p",
         "-movflags", "+faststart", out.with_suffix(".mp4")], check=True)  # fmt: skip
    w, h, rate = 1280, 880, 30
    small = subprocess.Popen(
        [*ffmpeg, "-vf", f"fps={rate},scale={w}:{h}:flags=lanczos", "-f", "rawvideo",
         "-pix_fmt", "rgb24", "-"], stdout=subprocess.PIPE)  # fmt: skip
    images, times = [], []
    while data := small.stdout.read(w * h * 3):
        if images and data == images[-1].tobytes():
            times[-1] += 1
        else:
            images.append(Image.frombytes("RGB", (w, h), data))
            times.append(1)
    ends = np.round(np.cumsum(times) * 1000 / rate).astype(int)
    images[0].save(out.with_suffix(".webp"), save_all=True, append_images=images[1:], loop=0,
                   duration=np.diff(ends, prepend=0).tolist(), quality=60, method=4)  # fmt: skip


def main():
    from clips import CLIPS

    app, *names = sys.argv[1:] or sys.exit(__doc__)
    out = Path(os.environ.get("DEMO_OUT", ROOT / "docs/media"))
    out.mkdir(parents=True, exist_ok=True)
    for name in names or CLIPS:
        make, colors, *takes = CLIPS[name]
        with tempfile.TemporaryDirectory(prefix="hibi-demo-") as work:
            clips = []
            for i, options in enumerate(takes):
                (folder := Path(work, str(i))).mkdir()
                clips.append(Clip(Path(app).resolve(), folder, **options))
                make(clips[-1])
            if name.endswith("-still"):
                still(clips, colors, out / name)
            else:
                render(clips[0], colors, out / name)
        print(name, *(f"{f.suffix} {f.stat().st_size / 1e6:.1f} MB" for f in sorted(out.glob(f"{name}.*"))))


if __name__ == "__main__":
    main()
