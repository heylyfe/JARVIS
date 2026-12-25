use std::fmt;

pub const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_IMAGE_DIMENSION: u32 = 4096;
pub const MAX_IMAGE_PIXELS: u64 = 1024 * 1024;
const BMP_FILE_HEADER: usize = 14;
const BITMAP_INFO_HEADER: usize = 40;
const BI_RGB: u32 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    Png,
    Bitmap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardImage {
    kind: ImageKind,
    bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageError {
    TooLarge,
    InvalidPng,
    InvalidDib(&'static str),
    InvalidDimensions,
    SizeOverflow,
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => f.write_str("clipboard image exceeds the 16 MiB limit"),
            Self::InvalidPng => f.write_str("clipboard PNG has an invalid header or dimensions"),
            Self::InvalidDib(message) => write!(f, "clipboard DIB is invalid: {message}"),
            Self::InvalidDimensions => {
                f.write_str("clipboard image dimensions or pixel data are invalid")
            }
            Self::SizeOverflow => f.write_str("clipboard image is too large to encode"),
        }
    }
}

impl std::error::Error for ImageError {}

impl ClipboardImage {
    pub fn from_png(bytes: &[u8]) -> Result<Self, ImageError> {
        validate_len(bytes.len())?;
        if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
            return Err(ImageError::InvalidPng);
        }
        let width = u32::from_be_bytes(bytes[16..20].try_into().expect("four bytes"));
        let height = u32::from_be_bytes(bytes[20..24].try_into().expect("four bytes"));
        validate_dimensions(width, height)?;
        Ok(Self {
            kind: ImageKind::Png,
            bytes: bytes.to_vec(),
        })
    }

    pub fn from_dib(dib: &[u8]) -> Result<Self, ImageError> {
        validate_len(dib.len())?;
        if dib.len() < BITMAP_INFO_HEADER {
            return Err(ImageError::InvalidDib("header is truncated"));
        }
        let header_size = read_u32(dib, 0)? as usize;
        if header_size < BITMAP_INFO_HEADER || header_size > dib.len() {
            return Err(ImageError::InvalidDib("header size is invalid"));
        }
        let width = read_i32(dib, 4)?;
        let height = read_i32(dib, 8)?;
        let planes = read_u16(dib, 12)?;
        let bit_count = read_u16(dib, 14)?;
        let compression = read_u32(dib, 16)?;
        let colors_used = read_u32(dib, 32)?;
        if width <= 0 || height == 0 || height == i32::MIN {
            return Err(ImageError::InvalidDib("dimensions are invalid"));
        }
        if planes != 1 || !matches!(bit_count, 24 | 32) || compression != BI_RGB {
            return Err(ImageError::InvalidDib(
                "only uncompressed 24-bit and 32-bit images are supported",
            ));
        }
        if colors_used != 0 {
            return Err(ImageError::InvalidDib("color palettes are not supported"));
        }
        let width = width as u32;
        let height = height.unsigned_abs();
        validate_dimensions(width, height)?;
        let row_bytes = (width as usize)
            .checked_mul(bit_count as usize)
            .and_then(|bits| bits.checked_add(31))
            .map(|bits| bits / 32 * 4)
            .ok_or(ImageError::SizeOverflow)?;
        let pixel_bytes = row_bytes
            .checked_mul(height as usize)
            .ok_or(ImageError::SizeOverflow)?;
        let pixel_end = header_size
            .checked_add(pixel_bytes)
            .ok_or(ImageError::SizeOverflow)?;
        if pixel_end > dib.len() {
            return Err(ImageError::InvalidDib("pixel data is truncated"));
        }
        let file_len = BMP_FILE_HEADER
            .checked_add(dib.len())
            .ok_or(ImageError::SizeOverflow)?;
        validate_len(file_len)?;
        let file_size = u32::try_from(file_len).map_err(|_| ImageError::SizeOverflow)?;
        let pixel_offset =
            u32::try_from(BMP_FILE_HEADER + header_size).map_err(|_| ImageError::SizeOverflow)?;
        let mut bytes = Vec::with_capacity(file_len);
        bytes.extend_from_slice(b"BM");
        push_u32(&mut bytes, file_size);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, pixel_offset);
        bytes.extend_from_slice(dib);
        Ok(Self {
            kind: ImageKind::Bitmap,
            bytes,
        })
    }

    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Self, ImageError> {
        validate_dimensions(width, height)?;
        let pixel_bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(ImageError::SizeOverflow)?;
        if rgba.len() != pixel_bytes {
            return Err(ImageError::InvalidDimensions);
        }
        validate_len(pixel_bytes)?;
        let file_len = BMP_FILE_HEADER
            .checked_add(BITMAP_INFO_HEADER)
            .and_then(|header| header.checked_add(pixel_bytes))
            .ok_or(ImageError::SizeOverflow)?;
        let file_size = u32::try_from(file_len).map_err(|_| ImageError::SizeOverflow)?;
        let pixel_bytes_u32 = u32::try_from(pixel_bytes).map_err(|_| ImageError::SizeOverflow)?;
        let width_i32 = i32::try_from(width).map_err(|_| ImageError::InvalidDimensions)?;
        let height_i32 = i32::try_from(height).map_err(|_| ImageError::InvalidDimensions)?;
        let mut bytes = Vec::with_capacity(file_len);
        bytes.extend_from_slice(b"BM");
        push_u32(&mut bytes, file_size);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, (BMP_FILE_HEADER + BITMAP_INFO_HEADER) as u32);
        push_u32(&mut bytes, BITMAP_INFO_HEADER as u32);
        push_i32(&mut bytes, width_i32);
        push_i32(&mut bytes, height_i32);
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&32u16.to_le_bytes());
        push_u32(&mut bytes, BI_RGB);
        push_u32(&mut bytes, pixel_bytes_u32);
        push_i32(&mut bytes, 2835);
        push_i32(&mut bytes, 2835);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0);
        for y in (0..height as usize).rev() {
            for x in 0..width as usize {
                let offset = (y * width as usize + x) * 4;
                bytes.extend_from_slice(&[
                    rgba[offset + 2],
                    rgba[offset + 1],
                    rgba[offset],
                    rgba[offset + 3],
                ]);
            }
        }
        debug_assert_eq!(bytes.len(), file_len);
        debug_assert_eq!(file_size as usize, file_len);
        Ok(Self {
            kind: ImageKind::Bitmap,
            bytes,
        })
    }

    pub fn kind(&self) -> ImageKind {
        self.kind
    }

    pub fn extension(&self) -> &'static str {
        match self.kind {
            ImageKind::Png => "png",
            ImageKind::Bitmap => "bmp",
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

fn validate_len(len: usize) -> Result<(), ImageError> {
    if len == 0 || len > MAX_IMAGE_BYTES {
        Err(ImageError::TooLarge)
    } else {
        Ok(())
    }
}

fn validate_dimensions(width: u32, height: u32) -> Result<(), ImageError> {
    if width == 0
        || height == 0
        || width > MAX_IMAGE_DIMENSION
        || height > MAX_IMAGE_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS
    {
        return Err(ImageError::InvalidDimensions);
    }
    Ok(())
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, ImageError> {
    let raw = bytes
        .get(offset..offset + 2)
        .ok_or(ImageError::InvalidDib("header is truncated"))?;
    Ok(u16::from_le_bytes([raw[0], raw[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, ImageError> {
    let raw = bytes
        .get(offset..offset + 4)
        .ok_or(ImageError::InvalidDib("header is truncated"))?;
    Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

fn read_i32(bytes: &[u8], offset: usize) -> Result<i32, ImageError> {
    Ok(read_u32(bytes, offset)? as i32)
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_i32(bytes: &mut Vec<u8>, value: i32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

#[cfg(windows)]
pub fn read_clipboard_image() -> Result<Option<ClipboardImage>, String> {
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::time::Duration;

    type Handle = *mut c_void;
    const CF_BITMAP: u32 = 2;
    const CF_DIB: u32 = 8;

    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(owner: Handle) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(format: u32) -> Handle;
        fn IsClipboardFormatAvailable(format: u32) -> i32;
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalLock(memory: Handle) -> *mut c_void;
        fn GlobalUnlock(memory: Handle) -> i32;
        fn GlobalSize(memory: Handle) -> usize;
        fn GetLastError() -> u32;
    }

    struct ClipboardOpen;
    impl Drop for ClipboardOpen {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }

    struct GlobalLockGuard(Handle);
    impl Drop for GlobalLockGuard {
        fn drop(&mut self) {
            unsafe {
                GlobalUnlock(self.0);
            }
        }
    }

    unsafe fn read_bytes(format: u32) -> Result<Option<Vec<u8>>, String> {
        let memory = GetClipboardData(format);
        if memory.is_null() {
            return Ok(None);
        }
        let size = GlobalSize(memory);
        if size == 0 || size > MAX_IMAGE_BYTES {
            return Err("clipboard image has an invalid or excessive size".to_string());
        }
        let pointer = GlobalLock(memory);
        if pointer.is_null() {
            return Err(format!("GlobalLock failed: {}", GetLastError()));
        }
        let _guard = GlobalLockGuard(memory);
        Ok(Some(
            std::slice::from_raw_parts(pointer.cast::<u8>(), size).to_vec(),
        ))
    }

    let mut opened = false;
    for attempt in 0..5 {
        if unsafe { OpenClipboard(null_mut()) } != 0 {
            opened = true;
            break;
        }
        if attempt < 4 {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    if !opened {
        return Err(format!("OpenClipboard failed: {}", unsafe {
            GetLastError()
        }));
    }
    let _clipboard = ClipboardOpen;
    let png_name: Vec<u16> = "PNG".encode_utf16().chain(Some(0)).collect();
    let png_format = unsafe { RegisterClipboardFormatW(png_name.as_ptr()) };
    if png_format == 0 {
        return Err(format!("RegisterClipboardFormatW failed: {}", unsafe {
            GetLastError()
        }));
    }
    if unsafe { IsClipboardFormatAvailable(png_format) } != 0 {
        if let Some(bytes) = unsafe { read_bytes(png_format) }? {
            return ClipboardImage::from_png(&bytes)
                .map(Some)
                .map_err(|error| error.to_string());
        }
    }
    if unsafe { IsClipboardFormatAvailable(CF_DIB) } != 0 {
        if let Some(bytes) = unsafe { read_bytes(CF_DIB) }? {
            return ClipboardImage::from_dib(&bytes)
                .map(Some)
                .map_err(|error| error.to_string());
        }
    }
    if unsafe { IsClipboardFormatAvailable(CF_BITMAP) } != 0 {
        return Err("bitmap-only clipboard data is unsupported; copy as PNG or DIB".to_string());
    }
    Ok(None)
}

#[cfg(not(windows))]
pub fn read_clipboard_image() -> Result<Option<ClipboardImage>, String> {
    Err("clipboard image capture is only available on Windows".to_string())
}
