//! Board-aware AXI DMA boundary fuzzer with deterministic minimal counterexample reducer
//! and optional `ila-digest` JSON correlation.

use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::http;
use crate::json::{self, Json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DmaCase {
    pub label: String,
    pub board: String,
    pub addr_width: u32,
    pub length_bytes: usize,
    pub offset_bytes: usize,
    pub burst_bytes: usize,
    pub tlast_gap: usize,
    pub stall_cycles: usize,
    pub cache_dirty: bool,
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
            ("board", Json::String(self.board.clone())),
            ("addr_width", Json::Number(self.addr_width as f64)),
            ("length_bytes", Json::Number(self.length_bytes as f64)),
            ("offset_bytes", Json::Number(self.offset_bytes as f64)),
            ("burst_bytes", Json::Number(self.burst_bytes as f64)),
            ("tlast_gap", Json::Number(self.tlast_gap as f64)),
            ("stall_cycles", Json::Number(self.stall_cycles as f64)),
            ("cache_dirty", Json::Bool(self.cache_dirty)),
            ("reset_between", Json::Bool(self.reset_between)),
        ])
    }
}

#[derive(Debug, Clone)]
pub struct FaultCluster {
    pub fault_code: String,
    pub reason: String,
    pub count: usize,
    pub sample: DmaCase,
    pub minimized: DmaCase,
    pub repro_script: Option<String>,
    pub dma_status: Option<Json>,
}

impl FaultCluster {
    pub fn to_json(&self) -> Json {
        json::obj(vec![
            ("fault_code", Json::String(self.fault_code.clone())),
            ("reason", Json::String(self.reason.clone())),
            ("count", Json::Number(self.count as f64)),
            ("sample", self.sample.to_json()),
            ("minimized", self.minimized.to_json()),
            ("repro_script", self.repro_script.as_ref().map(|s| Json::String(s.clone())).unwrap_or(Json::Null)),
            ("dma_status", self.dma_status.clone().unwrap_or(Json::Null)),
        ])
    }
}

#[derive(Debug, Clone)]
pub struct FuzzOutcome {
    pub board: String,
    pub seed: Option<u64>,
    pub random_count: usize,
    pub total_cases: usize,
    pub passed: usize,
    pub failures: usize,
    pub first_failure: Option<DmaCase>,
    pub first_reason: Option<String>,
    pub minimized: Option<DmaCase>,
    pub repro_script: Option<String>,
    pub dma_status: Option<Json>,
    pub ila_correlation: Option<Json>,
    pub fault_clusters: Vec<FaultCluster>,
}

/// Deterministic `xorshift64*` PRNG for reproducible property-based DMA fuzzing.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9e37_79b9_7f4a_7c15 } else { seed })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn range(&mut self, max_exclusive: usize) -> usize {
        if max_exclusive == 0 { 0 } else { (self.next_u64() as usize) % max_exclusive }
    }
}

pub fn random_cases(board: &str, seed: u64, count: usize) -> Vec<DmaCase> {
    let mut rng = Rng::new(seed);
    let addr_width = if board == "pynq-zu" { 64 } else { 32 };
    let bursts = if board == "pynq-zu" {
        &[16usize, 32, 64, 128, 256, 512, 1024, 2048, 4096][..]
    } else {
        &[16usize, 32, 64, 128, 256, 512, 1024][..]
    };
    let offsets = [0usize, 1, 3, 7, 16, 32, 63, 4032, 4092, 4095, 65500];
    let lengths = [1usize, 7, 13, 32, 64, 65, 128, 256, 513, 1024, 2048, 4096];

    (0..count)
        .map(|i| {
            let offset_bytes = offsets[rng.range(offsets.len())] + rng.range(16);
            let length_bytes = lengths[rng.range(lengths.len())] + rng.range(32);
            let burst_bytes = bursts[rng.range(bursts.len())];
            let stall_cycles = if rng.range(4) == 0 { 1 + rng.range(16) } else { 0 };
            let tlast_gap = if rng.range(8) == 0 { 1 + rng.range(4) } else { 0 };
            let cache_dirty = rng.range(5) == 0;
            let reset_between = rng.range(6) == 0;
            DmaCase {
                label: format!("rand-s{seed}-{i}"),
                board: board.into(),
                addr_width,
                length_bytes,
                offset_bytes,
                burst_bytes,
                tlast_gap,
                stall_cycles,
                cache_dirty,
                reset_between,
            }
        })
        .collect()
}

impl FuzzOutcome {
    pub fn to_json(&self) -> Json {
        json::obj(vec![
            ("schema_version", Json::String("1.0".into())),
            ("board", Json::String(self.board.clone())),
            ("seed", self.seed.map(|s| Json::Number(s as f64)).unwrap_or(Json::Null)),
            ("random_count", Json::Number(self.random_count as f64)),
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
            (
                "ila_correlation",
                self.ila_correlation.clone().unwrap_or(Json::Null),
            ),
            (
                "fault_clusters",
                Json::Array(self.fault_clusters.iter().map(|c| c.to_json()).collect()),
            ),
        ])
    }
}

