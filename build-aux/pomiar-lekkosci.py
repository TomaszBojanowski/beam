#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Measures how light a running Beam is: CPU time, wakeups, memory and threads.

Usage: build-aux/pomiar-lekkosci.py [SECONDS] [PID]

Start Beam, put it in the state to measure (an open window, or closed and
running in the background) and leave it alone for the whole time, 300 seconds
by default. Works also for Beam in Flatpak. Only reads /proc, without root.

A wakeup is a voluntary context switch: a thread that has waited for something
and runs again. RSS is all memory in use; PSS divides the memory shared with
other programs between them, so it is the fairer number. It is lower when
other programs use the same files, as GNOME Shell does with the caches of
fonts, or another Flatpak app with the same runtime: "Shared" says how much of
the memory is shared. To compare Beam and the LocalSend app as the website
does: build-aux/porownanie-pamieci.sh.
"""

import pathlib
import sys
import time


def find_pid():
    pids = []
    for comm in pathlib.Path("/proc").glob("[0-9]*/comm"):
        try:
            if comm.read_text().strip() == "beam":
                pids.append(int(comm.parent.name))
        except OSError:
            pass  # It has just ended.
    if len(pids) != 1:
        sys.exit(f"Expected one running Beam, found: {pids or 'none'}. Give its PID.")
    return pids[0]


def threads(process):
    """By thread ID: name, CPU time in nanoseconds and the number of wakeups."""
    found = {}
    for task in (process / "task").iterdir():
        try:
            status = dict(line.split(":", 1) for line in (task / "status").read_text().splitlines())
            cpu = int((task / "schedstat").read_text().split()[0])
        except OSError:
            continue  # It has just ended.
        found[task.name] = (status["Name"].strip(), cpu, int(status["voluntary_ctxt_switches"]))
    return found


def memory(process):
    """RSS, PSS, the part shared with other processes and the highest RSS since the start, in MiB."""
    lines = (process / "smaps_rollup").read_text().splitlines()[1:]
    lines += [line for line in (process / "status").read_text().splitlines() if "VmHWM" in line]
    sizes = {name: int(size.split()[0]) / 1024 for name, size in (line.split(":") for line in lines)}
    shared = sizes["Shared_Clean"] + sizes["Shared_Dirty"]
    return sizes["Rss"], sizes["Pss"], shared, sizes["VmHWM"]


def main():
    seconds = float(sys.argv[1]) if len(sys.argv) > 1 else 300
    pid = int(sys.argv[2]) if len(sys.argv) > 2 else find_pid()
    process = pathlib.Path("/proc", str(pid))

    before, start = threads(process), time.monotonic()
    time.sleep(seconds)
    after, took = threads(process), time.monotonic() - start

    rows = []
    for tid, (name, cpu, wakeups) in after.items():
        _, old_cpu, old_wakeups = before.get(tid, (name, 0, 0))
        rows.append((wakeups - old_wakeups, (cpu - old_cpu) / 1e6, name))
    wakeups, cpu = sum(row[0] for row in rows), sum(row[1] for row in rows)
    rss, pss, shared, peak = memory(process)
    print(f"Time:    {took:.0f} s (PID {pid})")
    print(f"CPU:     {cpu:.1f} ms, {cpu / took / 10:.4f}% of one core")
    print(f"Wakeups: {wakeups}, {wakeups * 60 / took:.1f} per minute")
    print(f"Memory:  RSS {rss:.1f} MiB, PSS {pss:.1f} MiB, highest RSS {peak:.1f} MiB")
    print(f"Shared:  {shared:.1f} MiB with other processes")
    print(f"Threads: {len(rows)}")
    for count, used, name in sorted(rows, reverse=True):
        print(f"  {name:<16} {count:>6} wakeups {used:>9.2f} ms")


if __name__ == "__main__":
    main()
