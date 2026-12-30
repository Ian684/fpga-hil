//! History ledger validator (`verify`) and RFC-4180 CSV exporter (`export`).

use std::fs;
use std::path::Path;

use crate::compare::energy_mj;
use crate::config::normalize_board;
use crate::history::RunRecord;
use crate::json::{self, Json};

#[derive(Debug, Clone)]
pub struct VerifyIssue {
    pub line: usize,
    pub field: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct VerifyReport {
    pub total_lines: usize,
    pub valid_records: usize,
    pub issues: Vec<VerifyIssue>,
}

impl VerifyReport {
    pub fn ok(&self) -> bool {
        self.issues.is_empty()
    }

    pub fn to_json(&self) -> Json {
        json::obj(vec![
            ("schema_version", Json::String("1.0".into())),
            ("status", Json::String(if self.ok() { "PASS" } else { "FAIL" }.into())),
            ("total_lines", Json::Number(self.total_lines as f64)),
            ("valid_records", Json::Number(self.valid_records as f64)),
            (
                "issues",
                Json::Array(
                    self.issues
                        .iter()
                        .map(|i| {
                            json::obj(vec![
                                ("line", Json::Number(i.line as f64)),
                                ("field", Json::String(i.field.clone())),
                                ("message", Json::String(i.message.clone())),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])
    }
}

pub fn verify_file(path: &Path) -> Result<VerifyReport, String> {
    let content = fs::read_to_string(path)
        .map_err(|e| format!("failed to read history '{}': {e}", path.display()))?;
    Ok(verify_str(&content))
}

pub fn verify_str(content: &str) -> VerifyReport {
    let mut total_lines = 0usize;
    let mut valid_records = 0usize;
    let mut issues = Vec::new();
    let mut prev_ts: Option<u64> = None;

    for (idx, raw) in content.lines().enumerate() {
        let lineno = idx + 1;
        let trimmed = raw.trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty() {
            continue;
        }
        total_lines += 1;

        let parsed = match json::parse(trimmed) {
            Ok(j) => j,
            Err(e) => {
                issues.push(VerifyIssue { line: lineno, field: "json".into(), message: e });
                continue;
            }
        };

        let mut line_ok = true;
        if parsed.get("schema_version").and_then(|v| v.as_str()) != Some("1.0") {
            line_ok = false;
            issues.push(VerifyIssue {
                line: lineno,
                field: "schema_version".into(),
                message: "expected \"1.0\"".into(),
            });
        }

        match parsed.get("board").and_then(|v| v.as_str()) {
            Some(b) => {
                if let Err(e) = normalize_board(b) {
                    line_ok = false;
                    issues.push(VerifyIssue { line: lineno, field: "board".into(), message: e });
                }
            }
            None => {
                line_ok = false;
                issues.push(VerifyIssue { line: lineno, field: "board".into(), message: "missing board".into() });
            }
        }

        let Some(rec) = RunRecord::from_json(&parsed) else {
            issues.push(VerifyIssue {
                line: lineno,
                field: "record".into(),
                message: "missing required fields".into(),
            });
            continue;
        };

        if rec.status != "PASS" && rec.status != "FAIL" {
            line_ok = false;
            issues.push(VerifyIssue {
                line: lineno,
                field: "status".into(),
                message: format!("invalid status '{}'", rec.status),
            });
        }
        if rec.passed_tests + rec.failed_tests != rec.total_tests {
            line_ok = false;
            issues.push(VerifyIssue {
                line: lineno,
                field: "total_tests".into(),
                message: format!(
                    "passed ({}) + failed ({}) != total ({})",
                    rec.passed_tests, rec.failed_tests, rec.total_tests
                ),
            });
        }
        if rec.avg_latency_ms < 0.0 || rec.max_latency_ms < rec.avg_latency_ms {
            line_ok = false;
            issues.push(VerifyIssue {
                line: lineno,
                field: "latency".into(),
                message: "expected 0 <= avg_latency_ms <= max_latency_ms".into(),
            });
        }
        if rec.bundle_sha256.is_empty() || !rec.bundle_sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            line_ok = false;
            issues.push(VerifyIssue {
                line: lineno,
                field: "bundle_sha256".into(),
                message: "expected non-empty hexadecimal digest".into(),
            });
        }
        if let Some(prev) = prev_ts {
            if rec.timestamp_utc < prev {
                line_ok = false;
                issues.push(VerifyIssue {
                    line: lineno,
                    field: "timestamp_utc".into(),
                    message: format!("non-monotonic timestamp {} < {}", rec.timestamp_utc, prev),
                });
            }
        }
        prev_ts = Some(rec.timestamp_utc);

        if line_ok {
            valid_records += 1;
        }
    }

    VerifyReport {
        total_lines,
        valid_records,
        issues,
    }
}

pub fn export_csv(records: &[RunRecord]) -> String {
    let mut out = String::from(
        "timestamp_utc,git_commit,project,board,mode,hw_verified,status,passed_tests,total_tests,avg_latency_ms,max_latency_ms,temp_c,wns_ns,tns_ns,fmax_mhz,lut,ff,bram,dsp,power_mw,energy_mj,bundle_sha256\n",
    );
    for r in records {
        let opt_f = |v: Option<f64>| v.map(|x| format!("{x:.3}")).unwrap_or_default();
        let opt_u = |v: Option<u64>| v.map(|x| x.to_string()).unwrap_or_default();
        let e = energy_mj(r).map(|x| format!("{x:.3}")).unwrap_or_default();
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{:.3},{:.3},{:.1},{},{},{},{},{},{},{},{},{},{}\n",
            r.timestamp_utc,
            csv_esc(&r.git_commit),
            csv_esc(&r.project),
            csv_esc(&r.board),
            csv_esc(&r.mode),
            r.hw_verified,
            csv_esc(&r.status),
            r.passed_tests,
            r.total_tests,
            r.avg_latency_ms,
            r.max_latency_ms,
            r.temp_c,
            opt_f(r.ppa.wns_ns),
            opt_f(r.ppa.tns_ns),
            opt_f(r.ppa.fmax_mhz),
            opt_u(r.ppa.lut),
            opt_u(r.ppa.ff),
            opt_u(r.ppa.bram),
            opt_u(r.ppa.dsp),
            opt_f(r.ppa.power_mw),
            e,
            csv_esc(&r.bundle_sha256),
        ));
    }
    out
}

fn csv_esc(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_valid_and_catches_bad_rows() {
        let good = concat!(
            r#"{"schema_version":"1.0","timestamp_utc":10,"git_commit":"c1","project":"p","board":"pynq-z2","mode":"mock","hw_verified":false,"status":"PASS","bundle_sha256":"deadbeef","total_tests":2,"passed_tests":2,"failed_tests":0,"avg_latency_ms":1.0,"max_latency_ms":1.2,"temp_c":47.0}"#,
            "\n",
            r#"{"schema_version":"1.0","timestamp_utc":20,"git_commit":"c2","project":"p","board":"pynq-zu","mode":"mock","hw_verified":false,"status":"PASS","bundle_sha256":"abcdef12","total_tests":1,"passed_tests":1,"failed_tests":0,"avg_latency_ms":0.8,"max_latency_ms":0.9,"temp_c":51.5}"#
        );
        let rep = verify_str(good);
        assert!(rep.ok());
        assert_eq!(rep.valid_records, 2);

        let bad = concat!(
            r#"{"schema_version":"1.0","timestamp_utc":20,"git_commit":"c1","project":"p","board":"kv260","mode":"mock","hw_verified":false,"status":"PASS","bundle_sha256":"zz","total_tests":2,"passed_tests":1,"failed_tests":0,"avg_latency_ms":2.0,"max_latency_ms":1.0,"temp_c":47.0}"#,
            "\n",
            r#"{"schema_version":"1.0","timestamp_utc":10,"git_commit":"c2","project":"p","board":"pynq-z2","mode":"mock","hw_verified":false,"status":"MAYBE","bundle_sha256":"00","total_tests":1,"passed_tests":1,"failed_tests":0,"avg_latency_ms":1.0,"max_latency_ms":1.0,"temp_c":47.0}"#
        );
        let rep_bad = verify_str(bad);
        assert!(!rep_bad.ok());
        assert!(rep_bad.issues.len() >= 4);
    }

    #[test]
    fn exports_csv_with_header_and_energy() {
        let content = r#"{"schema_version":"1.0","timestamp_utc":10,"git_commit":"c1","project":"p","board":"pynq-z2","mode":"mock","hw_verified":false,"status":"PASS","bundle_sha256":"abc","total_tests":1,"passed_tests":1,"failed_tests":0,"avg_latency_ms":2.0,"max_latency_ms":2.5,"temp_c":47.0,"ppa":{"power_mw":500.0}}"#;
        let rec = RunRecord::from_json(&json::parse(content).unwrap()).unwrap();
        let csv = export_csv(&[rec]);
        assert!(csv.starts_with("timestamp_utc,git_commit,project,board,"));
        assert!(csv.contains("1.000")); // 500 mW * 2 ms / 1000 = 1.000 mJ
    }
}
