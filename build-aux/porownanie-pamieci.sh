#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# The memory of Beam and of the LocalSend app, as the website compares them:
# both installed from Flatpak, each app alone in a fresh private GNOME session
# (sesja.sh), measured by pomiar-lekkosci.py for SECONDS (300 by default):
# started in the background without a window, with its window open, and back in
# the background after closing the window. Each run has a session of its own,
# the apps one after another, never at the same time.
#
# The apps come from the Flatpak installation of the user, which the session
# can only read; with --beam-from, Beam comes from another installation, for
# example a test one with a version that is not published yet. Another Flatpak
# app, running at the same time outside of the session, could share the files
# of the runtime and lower the PSS, so no other one may run.
#
# Usage: build-aux/porownanie-pamieci.sh [--beam-from INSTALLATION] [RUNS] [SECONDS]
set -eu
repo=$(cd "$(dirname "$0")/.." && pwd)

if [ "${1:-}" = app ]; then
    # In the session: starts one app in one state and measures it.
    app=$2 state=$3
    export XDG_SESSION_TYPE=wayland
    dbus-update-activation-environment WAYLAND_DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE 2> /dev/null || true
    case $app in
    beam)
        export FLATPAK_USER_DIR=$BEAM_FROM
        id=me.bojanowski.Beam name=beam background=--gapplication-service
        # As after logging in, with running in the background turned on.
        mkdir -p "$HOME/.var/app/$id/config/beam"
        echo '{ "background": true }' > "$HOME/.var/app/$id/config/beam/settings.json"
        ;;
    localsend)
        export FLATPAK_USER_DIR=$REAL_HOME/.local/share/flatpak
        id=org.localsend.localsend_app name=localsend background=--hidden
        # Its own setting for the same: minimize to the tray.
        mkdir -p "$HOME/.var/app/$id/data/$id"
        echo '{ "flutter.ls_minimize_to_tray": true }' > "$HOME/.var/app/$id/data/$id/shared_preferences.json"
        ;;
    esac
    [ "$state" = background ] || background=
    flatpak run "$id" $background > /tmp/app.log 2>&1 &
    sleep 10
    if [ "$state" = closed ]; then
        windows() { gdbus call --session -d org.gnome.Shell -o /org/gnome/Shell -m org.gnome.Shell.Eval "global.get_window_actors()$1"; }
        windows '.forEach(w => w.meta_window.delete(global.get_current_time()))' > /dev/null
        sleep 10
        windows .length | grep -q "'0'" || { echo "The window did not close" >&2; exit 1; }
    fi
    # The session has processes of its own, so there is only this one.
    pid=$(pgrep -x "$name" | head -1)
    version=$(LC_ALL=C flatpak info "$id" | sed -n 's/^ *Version: //p')
    echo "$id $version, $state, $(sed -n 's/^PRETTY_NAME="\(.*\)"/\1/p' /etc/os-release)"
    python3 -I "$repo/build-aux/pomiar-lekkosci.py" "$MEASURE_SECONDS" "$pid" | grep -v '^  '
    exit
fi

beam_from=$HOME/.local/share/flatpak
if [ "${1:-}" = --beam-from ]; then
    beam_from=$(cd "$2" && pwd)
    shift 2
fi
runs=${1:-2} seconds=${2:-300}
for run in $(seq "$runs"); do
    for state in background window closed; do
        for app in beam localsend; do
            running=$(flatpak ps --columns=application)
            if [ -n "$running" ]; then
                echo "Other Flatpak apps are running, close them first:" $running >&2
                exit 1
            fi
            echo "== $app, $state, run $run of $runs, $(date '+%F %H:%M')"
            "$repo/build-aux/sesja.sh" env REAL_HOME="$HOME" BEAM_FROM="$beam_from" \
                MEASURE_SECONDS="$seconds" bash "$repo/build-aux/porownanie-pamieci.sh" app "$app" "$state"
        done
    done
done
