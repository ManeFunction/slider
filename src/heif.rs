//! HEIC/HEIF photos.
//!
//! iPhone photos are grids of tiles, and mpv shows only the first tile. So
//! these files go to mpv as `sliderheif://<path>`: a custom stream that the
//! system decoder (ImageIO on macOS) decodes whole, rotation applied, and
//! hands over as an uncompressed PPM image.

use std::ffi::c_char;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::panic::RefUnwindSafe;
use std::path::{Path, PathBuf};

use libmpv2::Mpv;
use libmpv2::protocol::{Protocol, StreamOpen};

const SCHEME: &str = "sliderheif";
const PREFIX: &str = "sliderheif://";

pub type HeifProtocol = Protocol<'static, Cursor<Vec<u8>>, ()>;

pub fn is_heif(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("heic") || e.eq_ignore_ascii_case("heif"))
}

/// What to give mpv for a file: HEIF files go through the decoder stream.
pub fn url(path: &Path) -> String {
    // Elsewhere HEIF goes straight to mpv until a decoder is wired in.
    if cfg!(target_os = "macos") && is_heif(path) {
        format!("{PREFIX}{}", path.display())
    } else {
        path.to_string_lossy().into_owned()
    }
}

/// The file behind what mpv reports as the current path.
pub fn path_of(url: &str) -> PathBuf {
    PathBuf::from(url.strip_prefix(PREFIX).unwrap_or(url))
}

pub fn register(mpv: &'static Mpv) -> Result<HeifProtocol, libmpv2::Error> {
    register_stream(mpv, SCHEME, (), open)
}

/// Lets mpv play `<scheme>://…` from memory: `open` gives the bytes behind a URL.
pub fn register_stream<U: RefUnwindSafe>(
    mpv: &'static Mpv,
    scheme: &str,
    data: U,
    open: StreamOpen<Cursor<Vec<u8>>, U>,
) -> Result<Protocol<'static, Cursor<Vec<u8>>, U>, libmpv2::Error> {
    // SAFETY: the callbacks never call into libmpv.
    let protocol = unsafe {
        Protocol::new(
            mpv,
            scheme.into(),
            data,
            open,
            close,
            read,
            Some(seek),
            Some(size),
        )
    };
    protocol.register()?;
    Ok(protocol)
}

pub use crate::imageio::decode_ppm;

// Panics are mpv's error signal here: the wrapper catches them and fails the open.
fn open(_: &mut (), uri: &str) -> Cursor<Vec<u8>> {
    let path = uri.strip_prefix(PREFIX).unwrap_or(uri);
    let started = std::time::Instant::now();
    let decoded = decode_ppm(path);
    if cfg!(debug_assertions) && std::env::var_os("SLIDER_TEST_SCRIPT").is_some() {
        eprintln!(
            "selftest: HEIF decoded in {} ms",
            started.elapsed().as_millis()
        );
    }
    match decoded {
        Ok(bytes) => Cursor::new(bytes),
        Err(e) => panic!("can't decode {path}: {e}"),
    }
}

fn close(_: Box<Cursor<Vec<u8>>>) {}

fn read(cursor: &mut Cursor<Vec<u8>>, buf: &mut [c_char]) -> i64 {
    // SAFETY: c_char and u8 have the same size and layout.
    let buf = unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), buf.len()) };
    cursor.read(buf).map_or(-1, |n| n as i64)
}

fn seek(cursor: &mut Cursor<Vec<u8>>, offset: i64) -> i64 {
    cursor
        .seek(SeekFrom::Start(offset.max(0) as u64))
        .map_or(-1, |p| p as i64)
}

fn size(cursor: &mut Cursor<Vec<u8>>) -> i64 {
    cursor.get_ref().len() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn decodes_a_heic_upright() {
        let dir = std::env::temp_dir().join(format!("slider-heic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (png, heic) = (dir.join("a.png"), dir.join("a.heic"));
        // 3 wide, 2 high.
        let ppm = b"P6\n3 2\n255\n\xff\0\0\xff\0\0\xff\0\0\0\0\xff\0\0\xff\0\0\xff";
        std::fs::write(dir.join("a.ppm"), ppm).unwrap();
        let sips = |from: &Path, fmt: &str, to: &Path| {
            std::process::Command::new("sips")
                .args(["-s", "format", fmt])
                .arg(from)
                .arg("--out")
                .arg(to)
                .output()
                .unwrap()
        };
        sips(&dir.join("a.ppm"), "png", &png);
        sips(&png, "heic", &heic);
        let out = decode_ppm(heic.to_str().unwrap()).unwrap();
        assert!(out.starts_with(b"P6\n3 2\n255\n"));
        assert_eq!(out.len(), 11 + 3 * 2 * 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn urls_round_trip() {
        let p = Path::new("/a/b/IMG_1.HEIC");
        assert_eq!(url(p), "sliderheif:///a/b/IMG_1.HEIC");
        assert_eq!(path_of(&url(p)), p);
        let j = Path::new("/a/b/c.jpg");
        assert_eq!(url(j), "/a/b/c.jpg");
        assert_eq!(path_of(&url(j)), j);
    }
}
