//! Push-to-talk capture.
//!
//! Audio is 16 kHz mono 16-bit PCM wrapped in a WAV header. The Windows
//! device lives in `mic_win`. Tests and Linux use [`MockMicrophone`] and
//! never open a socket unless a caller passes the bytes to the loopback
//! transcriber.

use std::collections::VecDeque;

use crate::stt::Transcriber;
use crate::vad::speech_present;
use crate::VoiceError;

pub const SAMPLE_RATE: u32 = 16_000;

pub trait Microphone: Send {
    fn start(&mut self) -> Result<(), VoiceError>;
    fn stop(&mut self) -> Result<Vec<u8>, VoiceError>;
    fn cancel(&mut self);
    fn is_recording(&self) -> bool;
    /// PCM captured since the last call, for live speech detection. Devices
    /// that cannot stream return nothing and still work for push-to-talk.
    fn take_live(&mut self) -> Vec<u8> {
        Vec::new()
    }
    /// Name of the input device Windows routes the default microphone to right now.
    fn device_name(&self) -> Option<String> {
        None
    }
}

/// Frame RMS (16-bit scale) under which a clip counts as silence.
pub const SILENCE_FLOOR: f32 = 300.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MicOutcome {
    Listening,
    Cancelled,
    Transcript(String),
}

/// Stop a recording and, unless it was cancelled, hand the WAV to the transcriber.
///
/// Cancel does not call the transcriber. The transcript is ordinary command
/// text. It is not a confirmation origin.
pub fn finish_capture(
    mic: &mut dyn Microphone,
    ear: &mut dyn Transcriber,
    cancel: bool,
) -> Result<MicOutcome, VoiceError> {
    if cancel {
        mic.cancel();
        return Ok(MicOutcome::Cancelled);
    }
    if !mic.is_recording() {
        return Err(VoiceError::Speech);
    }
    let wav = mic.stop()?;
    transcribe_clip(&wav, ear, SILENCE_FLOOR)
}

/// Gate a WAV clip for silence, then transcribe it.
///
/// A near-silent clip returns [VoiceError::Silence] without calling the
/// transcriber, so Whisper never invents words from room noise.
pub fn transcribe_clip(
    wav: &[u8],
    ear: &mut dyn Transcriber,
    floor: f32,
) -> Result<MicOutcome, VoiceError> {
    if wav.len() < 44 || &wav[..4] != b"RIFF" {
        return Err(VoiceError::Speech);
    }
    if !speech_present(&wav[44..], floor) {
        return Err(VoiceError::Silence);
    }
    let text = ear.transcribe(wav)?.trim().to_string();
    if text.is_empty() || is_filler(&text) {
        return Err(VoiceError::Silence);
    }
    Ok(MicOutcome::Transcript(text))
}

/// Phrases Whisper is known to invent on noise or silence.
pub fn is_filler(text: &str) -> bool {
    let folded: String = text
        .chars()
        .filter(|ch| ch.is_alphanumeric() || ch.is_whitespace())
        .collect::<String>()
        .to_lowercase();
    let folded = folded.split_whitespace().collect::<Vec<_>>().join(" ");
    if folded.is_empty() {
        return true;
    }
    if text.trim_start().starts_with('[') || text.trim_start().starts_with('(') {
        return true;
    }
    matches!(
        folded.as_str(),
        "you"
            | "thank you"
            | "thanks"
            | "thanks for watching"
            | "thank you for watching"
            | "thank you so much for watching"
            | "please subscribe"
            | "bye"
            | "uh"
            | "um"
            | "hmm"
            | "blank audio"
            | "silence"
            | "music"
    )
}

pub fn encode_wav(pcm_s16le: &[u8]) -> Vec<u8> {
    let pcm_len = pcm_s16le.len() - (pcm_s16le.len() % 2);
    let data_size = pcm_len as u32;
    let chunk_size = 36u32.saturating_add(data_size);
    let mut out = Vec::with_capacity(44 + pcm_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&chunk_size.to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_size.to_le_bytes());
    out.extend_from_slice(&pcm_s16le[..pcm_len]);
    out
}

/// Scripted microphone. `start` does not touch a device.
#[derive(Debug)]
pub struct MockMicrophone {
    pub recording: bool,
    pub started: u32,
    pub stopped: u32,
    pub cancelled: u32,
    pub pcm: Vec<u8>,
    pub last_wav: Vec<u8>,
    /// Chunks handed out by take_live while recording.
    pub live: VecDeque<Vec<u8>>,
}

/// Half a second of a 220 Hz tone: loud enough to pass the silence gate.
pub fn test_tone(ms: u32, amplitude: f32) -> Vec<u8> {
    let count = (SAMPLE_RATE * ms / 1000) as usize;
    let mut pcm = Vec::with_capacity(count * 2);
    for index in 0..count {
        let t = index as f32 / SAMPLE_RATE as f32;
        let sample = (amplitude * (2.0 * std::f32::consts::PI * 220.0 * t).sin()) as i16;
        pcm.extend_from_slice(&sample.to_le_bytes());
    }
    pcm
}

impl Default for MockMicrophone {
    fn default() -> Self {
        Self {
            recording: false,
            started: 0,
            stopped: 0,
            cancelled: 0,
            pcm: test_tone(500, 6_000.0),
            last_wav: Vec::new(),
            live: VecDeque::new(),
        }
    }
}

