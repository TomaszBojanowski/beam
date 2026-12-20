// SPDX-License-Identifier: GPL-3.0-or-later

//! Files to send, also from folders.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use gtk::gio;

use crate::client::{Content, File};

/// Lists all files in `paths`. Files from folders have names like "folder/file", as in the official
/// app. Takes a while for big folders, so it must not be called by the thread of the window.
pub fn find(paths: &[PathBuf]) -> io::Result<Vec<File>> {
    let mut found = Vec::new();
    for path in paths {
        add(path, name(path), &mut Vec::new(), &mut found)
            .inspect_err(|e| log::warn!("Could not read {path:?}: {e}"))?;
    }
    Ok(found)
}

pub fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// `parents` are the real paths of folders that we are in.
fn add(
    path: &Path,
    name: String,
    parents: &mut Vec<PathBuf>,
    found: &mut Vec<File>,
) -> io::Result<()> {
    // Follows links, as the official app does.
    let metadata = match fs::metadata(path) {
        // A broken link is not a reason to refuse the whole folder.
        Err(e) if e.kind() == io::ErrorKind::NotFound && !parents.is_empty() => return Ok(()),
        metadata => metadata?,
    };
    if metadata.is_file() {
        found.push(File {
            name,
            // On Linux, content types are MIME types.
            mime: gio::content_type_guess(Some(path), None::<&[u8]>).0.into(),
            content: Content::Path(path.to_owned()),
        });
    } else if metadata.is_dir() {
        let real = path.canonicalize()?;
        // A link to a folder that we are in would never end.
        if parents.contains(&real) {
            return Ok(());
        }
        parents.push(real);
        let mut entries = fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let name = format!("{name}/{}", entry.file_name().to_string_lossy());
            add(&entry.path(), name, parents, found)?;
        }
        parents.pop();
    }
    // There is nothing to send from pipes, sockets and devices.
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn files_in_folders_have_relative_names() {
        let root = std::env::temp_dir().join(format!("beam-test-{}", uuid::Uuid::new_v4()));
        let folder = root.join("Wakacje 2026");
        fs::create_dir_all(folder.join("dzień 1/rano")).unwrap();
        fs::create_dir(folder.join("pusty")).unwrap();
        for file in ["b.txt", "a.txt", "dzień 1/c.txt", "dzień 1/rano/d.txt"] {
            fs::write(folder.join(file), file).unwrap();
        }
        fs::write(root.join("luzem.txt"), "").unwrap();
        symlink("../luzem.txt", folder.join("link.txt")).unwrap();
        symlink("missing", folder.join("broken")).unwrap();
        symlink("..", folder.join("dzień 1/loop")).unwrap();

        let found = find(&[folder.clone(), root.join("luzem.txt")]);
        let missing = find(&[root.join("missing")]);
        fs::remove_dir_all(&root).unwrap();

        let names: Vec<_> = found.unwrap().into_iter().map(|file| file.name).collect();
        assert_eq!(
            names,
            [
                "Wakacje 2026/a.txt",
                "Wakacje 2026/b.txt",
                "Wakacje 2026/dzień 1/c.txt",
                "Wakacje 2026/dzień 1/rano/d.txt",
                "Wakacje 2026/link.txt",
                "luzem.txt",
            ]
        );
        assert!(missing.is_err());
    }
}
