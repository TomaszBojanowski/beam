// SPDX-License-Identifier: GPL-3.0-or-later

//! Safe places for received files.

use std::{
    collections::HashMap,
    ffi::{CString, OsString},
    fs::{self, File, FileTimes, OpenOptions},
    io,
    os::{
        fd::{AsRawFd, IntoRawFd},
        unix::ffi::OsStrExt,
    },
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use gettextrs::gettext;
use gtk::{gio, glib, prelude::*};

use crate::protocol::FileMetadata;

/// Keeps some space for " (1)" and ".part" below the usual limit of 255 bytes.
const MAX_NAME_LEN: usize = 240;
/// Added to the name of a file until it is complete, so that a file cut short, for example when
/// the power goes off, does not look whole.
const PARTIAL: &str = ".part";

/// Where the files of one transfer go. Nothing is ever overwritten: if a name is taken, the file,
/// or the whole folder, gets " (1)", " (2)"…
pub struct Destination {
    root: PathBuf,
    /// The folder that has been sent, if there is nothing else.
    folder: Option<String>,
    /// Folders created for this transfer, by the name from the sender.
    created: Mutex<HashMap<String, PathBuf>>,
}

impl Destination {
    /// `folder` is from `common_folder`.
    pub fn new(root: PathBuf, folder: Option<String>) -> Self {
        Self {
            root,
            folder,
            created: Mutex::default(),
        }
    }

    /// Creates a new file, under its name with ".part" until it is complete. The name from the
    /// sender may contain folders.
    pub fn create(&self, name: &str) -> io::Result<(Partial, File)> {
        let mut folders = clean(name);
        let name = folders.pop().unwrap_or_else(|| gettext("file"));
        fs::create_dir_all(&self.root)?;

        let mut folders = folders.into_iter();
        let mut parent = match folders.next() {
            Some(top) => self.create_top(top)?,
            None => self.root.clone(),
        };
        parent
            .extend(folders.map(|name| name[..name.floor_char_boundary(MAX_NAME_LEN)].to_owned()));
        // The top folder is new, so there are no links inside that could lead somewhere else.
        let file = fs::create_dir_all(&parent).and_then(|()| create_file(&parent, &name));
        if file.is_err() {
            self.remove_empty(&parent);
        }
        file
    }

    /// Gives a complete file its name, or the next free one if another file has taken it in the
    /// meantime. Returns where it is.
    pub fn finish(&self, file: &Partial) -> io::Result<PathBuf> {
        match rename_new(&file.path, &file.name) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let (stem, extension) = split(&file.wanted);
                let folder = file.name.parent().unwrap_or(&self.root);
                let rename = |path: &Path| rename_new(&file.path, path);
                with_free_name(folder, stem, extension, rename).map(|(path, ())| path)
            }
            result => result.map(|()| file.name.clone()),
        }
    }

    /// Removes an incomplete file, and folders that have nothing else inside.
    pub fn remove(&self, file: &Path) -> io::Result<()> {
        fs::remove_file(file)?;
        if let Some(parent) = file.parent() {
            self.remove_empty(parent);
        }
        Ok(())
    }

    /// The folder chosen by the user.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The folder to show to the user.
    pub fn path(&self) -> PathBuf {
        let created = self.created.lock().unwrap();
        self.folder
            .as_ref()
            .and_then(|folder| created.get(folder))
            .unwrap_or(&self.root)
            .clone()
    }

    fn create_top(&self, name: String) -> io::Result<PathBuf> {
        let mut created = self.created.lock().unwrap();
        if let Some(path) = created.get(&name) {
            return Ok(path.clone());
        }
        // Fails also if there is a link with this name, so it never leads outside.
        let (path, ()) = with_free_name(&self.root, &name, "", |path| fs::create_dir(path))?;
        created.insert(name, path.clone());
        Ok(path)
    }

    fn remove_empty(&self, folder: &Path) {
        for folder in folder.ancestors().take_while(|folder| *folder != self.root) {
            // Fails if it is not empty.
            let _ = fs::remove_dir(folder);
        }
    }
}

