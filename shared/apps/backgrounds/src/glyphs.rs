#![allow(unsafe_code)]

use crate::rose::Glyphs;
use design_tokens::ui::fonts;
use design_tokens::ui::win32::wide;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi as gdi;

/// Draws the letters with Windows' own fixed-width font, `height` pixels high.
pub fn make(height: usize) -> Glyphs {
    let width = height.div_ceil(2);
    let face = wide(fonts::MONO);
    let mut masks = Vec::new();
    unsafe {
        let hdc = gdi::CreateCompatibleDC(null_mut());
        let mut info: gdi::BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<gdi::BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width as i32;
        info.bmiHeader.biHeight = -(height as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let bitmap =
            gdi::CreateDIBSection(hdc, &info, gdi::DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let font = gdi::CreateFontW(
            height as i32,
            width as i32,
            0,
            0,
            gdi::FW_BOLD as i32,
            0,
            0,
            0,
            gdi::DEFAULT_CHARSET as u32,
            gdi::OUT_DEFAULT_PRECIS as u32,
            gdi::CLIP_DEFAULT_PRECIS as u32,
            gdi::ANTIALIASED_QUALITY as u32,
            (gdi::FIXED_PITCH | gdi::FF_MODERN) as u32,
            face.as_ptr(),
        );
        let old = (gdi::SelectObject(hdc, bitmap), gdi::SelectObject(hdc, font));
        gdi::SetTextColor(hdc, 0xFF_FFFF);
        gdi::SetBkMode(hdc, gdi::TRANSPARENT as i32);
        for letter in 32..127u16 {
            if bits.is_null() {
                // Out of memory: the shades behind the letters still show the rose.
                masks.push(vec![0; width * height]);
                continue;
            }
            gdi::PatBlt(hdc, 0, 0, width as i32, height as i32, gdi::BLACKNESS);
            gdi::TextOutW(hdc, 0, 0, &letter, 1);
            gdi::GdiFlush();
            let pixels = std::slice::from_raw_parts(bits.cast::<u32>(), width * height);
            masks.push(pixels.iter().map(|pixel| (pixel >> 8) as u8).collect());
        }
        gdi::SelectObject(hdc, old.0);
        gdi::SelectObject(hdc, old.1);
        gdi::DeleteObject(font);
        gdi::DeleteObject(bitmap);
        gdi::DeleteDC(hdc);
    }
    Glyphs {
        width,
        height,
        masks,
    }
}
