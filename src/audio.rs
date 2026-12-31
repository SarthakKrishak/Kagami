//! Plays the phone's sound, and the voices on its calls. The phone sends plain 48 kHz PCM, so nothing needs decoding.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, Result};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;

const RATE: u32 = 48_000;
/// The phone delivers blocks of 1024 frames (21 ms), so about two blocks are kept in hand.
const TARGET: f32 = 2200.0;
const MAX_QUEUED: usize = 9600;
/// After this many silent frames the PC's audio device is released.
const SILENCE_LIMIT: usize = RATE as usize * 3;

type Stereo = [i16; 2];

#[derive(Default)]
struct Queue {
    frames: VecDeque<Stereo>,
    silent_run: usize,
}

#[derive(Default)]
pub struct Player {
    /// Keeps the PC's audio device open through silence, for a call: removing echo from the microphone needs it.
    steady: bool,
    queue: Mutex<Queue>,
    wake: Condvar,
    stop: AtomicBool,
}

impl Queue {
    /// Drops old silence beyond what is kept in hand. Otherwise all that follows would be late by that much.
    fn skip_silence(&mut self) {
        while self.frames.len() > TARGET as usize && self.frames.front() == Some(&[0, 0]) {
            self.frames.pop_front();
        }
    }
}

impl Player {
    pub fn start(steady: bool) -> Arc<Player> {
        let p = Arc::new(Player { steady, ..Default::default() });
        let q = p.clone();
        let _ = std::thread::Builder::new().name("audio-out".into()).stack_size(256 << 10).spawn(move || q.run());
        p
    }

    pub fn stop(&self) {
        // Holding the queue makes sure that `run` is either asleep already or still about to look at `stop`.
        let _queue = self.queue.lock().unwrap();
        self.stop.store(true, Ordering::Relaxed);
        self.wake.notify_all();
    }

    pub fn push(&self, pcm: &[u8]) {
        self.add(pcm.as_chunks::<4>().0.iter().map(|f| [i16::from_le_bytes([f[0], f[1]]), i16::from_le_bytes([f[2], f[3]])]));
    }

    /// One voice, for both sides.
    pub fn push_mono(&self, pcm: &[u8]) {
        self.add(pcm.as_chunks::<2>().0.iter().map(|f| [i16::from_le_bytes([f[0], f[1]]); 2]));
    }

    fn add(&self, frames: impl Iterator<Item = Stereo>) {
        let mut q = self.queue.lock().unwrap();
        for s in frames {
            q.silent_run = if s == [0, 0] { q.silent_run + 1 } else { 0 };
            q.frames.push_back(s);
        }
        if q.frames.len() > MAX_QUEUED {
            let extra = q.frames.len() - TARGET as usize;
            q.frames.drain(..extra);
        }
        if q.silent_run < SILENCE_LIMIT {
            self.wake.notify_one();
        }
    }

    fn run(&self) {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let mut task = 0;
            let _ = AvSetMmThreadCharacteristicsW(w!("Audio"), &mut task);
        }
        let (mut failed, mut told) = (0, String::new());
        while !self.stop.load(Ordering::Relaxed) {
            // Sleep until there is something to hear, without an open audio device.
            {
                let mut q = self.queue.lock().unwrap();
                while !self.steady
                    && !self.stop.load(Ordering::Relaxed)
                    && (q.silent_run >= SILENCE_LIMIT || q.frames.len() < TARGET as usize)
                {
                    q = self.wake.wait(q).unwrap();
                }
            }
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            // An error here usually means the output device went away: open the new default one. A PC may also
            // have none at all, so the attempts become rarer.
            let begin = Instant::now();
            if let Err(e) = self.play() {
                failed = if begin.elapsed().as_secs() > 5 { 1 } else { (failed + 1).min(10) };
                let text = e.to_string();
                if text != told {
                    crate::log!("audio: {text}");
                    told = text;
                }
                std::thread::sleep(Duration::from_millis(500) * failed);
            }
        }
        unsafe { CoUninitialize() };
    }

    fn play(&self) -> Result<()> {
        unsafe {
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let opened = id(&device)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 2,
                nSamplesPerSec: RATE,
                nAvgBytesPerSec: RATE * 4,
                nBlockAlign: 4,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                200_000, // 20 ms
                0,
                &format,
                None,
            )?;
            let event = Event(CreateEventW(None, false, false, None)?);
            client.SetEventHandle(event.0)?;
            let capacity = client.GetBufferSize()?;
            let render: IAudioRenderClient = client.GetService()?;
            client.Start()?;
            self.queue.lock().unwrap().skip_silence();

            let mut mixer = Resampler::default();
            let mut checked = Instant::now();
            while !self.stop.load(Ordering::Relaxed) {
                // Someone may choose other speakers or connect headphones while the first ones keep working.
                if checked.elapsed().as_secs() >= 1 {
                    checked = Instant::now();
                    let now = devices.GetDefaultAudioEndpoint(eRender, eConsole).and_then(|d| id(&d));
                    if now.is_ok_and(|now| now != opened) {
                        crate::log!("audio: moving to the PC's new output device");
                        break;
                    }
                }
                if WaitForSingleObject(event.0, 2000) != WAIT_OBJECT_0 {
                    break; // device went away
                }
                let room = capacity.saturating_sub(client.GetCurrentPadding()?);
                if room == 0 {
                    continue;
                }
                let out = std::slice::from_raw_parts_mut(render.GetBuffer(room)? as *mut Stereo, room as usize);
                let done = {
                    let mut q = self.queue.lock().unwrap();
                    mixer.fill(&mut q.frames, out);
                    q.silent_run >= SILENCE_LIMIT && !self.steady
                };
                render.ReleaseBuffer(room, 0)?;
                if done {
                    break;
                }
            }
            client.Stop()
        }
    }
}

