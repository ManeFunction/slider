//! Decoding a photo with macOS ImageIO, which handles tiled HEIC, applies the
//! EXIF/HEIF rotation and converts colours (Display P3 and others) to sRGB.

use std::path::Path;

/// A decoded photo; each pixel is R, G, B and an unused byte.
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub rgbx: Vec<u8>,
}

/// Decodes the first image of a file, upright, as an sRGB binary PPM.
pub fn decode_ppm(path: &str) -> Result<Vec<u8>, String> {
    let image = decode(path, None)?;
    let mut out = format!("P6\n{} {}\n255\n", image.w, image.h).into_bytes();
    out.reserve(image.w * image.h * 3);
    for px in image.rgbx.as_chunks::<4>().0 {
        out.extend_from_slice(&px[..3]);
    }
    Ok(out)
}

#[cfg(not(target_os = "macos"))]
pub fn decode(_path: &str, _longest: Option<usize>) -> Result<Image, String> {
    Err("Photo decoding is not available on this system yet".into())
}

#[cfg(not(target_os = "macos"))]
pub fn size(_path: &Path) -> Result<(usize, usize), String> {
    Err("Photo decoding is not available on this system yet".into())
}

#[cfg(target_os = "macos")]
pub use mac::decode;

/// The width and height of a photo as it shows, upright. Reads only the header.
#[cfg(target_os = "macos")]
pub fn size(path: &Path) -> Result<(usize, usize), String> {
    mac::Source::open(&path.to_string_lossy())?.size()
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::ptr::null;

    use super::Image;

    type Ref = *const c_void;

    #[repr(C)]
    struct CGPoint {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    struct CGSize {
        w: f64,
        h: f64,
    }
    #[repr(C)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }

    const K_CF_NUMBER_SINT64: isize = 4;
    /// kCGImageAlphaNoneSkipLast | kCGBitmapByteOrder32Big: bytes are R, G, B, unused.
    const RGBX: u32 = 5 | (4 << 12);

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFBooleanTrue: Ref;
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;
        fn CFURLCreateFromFileSystemRepresentation(
            a: Ref,
            buf: *const u8,
            len: isize,
            dir: u8,
        ) -> Ref;
        fn CFDictionaryCreate(
            a: Ref,
            k: *const Ref,
            v: *const Ref,
            n: isize,
            kc: Ref,
            vc: Ref,
        ) -> Ref;
        fn CFDictionaryGetValue(d: Ref, key: Ref) -> Ref;
        fn CFNumberCreate(a: Ref, kind: isize, value: *const c_void) -> Ref;
        fn CFNumberGetValue(n: Ref, kind: isize, out: *mut c_void) -> u8;
        fn CFRelease(r: Ref);
    }

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        static kCGImageSourceCreateThumbnailFromImageAlways: Ref;
        static kCGImageSourceCreateThumbnailWithTransform: Ref;
        static kCGImageSourceThumbnailMaxPixelSize: Ref;
        static kCGImagePropertyPixelWidth: Ref;
        static kCGImagePropertyPixelHeight: Ref;
        static kCGImagePropertyOrientation: Ref;
        fn CGImageSourceCreateWithURL(url: Ref, options: Ref) -> Ref;
        fn CGImageSourceCopyPropertiesAtIndex(src: Ref, index: usize, options: Ref) -> Ref;
        fn CGImageSourceCreateThumbnailAtIndex(src: Ref, index: usize, options: Ref) -> Ref;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        static kCGColorSpaceSRGB: Ref;
        fn CGColorSpaceCreateWithName(name: Ref) -> Ref;
        fn CGImageGetWidth(img: Ref) -> usize;
        fn CGImageGetHeight(img: Ref) -> usize;
        fn CGBitmapContextCreate(
            data: *mut c_void,
            w: usize,
            h: usize,
            bits: usize,
            row: usize,
            space: Ref,
            info: u32,
        ) -> Ref;
        fn CGContextDrawImage(ctx: Ref, rect: CGRect, img: Ref);
    }

    /// Releases a Core Foundation object when dropped.
    struct Owned(Ref);
    impl Owned {
        fn new(r: Ref, what: &str) -> Result<Owned, String> {
            if r.is_null() {
                Err(format!("{what} failed"))
            } else {
                Ok(Owned(r))
            }
        }
    }
    impl Drop for Owned {
        fn drop(&mut self) {
            unsafe { CFRelease(self.0) }
        }
    }

    fn dictionary(pairs: &[(Ref, Ref)]) -> Result<Owned, String> {
        let keys: Vec<Ref> = pairs.iter().map(|p| p.0).collect();
        let values: Vec<Ref> = pairs.iter().map(|p| p.1).collect();
        let d = unsafe {
            CFDictionaryCreate(
                null(),
                keys.as_ptr(),
                values.as_ptr(),
                pairs.len() as isize,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            )
        };
        Owned::new(d, "CFDictionaryCreate")
    }

    fn number(dict: Ref, key: Ref) -> i64 {
        let mut out: i64 = 0;
        unsafe {
            let n = CFDictionaryGetValue(dict, key);
            if !n.is_null() {
                CFNumberGetValue(n, K_CF_NUMBER_SINT64, (&raw mut out).cast());
            }
        }
        out
    }

    /// An image file opened for reading.
    pub struct Source {
        file: Owned,
        props: Owned,
    }

    impl Source {
        pub fn open(path: &str) -> Result<Source, String> {
            unsafe {
                let url = Owned::new(
                    CFURLCreateFromFileSystemRepresentation(
                        null(),
                        path.as_ptr(),
                        path.len() as isize,
                        0,
                    ),
                    "CFURL",
                )?;
                let file = Owned::new(
                    CGImageSourceCreateWithURL(url.0, null()),
                    "opening the image",
                )?;
                let props = Owned::new(
                    CGImageSourceCopyPropertiesAtIndex(file.0, 0, null()),
                    "reading the image size",
                )?;
                Ok(Source { file, props })
            }
        }

        /// The width and height, upright.
        pub fn size(&self) -> Result<(usize, usize), String> {
            let (w, h, orientation) = unsafe {
                (
                    number(self.props.0, kCGImagePropertyPixelWidth),
                    number(self.props.0, kCGImagePropertyPixelHeight),
                    number(self.props.0, kCGImagePropertyOrientation),
                )
            };
            if w <= 0 || h <= 0 {
                return Err("unknown image size".into());
            }
            let (w, h) = (w as usize, h as usize);
            // EXIF orientations 5 to 8 lie on their side.
            Ok(if orientation >= 5 { (h, w) } else { (w, h) })
        }
    }

    /// Decodes the first image of a file, upright, in sRGB: whole, or scaled
    /// down so that its longer side is `longest`.
    pub fn decode(path: &str, longest: Option<usize>) -> Result<Image, String> {
        let source = Source::open(path)?;
        let (w, h) = source.size()?;
        // A "thumbnail" as large as the image is the documented way to get it rotated upright.
        let longest = longest.unwrap_or(usize::MAX).min(w.max(h)) as i64;
        unsafe {
            let size = Owned::new(
                CFNumberCreate(null(), K_CF_NUMBER_SINT64, (&raw const longest).cast()),
                "CFNumber",
            )?;
            let options = dictionary(&[
                (kCGImageSourceCreateThumbnailFromImageAlways, kCFBooleanTrue),
                (kCGImageSourceCreateThumbnailWithTransform, kCFBooleanTrue),
                (kCGImageSourceThumbnailMaxPixelSize, size.0),
            ])?;
            let image = Owned::new(
                CGImageSourceCreateThumbnailAtIndex(source.file.0, 0, options.0),
                "decoding",
            )?;
            let (w, h) = (CGImageGetWidth(image.0), CGImageGetHeight(image.0));
            let mut rgbx = vec![0u8; w * h * 4];
            let space = Owned::new(
                CGColorSpaceCreateWithName(kCGColorSpaceSRGB),
                "sRGB colour space",
            )?;
            let ctx = Owned::new(
                CGBitmapContextCreate(rgbx.as_mut_ptr().cast(), w, h, 8, w * 4, space.0, RGBX),
                "CGBitmapContextCreate",
            )?;
            let rect = CGRect {
                origin: CGPoint { x: 0.0, y: 0.0 },
                size: CGSize {
                    w: w as f64,
                    h: h as f64,
                },
            };
            CGContextDrawImage(ctx.0, rect, image.0);
            drop(ctx);
            Ok(Image { w, h, rgbx })
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn a_photo_on_its_side_has_its_upright_size() {
        // A grey 3 × 2 TIFF with orientation 6: the camera was turned.
        let tags: [(u16, u32); 9] = [
            (256, 3),
            (257, 2),
            (258, 8),
            (259, 1),
            (262, 1),
            (273, 8),
            (274, 6),
            (278, 2),
            (279, 6),
        ];
        let mut tiff = b"II*\0\x0e\0\0\0\x10\x20\x30\x40\x50\x60".to_vec();
        tiff.extend((tags.len() as u16).to_le_bytes());
        for (tag, value) in tags {
            tiff.extend(tag.to_le_bytes());
            tiff.extend(3u16.to_le_bytes()); // SHORT
            tiff.extend(1u32.to_le_bytes());
            tiff.extend(value.to_le_bytes());
        }
        tiff.extend([0; 4]);
        let path = std::env::temp_dir().join(format!("slider-side-{}.tif", std::process::id()));
        std::fs::write(&path, tiff).unwrap();
        assert_eq!(size(&path), Ok((2, 3)));
        let image = decode(path.to_str().unwrap(), None).unwrap();
        assert_eq!((image.w, image.h), (2, 3));
        std::fs::remove_file(&path).unwrap();
    }
}
