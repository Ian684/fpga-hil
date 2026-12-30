//! Run comparison (`diff`) with energy-per-run estimation and CI gate evaluation (`check`).

use crate::history::RunRecord;
use crate::json::{self, Json};

#[derive(Debug, Clone)]
pub struct DiffSummary {
    pub base_label: String,
    pub target_label: String,
    pub base_latency_ms: f64,
    pub target_latency_ms: f64,
    pub latency_delta_pct: Option<f64>,
    pub speedup_x: Option<f64>,
    pub base_energy_mj: Option<f64>,
    pub target_energy_mj: Option<f64>,
    pub energy_delta_pct: Option<f64>,
    pub temp_delta_c: f64,
    pub wns_delta_ns: Option<f64>,
    pub fmax_delta_mhz: Option<f64>,
    pub lut_delta: Option<i64>,
    pub ff_delta: Option<i64>,
    pub bram_delta: Option<i64>,
    pub dsp_delta: Option<i64>,
    pub power_delta_mw: Option<f64>,
    pub regressed: bool,
    pub regress_reasons: Vec<String>,
}

pub fn energy_mj(r: &RunRecord) -> Option<f64> {
    r.ppa.power_mw.map(|mw| (mw * r.avg_latency_ms) / 1000.0)
}

pub fn compute_diff(base: &RunRecord, target: &RunRecord, latency_thresh_pct: f64) -> DiffSummary {
    let latency_delta_pct = if base.avg_latency_ms > 0.0 {
        Some(((target.avg_latency_ms - base.avg_latency_ms) / base.avg_latency_ms) * 100.0)
    } else {
        None
    };
    let speedup_x = if target.avg_latency_ms > 0.0 && base.avg_latency_ms > 0.0 {
        Some(base.avg_latency_ms / target.avg_latency_ms)
    } else {
        None
    };
    let base_energy_mj = energy_mj(base);
    let target_energy_mj = energy_mj(target);
    let energy_delta_pct = match (base_energy_mj, target_energy_mj) {
        (Some(b), Some(t)) if b > 0.0 => Some(((t - b) / b) * 100.0),
        _ => None,
    };
    let wns_delta_ns = match (base.ppa.wns_ns, target.ppa.wns_ns) {
        (Some(b), Some(t)) => Some(t - b),
        _ => None,
    };
    let fmax_delta_mhz = match (base.ppa.fmax_mhz, target.ppa.fmax_mhz) {
        (Some(b), Some(t)) => Some(t - b),
        _ => None,
    };
    let lut_delta = match (base.ppa.lut, target.ppa.lut) {
        (Some(b), Some(t)) => Some(t as i64 - b as i64),
        _ => None,
    };
    let ff_delta = match (base.ppa.ff, target.ppa.ff) {
        (Some(b), Some(t)) => Some(t as i64 - b as i64),
        _ => None,
    };
    let bram_delta = match (base.ppa.bram, target.ppa.bram) {
        (Some(b), Some(t)) => Some(t as i64 - b as i64),
        _ => None,
    };
    let dsp_delta = match (base.ppa.dsp, target.ppa.dsp) {
        (Some(b), Some(t)) => Some(t as i64 - b as i64),
        _ => None,
    };
    let power_delta_mw = match (base.ppa.power_mw, target.ppa.power_mw) {
        (Some(b), Some(t)) => Some(t - b),
        _ => None,
    };

    let mut regress_reasons = Vec::new();
    if target.status != "PASS" {
        regress_reasons.push(format!("status changed to {}", target.status));
    }
    if let Some(pct) = latency_delta_pct {
        if pct > latency_thresh_pct {
            regress_reasons.push(format!("latency +{pct:.1}% (> {latency_thresh_pct:.1}%)"));
        }
    }
    if let Some(w) = target.ppa.wns_ns {
        if w < 0.0 && base.ppa.wns_ns.unwrap_or(0.0) >= 0.0 {
            regress_reasons.push(format!("WNS dropped below zero ({w:.2} ns)"));
        }
    }

    DiffSummary {
        base_label: format!("{} ({})", base.git_commit, base.board),
        target_label: format!("{} ({})", target.git_commit, target.board),
        base_latency_ms: base.avg_latency_ms,
        target_latency_ms: target.avg_latency_ms,
        latency_delta_pct,
        speedup_x,
        base_energy_mj,
        target_energy_mj,
        energy_delta_pct,
        temp_delta_c: target.temp_c - base.temp_c,
        wns_delta_ns,
        fmax_delta_mhz,
        lut_delta,
        ff_delta,
        bram_delta,
        dsp_delta,
        power_delta_mw,
        regressed: !regress_reasons.is_empty(),
        regress_reasons,
    }
}

