use std::collections::VecDeque;

use serde_json::Value;

use crate::http::LoopbackClient;
use crate::VoiceError;

pub trait Transcriber: Send {
    fn transcribe(&mut self, wav: &[u8]) -> Result<String, VoiceError>;
}

/// Scripted transcripts for tests. No socket is opened.
#[derive(Debug, Default)]
pub struct MockTranscriber {
    pub next: VecDeque<String>,
    pub calls: u32,
    pub last_wav: Vec<u8>,
}

impl MockTranscriber {
    pub fn new(lines: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            next: lines.into_iter().map(Into::into).collect(),
            calls: 0,
            last_wav: Vec::new(),
        }
    }
}

impl Transcriber for MockTranscriber {
    fn transcribe(&mut self, wav: &[u8]) -> Result<String, VoiceError> {
        self.calls = self.calls.saturating_add(1);
        self.last_wav = wav.to_vec();
        self.next.pop_front().ok_or(VoiceError::Speech)
    }
}

pub struct WhisperTranscriber {
    url: String,
    client: LoopbackClient,
}

impl WhisperTranscriber {
    pub fn new(url: impl Into<String>, local_only: bool) -> Self {
        Self {
            url: url.into(),
            client: LoopbackClient { local_only },
        }
    }
}

impl Transcriber for WhisperTranscriber {
    fn transcribe(&mut self, wav: &[u8]) -> Result<String, VoiceError> {
        let body = self
            .client
            .post(&self.url, "/inference", wav, "application/octet-stream")?;
        let value: Value = serde_json::from_slice(&body).map_err(|_| VoiceError::Transport)?;
        let text = value
            .get("text")
            .and_then(Value::as_str)
            .or_else(|| value.pointer("/result/text").and_then(Value::as_str))
            .unwrap_or("")
            .trim()
            .to_string();
        Ok(text)
    }
}