/// Tells one output device from another.
unsafe fn id(device: &IMMDevice) -> Result<String> {
    let id = device.GetId()?;
    let text = id.to_string().unwrap_or_default();
    CoTaskMemFree(Some(id.0 as _));
    Ok(text)
}

pub struct Event(pub HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// The phone's clock and the PC's clock never agree exactly. Playing up to 0.5% faster or
/// slower keeps the queue near its target, which is inaudible, instead of dropping samples.
#[derive(Default)]
struct Resampler {
    phase: f32,
    average: f32,
    starved: bool,
}

impl Resampler {
    fn fill(&mut self, q: &mut VecDeque<Stereo>, out: &mut [Stereo]) {
        if self.starved && q.len() < TARGET as usize {
            out.fill([0, 0]);
            return;
        }
        self.starved = false;
        self.average = if self.average == 0.0 { q.len() as f32 } else { self.average * 0.98 + q.len() as f32 * 0.02 };
        let step = 1.0 + ((self.average - TARGET) / TARGET * 0.005).clamp(-0.005, 0.005);
        for (i, o) in out.iter_mut().enumerate() {
            let (Some(a), Some(b)) = (q.front(), q.get(1)) else {
                out[i..].fill([0, 0]);
                self.starved = true;
                self.average = 0.0;
                return;
            };
            *o = [0, 1].map(|c| (a[c] as f32 + (b[c] as f32 - a[c] as f32) * self.phase) as i16);
            self.phase += step;
            while self.phase >= 1.0 {
                self.phase -= 1.0;
                q.pop_front();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drift_is_absorbed_without_dropouts() {
        // The phone's clock runs 0.1% fast for ten minutes.
        let mut q: VecDeque<Stereo> = vec![[100, -100]; TARGET as usize].into();
        let (mut r, mut owed) = (Resampler::default(), 0.0f64);
        let mut out = [[0i16; 2]; 480];
        for tick in 0..60_000 {
            owed += 480.0 * 1.001;
            while owed >= 1024.0 {
                q.extend([[100i16, -100i16]; 1024]);
                owed -= 1024.0;
            }
            r.fill(&mut q, &mut out);
            assert!(!r.starved, "dropout at tick {tick}");
            assert!(q.len() < MAX_QUEUED, "queue grew to {} at tick {tick}", q.len());
        }
    }

    #[test]
    fn sound_after_silence_is_not_late() {
        let queue = |silent: usize, loud: usize| {
            let mut q = Queue { frames: vec![[0, 0]; silent].into(), silent_run: 0 };
            q.frames.extend(vec![[5, 5]; loud]);
            q.skip_silence();
            (q.frames.len(), q.frames.iter().filter(|f| **f == [5, 5]).count())
        };
        assert_eq!(queue(8000, 1024), (TARGET as usize, 1024));
        assert_eq!(queue(1000, 5000), (5000, 5000), "sound itself is never dropped");
        assert_eq!(queue(1000, 0), (1000, 0));
    }

    #[test]
    fn stopping_always_ends_the_player() {
        for _ in 0..200 {
            let p = Player::start(false);
            p.stop();
            let begin = Instant::now();
            while Arc::strong_count(&p) > 1 {
                assert!(begin.elapsed().as_secs() < 5, "still running");
                std::thread::yield_now();
            }
        }
    }

    #[test]
    fn recovers_after_running_dry() {
        let mut q: VecDeque<Stereo> = vec![[7, 7]; 100].into();
        let mut r = Resampler::default();
        let mut out = [[1i16; 2]; 480];
        r.fill(&mut q, &mut out);
        assert!(r.starved && out[479] == [0, 0]);
        q.extend(vec![[7, 7]; 1000]);
        r.fill(&mut q, &mut out);
        assert_eq!(out[0], [0, 0], "waits for a full cushion before resuming");
        q.extend(vec![[7, 7]; 2000]);
        r.fill(&mut q, &mut out);
        assert_eq!(out[10], [7, 7]);
    }
}
