//! JUnit XML exporter for GitHub Actions, GitLab CI, and Jenkins integration.

use std::fs;
use std::path::Path;

use crate::history::RunRecord;

pub fn render_junit_xml(records: &[RunRecord], suite_name: &str) -> String {
    let total = records.len();
    let failures = records
        .iter()
        .filter(|r| r.status != "PASS" || r.ppa.wns_ns.map(|w| w < 0.0).unwrap_or(false))
        .count();
    let total_time_s: f64 = records.iter().map(|r| r.avg_latency_ms / 1000.0).sum();

    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites tests=\"{total}\" failures=\"{failures}\" time=\"{total_time_s:.6}\">\n  <testsuite name=\"{}\" tests=\"{total}\" failures=\"{failures}\" time=\"{total_time_s:.6}\">\n",
        esc(suite_name)
    );

    for r in records {
        let time_s = r.avg_latency_ms / 1000.0;
        let name = format!("{}@{}", r.git_commit, r.board);
        let classname = format!("fpga_hil.{}.{}", r.project, r.board);
        let wns_fail = r.ppa.wns_ns.filter(|&w| w < 0.0);

        if r.status == "PASS" && wns_fail.is_none() {
            xml.push_str(&format!(
                "    <testcase name=\"{}\" classname=\"{}\" time=\"{time_s:.6}\" />\n",
                esc(&name),
                esc(&classname)
            ));
        } else {
            let msg = if r.status != "PASS" {
                format!("HIL run status={} ({}/{} passed)", r.status, r.passed_tests, r.total_tests)
            } else {
                format!("Timing violation WNS={:.2} ns", wns_fail.unwrap_or(0.0))
            };
            xml.push_str(&format!(
                "    <testcase name=\"{}\" classname=\"{}\" time=\"{time_s:.6}\">\n      <failure message=\"{}\">{}</failure>\n    </testcase>\n",
                esc(&name),
                esc(&classname),
                esc(&msg),
                esc(&format!("commit={} board={} mode={} sha={}", r.git_commit, r.board, r.mode, r.bundle_sha256))
            ));
        }
    }

    xml.push_str("  </testsuite>\n</testsuites>\n");
    xml
}

pub fn write_junit_xml(out_path: &Path, records: &[RunRecord], suite_name: &str) -> Result<(), String> {
    fs::write(out_path, render_junit_xml(records, suite_name))
        .map_err(|e| format!("failed to write JUnit XML '{}': {e}", out_path.display()))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ppa::PpaMetrics;

    #[test]
    fn exports_pass_and_wns_failure() {
        let mk = |c: &str, wns: f64, st: &str| RunRecord {
            timestamp_utc: 1,
            git_commit: c.into(),
            project: "fault-v".into(),
            board: "pynq-z2".into(),
            mode: "mock".into(),
            hw_verified: false,
            status: st.into(),
            bundle_sha256: "abc".into(),
            total_tests: 1,
            passed_tests: u64::from(st == "PASS"),
            failed_tests: u64::from(st != "PASS"),
            avg_latency_ms: 1.5,
            max_latency_ms: 1.5,
            temp_c: 47.0,
            ppa: PpaMetrics { wns_ns: Some(wns), ..Default::default() },
        };
        let xml = render_junit_xml(&[mk("c1", 1.2, "PASS"), mk("c2", -0.3, "PASS")], "fpga-hil");
        assert!(xml.contains("tests=\"2\" failures=\"1\""));
        assert!(xml.contains("Timing violation WNS=-0.30 ns"));
    }
}