impl DiffSummary {
    pub fn to_json(&self) -> Json {
        let round = |v: f64| (v * 1000.0).round() / 1000.0;
        json::obj(vec![
            ("schema_version", Json::String("1.0".into())),
            ("base", Json::String(self.base_label.clone())),
            ("target", Json::String(self.target_label.clone())),
            ("base_latency_ms", Json::Number(round(self.base_latency_ms))),
            ("target_latency_ms", Json::Number(round(self.target_latency_ms))),
            ("latency_delta_pct", self.latency_delta_pct.map(|v| Json::Number(round(v))).unwrap_or(Json::Null)),
            ("speedup_x", self.speedup_x.map(|v| Json::Number(round(v))).unwrap_or(Json::Null)),
            ("base_energy_mj", self.base_energy_mj.map(|v| Json::Number(round(v))).unwrap_or(Json::Null)),
            ("target_energy_mj", self.target_energy_mj.map(|v| Json::Number(round(v))).unwrap_or(Json::Null)),
            ("energy_delta_pct", self.energy_delta_pct.map(|v| Json::Number(round(v))).unwrap_or(Json::Null)),
            ("temp_delta_c", Json::Number(round(self.temp_delta_c))),
            ("wns_delta_ns", self.wns_delta_ns.map(|v| Json::Number(round(v))).unwrap_or(Json::Null)),
            ("fmax_delta_mhz", self.fmax_delta_mhz.map(|v| Json::Number(round(v))).unwrap_or(Json::Null)),
            ("lut_delta", self.lut_delta.map(|v| Json::Number(v as f64)).unwrap_or(Json::Null)),
            ("ff_delta", self.ff_delta.map(|v| Json::Number(v as f64)).unwrap_or(Json::Null)),
            ("bram_delta", self.bram_delta.map(|v| Json::Number(v as f64)).unwrap_or(Json::Null)),
            ("dsp_delta", self.dsp_delta.map(|v| Json::Number(v as f64)).unwrap_or(Json::Null)),
            ("power_delta_mw", self.power_delta_mw.map(|v| Json::Number(round(v))).unwrap_or(Json::Null)),
            ("regressed", Json::Bool(self.regressed)),
            (
                "regress_reasons",
                Json::Array(self.regress_reasons.iter().cloned().map(Json::String).collect()),
            ),
        ])
    }

    pub fn to_text(&self) -> String {
        let mut s = format!("fpga-hil diff: {} -> {}\n", self.base_label, self.target_label);
        let lat_pct = self.latency_delta_pct.map(|p| format!("{p:+.1}%")).unwrap_or_else(|| "—".into());
        let spd = self.speedup_x.map(|x| format!("{x:.2}x")).unwrap_or_else(|| "—".into());
        s.push_str(&format!(
            "  latency : {:.3} ms -> {:.3} ms ({lat_pct}, speedup={spd})\n",
            self.base_latency_ms, self.target_latency_ms
        ));
        if let (Some(b), Some(t)) = (self.base_energy_mj, self.target_energy_mj) {
            let ep = self.energy_delta_pct.map(|p| format!("{p:+.1}%")).unwrap_or_else(|| "—".into());
            s.push_str(&format!("  energy  : {b:.3} mJ -> {t:.3} mJ ({ep})\n"));
        }
        s.push_str(&format!("  temp    : {:+.1} C\n", self.temp_delta_c));
        if let Some(d) = self.wns_delta_ns {
            s.push_str(&format!("  WNS     : {d:+.2} ns\n"));
        }
        if let Some(d) = self.fmax_delta_mhz {
            s.push_str(&format!("  Fmax    : {d:+.1} MHz\n"));
        }
        if let Some(d) = self.lut_delta {
            s.push_str(&format!("  LUT     : {d:+}\n"));
        }
        if let Some(d) = self.ff_delta {
            s.push_str(&format!("  FF      : {d:+}\n"));
        }
        if let Some(d) = self.bram_delta {
            s.push_str(&format!("  BRAM    : {d:+}\n"));
        }
        if let Some(d) = self.dsp_delta {
            s.push_str(&format!("  DSP     : {d:+}\n"));
        }
        if let Some(d) = self.power_delta_mw {
            s.push_str(&format!("  power   : {d:+.0} mW\n"));
        }
        if self.regressed {
            s.push_str(&format!("  verdict : REGRESS ({})\n", self.regress_reasons.join("; ")));
        } else {
            s.push_str("  verdict : OK\n");
        }
        s
    }

