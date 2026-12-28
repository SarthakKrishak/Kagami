//! Tells people about new versions and installs them with one click.
//!
//! The website serves `latest.txt` next to `Kagami.exe`. It names the newest version and that
//! file's SHA-256. build.ps1 writes both.

use crate::session::{Event, Mailbox};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::{fs, thread, time::Duration};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};

const MAX_DOWNLOAD: usize = 200 << 20;

/// Held while the program's file is being swapped. Closing waits for it: stopping halfway could leave no file at all.
pub static SWAP: Mutex<()> = Mutex::new(());

/// The website. Tests point this at a server on the same PC.
pub fn site() -> String {
    std::env::var("KAGAMI_SITE").unwrap_or_else(|_| "https://kagamiapp.vercel.app".into())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    sha256: String,
}

/// Where the current update stands. Anything but `None` shows a card.
#[derive(Default)]
pub enum Stage {
    #[default]
    None,
    Offered(Release),
    /// Percent downloaded.
    Installing(u32),
    Failed(String),
}

fn parts(version: &str) -> Option<[u32; 3]> {
    let mut n = version.trim().split('.').map(|p| p.parse().ok());
    let v = [n.next()??, n.next().unwrap_or(Some(0))?, n.next().unwrap_or(Some(0))?];
    n.next().is_none().then_some(v)
}

/// "1.0.0" is shown as "1.0".
pub fn short(version: &str) -> String {
    match parts(version) {
        Some([a, b, 0]) => format!("{a}.{b}"),
        _ => version.into(),
    }
}

pub fn current() -> String {
    short(env!("CARGO_PKG_VERSION"))
}

fn parse(text: &str) -> Option<Release> {
    let field = |name: &str| text.lines().find_map(|l| l.trim().strip_prefix(name)?.strip_prefix('=')).map(str::trim);
    let (version, sha256) = (field("version")?, field("sha256")?.to_ascii_lowercase());
    parts(version)?;
    (sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| Release { version: version.into(), sha256 })
}

fn is_newer(r: &Release) -> bool {
    parts(&r.version) > parts(env!("CARGO_PKG_VERSION"))
}

/// What the website offers right now.
fn latest() -> Result<Option<Release>, String> {
    Ok(parse(&String::from_utf8_lossy(&download(&format!("{}/latest.txt", site()), 4096, |_| {})?)))
}

/// Looks for a newer version in the background. `answer` also reports when there is none.
pub fn check(mail: Mailbox, answer: bool) {
    let _ = thread::Builder::new().name("update-check".into()).spawn(move || {
        match latest() {
            Ok(Some(r)) if is_newer(&r) => {
                crate::log!("version {} is out", r.version);
                mail.post(Event::UpdateFound(r));
            }
            Ok(Some(_)) if answer => mail.post(Event::Toast(format!("Kagami {} is the newest version", current()))),
            Ok(Some(_)) => {}
            Ok(None) => crate::log!("update check: latest.txt makes no sense"),
            Err(e) => {
                crate::log!("update check: {e}");
                if answer {
                    mail.post(Event::Toast(e));
                }
            }
        }
    });
}

/// Downloads the new version and puts it in place of the running file.
pub fn install(release: Release, mail: Mailbox) {
    let _ = thread::Builder::new().name("update".into()).spawn(move || {
        let work = || -> Result<PathBuf, String> {
            // The offer may have been open for hours, and the website may hold a newer version by now.
            let release = latest()?.filter(is_newer).unwrap_or(release);
            let mut last = 0;
            let data = download(&format!("{}/Kagami.exe", site()), MAX_DOWNLOAD, |percent| {
                if percent != last {
                    last = percent;
                    mail.post(Event::UpdateProgress(percent));
                }
            })?;
            if sha256(&data) != release.sha256 {
                return Err("The download arrived damaged, so nothing was changed.".into());
            }
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            replace(&exe, &data).map_err(|e| format!("Kagami can't change its own file ({e})."))?;
            crate::log!("updated to {}", release.version);
            Ok(exe)
        };
        let result = work().inspect_err(|e| crate::log!("updating: {e}"));
        mail.post(Event::Updated(result));
    });
}

fn beside(exe: &Path, ending: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(ending);
    exe.with_file_name(name)
}

/// Windows lets a running program be renamed but not overwritten, so the old file steps aside.
fn replace(exe: &Path, data: &[u8]) -> std::io::Result<()> {
    let _busy = SWAP.lock().unwrap();
    let (new, old) = (beside(exe, ".kagami-new"), beside(exe, ".kagami-old"));
    let _ = fs::remove_file(&old);
    let swap = || {
        fs::write(&new, data)?;
        fs::rename(exe, &old)?;
        fs::rename(&new, exe).inspect_err(|_| _ = fs::rename(&old, exe))
    };
    swap().inspect_err(|_| _ = fs::remove_file(&new))
}

