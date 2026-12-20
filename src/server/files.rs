//! Safe file names for received files.

use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

/// Keeps some space for " (1)" below the usual limit of 255 bytes.
const MAX_NAME_LEN: usize = 240;

/// Creates a new file in `folder`. Never overwrites: adds " (1)", " (2)"… if the name is taken.
pub fn create(folder: &Path, name: &str) -> io::Result<(PathBuf, File)> {
    fs::create_dir_all(folder)?;

    let name = clean(name);
    let (stem, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 && name.len() - dot <= 20 => name.split_at(dot),
        _ => (name.as_str(), ""),
    };
    let stem = &stem[..stem.floor_char_boundary(MAX_NAME_LEN - extension.len())];

    let mut path = folder.join(format!("{stem}{extension}"));
    for number in 1.. {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                path = folder.join(format!("{stem} ({number}){extension}"));
            }
            result => return result.map(|file| (path, file)),
        }
    }
    unreachable!()
}

/// The sender chooses the name, so only its last part is used.
fn clean(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    match name.trim() {
        "" | "." | ".." => "plik".to_owned(),
        name => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cannot_leave_the_folder() {
        assert_eq!(clean("photo.jpg"), "photo.jpg");
        assert_eq!(clean("../../.ssh/authorized_keys"), "authorized_keys");
        assert_eq!(clean("/etc/passwd"), "passwd");
        assert_eq!(clean("C:\\Windows\\a.txt"), "a.txt");
        assert_eq!(clean("a\0b\n.txt"), "ab.txt");
        for name in ["", ".", "..", "a/..", "a/", " \n"] {
            assert_eq!(clean(name), "plik");
        }
    }

    #[test]
    fn files_are_never_overwritten() {
        let folder = std::env::temp_dir().join(format!("beam-test-{}", uuid::Uuid::new_v4()));
        let create = |name: &str| {
            let (path, _) = create(&folder, name).unwrap();
            path.file_name().unwrap().to_str().unwrap().to_owned()
        };

        let names = [
            create("a.tar.gz"),
            create("a.tar.gz"),
            create("a.tar.gz"),
            create(".hidden"),
            create(".hidden"),
        ];
        let long = [create(&"ż".repeat(300)), create(&"ż".repeat(300))];
        // A link must not be followed, even a broken one.
        std::os::unix::fs::symlink("/nonexistent/target", folder.join("link")).unwrap();
        let link = create("link");
        fs::remove_dir_all(&folder).unwrap();

        assert_eq!(
            names,
            [
                "a.tar.gz",
                "a.tar (1).gz",
                "a.tar (2).gz",
                ".hidden",
                ".hidden (1)"
            ]
        );
        assert_eq!(long, ["ż".repeat(120), format!("{} (1)", "ż".repeat(120))]);
        assert_eq!(link, "link (1)");
    }
}
