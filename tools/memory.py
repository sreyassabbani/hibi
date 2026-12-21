"""macOS live window probe. Pass the release hibi-native executable as argv[1]."""
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

for mode in ("blank", "zen"):
    with tempfile.TemporaryDirectory() as folder:
        note = Path(folder) / "bench.md"
        note.write_text("# Field notes\n\nA short paragraph.\n")
        env = {k: v for k, v in os.environ.items() if not k.startswith("HIBI_")}
        env.update(HIBI_NATIVE_DATA_DIR=folder, HIBI_NOTE=str(note))
        env["HIBI_BENCH_" + mode.upper()] = "1"
        with subprocess.Popen([sys.argv[1]], env=env) as app:
            try:
                time.sleep(2)
                for _ in range(3):
                    data = subprocess.check_output(["vmmap", str(app.pid)], text=True)
                    surfaces = [line.split("...")[-1] for line in data.splitlines()
                                if "CAMetalLayer Display Drawable" in line]
                    if not surfaces:
                        raise RuntimeError("No visible Metal drawable")
                    print(mode, re.findall(r"Physical footprint.*", data), surfaces, flush=True)
                    time.sleep(1)
            finally:
                if app.poll() is None:
                    app.kill()
