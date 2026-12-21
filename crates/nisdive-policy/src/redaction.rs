/// A captured frame before any pixel redaction.
///
/// Phase 1 never attaches pixel bytes. The field is part of the hook so a
/// later perception phase can pass bytes through the same gate.
pub struct CapturedFrame {
    pub process: String,
    pub window_title: String,
    pub width: u32,
    pub height: u32,
    pub pixels: Option<Vec<u8>>,
}

pub enum CaptureVerdict {
    Allowed,
    Blocked { rule_id: String },
}

pub enum RedactionOutcome {
    Released { redacted: bool },
    Withheld { reason: String },
}

pub trait RedactionHook: Send {
    fn redact(&mut self, frame: &CapturedFrame, verdict: &CaptureVerdict) -> RedactionOutcome;
}

/// Default hook: never-capture frames stay withheld, and raw pixels are not
/// released in Phase 1 even for an ordinary window.
pub struct DefaultRedactionHook;

impl RedactionHook for DefaultRedactionHook {
    fn redact(&mut self, frame: &CapturedFrame, verdict: &CaptureVerdict) -> RedactionOutcome {
        match verdict {
            CaptureVerdict::Blocked { rule_id } => RedactionOutcome::Withheld {
                reason: format!("never_capture:{rule_id}"),
            },
            CaptureVerdict::Allowed => {
                if frame.pixels.is_some() {
                    RedactionOutcome::Withheld {
                        reason: "pixels_not_released_in_phase_1".into(),
                    }
                } else {
                    RedactionOutcome::Released { redacted: false }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CaptureVerdict, CapturedFrame, DefaultRedactionHook, RedactionHook, RedactionOutcome,
    };

    #[test]
    fn default_hook_withholds_pixels_and_blocked_frames() {
        let mut hook = DefaultRedactionHook;
        let blocked = hook.redact(
            &frame(None),
            &CaptureVerdict::Blocked {
                rule_id: "seed.clinical.ehr".into(),
            },
        );
        assert!(matches!(blocked, RedactionOutcome::Withheld { .. }));
        let pixels = hook.redact(&frame(Some(vec![1, 2, 3, 4])), &CaptureVerdict::Allowed);
        assert!(matches!(pixels, RedactionOutcome::Withheld { .. }));
        let meta = hook.redact(&frame(None), &CaptureVerdict::Allowed);
        assert!(matches!(
            meta,
            RedactionOutcome::Released { redacted: false }
        ));
    }

    fn frame(pixels: Option<Vec<u8>>) -> CapturedFrame {
        CapturedFrame {
            process: "notepad.exe".into(),
            window_title: "Untitled".into(),
            width: 4,
            height: 4,
            pixels,
        }
    }
}
