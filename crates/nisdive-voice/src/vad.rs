//! Speech detection for hands-free listening and the silence gate.
//!
//! Works on 16 kHz mono 16-bit PCM in 20 ms frames. The noise floor adapts to
//! the room, so a quiet headset mic and a noisy webcam mic both work. Nothing
//! here touches a device or the network.

use std::collections::VecDeque;

use crate::mic::SAMPLE_RATE;

const FRAME_SAMPLES: usize = (SAMPLE_RATE as usize) / 50; // 20 ms
const FRAME_BYTES: usize = FRAME_SAMPLES * 2;
const FRAME_MS: u32 = 20;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VadConfig {
    /// Lowest frame RMS (16-bit scale) that can count as speech.
    pub floor: f32,
    /// A frame is speech when it is this many times louder than the noise floor.
    pub ratio: f32,
    /// Loud audio must last this long before it counts as speech (skips clicks and taps).
    pub min_speech_ms: u32,
    /// Trailing quiet that ends an utterance. Long enough that a pause mid-sentence does not cut it off.
    pub end_silence_ms: u32,
    /// Audio kept from just before speech starts, so the first word is not clipped.
    pub pre_roll_ms: u32,
    /// Hard cap on one utterance.
    pub max_utterance_ms: u32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            floor: 300.0,
            ratio: 3.0,
            min_speech_ms: 240,
            end_silence_ms: 1_100,
            pre_roll_ms: 300,
            max_utterance_ms: 25_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VadEvent {
    /// Nothing to report.
    Quiet,
    /// Speech just started.
    SpeechStarted,
    /// Speech ended after trailing silence. PCM of the whole utterance.
    Utterance(Vec<u8>),
}

#[derive(Debug, Clone)]
pub struct Vad {
    cfg: VadConfig,
    noise: f32,
    carry: Vec<u8>,
    pre: VecDeque<Vec<u8>>,
    buffer: Vec<u8>,
    candidate: bool,
    candidate_voiced_ms: u32,
    candidate_quiet_ms: u32,
    in_speech: bool,
    silence_ms: u32,
    utterance_ms: u32,
    last_rms: f32,
}

impl Default for Vad {
    fn default() -> Self {
        Self::new(VadConfig::default())
    }
}

impl Vad {
    pub fn new(cfg: VadConfig) -> Self {
        Self {
            cfg,
            noise: 120.0,
            carry: Vec::new(),
            pre: VecDeque::new(),
            buffer: Vec::new(),
            candidate: false,
            candidate_voiced_ms: 0,
            candidate_quiet_ms: 0,
            in_speech: false,
            silence_ms: 0,
            utterance_ms: 0,
            last_rms: 0.0,
        }
    }

    pub fn config(&self) -> VadConfig {
        self.cfg
    }

    /// Forget any partial utterance. The learned noise floor is kept.
    pub fn reset(&mut self) {
        self.carry.clear();
        self.clear_utterance();
    }

    fn clear_utterance(&mut self) {
        self.pre.clear();
        self.buffer.clear();
        self.candidate = false;
        self.candidate_voiced_ms = 0;
        self.candidate_quiet_ms = 0;
        self.in_speech = false;
        self.silence_ms = 0;
        self.utterance_ms = 0;
    }

    pub fn in_speech(&self) -> bool {
        self.in_speech
    }

    /// True while speech is starting or under way.
    pub fn busy(&self) -> bool {
        self.in_speech || self.candidate
    }

    pub fn noise_floor(&self) -> f32 {
        self.noise
    }

    pub fn last_level(&self) -> f32 {
        self.last_rms
    }

    pub fn threshold(&self) -> f32 {
        (self.noise * self.cfg.ratio).max(self.cfg.floor)
    }

    /// Feed captured PCM. Returns the most important event seen in this chunk.
    pub fn push(&mut self, pcm: &[u8]) -> VadEvent {
        self.carry.extend_from_slice(pcm);
        let mut event = VadEvent::Quiet;
        let mut offset = 0;
        while self.carry.len() - offset >= FRAME_BYTES {
            let frame = self.carry[offset..offset + FRAME_BYTES].to_vec();
            offset += FRAME_BYTES;
            match self.frame(frame) {
                VadEvent::Utterance(pcm) => {
                    self.carry.drain(..offset);
                    return VadEvent::Utterance(pcm);
                }
                VadEvent::SpeechStarted => event = VadEvent::SpeechStarted,
                VadEvent::Quiet => {}
            }
        }
        self.carry.drain(..offset);
        event
    }

    fn frame(&mut self, frame: Vec<u8>) -> VadEvent {
        let rms = frame_rms(&frame);
        self.last_rms = rms;
        let threshold = self.threshold();
        if self.in_speech {
            self.buffer.extend_from_slice(&frame);
            self.utterance_ms += FRAME_MS;
            // Hysteresis: soft trailing words still count once speech started.
            if rms >= threshold * 0.6 {
                self.silence_ms = 0;
            } else {
                self.silence_ms += FRAME_MS;
            }
            if self.silence_ms >= self.cfg.end_silence_ms
                || self.utterance_ms >= self.cfg.max_utterance_ms
            {
                // Keep about 300 ms of the trailing quiet, drop the rest.
                let keep_quiet_ms = self.silence_ms.min(300);
                let drop_ms = self.silence_ms - keep_quiet_ms;
                let drop_bytes = (drop_ms / FRAME_MS) as usize * FRAME_BYTES;
                let end = self.buffer.len().saturating_sub(drop_bytes);
                let pcm = self.buffer[..end].to_vec();
                self.clear_utterance();
                return VadEvent::Utterance(pcm);
            }
            return VadEvent::Quiet;
        }
        if rms >= threshold {
            if !self.candidate {
                self.candidate = true;
                self.candidate_voiced_ms = 0;
                self.candidate_quiet_ms = 0;
                self.buffer.clear();
                for chunk in self.pre.drain(..) {
                    self.buffer.extend_from_slice(&chunk);
                }
            }
            self.buffer.extend_from_slice(&frame);
            self.candidate_voiced_ms += FRAME_MS;
            if self.candidate_voiced_ms >= self.cfg.min_speech_ms {
                self.in_speech = true;
                self.candidate = false;
                self.silence_ms = 0;
                self.utterance_ms = (self.buffer.len() / FRAME_BYTES) as u32 * FRAME_MS;
                return VadEvent::SpeechStarted;
            }
            return VadEvent::Quiet;
        }
        if self.candidate {
            self.buffer.extend_from_slice(&frame);
            self.candidate_quiet_ms += FRAME_MS;
            if self.candidate_quiet_ms > 200 {
                // A click or a cough, not speech. Treat the frames as room noise.
                self.candidate = false;
                self.buffer.clear();
            }
            return VadEvent::Quiet;
        }
        // Room noise: adapt quickly down, slowly up.
        if rms < self.noise {
            self.noise = self.noise * 0.7 + rms * 0.3;
        } else {
            self.noise = self.noise * 0.97 + rms * 0.03;
        }
        self.noise = self.noise.clamp(20.0, 4_000.0);
        self.pre.push_back(frame);
        let keep = (self.cfg.pre_roll_ms / FRAME_MS).max(1) as usize;
        while self.pre.len() > keep {
            self.pre.pop_front();
        }
        VadEvent::Quiet
    }
}

pub fn frame_rms(pcm: &[u8]) -> f32 {
    let mut sum = 0f64;
    let mut count = 0usize;
    for pair in pcm.chunks_exact(2) {
        let sample = i16::from_le_bytes([pair[0], pair[1]]) as f64;
        sum += sample * sample;
        count += 1;
    }
    if count == 0 {
        0.0
    } else {
        (sum / count as f64).sqrt() as f32
    }
}

/// Loudness summary of a clip, in 16-bit RMS units over 20 ms frames.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    pub overall: f32,
    /// 20th percentile frame RMS: the room.
    pub noise: f32,
    /// 90th percentile frame RMS: the voice.
    pub loud: f32,
    /// Time spent above the silence floor.
    pub voiced_ms: u32,
    pub seconds: f32,
}

