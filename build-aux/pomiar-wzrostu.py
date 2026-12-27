#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Checks that the memory of Beam does not grow each time its window opens and closes.

Usage: build-aux/sesja.sh python3 -I build-aux/pomiar-wzrostu.py BEAM

Give the path of a release build. Beam runs in the background, as after logging in, and its window
opens 40 times. The first openings load what stays for good, so the growth of RSS is counted from
the 10th one. Fails when it is above 0.1 MiB for each opening.
"""

import json
import os
import pathlib
import subprocess
import sys
import time

OPENINGS, COUNTED_FROM = 40, 10
LIMIT = 0.1
CLOSE = "global.get_window_actors().forEach(w => w.meta_window.delete(global.get_current_time()))"


def shell(code):
    command = "gdbus call --session -d org.gnome.Shell -o /org/gnome/Shell -m org.gnome.Shell.Eval"
    return subprocess.check_output([*command.split(), code], text=True)


def wait_for_windows(count):
    for _ in range(200):
        if f"'{count}'" in shell("global.get_window_actors().length"):
            return
        time.sleep(0.05)
    sys.exit(f"The number of windows is still not {count}.")


def rss(pid):
    for line in pathlib.Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
        if line.startswith("Rss:"):
            return int(line.split()[1]) / 1024


def main():
    beam = sys.argv[1]
    settings = pathlib.Path.home() / ".config/beam/settings.json"
    settings.parent.mkdir(parents=True)
    settings.write_text(json.dumps({"background": True}))
    os.environ["GSK_RENDERER"] = "cairo"  # As in the Flatpak.
    process = subprocess.Popen([beam, "--gapplication-service"], stderr=subprocess.DEVNULL)
    time.sleep(5)
    sizes = {}
    for opening in range(1, OPENINGS + 1):
        subprocess.run([beam], check=True, stderr=subprocess.DEVNULL)
        wait_for_windows(1)
        time.sleep(0.6)
        shell(CLOSE)
        wait_for_windows(0)
        time.sleep(0.3)
        if opening % COUNTED_FROM == 0:
            time.sleep(3)
            sizes[opening] = rss(process.pid)
            print(f"After {opening} openings: RSS {sizes[opening]:.1f} MiB", flush=True)
    process.terminate()
    growth = (sizes[OPENINGS] - sizes[COUNTED_FROM]) / (OPENINGS - COUNTED_FROM)
    print(f"Growth: {growth:.3f} MiB for each opening, the limit is {LIMIT}")
    sys.exit(growth > LIMIT)


if __name__ == "__main__":
    main()
