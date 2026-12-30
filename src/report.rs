//! Self-contained dark-mode HTML regression report generator.

use std::fs;
use std::path::Path;

use crate::history::{detect_latency_regression, RunRecord};

pub fn write_html_report(
    out_path: &Path,
    records: &[RunRecord],
    regress_threshold_pct: f64,
) -> Result<(), String> {
    let mut rows = String::new();
    let baseline = records.iter().find(|r| r.status == "PASS");

    for r in records.iter().rev() {
        let badge_cls = if r.status == "PASS" { "pass" } else { "fail" };
        let mode_badge = if r.hw_verified {
            "<span class=\"badge hw\">pynq-hw</span>".to_string()
        } else {
            format!("<span class=\"badge mock\">{}</span>", esc(&r.mode))
        };
        let reg_cell = match baseline {
            Some(b) if b.timestamp_utc != r.timestamp_utc || b.bundle_sha256 != r.bundle_sha256 => {
                match detect_latency_regression(b, r, regress_threshold_pct) {
                    Some(pct) => format!("<span class=\"warn\">+{pct:.1}% REGRESS</span>"),
                    None if b.avg_latency_ms > 0.0 => {
                        let pct = ((r.avg_latency_ms - b.avg_latency_ms) / b.avg_latency_ms) * 100.0;
                        format!("{pct:+.1}%")
                    }
                    None => "—".into(),
                }
            }
            _ => "baseline".into(),
        };
        let wns = r.ppa.wns_ns.map(|v| format!("{v:.2} ns")).unwrap_or_else(|| "—".into());
        let lut = r.ppa.lut.map(|v| v.to_string()).unwrap_or_else(|| "—".into());
        let short_sha: String = r.bundle_sha256.chars().take(10).collect();
        rows.push_str(&format!(
            "<tr><td><code>{}</code></td><td>{}</td><td>{mode_badge}</td><td><span class=\"badge {badge_cls}\">{}</span></td><td>{}/{}</td><td>{:.3} ms</td><td>{:.1} °C</td><td>{wns}</td><td>{lut}</td><td>{}</td><td><code>{}</code></td></tr>\n",
            esc(&r.git_commit),
            esc(&r.board),
            esc(&r.status),
            r.passed_tests,
            r.total_tests,
            r.avg_latency_ms,
            r.temp_c,
            reg_cell,
            esc(&short_sha),
        ));
    }

    let total = records.len();
    let passes = records.iter().filter(|r| r.status == "PASS").count();
    let hw_runs = records.iter().filter(|r| r.hw_verified).count();
    let latest_lat = records.last().map(|r| format!("{:.3} ms", r.avg_latency_ms)).unwrap_or_else(|| "—".into());

    let html = format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>fpga-hil — Hardware Regression Report</title>
<style>
  body {{ margin:0; font-family: ui-sans-serif, system-ui, sans-serif; background:#0d1117; color:#e6edf3; }}
  .wrap {{ max-width:1160px; margin:0 auto; padding:36px 24px; }}
  h1 {{ margin:0 0 6px; font-size:28px; }}
  .sub {{ color:#8b949e; margin:0 0 24px; font-size:14px; }}
  .cards {{ display:grid; grid-template-columns:repeat(4,1fr); gap:12px; margin-bottom:24px; }}
  .card {{ background:#161b22; border:1px solid #30363d; border-radius:10px; padding:16px 18px; }}
  .val {{ font-size:26px; font-weight:800; color:#38bdf8; }}
  .lbl {{ font-size:12px; color:#8b949e; margin-top:4px; }}
  table {{ width:100%; border-collapse:collapse; background:#161b22; border:1px solid #30363d; border-radius:10px; overflow:hidden; font-size:13px; }}
  th, td {{ padding:10px 10px; text-align:left; border-bottom:1px solid #21262d; }}
  th {{ color:#8b949e; font-weight:600; background:#1b222c; }}
  code {{ font-family: ui-monospace, SFMono-Regular, Consolas, monospace; color:#c9d1d9; }}
  .badge {{ padding:2px 8px; border-radius:999px; font-size:11.5px; font-weight:700; }}
  .pass {{ background:rgba(63,185,80,.18); color:#3fb950; }}
  .fail {{ background:rgba(248,81,73,.18); color:#f85149; }}
  .hw {{ background:rgba(56,189,248,.18); color:#38bdf8; }}
  .mock {{ background:rgba(139,148,158,.18); color:#8b949e; }}
  .warn {{ color:#d29922; font-weight:700; }}
</style>
</head>
<body>
<div class="wrap">
  <h1>fpga-hil — HIL Regression Report</h1>
  <p class="sub">Threshold: &gt; {regress_threshold_pct:.1}% average latency increase flagged as regression. Mode column distinguishes real board runs (<code>pynq-hw</code>) from simulated runs (<code>mock</code>).</p>
  <div class="cards">
    <div class="card"><div class="val">{total}</div><div class="lbl">Recorded Runs</div></div>
    <div class="card"><div class="val">{passes}/{total}</div><div class="lbl">Passing Runs</div></div>
    <div class="card"><div class="val">{hw_runs}</div><div class="lbl">On-Board Verified</div></div>
    <div class="card"><div class="val">{latest_lat}</div><div class="lbl">Latest Avg Latency</div></div>
  </div>
  <table>
    <thead><tr><th>Commit</th><th>Board</th><th>Mode</th><th>Status</th><th>Tests</th><th>Avg</th><th>Temp</th><th>WNS</th><th>LUT</th><th>vs Baseline</th><th>Bundle SHA</th></tr></thead>
    <tbody>
{rows}
    </tbody>
  </table>
</div>
</body>
</html>
"#
    );

    fs::write(out_path, html)
        .map_err(|e| format!("failed to write report '{}': {e}", out_path.display()))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
