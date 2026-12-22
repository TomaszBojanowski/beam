# Beam

<p align="center">
  <a href="https://beam.bojanowski.me">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="website/screenshots/0.3.0/devices-dark.webp">
      <img src="website/screenshots/0.3.0/devices.webp" width="400" alt="The list of devices found on the network: an iPhone, a Windows PC and a MacBook. It leads to the website.">
    </picture>
  </a>
</p>

## What it does

Beam sends files, folders and text between devices on the same network,
without the Internet and without an account. It is compatible with the
LocalSend protocol (version 2), so the other device can be a phone, a tablet
or a computer with the LocalSend app, or another computer with Beam.

Choose files or drag them into the window, then choose a device. In Files,
“Open With” sends them with Beam too. Beam shows what another device wants to
send and receives it only after you accept it, unless you turn on accepting
without asking. Folders arrive as folders, existing files are never
overwritten, and a file that did not arrive whole is removed.

Devices can be marked as favorites with a star. If you turn it on in
Preferences, Beam accepts files without asking, from favorites or from
everyone; it knows a favorite by its certificate, not by its name. The last 100
transfers received are in a history, which can be cleared.

Favorites are at the top of the list of devices. A device that is not found can
be added by its IP address.

Beam can also play a short sound when files are offered and another one when
something has arrived. This is off until you turn it on in Preferences. Beam
stays silent when the alert sound of GNOME is set to “None”, and follows the
volume of “System Sounds”, but Flatpak apps cannot see the Do Not Disturb mode.

Every connection is encrypted. Beam connects only to devices with encryption
turned on, which is the default in LocalSend, and checks their certificates
every time, so no other device on the network can pose as your phone:
one that tries is not shown, and nothing is sent to it.

If you turn it on in Preferences, Beam keeps receiving in the background after
its window is closed, and can start when you log in. Started in the background,
Beam 0.3.0 uses about 41 MiB of memory (PSS) and wakes the processor 0 times in
5 minutes; the LocalSend app 1.19.1 uses about 175 MiB and wakes it 13 times. With
the window open, Beam uses about 49 MiB and LocalSend about 184 MiB. Both
installed as Flatpaks, each app alone in a fresh GNOME session on Fedora 45;
`build-aux/porownanie-pamieci.sh` measures it again.

Website: <https://beam.bojanowski.me>

Beam is an independent app compatible with the LocalSend protocol. It is not
affiliated with or endorsed by the LocalSend project.

## Install

Beam is available as a Flatpak from the bojanowski.me repository, which is
signed and shared with the author's other apps:

    flatpak install --user https://flatpak.bojanowski.me/me.bojanowski.Beam.flatpakref

Or add the repository once and install from it:

    flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
    flatpak remote-add --user --if-not-exists bojanowski https://flatpak.bojanowski.me/bojanowski.flatpakrepo
    flatpak install --user bojanowski me.bojanowski.Beam

Updates come with `flatpak update`; the GNOME runtime comes from Flathub.
Each release on GitHub also has a file `me.bojanowski.Beam.flatpak`, which
installs with `flatpak install --user me.bojanowski.Beam.flatpak` and does not
update itself.

## Building

Beam needs GTK 4.18 and libadwaita 1.8 or newer, Rust 1.92 and Meson.

    meson setup build -Dprofile=development
    ninja -C build
    meson devenv -C build ./src/beam

That is a debug build of Beam Devel. For use, set up the build with
`--buildtype=release`. Notifications and running in the background need the
app installed, as GNOME asks for its desktop file; the easiest way is the
Flatpak. The sounds need `paplay`, which is in the GNOME runtime;
`build-aux/sounds.py` makes them.

## Flatpak

The manifests are in `build-aux/flatpak/`, for `org.gnome.Platform//51` with
the Rust extension of `org.freedesktop.Sdk//26.08`; with
`me.bojanowski.Beam.Devel.yml` another application next to it:

    cd build-aux/flatpak
    flatpak-builder --user --force-clean --state-dir=STATE --repo=REPO BUILD \
        me.bojanowski.Beam.Devel.yml

The crates come from `cargo-sources.yml`, without the network during the
build; `cargo-sources.py` makes it again when `Cargo.lock` changes, and
`build-aux/third-party-licenses.py` the list of their licenses.

The sandbox has the network, the Downloads folder, the sound (`pulseaudio`) and
the name of the computer (`org.freedesktop.hostname1`). Other folders are chosen
through the portal, and so are notifications, the background and the start at
login.

Beam uses the access to sound only to play its two sounds, and never records.
Flatpak has no permission for playing alone: `pulseaudio` also allows the use of
the microphone.

## Checking

`meson test -C build` runs the tests of the code and the checks of the
translations, the metainfo, the manifests and the website.
`build-aux/pomiar-lekkosci.py` measures how light a running Beam is,
`build-aux/pomiar-plynnosci.py` how smoothly its pages change, and
`build-aux/zrzuty.sh` makes the screenshots. The last two run Beam in a private
session, `build-aux/sesja.sh`, which cannot touch yours.

## Coming next

Planned for version 0.5:

- Sending to several devices at once
- A layout for narrow screens, such as phones with Linux

## Not yet tested

Beam has been tested with LocalSend on an iPhone and with LocalSend's own code.
Android, Windows and macOS have not been tested yet.

## Good to know

- Beam and the LocalSend app use the same port, 53317, so only one of them
  can run on a computer at a time.
- Beam receives from one device at a time, just like the LocalSend app.
- Received text goes to the clipboard at once only when Beam's window has
  the focus, as Wayland does not let other apps change the clipboard. Otherwise
  the notification has the button “Copy”.
- Empty folders are not sent, because the protocol only carries files.
- After you cancel sending to a phone, the LocalSend app there may keep an
  unfinished file ([localsend#2493](https://github.com/localsend/localsend/pull/2493)).
  You can delete it in the Files app.
- Beam needs a network with IPv4 addresses. It does not work on
  IPv6-only networks.

## License

The program is licensed under the GNU General Public License, version 3 or
later (GPL-3.0-or-later). The application icons in `data/icons/` are licensed
under the Creative Commons Attribution-ShareAlike 4.0 International license
(CC-BY-SA-4.0). The crates Beam is built with are listed with their licenses in
`THIRD-PARTY-LICENSES.md`; the Flatpak also has the full texts of their
licenses.

Beam is made by Tomasz Bojanowski with the help of an AI assistant.