/// Whether files can be saved in the folder, and stay there. A missing one gets created, so then it
/// depends on the nearest one that is there.
pub fn can_save(folder: &Path) -> bool {
    folder
        .ancestors()
        .find(|folder| folder.exists())
        .is_some_and(|folder| is_writable(folder) && !is_only_in_sandbox(folder))
}

fn is_writable(folder: &Path) -> bool {
    let attribute = gio::FILE_ATTRIBUTE_ACCESS_CAN_WRITE;
    gio::File::for_path(folder)
        .query_info(
            attribute,
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        )
        .is_ok_and(|info| info.boolean(attribute))
}

/// Flatpak puts an empty folder in place of one that Beam has no access to. Saving there works, but
/// nobody else sees the files, and they are gone when Beam closes.
fn is_only_in_sandbox(folder: &Path) -> bool {
    if !Path::new("/.flatpak-info").exists() {
        return false;
    }
    match mount(folder) {
        Ok(mount) => is_made_by_sandbox(&mount),
        Err(e) => {
            log::warn!("Could not check where {folder:?} is: {e}");
            false
        }
    }
}

/// The line of /proc/self/mountinfo about the mount that the folder is in.
fn mount(folder: &Path) -> io::Result<String> {
    let folder = File::open(folder)?;
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", folder.as_raw_fd()))?;
    let id = info.lines().find_map(|line| line.strip_prefix("mnt_id:"));
    let id = id.map(str::trim);
    fs::read_to_string("/proc/self/mountinfo")?
        .lines()
        .find(|line| line.split(' ').next() == id)
        .map(String::from)
        .ok_or_else(|| io::ErrorKind::NotFound.into())
}

/// The sandbox keeps its own folders in memory. So can the computer, but its mounts have a master
/// outside. Of those, only the temporary folders that Flatpak makes for the app are not for files.
fn is_made_by_sandbox(mount: &str) -> bool {
    mount.split_once(" - ").is_some_and(|(place, disk)| {
        disk.starts_with("tmpfs ") && (!place.contains(" master:") || place.contains("/.flatpak/"))
    })
}

/// A disk on the network may report only now that it has no space. Dropping the file would ignore it.
pub fn close(file: File) -> io::Result<()> {
    // SAFETY: the descriptor belongs to the file, which is gone after this.
    match unsafe { libc::close(file.into_raw_fd()) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// The dates of a file from the sender, for its copy. Those that cannot be read are left out.
pub fn times(metadata: &FileMetadata) -> Option<FileTimes> {
    let modified = metadata.modified.as_deref().and_then(time);
    let accessed = metadata.accessed.as_deref().and_then(time);
    let mut times = FileTimes::new();
    if let Some(modified) = modified {
        times = times.set_modified(modified);
    }
    if let Some(accessed) = accessed {
        times = times.set_accessed(accessed);
    }
    (modified.is_some() || accessed.is_some()).then_some(times)
}

/// A time in ISO 8601. One without a time zone is in UTC, as the official app sends them.
fn time(text: &str) -> Option<SystemTime> {
    // Not a date, and GLib would read only what is before it.
    if text.contains('\0') {
        return None;
    }
    let time = glib::DateTime::from_iso8601(text, Some(&glib::TimeZone::utc())).ok()?;
    let micros = time
        .to_unix()
        .checked_mul(1_000_000)?
        .checked_add(time.microsecond().into())?;
    let since = Duration::from_micros(micros.unsigned_abs());
    if micros >= 0 {
        UNIX_EPOCH.checked_add(since)
    } else {
        UNIX_EPOCH.checked_sub(since)
    }
}

/// The name of the file, without its folders.
pub fn file_name(name: &str) -> Option<String> {
    clean(name).pop()
}

/// The name of the folder that contains all the files, if there is one.
pub fn common_folder<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut folders = names.into_iter().map(|name| {
        let mut parts = clean(name);
        (parts.len() > 1).then(|| parts.swap_remove(0))
    });
    let first = folders.next()??;
    folders
        .all(|folder| folder.as_ref() == Some(&first))
        .then_some(first)
}

/// A file being received.
pub struct Partial {
    /// Where it is until it is complete.
    pub path: PathBuf,
    /// Where it goes then.
    name: PathBuf,
    /// The name from the sender.
    wanted: String,
}

fn create_file(folder: &Path, name: &str) -> io::Result<(Partial, File)> {
    let (stem, extension) = split(name);
    let (path, (partial, file)) = with_free_name(folder, stem, extension, |path| {
        // Both names have to be free.
        if fs::symlink_metadata(path).is_ok() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let partial = with_partial(path);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)?;
        Ok((partial, file))
    })?;
    let partial = Partial {
        path: partial,
        name: path,
        wanted: name.to_owned(),
    };
    Ok((partial, file))
}

