# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy", "opencv-python-headless", "pillow", "pyobjc-framework-Quartz"]
# ///
"""Time how long each app takes to show a note, and draw the README's comparison.

    uv run tools/demo/launch.py <hibi-native> <hibi.app> [runs]

Starts each app from its executable with one note and a throwaway profile, and photographs its
window until the note's text is on screen. The apps take turns, and one uncounted launch each
warms the disk and the profile. Windows open in front of you, so leave the Mac alone while it
runs, and close anything heavy first. The terminal needs Screen Recording permission.
"""

import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import cv2
import numpy as np
import Quartz
from clips import PAPER
from PIL import Image, ImageDraw, ImageFont
from record import HERE, ROOT, blurred, mesh, rounded

NAMES = ("native", "electron")


def photograph(window):
    """The window's pixels, as RGB at one pixel a point."""
    image = Quartz.CGWindowListCreateImage(
        Quartz.CGRectNull, Quartz.kCGWindowListOptionIncludingWindow, window,
        Quartz.kCGWindowImageBoundsIgnoreFraming | Quartz.kCGWindowImageNominalResolution)  # fmt: skip
    if image is None:
        return None
    w, h, stride = (f(image) for f in (
        Quartz.CGImageGetWidth, Quartz.CGImageGetHeight, Quartz.CGImageGetBytesPerRow))  # fmt: skip
    data = Quartz.CGDataProviderCopyData(Quartz.CGImageGetDataProvider(image))
    return np.frombuffer(data, np.uint8).reshape(h, stride)[:, : w * 4].reshape(h, w, 4)[..., 2::-1]


def window_of(pid):
    for w in Quartz.CGWindowListCopyWindowInfo(Quartz.kCGWindowListOptionOnScreenOnly, 0):
        if w["kCGWindowOwnerPID"] == pid and w["kCGWindowBounds"]["Height"] > 300:
            return w["kCGWindowNumber"]


def page(photo):
    """The part both apps give to the note, clear of bars and the sidebar."""
    h, w = photo.shape[:2]
    return photo[int(h * 0.12) : int(h * 0.75), int(w * 0.27) : int(w * 0.97), 1].astype(int)


def launch(command, env, want=None):
    """Seconds to the window and to the text of `want`, with the first and last photographs."""
    start = time.perf_counter()
    app = subprocess.Popen(command, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    window = opened = first = last = shown = None
    try:
        while time.perf_counter() - start < (8 if want is not None else 5):
            if window is None:
                window, opened = window_of(app.pid), time.perf_counter() - start
                continue
            photo = photograph(window)
            now = time.perf_counter() - start
            if photo is None:
                continue
            first, last = photo if first is None else first, photo
            if want is not None and photo.shape == want.shape:
                goal = page(want)
                ink = abs(goal - np.median(goal)) > 40
                if (abs(page(photo) - goal)[ink] < 40).mean() > 0.95:
                    shown = now
                    break
    finally:
        app.terminate()
        try:
            app.wait(4)
        except subprocess.TimeoutExpired:
            app.kill()
            app.wait()
    return opened, shown, first, last


def draw(opened, shown, photos, out):
    """What is on screen at three moments, from the photographs and the median times."""
    w, h, k = 1600, 920, 2
    moments = (shown["native"], opened["electron"], shown["electron"])
    # Round up, so every picture is of something that had happened by then.
    moments = [np.ceil(m * 100) / 100 for m in moments]
    image = mesh(PAPER, w * k, h * k)
    tile, left, gap, top, step = (430, 301), 186, 30, 118, 380
    frames, shade = [], np.zeros(image.shape[:2], np.float32)
    for row, name in enumerate(NAMES):
        for col, t in enumerate(moments):
            x, y = left + col * (tile[0] + gap), top + row * step
            photo = None if t < opened[name] else photos[name][int(t >= shown[name])]
            frames.append((x, y, photo))
            if photo is not None:
                shade[(y + 10) * k : (y + 10 + tile[1]) * k, x * k : (x + tile[0]) * k] = 0.35
    image *= 1 - blurred(shade, 14 * k)[..., None]
    size = (tile[0] * k, tile[1] * k)
    mask = rounded(*size, 9 * k)[..., None]
    for x, y, photo in frames:
        spot = image[y * k : y * k + size[1], x * k : x * k + size[0]]
        if photo is None:
            inner = np.zeros_like(mask)
            inner[k:-k, k:-k] = rounded(size[0] - 2 * k, size[1] - 2 * k, 8 * k)[..., None]
            spot[:] = spot * (1 - 0.22 * (mask - inner))
        else:
            fitted = cv2.resize(photo[..., ::-1], size, interpolation=cv2.INTER_AREA)
            spot[:] = spot * (1 - mask) + fitted * mask
    picture = Image.fromarray(np.clip(image[..., ::-1] + 0.5, 0, 255).astype(np.uint8))
    pen = ImageDraw.Draw(picture)

    def write(x, y, words, size, weight, anchor):
        font = ImageFont.truetype(str(ROOT / "assets/fonts/Geist-Variable.ttf"), size * k)
        font.set_variation_by_axes([weight])
        pen.text((x * k, y * k), words, (46, 44, 78), font, anchor=anchor)

    for col, t in enumerate(moments):
        write(left + col * (tile[0] + gap) + tile[0] / 2, 66, f"{t:.2f} s", 34, 600, "mm")
    for row, name in enumerate(NAMES):
        write(left - 34, top + row * step + tile[1] / 2, name, 28, 550, "rm")
    picture.resize((w, h), Image.LANCZOS).save(out, quality=90, method=6)


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    native, electron = (Path(a).expanduser().resolve() for a in sys.argv[1:3])
    runs = int(sys.argv[3]) if len(sys.argv) > 3 else 12
    with tempfile.TemporaryDirectory(prefix="hibi-launch-", ignore_cleanup_errors=True) as work:
        work = Path(work)
        note = shutil.copy(HERE / "notes/Species/Common blue.md", work)
        (work / "native").mkdir()
        env = {k: v for k, v in os.environ.items() if not k.startswith("HIBI_")}
        apps = {
            "native": ([native], {**env, "HIBI_NATIVE_DATA_DIR": str(work / "native"), "HIBI_NOTE": note}),
            "electron": ([electron / "Contents/MacOS/hibi", f"--user-data-dir={work}/electron", note], env),
        }
        want = {name: launch(*apps[name])[3] for name in NAMES}
        times = {name: [] for name in NAMES}
        photos = {}
        for i in range(runs):
            for name in NAMES[:: 1 if i % 2 else -1]:
                opened, shown, first, last = launch(*apps[name], want[name])
                if shown is None:
                    sys.exit(f"{name}'s note never matched its first run; was the Mac in use?")
                times[name].append((opened, shown))
                photos.setdefault(name, (first, last))
                time.sleep(0.4)
    middle = {name: [statistics.median(v) for v in zip(*times[name])] for name in NAMES}
    for name in NAMES:
        text = sorted(t for _, t in times[name])
        print(f"{name}: window {middle[name][0]:.3f} s, text {middle[name][1]:.3f} s "
              f"({text[0]:.3f} to {text[-1]:.3f}, {runs} runs)")  # fmt: skip
    opened, shown = ({n: middle[n][i] for n in NAMES} for i in (0, 1))
    out = Path(os.environ.get("DEMO_OUT", ROOT / "docs/media"))
    draw(opened, shown, photos, out / "launch-still.webp")


if __name__ == "__main__":
    main()
