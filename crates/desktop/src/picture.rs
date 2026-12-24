//! User-initiated preview and clipboard image conversion. Work from bounded
//! bytes in memory. Opening a preview never changes or authorizes a request.
use h_call::store::{Error, Result};
use iced_wgpu::core::image::Handle;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::io::Cursor;

const RAW: usize = 96 * 1024 * 1024;
const FILE: usize = 16 * 1024 * 1024;
const LIMIT: u32 = 8192;
const INVALID: Error = Error::Invalid("Cannot read this image");
const LARGE: Error = Error::Invalid("Image too large to preview or paste");

fn load(mut reader: impl ImageDecoder) -> Result<DynamicImage> {
    let (w, h) = reader.dimensions();
    if w == 0
        || h == 0
        || w.max(h) > LIMIT
        || reader.total_bytes() > RAW as u64
        || u64::from(w) * u64::from(h) * 4 > RAW as u64
    {
        return Err(LARGE);
    }
    let orientation = reader.orientation().ok();
    let mut image = DynamicImage::from_decoder(reader).map_err(|_| INVALID)?;
    if let Some(hint) = orientation {
        image.apply_orientation(hint)
    }
    Ok(image)
}

fn decode(data: &[u8], dib: bool) -> Result<DynamicImage> {
    if data.is_empty() || data.len() > if dib { RAW } else { FILE } {
        return Err(LARGE);
    }
    if dib {
        load(
            image::codecs::bmp::BmpDecoder::new_without_file_header(Cursor::new(data))
                .map_err(|_| INVALID)?,
        )
    } else {
        let mut reader = ImageReader::new(Cursor::new(data))
            .with_guessed_format()
            .map_err(|_| INVALID)?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(LIMIT);
        limits.max_image_height = Some(LIMIT);
        limits.max_alloc = Some(RAW as u64);
        reader.limits(limits);
        load(reader.into_decoder().map_err(|_| INVALID)?)
    }
}
pub fn preview(data: &[u8]) -> Result<(Handle, u32, u32)> {
    let image = decode(data, false)?;
    let (w, h) = (image.width(), image.height());
    let pixels = if w.max(h) > 1280 {
        image.thumbnail(1280, 1280)
    } else {
        image
    }
    .into_rgba8();
    Ok((
        Handle::from_rgba(pixels.width(), pixels.height(), pixels.into_raw()),
        w,
        h,
    ))
}
fn png(data: &[u8], dib: bool) -> Result<Vec<u8>> {
    let image = decode(data, dib)?;
    let mut target = Cursor::new(vec![]);
    image
        .write_to(&mut target, ImageFormat::Png)
        .map_err(|_| INVALID)?;
    if target.position() > FILE as u64 {
        return Err(Error::Invalid("Clipboard image exceeds 16 MiB"));
    }
    Ok(target.into_inner())
}

#[cfg(windows)]
pub fn sequence() -> Option<u32> {
    clipboard_win::raw::seq_num().map(|n| n.get())
}
#[cfg(windows)]
pub fn pasted(sequence_number: u32) -> Result<Vec<u8>> {
    use clipboard_win::{Clipboard, formats, raw};
    let (data, dib) = {
        let _open = Clipboard::new_attempts(3).map_err(|_| Error::Invalid("Clipboard busy"))?;
        if sequence() != Some(sequence_number) {
            return Err(Error::Invalid("Clipboard changed. Paste again."));
        }
        let registered = raw::register_format("PNG")
            .map(|n| n.get())
            .filter(|&f| raw::is_format_avail(f));
        let format = registered.unwrap_or(formats::CF_DIB);
        if !raw::is_format_avail(format) {
            return Err(Error::Invalid("Copy text or an image to paste"));
        }
        let n = raw::size(format).ok_or(INVALID)?.get();
        if n > if registered.is_some() { FILE } else { RAW } {
            return Err(LARGE);
        }
        let mut data = vec![0u8; n];
        let size = raw::get(format, &mut data).map_err(|_| INVALID)?;
        data.truncate(size);
        (data, registered.is_none())
    };
    png(&data, dib)
}
#[cfg(not(windows))]
pub fn sequence() -> Option<u32> {
    None
}
#[cfg(not(windows))]
pub fn pasted(_: u32) -> Result<Vec<u8>> {
    Err(Error::Invalid("Use Attach for images"))
}

#[test]
fn dib_to_png_keeps_dimensions_and_pixels_without_accessing_the_clipboard() {
    let mut dib = vec![0; 40 + 8];
    dib[..4].copy_from_slice(&40u32.to_le_bytes());
    dib[4..8].copy_from_slice(&2u32.to_le_bytes());
    dib[8..12].copy_from_slice(&1u32.to_le_bytes());
    dib[12] = 1;
    dib[14] = 24;
    dib[40..46].copy_from_slice(&[3, 2, 1, 6, 5, 4]);
    let bytes = png(&dib, true).unwrap();
    assert_eq!(
        decode(&bytes, false).unwrap().into_rgb8().into_raw(),
        [1, 2, 3, 4, 5, 6]
    );
    let (_, w, h) = preview(&bytes).unwrap();
    assert_eq!((w, h), (2, 1));
    dib[4..8].copy_from_slice(&10000u32.to_le_bytes());
    assert!(png(&dib, true).is_err());
    assert!(preview(b"not an image").is_err());
}
