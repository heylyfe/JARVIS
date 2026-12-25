//! Reads a photo with Windows' own decoder, cropped the way Windows' "Fill"
//! crops a wallpaper.
#![allow(unsafe_code)]

use std::path::Path;
use windows::core::{Result, HSTRING};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging as wic;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

fn factory() -> Result<wic::IWICImagingFactory> {
    unsafe { CoCreateInstance(&wic::CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

/// `width` by `height` pixels of `0x00RRGGBB`, top row first.
pub fn read(path: &Path, width: u32, height: u32) -> Result<Vec<u32>> {
    let factory = factory()?;
    let when = wic::WICDecodeMetadataCacheOnDemand;
    let file = HSTRING::from(path);
    let photo = unsafe { factory.CreateDecoderFromFilename(&file, None, GENERIC_READ, when)? };
    cropped(&factory, &photo, width, height)
}

/// The same for a picture that is in memory already.
pub fn read_bytes(photo: &[u8], width: u32, height: u32) -> Result<Vec<u32>> {
    let factory = factory()?;
    let when = wic::WICDecodeMetadataCacheOnDemand;
    // The stream reads `photo` itself, which outlives everything in here.
    let photo = unsafe {
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(photo)?;
        factory.CreateDecoderFromStream(&stream, std::ptr::null(), when)?
    };
    cropped(&factory, &photo, width, height)
}

fn cropped(
    factory: &wic::IWICImagingFactory,
    photo: &wic::IWICBitmapDecoder,
    width: u32,
    height: u32,
) -> Result<Vec<u32>> {
    let mut bytes = vec![0u8; (width * height * 4) as usize];
    unsafe {
        let photo = photo.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        photo.GetSize(&mut w, &mut h)?;
        // The smallest size that still covers everything.
        let scale = f64::max(
            f64::from(width) / f64::from(w),
            f64::from(height) / f64::from(h),
        );
        let fit = |size: u32, least: u32| ((f64::from(size) * scale).round() as u32).max(least);
        let (w, h) = (fit(w, width), fit(h, height));
        let small = factory.CreateBitmapScaler()?;
        small.Initialize(&photo, w, h, wic::WICBitmapInterpolationModeFant)?;
        let colors = factory.CreateFormatConverter()?;
        colors.Initialize(
            &small,
            &wic::GUID_WICPixelFormat32bppBGR,
            wic::WICBitmapDitherTypeNone,
            None,
            0.0,
            wic::WICBitmapPaletteTypeCustom,
        )?;
        let middle = wic::WICRect {
            X: ((w - width) / 2) as i32,
            Y: ((h - height) / 2) as i32,
            Width: width as i32,
            Height: height as i32,
        };
        colors.CopyPixels(&middle, width * 4, &mut bytes)?;
    }
    let pixels = bytes.chunks_exact(4);
    Ok(pixels
        .map(|p| u32::from_be_bytes([0, p[2], p[1], p[0]]))
        .collect())
}

/// A picture that keeps what is see-through: `side` by `side` pixels of
/// `0xAARRGGBB`, with the colours already multiplied by A. All of it shows, in
/// the middle.
pub fn read_icon(photo: &[u8], side: u32) -> Result<Vec<u32>> {
    let factory = factory()?;
    let mut icon = vec![0; (side * side) as usize];
    unsafe {
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(photo)?;
        let when = wic::WICDecodeMetadataCacheOnDemand;
        let photo = factory.CreateDecoderFromStream(&stream, std::ptr::null(), when)?;
        let photo = photo.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        photo.GetSize(&mut w, &mut h)?;
        let scale = f64::from(side) / f64::from(w.max(h).max(1));
        let fit = |size: u32| ((f64::from(size) * scale).round() as u32).clamp(1, side);
        let (w, h) = (fit(w), fit(h));
        // Colours first: scaled before, clear pixels would darken the edges.
        let colors = factory.CreateFormatConverter()?;
        colors.Initialize(
            &photo,
            &wic::GUID_WICPixelFormat32bppPBGRA,
            wic::WICBitmapDitherTypeNone,
            None,
            0.0,
            wic::WICBitmapPaletteTypeCustom,
        )?;
        let small = factory.CreateBitmapScaler()?;
        small.Initialize(&colors, w, h, wic::WICBitmapInterpolationModeFant)?;
        let mut bytes = vec![0u8; (w * h * 4) as usize];
        small.CopyPixels(std::ptr::null(), w * 4, &mut bytes)?;
        let (left, top) = ((side - w) / 2, (side - h) / 2);
        for (row, line) in (top..).zip(bytes.chunks_exact(w as usize * 4)) {
            let start = (row * side + left) as usize;
            for (to, p) in icon[start..].iter_mut().zip(line.chunks_exact(4)) {
                *to = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
            }
        }
    }
    Ok(icon)
}
