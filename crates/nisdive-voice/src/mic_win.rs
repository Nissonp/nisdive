//! Windows microphone via waveIn. 16 kHz, mono, 16-bit.
//!
//! The device is always WAVE_MAPPER, which Windows routes to whatever the
//! default recording device is when capture starts (a Bluetooth or USB
//! headset as soon as it connects), and Windows moves an open WAVE_MAPPER
//! stream when the default changes. Nothing is pinned to one device.
//!
//! The capture thread owns the device. `stop` returns WAV bytes. `cancel`
//! discards them. No audio leaves this module except those bytes.

#![allow(unsafe_code)]

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::core::PSTR;
use windows::Win32::Media::Audio::{
    waveInAddBuffer, waveInClose, waveInGetDevCapsW, waveInGetNumDevs, waveInMessage, waveInOpen,
    waveInPrepareHeader, waveInReset, waveInStart, waveInStop, waveInUnprepareHeader,
    CALLBACK_NULL, HWAVEIN, WAVEFORMATEX, WAVEHDR, WAVEINCAPSW, WAVE_MAPPER, WHDR_DONE,
};

use crate::mic::{encode_wav, Microphone};
use crate::VoiceError;

const BUFFERS: usize = 4;
const BUFFER_BYTES: usize = 3_200;
const MAX_PCM: usize = 16_000 * 2 * 30;

enum Signal {
    Stop,
    Cancel,
}

pub struct WaveMicrophone {
    tx: Option<Sender<Signal>>,
    thread: Option<JoinHandle<Result<Option<Vec<u8>>, ()>>>,
    live: Option<Receiver<Vec<u8>>>,
}

impl Default for WaveMicrophone {
    fn default() -> Self {
        Self::new()
    }
}

impl WaveMicrophone {
    pub fn new() -> Self {
        Self {
            tx: None,
            thread: None,
            live: None,
        }
    }

    fn finish(&mut self, signal: Signal) -> Result<Option<Vec<u8>>, VoiceError> {
        let cancel = matches!(signal, Signal::Cancel);
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(signal);
        }
        self.live = None;
        let Some(thread) = self.thread.take() else {
            return Err(VoiceError::Speech);
        };
        match thread.join() {
            Ok(Ok(Some(pcm))) if !cancel && !pcm.is_empty() => Ok(Some(pcm)),
            Ok(Ok(_)) => Ok(None),
            _ => Err(VoiceError::Speech),
        }
    }
}

impl Microphone for WaveMicrophone {
    fn start(&mut self) -> Result<(), VoiceError> {
        if self.thread.is_some() {
            return Ok(());
        }
        let (tx, rx) = mpsc::channel();
        let (boot_tx, boot_rx) = mpsc::channel();
        let (live_tx, live_rx) = mpsc::channel();
        let thread = thread::spawn(move || capture(rx, boot_tx, live_tx));
        match boot_rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Ok(())) => {
                self.tx = Some(tx);
                self.thread = Some(thread);
                self.live = Some(live_rx);
                Ok(())
            }
            _ => {
                let _ = tx.send(Signal::Cancel);
                let _ = thread.join();
                Err(VoiceError::Speech)
            }
        }
    }

    fn stop(&mut self) -> Result<Vec<u8>, VoiceError> {
        match self.finish(Signal::Stop)? {
            Some(pcm) => Ok(encode_wav(&pcm)),
            None => Err(VoiceError::Speech),
        }
    }

    fn cancel(&mut self) {
        if self.thread.is_some() {
            let _ = self.finish(Signal::Cancel);
        }
    }

    fn is_recording(&self) -> bool {
        self.thread.is_some()
    }

    fn take_live(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(live) = self.live.as_ref() {
            while let Ok(chunk) = live.try_recv() {
                out.extend_from_slice(&chunk);
            }
        }
        out
    }

    fn device_name(&self) -> Option<String> {
        default_input_name()
    }
}

/// Name of the recording device WAVE_MAPPER uses right now (the Windows default).
pub fn default_input_name() -> Option<String> {
    const DRVM_MAPPER_PREFERRED_GET: u32 = 0x2000 + 21;
    unsafe {
        if waveInGetNumDevs() == 0 {
            return None;
        }
        let mut id: u32 = u32::MAX;
        let mut flags: u32 = 0;
        let mapper = HWAVEIN(WAVE_MAPPER as isize);
        let status = waveInMessage(
            mapper,
            DRVM_MAPPER_PREFERRED_GET,
            &mut id as *mut u32 as usize,
            &mut flags as *mut u32 as usize,
        );
        if status != 0 || id == u32::MAX {
            return None;
        }
        let mut caps = WAVEINCAPSW::default();
        if waveInGetDevCapsW(id as usize, &mut caps, std::mem::size_of::<WAVEINCAPSW>() as u32)
            != 0
        {
            return None;
        }
        let name = std::ptr::addr_of!(caps.szPname).read_unaligned();
        let end = name.iter().position(|ch| *ch == 0).unwrap_or(name.len());
        let text = String::from_utf16_lossy(&name[..end]).trim().to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }
}

