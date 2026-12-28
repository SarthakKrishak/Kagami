//! The PC's microphone, for talking on the phone's calls. Windows' own voice processing takes the sound of the
//! PC's speakers out again, so that the other side doesn't hear itself. Nothing is recorded or kept.

use crate::audio::Event;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{w, Error, IUnknown, Interface, Result, GUID, HRESULT};
use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;

pub const RATE: u32 = 16_000;
/// 20 ms, the size of one message to the phone.
const FRAME: usize = RATE as usize / 50 * 2;

const FORMAT: WAVEFORMATEX = WAVEFORMATEX {
    wFormatTag: WAVE_FORMAT_PCM as u16,
    nChannels: 1,
    nSamplesPerSec: RATE,
    nAvgBytesPerSec: RATE * 2,
    nBlockAlign: 2,
    wBitsPerSample: 16,
    cbSize: 0,
};

/// Listens until `stop` is set. `send` gets 20 ms of 16-bit sound at a time, which is silence while `muted` is set.
pub fn start(
    stop: Arc<AtomicBool>,
    muted: Arc<AtomicBool>,
    send: impl FnMut(Vec<u8>) + Send + 'static,
    failed: impl FnOnce(&'static str) + Send + 'static,
) {
    let mic = Mic { stop, muted, send, waiting: Vec::new() };
    let _ = std::thread::Builder::new().name("microphone".into()).stack_size(512 << 10).spawn(move || mic.run(failed));
}

struct Mic<F> {
    stop: Arc<AtomicBool>,
    muted: Arc<AtomicBool>,
    send: F,
    waiting: Vec<u8>,
}

impl<F: FnMut(Vec<u8>)> Mic<F> {
    fn run(mut self, failed: impl FnOnce(&'static str)) {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let mut task = 0;
            let _ = AvSetMmThreadCharacteristicsW(w!("Audio"), &mut task);
        }
        // A microphone can also go away in the middle of a call; then the next one takes over.
        let mut tries = 0;
        while !self.over() {
            let begin = Instant::now();
            let mut result = unsafe { self.without_echo() };
            if let (Err(e), false) = (&result, self.over()) {
                crate::log!("microphone without echo: {e}");
                result = unsafe { self.plain() };
            }
            let (Err(e), false) = (result, self.over()) else { break };
            crate::log!("microphone: {e}");
            tries = if begin.elapsed().as_secs() > 5 { 1 } else { tries + 1 };
            if tries >= 3 {
                failed(match e.code() {
                    E_ACCESSDENIED => "Windows blocks the microphone. Allow it in Settings › Privacy › Microphone.",
                    _ => "This PC has no microphone that works",
                });
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        unsafe { CoUninitialize() };
    }

    fn over(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn take(&mut self, sound: &[u8]) {
        self.waiting.extend(sound);
        while self.waiting.len() >= FRAME {
            let mut frame: Vec<u8> = self.waiting.drain(..FRAME).collect();
            if self.muted.load(Ordering::Relaxed) {
                frame.fill(0);
            }
            (self.send)(frame);
        }
    }

    /// Windows' "Voice Capture DSP": the default microphone, minus what the default speakers play, minus noise.
    unsafe fn without_echo(&mut self) -> Result<()> {
        const VOICE_CAPTURE: GUID = GUID::from_u128(0x745057c7_f353_4f2d_a7ee_58434477730e);
        const MEDIA_OBJECT: GUID = GUID::from_u128(0xd8ad0f58_5494_4102_97c5_ec798e59bcf4);
        const PROPERTY_STORE: GUID = GUID::from_u128(0x886d8eeb_8cf2_4446_8d02_cdba1dbdcf99);
        const SETTINGS: GUID = GUID::from_u128(0x6f52c567_0360_4bd2_9617_ccbf1421c939);
        let object: IUnknown = CoCreateInstance(&VOICE_CAPTURE, None, CLSCTX_INPROC_SERVER)?;

        let settings = Raw::from(&object, &PROPERTY_STORE)?;
        // (number, type, value): one voice with echo removal, opening the devices itself, own choice of the
        // following: reducing noise, and evening out the volume.
        for (number, kind, value) in [(2, VT_I4, 0), (3, VT_BOOL, 0xffff), (5, VT_BOOL, 0xffff), (8, VT_I4, 1), (9, VT_BOOL, 0xffff)] {
            let set: unsafe extern "system" fn(*mut c_void, *const (GUID, u32), *const Value) -> HRESULT = settings.method(6);
            set(settings.0, &(SETTINGS, number), &Value { kind, value, ..Default::default() }).ok()?;
        }

        let dmo = Raw::from(&object, &MEDIA_OBJECT)?;
        let format = MediaType {
            major: GUID::from_u128(0x73647561_0000_0010_8000_00aa00389b71), // audio
            minor: GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71), // PCM
            fixed_size: 1,
            compressed_over_time: 0,
            sample_size: 2,
            format_kind: GUID::from_u128(0x05589f81_c356_11ce_bf01_00aa0055595a),
            unused: std::ptr::null_mut(),
            format_size: size_of::<WAVEFORMATEX>() as u32,
            format: &FORMAT,
        };
        let set_output: unsafe extern "system" fn(*mut c_void, u32, *const MediaType, u32) -> HRESULT = dmo.method(9);
        set_output(dmo.0, 0, &format, 0).ok()?;
        let allocate: unsafe extern "system" fn(*mut c_void) -> HRESULT = dmo.method(18);
        allocate(dmo.0).ok()?;

        let output: unsafe extern "system" fn(*mut c_void, u32, u32, *mut Output, *mut u32) -> HRESULT = dmo.method(22);
        let mut buffer = Buffer { methods: &BUFFER_METHODS, used: 0, bytes: [0; BUFFER] };
        let mut last = Instant::now();
        while !self.over() {
            loop {
                buffer.used = 0;
                let mut out = Output { buffer: &mut buffer, status: 0, time: 0, length: 0 };
                let mut status = 0;
                output(dmo.0, 0, 1, &mut out, &mut status).ok()?;
                let more = out.status & MORE_WAITING != 0;
                if buffer.used > 0 {
                    last = Instant::now();
                    self.take(&buffer.bytes[..buffer.used as usize]);
                }
                if !more {
                    break;
                }
            }
            if last.elapsed() > Duration::from_millis(1500) {
                return Err(Error::new(E_FAIL, "no sound arrives"));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    /// The microphone as it is, for PCs where the above doesn't work.
    unsafe fn plain(&mut self) -> Result<()> {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let client: IAudioClient2 = devices.GetDefaultAudioEndpoint(eCapture, eCommunications)?.Activate(CLSCTX_ALL, None)?;
        // Many PCs then remove echo in the driver.
        let _ = client.SetClientProperties(&AudioClientProperties {
            cbSize: size_of::<AudioClientProperties>() as u32,
            eCategory: AudioCategory_Communications,
            ..Default::default()
        });
        let how = AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, how, 200_000, 0, &FORMAT, None)?;
        let event = Event(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(event.0)?;
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        while !self.over() {
            if WaitForSingleObject(event.0, 2000) != WAIT_OBJECT_0 {
                return Err(Error::new(E_FAIL, "no sound arrives"));
            }
            while capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let size = frames as usize * 2;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    self.take(&vec![0; size]);
                } else {
                    self.take(std::slice::from_raw_parts(data, size));
                }
                capture.ReleaseBuffer(frames)?;
            }
        }
        client.Stop()
    }
}

// ---- What the voice processing needs, which the `windows` crate only has in parts this app doesn't use ----

const VT_I4: u16 = 3;
const VT_BOOL: u16 = 11;
const MORE_WAITING: u32 = 0x0100_0000;
const BUFFER: usize = 6400; // 200 ms

/// PROPVARIANT
#[repr(C)]
#[derive(Default)]
struct Value {
    kind: u16,
    reserved: [u16; 3],
    value: i64,
    more: i64,
}

/// DMO_MEDIA_TYPE
#[repr(C)]
struct MediaType {
    major: GUID,
    minor: GUID,
    fixed_size: i32,
    compressed_over_time: i32,
    sample_size: u32,
    format_kind: GUID,
    unused: *mut c_void,
    format_size: u32,
    format: *const WAVEFORMATEX,
}

/// DMO_OUTPUT_DATA_BUFFER
#[repr(C)]
struct Output {
    buffer: *mut Buffer,
    status: u32,
    time: i64,
    length: i64,
}

/// A COM object of which only the raw method table is known.
struct Raw(*mut c_void);

impl Raw {
    fn from(object: &IUnknown, id: &GUID) -> Result<Raw> {
        let mut found = std::ptr::null_mut();
        unsafe { object.query(id, &mut found) }.ok()?;
        Ok(Raw(found))
    }

    /// The method with this position in the table. `F` has to be its exact type.
    unsafe fn method<F: Copy>(&self, position: usize) -> F {
        assert!(size_of::<F>() == size_of::<usize>());
        let table = *(self.0 as *const *const *const c_void);
        std::mem::transmute_copy(&*table.add(position))
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        unsafe {
            let release: unsafe extern "system" fn(*mut c_void) -> u32 = self.method(2);
            release(self.0);
        }
    }
}

/// An IMediaBuffer that lives as long as the function using it, so it needs no counting of its users.
#[repr(C)]
struct Buffer {
    methods: *const BufferMethods,
    used: u32,
    bytes: [u8; BUFFER],
}

#[repr(C)]
struct BufferMethods {
    query: unsafe extern "system" fn(*mut Buffer, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut Buffer) -> u32,
    release: unsafe extern "system" fn(*mut Buffer) -> u32,
    set_length: unsafe extern "system" fn(*mut Buffer, u32) -> HRESULT,
    max_length: unsafe extern "system" fn(*mut Buffer, *mut u32) -> HRESULT,
    get: unsafe extern "system" fn(*mut Buffer, *mut *mut u8, *mut u32) -> HRESULT,
}

static BUFFER_METHODS: BufferMethods = {
    unsafe extern "system" fn query(this: *mut Buffer, id: *const GUID, out: *mut *mut c_void) -> HRESULT {
        const MEDIA_BUFFER: GUID = GUID::from_u128(0x59eff8b9_938c_4a26_82f2_95cb84cdc837);
        let known = *id == MEDIA_BUFFER || *id == IUnknown::IID;
        *out = if known { this as _ } else { std::ptr::null_mut() };
        if known { HRESULT(0) } else { windows::Win32::Foundation::E_NOINTERFACE }
    }
    unsafe extern "system" fn count(_: *mut Buffer) -> u32 {
        1
    }
    unsafe extern "system" fn set_length(this: *mut Buffer, n: u32) -> HRESULT {
        (*this).used = n.min(BUFFER as u32);
        HRESULT(0)
    }
    unsafe extern "system" fn max_length(_: *mut Buffer, n: *mut u32) -> HRESULT {
        *n = BUFFER as u32;
        HRESULT(0)
    }
    unsafe extern "system" fn get(this: *mut Buffer, bytes: *mut *mut u8, used: *mut u32) -> HRESULT {
        if !bytes.is_null() {
            *bytes = (&raw mut (*this).bytes).cast();
        }
        if !used.is_null() {
            *used = (*this).used;
        }
        HRESULT(0)
    }
    BufferMethods { query, add_ref: count, release: count, set_length, max_length, get }
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Uses the real microphone for a moment and only looks at how loud it is:
    /// `cargo test --lib microphone -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn microphone() {
        for echo_removed in [true, false] {
            let (stop, levels) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(Vec::new())));
            let (stopped, to) = (stop.clone(), levels.clone());
            let listener = std::thread::spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let send = move |f: Vec<u8>| {
                    assert_eq!(f.len(), FRAME);
                    let loudest = f.chunks(2).map(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs()).max();
                    to.lock().unwrap().push(loudest.unwrap());
                };
                let mut mic = Mic { stop: stopped, muted: Arc::default(), send, waiting: Vec::new() };
                if echo_removed { mic.without_echo() } else { mic.plain() }
            });
            std::thread::sleep(Duration::from_millis(1800));
            stop.store(true, Ordering::Relaxed);
            let result = listener.join().unwrap();
            let l = levels.lock().unwrap();
            println!("echo removed: {echo_removed}, {result:?}, {} pieces, loudest {:?}", l.len(), l.iter().max());
            assert!(result.is_ok() && l.len() > 40);
        }
    }
}