/// Deterministic suite tailored for `pynq-z2` (32-bit DMA) and `pynq-zu` (64-bit DMA).
pub fn default_cases(board: &str, max_cases: usize) -> Vec<DmaCase> {
    let addr_width = if board == "pynq-zu" { 64 } else { 32 };
    let max_burst = if board == "pynq-zu" { 4096 } else { 1024 };
    let mk = |label: &str, len: usize, off: usize, burst: usize, tlast_gap: usize, stall: usize, cache_dirty: bool, reset: bool| DmaCase {
        label: label.into(),
        board: board.into(),
        addr_width,
        length_bytes: len,
        offset_bytes: off,
        burst_bytes: burst,
        tlast_gap,
        stall_cycles: stall,
        cache_dirty,
        reset_between: reset,
    };

    let mut cases = vec![
        mk("aligned-64b", 64, 0, 64, 0, 0, false, false),
        mk("aligned-512b", 512, 64, 128, 0, 1, false, false),
        mk("unaligned-len-13b", 13, 0, 16, 0, 0, false, false),
        mk("unaligned-offset-3b", 64, 3, 64, 0, 2, false, false),
        mk("cache-dirty-line", 128, 32, 64, 0, 0, true, false),
        mk("cross-4k-boundary", 256, 4032, 256, 0, 0, false, false),
        mk("cross-4k-with-stall-reset", 1024, 3584, 512, 1, 8, true, true),
        mk("missing-tlast-gap", 128, 0, 64, 2, 4, false, false),
        mk("max-burst-stress", 4096, 128, max_burst, 0, 16, true, true),
    ];
    cases.truncate(max_cases.max(1));
    cases
}

/// Shrink a failing DMA case toward the smallest reproducible trigger.
pub fn minimize_case<F>(failing: &DmaCase, mut is_failing: F) -> DmaCase
where
    F: FnMut(&DmaCase) -> bool,
{
    let mut best = failing.clone();

    if best.reset_between {
        let mut cand = best.clone();
        cand.reset_between = false;
        if is_failing(&cand) {
            best = cand;
        }
    }
    if best.cache_dirty {
        let mut cand = best.clone();
        cand.cache_dirty = false;
        if is_failing(&cand) {
            best = cand;
        }
    }
    if best.stall_cycles > 0 {
        let mut cand = best.clone();
        cand.stall_cycles = 0;
        if is_failing(&cand) {
            best = cand;
        }
    }
    if best.tlast_gap > 0 {
        let mut cand = best.clone();
        cand.tlast_gap = 0;
        if is_failing(&cand) {
            best = cand;
        }
    }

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

pub fn load_ila_correlation(path: &Path) -> Result<Json, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("failed to read ILA digest '{}': {e}", path.display()))?;
    let j = json::parse(&text)
        .map_err(|e| format!("invalid ILA digest JSON '{}': {e}", path.display()))?;
    let status = j
        .get("status")
        .or_else(|| j.get("verdict"))
        .cloned()
        .unwrap_or(Json::String("unknown".into()));
    let stalls = j
        .get("stall_cycles")
        .or_else(|| j.get("summary").and_then(|s| s.get("stall_cycles")))
        .cloned()
        .unwrap_or(Json::Null);
    let deadlock = j
        .get("deadlock")
        .or_else(|| j.get("summary").and_then(|s| s.get("deadlock")))
        .cloned()
        .unwrap_or(Json::Null);
    let first_stall = j
        .get("first_stall_cycle")
        .or_else(|| j.get("summary").and_then(|s| s.get("first_stall_cycle")))
        .cloned()
        .unwrap_or(Json::Null);
    Ok(json::obj(vec![
        ("source", Json::String(path.display().to_string())),
        ("status", status),
        ("deadlock", deadlock),
        ("stall_cycles", stalls),
        ("first_stall_cycle", first_stall),
    ]))
}