/// The name and the extension, which the number goes between.
fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 && name.len() - dot <= 20 => name.split_at(dot),
        _ => (name, ""),
    }
}

fn with_partial(path: &Path) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(PARTIAL);
    name.into()
}

/// Renames in one step, and never replaces a file that is there.
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let (from_c, to_c) = (c_path(from)?, c_path(to)?);
    // SAFETY: both strings end with NUL, and the paths are relative to the current folder only if
    // they are relative, as for rename().
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from_c.as_ptr(),
            libc::AT_FDCWD,
            to_c.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        // The file system cannot do it in one step.
        Some(libc::EINVAL | libc::ENOSYS) => {
            if fs::symlink_metadata(to).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(from, to)
        }
        _ => Err(error),
    }
}

fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)
}

/// Calls `create` with " (1)", " (2)"… in the name until the name is free.
fn with_free_name<T>(
    folder: &Path,
    stem: &str,
    extension: &str,
    create: impl Fn(&Path) -> io::Result<T>,
) -> io::Result<(PathBuf, T)> {
    let stem = &stem[..stem.floor_char_boundary(MAX_NAME_LEN - extension.len())];
    let mut path = folder.join(format!("{stem}{extension}"));
    for number in 1.. {
        match create(&path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                path = folder.join(format!("{stem} ({number}){extension}"));
            }
            result => return result.map(|created| (path, created)),
        }
    }
    unreachable!()
}