impl Microphone for MockMicrophone {
    fn start(&mut self) -> Result<(), VoiceError> {
        if self.recording {
            return Ok(());
        }
        self.recording = true;
        self.started = self.started.saturating_add(1);
        Ok(())
    }

    fn stop(&mut self) -> Result<Vec<u8>, VoiceError> {
        if !self.recording {
            return Err(VoiceError::Speech);
        }
        self.recording = false;
        self.stopped = self.stopped.saturating_add(1);
        let wav = encode_wav(&self.pcm);
        self.last_wav = wav.clone();
        Ok(wav)
    }

    fn cancel(&mut self) {
        if self.recording {
            self.cancelled = self.cancelled.saturating_add(1);
        }
        self.recording = false;
    }

    fn is_recording(&self) -> bool {
        self.recording
    }

    fn take_live(&mut self) -> Vec<u8> {
        if !self.recording {
            return Vec::new();
        }
        self.live.pop_front().unwrap_or_default()
    }

    fn device_name(&self) -> Option<String> {
        Some("Mock microphone".into())
    }
}

#[cfg(test)]
mod tests {
    use super::{encode_wav, finish_capture, MicOutcome, Microphone, MockMicrophone, SAMPLE_RATE};
    use crate::stt::{MockTranscriber, Transcriber, WhisperTranscriber};
    use crate::VoiceError;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn field_u16(wav: &[u8], at: usize) -> u16 {
        u16::from_le_bytes(wav[at..at + 2].try_into().unwrap())
    }

    fn field_u32(wav: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(wav[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn wav_is_16khz_mono_and_cancel_does_not_transcribe() {
        let wav = encode_wav(&[1, 2, 3]);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(field_u16(&wav, 20), 1);
        assert_eq!(field_u16(&wav, 22), 1);
        assert_eq!(field_u32(&wav, 24), SAMPLE_RATE);
        assert_eq!(field_u16(&wav, 34), 16);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(wav.len(), 44 + 2);

        let mut mic = MockMicrophone::default();
        assert!(mic.stop().is_err());
        mic.start().unwrap();
        assert!(mic.is_recording());
        mic.start().unwrap();
        assert_eq!(mic.started, 1);
        let captured = mic.stop().unwrap();
        assert!(!mic.is_recording());
        assert_eq!(captured.len(), mic.last_wav.len());
        assert_eq!(field_u32(&captured, 24), 16_000);
        assert_eq!(mic.stopped, 1);

        mic.start().unwrap();
        let mut ear = MockTranscriber::new(["scroll up"]);
        let heard = finish_capture(&mut mic, &mut ear, false).unwrap();
        assert_eq!(heard, MicOutcome::Transcript("scroll up".into()));
        assert!(ear.last_wav.starts_with(b"RIFF"));
        assert_eq!(ear.calls, 1);

        mic.start().unwrap();
        let cancelled = finish_capture(&mut mic, &mut ear, true).unwrap();
        assert_eq!(cancelled, MicOutcome::Cancelled);
        assert!(!mic.is_recording());
        assert_eq!(mic.cancelled, 1);
        assert_eq!(ear.calls, 1);
    }

    #[test]
    fn silent_clips_never_reach_the_transcriber() {
        let mut mic = MockMicrophone::default();
        mic.pcm = vec![0u8; 16_000 * 2];
        mic.start().unwrap();
        let mut ear = MockTranscriber::new(["Thank you."]);
        let err = finish_capture(&mut mic, &mut ear, false).unwrap_err();
        assert_eq!(err, VoiceError::Silence);
        assert_eq!(ear.calls, 0);

        let mut mic = MockMicrophone::default();
        mic.start().unwrap();
        let mut ear = MockTranscriber::new(["Thank you."]);
        let err = finish_capture(&mut mic, &mut ear, false).unwrap_err();
        assert_eq!(err, VoiceError::Silence);
        assert!(super::is_filler("[BLANK_AUDIO]"));
        assert!(!super::is_filler("Hey, what's up?"));
        assert!(!super::is_filler("Open Notepad."));
    }

    #[test]
    fn a_stopped_recording_is_posted_to_loopback_whisper_only() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 1024];
            loop {
                match sock.read(&mut tmp) {
                    Ok(0) | Err(_) => break,
                    Ok(count) => {
                        buf.extend_from_slice(&tmp[..count]);
                        if buf.windows(4).any(|window| window == b"\r\n\r\n")
                            && buf.windows(4).any(|window| window == b"RIFF")
                        {
                            break;
                        }
                    }
                }
            }
            assert!(buf.windows(4).any(|window| window == b"RIFF"));
            assert!(!buf.windows(12).any(|window| window == b"api.openai."));
            let body = br#"{"text":"scroll up"}"#;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = sock.write_all(header.as_bytes());
            let _ = sock.write_all(body);
        });

        let mut mic = MockMicrophone::default();
        mic.start().unwrap();
        let mut ear = WhisperTranscriber::new(format!("http://127.0.0.1:{port}"), true);
        let heard = finish_capture(&mut mic, &mut ear, false).unwrap();
        assert_eq!(heard, MicOutcome::Transcript("scroll up".into()));

        let err = WhisperTranscriber::new("http://api.openai.com/v1", true)
            .transcribe(b"RIFF")
            .unwrap_err();
        assert_eq!(err, VoiceError::EgressBlocked);
    }
}
