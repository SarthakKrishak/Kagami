//! Text, files and pictures on the Windows clipboard.

use std::path::PathBuf;
use std::time::Duration;
use windows::core::{w, Result};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{HBITMAP, HPALETTE};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, GetHGlobalFromStream};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, STATFLAG_NONAME};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

const CF_BITMAP: u32 = 2;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

struct Open;
impl Open {
    fn new(hwnd: HWND) -> Option<Open> {
        // Another program may be holding the clipboard for a moment.
        for _ in 0..8 {
            if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
                return Some(Open);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Changes every time any program changes the clipboard.
pub fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// Password managers mark what they copy, asking other programs not to pick it up on their own.
pub fn is_private(hwnd: HWND) -> bool {
    let has = |format| unsafe { IsClipboardFormatAvailable(format) }.is_ok();
    unsafe {
        if [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("Clipboard Viewer Ignore")]
            .into_iter()
            .any(|name| has(RegisterClipboardFormatW(name)))
        {
            return true;
        }
        // These two hold a number: 0 means "keep this on this PC".
        [w!("CanUploadToCloudClipboard"), w!("CanIncludeInClipboardHistory")].into_iter().any(|name| {
            let id = RegisterClipboardFormatW(name);
            has(id) && number(hwnd, id) == Some(0)
        })
    }
}

unsafe fn number(hwnd: HWND, format: u32) -> Option<u32> {
    let _open = Open::new(hwnd)?;
    let mem = HGLOBAL(GetClipboardData(format).ok()?.0);
    let p = GlobalLock(mem) as *const u32;
    let n = (!p.is_null() && GlobalSize(mem) >= 4).then(|| p.read_unaligned());
    let _ = GlobalUnlock(mem);
    n
}

/// The phone takes no more text than this, in bytes. Reading twice as much is enough whatever the text holds: every
/// unit gives at least one byte, and only line breaks shrink, from two to one.
const TEXT_MAX: usize = 1 << 18;

/// The copied text, or its beginning if it is huge.
pub fn get(hwnd: HWND) -> Option<String> {
    unsafe {
        IsClipboardFormatAvailable(CF_UNICODETEXT).ok()?;
        let _open = Open::new(hwnd)?;
        let mem = HGLOBAL(GetClipboardData(CF_UNICODETEXT).ok()?.0);
        let p = GlobalLock(mem) as *const u16;
        if p.is_null() {
            return None;
        }
        let text = std::slice::from_raw_parts(p, (GlobalSize(mem) / 2).min(2 * TEXT_MAX));
        let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
        let s = String::from_utf16_lossy(&text[..end]).replace("\r\n", "\n");
        let _ = GlobalUnlock(mem);
        (!s.is_empty()).then_some(s)
    }
}

pub fn set(hwnd: HWND, text: &str) -> bool {
    let wide: Vec<u16> = text.replace("\r\n", "\n").replace('\n', "\r\n").encode_utf16().chain([0]).collect();
    unsafe {
        let Some(_open) = Open::new(hwnd) else { return false };
        let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) else { return false };
        let p = GlobalLock(mem) as *mut u16;
        let done = !p.is_null() && {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            let _ = GlobalUnlock(mem);
            let _ = EmptyClipboard();
            SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))).is_ok()
        };
        if !done {
            let _ = GlobalFree(Some(mem)); // otherwise it belongs to Windows now
        }
        done
    }
}

/// The files in a drop, or in a list of copied files.
pub fn file_list(drop: HDROP) -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    unsafe {
        (0..DragQueryFileW(drop, u32::MAX, None))
            .map(|i| {
                let mut buf = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let n = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                std::ffi::OsString::from_wide(&buf[..n]).into()
            })
            .collect()
    }
}

/// Files copied in Explorer.
pub fn files(hwnd: HWND) -> Vec<PathBuf> {
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP).is_err() {
            return Vec::new();
        }
        let Some(_open) = Open::new(hwnd) else { return Vec::new() };
        GetClipboardData(CF_HDROP).map_or(Vec::new(), |h| file_list(HDROP(h.0)))
    }
}

pub fn has_picture() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_BITMAP) }.is_ok()
}

/// A copied picture, such as a screenshot, as a PNG file.
pub fn picture() -> Option<Vec<u8>> {
    unsafe {
        let _open = Open::new(HWND::default())?;
        let bitmap = HBITMAP(GetClipboardData(CF_BITMAP).ok()?.0);
        png(bitmap).inspect_err(|e| crate::log!("picture from the clipboard: {e}")).ok()
    }
}

unsafe fn png(bitmap: HBITMAP) -> Result<Vec<u8>> {
    let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
    // Many programs leave the transparency at zero, which would make the picture invisible.
    let source = wic.CreateBitmapFromHBITMAP(bitmap, HPALETTE::default(), WICBitmapIgnoreAlpha)?;
    let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
    let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
    encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
    let mut frame = None;
    encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
    let frame = frame.unwrap();
    frame.Initialize(None)?;
    frame.WriteSource(&source, std::ptr::null())?;
    frame.Commit()?;
    encoder.Commit()?;
    let mut info = Default::default();
    stream.Stat(&mut info, STATFLAG_NONAME)?;
    let mem = GetHGlobalFromStream(&stream)?;
    let p = GlobalLock(mem) as *const u8;
    if p.is_null() {
        return Err(windows::core::Error::from_thread());
    }
    let bytes = std::slice::from_raw_parts(p, info.cbSize as usize).to_vec();
    let _ = GlobalUnlock(mem);
    Ok(bytes)
}

/// Decodes a small picture: its pixels as Direct2D wants them, width and height.
pub fn pixels(file: &[u8]) -> Result<(Vec<u8>, u32, u32)> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(file)?;
        let decoder = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let to = wic.CreateFormatConverter()?;
        let how = (&GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom);
        to.Initialize(&decoder.GetFrame(0)?, how.0, how.1, None, 0.0, how.2)?;
        let (mut w, mut h) = (0, 0);
        to.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 || w > 1024 || h > 1024 {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let mut pixels = vec![0; (w * h * 4) as usize];
        to.CopyPixels(std::ptr::null(), w * 4, &mut pixels)?;
        Ok((pixels, w, h))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    #[test]
    fn a_full_screen_fits_the_small_stack_of_a_helper_thread() {
        let work = || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let pixels = vec![0x00FF8000u32; 2560 * 1440];
            let bitmap = CreateBitmap(2560, 1440, 1, 32, Some(pixels.as_ptr() as _));
            let png = png(bitmap).unwrap();
            let _ = DeleteObject(bitmap.into());
            png.len()
        };
        let thread = std::thread::Builder::new().stack_size(256 << 10).spawn(work).unwrap();
        assert!(thread.join().unwrap() > 1000);
    }

    #[test]
    fn a_copied_picture_becomes_a_png() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let pixels = [0x00FF8000u32; 6 * 4]; // transparency 0, as many programs leave it
            let bitmap = CreateBitmap(6, 4, 1, 32, Some(pixels.as_ptr() as _));
            let png = png(bitmap).unwrap();
            let _ = DeleteObject(bitmap.into());
            assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
            assert_eq!(png[16..24], [0, 0, 0, 6, 0, 0, 0, 4], "width and height");
            assert!(png.ends_with(b"IEND\xaeB`\x82"), "complete");
            let (back, w, h) = super::pixels(&png).unwrap();
            assert_eq!((w, h, back.len(), &back[..4]), (6, 4, 96, &[0, 0x80, 0xff, 0xff][..]));
            assert!(super::pixels(b"not a picture").is_err());
        }
    }
}
