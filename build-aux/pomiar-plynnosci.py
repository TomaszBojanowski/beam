#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Measures how smoothly the pages of Beam change, without anyone clicking.

Usage: build-aux/pomiar-plynnosci.py [--beam PROGRAM] [--renderer NAME] [--hz N] [--keep DIR]

Beam runs with BEAM_FRAME_STATS=1 in the private session of sesja.sh. The other device is
build-aux/peer, on the library of the LocalSend app.
The script goes through sending (files, a big folder, a film, and a device that accepts at once)
and receiving, with Beam going to "Receive" by itself. It presses the buttons of Beam through
AT-SPI, and uses the keyboard in the file dialog of the portal.

For every change of the page it says how many frames took longer than 16.7 ms and the longest one,
from the moment the page was changed until its animation is over. A change that comes before the
previous animation is over is "cut": the eye sees a jump. Needs gnome-shell, at-spi2-core,
PyGObject, cargo and the network for the first build of the peer.
"""

import argparse
import collections
import os
import pathlib
import shutil
import subprocess
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent
CACHE = pathlib.Path(os.environ.get("XDG_CACHE_HOME", pathlib.Path.home() / ".cache")) / "beam"
LIMIT = 16.7
BIG, SMALL = 3000, 3
FIRST = "wysyłanie pliku, pierwsze uruchomienie"

def outside(args):
    peer = ["cargo", "build", "--quiet", "--manifest-path", HERE / "peer/Cargo.toml"]
    subprocess.run(peer, check=True, env={**os.environ, "CARGO_TARGET_DIR": CACHE / "peer"})
    command = [HERE / "sesja.sh", "--size", f"2560x1440@{args.hz}"]
    args.beam = os.path.realpath(args.beam)
    if args.keep:
        args.keep = os.path.realpath(args.keep)
        command += ["--write", args.keep]
    options = [f"--{name}={value}" for name, value in vars(args).items() if value and name != "inside"]
    return subprocess.run([*command, "env", "LANG=en_US.UTF-8", "BEAM_FRAME_STATS=1",
                           sys.executable, "-I", __file__, "--inside", *options]).returncode


class Session:
    """The private GNOME session."""

    def __init__(self, args):
        self.args = args
        subprocess.Popen(["/usr/libexec/at-spi-bus-launcher", "--launch-immediately"])
        # Here the bus cannot start it by itself.
        time.sleep(0.5)
        subprocess.Popen(["/usr/libexec/at-spi2-registryd"])
        subprocess.run(["gdctl", "set", "--logical-monitor", "--primary", "--scale", "1.25",
                        "--monitor", "Meta-0"], stdout=subprocess.DEVNULL)
        self.shell("""Main.overview.hide(); Main.messageTray.bannerBlocked = true;
            const seat = global.stage.context.get_backend().get_default_seat();
            const type = imports.gi.Clutter.InputDeviceType;
            globalThis.keys = seat.create_virtual_device(type.KEYBOARD_DEVICE);
            globalThis.pointer = seat.create_virtual_device(type.POINTER_DEVICE); true""")
        import gi
        gi.require_version("Atspi", "2.0")
        from gi.repository import Atspi
        self.atspi = Atspi
        Atspi.init()

    def shell(self, code):
        command = ["gdbus", "call", "--session", "-d", "org.gnome.Shell", "-o", "/org/gnome/Shell",
                   "-m", "org.gnome.Shell.Eval", code]
        result = subprocess.run(command, capture_output=True, text=True).stdout
        return result.partition("'")[2].rpartition("'")[0]

    def until(self, ready, what, seconds=25):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            result = ready()
            if result:
                return result
            time.sleep(0.1)
        raise TimeoutError(what)

    def keys(self, *values):
        """Presses keys one after another; a tuple is pressed together."""
        code = ""
        for value in values:
            group = value if isinstance(value, tuple) else (value,)
            for key, state in [(k, 1) for k in group] + [(k, 0) for k in reversed(group)]:
                code += f"keys.notify_keyval(imports.gi.GLib.get_monotonic_time(), {key}, {state});"
        self.shell(code + "true")

    def find(self, role, name):
        """A widget that is on the screen, in any app."""
        Atspi = self.atspi
        desktop = Atspi.get_desktop(0)

        def visit(widget):
            if widget is None or not widget.get_state_set().contains(Atspi.StateType.VISIBLE):
                return None
            if (widget.get_role_name() == role and name in (widget.get_name() or "")
                    and widget.get_state_set().contains(Atspi.StateType.SHOWING)):
                return widget
            for i in range(widget.get_child_count()):
                if found := visit(widget.get_child_at_index(i)):
                    return found
            return None

        for i in range(desktop.get_child_count()):
            app = desktop.get_child_at_index(i)
            if app is None or app.get_name() == "gnome-shell":
                continue
            for j in range(app.get_child_count()):
                try:
                    if found := visit(app.get_child_at_index(j)):
                        return found
                except Exception:
                    pass  # It has just disappeared.
        return None

    def press(self, name):
        button = self.until(lambda: self.find("button", name) or self.find("push button", name),
                            f"button {name}")
        button.get_action_iface().do_action(0)

    def press_row(self, name):
        row = self.until(lambda: self.find("list item", name), f"row {name}")
        # Rows have no action in AT-SPI, so this is a click in the middle of it.
        place = row.get_component_iface().get_extents(self.atspi.CoordType.WINDOW)
        x, y = place.x + place.width / 2, place.y + place.height / 2
        # The first movement of a new pointer gets only one of the coordinates.
        self.shell(f"""(() => {{ const r = global.display.focus_window.get_frame_rect(), now = () =>
            imports.gi.GLib.get_monotonic_time(); for (const d of [1, 0])
            pointer.notify_absolute_motion(now(), r.x + {x} + d, r.y + {y}); for (const state of [1, 0])
            pointer.notify_button(now(), 1, state); return true; }})()""")

    def choose(self, button, path, accept):
        """Chooses `path` in the dialog of the portal."""
        self.press(button)
        self.until(lambda: self.find("button", accept) or self.find("push button", accept), "dialog")
        time.sleep(0.7)
        self.keys((0xFFE3, 0x6C))
        time.sleep(0.3)
        self.keys(*(ord(c) for c in str(path)), 0xFF0D)
        time.sleep(0.9)
        self.press(accept)


class Beam:
    """A running Beam and what it has written about its frames."""

    def __init__(self, session):
        self.session = session
        self.stats = pathlib.Path.home() / ".cache/beam-frame-stats.txt"
        self.stats.unlink(missing_ok=True)
        environment = dict(os.environ)
        if session.args.renderer != "default":
            environment["GSK_RENDERER"] = session.args.renderer
        with open("/tmp/beam.log", "a") as log:
            self.process = subprocess.Popen([session.args.beam], env=environment, stderr=log)
        session.until(lambda: self.stats.exists() and self.stats.read_text().count("frame") > 3,
                      "window")
        time.sleep(1)

    def lines(self):
        for line in self.stats.read_text().splitlines():
            kind, when, rest = line.split(" ", 2)
            yield kind, int(when) / 1000, rest

    def wait(self, title, after=0):
        """Until the page has been shown, `after` times before."""
        def shown():
            return sum(k == "shown" and title in t for k, _, t in self.lines()) > after
        self.session.until(shown, f"page {title}", 60)
        time.sleep(0.4)

    def close(self):
        self.process.terminate()
        self.process.wait()


def changes(lines):
    """Each change of the page: its name, the times of its frames and whether it was cut."""
    lines = list(lines)
    frames = [(when, int(rest) / 1000) for kind, when, rest in lines if kind == "frame"]
    pages = [(when, rest) for kind, when, rest in lines if kind == "page"]
    shown = [(when, rest) for kind, when, rest in lines if kind == "shown"]
    found = []
    # What is first in a tab has been there since the window was opened.
    before = "Send"
    for i, (start, title) in enumerate(pages):
        end = next((when for when, t in shown if when >= start and t == title), start + 1000)
        following = pages[i + 1][0] if i + 1 < len(pages) else float("inf")
        cut = following < end
        end = min(end, following)
        inside = [(when, took) for when, took in frames if start <= when + took and when <= end]
        # Until the first frame is ready, the previous page stays on the screen.
        times = [inside[0][0] + inside[0][1] - start] if inside else []
        times += [max(b[0] - a[0], a[1]) for a, b in zip(inside, inside[1:])]
        if title == "Receive Files?" and before in ("Send", "Receive"):
            name = "Wyślij → prośba (samo przejście na kartę „Odbierz”)"
        else:
            name = f"{NAMES.get(before, before)} → {NAMES.get(kind_of(title), title)}"
        found.append((name, times, max((t for _, t in inside), default=0), cut))
        before = kind_of(title)
    return found


def kind_of(title):
    return "Received" if title.startswith("Received") else title


NAMES = {
    "Send": "start", "Choose a Device": "urządzenia", "Waiting for Acceptance…": "czekanie",
    "Sent": "wysłano", "Receive": "spoczynek", "Receive Files?": "prośba",
    "Receiving…": "odbieranie", "Received": "odebrano",
}


def make_files(files):
    for i in range(BIG):
        path = files / f"big/{i // 100}/IMG_{i}.HEIC"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(bytes(30_000))
    (files / "photo.jpg").write_bytes(bytes(2_000_000))
    with open(files / "film.mov", "wb") as film:
        film.truncate(1_500_000_000)


def inside(args):
    files = pathlib.Path.home() / "files"
    make_files(files)
    session = Session(args)
    peer = CACHE_PEER
    scenarios = {
        # The first one starts with empty caches, as after installing Beam.
        FIRST: ("receive", "1000", "Choose Files", files / "photo.jpg", "Open"),
        "wysyłanie pliku": ("receive", "1000", "Choose Files", files / "photo.jpg", "Open"),
        f"wysyłanie folderu, {BIG} plików": ("receive", "1000", "Choose Folder", files / "big", "Select"),
        "wysyłanie filmu 1,5 GB, przyjęty od razu":
            ("receive", "0", "Choose Files", files / "film.mov", "Open"),
        "wysyłanie pliku, przyjęty od razu":
            ("receive", "0", "Choose Files", files / "photo.jpg", "Open"),
    }
    total = collections.OrderedDict()

    def report(scenario, beam):
        print(f"\n== {scenario}")
        for name, times, work, cut in changes(beam.lines()):
            slow = [t for t in times if t > LIMIT]
            print(f"  {name:<52} {len(times):>4} klatek, {len(slow):>3} > 16,7 ms, "
                  f"najdłuższa {max(times, default=0):6.1f} ms, praca {work:5.1f} ms"
                  f"{'  UCIĘTE' if cut else ''}")
            first = " (pierwsze uruchomienie)" if scenario == FIRST else ""
            entry = total.setdefault(name + first, [0, 0, 0.0, 0])
            entry[0] += len(times)
            entry[1] += len(slow)
            entry[2] = max(entry[2], *times, 0.0)
            entry[3] += cut
        sys.stdout.flush()

    for scenario, (command, delay, button, path, accept) in scenarios.items():
        if args.only not in scenario:
            continue
        beam = Beam(session)
        device = subprocess.Popen([peer, command, delay])
        try:
            for turn in range(2):
                session.choose(button, path, accept)
                beam.wait("Choose a Device", turn)
                session.press_row("iPhone")
                beam.wait("Sent", turn)
                session.press("Done")
                time.sleep(1.2)
            report(scenario, beam)
        finally:
            device.kill()
            beam.close()

    for scenario, count, size in (("odbieranie, 3 pliki", SMALL, 3_000_000),
                                  (f"odbieranie folderu, {BIG} plików", BIG, 90_000_000)):
        if args.only not in scenario:
            continue
        beam = Beam(session)
        try:
            for turn in range(2):
                sender = subprocess.Popen([peer, "send", "10.9.0.1", "Holidays", str(count), str(size)])
                beam.wait("Receive Files?", turn)
                session.press("Accept")
                beam.wait("Received", turn)
                session.press("Done")
                time.sleep(1.2)
                sender.wait()
            report(scenario, beam)
        finally:
            beam.close()

    if args.keep:
        for path in ["/tmp/beam.log", "/tmp/shell.log", pathlib.Path.home() / ".cache/beam-frame-stats.txt"]:
            shutil.copy(path, args.keep)

    print(f"\n== razem (moduł: {args.renderer}, {args.hz} Hz)")
    print("| Przejście | Klatek | > 16,7 ms | Najdłuższa | Ucięte |\n| --- | --- | --- | --- | --- |")
    for name, (frames, slow, longest, cut) in total.items():
        print(f"| {name} | {frames} | {slow} | {longest:.1f} ms | {cut} |")


CACHE_PEER = None


def main():
    global CACHE_PEER
    parser = argparse.ArgumentParser()
    parser.add_argument("--beam", default=str(HERE.parent / "build/cargo/debug/beam"))
    parser.add_argument("--renderer", default="default", help="the value of GSK_RENDERER")
    parser.add_argument("--hz", type=int, default=120)
    parser.add_argument("--keep", help="where to copy the raw times and the logs")
    parser.add_argument("--only", default="", help="scenarios with this in the name")
    parser.add_argument("--peer", default=str(CACHE / "peer/debug/peer"))
    parser.add_argument("--inside", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    CACHE_PEER = args.peer
    return inside(args) if args.inside else outside(args)


if __name__ == "__main__":
    sys.exit(main())
