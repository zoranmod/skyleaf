//! All WIC objects are created, used and released in the same COM apartment.
use std::{fs::File, io::Seek, os::windows::io::AsRawHandle, path::Path};

use windows::Win32::Foundation::{
    E_ABORT, E_INVALIDARG, E_OUTOFMEMORY, RPC_E_CHANGED_MODE, WINCODEC_ERR_COMPONENTNOTFOUND, WINCODEC_ERR_UNKNOWNIMAGEFORMAT,
};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Variant::{VT_LPWSTR, VT_UI2, VT_UI4};
use windows::core::{Error, Interface, Result, w};

use super::{Pixels, Region};

// One CPU/GPU image must fit in a WIC CopyPixels slice. Larger originals can still be
// opened at screen size and explored as native-resolution regions.
const MAX_EXPORT_BYTES: u64 = 512 * 1024 * 1024;

struct Apartment(bool);
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

pub(super) struct Codec {
    factory: IWICImagingFactory,
    _apartment: Apartment, // Drop the factory before uninitializing COM.
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Orientation {
    turns: u8,
    mirror: bool,
}

impl Orientation {
    pub(super) fn exif(tag: u16) -> Self {
        let (turns, mirror) = match tag {
            2 => (0, true),
            3 => (2, false),
            4 => (2, true),
            5 => (1, true),
            6 => (1, false),
            7 => (3, true),
            8 => (3, false),
            _ => (0, false),
        };
        Self { turns, mirror }
    }
    fn turn(mut self, turns: u8) -> Self {
        self.turns = (self.turns + if self.mirror { 4 - turns % 4 } else { turns % 4 }) % 4;
        self
    }
    pub(super) fn size(self, (w, h): (u32, u32)) -> (u32, u32) {
        if self.turns % 2 == 1 { (h, w) } else { (w, h) }
    }
    /// Map an oriented pixel to the pixel the camera stored.
    pub(super) fn source_pixel(self, mut x: u32, y: u32, (w, h): (u32, u32)) -> (u32, u32) {
        if self.mirror {
            x = self.size((w, h)).0 - 1 - x;
        }
        match self.turns {
            1 => (y, h - 1 - x),
            2 => (w - 1 - x, h - 1 - y),
            3 => (w - 1 - y, x),
            _ => (x, y),
        }
    }
    fn source_rect(self, region: Region, size: (u32, u32)) -> WICRect {
        let (x0, y0) = self.source_pixel(region.x, region.y, size);
        let (x1, y1) = self.source_pixel(region.x + region.width - 1, region.y + region.height - 1, size);
        WICRect { X: x0.min(x1) as i32, Y: y0.min(y1) as i32, Width: (x0.abs_diff(x1) + 1) as i32, Height: (y0.abs_diff(y1) + 1) as i32 }
    }
}

pub(super) struct Frame<Backing = File> {
    frame: IWICBitmapFrameDecode,
    pub(super) file: Backing, // Release the decoder frame before the backing file or stream.
    pub raw_size: (u32, u32),
    pub orientation: Orientation,
}
impl<Backing> Frame<Backing> {
    pub fn size(&self) -> (u32, u32) {
        self.orientation.size(self.raw_size)
    }
}

pub(super) fn fit((w, h): (u32, u32), (max_w, max_h): (u32, u32)) -> (u32, u32) {
    let k = (max_w.max(1) as f64 / w as f64).min(max_h.max(1) as f64 / h as f64).min(1.);
    (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1))
}

fn allocate(w: u32, h: u32) -> Result<Vec<u8>> {
    let pixels = u64::from(w) * u64::from(h);
    if pixels > MAX_EXPORT_BYTES / 4 {
        return Err(Error::from(E_OUTOFMEMORY));
    }
    let len = pixels as usize * 4;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|_| Error::from(E_OUTOFMEMORY))?;
    bytes.resize(len, 0);
    Ok(bytes)
}

