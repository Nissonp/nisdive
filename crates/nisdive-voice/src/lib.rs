//! Local speech for NisDive.
//!
//! Whisper, Piper, and Kokoro are reached only on a loopback HTTP address.
//! A transcript is text for the command path. It cannot carry a confirmation
//! origin. Windows can speak with the built-in voice when no local model is set.

#![deny(unsafe_code)]

mod endpoint;
mod http;
mod mic;
#[cfg(windows)]
#[allow(unsafe_code)]
mod mic_win;
mod stt;
mod tts;
mod vad;

pub use endpoint::{classify_voice_endpoint, VoiceEndpoint};
pub use http::LoopbackClient;
pub use mic::{
    encode_wav, finish_capture, is_filler, test_tone, transcribe_clip, MicOutcome, Microphone,
    MockMicrophone, SAMPLE_RATE, SILENCE_FLOOR,
};
#[cfg(windows)]
pub use mic_win::WaveMicrophone;
pub use stt::{MockTranscriber, Transcriber, WhisperTranscriber};
#[cfg(windows)]
pub use tts::WindowsSpeaker;
pub use tts::{wav_duration, HttpSpeaker, MockSpeaker, Speaker, TtsKind, DEFAULT_KOKORO_VOICE};
pub use vad::{frame_rms, pcm_level, speech_present, Level, Vad, VadConfig, VadEvent};

use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceError {
    EgressBlocked,
    BadEndpoint,
    RedirectBlocked,
    Transport,
    Speech,
    Silence,
    Config,
}

impl fmt::Display for VoiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::EgressBlocked => "local voice refused a non-loopback address",
            Self::BadEndpoint => "the voice address is not a usable loopback http URL",
            Self::RedirectBlocked => {
                "the voice server returned a redirect, which NisDive will not follow"
            }
            Self::Transport => "the local voice server did not answer",
            Self::Speech => "NisDive could not speak that reply",
            Self::Silence => "NisDive did not hear any speech",
            Self::Config => "voice.json has a setting NisDive does not allow",
        };
        f.write_str(text)
    }
}

fn local_only_default() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoiceConfig {
    pub v: u8,
    #[serde(default = "default_stt")]
    pub stt_url: String,
    #[serde(default)]
    pub tts_url: String,
    #[serde(default)]
    pub tts: TtsKind,
    #[serde(default = "local_only_default")]
    pub local_only: bool,
    /// Kokoro voice name, for example af_heart.
    #[serde(default)]
    pub tts_voice: String,
    /// Frame RMS (16-bit scale) below which audio counts as silence. 0 keeps the default.
    #[serde(default)]
    pub silence_floor: u32,
    /// Quiet that ends a hands-free utterance, in milliseconds. 0 keeps the default.
    #[serde(default)]
    pub end_silence_ms: u32,
}

fn default_stt() -> String {
    "http://127.0.0.1:8080".into()
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            v: 1,
            stt_url: default_stt(),
            tts_url: String::new(),
            tts: TtsKind::Windows,
            local_only: true,
            tts_voice: String::new(),
            silence_floor: 0,
            end_silence_ms: 0,
        }
    }
}

pub fn load_voice_config(path: &Path) -> Result<Option<VoiceConfig>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let text =
        std::fs::read_to_string(path).map_err(|_| "Could not read voice.json".to_string())?;
    let value: Value =
        serde_json::from_str(&text).map_err(|_| "voice.json is not JSON".to_string())?;
    if let Some(object) = value.as_object() {
        for key in object.keys() {
            let folded = key.replace('_', "").to_ascii_lowercase();
            if matches!(
                folded.as_str(),
                "neverask" | "fallback" | "fallbackurl" | "cloudfallback" | "apikey" | "token"
            ) {
                return Err(
                    "voice.json cannot store a key, name a fallback, or skip approval".into(),
                );
            }
        }
    }
    let config: VoiceConfig = serde_json::from_value(value)
        .map_err(|_| "voice.json has a setting NisDive does not allow".to_string())?;
    if config.v != 1 {
        return Err("voice.json version is not usable".into());
    }
    if config.tts_voice.len() > 40
        || !config
            .tts_voice
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        return Err("voice.json tts_voice is not a voice name".into());
    }
    if config.silence_floor > 8_000 || config.end_silence_ms > 5_000 {
        return Err("voice.json listening setting is out of range".into());
    }
    if config.local_only {
        if !config.stt_url.trim().is_empty() {
            let endpoint =
                classify_voice_endpoint(&config.stt_url).map_err(|err| err.to_string())?;
            if !endpoint.loopback {
                return Err(VoiceError::EgressBlocked.to_string());
            }
        }
        if !config.tts_url.trim().is_empty() {
            let endpoint =
                classify_voice_endpoint(&config.tts_url).map_err(|err| err.to_string())?;
            if !endpoint.loopback {
                return Err(VoiceError::EgressBlocked.to_string());
            }
        }
    }
    Ok(Some(config))
}

/// Spoken text with control characters removed. Confirmation codes are the caller's job to strip.
pub fn clip_speech(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars().take(400) {
        if ch.is_control() {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}
