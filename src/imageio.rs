//! Decoding a photo with macOS ImageIO, which handles tiled HEIC, applies the
//! EXIF/HEIF rotation and converts colours (Display P3 and others) to sRGB.

#[cfg(not(target_os = "macos"))]
pub fn decode_ppm(_path: &str) -> Result<Vec<u8>, String> {
    Err("HEIF decoding is not available on this system yet".into())
}

#[cfg(target_os = "macos")]
pub use mac::decode_ppm;

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::ptr::null;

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

    /// Decodes the first image of a file, upright, as an sRGB binary PPM.
    pub fn decode_ppm(path: &str) -> Result<Vec<u8>, String> {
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
            let source = Owned::new(
                CGImageSourceCreateWithURL(url.0, null()),
                "opening the image",
            )?;
            let props = Owned::new(
                CGImageSourceCopyPropertiesAtIndex(source.0, 0, null()),
                "reading the image size",
            )?;
            let longest = number(props.0, kCGImagePropertyPixelWidth)
                .max(number(props.0, kCGImagePropertyPixelHeight));
            if longest <= 0 {
                return Err("unknown image size".into());
            }
            // A "thumbnail" as large as the image is the documented way to get it rotated upright.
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
                CGImageSourceCreateThumbnailAtIndex(source.0, 0, options.0),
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

            let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
            out.reserve(w * h * 3);
            for px in rgbx.as_chunks::<4>().0 {
                out.extend_from_slice(&px[..3]);
            }
            Ok(out)
        }
    }
}
