//! DMA boundary fuzzer with deterministic minimal counterexample reducer.

use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::http;
use crate::json::{self, Json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DmaCase {
    pub label: String,
    pub length_bytes: usize,
    pub offset_bytes: usize,
    pub burst_bytes: usize,
    pub tlast_gap: usize,
    pub stall_cycles: usize,
    pub reset_between: bool,
}

impl DmaCase {
    pub fn crosses_4k(&self) -> bool {
        let start = self.offset_bytes;
        let end = start.saturating_add(self.length_bytes);
        (start / 4096) != (end.saturating_sub(1) / 4096) && self.length_bytes > 0
    }

    pub fn to_json(&self) -> Json {
        json::obj(vec![
            ("label", Json::String(self.label.clone())),
            ("length_bytes", Json::Number(self.length_bytes as f64)),
            ("offset_bytes", Json::Number(self.offset_bytes as f64)),
            ("burst_bytes", Json::Number(self.burst_bytes as f64)),
            ("tlast_gap", Json::Number(self.tlast_gap as f64)),
            ("stall_cycles", Json::Number(self.stall_cycles as f64)),
            ("reset_between", Json::Bool(self.reset_between)),
        ])
    }
}

#[derive(Debug, Clone)]
pub struct FuzzOutcome {
    pub total_cases: usize,
    pub passed: usize,
    pub failures: usize,
    pub first_failure: Option<DmaCase>,
    pub first_reason: Option<String>,
    pub minimized: Option<DmaCase>,
    pub repro_script: Option<String>,
    pub dma_status: Option<Json>,
}

impl FuzzOutcome {
    pub fn to_json(&self) -> Json {
        json::obj(vec![
            ("schema_version", Json::String("1.0".into())),
            ("status", Json::String(if self.failures == 0 { "PASS" } else { "FAIL" }.into())),
            ("total_cases", Json::Number(self.total_cases as f64)),
            ("passed", Json::Number(self.passed as f64)),
            ("failures", Json::Number(self.failures as f64)),
            (
                "first_failure",
                self.first_failure.as_ref().map(|c| c.to_json()).unwrap_or(Json::Null),
            ),
            (
                "first_reason",
                self.first_reason.as_ref().map(|s| Json::String(s.clone())).unwrap_or(Json::Null),
            ),
            (
                "minimized",
                self.minimized.as_ref().map(|c| c.to_json()).unwrap_or(Json::Null),
            ),
            (
                "repro_script",
                self.repro_script.as_ref().map(|s| Json::String(s.clone())).unwrap_or(Json::Null),
            ),
            (
                "dma_status",
                self.dma_status.clone().unwrap_or(Json::Null),
            ),
        ])
    }
}

/// Deterministic suite covering common real-world AXI DMA failure modes.
pub fn default_cases(max_cases: usize) -> Vec<DmaCase> {
    let mut cases = vec![
        DmaCase {
            label: "aligned-64b".into(),
            length_bytes: 64,
            offset_bytes: 0,
            burst_bytes: 64,
            tlast_gap: 0,
            stall_cycles: 0,
            reset_between: false,
        },
        DmaCase {
            label: "aligned-512b".into(),
            length_bytes: 512,
            offset_bytes: 64,
            burst_bytes: 128,
            tlast_gap: 0,
            stall_cycles: 1,
            reset_between: false,
        },
        DmaCase {
            label: "unaligned-len-13b".into(),
            length_bytes: 13,
            offset_bytes: 0,
            burst_bytes: 16,
            tlast_gap: 0,
            stall_cycles: 0,
            reset_between: false,
        },
        DmaCase {
            label: "unaligned-offset-3b".into(),
            length_bytes: 64,
            offset_bytes: 3,
            burst_bytes: 64,
            tlast_gap: 0,
            stall_cycles: 2,
            reset_between: false,
        },
        DmaCase {
            label: "cross-4k-boundary".into(),
            length_bytes: 256,
            offset_bytes: 4032,
            burst_bytes: 256,
            tlast_gap: 0,
            stall_cycles: 0,
            reset_between: false,
        },
        DmaCase {
            label: "cross-4k-with-stall-reset".into(),
            length_bytes: 1024,
            offset_bytes: 3584,
            burst_bytes: 512,
            tlast_gap: 1,
            stall_cycles: 8,
            reset_between: true,
        },
        DmaCase {
            label: "missing-tlast-gap".into(),
            length_bytes: 128,
            offset_bytes: 0,
            burst_bytes: 64,
            tlast_gap: 2,
            stall_cycles: 4,
            reset_between: false,
        },
        DmaCase {
            label: "large-burst-4096b".into(),
            length_bytes: 4096,
            offset_bytes: 128,
            burst_bytes: 1024,
            tlast_gap: 0,
            stall_cycles: 16,
            reset_between: true,
        },
    ];
    cases.truncate(max_cases.max(1));
    cases
}

/// Shrink a failing DMA case toward the smallest failing reproduction.
pub fn minimize_case<F>(failing: &DmaCase, mut is_failing: F) -> DmaCase
where
    F: FnMut(&DmaCase) -> bool,
{
    let mut best = failing.clone();

    // 1. Drop reset_between if unnecessary
    if best.reset_between {
        let mut cand = best.clone();
        cand.reset_between = false;
        if is_failing(&cand) {
            best = cand;
        }
    }

    // 2. Shrink stall_cycles to 0 if possible
    if best.stall_cycles > 0 {
        let mut cand = best.clone();
        cand.stall_cycles = 0;
        if is_failing(&cand) {
            best = cand;
        }
    }

    // 3. Shrink tlast_gap to 0 if possible
    if best.tlast_gap > 0 {
        let mut cand = best.clone();
        cand.tlast_gap = 0;
        if is_failing(&cand) {
            best = cand;
        }
    }

    // 4. Shrink length_bytes via binary search while preserving failure
    let mut lo = 1usize;
    let mut hi = best.length_bytes;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let mut cand = best.clone();
        cand.length_bytes = mid;
        if is_failing(&cand) {
            best = cand;
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }

    // 5. Try aligning offset to 0 or 4095 (minimal 4K crossing start)
    for try_offset in [0usize, 4092, 4094, 4095] {
        if try_offset < best.offset_bytes {
            let mut cand = best.clone();
            cand.offset_bytes = try_offset;
            if is_failing(&cand) {
                best = cand;
                break;
            }
        }
    }

    // 6. Shrink burst_bytes down to minimum failing value
    for try_burst in [16usize, 32, 64, 128, 256] {
        if try_burst < best.burst_bytes {
            let mut cand = best.clone();
            cand.burst_bytes = try_burst;
            if is_failing(&cand) {
                best = cand;
                break;
            }
        }
    }

    best.label = format!("minimized({})", failing.label);
    best
}

pub fn run_fuzzer(
    host: &str,
    max_cases: usize,
    timeout: Duration,
    repro_out: Option<&Path>,
) -> Result<FuzzOutcome, String> {
    let cases = default_cases(max_cases);
    let mut passed = 0usize;
    let mut failures = 0usize;
    let mut first_failure: Option<DmaCase> = None;
    let mut first_reason: Option<String> = None;
    let mut dma_status: Option<Json> = None;

    for case in &cases {
        match probe_case(host, case, timeout) {
            Ok(()) => passed += 1,
            Err((reason, status)) => {
                failures += 1;
                if first_failure.is_none() {
                    first_failure = Some(case.clone());
                    first_reason = Some(reason);
                    dma_status = status;
                }
            }
        }
    }

    let minimized = first_failure.as_ref().map(|fail| {
        minimize_case(fail, |cand| probe_case(host, cand, timeout).is_err())
    });

    let mut repro_script_path: Option<String> = None;
    if let (Some(min_case), Some(out_path)) = (&minimized, repro_out) {
        let script = emit_repro_python(host, min_case, first_reason.as_deref().unwrap_or("DMA fault"));
        fs::write(out_path, script)
            .map_err(|e| format!("failed to write repro script '{}': {e}", out_path.display()))?;
        repro_script_path = Some(out_path.display().to_string());
    }

    Ok(FuzzOutcome {
        total_cases: cases.len(),
        passed,
        failures,
        first_failure,
        first_reason,
        minimized,
        repro_script: repro_script_path,
        dma_status,
    })
}

fn probe_case(host: &str, case: &DmaCase, timeout: Duration) -> Result<(), (String, Option<Json>)> {
    let body = case.to_json().to_json_compact();
    let (status, resp) = http::post_json(host, "/dma/probe", &body, timeout)
        .map_err(|e| (e, None))?;
    let parsed = json::parse(&resp).ok();
    if status == 200 {
        let ok = parsed
            .as_ref()
            .and_then(|j| j.get("ok"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if ok {
            return Ok(());
        }
    }
    let reason = parsed
        .as_ref()
        .and_then(|j| j.get("reason"))
        .and_then(|v| v.as_str())
        .unwrap_or("DMA transfer fault")
        .to_string();
    let dma_state = parsed.as_ref().and_then(|j| j.get("dma_status")).cloned();
    Err((reason, dma_state))
}

pub fn emit_repro_python(host: &str, case: &DmaCase, reason: &str) -> String {
    format!(
        r#"#!/usr/bin/env python3
"""Minimal DMA fault reproducer generated by fpga-hil.

Trigger reason: {reason}
"""
import json
import urllib.request

HOST = "http://{host}"
CASE = json.loads(r'''{case_json}''')

req = urllib.request.Request(
    f"{{HOST}}/dma/probe",
    data=json.dumps(CASE).encode("utf-8"),
    headers={{"Content-Type": "application/json"}},
    method="POST",
)
try:
    with urllib.request.urlopen(req, timeout=5) as resp:
        print(resp.status, resp.read().decode("utf-8"))
except urllib.error.HTTPError as exc:
    print(exc.code, exc.read().decode("utf-8"))
    raise SystemExit(1)
"#,
        case_json = case.to_json().to_json_pretty()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimizes_4k_crossing_bug() {
        let orig = DmaCase {
            label: "cross-4k-with-stall-reset".into(),
            length_bytes: 1024,
            offset_bytes: 3584,
            burst_bytes: 512,
            tlast_gap: 1,
            stall_cycles: 8,
            reset_between: true,
        };
        let min = minimize_case(&orig, |c| c.crosses_4k());
        assert!(min.crosses_4k());
        assert!(!min.reset_between);
        assert_eq!(min.stall_cycles, 0);
        assert_eq!(min.tlast_gap, 0);
        assert!(min.length_bytes < orig.length_bytes);
    }
}