impl Codec {
    pub fn new() -> Result<Self> {
        let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if init != RPC_E_CHANGED_MODE {
            init.ok()?;
        }
        let apartment = Apartment(init.is_ok());
        let factory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }?;
        Ok(Self { factory, _apartment: apartment })
    }

    pub fn open(&self, path: &Path) -> Result<Frame> {
        // Rust's read handle shares deletion. A background decode must not block Recycle Bin or rename.
        let mut file = File::open(path)?;
        let png_tag = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
            let tag = png_orientation(&mut file);
            file.rewind()?;
            tag
        } else {
            None
        };
        let decoder = unsafe {
            self.factory.CreateDecoderFromFileHandle(file.as_raw_handle() as usize, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
        }?;
        self.frame(decoder, file, png_tag, path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ico")))
    }

    // The Explorer worker receives bytes from a Shell stream. Its memory stream
    // owns a copy that stays valid until CopyPixels and the decoder have finished.
    #[allow(dead_code)]
    pub fn open_bytes(&self, bytes: &[u8]) -> Result<Frame<windows::Win32::System::Com::IStream>> {
        let stream = unsafe { windows::Win32::UI::Shell::SHCreateMemStream(Some(bytes)) }.ok_or_else(|| Error::from(E_OUTOFMEMORY))?;
        let decoder = unsafe { self.factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand) }?;
        self.frame(decoder, stream, png_orientation(&mut std::io::Cursor::new(bytes)), bytes.starts_with(&[0, 0, 1, 0]))
    }

    fn frame<B>(&self, decoder: IWICBitmapDecoder, file: B, png_tag: Option<u16>, ico: bool) -> Result<Frame<B>> {
        let mut frame = unsafe { decoder.GetFrame(0) }?;
        let mut raw_size = (0, 0);
        unsafe { frame.GetSize(&mut raw_size.0, &mut raw_size.1) }?;
        // An ICO usually starts with its 16-pixel icon. Use its largest embedded frame.
        if ico {
            let frames = unsafe { decoder.GetFrameCount() }?;
            for i in 1..frames {
                let next = unsafe { decoder.GetFrame(i) }?;
                let mut n = (0, 0);
                unsafe { next.GetSize(&mut n.0, &mut n.1) }?;
                if u64::from(n.0) * u64::from(n.1) > u64::from(raw_size.0) * u64::from(raw_size.1) {
                    frame = next;
                    raw_size = n;
                }
            }
        }
        if raw_size.0 == 0 || raw_size.1 == 0 || raw_size.0 > i32::MAX as u32 || raw_size.1 > i32::MAX as u32 {
            return Err(Error::from(E_INVALIDARG));
        }
        let orientation = unsafe { frame.GetMetadataQueryReader() }
            .ok()
            .and_then(|reader| {
                [w!("/app1/ifd/{ushort=274}"), w!("/ifd/{ushort=274}"), w!("/eXIf/ifd/{ushort=274}"), w!("/xmp/tiff:Orientation")]
                    .into_iter()
                    .find_map(|name| {
                        let mut value = PROPVARIANT::default();
                        let tag = unsafe { reader.GetMetadataByName(name, &mut value) }.ok().and_then(|_| orientation_tag(&value));
                        unsafe {
                            let _ = PropVariantClear(&mut value);
                        }
                        tag.filter(|tag| (1..=8).contains(tag))
                    })
            })
            .or(png_tag)
            .unwrap_or(1);
        Ok(Frame { frame, file, raw_size, orientation: Orientation::exif(orientation) })
    }

    fn bgra(&self, source: &IWICBitmapSource) -> Result<IWICBitmapSource> {
        if unsafe { source.GetPixelFormat() }? == GUID_WICPixelFormat32bppBGRA {
            return Ok(source.clone());
        }
        let converter = unsafe { self.factory.CreateFormatConverter() }?;
        unsafe {
            converter.Initialize(source, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0., WICBitmapPaletteTypeCustom)
        }?;
        converter.cast()
    }

    pub fn decode(&self, frame: &Frame<impl Sized>, region: Option<Region>, max: Option<(u32, u32)>, turns: u8) -> Result<Pixels> {
        let orientation = frame.orientation.turn(turns);
        let full = orientation.size(frame.raw_size);
        let region = region.unwrap_or(Region { x: 0, y: 0, width: full.0, height: full.1 });
        if !region.fits(full) {
            return Err(Error::from(E_INVALIDARG));
        }
        let output = max.map_or((region.width, region.height), |m| fit((region.width, region.height), m));
        // JPEG's WIC frame can natively downsample during decode when the scaler is first.
        // Crop before rotation so zooming on a poster need not transpose its entire bitmap.
        let mut source: IWICBitmapSource = frame.frame.cast()?;
        let raw = orientation.source_rect(region, frame.raw_size);
        if (raw.Width as u32, raw.Height as u32) != frame.raw_size {
            let clip = unsafe { self.factory.CreateBitmapClipper() }?;
            unsafe { clip.Initialize(&source, &raw) }?;
            source = clip.cast()?;
        }
        let target = orientation.size(output);
        if target != (raw.Width as u32, raw.Height as u32) {
            let scaler = unsafe { self.factory.CreateBitmapScaler() }?;
            unsafe { scaler.Initialize(&source, target.0, target.1, WICBitmapInterpolationModeFant) }?;
            source = scaler.cast()?;
        }
        let mut bytes = allocate(output.0, output.1)?;
        if orientation.turns != 0 || orientation.mirror {
            // A WIC rotator reads its input in strips. Cache the scaled crop once so
            // those reads cannot repeatedly decompress the underlying JPEG.
            source = unsafe { self.factory.CreateBitmapFromSource(&self.bgra(&source)?, WICBitmapCacheOnLoad) }?.cast()?;
        }
        let rotation = [WICBitmapTransformRotate0, WICBitmapTransformRotate90, WICBitmapTransformRotate180, WICBitmapTransformRotate270]
            [orientation.turns as usize];
        for op in [rotation, if orientation.mirror { WICBitmapTransformFlipHorizontal } else { WICBitmapTransformRotate0 }] {
            if op != WICBitmapTransformRotate0 {
                let rotated = unsafe { self.factory.CreateBitmapFlipRotator() }?;
                unsafe { rotated.Initialize(&source, op) }?;
                source = rotated.cast()?;
            }
        }
        unsafe { self.bgra(&source)?.CopyPixels(std::ptr::null(), output.0 * 4, &mut bytes) }?;
        Ok(Pixels { width: output.0, height: output.1, bytes })
    }

    /// A single background backing store, in camera order. Keeping orientation lazy avoids
    /// transposing a 50 MP image. Closing it cancels the decode between scanline batches.
    pub fn native(&self, frame: &Frame, current: impl Fn() -> bool) -> Result<Pixels> {
        let (w, h) = frame.raw_size;
        let source = self.bgra(&frame.frame.cast()?)?;
        let mut bytes = allocate(w, h)?;
        let stride = w as usize * 4;
        let batch = (1024 * 1024 / stride).clamp(1, 256);
        for (i, chunk) in bytes.chunks_mut(stride * batch).enumerate() {
            if !current() {
                return Err(Error::from(E_ABORT));
            }
            let rect = WICRect { X: 0, Y: (i * batch) as i32, Width: w as i32, Height: (chunk.len() / stride) as i32 };
            unsafe { source.CopyPixels(&rect, stride as u32, chunk) }?;
        }
        Ok(Pixels { width: w, height: h, bytes })
    }
}