    pub fn to_markdown(&self) -> String {
        let mut s = format!("### `fpga-hil diff`: `{}` -> `{}`\n\n", self.base_label, self.target_label);
        s.push_str("| Metric | Delta |\n| --- | --- |\n");
        let lat_pct = self.latency_delta_pct.map(|p| format!("{p:+.1}%")).unwrap_or_else(|| "—".into());
        let spd = self.speedup_x.map(|x| format!("{x:.2}x")).unwrap_or_else(|| "—".into());
        s.push_str(&format!("| Latency | {:.3} ms -> {:.3} ms ({lat_pct}, {spd}) |\n", self.base_latency_ms, self.target_latency_ms));
        if let (Some(b), Some(t)) = (self.base_energy_mj, self.target_energy_mj) {
            let ep = self.energy_delta_pct.map(|p| format!("{p:+.1}%")).unwrap_or_else(|| "—".into());
            s.push_str(&format!("| Energy / run | {b:.3} mJ -> {t:.3} mJ ({ep}) |\n"));
        }
        if let Some(d) = self.wns_delta_ns { s.push_str(&format!("| WNS | {d:+.2} ns |\n")); }
        if let Some(d) = self.lut_delta { s.push_str(&format!("| LUT | {d:+} |\n")); }
        if let Some(d) = self.power_delta_mw { s.push_str(&format!("| Power | {d:+.0} mW |\n")); }
        s.push_str(&format!("| Temp | {:+.1} C |\n", self.temp_delta_c));
        s.push_str(&format!("\n**Verdict:** {}\n", if self.regressed { "REGRESS" } else { "OK" }));
        s
    }
}

