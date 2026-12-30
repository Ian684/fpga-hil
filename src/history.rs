//! Append-only JSONL HIL history ledger and regression detector.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::json::{self, Json};
use crate::ppa::PpaMetrics;

#[derive(Debug, Clone)]
pub struct RunRecord {
    pub timestamp_utc: u64,
    pub git_commit: String,
    pub project: String,
    pub board: String,
    pub mode: String,
    pub hw_verified: bool,
    pub status: String,
    pub bundle_sha256: String,
    pub total_tests: u64,
    pub passed_tests: u64,
    pub failed_tests: u64,
    pub avg_latency_ms: f64,
    pub max_latency_ms: f64,
    pub temp_c: f64,
    pub ppa: PpaMetrics,
}

impl RunRecord {
    pub fn to_json(&self) -> Json {
        json::obj(vec![
            ("schema_version", Json::String("1.0".into())),
            ("timestamp_utc", Json::Number(self.timestamp_utc as f64)),
            ("git_commit", Json::String(self.git_commit.clone())),
            ("project", Json::String(self.project.clone())),
            ("board", Json::String(self.board.clone())),
            ("mode", Json::String(self.mode.clone())),
            ("hw_verified", Json::Bool(self.hw_verified)),
            ("status", Json::String(self.status.clone())),
            ("bundle_sha256", Json::String(self.bundle_sha256.clone())),
            ("total_tests", Json::Number(self.total_tests as f64)),
            ("passed_tests", Json::Number(self.passed_tests as f64)),
            ("failed_tests", Json::Number(self.failed_tests as f64)),
            ("avg_latency_ms", Json::Number((self.avg_latency_ms * 1000.0).round() / 1000.0)),
            ("max_latency_ms", Json::Number((self.max_latency_ms * 1000.0).round() / 1000.0)),
            ("temp_c", Json::Number((self.temp_c * 10.0).round() / 10.0)),
            ("ppa", self.ppa.to_json()),
        ])
    }

    pub fn from_json(j: &Json) -> Option<Self> {
        let mode = j.get("mode").and_then(|v| v.as_str()).unwrap_or("mock").to_string();
        let hw_verified = j.get("hw_verified").and_then(|v| v.as_bool()).unwrap_or(false);
        let ppa = match j.get("ppa") {
            Some(p) => PpaMetrics {
                wns_ns: p.get("wns_ns").and_then(|v| v.as_f64()),
                fmax_mhz: p.get("fmax_mhz").and_then(|v| v.as_f64()),
                lut: p.get("lut").and_then(|v| v.as_u64()),
                ff: p.get("ff").and_then(|v| v.as_u64()),
                bram: p.get("bram").and_then(|v| v.as_u64()),
                dsp: p.get("dsp").and_then(|v| v.as_u64()),
            },
            None => PpaMetrics::default(),
        };
        Some(Self {
            timestamp_utc: j.get("timestamp_utc")?.as_u64()?,
            git_commit: j.get("git_commit")?.as_str()?.into(),
            project: j.get("project")?.as_str()?.into(),
            board: j.get("board")?.as_str()?.into(),
            mode,
            hw_verified,
            status: j.get("status")?.as_str()?.into(),
            bundle_sha256: j.get("bundle_sha256")?.as_str()?.into(),
            total_tests: j.get("total_tests")?.as_u64()?,
            passed_tests: j.get("passed_tests")?.as_u64()?,
            failed_tests: j.get("failed_tests")?.as_u64()?,
            avg_latency_ms: j.get("avg_latency_ms")?.as_f64()?,
            max_latency_ms: j.get("max_latency_ms")?.as_f64()?,
            temp_c: j.get("temp_c").and_then(|v| v.as_f64()).unwrap_or(0.0),
            ppa,
        })
    }
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn current_git_commit() -> String {
    Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

pub fn append(path: &Path, rec: &RunRecord) -> Result<(), String> {
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("failed to open history '{}': {e}", path.display()))?;
    writeln!(f, "{}", rec.to_json().to_json_compact())
        .map_err(|e| format!("failed to append history: {e}"))
}

pub fn load(path: &Path) -> Result<Vec<RunRecord>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content = fs::read_to_string(path)
        .map_err(|e| format!("failed to read history '{}': {e}", path.display()))?;
    let mut out = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(j) = json::parse(trimmed) {
            if let Some(rec) = RunRecord::from_json(&j) {
                out.push(rec);
            }
        }
    }
    Ok(out)
}

/// Returns `Some(pct_change)` when latest average latency exceeds baseline by more than `threshold_pct`.
pub fn detect_latency_regression(
    baseline: &RunRecord,
    latest: &RunRecord,
    threshold_pct: f64,
) -> Option<f64> {
    if baseline.avg_latency_ms <= 0.0 {
        return None;
    }
    let pct = ((latest.avg_latency_ms - baseline.avg_latency_ms) / baseline.avg_latency_ms) * 100.0;
    if pct > threshold_pct {
        Some(pct)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(lat: f64) -> RunRecord {
        RunRecord {
            timestamp_utc: 1,
            git_commit: "abc1234".into(),
            project: "fault-v".into(),
            board: "pynq-z2".into(),
            mode: "mock".into(),
            hw_verified: false,
            status: "PASS".into(),
            bundle_sha256: "00".into(),
            total_tests: 1,
            passed_tests: 1,
            failed_tests: 0,
            avg_latency_ms: lat,
            max_latency_ms: lat,
            temp_c: 48.0,
            ppa: PpaMetrics::default(),
        }
    }

    #[test]
    fn regression_threshold_check() {
        assert!(detect_latency_regression(&mk(10.0), &mk(10.4), 5.0).is_none());
        let reg = detect_latency_regression(&mk(10.0), &mk(12.0), 5.0).unwrap();
        assert!((reg - 20.0).abs() < 1e-6);
    }
}
