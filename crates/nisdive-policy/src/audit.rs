use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::clock::Clock;
use crate::error::PolicyError;
use crate::store::ensure_lane_dir;
use nisdive_schema::LaneId;

pub trait AuditSink: Send {
    fn record(
        &mut self,
        kind: &str,
        summary: &str,
        fields: BTreeMap<String, Value>,
    ) -> Result<u64, PolicyError>;
    fn entries(&self) -> u64;
    fn verify_chain(&self) -> Result<(), PolicyError>;
    fn location(&self) -> &Path;
}

pub struct FileAudit {
    path: PathBuf,
    file: File,
    prev: String,
    seq: u64,
    lane: String,
    clock: Arc<dyn Clock>,
}

impl FileAudit {
    pub fn open(home: &Path, lane: LaneId, clock: Arc<dyn Clock>) -> Result<Self, PolicyError> {
        let dir = ensure_lane_dir(home, lane)?;
        let path = dir.join("audit.jsonl");
        let (seq, prev) = verify_file(&path)?;
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(&path)?;
        Ok(Self {
            path,
            file,
            prev,
            seq,
            lane: lane.as_str().to_string(),
            clock,
        })
    }
}

impl AuditSink for FileAudit {
    fn record(
        &mut self,
        kind: &str,
        summary: &str,
        fields: BTreeMap<String, Value>,
    ) -> Result<u64, PolicyError> {
        check_safe(kind, summary, &fields)?;
        let seq = self.seq + 1;
        let body = AuditBody {
            seq,
            prev: self.prev.clone(),
            time_unix_ms: u64::try_from(self.clock.now_unix_ms()).unwrap_or(u64::MAX),
            lane: self.lane.clone(),
            kind: kind.to_string(),
            summary: summary.to_string(),
            fields,
        };
        let hash = hash_body(&body)?;
        let stored = StoredAudit {
            seq: body.seq,
            prev: body.prev,
            time_unix_ms: body.time_unix_ms,
            lane: body.lane,
            kind: body.kind,
            summary: body.summary,
            fields: body.fields,
            hash: hash.clone(),
        };
        let line = serde_json::to_string(&stored)
            .map_err(|err| PolicyError::Audit(format!("could not encode record: {err}")))?;
        self.file
            .write_all(line.as_bytes())
            .and_then(|_| self.file.write_all(b"\n"))
            .and_then(|_| self.file.flush())
            .and_then(|_| self.file.sync_all())?;
        self.prev = hash;
        self.seq = seq;
        Ok(seq)
    }

    fn entries(&self) -> u64 {
        self.seq
    }

    fn verify_chain(&self) -> Result<(), PolicyError> {
        verify_file(&self.path).map(|_| ())
    }

    fn location(&self) -> &Path {
        &self.path
    }
}

#[derive(Serialize)]
struct AuditBody {
    seq: u64,
    prev: String,
    time_unix_ms: u64,
    lane: String,
    kind: String,
    summary: String,
    fields: BTreeMap<String, Value>,
}

#[derive(Serialize, Deserialize)]
struct StoredAudit {
    seq: u64,
    prev: String,
    time_unix_ms: u64,
    lane: String,
    kind: String,
    summary: String,
    fields: BTreeMap<String, Value>,
    hash: String,
}

fn verify_file(path: &Path) -> Result<(u64, String), PolicyError> {
    if !path.exists() {
        return Ok((0, "genesis".into()));
    }
    let text = fs::read_to_string(path)?;
    if text.trim().is_empty() {
        return Ok((0, "genesis".into()));
    }
    let mut prev = "genesis".to_string();
    let mut seq = 0u64;
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let stored: StoredAudit = serde_json::from_str(line)
            .map_err(|_| PolicyError::Audit("a line is not a NisDive audit record".into()))?;
        if stored.seq != seq + 1 || stored.prev != prev {
            return Err(PolicyError::Audit(
                "the hash chain does not link, and NisDive will not rewrite it".into(),
            ));
        }
        let body = AuditBody {
            seq: stored.seq,
            prev: stored.prev.clone(),
            time_unix_ms: stored.time_unix_ms,
            lane: stored.lane.clone(),
            kind: stored.kind.clone(),
            summary: stored.summary.clone(),
            fields: stored.fields.clone(),
        };
        let hash = hash_body(&body)?;
        if hash != stored.hash {
            return Err(PolicyError::Audit(
                "a record hash does not match, and NisDive will not rewrite it".into(),
            ));
        }
        prev = stored.hash;
        seq = stored.seq;
    }
    Ok((seq, prev))
}

fn hash_body(body: &AuditBody) -> Result<String, PolicyError> {
    let bytes = serde_json::to_vec(body)
        .map_err(|err| PolicyError::Audit(format!("could not hash record: {err}")))?;
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push(HEX[(byte >> 4) as usize] as char);
        hex.push(HEX[(byte & 0x0f) as usize] as char);
    }
    Ok(hex)
}

const HEX: &[u8; 16] = b"0123456789abcdef";

fn check_safe(
    kind: &str,
    summary: &str,
    fields: &BTreeMap<String, Value>,
) -> Result<(), PolicyError> {
    if kind.len() > 40 || summary.len() > 160 || summary.contains('\n') || kind.contains('\n') {
        return Err(PolicyError::Audit(
            "refused to write an unsafe audit summary".into(),
        ));
    }
    const BANNED: &[&str] = &[
        "text",
        "token",
        "display_token",
        "window_title",
        "control_name",
        "password",
        "pixels",
        "typed",
        "foreground_process",
        "pattern",
        "title",
        "chord_raw",
    ];
    for (key, value) in fields {
        if BANNED.contains(&key.as_str()) {
            return Err(PolicyError::Audit(
                "refused to write a secret-bearing audit field".into(),
            ));
        }
        if !value_ok(value) {
            return Err(PolicyError::Audit(
                "refused to write an audit field that is too large".into(),
            ));
        }
    }
    Ok(())
}

fn value_ok(value: &Value) -> bool {
    match value {
        Value::String(text) => text.len() <= 80 && !text.contains('\n') && !text.contains('\r'),
        Value::Number(_) | Value::Bool(_) | Value::Null => true,
        Value::Array(items) => items.len() <= 8 && items.iter().all(value_ok),
        Value::Object(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ManualClock;
    use nisdive_schema::LaneId;
    use serde_json::json;
    use std::sync::Arc;

    #[test]
    fn rejects_fields_that_could_carry_secrets() {
        let dir = std::env::temp_dir().join(format!("nisdive-audit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let clock = Arc::new(ManualClock::new(1));
        let mut audit = FileAudit::open(&dir, LaneId::Personal, clock).unwrap();
        let mut fields = BTreeMap::new();
        fields.insert("window_title".into(), json!("PATIENT"));
        let err = audit.record("decision", "no", fields).unwrap_err();
        assert!(err.to_string().contains("secret"));
        assert_eq!(audit.entries(), 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
