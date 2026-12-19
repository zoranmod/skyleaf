//! Lossless quarter-turns on straight PNG samples, including the RGB of
//! fully transparent pixels. Keep ancillary data out of the codec so it
//! cannot convert the colours, inflate text or discard an embedded profile.
use std::{
    fs::File,
    io::{self, Cursor, Read, Write},
};

use image::{
    ImageDecoder, ImageEncoder, Limits,
    codecs::png::{CompressionType, FilterType, PngDecoder, PngEncoder},
};

use super::{WHOLE_BUDGET, WHOLE_SIDE};

const HEADER: usize = 33; // signature and IHDR
const END: &[u8] = b"\0\0\0\0IEND\xaeB\x60\x82";
const METADATA: usize = 8 * 1024 * 1024;
const INVALID: &str = "This PNG is incomplete or damaged.";
const LIMIT: &str = "This PNG is too large to rotate safely.";
const UNSUPPORTED: &str = "This PNG has a format or metadata that can't be safely rotated.";

pub(super) fn write(source: &mut File, destination: &mut File, turns: u8) -> Result<(), String> {
    let len = source.metadata().map_err(|e| e.to_string())?.len();
    if len > WHOLE_BUDGET + METADATA as u64 {
        return Err(LIMIT.into());
    }
    let mut data = buffer(len as usize)?;
    source.read_exact(&mut data).map_err(|e| e.to_string())?;
    rotate(data, destination, turns)
}

fn buffer(len: usize) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    data.try_reserve_exact(len).map_err(|_| LIMIT)?;
    data.resize(len, 0);
    Ok(data)
}

// Only for bounded ancillary chunks. The decoder validates IHDR and IDAT.
fn crc(bytes: &[u8]) -> [u8; 4] {
    let mut sum = !0u32;
    for &byte in bytes {
        sum ^= u32::from(byte);
        for _ in 0..8 {
            sum = (sum >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(sum & 1));
        }
    }
    (!sum).to_be_bytes()
}

fn safe_text(payload: &[u8]) -> bool {
    // Reject XMP, raw EXIF profiles and embedded previews, even compressed.
    let Some(len @ 1..=79) = payload.iter().take(80).position(|&b| b == 0) else {
        return false;
    };
    let keyword = &payload[..len];
    ![b"xmp".as_slice(), b"exif", b"raw profile", b"thumbnail", b"orientation"]
        .iter()
        .any(|word| keyword.windows(word.len()).any(|s| s.eq_ignore_ascii_case(word)))
}

/// Compact IDAT in place and remember on which side of it each chunk belongs.
/// Never expand palette, keyed transparency or sub-byte samples in a saved file.
fn separate(data: &mut Vec<u8>, swap_axes: bool) -> Result<(Vec<u8>, usize), String> {
    if data.len() < HEADER || &data[..16] != b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" {
        return Err(INVALID.into());
    }
    if !matches!(data[24], 8 | 16) || !matches!(data[25], 0 | 2 | 4 | 6) {
        return Err(UNSUPPORTED.into());
    }
    let mut extra = Vec::new();
    let mut split = None;
    let (mut pos, mut kept) = (HEADER, HEADER);
    while data.len() - pos >= 12 {
        let len = u32::from_be_bytes(*data[pos..].first_chunk().ok_or(INVALID)?) as usize;
        if len > data.len() - pos - 12 {
            break;
        }
        let end = pos + 12 + len;
        let last = end == data.len();
        let chunk = &mut data[pos..end];
        let tag = &chunk[4..8];
        match tag {
            b"IEND" if chunk == END && last => {
                data.truncate(kept);
                data.extend_from_slice(END);
                return Ok((extra, split.ok_or(INVALID)?));
            }
            b"IEND" | b"IHDR" => return Err(INVALID.into()),
            b"IDAT" => {
                if *split.get_or_insert(extra.len()) != extra.len() {
                    return Err(INVALID.into());
                }
                if kept != pos {
                    data.copy_within(pos..end, kept);
                }
                kept += 12 + len;
            }
            _ => {
                if extra.len() + chunk.len() > METADATA {
                    return Err(LIMIT.into());
                }
                let colour = matches!(
                    tag,
                    b"gAMA" | b"cHRM" | b"sRGB" | b"iCCP" | b"sBIT" | b"cICP" | b"mDCV" | b"cLLI" | b"bKGD"
                );
                let density = tag == b"pHYs" && len == 9;
                let text = matches!(tag, b"tEXt" | b"zTXt" | b"iTXt") && safe_text(&chunk[8..8 + len]);
                if !(text || tag == b"tIME" || (split.is_none() && (colour || density))) {
                    // Includes APNG, eXIf, unknown private chunks and tRNS.
                    return Err(UNSUPPORTED.into());
                }
                if crc(&chunk[4..8 + len]) != chunk[8 + len..] {
                    return Err(INVALID.into());
                }
                if density && swap_axes {
                    chunk[8..16].rotate_left(4);
                    let sum = crc(&chunk[4..17]);
                    chunk[17..].copy_from_slice(&sum);
                }
                extra.extend_from_slice(chunk);
            }
        }
        pos = end;
    }
    Err(INVALID.into())
}

