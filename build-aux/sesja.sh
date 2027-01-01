#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# The private session in which every script here runs Beam. Nothing in it can
# reach the session of the user or use up what their other programs need:
#
# - /tmp, /run/user and /dev/shm are its own, with a limit of size, and so are
#   the home, the buses, the network, the processes and GNOME Shell, which has
#   no screen and no X;
# - the real home can only be read;
# - it has its own, low limit of inotify;
# - only the services named below can start on its bus, so nothing indexes
#   files or synchronizes them, and Nautilus has no extensions;
# - USB devices and the real system bus are not there.
#
# All of it disappears with the command, and after ten minutes at the latest.
#
# Usage: sesja.sh [--size WIDTHxHEIGHT[@HZ]] [--no-shell] [--home FOLDER] [--write FOLDER]...
#                 COMMAND [ARGUMENT...]
#
# The command starts in the new home, /tmp/home, which is empty or a copy of
# the folder from --home. Only what it leaves in a folder from --write stays. The computer is 10.9.0.1 in a network of its own; a line
# written to /tmp/root runs with the rights to change this network. GNOME Shell
# writes to /tmp/shell.log, the bus and its services to /tmp/bus.log.
set -eu

# The portals, their dialogs (Nautilus shows the one for files) and what GNOME Shell needs.
services="ca.desrt.dconf org.freedesktop.impl.portal.PermissionStore
    org.freedesktop.impl.portal.desktop.gnome org.freedesktop.impl.portal.desktop.gtk
    org.freedesktop.portal.Desktop org.freedesktop.portal.Documents org.freedesktop.portal.Flatpak
    org.gnome.Nautilus org.gnome.ScreenSaver org.gnome.Shell.Notifications"

bus() { # ADDRESS [FOLDER WITH SERVICES]
    cat << CONFIG
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
    "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>$1</listen>
  <auth>EXTERNAL</auth>
  ${2:+<servicedir>$2</servicedir>}
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
CONFIG
}

case ${1:-} in
# With all rights inside the new namespaces, as its first process.
--namespace)
    size=$2 home=$3 count=$4
    shift 4
    real_home=$(getent passwd "$(id -u)" | cut -d: -f6)
    hide() { [ ! -d "$2" ] || mount -t tmpfs -o "$1" tmpfs "$2"; }

    mount --rbind "$real_home" "$real_home"
    mount -o remount,bind,ro "$real_home"
    hide size=1G,nr_inodes=100k,mode=1777 /mnt
    for folder in "${@:1:count}"; do
        target=$folder
        case $folder in /tmp/*) target=/mnt/${folder#/tmp/}; mkdir -p "$target" ;; esac
        mount --bind "$folder" "$target"
        mount -o remount,bind,rw "$target"
    done
    shift "$count"
    mount --move /mnt /tmp
    hide size=64M,mode=755 /run/user
    hide size=256M,mode=1777 /dev/shm
    hide size=1M /run/dbus
    hide size=1M /dev/bus/usb
    for extensions in /usr/lib*/nautilus/extensions-4; do hide size=1M "$extensions"; done
    # Counted also in the limit of the user, so it must leave most of it to others.
    echo 48 > /proc/sys/user/max_inotify_instances
    echo 8192 > /proc/sys/user/max_inotify_watches

    # As on a computer with systemd. Beam in Flatpak knows by it what comes from outside its sandbox.
    mount --make-rshared /

    ip link set lo up
    ip link add lan0 type dummy
    ip addr add 10.9.0.1/24 dev lan0
    ip link set lan0 up
    ip route add default via 10.9.0.254
    mkfifo /tmp/root
    # A command that fails must not stop the next ones.
    (exec 3<> /tmp/root; while read -r line <&3; do eval "$line" || echo "failed: $line" >&2; done) &

    mkdir -m 700 "$XDG_RUNTIME_DIR"
    mkdir -p /tmp/services "$HOME/.config/glib-2.0/settings"
    [ "$home" = none ] || cp -rT "$home" "$HOME"
    for service in $services; do
        [ ! -e "/usr/share/dbus-1/services/$service.service" ] ||
            ln -s "/usr/share/dbus-1/services/$service.service" /tmp/services/
    done
    cat > "$HOME/.config/glib-2.0/settings/keyfile" << SETTINGS
[org/gnome/shell]
welcome-dialog-last-shown-version='999'
[org/gnome/desktop/interface]
enable-hot-corners=false
toolkit-accessibility=true
SETTINGS
    # GNOME Shell does not start without a system bus.
    bus "${DBUS_SYSTEM_BUS_ADDRESS}" > /tmp/system-bus.conf
    bus "unix:path=$XDG_RUNTIME_DIR/bus" /tmp/services > /tmp/session-bus.conf
    drop="setpriv --inh-caps=-all --ambient-caps=-all"
    $drop dbus-daemon --config-file=/tmp/system-bus.conf --fork
    status=0
    $drop dbus-run-session --config-file=/tmp/session-bus.conf -- \
        bash "$0" --session "$size" "$@" 3>&2 2> /tmp/bus.log || status=$?
    exit $status
    ;;
--session)
    size=$2
    shift 2
    # The bus and its services write to /tmp/bus.log, but the command does not.
    exec 2>&3 3>&-
    cd "$HOME"
    if [ "$size" != none ]; then
        gnome-shell --headless --no-x11 --unsafe-mode --wayland-display beam \
            --virtual-monitor "$size" > /tmp/shell.log 2>&1 &
        ready() {
            gdbus call --session -d org.gnome.Shell -o /org/gnome/Shell -m org.gnome.Shell.Eval \
                'Main.layoutManager._startingUp === false' 2> /dev/null | grep -q "'true'"
        }
        for ((i = 0; i < 150; i++)); do ! ready || break; sleep 0.2; done
        ready || { echo "GNOME Shell has not started:"; tail -20 /tmp/shell.log; exit 1; }
        export WAYLAND_DISPLAY=beam
        dbus-update-activation-environment WAYLAND_DISPLAY
        # Started before the shell was ready, they would have no dialogs.
        pkill -f libexec/xdg-desktop-portal || true
    fi
    "$@"
    exit
    ;;
esac

size=1000x700 home=none write=()
while :; do
    case ${1:-} in
    --size) size=$2; shift 2 ;;
    --no-shell) size=none; shift ;;
    --home) home=$(realpath "$2"); shift 2 ;;
    --write) mkdir -p "$2"; write+=("$(realpath "$2")"); shift 2 ;;
    *) break ;;
    esac
done
[ $# -gt 0 ] || { sed -n '2,/^set -eu/p' "$0" | sed '$d; s/^# \?//'; exit 2; }
# Nothing of the real environment, as it names the sockets of the real session.
exec env -i PATH="$PATH" USER="$(id -un)" LOGNAME="$(id -un)" LANG="${LANG:-C.UTF-8}" TERM="${TERM:-dumb}" \
    HOME=/tmp/home XDG_RUNTIME_DIR="/run/user/$(id -u)" DBUS_SYSTEM_BUS_ADDRESS=unix:path=/tmp/system-bus \
    GSETTINGS_BACKEND=keyfile XDG_CURRENT_DESKTOP=GNOME XDG_SESSION_TYPE=wayland \
    timeout --foreground 600 \
    unshare --user --map-current-user --keep-caps --mount --net --ipc --pid --fork --mount-proc --kill-child \
    bash "$(realpath "$0")" --namespace "$size" "$home" "${#write[@]}" "${write[@]}" "$@"
