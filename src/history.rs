// SPDX-License-Identifier: GPL-3.0-or-later

//! What has been received, for the list in the window. Read only when the window is made.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use gtk::glib;
use serde::{Deserialize, Serialize};

const FILE: &str = "history.json";
/// The oldest ones go when there are more.
pub const LIMIT: usize = 100;

/// One transfer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Received {
    /// Unix time, in seconds.
    pub time: i64,
    pub sender: String,
    /// The number of files saved.
    pub files: usize,
    /// The name of the folder that contained all of them, if there was one.
    pub folder_name: Option<String>,
    /// Where they are.
    pub folder: PathBuf,
    /// The file, if only one has been saved.
    pub file: Option<PathBuf>,
}

/// The newest first.
pub fn load(dir: &Path) -> Vec<Received> {
    let read = match fs::read(dir.join(FILE)) {
        Ok(json) => serde_json::from_slice(&json).map_err(io::Error::from),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    };
    read.unwrap_or_else(|e| {
        log::error!("Could not read the history: {e}");
        Vec::new()
    })
}

pub fn add(dir: &Path, received: Received) -> io::Result<()> {
    let mut all = load(dir);
    all.insert(0, received);
    all.truncate(LIMIT);
    let json = serde_json::to_vec_pretty(&all)?;
    fs::create_dir_all(dir)?;
    glib::file_set_contents(dir.join(FILE), &json).map_err(io::Error::other)
}

pub fn clear(dir: &Path) -> io::Result<()> {
    match fs::remove_file(dir.join(FILE)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

pub fn dir() -> PathBuf {
    glib::user_data_dir().join("beam")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn received(time: i64) -> Received {
        Received {
            time,
            sender: "iPhone".into(),
            files: 1,
            folder_name: None,
            folder: "/tmp/Pobrane".into(),
            file: Some("/tmp/Pobrane/IMG_1.HEIC".into()),
        }
    }

    #[test]
    fn history_keeps_the_newest() {
        let dir = std::env::temp_dir().join(format!("beam-test-{}", uuid::Uuid::new_v4()));
        assert!(load(&dir).is_empty());
        for time in 0..LIMIT as i64 + 2 {
            add(&dir, received(time)).unwrap();
        }
        let all = load(&dir);
        assert_eq!(all.len(), LIMIT);
        assert_eq!(all[0], received(LIMIT as i64 + 1));
        assert_eq!(all[LIMIT - 1].time, 2);

        clear(&dir).unwrap();
        assert!(load(&dir).is_empty());
        clear(&dir).unwrap();

        fs::write(dir.join(FILE), "[").unwrap();
        assert!(load(&dir).is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }
}
