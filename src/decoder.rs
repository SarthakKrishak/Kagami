//! H.264 decoding through Windows' built-in Media Foundation decoder, on the GPU's video engine
//! where there is one.

use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

/// Set once this PC's graphics card turned out unable to decode a phone's pictures.
static CPU_ONLY: AtomicBool = AtomicBool::new(false);

/// Decodes on the processor from now on. Returns false if it did so already.
pub fn avoid_gpu() -> bool {
    !CPU_ONLY.swap(true, Relaxed)
}

pub enum Frame<'a> {
    Gpu { texture: &'a ID3D11Texture2D, slice: u32 },
    Memory { nv12: &'a [u8], width: u32, height: u32, stride: u32 },
}

pub struct Decoder {
    mft: IMFTransform,
    _manager: Option<IMFDXGIDeviceManager>,
    /// Coded (padded) size reported by the decoder.
    coded: (u32, u32),
    stride: u32,
    ready: bool,
    /// Memory for a picture and its size, used again for each. Only decoding on the processor needs it.
    memory: Option<(IMFSample, u32)>,
}

pub fn startup() -> Result<()> {
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }
}

impl Decoder {
    pub fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Decoder> {
        if CPU_ONLY.load(Relaxed) {
            return Self::create(None, width, height);
        }
        Self::create(Some(device), width, height).or_else(|e| {
            crate::log!("hardware decoder unavailable ({e}), using the CPU");
            Self::create(None, width, height)
        })
    }

    pub fn create(device: Option<&ID3D11Device>, width: u32, height: u32) -> Result<Decoder> {
        unsafe {
            let mft: IMFTransform = CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
            // Without this the decoder holds several frames back "just in case" of reordering.
            mft.GetAttributes()?.SetUINT32(&CODECAPI_AVLowLatencyMode, 1)?;

            let mut manager = None;
            if let Some(device) = device {
                let mut token = 0;
                MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
                let m = manager.as_ref().unwrap();
                m.ResetDevice(device, token)?;
                mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, m.as_raw() as usize)?;
            }

            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            input.SetUINT64(&MF_MT_FRAME_SIZE, ((width as u64) << 32) | height as u64)?;
            input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_MixedInterlaceOrProgressive.0 as u32)?;
            mft.SetInputType(0, &input, 0)?;

            let mut d = Decoder { mft, _manager: manager, coded: (width, height), stride: width, ready: false, memory: None };
            d.choose_output()?;
            d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            d.ready = true;
            Ok(d)
        }
    }

    fn choose_output(&mut self) -> Result<()> {
        unsafe {
            for i in 0.. {
                let t = self.mft.GetOutputAvailableType(0, i)?;
                if t.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 {
                    self.mft.SetOutputType(0, &t, 0)?;
                    let size = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
                    self.coded = ((size >> 32) as u32, size as u32);
                    self.stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(self.coded.0);
                    return Ok(());
                }
            }
            unreachable!()
        }
    }

    /// Feeds one encoded picture and passes on every picture that comes out, with its time.
    pub fn decode(&mut self, data: &[u8], pts_us: i64, sink: &mut dyn FnMut(Frame, i64)) -> Result<()> {
        unsafe {
            let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut p = std::ptr::null_mut();
            buffer.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(data.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(pts_us * 10)?;

            match self.mft.ProcessInput(0, &sample, 0) {
                Err(e) if e.code() == MF_E_NOTACCEPTING => {
                    self.drain(sink)?;
                    self.mft.ProcessInput(0, &sample, 0)?;
                }
                r => r?,
            }
            self.drain(sink)
        }
    }

    /// Somewhere to put a picture of up to `size` bytes.
    unsafe fn room_for(&mut self, size: u32) -> Result<IMFSample> {
        if let Some((sample, _)) = self.memory.as_ref().filter(|m| m.1 >= size) {
            sample.GetBufferByIndex(0)?.SetCurrentLength(0)?;
            return Ok(sample.clone());
        }
        let sample = MFCreateSample()?;
        sample.AddBuffer(&MFCreateMemoryBuffer(size)?)?;
        self.memory = Some((sample.clone(), size));
        Ok(sample)
    }

    fn drain(&mut self, sink: &mut dyn FnMut(Frame, i64)) -> Result<()> {
        unsafe {
            loop {
                let info = self.mft.GetOutputStreamInfo(0)?;
                let provides = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
                let own = if provides { None } else { Some(self.room_for(info.cbSize)?) };
                let mut out = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(own), ..Default::default() }];
                let mut status = 0;
                let result = self.mft.ProcessOutput(0, &mut out, &mut status);
                let sample = ManuallyDrop::take(&mut out[0].pSample);
                drop(ManuallyDrop::take(&mut out[0].pEvents));
                match result {
                    Ok(()) => {}
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        self.choose_output()?;
                        continue;
                    }
                    Err(e) => return Err(e),
                }
                let Some(sample) = sample else { return Ok(()) };
                let pts_us = sample.GetSampleTime().unwrap_or(0) / 10;
                let buffer = sample.GetBufferByIndex(0)?;
                if let Ok(gpu) = buffer.cast::<IMFDXGIBuffer>() {
                    let mut texture: Option<ID3D11Texture2D> = None;
                    gpu.GetResource(&ID3D11Texture2D::IID, &mut texture as *mut _ as _)?;
                    if let Some(texture) = &texture {
                        sink(Frame::Gpu { texture, slice: gpu.GetSubresourceIndex()? }, pts_us);
                    }
                } else {
                    let (mut p, mut len) = (std::ptr::null_mut(), 0);
                    buffer.Lock(&mut p, None, Some(&mut len))?;
                    let nv12 = std::slice::from_raw_parts(p, len as usize);
                    sink(Frame::Memory { nv12, width: self.coded.0, height: self.coded.1, stride: self.stride }, pts_us);
                    buffer.Unlock()?;
                }
            }
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        if self.ready {
            unsafe {
                let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
                let _ = self.mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0);
            }
        }
    }
}
