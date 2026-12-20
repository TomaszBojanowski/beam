#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# The screenshots of a release, for the metainfo and the website: the real app
# in a private GNOME Shell without a screen, with three made up devices
# (tests/peer.py) on a private network. Nothing of the user is used: the home,
# the settings, the buses and the network are made for the run.
#
# In OUT, for each of send, devices, request and received:
#   NAME.png                the window with its shadow, English and light, for
#                           the metainfo;
#   NAME[-dark][-pl].webp   the window alone, with transparent corners, for the
#                           website, which draws the shadow itself.
# And card.png and card-pl.png, two windows on one picture, for links to the
# website.
#
# Needs gnome-shell 48 or newer (gdctl), ImageMagick, openssl and the build
# tools. Usage: build-aux/zrzuty.sh OUT
set -eu
repo=$(cd "$(dirname "$0")/.." && pwd)

if [ -z "${BEAM_SHOTS:-}" ]; then
    export BEAM_OUT=$(mkdir -p "$1" && cd "$1" && pwd)
    build=${BUILD:-${XDG_CACHE_HOME:-$HOME/.cache}/beam/build-zrzuty}
    [ -d "$build/meson-info" ] || meson setup "$build" "$repo" -Dprofile=default > /dev/null
    meson compile -C "$build" > /dev/null
    export BEAM_BIN=$build/src/beam BEAM_LOCALEDIR=$build/po BEAM_SHOTS=$(mktemp -d)
    trap 'rm -rf "$BEAM_SHOTS"' EXIT
    cd "$BEAM_SHOTS"
    mkdir -p home run config data cache; chmod 700 run
    # Set before the bus starts, as the services started by it inherit it.
    env -u WAYLAND_DISPLAY -u DISPLAY -u DBUS_SESSION_BUS_ADDRESS -u XDG_SESSION_ID \
        HOME="$PWD/home" XDG_RUNTIME_DIR="$PWD/run" XDG_CONFIG_HOME="$PWD/config" \
        XDG_DATA_HOME="$PWD/data" XDG_CACHE_HOME="$PWD/cache" GSETTINGS_BACKEND=keyfile \
        XDG_CURRENT_DESKTOP=GNOME \
        unshare --user --map-current-user --keep-caps --net --kill-child --pid --fork --mount-proc \
        bash "$repo/build-aux/zrzuty.sh" network
    exit
fi

# The network: this computer and three devices, each with its own address.
if [ "$1" = network ]; then
    # Nothing here may reach the sockets of the real session or what is connected to the computer.
    mount -t tmpfs tmpfs /tmp/.X11-unix
    mount -t tmpfs tmpfs /dev/bus/usb
    ip link set lo up
    ip link add lan type bridge mcast_snooping 0
    ip addr add 192.168.1.10/24 dev lan
    ip link set lan up
    ip route add default via 192.168.1.1
    n=0
    for address in 21 34 47; do
        n=$((n + 1))
        unshare --net sleep infinity &
        holder=$!
        until [ "$(readlink /proc/$holder/ns/net)" != "$(readlink /proc/self/ns/net)" ]; do sleep 0.05; done
        ip link add "port$n" type veth peer name eth0 netns "$holder"
        ip link set "port$n" master lan up
        nsenter -t "$holder" -n sh -c "ip addr add 192.168.1.$address/24 dev eth0; ip link set eth0 up; ip route add default via 192.168.1.1"
        echo "$holder" > "$BEAM_SHOTS/device$n"
    done
    # Commands for a device go through a pipe, as this part alone may enter its network.
    mkfifo "$BEAM_SHOTS/devices"
    (exec 3<> "$BEAM_SHOTS/devices"
     while IFS='|' read -r number rest <&3; do
         pkill -f "tests/peer.py .* --send" || true
         eval "nsenter -t $(cat "$BEAM_SHOTS/device$number") -n python3 -I '$repo/tests/peer.py' $rest" > /dev/null 2>&1 &
     done) &
    # GNOME Shell does not start without a system bus.
    export DBUS_SYSTEM_BUS_ADDRESS=$(setpriv --inh-caps=-all --ambient-caps=-all \
        dbus-daemon --session --fork --print-address)
    setpriv --inh-caps=-all --ambient-caps=-all \
        dbus-run-session -- bash "$repo/build-aux/zrzuty.sh" session 2> "$BEAM_SHOTS/log" ||
        { tail -20 "$BEAM_SHOTS/log"; exit 1; }
    exit
fi

