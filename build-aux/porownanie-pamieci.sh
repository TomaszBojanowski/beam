#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# The memory of Beam and of the LocalSend app, as the website compares them:
# both installed from Flatpak, each app alone in a fresh private GNOME session
# (sesja.sh), started in the background without a window, and measured by
# pomiar-lekkosci.py for SECONDS (300 by default). Each run has a session of
# its own, the apps one after another, never at the same time.
#
# The apps come from the Flatpak installation of the user, which the session
# can only read. Another Flatpak app, running at the same time outside of the
# session, could share the files of the runtime and lower the PSS, so no other
# one may run.
#
# Usage: build-aux/porownanie-pamieci.sh [RUNS] [SECONDS]
set -eu
repo=$(cd "$(dirname "$0")/.." && pwd)

if [ "${1:-}" = app ]; then
    # In the session: starts one app in the background and measures it.
    export FLATPAK_USER_DIR=$REAL_HOME/.local/share/flatpak XDG_SESSION_TYPE=wayland
    dbus-update-activation-environment WAYLAND_DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE 2> /dev/null || true
    case $2 in
    beam)
        id=me.bojanowski.Beam name=beam
        # As after logging in, with running in the background turned on.
        mkdir -p "$HOME/.var/app/$id/config/beam"
        echo '{ "background": true }' > "$HOME/.var/app/$id/config/beam/settings.json"
        flatpak run "$id" --gapplication-service > /tmp/app.log 2>&1 &
        ;;
    localsend)
        id=org.localsend.localsend_app name=localsend
        # Its own setting for the same: minimize to the tray.
        mkdir -p "$HOME/.var/app/$id/data/$id"
        echo '{ "flutter.ls_minimize_to_tray": true }' > "$HOME/.var/app/$id/data/$id/shared_preferences.json"
        flatpak run "$id" --hidden > /tmp/app.log 2>&1 &
        ;;
    esac
    sleep 10
    # The session has processes of its own, so there is only this one.
    pid=$(pgrep -x "$name" | head -1)
    version=$(LC_ALL=C flatpak info "$id" | sed -n 's/^ *Version: //p')
    echo "$id $version, $(sed -n 's/^PRETTY_NAME="\(.*\)"/\1/p' /etc/os-release)"
    python3 -I "$repo/build-aux/pomiar-lekkosci.py" "$MEASURE_SECONDS" "$pid" | grep -v '^  '
    exit
fi

runs=${1:-2} seconds=${2:-300}
for run in $(seq "$runs"); do
    for app in beam localsend; do
        running=$(flatpak ps --columns=application)
        if [ -n "$running" ]; then
            echo "Other Flatpak apps are running, close them first:" $running >&2
            exit 1
        fi
        echo "== $app, run $run of $runs, $(date '+%F %H:%M')"
        "$repo/build-aux/sesja.sh" env REAL_HOME="$HOME" MEASURE_SECONDS="$seconds" \
            bash "$repo/build-aux/porownanie-pamieci.sh" app "$app"
    done
done