/// Splits a name from the sender into folders and the file name. Parts that could lead outside are
/// left out, like ".." or the root of an absolute path, also with spaces around them. Letters are
/// composed (NFC), as on Linux: iPhones and Macs send "ę" as "e" and a separate ogonek, which looks
/// the same, but is another name.
fn clean(name: &str) -> Vec<String> {
    name.split(['/', '\\'])
        .map(|part| {
            let part: String = part.chars().filter(|c| !c.is_control()).collect();
            String::from(glib::normalize(&part, glib::NormalizeMode::DefaultCompose))
        })
        .filter(|part| !matches!(part.trim(), "" | "." | ".."))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::os::fd::{AsRawFd, FromRawFd};

    use super::*;

    struct Root(PathBuf);

    impl Root {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("beam-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn destination(&self, names: &[&str]) -> Destination {
            Destination::new(self.0.clone(), common_folder(names.iter().copied()))
        }

        /// Everything inside, also folders.
        fn list(&self) -> Vec<String> {
            fn visit(root: &Path, folder: &Path, found: &mut Vec<String>) {
                for entry in fs::read_dir(folder).unwrap() {
                    let entry = entry.unwrap();
                    let path = entry.path();
                    found.push(path.strip_prefix(root).unwrap().to_str().unwrap().into());
                    if entry.file_type().unwrap().is_dir() {
                        visit(root, &path, found);
                    }
                }
            }
            let mut found = Vec::new();
            visit(&self.0, &self.0, &mut found);
            found.sort();
            found
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    /// A file that has arrived whole.
    fn receive(destination: &Destination, name: &str) -> PathBuf {
        let (partial, _) = destination.create(name).unwrap();
        destination.finish(&partial).unwrap()
    }

    #[test]
    fn names_cannot_leave_the_folder() {
        assert_eq!(clean("photo.jpg"), ["photo.jpg"]);
        assert_eq!(clean("a/b/photo.jpg"), ["a", "b", "photo.jpg"]);
        assert_eq!(clean("../../.ssh/keys"), [".ssh", "keys"]);
        assert_eq!(clean("a/../../b"), ["a", "b"]);
        assert_eq!(clean("a/.\0./b"), ["a", "b"]);
        assert_eq!(clean("a/ .. /b"), ["a", "b"]);
        assert_eq!(clean("/etc/passwd"), ["etc", "passwd"]);
        assert_eq!(clean("..\\a\\b.txt"), ["a", "b.txt"]);
        assert_eq!(clean("a\0b\n.txt"), ["ab.txt"]);
        for name in [
            "", ".", "..", "/", "../..", " \n", "   ", " . / .. ", "\u{a0}..", ".. \0",
        ] {
            assert!(clean(name).is_empty());
        }

        let root = Root::new();
        let inner = Destination::new(root.0.join("inner"), None);
        for name in [
            "../a",
            "/tmp/b",
            "x/../../../c",
            "..",
            "a/./../d",
            " ../ .. /e",
            " /../f",
            " \\..\\ g",
        ] {
            let real = receive(&inner, name).canonicalize().unwrap();
            assert!(real.starts_with(root.0.join("inner").canonicalize().unwrap()));
        }
        assert!(root.list().iter().all(|path| path.starts_with("inner")));
    }

    #[test]
    fn spaces_around_names_are_kept() {
        assert_eq!(clean(" a.txt "), [" a.txt "]);
        assert_eq!(clean(" a / b/c "), [" a ", " b", "c "]);
        assert_eq!(clean(" a\n/\0 .b"), [" a", " .b"]);

        let root = Root::new();
        let names = [" Trip /a.txt", " Trip / a.txt"];
        let destination = root.destination(&names);
        for name in names {
            receive(&destination, name);
        }
        assert_eq!(destination.path(), root.0.join(" Trip "));
        assert_eq!(root.list(), [" Trip ", " Trip / a.txt", " Trip /a.txt"]);
    }

    #[test]
    fn files_are_never_overwritten() {
        let root = Root::new();
        let destination = root.destination(&[]);
        let create = |name: &str| {
            let path = receive(&destination, name);
            path.file_name().unwrap().to_str().unwrap().to_owned()
        };

        let names = [
            create("a.tar.gz"),
            create("a.tar.gz"),
            create("a.tar.gz"),
            create(".hidden"),
            create(".hidden"),
            create(""),
        ];
        let long = [create(&"ż".repeat(300)), create(&"ż".repeat(300))];
        // A link must not be followed, even a broken one.
        std::os::unix::fs::symlink("/nonexistent/target", root.0.join("link")).unwrap();
        let link = create("link");

        assert_eq!(
            names,
            [
                "a.tar.gz",
                "a.tar (1).gz",
                "a.tar (2).gz",
                ".hidden",
                ".hidden (1)",
                "file"
            ]
        );
        assert_eq!(long, ["ż".repeat(120), format!("{} (1)", "ż".repeat(120))]);
        assert_eq!(link, "link (1)");
    }

    #[test]
    fn long_names_of_folders_are_cut_short() {
        let root = Root::new();
        let long = "漢".repeat(100);
        let name = format!("{long}/{long}/a.txt");
        receive(&root.destination(&[&name]), &name);
        let short = "漢".repeat(80);
        assert!(root.list().contains(&format!("{short}/{short}/a.txt")));
    }

    #[test]
    fn folder_is_kept_together() {
        let root = Root::new();
        let names = ["v1.2/a.txt", "v1.2/b/a.txt", "v1.2/b/c/d.txt"];
        for expected in ["v1.2", "v1.2 (1)"] {
            let destination = root.destination(&names);
            for name in names {
                receive(&destination, name);
            }
            assert_eq!(destination.path(), root.0.join(expected));
        }
        assert_eq!(
            root.list(),
            [
                "v1.2",
                "v1.2 (1)",
                "v1.2 (1)/a.txt",
                "v1.2 (1)/b",
                "v1.2 (1)/b/a.txt",
                "v1.2 (1)/b/c",
                "v1.2 (1)/b/c/d.txt",
                "v1.2/a.txt",
                "v1.2/b",
                "v1.2/b/a.txt",
                "v1.2/b/c",
                "v1.2/b/c/d.txt",
            ]
        );
    }

    #[test]
    fn folder_does_not_follow_links_or_replace_files() {
        let (root, outside) = (Root::new(), Root::new());
        std::os::unix::fs::symlink(&outside.0, root.0.join("link")).unwrap();
        fs::write(root.0.join("file"), "").unwrap();

        let destination = root.destination(&[]);
        receive(&destination, "link/a");
        receive(&destination, "file/a");

        assert!(outside.list().is_empty());
        assert!(root.0.join("link (1)/a").is_file());
        assert!(root.0.join("file (1)/a").is_file());
    }

    #[test]
    fn incomplete_files_leave_no_empty_folders() {
        let root = Root::new();
        let destination = root.destination(&[]);
        let kept = receive(&destination, "a/kept");
        let (removed, _) = destination.create("a/b/c/removed").unwrap();
        let (other, _) = destination.create("x/y/removed").unwrap();

        destination.remove(&removed.path).unwrap();
        destination.remove(&other.path).unwrap();
        assert_eq!(root.list(), ["a", "a/kept"]);

        // The next attempt goes to the same place.
        receive(&destination, "x/y/removed");
        assert_eq!(root.list(), ["a", "a/kept", "x", "x/y", "x/y/removed"]);

        destination.remove(&kept).unwrap();
        assert!(root.0.exists());
    }

    #[test]
    fn incomplete_files_have_another_name() {
        let root = Root::new();
        let destination = root.destination(&[]);
        let (first, _) = destination.create("film.mov").unwrap();
        // Another one with the same name, at the same time.
        let (second, _) = destination.create("film.mov").unwrap();
        assert_eq!(root.list(), ["film (1).mov.part", "film.mov.part"]);

        // The second one is ready first, and keeps its name.
        assert_eq!(
            destination.finish(&second).unwrap(),
            root.0.join("film (1).mov")
        );
        // Something else has taken the name of the first one in the meantime.
        fs::write(root.0.join("film.mov"), "other").unwrap();
        assert_eq!(
            destination.finish(&first).unwrap(),
            root.0.join("film (2).mov")
        );

        assert_eq!(root.list(), ["film (1).mov", "film (2).mov", "film.mov"]);
        assert_eq!(fs::read(root.0.join("film.mov")).unwrap(), b"other");
    }

    #[test]
    fn errors_at_closing_are_reported() {
        let root = Root::new();
        let file = File::create(root.0.join("film.mov")).unwrap();
        // So high that other tests, which run at the same time, do not get it when it is free.
        // SAFETY: the new descriptor belongs only to `file`, and closing it twice is the test.
        let file = unsafe {
            let descriptor = libc::fcntl(file.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 900);
            assert!(descriptor >= 900);
            libc::close(descriptor);
            File::from_raw_fd(descriptor)
        };
        assert_eq!(close(file).unwrap_err().raw_os_error(), Some(libc::EBADF));
    }

    #[test]
    fn folders_that_are_only_in_the_sandbox() {
        // From Flatpak 1.18.6 without access to ~/Pobrane, then also with access to the rest of the
        // home, and where the portal of documents should be, but has not started.
        for mount in [
            "1587 845 0:107 /newroot / rw,nosuid,nodev,relatime - tmpfs tmpfs rw,seclabel,uid=1000",
            "1686 1683 0:139 / /home/x/Pobrane rw,nosuid,nodev,relatime - tmpfs tmpfs rw,mode=755",
            "1668 1587 0:87 /1000/.flatpak/me.bojanowski.Beam/xdg-run /run/user/1000 rw,nosuid,nodev \
             master:608 - tmpfs tmpfs rw,seclabel,size=65536k,mode=755",
        ] {
            assert!(is_made_by_sandbox(mount), "{mount}");
        }
        // With access, on a disk and in memory, and a folder chosen in the portal.
        for mount in [
            "1684 1587 0:38 /home/x/Pobrane /home/x/Pobrane rw,relatime master:1 - btrfs /dev/sda3 rw",
            "1684 1587 0:101 / /home/x/Pobrane rw,nosuid,nodev,relatime master:618 - tmpfs tmpfs rw",
            "1690 1668 0:90 / /run/user/1000/doc rw,nosuid,nodev master:700 - fuse.portal portal rw",
        ] {
            assert!(!is_made_by_sandbox(mount), "{mount}");
        }
        assert!(mount(&std::env::temp_dir()).is_ok());
    }

    #[test]
    fn names_from_apple_devices_are_composed() {
        // "Góry/zdjęcie.jpg", as an iPhone sends it.
        let decomposed = "Go\u{301}ry/zdje\u{328}cie.jpg";
        assert_eq!(clean(decomposed), ["Góry", "zdjęcie.jpg"]);
        assert_eq!(common_folder([decomposed]).as_deref(), Some("Góry"));

        let root = Root::new();
        let destination = root.destination(&[]);
        receive(&destination, "zdjęcie.jpg");
        // The same name: it must not be saved next to it as another file that looks the same.
        receive(&destination, "zdje\u{328}cie.jpg");
        assert_eq!(root.list(), ["zdjęcie (1).jpg", "zdjęcie.jpg"]);
    }

    #[test]
    fn dates_from_the_sender() {
        let at = |seconds: i64, micros: u64| {
            let since = Duration::from_secs(seconds.unsigned_abs()) + Duration::from_micros(micros);
            if seconds >= 0 {
                UNIX_EPOCH + since
            } else {
                UNIX_EPOCH - since
            }
        };
        assert_eq!(
            time("2021-06-01T10:20:30.123Z"),
            Some(at(1_622_542_830, 123_000))
        );
        assert_eq!(
            time("2021-06-01T12:20:30+02:00"),
            Some(at(1_622_542_830, 0))
        );
        assert_eq!(time("2021-06-01T10:20:30"), Some(at(1_622_542_830, 0)));
        // As the official app writes them, in nanoseconds: the rest is cut off.
        let nanoseconds = time("2021-06-01T10:20:30.999999999Z");
        assert_eq!(nanoseconds, Some(at(1_622_542_830, 999_999)));
        assert_eq!(time("1969-12-31T23:59:59Z"), Some(at(-1, 0)));
        for wrong in [
            "",
            "yesterday",
            "2021-13-01T00:00:00Z",
            "\0",
            "2021-06-01T10:20:30Z\0",
            "2021-06-01\0T10:20:30Z",
        ] {
            assert_eq!(time(wrong), None);
        }

        let metadata = |modified: Option<&str>, accessed: Option<&str>| FileMetadata {
            modified: modified.map(String::from),
            accessed: accessed.map(String::from),
        };
        assert!(times(&metadata(None, None)).is_none());
        assert!(times(&metadata(Some("yesterday"), None)).is_none());
        assert!(times(&metadata(Some("2021-06-01T10:20:30Z"), None)).is_some());
    }

    #[test]
    fn common_folder_of_all_files() {
        let common = |names: &[&str]| common_folder(names.iter().copied());
        assert_eq!(common(&["a/b", "a/c/d"]).as_deref(), Some("a"));
        assert_eq!(common(&["../a/b"]).as_deref(), Some("a"));
        assert_eq!(common(&["a/b", "c"]), None);
        assert_eq!(common(&["a/b", "c/d"]), None);
        assert_eq!(common(&["a"]), None);
        assert_eq!(common(&[]), None);
    }
}
