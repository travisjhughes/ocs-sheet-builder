//! Takes out of a picture file what does not show, such as where a photo was
//! taken. The drawing holds the file, and goes to other people. The picture is
//! not packed again, so it loses nothing.

/// The PNG or JPEG `file` with only the parts that make the picture. `None` is
/// one that is damaged: what is in it is not known.
pub fn strip(file: &[u8]) -> Option<Vec<u8>> {
    if file.starts_with(PNG) {
        png(file)
    } else {
        jpeg(file)
    }
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

fn png(file: &[u8]) -> Option<Vec<u8>> {
    const KEPT: [&[u8]; 11] = [
        b"IHDR", b"PLTE", b"IDAT", b"IEND", b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"iCCP", b"sBIT",
        b"pHYs",
    ];
    let mut out = PNG.to_vec();
    let mut rest = &file[PNG.len()..];
    loop {
        // The length of the data, the kind, the data and a checksum.
        let length = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        let kind = rest.get(4..8)?;
        let part = rest.get(..length.checked_add(12)?)?;
        if KEPT.contains(&kind) {
            out.extend_from_slice(part);
        }
        // What follows the end is not of the picture.
        if kind == b"IEND" {
            return Some(out);
        }
        rest = &rest[part.len()..];
    }
}

fn jpeg(file: &[u8]) -> Option<Vec<u8>> {
    const START: u8 = 0xD8;
    const END: u8 = 0xD9;
    const SCAN: u8 = 0xDA;
    if !file.starts_with(&[0xFF, START]) {
        return None;
    }
    let mut out = vec![0xFF, START];
    let mut at = 2;
    loop {
        if *file.get(at)? != 0xFF {
            return None;
        }
        // Any number of 0xFF may come before the kind.
        while *file.get(at)? == 0xFF {
            at += 1;
        }
        let kind = file[at];
        at += 1;
        if kind == END {
            break;
        }
        let length = usize::from(u16::from_be_bytes(file.get(at..at + 2)?.try_into().ok()?));
        let data = file.get(at + 2..at + length)?;
        let kept = match kind {
            // Its first 12 bytes; a small picture can follow them.
            0xE0 if data.starts_with(b"JFIF\0") => {
                out.extend_from_slice(&[0xFF, kind, 0, 16]);
                out.extend_from_slice(data.get(..12)?);
                out.extend_from_slice(&[0, 0]);
                false
            }
            // The colours: a profile, and how they are stored.
            0xE2 => data.starts_with(b"ICC_PROFILE\0"),
            0xEE => data.starts_with(b"Adobe"),
            // Those of other programs, and comments.
            0xE0..=0xEF | 0xFE => false,
            _ => true,
        };
        if kept {
            out.extend_from_slice(&[0xFF, kind]);
            out.extend_from_slice(&file[at..at + length]);
        }
        at += length;
        if kind == SCAN {
            // The pixels go on to the next mark that is not one of their own.
            let pixels = &file[at..];
            let end = pixels
                .windows(2)
                .position(|own| own[0] == 0xFF && !matches!(own[1], 0 | 0xD0..=0xD7 | 0xFF));
            let Some(end) = end else {
                // Cut off, which most programs still show.
                out.extend_from_slice(pixels);
                break;
            };
            out.extend_from_slice(&pixels[..end]);
            at += end;
        }
    }
    out.extend_from_slice(&[0xFF, END]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &[u8] = b"51.5007 N, 0.1246 W";

    fn picture(format: image::ImageFormat) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_fn(60, 40, |x, y| image::Rgb([x as u8 * 4, y as u8 * 6, 90]))
            .write_to(&mut bytes, format)
            .unwrap();
        bytes.into_inner()
    }

    fn holds(file: &[u8], own: &[u8]) -> bool {
        file.windows(own.len()).any(|part| part == own)
    }

    fn check(clean: &[u8], full: &[u8]) {
        assert!(holds(full, SECRET));
        let own = strip(full).unwrap();
        assert!(!holds(&own, SECRET));
        let pixels = |file: &[u8]| image::load_from_memory(file).unwrap().to_rgba8();
        assert_eq!(pixels(&own), pixels(clean));
        assert_eq!(strip(&own).unwrap(), own);
    }

    #[test]
    fn a_png_keeps_only_the_picture() {
        let clean = picture(image::ImageFormat::Png);
        let head = PNG.len() + 25;
        for kind in [b"tEXt", b"iTXt", b"zTXt", b"eXIf", b"prVt"] {
            let mut full = clean[..head].to_vec();
            full.extend_from_slice(&(SECRET.len() as u32).to_be_bytes());
            full.extend_from_slice(kind);
            full.extend_from_slice(SECRET);
            full.extend_from_slice(&[0; 4]);
            full.extend_from_slice(&clean[head..]);
            check(&clean, &full);
        }
        check(&clean, &[&clean[..], SECRET].concat());
    }

    #[test]
    fn a_jpeg_keeps_only_the_picture() {
        let clean = picture(image::ImageFormat::Jpeg);
        for (kind, name) in [
            (0xE1, &b"Exif\0\0"[..]),
            (0xE1, b"http://ns.adobe.com/xap/1.0/\0"),
            (0xE2, b"MPF\0"),
            (0xED, b"Photoshop 3.0\0"),
            (0xFE, b""),
        ] {
            let mut full = vec![0xFF, 0xD8, 0xFF, 0xFF, kind];
            full.extend_from_slice(&((2 + name.len() + SECRET.len()) as u16).to_be_bytes());
            full.extend_from_slice(name);
            full.extend_from_slice(SECRET);
            full.extend_from_slice(&clean[2..]);
            check(&clean, &full);
        }
        check(&clean, &[&clean[..], SECRET].concat());
    }

    #[test]
    fn a_damaged_file_is_refused_and_does_not_stop_the_plugin() {
        for format in [image::ImageFormat::Png, image::ImageFormat::Jpeg] {
            let file = picture(format);
            for end in 0..file.len() {
                let _ = strip(&file[..end]);
            }
            assert!(strip(&file[..30]).is_none());
        }
        assert!(strip(&[0xFF, 0xD8, 0xFF, 0xE1, 0, 0, 1]).is_none());
        assert!(strip(b"no picture").is_none());
    }

    /// Pictures of cameras and programs: `STRIP_FILES` has a path on each line.
    #[test]
    #[ignore = "needs a list of files"]
    fn real_files_look_the_same() {
        let list = std::env::var("STRIP_FILES").unwrap();
        let mut read = 0;
        for path in list.lines() {
            let file = std::fs::read(path).unwrap();
            let Ok(before) = image::load_from_memory(&file) else {
                continue;
            };
            let own = strip(&file).unwrap_or_else(|| panic!("{path}"));
            assert!(before == image::load_from_memory(&own).unwrap(), "{path}");
            assert!(!holds(&own, b"Exif\0\0"), "{path}");
            read += 1;
        }
        println!("{read} files");
    }
}