pub fn run_fuzzer(
    host: &str,
    board: &str,
    max_cases: usize,
    token: Option<&str>,
    timeout: Duration,
    repro_out: Option<&Path>,
    ila_path: Option<&Path>,
    all_faults: bool,
    seed: Option<u64>,
    random_count: usize,
) -> Result<FuzzOutcome, String> {
    let mut cases = default_cases(board, max_cases);
    if random_count > 0 {
        let s = seed.unwrap_or(42);
        cases.extend(random_cases(board, s, random_count));
    }
    let mut passed = 0usize;
    let mut failures = 0usize;
    let mut first_failure: Option<DmaCase> = None;
    let mut first_reason: Option<String> = None;
    let mut dma_status: Option<Json> = None;
    let mut groups: Vec<(String, String, usize, DmaCase, Option<Json>)> = Vec::new();

    for case in &cases {
        match probe_case(host, case, token, timeout) {
            Ok(()) => passed += 1,
            Err((reason, status)) => {
                failures += 1;
                let code = status
                    .as_ref()
                    .and_then(|s| s.get("err_decode").and_then(|v| v.as_str()))
                    .unwrap_or("DMA_FAULT")
                    .to_string();
                if first_failure.is_none() {
                    first_failure = Some(case.clone());
                    first_reason = Some(reason.clone());
                    dma_status = status.clone();
                }
                if let Some(entry) = groups.iter_mut().find(|g| g.0 == code) {
                    entry.2 += 1;
                } else {
                    groups.push((code, reason, 1, case.clone(), status));
                }
            }
        }
    }

    let mut fault_clusters = Vec::new();
    let mut first_repro_path: Option<String> = None;
    let mut first_minimized: Option<DmaCase> = None;

    for (idx, (code, reason, count, sample, status)) in groups.into_iter().enumerate() {
        if !all_faults && idx > 0 {
            continue;
        }
        let target_code = code.clone();
        let min_case = minimize_case(&sample, |cand| {
            match probe_case(host, cand, token, timeout) {
                Ok(()) => false,
                Err((_, st)) => {
                    let got = st
                        .as_ref()
                        .and_then(|s| s.get("err_decode").and_then(|v| v.as_str()))
                        .unwrap_or("DMA_FAULT");
                    got == target_code || !all_faults
                }
            }
        });

        let repro_path = if let Some(out_path) = repro_out {
            let dest = if all_faults {
                let stem = out_path.file_stem().and_then(|s| s.to_str()).unwrap_or("repro_dma");
                let parent = out_path.parent().unwrap_or_else(|| Path::new("."));
                parent.join(format!("{stem}_{}.py", code.to_ascii_lowercase()))
            } else {
                out_path.to_path_buf()
            };
            let script = emit_repro_python(host, &min_case, &reason);
            fs::write(&dest, script)
                .map_err(|e| format!("failed to write repro script '{}': {e}", dest.display()))?;
            Some(dest.display().to_string())
        } else {
            None
        };

        if idx == 0 {
            first_minimized = Some(min_case.clone());
            first_repro_path = repro_path.clone();
        }
        fault_clusters.push(FaultCluster {
            fault_code: code,
            reason,
            count,
            sample,
            minimized: min_case,
            repro_script: repro_path,
            dma_status: status,
        });
    }

    let ila_correlation = match ila_path {
        Some(p) => Some(load_ila_correlation(p)?),
        None => None,
    };

    Ok(FuzzOutcome {
        board: board.into(),
        seed: if random_count > 0 { Some(seed.unwrap_or(42)) } else { seed },
        random_count,
        total_cases: cases.len(),
        passed,
        failures,
        first_failure,
        first_reason,
        minimized: first_minimized,
        repro_script: first_repro_path,
        dma_status,
        ila_correlation,
        fault_clusters,
    })
}

fn probe_case(
    host: &str,
    case: &DmaCase,
    token: Option<&str>,
    timeout: Duration,
) -> Result<(), (String, Option<Json>)> {
    let body = case.to_json().to_json_compact();
    let (status, resp) = http::post_json(host, "/dma/probe", &body, token, timeout)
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
Board target : {board} ({addr_width}-bit AXI DMA)
"""
import json
import os
import urllib.request

HOST = "http://{host}"
CASE = json.loads(r'''{case_json}''')

headers = {{"Content-Type": "application/json"}}
tok = os.environ.get("FPGA_HIL_TOKEN")
if tok:
    headers["Authorization"] = f"Bearer {{tok}}"

req = urllib.request.Request(
    f"{{HOST}}/dma/probe",
    data=json.dumps(CASE).encode("utf-8"),
    headers=headers,
    method="POST",
)
try:
    with urllib.request.urlopen(req, timeout=5) as resp:
        print(resp.status, resp.read().decode("utf-8"))
except urllib.error.HTTPError as exc:
    print(exc.code, exc.read().decode("utf-8"))
    raise SystemExit(1)
"#,
        board = case.board,
        addr_width = case.addr_width,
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
            board: "pynq-zu".into(),
            addr_width: 64,
            length_bytes: 1024,
            offset_bytes: 3584,
            burst_bytes: 512,
            tlast_gap: 1,
            stall_cycles: 8,
            cache_dirty: true,
            reset_between: true,
        };
        let min = minimize_case(&orig, |c| c.crosses_4k());
        assert!(min.crosses_4k());
        assert!(!min.reset_between);
        assert!(!min.cache_dirty);
        assert_eq!(min.stall_cycles, 0);
        assert_eq!(min.tlast_gap, 0);
        assert!(min.length_bytes < orig.length_bytes);
    }

    #[test]
    fn board_profiles_differ_in_addr_width() {
        let z2 = default_cases("pynq-z2", 9);
        let zu = default_cases("pynq-zu", 9);
        assert_eq!(z2[0].addr_width, 32);
        assert_eq!(zu[0].addr_width, 64);
        assert_eq!(z2.len(), 9);
    }

    #[test]
    fn random_cases_are_deterministic_for_seed() {
        let a = random_cases("pynq-zu", 12345, 20);
        let b = random_cases("pynq-zu", 12345, 20);
        let c = random_cases("pynq-zu", 99999, 20);
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a[0].addr_width, 64);
    }
}
