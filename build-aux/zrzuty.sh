#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# The screenshots of a release, for the metainfo and the website: the real app
# in the private session of sesja.sh, with three made up devices
# (tests/peer.py) on its network. Nothing of the user is used.
#
# In OUT, for each of send, devices, sent, several, progress, request, received
# and history:
#   NAME.png                the window with its shadow, English and light, for
#                           the metainfo;
#   NAME[-dark][-pl].webp   the window alone, with transparent corners, for the
#                           website, which draws the shadow itself.
# And og.png and og-pl.png, the icon, the name and the devices, for links to the
# website.
#
# Needs gnome-shell 48 or newer (gdctl), ImageMagick, openssl and the build
# tools. Usage: build-aux/zrzuty.sh OUT
set -eu
repo=$(cd "$(dirname "$0")/.." && pwd)

case $1 in
# The network: this computer and three devices, each with its own address.
network)
    ip link del lan0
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
        echo "$holder" > "/tmp/device$n"
    done
    exit
    ;;
session) ;;
*)
    out=$(mkdir -p "$1" && cd "$1" && pwd)
    build=${BUILD:-${XDG_CACHE_HOME:-$HOME/.cache}/beam/build-zrzuty}
    [ -d "$build/meson-info" ] || meson setup "$build" "$repo" -Dprofile=default > /dev/null
    meson compile -C "$build" > /dev/null
    exec "$repo/build-aux/sesja.sh" --size 2400x2000 --write "$out" \
        env BEAM_OUT="$out" BEAM_BIN="$build/src/beam" BEAM_LOCALEDIR="$build/po" \
        bash "$repo/build-aux/zrzuty.sh" session
    ;;
esac

device() { # NUMBER ARGUMENT...: one of the devices becomes visible
    local number=$1
    shift
    echo "nsenter -t $(cat "/tmp/device$number") -n python3 -I '$repo/tests/peer.py' $(printf '%q ' "$@" --certificate "/tmp/certificate$number") > /dev/null 2>&1 &" > /tmp/root
}

echo "bash '$repo/build-aux/zrzuty.sh' network" > /tmp/root
until [ -s /tmp/device3 ]; do sleep 0.1; done
shell() { gdbus call --session -d org.gnome.Shell -o /org/gnome/Shell -m org.gnome.Shell.Eval "$1" 2> /dev/null; }
gdctl set --logical-monitor --primary --scale 2 --monitor Meta-0 > /dev/null
shell 'Main.overview.hide(); Main.messageTray.bannerBlocked = true; true' > /dev/null
mkdir -p .config/beam .local/share/beam

# Two of the devices are favorites, so each has the same certificate every time.
for number in 1 2 3; do
    python3 -I -c 'import pathlib, runpy, sys
folder = pathlib.Path(sys.argv[2])
folder.mkdir()
print(runpy.run_path(sys.argv[1])["certificate"](folder)[1])' "$repo/tests/peer.py" "/tmp/certificate$number" > "/tmp/fingerprint$number"
done

received() { # TIME SENDER FILE: an entry of the history, from yesterday
    printf '{ "time": %s, "sender": "%s", "files": 1, "folder_name": null, "folder": "/tmp", "file": "/tmp/%s" }' \
        "$(date -d "yesterday $1" +%s)" "$2" "$3"
}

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

click() { # X Y: a click in the window, in its own pixels; then the pointer leaves it
    shell "(() => {
        const {Clutter, GLib} = imports.gi;
        const seat = global.stage.context.get_backend().get_default_seat();
        const pointer = seat.create_virtual_device(Clutter.InputDeviceType.POINTER_DEVICE);
        const frame = global.display.focus_window.get_frame_rect();
        const later = (ms, f) => GLib.timeout_add(0, ms, () => { f(); return false; });
        const now = () => GLib.get_monotonic_time();
        // A new device takes a moment before its events count.
        later(100, () => pointer.notify_absolute_motion(now(), frame.x + $1, frame.y + $2));
        later(200, () => pointer.notify_button(now(), Clutter.BUTTON_PRIMARY, Clutter.ButtonState.PRESSED));
        later(260, () => pointer.notify_button(now(), Clutter.BUTTON_PRIMARY, Clutter.ButtonState.RELEASED));
        later(500, () => pointer.notify_absolute_motion(now(), frame.x + frame.width + 100, frame.y));
        return true;
    })()" > /dev/null
}

