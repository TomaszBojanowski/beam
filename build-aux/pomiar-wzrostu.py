#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Checks that the memory of Beam does not grow with each request and each opening of its window.

Usage: build-aux/sesja.sh python3 -I "$PWD"/build-aux/pomiar-wzrostu.py BEAM

Give the full path of a release build. Beam runs in the background, as after logging in. A device
asks it 1000 times to receive a file and gives up at once, and then the window opens 40 times. The
first requests and openings load what stays for good, so the growth of RSS is counted from the 200th
and the 10th one. Fails when it is above 0.005 MiB for each request or 0.1 MiB for each opening.
"""

import http.client
import json
import os
import pathlib
import runpy
import ssl
import subprocess
import sys
import tempfile
import time

OPENINGS, COUNTED_FROM = 40, 10
LIMIT = 0.1
REQUESTS, REQUESTS_COUNTED_FROM = 1000, 200
REQUEST_LIMIT = 0.005
PEER = pathlib.Path(__file__).resolve().parent.parent / "tests/peer.py"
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


def growth(sizes, limit, what):
    (first, before), (last, after) = min(sizes.items()), max(sizes.items())
    each = (after - before) / (last - first)
    print(f"Growth: {each:.3f} MiB for each {what}, the limit is {limit}", flush=True)
    return each <= limit


def ask_and_give_up(context, body):
    api = http.client.HTTPSConnection("10.9.0.1", 53317, context=context, timeout=10)
    api.request("POST", "/api/localsend/v2/prepare-upload", body, {"Content-Type": "application/json"})
    time.sleep(0.01)  # Beam shows the request in this time.
    api.close()


def requests(pid):
    files, fingerprint = runpy.run_path(str(PEER))["certificate"](pathlib.Path(tempfile.mkdtemp()))
    context = ssl._create_unverified_context()
    context.load_cert_chain(*files)
    info = {"alias": "Phone", "version": "2.1", "deviceModel": "iPhone", "deviceType": "mobile",
            "fingerprint": fingerprint, "port": 53999, "protocol": "https", "download": False}
    offer = {"1": {"id": "1", "fileName": "a.mov", "size": 5, "fileType": "video/quicktime"}}
    body = json.dumps({"info": info, "files": offer})
    sizes = {}
    for request in range(1, REQUESTS + 1):
        ask_and_give_up(context, body)
        if request in (REQUESTS_COUNTED_FROM, REQUESTS):
            time.sleep(7)  # Beam frees the window 5 s after the last request.
            sizes[request] = rss(pid)
            print(f"After {request} requests: RSS {sizes[request]:.1f} MiB", flush=True)
    return sizes


def main():
    beam = sys.argv[1]
    settings = pathlib.Path.home() / ".config/beam/settings.json"
    settings.parent.mkdir(parents=True)
    settings.write_text(json.dumps({"background": True}))
    os.environ["GSK_RENDERER"] = "cairo"  # As in the Flatpak.
    process = subprocess.Popen([beam, "--gapplication-service"], stderr=subprocess.DEVNULL)
    time.sleep(5)
    good = growth(requests(process.pid), REQUEST_LIMIT, "request")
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
    good = growth(sizes, LIMIT, "opening") and good
    sys.exit(not good)


if __name__ == "__main__":
    main()
