//! Plain-text access to the Windows clipboard.

use std::time::Duration;
use windows::core::w;
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;

const CF_UNICODETEXT: u32 = 13;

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
pub fn is_private() -> bool {
    unsafe {
        let id = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        IsClipboardFormatAvailable(id).is_ok()
    }
}

pub fn get(hwnd: HWND) -> Option<String> {
    unsafe {
        IsClipboardFormatAvailable(CF_UNICODETEXT).ok()?;
        let _open = Open::new(hwnd)?;
        let mem = HGLOBAL(GetClipboardData(CF_UNICODETEXT).ok()?.0);
        let p = GlobalLock(mem) as *const u16;
        if p.is_null() {
            return None;
        }
        let text = std::slice::from_raw_parts(p, GlobalSize(mem) / 2);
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
        if p.is_null() {
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
        let _ = GlobalUnlock(mem);
        let _ = EmptyClipboard();
        SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))).is_ok()
    }
}