pub fn pcm_level(pcm: &[u8], floor: f32) -> Level {
    let mut frames: Vec<f32> = pcm.chunks(FRAME_BYTES).map(frame_rms).collect();
    let overall = frame_rms(pcm);
    let seconds = (pcm.len() / 2) as f32 / SAMPLE_RATE as f32;
    if frames.is_empty() {
        return Level {
            overall,
            noise: 0.0,
            loud: 0.0,
            voiced_ms: 0,
            seconds,
        };
    }
    let unsorted = frames.clone();
    frames.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let pick = |q: f32| frames[((frames.len() - 1) as f32 * q).round() as usize];
    let noise = pick(0.2);
    let loud = pick(0.9);
    let voiced = unsorted.iter().filter(|rms| **rms >= floor).count() as u32;
    Level {
        overall,
        noise,
        loud,
        voiced_ms: voiced * FRAME_MS,
        seconds,
    }
}

/// The silence gate: false for a clip with no real speech in it, so it is
/// never sent to Whisper (which invents phrases like "Thank you." on silence).
pub fn speech_present(pcm: &[u8], floor: f32) -> bool {
    let level = pcm_level(pcm, floor);
    level.voiced_ms >= 160
        && level.loud >= floor
        && (level.loud >= level.noise * 2.0 || level.loud >= floor * 4.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(ms: u32, amp: i32) -> Vec<u8> {
        let n = (SAMPLE_RATE * ms / 1000) as usize;
        let mut out = Vec::with_capacity(n * 2);
        for i in 0..n {
            let t = i as f32 / SAMPLE_RATE as f32;
            let s = (amp as f32 * (2.0 * std::f32::consts::PI * 220.0 * t).sin()) as i16;
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    fn noise(ms: u32, amp: i16) -> Vec<u8> {
        let n = (SAMPLE_RATE * ms / 1000) as usize;
        let mut out = Vec::with_capacity(n * 2);
        let mut seed: u32 = 12345;
        for _ in 0..n {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let r = ((seed >> 16) % (2 * amp as u32 + 1)) as i32 - amp as i32;
            out.extend_from_slice(&(r as i16).to_le_bytes());
        }
        out
    }

    #[test]
    fn utterance_ends_after_trailing_silence_not_on_a_short_pause() {
        let mut vad = Vad::default();
        assert_eq!(vad.push(&noise(1_000, 150)), VadEvent::Quiet);
        assert!(!vad.busy());
        assert_eq!(vad.push(&tone(600, 6_000)), VadEvent::SpeechStarted);
        // A 500 ms pause mid-sentence does not end the utterance.
        assert_eq!(vad.push(&noise(500, 150)), VadEvent::Quiet);
        assert_eq!(vad.push(&tone(400, 6_000)), VadEvent::Quiet);
        let mut got = None;
        for _ in 0..20 {
            if let VadEvent::Utterance(pcm) = vad.push(&noise(100, 150)) {
                got = Some(pcm);
                break;
            }
        }
        let pcm = got.expect("utterance after trailing silence");
        let secs = (pcm.len() / 2) as f32 / SAMPLE_RATE as f32;
        assert!(secs > 1.5 && secs < 2.4, "{secs}");
        assert!(!vad.busy());
    }

    #[test]
    fn clicks_and_room_noise_are_not_speech() {
        let mut vad = Vad::default();
        assert_eq!(vad.push(&noise(2_000, 400)), VadEvent::Quiet);
        // A 60 ms click.
        assert_eq!(vad.push(&tone(60, 9_000)), VadEvent::Quiet);
        for _ in 0..10 {
            assert_eq!(vad.push(&noise(200, 400)), VadEvent::Quiet);
        }
        assert!(!vad.in_speech());
    }

    #[test]
    fn silence_gate_rejects_near_silent_clips() {
        assert!(!speech_present(&noise(1_700, 250), 300.0));
        assert!(!speech_present(&vec![0u8; 32_000], 300.0));
        let mut speech = noise(300, 150);
        speech.extend(tone(800, 4_000));
        speech.extend(noise(300, 150));
        assert!(speech_present(&speech, 300.0));
    }
}