for ui in en pl; do
    if [ $ui = en ]; then
        export LANG=en_US.UTF-8; folder=Mountains downloads=Downloads pc="Windows PC" contract=Contract.pdf
    else
        export LANG=pl_PL.UTF-8; folder=Góry downloads=Pobrane pc="Komputer z Windows" contract=Umowa.pdf
    fi
    echo "XDG_DOWNLOAD_DIR=\"\$HOME/$downloads\"" > .config/user-dirs.dirs
    printf '{ "name": "Laptop", "favorites": [{ "fingerprint": "%s", "name": "iPhone" }, { "fingerprint": "%s", "name": "MacBook" }] }' \
        "$(cat /tmp/fingerprint1)" "$(cat /tmp/fingerprint3)" > .config/beam/settings.json
    mkdir -p "$folder"
    for i in $(seq 24); do head -c 1000 /dev/zero > "$folder/IMG_$((1200 + i)).HEIC"; done
    for style in light dark; do
        suffix=; export ADW_DEBUG_COLOR_SCHEME=prefer-light
        [ $style = light ] || { suffix=-dark; export ADW_DEBUG_COLOR_SCHEME=prefer-dark; }
        [ $ui = en ] || suffix=$suffix-pl
        rm -rf "${HOME:?}/$downloads"
        echo "[$(received 18:42 iPhone IMG_1198.HEIC),
            $(received 9:15 "$pc" "$contract")]" > .local/share/beam/history.json

        start; shot send; stop

        start BEAM_DEBUG_OFFER="$PWD/$folder"
        sleep 0.5
        device 1 iPhone mobile iPhone 53317 --accept; sleep 0.8
        device 2 "$pc" desktop Windows 53317; sleep 0.8
        device 3 MacBook desktop macOS 53317; sleep 1
        shot devices
        # The iPhone, the first row of the list, takes the files.
        click 230 401; sleep 1
        shot sent; stop; pkill -f tests/peer.py || true

        start BEAM_DEBUG_OFFER="$PWD/$folder"
        sleep 0.5
        device 1 iPhone mobile iPhone 53317 --accept --slow 5; sleep 0.8
        device 2 "$pc" desktop Windows 53317 --accept --wait 30; sleep 0.8
        device 3 MacBook desktop macOS 53317 --accept --slow 9; sleep 1
        # "Choose Several", the three rows, and "Send to 3 Devices".
        click 130 525; sleep 0.8
        for y in 375 430 485; do click 200 $y; sleep 0.8; done
        # Until the scroll bar, which appears with the new buttons, fades away.
        sleep 1.5
        shot several
        click 330 525; sleep 2
        shot progress; stop; pkill -f tests/peer.py || true

        start; sleep 0.5
        device 1 iPhone mobile iPhone 53317 --send "$folder" 24 58300000 192.168.1.10; sleep 1.5
        shot request
        gdbus call --session -d me.bojanowski.Beam -o /me/bojanowski/Beam -m org.gtk.Actions.Activate \
            answer '[<(uint32 1, true)>]' '{}' > /dev/null
        sleep 2; shot received
        # "Done" leads to the history, with this folder at its top.
        click 230 484; sleep 1
        shot history; stop; pkill -f tests/peer.py || true
    done
done

shadow() { # OPACITYxSIGMA+X+Y: arguments of magick, a shadow under the last picture
    printf '%s\n' '(' +clone -background black -shadow "$1" ')' +swap -background none -layers merge
}

for ui in "" -pl; do
    line="LocalSend-compatible\nfile sharing for GNOME"
    [ -z "$ui" ] || line="Przesyłanie plików\nw GNOME, zgodne\nz LocalSend"
    # The night sky of the website, with the glow of the lighthouse.
    magick -define gradient:extent=ellipse -size 1200x630 xc:'#14233a' \
        \( -size 900x640 radial-gradient:'rgba(26,95,180,0.4)-rgba(26,95,180,0)' \) -geometry -270-130 -composite \
        \( -size 500x360 radial-gradient:'rgba(246,211,45,0.24)-rgba(246,211,45,0)' \) -geometry -70+10 -composite \
        \( -background none "$repo/website/icon.svg" -resize 132x132 $(shadow 28x6+0+4) \) -geometry +60+142 -composite \
        \( -background none -fill white -density 72 \
            pango:"<span font='Adwaita Sans Ultra-Bold 72'>Beam</span>\n<span font='Adwaita Sans Semi-Bold 34'>$line</span>" \) \
        -geometry +72+296 -composite \
        \( "$BEAM_OUT/devices-dark$ui.webp" -resize x540 $(shadow 55x15+0+14) \) -gravity East -geometry +40+14 -composite \
        -depth 8 -strip "$BEAM_OUT/og$ui.png"
done