// The encoder already buffers compressed pixels. Stream the original chunks
// back into place and hold only 12 bytes for IEND. This preserves text that
// follows IDAT without allocating another image-sized buffer.
struct Output<'a> {
    dest: &'a mut dyn Write,
    before: &'a [u8],
    header_left: usize,
    tail: Vec<u8>,
    failed: bool,
}

impl Write for Output<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // The codec finishes IEND on drop. Propagate late write failures too.
        if self.failed {
            return Err(io::ErrorKind::WriteZero.into());
        }
        self.failed = true;
        let count = bytes.len();
        let mut remaining = bytes;
        if self.header_left != 0 {
            let n = self.header_left.min(count);
            self.dest.write_all(&bytes[..n])?;
            self.header_left -= n;
            if self.header_left == 0 {
                self.dest.write_all(self.before)?;
            }
            remaining = &bytes[n..];
        }
        let emit = (self.tail.len() + remaining.len()).saturating_sub(END.len());
        let old = self.tail.len().min(emit);
        self.dest.write_all(&self.tail[..old])?;
        self.tail.drain(..old);
        self.dest.write_all(&remaining[..emit - old])?;
        self.tail.extend_from_slice(&remaining[emit - old..]);
        self.failed = false;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.dest.flush()
    }
}

fn rotate(mut data: Vec<u8>, dest: &mut dyn Write, turns: u8) -> Result<(), String> {
    if !(1..=3).contains(&turns) {
        return Err(UNSUPPORTED.into());
    }
    let swap_axes = turns != 2;
    let (extra, split) = separate(&mut data, swap_axes)?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(WHOLE_SIDE);
    limits.max_image_height = Some(WHOLE_SIDE);
    limits.max_alloc = Some(WHOLE_BUDGET);
    let decoder = PngDecoder::with_limits(Cursor::new(data.as_slice()), limits).map_err(|e| match e {
        image::ImageError::Limits(_) => LIMIT,
        _ => INVALID,
    })?;
    let (mut w, mut h) = decoder.dimensions();
    let colour = decoder.color_type();
    let stride = usize::from(colour.bytes_per_pixel());
    let len = decoder.total_bytes();
    if len > WHOLE_BUDGET {
        return Err(LIMIT.into());
    }
    let mut pixels = buffer(len as usize)?;
    decoder.read_image(&mut pixels).map_err(|_| INVALID)?;
    // Dense image data gains little from more deflate searches and can
    // otherwise take seconds to write. Keep the more compact setting on
    // screenshots, diagrams and small files. Neither mode changes samples.
    let dense = data.len() >= 8 * 1024 * 1024 && data.len() >= pixels.len() / 3;
    drop(data);

    let output = if swap_axes {
        let mut output = buffer(pixels.len())?;
        // Transpose narrow bands so writes stay in a few rows of the output.
        for x in (0..w as usize).step_by(32) {
            let n = (w as usize - x).min(32);
            for (y, row) in pixels.chunks_exact(w as usize * stride).enumerate() {
                for (i, pixel) in row[x * stride..].chunks_exact(stride).take(n).enumerate() {
                    let dst = if turns == 1 {
                        (x + i) * h as usize + h as usize - 1 - y
                    } else {
                        (w as usize - 1 - x - i) * h as usize + y
                    } * stride;
                    output[dst..dst + stride].copy_from_slice(pixel);
                }
            }
        }
        std::mem::swap(&mut w, &mut h);
        drop(pixels);
        output
    } else {
        // A half-turn is the reverse pixel order. Swap whole pixels in
        // place, leaving the centre alone on odd images, even at 16 bits.
        let half = (pixels.len() / stride / 2) * stride;
        let (a, b) = pixels.split_at_mut(half);
        for (left, right) in a.chunks_exact_mut(stride).zip(b.rchunks_exact_mut(stride)) {
            left.swap_with_slice(right);
        }
        pixels
    };
    encode(&output, (w, h), colour, dest, extra.split_at(split), dense)
}