fn orientation_tag(value: &PROPVARIANT) -> Option<u16> {
    // EXIF specifies an unsigned short. XMP represents the same tag as one digit.
    unsafe {
        let v = &*value.Anonymous.Anonymous;
        match v.vt {
            VT_UI2 => Some(v.Anonymous.uiVal),
            VT_UI4 => u16::try_from(v.Anonymous.ulVal).ok(),
            VT_LPWSTR if !v.Anonymous.pwszVal.is_null() => {
                let p = v.Anonymous.pwszVal.0;
                let digit = *p;
                (digit >= u16::from(b'1') && digit <= u16::from(b'8') && *p.add(1) == 0).then(|| digit - u16::from(b'0'))
            }
            _ => None,
        }
    }
}

/// Older versions of the WIC PNG reader leave the standard eXIf chunk opaque. Inspect
/// only its TIFF orientation tag. Pixel data always stays in the Windows codec.
fn png_orientation(file: &mut (impl std::io::Read + Seek)) -> Option<u16> {
    use std::io::{BufReader, Read, Seek, SeekFrom};
    let mut r = BufReader::new(file);
    let mut header = [0; 8];
    r.read_exact(&mut header).ok()?;
    if &header != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    loop {
        r.read_exact(&mut header).ok()?;
        let len = u32::from_be_bytes(header[..4].try_into().ok()?);
        if &header[4..] == b"IEND" {
            return None;
        }
        if &header[4..] != b"eXIf" {
            r.seek_relative(i64::from(len) + 4).ok()?;
            continue;
        }
        if len < 8 {
            return None;
        }
        let start = r.stream_position().ok()?;
        r.read_exact(&mut header).ok()?;
        let little = match &header[..2] {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        let u16_at = |p: &[u8]| if little { u16::from_le_bytes([p[0], p[1]]) } else { u16::from_be_bytes([p[0], p[1]]) };
        let u32_at =
            |p: &[u8]| if little { u32::from_le_bytes([p[0], p[1], p[2], p[3]]) } else { u32::from_be_bytes([p[0], p[1], p[2], p[3]]) };
        if u16_at(&header[2..]) != 42 {
            return None;
        }
        let offset = u32_at(&header[4..]);
        if offset < 8 || offset > len - 2 {
            return None;
        }
        r.seek(SeekFrom::Start(start + u64::from(offset))).ok()?;
        let mut count = [0; 2];
        r.read_exact(&mut count).ok()?;
        let n = u32::from(u16_at(&count));
        if n > (len - offset - 2) / 12 {
            return None;
        }
        let mut entry = [0; 12];
        for _ in 0..n {
            r.read_exact(&mut entry).ok()?;
            if u16_at(&entry) == 274 && u16_at(&entry[2..]) == 3 && u32_at(&entry[4..]) == 1 {
                let tag = u16_at(&entry[8..]);
                return (1..=8).contains(&tag).then_some(tag);
            }
        }
        return None;
    }
}

pub(super) fn message(path: &Path, error: Error) -> String {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    if matches!(error.code(), WINCODEC_ERR_COMPONENTNOTFOUND | WINCODEC_ERR_UNKNOWNIMAGEFORMAT) {
        if ["heic", "heif", "avif", "webp"].iter().any(|e| extension.eq_ignore_ascii_case(e)) {
            return format!(
                "Windows couldn't decode this {} image. Install its Windows image extension if it is missing.",
                extension.to_ascii_uppercase()
            );
        }
    }
    if error.code() == E_OUTOFMEMORY {
        return "This image is too large for that operation.".into();
    }
    format!("Windows couldn't open this image. {}", error.message())
}