#[derive(Debug, Clone, Default)]
pub struct GateLimits {
    pub max_latency_ms: Option<f64>,
    pub min_wns_ns: Option<f64>,
    pub max_lut: Option<u64>,
    pub max_bram: Option<u64>,
    pub max_dsp: Option<u64>,
    pub max_power_mw: Option<f64>,
    pub max_temp_c: Option<f64>,
    pub max_energy_mj: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct GateOutcome {
    pub name: String,
    pub passed: bool,
    pub actual: String,
    pub limit: String,
}

pub fn evaluate_gates(rec: &RunRecord, limits: &GateLimits) -> Vec<GateOutcome> {
    let mut out = vec![GateOutcome {
        name: "run_status".into(),
        passed: rec.status == "PASS",
        actual: rec.status.clone(),
        limit: "PASS".into(),
    }];
    if let Some(lim) = limits.max_latency_ms {
        out.push(GateOutcome {
            name: "avg_latency_ms".into(),
            passed: rec.avg_latency_ms <= lim,
            actual: format!("{:.3} ms", rec.avg_latency_ms),
            limit: format!("<= {lim:.3} ms"),
        });
    }
    if let Some(lim) = limits.min_wns_ns {
        let (passed, actual) = match rec.ppa.wns_ns {
            Some(v) => (v >= lim, format!("{v:.2} ns")),
            None => (false, "missing".into()),
        };
        out.push(GateOutcome { name: "wns_ns".into(), passed, actual, limit: format!(">= {lim:.2} ns") });
    }
    if let Some(lim) = limits.max_lut {
        let (passed, actual) = match rec.ppa.lut {
            Some(v) => (v <= lim, v.to_string()),
            None => (false, "missing".into()),
        };
        out.push(GateOutcome { name: "lut".into(), passed, actual, limit: format!("<= {lim}") });
    }
    if let Some(lim) = limits.max_bram {
        let (passed, actual) = match rec.ppa.bram {
            Some(v) => (v <= lim, v.to_string()),
            None => (false, "missing".into()),
        };
        out.push(GateOutcome { name: "bram".into(), passed, actual, limit: format!("<= {lim}") });
    }
    if let Some(lim) = limits.max_dsp {
        let (passed, actual) = match rec.ppa.dsp {
            Some(v) => (v <= lim, v.to_string()),
            None => (false, "missing".into()),
        };
        out.push(GateOutcome { name: "dsp".into(), passed, actual, limit: format!("<= {lim}") });
    }
    if let Some(lim) = limits.max_power_mw {
        let (passed, actual) = match rec.ppa.power_mw {
            Some(v) => (v <= lim, format!("{v:.0} mW")),
            None => (false, "missing".into()),
        };
        out.push(GateOutcome { name: "power_mw".into(), passed, actual, limit: format!("<= {lim:.0} mW") });
    }
    if let Some(lim) = limits.max_temp_c {
        out.push(GateOutcome {
            name: "temp_c".into(),
            passed: rec.temp_c <= lim,
            actual: format!("{:.1} C", rec.temp_c),
            limit: format!("<= {lim:.1} C"),
        });
    }
    if let Some(lim) = limits.max_energy_mj {
        let (passed, actual) = match energy_mj(rec) {
            Some(v) => (v <= lim, format!("{v:.3} mJ")),
            None => (false, "missing".into()),
        };
        out.push(GateOutcome { name: "energy_mj".into(), passed, actual, limit: format!("<= {lim:.3} mJ") });
    }
    out
}

pub fn gates_to_json(rec: &RunRecord, outcomes: &[GateOutcome]) -> Json {
    let all_pass = outcomes.iter().all(|g| g.passed);
    json::obj(vec![
        ("schema_version", Json::String("1.0".into())),
        ("status", Json::String(if all_pass { "PASS" } else { "FAIL" }.into())),
        ("commit", Json::String(rec.git_commit.clone())),
        ("board", Json::String(rec.board.clone())),
        (
            "gates",
            Json::Array(
                outcomes
                    .iter()
                    .map(|g| {
                        json::obj(vec![
                            ("name", Json::String(g.name.clone())),
                            ("passed", Json::Bool(g.passed)),
                            ("actual", Json::String(g.actual.clone())),
                            ("limit", Json::String(g.limit.clone())),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

pub fn gates_to_markdown(rec: &RunRecord, outcomes: &[GateOutcome]) -> String {
    let all_pass = outcomes.iter().all(|g| g.passed);
    let mut s = format!(
        "### `fpga-hil check` — {} (`{}`, `{}`)\n\n| Gate | Actual | Limit | Result |\n| --- | --- | --- | --- |\n",
        if all_pass { "PASS" } else { "FAIL" },
        rec.board,
        rec.git_commit
    );
    for g in outcomes {
        s.push_str(&format!(
            "| `{}` | {} | {} | {} |\n",
            g.name,
            g.actual,
            g.limit,
            if g.passed { "PASS" } else { "FAIL" }
        ));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ppa::PpaMetrics;

    fn mk(board: &str, commit: &str, lat: f64, wns: f64, pwr: f64, lut: u64) -> RunRecord {
        RunRecord {
            timestamp_utc: 1,
            git_commit: commit.into(),
            project: "p".into(),
            board: board.into(),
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
            ppa: PpaMetrics {
                wns_ns: Some(wns),
                tns_ns: Some(0.0),
                fmax_mhz: Some(50.0),
                lut: Some(lut),
                ff: Some(500),
                bram: Some(12),
                dsp: Some(4),
                power_mw: Some(pwr),
            },
        }
    }

    #[test]
    fn diff_computes_speedup_energy_and_wns_regression() {
        let z2 = mk("pynq-z2", "c1", 2.0, 1.0, 800.0, 1200);
        let zu = mk("pynq-zu", "c2", 1.0, 2.0, 1000.0, 1100);
        let d = compute_diff(&z2, &zu, 5.0);
        assert!(!d.regressed);
        assert!((d.speedup_x.unwrap() - 2.0).abs() < 1e-6);
        assert!((d.base_energy_mj.unwrap() - 1.6).abs() < 1e-6);
        assert!((d.target_energy_mj.unwrap() - 1.0).abs() < 1e-6);
        assert_eq!(d.lut_delta, Some(-100));

        let bad = mk("pynq-z2", "c3", 2.5, -0.3, 900.0, 1400);
        let d_bad = compute_diff(&z2, &bad, 5.0);
        assert!(d_bad.regressed);
        assert_eq!(d_bad.regress_reasons.len(), 2);
    }

    #[test]
    fn check_gates_pass_and_fail() {
        let r = mk("pynq-z2", "c1", 1.5, -0.1, 850.0, 1240);
        let lim = GateLimits {
            max_latency_ms: Some(2.0),
            min_wns_ns: Some(0.0),
            max_lut: Some(1500),
            max_power_mw: Some(1000.0),
            ..Default::default()
        };
        let out = evaluate_gates(&r, &lim);
        assert!(out.iter().find(|g| g.name == "avg_latency_ms").unwrap().passed);
        assert!(!out.iter().find(|g| g.name == "wns_ns").unwrap().passed);
    }
}
