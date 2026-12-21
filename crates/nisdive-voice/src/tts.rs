use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::http::LoopbackClient;
use crate::{clip_speech, VoiceError};

/// Kokoro voice used when voice.json does not name one.
pub const DEFAULT_KOKORO_VOICE: &str = "af_heart";

pub trait Speaker: Send {
    fn speak(&mut self, text: &str) -> Result<(), VoiceError>;
    fn stop(&mut self);
    /// True while a reply is still playing. Hands-free listening stays muted until this is false.
    fn busy(&mut self) -> bool {
        false
    }
}

/// Play length of a PCM WAV image, read from its header.
pub fn wav_duration(wav: &[u8]) -> Option<Duration> {
    if wav.len() < 44 || &wav[..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return None;
    }
    let mut at = 12;
    let mut byte_rate = 0u32;
    while at + 8 <= wav.len() {
        let id = &wav[at..at + 4];
        let size = u32::from_le_bytes(wav[at + 4..at + 8].try_into().ok()?) as usize;
        let body = at + 8;
        if id == b"fmt " && body + 12 <= wav.len() {
            byte_rate = u32::from_le_bytes(wav[body + 8..body + 12].try_into().ok()?);
        }
        if id == b"data" {
            if byte_rate == 0 {
                return None;
            }
            // Streaming servers may write a placeholder size; trust the bytes we have.
            let available = wav.len().saturating_sub(body);
            let len = if size == 0 || size > available { available } else { size };
            return Some(Duration::from_secs_f64(len as f64 / byte_rate as f64));
        }
        at = body + size + (size & 1);
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TtsKind {
    Piper,
    Kokoro,
    Windows,
    Mock,
}

impl Default for TtsKind {
    fn default() -> Self {
        Self::Windows
    }
}

#[derive(Debug, Default)]
pub struct MockSpeaker {
    pub spoken: Vec<String>,
    pub stopped: u32,
    pub muted: bool,
}

impl Speaker for MockSpeaker {
    fn speak(&mut self, text: &str) -> Result<(), VoiceError> {
        if self.muted {
            return Ok(());
        }
        let clipped = clip_speech(text);
        if !clipped.trim().is_empty() {
            self.spoken.push(clipped);
        }
        Ok(())
    }

    fn stop(&mut self) {
        self.stopped = self.stopped.saturating_add(1);
    }
}

pub struct HttpSpeaker {
    kind: TtsKind,
    url: String,
    voice: String,
    client: LoopbackClient,
    pub last_audio: Vec<u8>,
    playing_until: Option<Instant>,
}

impl HttpSpeaker {
    pub fn new(kind: TtsKind, url: impl Into<String>, local_only: bool) -> Self {
        Self {
            kind,
            url: url.into(),
            voice: DEFAULT_KOKORO_VOICE.into(),
            client: LoopbackClient { local_only },
            last_audio: Vec::new(),
            playing_until: None,
        }
    }

    pub fn with_voice(mut self, voice: &str) -> Self {
        if !voice.trim().is_empty() {
            self.voice = voice.trim().to_string();
        }
        self
    }
}

impl Speaker for HttpSpeaker {
    fn speak(&mut self, text: &str) -> Result<(), VoiceError> {
        let clipped = clip_speech(text);
        if clipped.trim().is_empty() {
            return Ok(());
        }
        let (path, body) = match self.kind {
            TtsKind::Kokoro => (
                "/v1/audio/speech",
                json!({"model": "kokoro", "input": clipped, "voice": self.voice, "response_format": "wav"})
                    .to_string(),
            ),
            TtsKind::Piper | TtsKind::Mock | TtsKind::Windows => {
                ("/", json!({"text": clipped}).to_string())
            }
        };
        // Stop the previous reply before its buffer is replaced: Windows plays
        // straight out of `last_audio`, so that memory must stay alive and unchanged.
        playback::stop();
        self.playing_until = None;
        self.last_audio = self
            .client
            .post(&self.url, path, body.as_bytes(), "application/json")?;
        if let Some(length) = wav_duration(&self.last_audio) {
            self.playing_until = Some(Instant::now() + length);
        }
        playback::play(&self.last_audio);
        Ok(())
    }

    fn stop(&mut self) {
        playback::stop();
        self.playing_until = None;
        self.last_audio.clear();
    }

    fn busy(&mut self) -> bool {
        match self.playing_until {
            Some(until) if Instant::now() < until => true,
            _ => {
                self.playing_until = None;
                false
            }
        }
    }
}

impl Drop for HttpSpeaker {
    fn drop(&mut self) {
        playback::stop();
    }
}

/// Plays the WAV returned by a local Piper or Kokoro server.
#[cfg(windows)]
#[allow(unsafe_code)]
mod playback {
    use std::ffi::c_void;

    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_MEMORY: u32 = 0x0004;

    #[link(name = "winmm")]
    extern "system" {
        fn PlaySoundW(sound: *const c_void, module: *mut c_void, flags: u32) -> i32;
    }

    pub fn play(wav: &[u8]) {
        if wav.len() < 44 || &wav[..4] != b"RIFF" {
            return;
        }
        // SAFETY: SND_MEMORY takes a pointer to a WAV image in memory. The caller
        // keeps `wav` alive and unchanged until the next stop() or play().
        unsafe {
            PlaySoundW(
                wav.as_ptr() as *const c_void,
                std::ptr::null_mut(),
                SND_ASYNC | SND_MEMORY | SND_NODEFAULT,
            );
        }
    }

    pub fn stop() {
        // SAFETY: a null sound stops any sound started by PlaySound in this process.
        unsafe {
            PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0);
        }
    }
}

#[cfg(not(windows))]
mod playback {
    pub fn play(_wav: &[u8]) {}
    pub fn stop() {}
}

/// Built-in Windows voice. The reply text is written to a file and read by
/// System.Speech. It is not interpolated into the PowerShell command.
#[cfg(windows)]
pub struct WindowsSpeaker {
    child: Option<std::process::Child>,
    file: std::path::PathBuf,
}

#[cfg(windows)]
impl WindowsSpeaker {
    pub fn new() -> Self {
        Self {
            child: None,
            file: std::env::temp_dir().join("nisdive-speech.txt"),
        }
    }

    fn stop_child(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(windows)]
impl Default for WindowsSpeaker {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(windows)]
impl Speaker for WindowsSpeaker {
    fn speak(&mut self, text: &str) -> Result<(), VoiceError> {
        self.stop_child();
        let clipped = clip_speech(text);
        if clipped.trim().is_empty() {
            return Ok(());
        }
        std::fs::write(&self.file, clipped.as_bytes()).map_err(|_| VoiceError::Speech)?;
        let path = ps_quote(&self.file.display().to_string());
        let script = format!(
            "Add-Type -AssemblyName System.Speech; $t = Get-Content -Raw -LiteralPath {path}; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Speak($t)"
        );
        let mut command = std::process::Command::new("powershell.exe");
        // Do not flash a console window while speaking.
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
        let child = command
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .spawn()
            .map_err(|_| VoiceError::Speech)?;
        self.child = Some(child);
        Ok(())
    }

    fn stop(&mut self) {
        self.stop_child();
    }

    fn busy(&mut self) -> bool {
        match self.child.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        }
    }
}

#[cfg(windows)]
fn ps_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

#[cfg(test)]
mod tests {
    use super::{wav_duration, MockSpeaker, Speaker};

    #[test]
    fn wav_duration_reads_the_header() {
        let wav = crate::encode_wav(&vec![0u8; 32_000]);
        let length = wav_duration(&wav).unwrap();
        assert!((length.as_secs_f64() - 1.0).abs() < 0.001);
        assert!(wav_duration(b"nope").is_none());
    }

    #[test]
    fn mute_and_stop_do_not_keep_speaking() {
        let mut speaker = MockSpeaker::default();
        speaker.speak("hello").unwrap();
        assert_eq!(speaker.spoken.len(), 1);
        speaker.stop();
        speaker.muted = true;
        speaker.speak("again").unwrap();
        assert_eq!(speaker.spoken.len(), 1);
        assert_eq!(speaker.stopped, 1);
    }
}