/// Both export and native rotation must see the encoder's final write.
/// The encoder otherwise emits IEND in a destructor that cannot report errors.
pub(super) fn encode(
    pixels: &[u8],
    (w, h): (u32, u32),
    colour: image::ColorType,
    dest: &mut dyn Write,
    (before, after): (&[u8], &[u8]),
    dense: bool,
) -> Result<(), String> {
    let mut stream = Output {
        dest,
        before,
        header_left: HEADER,
        tail: Vec::with_capacity(END.len()),
        failed: false,
    };
    let compression = CompressionType::Level(if dense { 1 } else { 2 });
    PngEncoder::new_with_quality(&mut stream, compression, FilterType::Adaptive)
        .write_image(pixels, w, h, colour.into())
        .map_err(|e| e.to_string())?;
    if stream.failed || stream.tail != END {
        return Err("Couldn't finish writing this PNG.".into());
    }
    dest.write_all(after)
        .and_then(|_| dest.write_all(END))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ColorType;

    fn png(colour: ColorType, src: &[u8]) -> Vec<u8> {
        let mut data = Vec::new();
        PngEncoder::new(&mut data)
            .write_image(src, 3, 2, colour.into())
            .unwrap();
        data
    }

    fn chunk(tag: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
        let mut v = (bytes.len() as u32).to_be_bytes().to_vec();
        v.extend_from_slice(tag);
        v.extend_from_slice(bytes);
        v.extend_from_slice(&crc(&v[4..]));
        v
    }

    #[test]
    fn exact_samples_even_under_zero_alpha_and_at_16_bits() {
        use ColorType::*;
        for colour in [L8, La8, Rgb8, Rgba8, L16, La16, Rgb16, Rgba16] {
            let bpp = usize::from(colour.bytes_per_pixel());
            let mut src: Vec<_> = (1..=6 * bpp as u8).collect();
            if colour.has_alpha() {
                src[bpp / 2..bpp].fill(0);
            }
            for (turns, order) in [
                (1, [3, 0, 4, 1, 5, 2]),
                (2, [5, 4, 3, 2, 1, 0]),
                (3, [2, 5, 1, 4, 0, 3]),
            ] {
                let mut output = Vec::new();
                rotate(png(colour, &src), &mut output, turns).unwrap();
                let decoder = PngDecoder::new(Cursor::new(output)).unwrap();
                assert_eq!(decoder.dimensions(), if turns == 2 { (3, 2) } else { (2, 3) });
                assert_eq!(decoder.color_type(), colour);
                let mut pixels = vec![0; src.len()];
                decoder.read_image(&mut pixels).unwrap();
                for (pixel, i) in pixels.chunks_exact(bpp).zip(order) {
                    assert_eq!(pixel, &src[i * bpp..(i + 1) * bpp]);
                }
            }
        }
    }

    #[test]
    fn half_turn_keeps_the_middle_pixel_of_an_odd_width_row() {
        let mut src = vec![];
        let pixels = [4, 3, 2, 6, 0, 5, 9, 1, 8];
        encode(&pixels, (3, 1), ColorType::Rgb8, &mut src, (&[], &[]), true).unwrap();
        let mut result = vec![];
        rotate(src, &mut result, 2).unwrap();
        let mut out = [0; 9];
        PngDecoder::new(Cursor::new(result)).unwrap().read_image(&mut out).unwrap();
        assert_eq!(out, [9, 1, 8, 6, 0, 5, 4, 3, 2]);
    }

    #[test]
    fn keeps_metadata_on_both_sides_of_idat_and_rotates_density() {
        let mut src = png(ColorType::Rgb8, &[1; 18]);
        let colour = chunk(b"sRGB", &[0]);
        let density = chunk(b"pHYs", &[0, 0, 0, 40, 0, 0, 0, 80, 1]);
        let text = chunk(b"tEXt", b"Author\0Jane");
        src.splice(HEADER..HEADER, [colour.clone(), density.clone()].concat());
        let end = src.len() - END.len();
        src.splice(end..end, text.clone());
        for turns in [1, 2, 3] {
            let mut output = Vec::new();
            rotate(src.clone(), &mut output, turns).unwrap();
            let expected = if turns == 2 {
                density.clone()
            } else {
                chunk(b"pHYs", &[0, 0, 0, 80, 0, 0, 0, 40, 1])
            };
            assert!(output[HEADER..].starts_with(&[colour.clone(), expected].concat()));
            assert!(output.ends_with(&[text.as_slice(), END].concat()));
        }
    }

    #[test]
    fn never_reports_success_on_a_short_write_including_iend() {
        let mut src = png(ColorType::Rgb8, &[17; 18]);
        src.splice(HEADER..HEADER, chunk(b"sRGB", &[0]));
        let end = src.len() - END.len();
        src.splice(end..end, chunk(b"tEXt", b"Title\0Paper"));
        let mut full = Vec::new();
        rotate(src.clone(), &mut full, 3).unwrap();
        for n in 0..full.len() {
            let mut partial = vec![0; n];
            assert!(rotate(src.clone(), &mut partial.as_mut_slice(), 3).is_err());
        }
    }

    #[test]
    fn refuses_unsafe_or_damaged_png_before_any_write() {
        let src = png(ColorType::Rgba8, &[11; 24]);
        let mut corrupt = src.clone();
        corrupt[HEADER + 8] ^= 0x80;
        let mut idat_crc = src.clone();
        idat_crc[src.len() - END.len() - 1] ^= 1;
        let mut bad = vec![corrupt, idat_crc, [src.as_slice(), b"extra"].concat()];
        let mut checksum = chunk(b"sRGB", &[0]);
        checksum[8] ^= 1;
        for data in [
            chunk(b"eXIf", &[1]),
            chunk(b"acTL", &[0; 8]),
            chunk(b"tRNS", &[0; 6]),
            chunk(b"iTXt", b"XML:com.adobe.xmp\0stuff"),
            chunk(b"zTXt", b"Raw profile type exif\0"),
            chunk(b"vpAG", &[0]),
            checksum,
            vec![0xff; 12],
        ] {
            let mut copy = src.clone();
            copy.splice(HEADER..HEADER, data);
            bad.push(copy);
        }
        bad.extend((0..src.len()).map(|len| src[..len].to_vec()));
        for damaged in bad {
            let mut output = Vec::new();
            assert!(rotate(damaged, &mut output, 1).is_err());
            assert!(output.is_empty());
        }
    }
}
