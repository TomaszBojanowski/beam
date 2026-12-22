#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Makes the two sounds of Beam in data/sounds/, like a kalimba in a small
# room, from sine waves and a little noise alone, so they are its own. Needs
# ffmpeg with libvorbis.
#
# Usage: build-aux/sounds.py

import array
import math
import pathlib
import random
import subprocess

RATE = 48000
# How loud the loudest 60 ms are. Full scale is 1.
LEVEL = 0.092
ATTACK = 0.003
# The partials of a metal tongue: how high, how loud, and how fast each one fades.
PARTIALS = [(1, 1, 1), (2, 0.10, 1.6), (5.4, 0.07, 9), (6.3, 0.03, 12)]
# Each note is two, so many cents apart from the middle, which makes it warmer.
DETUNE = 4
# The thumb on the tongue.
KNOCK = 1.5
# Echoes: after how long, and how loud.
ROOM = [(0.011, 0.25), (0.019, 0.19), (0.031, 0.14), (0.047, 0.1)]
# The part of the sound in which it fades to nothing.
TAIL = 0.45

A4, E5, A5 = 440.0, 659.26, 880.0
# The length, and the notes: when each one starts, its pitch, how loud it is and how long it rings.
SOUNDS = {
    # Up, like a question.
    "request": (0.42, [(0.0, E5, 0.8, 0.07), (0.10, A5, 0.9, 0.10)]),
    # Lower and almost together, like something put down.
    "received": (0.46, [(0.0, A4, 1.0, 0.12), (0.03, E5, 0.6, 0.10)]),
}


def add_note(sound, start, pitch, volume, decay):
    first = int(start * RATE)
    for cents in (-DETUNE, DETUNE):
        for ratio, part, speed in PARTIALS:
            step = 2 * math.pi * pitch * ratio * 2 ** (cents / 1200) / RATE
            for i in range(first, len(sound)):
                time = (i - first) / RATE
                rise = math.sin(math.pi / 2 * min(time / ATTACK, 1)) ** 2
                fall = math.exp(-time * speed / decay)
                sound[i] += volume * part * rise * fall * math.sin(step * (i - first + 1)) / 2
    # The same noise every time, without its high part.
    noise = random.Random(7)
    once = twice = 0.0
    for i in range(first, first + int(0.03 * RATE)):
        time = (i - first) / RATE
        once += 0.12 * (noise.uniform(-1, 1) - once)
        twice += 0.12 * (once - twice)
        rise = math.sin(math.pi / 2 * min(time / 0.002, 1))
        sound[i] += volume * KNOCK * twice * rise * math.exp(-time / 0.006)


def add_room(sound):
    dry = sound[:]
    for delay, volume in ROOM:
        first = int(delay * RATE)
        dull = 0.0
        for i in range(first, len(sound)):
            dull += 0.25 * (dry[i - first] - dull)
            sound[i] += volume * dull


def level(sound):
    """How loud the loudest part is. Low notes count less, as they do for the ear."""
    heard, last, high = [], 0.0, 0.0
    for value in sound:
        high = 0.93 * (high + value - last)
        last = value
        heard.append(high + 0.35 * value)
    width = int(0.06 * RATE)
    parts = (heard[i : i + width] for i in range(0, len(heard) - width, width // 4))
    return max(math.sqrt(sum(v * v for v in part) / width) for part in parts)


def make(length, notes):
    sound = [0.0] * int(length * RATE)
    for note in notes:
        add_note(sound, *note)
    add_room(sound)
    for i in range(len(sound)):
        left = (length - i / RATE) / (TAIL * length)
        sound[i] *= math.sin(math.pi / 2 * min(left, 1)) ** 2
    scale = LEVEL / level(sound) * 32767
    return array.array("h", (round(value * scale) for value in sound)).tobytes()


def main():
    folder = pathlib.Path(__file__).resolve().parent.parent / "data" / "sounds"
    for name, (length, notes) in SOUNDS.items():
        subprocess.run(
            ["ffmpeg", "-v", "error", "-y", "-f", "s16le", "-ar", str(RATE), "-ac", "1", "-i", "-",
             "-c:a", "libvorbis", "-q:a", "4", "-map_metadata", "-1",
             "-fflags", "+bitexact", "-flags:a", "+bitexact", str(folder / f"{name}.ogg")],
            input=make(length, notes), check=True,
        )


if __name__ == "__main__":
    main()
