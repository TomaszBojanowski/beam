# Beam

<p align="center">
  <a href="https://beam.bojanowski.me">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="website/screenshots/0.5.0/devices-dark.webp">
      <img src="website/screenshots/0.5.0/devices.webp" width="400" alt="The list of devices found on the network: an iPhone, a MacBook and a Windows PC. It leads to the website.">
    </picture>
  </a>
</p>

## What it does

Beam sends files, folders and text between devices on the same network, with no
Internet connection and no account. It is compatible with the LocalSend protocol
(version 2), so the other device can be a phone, tablet or computer running the
LocalSend app, or another computer running Beam.

To send something, choose files or drag them into the window, then pick a
device. You can also select files in Files and choose “Open With”. Folders
arrive as folders, with everything in its place.

To send to several devices at once, press “Choose Several” and mark them. Beam
sends to all of them at the same time, so nobody has to wait for someone else to
accept. Each device has its own progress bar and cancel button. If sending to one
of them fails, the others still get their files, and “Try Again” sends only to
the ones that missed out.

When another device wants to send you something, Beam shows you what it is and
waits for you to accept it. It never overwrites existing files, and it removes
any file that didn’t arrive complete. Beam keeps a history of the last 100 file
transfers you received, which you can clear.

Devices you use often can be marked with a star. These favorites come first in
the list of devices, and in Preferences you can let Beam accept files without
asking, either from favorites or from everyone. Beam recognizes a favorite by
its certificate, not by its name. If a device doesn’t show up in the list, you
can enter its IP address.

Every connection is encrypted. Beam only connects to devices that have
encryption turned on, which is the default in LocalSend, and it checks their
certificates every time, so no other device on the network can pose as your
phone. If one tries, it isn’t shown, and nothing is sent to it.

Beam can keep receiving in the background after you close its window, and it can
start when you log in. It can also play a short sound when someone offers you
files, and a different one when something arrives. All of this is off until you
turn it on in Preferences. The sounds follow the “System Sounds” volume in GNOME
and stay silent if the alert sound is set to “None”, but they do play in Do Not
Disturb mode, which Flatpak apps can’t detect.

Beam is light. Started in the background, version 0.6.8 uses about 41 MiB of
memory (PSS) and doesn’t wake the processor once in 5 minutes; the LocalSend app
1.19.1 uses about 176 MiB and wakes it 14 times. With the window open, it’s about
50 MiB for Beam and 185 MiB for LocalSend, and after closing the window, 49 MiB
and 185 MiB. Both were installed as Flatpaks and measured on 2 January 2027, one at
a time, in a fresh GNOME session on Fedora 45, without sharing memory with other
Flatpak apps. You can repeat the measurement with
`build-aux/porownanie-pamieci.sh`.

Website: <https://beam.bojanowski.me>

Beam is an independent app compatible with the LocalSend protocol. It is not
affiliated with or endorsed by the LocalSend project.

## Install

### From the bojanowski.me repository (recommended)

Beam is available as a Flatpak from the bojanowski.me repository, which is
signed and shared with the author’s other apps:

    flatpak install --user https://flatpak.bojanowski.me/me.bojanowski.Beam.flatpakref

Or add the repository once and install from it:

    flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
    flatpak remote-add --user --if-not-exists bojanowski https://flatpak.bojanowski.me/bojanowski.flatpakrepo
    flatpak install --user bojanowski me.bojanowski.Beam

Updates come with `flatpak update` or in GNOME Software; the GNOME runtime
comes from Flathub. If Beam is running in the background during an update, it
switches to the new version by itself once its window is closed and nothing is
being transferred. If you’ve received a text, it waits until you click “Done”.

### From the release file

Each release on GitHub also includes the file `me.bojanowski.Beam.flatpak`. You
can install it with `flatpak install --user me.bojanowski.Beam.flatpak`, but it
won’t get updates.

## Building

You need GTK 4.18, libadwaita 1.8 and Rust 1.92, or newer, and Meson.

    meson setup build -Dprofile=development
    ninja -C build
    meson devenv -C build ./src/beam

This gives you a debug build called Beam Devel. For everyday use, add
`--buildtype=release` when you set up the build. Notifications and running in
the background only work when the app is installed, because GNOME looks for its
desktop file; the easiest way to get that is the Flatpak. To play sounds, Beam
needs `paplay`, which is part of the GNOME runtime. The sounds themselves are
generated by `build-aux/sounds.py`.

## Flatpak

The manifests are in `build-aux/flatpak/`. They use `org.gnome.Platform//51` and
the Rust extension of `org.freedesktop.Sdk//26.08`. To build Beam Devel, which
installs next to the regular app:

    cd build-aux/flatpak
    flatpak-builder --user --force-clean --state-dir=STATE --repo=REPO BUILD \
        me.bojanowski.Beam.Devel.yml

The build itself doesn’t use the network: the crates are listed in
`cargo-sources.yml`. When `Cargo.lock` changes, run `cargo-sources.py` to update
that list, and `build-aux/third-party-licenses.py` to update the list of
licenses.

The sandbox gives Beam access to the network, the Downloads folder, sound
(`pulseaudio`) and the computer’s name (`org.freedesktop.hostname1`). Everything
else goes through portals: other folders, notifications, running in the
background and starting at login.

Beam uses its access to sound only to play its two sounds, and it never records.
Flatpak has no permission for playback alone, so `pulseaudio` also covers the
microphone.

## Testing

`meson test -C build` runs the unit tests and checks the translations, the
metainfo, the manifests and the website. There are also a few scripts in
`build-aux/`:

- `pomiar-lekkosci.py` measures the memory and processor use of a running Beam.
- `pomiar-wzrostu.py` checks that memory barely grows with each request and each
  time the window opens.
- `pomiar-plynnosci.py` measures how smooth the page transitions are.
- `zrzuty.sh` takes the screenshots.

The last three run Beam in a private session (`sesja.sh`) that can’t touch yours.

## Not yet tested

Beam has been tested with LocalSend on an iPhone and an iPad, with the
official LocalSend 1.19.1 app on Linux and in an Android 17 emulator, and with
LocalSend’s own code. It hasn’t been tested on a real Android phone, or with
Windows or macOS yet.

## Good to know

- Beam and the LocalSend app use the same port, 53317, so you can only run one of
  them at a time on the same computer.
- Beam receives from one device at a time, just like the LocalSend app.
- Received text is copied to the clipboard right away only if Beam’s window is
  active, because Wayland doesn’t let apps in the background change the
  clipboard. Otherwise, use the “Copy” button in the notification.
- Empty folders aren’t sent, because the protocol only carries files.
- If you cancel while sending, the LocalSend app on the other device may keep an
  incomplete file ([localsend#2493](https://github.com/localsend/localsend/pull/2493)).
  You can safely delete it.
- Beam needs IPv4. It doesn’t work on IPv6-only networks.

## License

Beam is licensed under the GNU General Public License, version 3 or
later (GPL-3.0-or-later). The application icons in `data/icons/` are licensed
under the Creative Commons Attribution-ShareAlike 4.0 International license
(CC-BY-SA-4.0). The crates used in Beam and their licenses are listed in
`THIRD-PARTY-LICENSES.md`; the Flatpak also includes the full license texts.

Beam is made by Tomasz Bojanowski with the help of an AI assistant.
