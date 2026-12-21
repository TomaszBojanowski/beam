// SPDX-License-Identifier: GPL-3.0-or-later

//! The small picture of a received photo, for its notification.

use std::{ffi::OsStr, fs, path::Path, time::Duration};

use gtk::{gdk, gio, glib, prelude::*};

/// It makes them for Files too. It decodes the photo in a sandbox, and the memory it needs goes
/// away with it.
const PROGRAM: &str = "glycin-thumbnailer";
const SIZE: &str = "256";
/// The notification does not wait longer.
const TIMEOUT: Duration = Duration::from_secs(2);

/// Nothing if the file is not an image, or cannot be read as one.
pub async fn of(file: &Path) -> Option<gio::BytesIcon> {
    let (kind, _) = gio::content_type_guess(Some(file), None);
    if !kind.starts_with("image/") {
        return None;
    }
    let folder = glib::user_cache_dir().join("beam");
    fs::create_dir_all(&folder).ok()?;
    let output = folder.join(format!("{}.png", uuid::Uuid::new_v4()));
    let made = make(file, &output).await;
    let png = fs::read(&output);
    let _ = fs::remove_file(&output);
    if let Err(e) = made {
        log::debug!("No thumbnail of {file:?}: {e}");
        return None;
    }
    let texture = gdk::Texture::from_bytes(&glib::Bytes::from_owned(png.ok()?)).ok()?;
    Some(gio::BytesIcon::new(&square(&texture).save_to_png_bytes()))
}

async fn make(file: &Path, output: &Path) -> Result<(), glib::Error> {
    let uri = gio::File::for_path(file).uri();
    let arguments: [&OsStr; 7] = [
        PROGRAM.as_ref(),
        "--input".as_ref(),
        uri.as_ref(),
        "--output".as_ref(),
        output.as_ref(),
        "--size".as_ref(),
        SIZE.as_ref(),
    ];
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

/// The middle of the picture: the portal takes only square icons.
fn square(texture: &gdk::Texture) -> gdk::MemoryTexture {
    let (width, height) = (texture.width() as usize, texture.height() as usize);
    let side = width.min(height);
    let (left, top) = ((width - side) / 2, (height - side) / 2);

    let format = gdk::MemoryFormat::R8g8b8a8;
    let mut downloader = gdk::TextureDownloader::new(texture);
    downloader.set_format(format);
    let (pixels, stride) = downloader.download_bytes();
    let middle: Vec<u8> = pixels
        .chunks(stride)
        .skip(top)
        .take(side)
        .flat_map(|row| &row[left * 4..][..side * 4])
        .copied()
        .collect();
    let bytes = glib::Bytes::from_owned(middle);
    gdk::MemoryTexture::new(side as i32, side as i32, format, &bytes, side * 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each pixel has its column and its row as the color.
    fn picture(width: u8, height: u8) -> gdk::MemoryTexture {
        let pixels: Vec<u8> = (0..height)
            .flat_map(|y| (0..width).flat_map(move |x| [x, y, 0, 255]))
            .collect();
        let format = gdk::MemoryFormat::R8g8b8a8;
        let bytes = glib::Bytes::from_owned(pixels);
        gdk::MemoryTexture::new(
            width.into(),
            height.into(),
            format,
            &bytes,
            width as usize * 4,
        )
    }

    #[test]
    fn a_square_is_the_middle_of_the_picture() {
        for (width, height, left, top) in [(5, 3, 1, 0), (3, 5, 0, 1), (4, 4, 0, 0), (7, 1, 3, 0)] {
            let square = square(picture(width, height).upcast_ref());
            let side = width.min(height);
            assert_eq!(
                (square.width(), square.height()),
                (side.into(), side.into())
            );
            let mut downloader = gdk::TextureDownloader::new(&square);
            downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
            let (pixels, stride) = downloader.download_bytes();
            assert_eq!(pixels[..4], [left, top, 0, 255]);
            let last = (side as usize - 1) * (stride + 4);
            assert_eq!(
                pixels[last..][..4],
                [left + side - 1, top + side - 1, 0, 255]
            );
        }
    }
}