mkdir -p config/glib-2.0/settings config/beam
printf "[org/gnome/shell]\nwelcome-dialog-last-shown-version='999'\n" > config/glib-2.0/settings/keyfile
gnome-shell --headless --no-x11 --virtual-monitor 2400x2000 --unsafe-mode --wayland-display beam-shots > shell.log 2>&1 &
shell() { gdbus call --session -d org.gnome.Shell -o /org/gnome/Shell -m org.gnome.Shell.Eval "$1" 2> /dev/null; }
until shell 'Main.layoutManager._startingUp === false' | grep -q "'true'"; do sleep 0.2; done
gdctl set --logical-monitor --primary --scale 2 --monitor Meta-0 > /dev/null
shell 'Main.overview.hide(); Main.messageTray.bannerBlocked = true; true' > /dev/null
export WAYLAND_DISPLAY=beam-shots

rounded() { # SHOT OUT: transparent corners of 15 px at scale 2, drawn four times as large
    # The window is where the picture is opaque; around it is its shadow.
    magick "$1" -crop "$(magick "$1" -alpha extract -threshold 99.9% -format %@ info:)" +repage crop.png
    read -r w h < <(magick identify -format '%w %h\n' crop.png)
    magick -size "$((w * 4))x$((h * 4))" xc:black +antialias -fill white \
        -draw "roundrectangle 0,0 $((w * 4 - 1)),$((h * 4 - 1)) 120,120" \
        -filter Box -resize "${w}x$h!" mask.png
    magick crop.png mask.png -alpha off -compose CopyOpacity -composite \
        -quality 90 -define webp:method=6 "$2"
}

shot() { # NAME
    sleep 1.2
    gdbus call --session -d org.gnome.Shell.Screenshot -o /org/gnome/Shell/Screenshot \
        -m org.gnome.Shell.Screenshot.ScreenshotWindow true false false "$PWD/$1.png" > /dev/null
    rounded "$1.png" "$BEAM_OUT/$1$suffix.webp"
    [ -n "$suffix" ] || cp "$1.png" "$BEAM_OUT/$1.png"
    echo "$1$suffix"
}

start() { # [VARIABLE=VALUE...]
    env "$@" "$BEAM_BIN" >> beam.log 2>&1 &
    app=$!
    until shell 'global.get_window_actors().some(a => a.meta_window.has_focus())' | grep -q "'true'"; do sleep 0.1; done
}

stop() { kill "$app"; wait "$app" || true; }

for ui in en pl; do
    if [ $ui = en ]; then
        export LANG=en_US.UTF-8; folder=Mountains downloads=Downloads pc="Windows PC"
    else
        export LANG=pl_PL.UTF-8; folder=Góry downloads=Pobrane pc="Komputer z Windows"
    fi
    echo "XDG_DOWNLOAD_DIR=\"\$HOME/$downloads\"" > config/user-dirs.dirs
    echo '{ "name": "Laptop" }' > config/beam/settings.json
    mkdir -p "home/$folder"
    for i in $(seq 24); do head -c 1000 /dev/zero > "home/$folder/IMG_$((1200 + i)).HEIC"; done
    for style in light dark; do
        suffix=; export ADW_DEBUG_COLOR_SCHEME=prefer-light
        [ $style = light ] || { suffix=-dark; export ADW_DEBUG_COLOR_SCHEME=prefer-dark; }
        [ $ui = en ] || suffix=$suffix-pl
        rm -rf "home/$downloads"

        start; shot send; stop

        start BEAM_DEBUG_OFFER="$PWD/home/$folder"
        sleep 0.5
        echo "1|iPhone mobile iPhone 53317" > devices; sleep 0.8
        echo "2|'$pc' desktop Windows 53317" > devices; sleep 0.8
        echo "3|MacBook desktop macOS 53317" > devices; sleep 1
        shot devices; stop; pkill -f tests/peer.py || true

        start; sleep 0.5
        echo "1|iPhone mobile iPhone 53317 --send '$folder' 24 58300000 192.168.1.10" > devices; sleep 1.5
        shot request
        gdbus call --session -d me.bojanowski.Beam -o /me/bojanowski/Beam -m org.gtk.Actions.Activate \
            answer '[<(uint32 1, true)>]' '{}' > /dev/null
        sleep 2; shot received; stop; pkill -f tests/peer.py || true
    done
done

for ui in "" -pl; do
    magick -size 1264x664 gradient:'#dcebfc-#b9d5f6' \
        \( "$BEAM_OUT/devices$ui.webp" -resize x600 \) -geometry +144+32 -composite \
        \( "$BEAM_OUT/request$ui.webp" -resize x600 \) -geometry +660+32 -composite "$BEAM_OUT/card$ui.png"
done