/// Removes the previous version after an update, once it has finished closing.
pub fn clean_up() {
    let Ok(exe) = std::env::current_exe() else { return };
    let _ = fs::remove_file(beside(&exe, ".kagami-new")); // from an update that was cut short
    let old = beside(&exe, ".kagami-old");
    if old.exists() {
        let _ = thread::Builder::new().name("clean-up".into()).spawn(move || {
            for _ in 0..20 {
                if fs::remove_file(&old).is_ok() {
                    return;
                }
                thread::sleep(Duration::from_millis(500));
            }
        });
    }
}

fn sha256(data: &[u8]) -> String {
    let mut out = [0u8; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    if status.is_err() {
        return String::new(); // matches no checksum
    }
    out.iter().map(|b| format!("{b:02x}")).collect()
}

struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> Result<Handle, String> {
        if h.is_null() { Err(windows::core::Error::from_thread().message()) } else { Ok(Handle(h)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// Splits a web address into (encrypted, host, port, path).
fn split(url: &str) -> Option<(bool, &str, u16, &str)> {
    let (secure, rest) = match url.strip_prefix("https://") {
        Some(r) => (true, r),
        None => (false, url.strip_prefix("http://")?),
    };
    let (host, path) = rest.split_at(rest.find('/')?);
    Some(match host.split_once(':') {
        Some((h, p)) => (secure, h, p.parse().ok()?, path),
        None => (secure, host, if secure { 443 } else { 80 }, path),
    })
}

fn download(url: &str, max: usize, mut progress: impl FnMut(u32)) -> Result<Vec<u8>, String> {
    const OFFLINE: &str = "The website can't be reached. Check your internet connection.";
    let (secure, host, port, path) = split(url).ok_or("bad address")?;
    let fail = |e: windows::core::Error| {
        crate::log!("download: {:#010x}", e.code().0);
        OFFLINE.to_string()
    };
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("Kagami"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 15_000);
        let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), port, 0))?;
        let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(fail)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(fail)?;
        let number = |what: u32| {
            let (mut n, mut len) = (0u32, 4u32);
            let to = Some(&mut n as *mut u32 as *mut c_void);
            WinHttpQueryHeaders(request.0, what | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), to, &mut len, std::ptr::null_mut())
                .ok()
                .map(|_| n)
        };
        match number(WINHTTP_QUERY_STATUS_CODE) {
            Some(200) => {}
            other => return Err(format!("The website answered with an error ({}).", other.unwrap_or(0))),
        }
        let total = number(WINHTTP_QUERY_CONTENT_LENGTH).map(|n| n as usize);
        let mut data = Vec::with_capacity(total.unwrap_or(0).min(max));
        let mut chunk = vec![0u8; 64 << 10];
        loop {
            let mut n = 0;
            WinHttpReadData(request.0, chunk.as_mut_ptr() as _, chunk.len() as u32, &mut n).map_err(fail)?;
            if n == 0 {
                break;
            }
            data.extend_from_slice(&chunk[..n as usize]);
            if data.len() > max {
                return Err("The download is larger than expected.".into());
            }
            if let Some(t) = total.filter(|t| *t > 0) {
                progress((data.len() * 100 / t) as u32);
            }
        }
        if total.is_some_and(|t| t != data.len()) {
            return Err(OFFLINE.into());
        }
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert!(parts("1.10") > parts("1.9.9"));
        assert!(parts("1.0.1") > parts("1.0"));
        assert_eq!(parts("1"), parts("1.0.0"));
        for bad in ["", "1.x", "1..2", "1.2.3.4", "-1.0"] {
            assert_eq!(parts(bad), None, "{bad}");
        }
        assert_eq!((short("1.0.0"), short("1.2.3")), ("1.0".into(), "1.2.3".into()));
    }

    #[test]
    fn reads_latest_txt() {
        let sum = "AB".repeat(32);
        let r = parse(&format!("version=1.1.0\r\nsha256={sum}\r\n")).unwrap();
        assert_eq!((r.version.as_str(), r.sha256), ("1.1.0", sum.to_lowercase()));
        assert_eq!(parse("version=1.1.0\nsha256=12\n"), None);
        assert_eq!(parse("<!DOCTYPE html>"), None);
    }

    #[test]
    fn known_checksum() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn addresses() {
        assert_eq!(split("https://a.b/c.txt"), Some((true, "a.b", 443, "/c.txt")));
        assert_eq!(split("http://127.0.0.1:81/x"), Some((false, "127.0.0.1", 81, "/x")));
        assert_eq!(split("ftp://a/b"), None);
    }

    #[test]
    fn swaps_the_file_or_leaves_it_alone() {
        let dir = std::env::temp_dir().join(format!("kagami-update-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Kagami (1).exe");
        fs::write(&exe, b"old").unwrap();
        replace(&exe, b"new").unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        assert_eq!(fs::read(beside(&exe, ".kagami-old")).unwrap(), b"old");
        assert!(!beside(&exe, ".kagami-new").exists());
        // The program is gone: nothing may be put in its place.
        fs::remove_file(&exe).unwrap();
        assert!(replace(&exe, b"newer").is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "no stray files");
        fs::remove_dir_all(&dir).unwrap();
    }
}
