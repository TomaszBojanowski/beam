// SPDX-License-Identifier: GPL-3.0-or-later

//! Short sounds when another device wants to send files and when something has arrived. GNOME plays
//! no sounds of the notifications that come through the portal, so Beam plays its own.

use std::{cell::Cell, ffi::OsStr, path::PathBuf, time::Duration};

use gtk::{gio, glib};

use crate::config;

/// A process of its own: the libraries of sound would stay in the memory of Beam.
const PROGRAM: &str = "paplay";
/// Makes it a sound of the system, which has a volume of its own in the settings of GNOME.
const ROLE: &str = "--property=media.role=event";
/// They last less than half a second. A sound server that does not answer must not keep the process.
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug)]
pub enum Sound {
    /// Another device wants to send files.
    Request,
    /// Files or a text have arrived.
    Received,
}

impl Sound {
    fn path(self) -> PathBuf {
        let name = match self {
            Self::Request => "request.ogg",
            Self::Received => "received.ogg",
        };
        PathBuf::from(config::soundsdir()).join(name)
    }
}

/// Does nothing if the sounds of the system are off, or if the previous sound has not ended: a
/// device could send many texts at once.
pub fn play(sound: Sound) {
    thread_local!(static PLAYING: Cell<bool> = const { Cell::new(false) });

    let allowed = gtk::Settings::default().is_some_and(|s| s.is_gtk_enable_event_sounds());
    if !allowed || PLAYING.replace(true) {
        return;
    }
    glib::spawn_future_local(async move {
        if let Err(e) = run(sound).await {
            log::warn!("Could not play a sound: {e}");
        }
        PLAYING.set(false);
    });
}

async fn run(sound: Sound) -> Result<(), glib::Error> {
    let path = sound.path();
    let arguments: [&OsStr; 3] = [PROGRAM.as_ref(), ROLE.as_ref(), path.as_ref()];
    let flags = gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE;
    let process = gio::Subprocess::newv(&arguments, flags)?;
    match glib::future_with_timeout(TIMEOUT, process.wait_check_future()).await {
        Ok(result) => result,
        Err(_) => {
            process.force_exit();
            Err(glib::Error::new(gio::IOErrorEnum::TimedOut, "timed out"))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// In seconds, from the number of samples in the header of the last page of an Ogg file.
    fn length(ogg: &[u8]) -> f64 {
        let last = ogg.windows(4).rposition(|bytes| bytes == b"OggS").unwrap();
        let samples = u64::from_le_bytes(ogg[last + 6..][..8].try_into().unwrap());
        samples as f64 / 48000.0
    }

    #[test]
    fn each_sound_is_short_and_has_its_own_file() {
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/sounds");
        let [request, received] = [Sound::Request, Sound::Received]
            .map(|sound| fs::read(folder.join(sound.path().file_name().unwrap())).unwrap());
        assert!(request.starts_with(b"OggS") && received.starts_with(b"OggS"));
        assert_ne!(request, received);
        for sound in [request, received] {
            assert!((0.2..0.5).contains(&length(&sound)));
        }
    }
}