impl Drop for WaveMicrophone {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn capture(
    rx: Receiver<Signal>,
    boot: Sender<Result<(), ()>>,
    live: Sender<Vec<u8>>,
) -> Result<Option<Vec<u8>>, ()> {
    let opened = unsafe { open_device() };
    let (handle, mut headers, _storage) = match opened {
        Ok(parts) => {
            let _ = boot.send(Ok(()));
            parts
        }
        Err(()) => {
            let _ = boot.send(Err(()));
            return Err(());
        }
    };
    unsafe {
        if waveInStart(handle) != 0 {
            close_device(handle, &mut headers);
            return Err(());
        }
    }
    let mut pcm = Vec::new();
    let mut cancel = false;
    loop {
        if pcm.len() >= MAX_PCM {
            // Keep the most recent audio. Hands-free listening runs for a long
            // time; only the current utterance matters.
            let cut = pcm.len() - MAX_PCM / 2;
            pcm.drain(..cut - (cut % 2));
        }
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(Signal::Stop) => break,
            Ok(Signal::Cancel) | Err(RecvTimeoutError::Disconnected) => {
                cancel = true;
                break;
            }
            Err(RecvTimeoutError::Timeout) => unsafe {
                let before = pcm.len();
                drain(&mut headers, handle, &mut pcm);
                if pcm.len() > before {
                    let _ = live.send(pcm[before..].to_vec());
                }
            },
        }
    }
    unsafe {
        let _ = waveInStop(handle);
        let _ = waveInReset(handle);
        if !cancel {
            drain(&mut headers, handle, &mut pcm);
        }
        close_device(handle, &mut headers);
    }
    if cancel {
        Ok(None)
    } else {
        Ok(Some(pcm))
    }
}

unsafe fn open_device() -> Result<(HWAVEIN, Vec<WAVEHDR>, Vec<Box<[u8]>>), ()> {
    if waveInGetNumDevs() == 0 {
        return Err(());
    }
    let format = WAVEFORMATEX {
        wFormatTag: 1,
        nChannels: 1,
        nSamplesPerSec: 16_000,
        nAvgBytesPerSec: 32_000,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    let mut handle = HWAVEIN::default();
    let opened = waveInOpen(Some(&mut handle), WAVE_MAPPER, &format, 0, 0, CALLBACK_NULL);
    if opened != 0 || handle.is_invalid() {
        return Err(());
    }
    let mut storage = Vec::with_capacity(BUFFERS);
    let mut headers = Vec::with_capacity(BUFFERS);
    for _ in 0..BUFFERS {
        let bytes = vec![0u8; BUFFER_BYTES].into_boxed_slice();
        let mut header = WAVEHDR::default();
        header.lpData = PSTR(bytes.as_ptr() as *mut u8);
        header.dwBufferLength = BUFFER_BYTES as u32;
        storage.push(bytes);
        headers.push(header);
    }
    let header_size = std::mem::size_of::<WAVEHDR>() as u32;
    for header in &mut headers {
        if waveInPrepareHeader(handle, header, header_size) != 0
            || waveInAddBuffer(handle, header, header_size) != 0
        {
            close_device(handle, &mut headers);
            return Err(());
        }
    }
    Ok((handle, headers, storage))
}

unsafe fn drain(headers: &mut [WAVEHDR], handle: HWAVEIN, pcm: &mut Vec<u8>) {
    let header_size = std::mem::size_of::<WAVEHDR>() as u32;
    for header in headers {
        let flags = std::ptr::addr_of!(header.dwFlags).read_unaligned();
        if flags & WHDR_DONE == 0 {
            continue;
        }
        let recorded = std::ptr::addr_of!(header.dwBytesRecorded).read_unaligned() as usize;
        let ptr = header.lpData.0;
        if !ptr.is_null() && recorded > 0 {
            let take = recorded.min(BUFFER_BYTES);
            pcm.extend_from_slice(std::slice::from_raw_parts(ptr, take));
        }
        std::ptr::addr_of_mut!(header.dwBytesRecorded).write_unaligned(0);
        std::ptr::addr_of_mut!(header.dwFlags).write_unaligned(flags & !WHDR_DONE);
        let _ = waveInAddBuffer(handle, header, header_size);
    }
}

unsafe fn close_device(handle: HWAVEIN, headers: &mut [WAVEHDR]) {
    let header_size = std::mem::size_of::<WAVEHDR>() as u32;
    let _ = waveInStop(handle);
    let _ = waveInReset(handle);
    for header in headers {
        let _ = waveInUnprepareHeader(handle, header, header_size);
    }
    let _ = waveInClose(handle);
}
