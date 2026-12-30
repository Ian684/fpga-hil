//! Self-contained interactive dark-mode HTML dashboard with inline SVG trend charts
//! and `pynq-z2` vs `pynq-zu` side-by-side comparison.

use std::fs;
use std::path::Path;

use crate::history::{detect_latency_regression, RunRecord};

pub fn write_html_report(
    out_path: &Path,
    records: &[RunRecord],
    regress_threshold_pct: f64,
) -> Result<(), String> {
    let z2: Vec<&RunRecord> = records.iter().filter(|r| r.board == "pynq-z2").collect();
    let zu: Vec<&RunRecord> = records.iter().filter(|r| r.board == "pynq-zu").collect();

    let latency_svg = build_spark_svg(
        "Average Latency (ms)",
        &records.iter().map(|r| (r.git_commit.as_str(), r.avg_latency_ms, r.board.as_str())).collect::<Vec<_>>(),
        "#38bdf8",
        "ms",
    );
    let wns_points: Vec<(&str, f64, &str)> = records
        .iter()
        .filter_map(|r| r.ppa.wns_ns.map(|w| (r.git_commit.as_str(), w, r.board.as_str())))
        .collect();
    let wns_svg = build_spark_svg("Timing Slack — WNS (ns)", &wns_points, "#34d399", "ns");

    let mut rows = String::new();
    for r in records.iter().rev() {
        let base = records
            .iter()
            .find(|b| b.board == r.board && b.status == "PASS");
        let badge_cls = if r.status == "PASS" { "pass" } else { "fail" };
        let board_cls = if r.board == "pynq-zu" { "zu" } else { "z2" };
        let reg_cell = match base {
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
        let wns = r.ppa.wns_ns.map(|v| {
            if v < 0.0 { format!("<span class=\"fail-txt\">{v:.2} ns</span>") } else { format!("{v:.2} ns") }
        }).unwrap_or_else(|| "—".into());
        let lut = r.ppa.lut.map(|v| v.to_string()).unwrap_or_else(|| "—".into());
        let pwr = r.ppa.power_mw.map(|v| format!("{v:.0} mW")).unwrap_or_else(|| "—".into());
        let short_sha: String = r.bundle_sha256.chars().take(10).collect();

        rows.push_str(&format!(
            "<tr data-board=\"{}\" data-status=\"{}\"><td><code>{}</code></td><td><span class=\"badge {board_cls}\">{}</span></td><td>{}</td><td><span class=\"badge {badge_cls}\">{}</span></td><td>{}/{}</td><td>{:.3} ms</td><td>{:.1} °C</td><td>{wns}</td><td>{lut}</td><td>{pwr}</td><td>{}</td><td><code>{}</code></td></tr>\n",
            esc(&r.board),
            esc(&r.status),
            esc(&r.git_commit),
            esc(&r.board),
            esc(&r.mode),
            esc(&r.status),
            r.passed_tests,
            r.total_tests,
            r.avg_latency_ms,
            r.temp_c,
            reg_cell,
            esc(&short_sha),
        ));
    }

    let z2_card = board_summary_card("PYNQ-Z2 (Zynq-7020)", &z2);
    let zu_card = board_summary_card("PYNQ-ZU (XCZU5EG)", &zu);
    let total = records.len();
    let passes = records.iter().filter(|r| r.status == "PASS").count();

    let html = format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>fpga-hil — Z2 &amp; ZU Regression Dashboard</title>
<style>
  body {{ margin:0; font-family: ui-sans-serif, system-ui, sans-serif; background:#0d1117; color:#e6edf3; }}
  .wrap {{ max-width:1200px; margin:0 auto; padding:32px 24px 56px; }}
  h1 {{ margin:0 0 6px; font-size:28px; letter-spacing:-0.02em; }}
  .sub {{ color:#8b949e; margin:0 0 22px; font-size:14px; }}
  .cards {{ display:grid; grid-template-columns:repeat(3,1fr); gap:12px; margin-bottom:18px; }}
  .card {{ background:#161b22; border:1px solid #30363d; border-radius:10px; padding:16px 18px; }}
  .val {{ font-size:24px; font-weight:800; color:#38bdf8; }}
  .lbl {{ font-size:12px; color:#8b949e; margin-top:4px; }}
  .mini {{ font-size:12.5px; color:#c9d1d9; margin-top:6px; }}
  .charts {{ display:grid; grid-template-columns:repeat(2,1fr); gap:12px; margin-bottom:20px; }}
  .chart-card {{ background:#161b22; border:1px solid #30363d; border-radius:10px; padding:14px 16px; }}
  .chart-title {{ font-size:13px; color:#8b949e; font-weight:600; margin-bottom:8px; }}
  .filters {{ display:flex; gap:8px; margin-bottom:12px; }}
  .fbtn {{ background:#21262d; color:#c9d1d9; border:1px solid #30363d; border-radius:999px; padding:5px 14px; font-size:12.5px; font-weight:600; cursor:pointer; }}
  .fbtn.active {{ background:#38bdf8; color:#06131f; border-color:#38bdf8; }}
  table {{ width:100%; border-collapse:collapse; background:#161b22; border:1px solid #30363d; border-radius:10px; overflow:hidden; font-size:13px; }}
  th, td {{ padding:9px 10px; text-align:left; border-bottom:1px solid #21262d; }}
  th {{ color:#8b949e; font-weight:600; background:#1b222c; }}
  code {{ font-family: ui-monospace, SFMono-Regular, Consolas, monospace; color:#c9d1d9; }}
  .badge {{ padding:2px 8px; border-radius:999px; font-size:11.5px; font-weight:700; }}
  .pass {{ background:rgba(63,185,80,.18); color:#3fb950; }}
  .fail {{ background:rgba(248,81,73,.18); color:#f85149; }}
  .z2 {{ background:rgba(56,189,248,.18); color:#38bdf8; }}
  .zu {{ background:rgba(251,146,60,.18); color:#fb923c; }}
  .warn {{ color:#d29922; font-weight:700; }}
  .fail-txt {{ color:#f85149; font-weight:700; }}
  @media (max-width: 860px) {{ .cards, .charts {{ grid-template-columns:1fr; }} }}
</style>
</head>
<body>
<div class="wrap">
  <h1>fpga-hil — Z2 &amp; ZU Regression Dashboard</h1>
  <p class="sub">Regression threshold: &gt; {regress_threshold_pct:.1}% average latency increase relative to board baseline.</p>
  <div class="cards">
    <div class="card"><div class="val">{passes}/{total}</div><div class="lbl">Passing Runs (Total)</div><div class="mini">Targets: pynq-z2 · pynq-zu</div></div>
    {z2_card}
    {zu_card}
  </div>
  <div class="charts">
    <div class="chart-card"><div class="chart-title">Average Latency Trend (ms)</div>{latency_svg}</div>
    <div class="chart-card"><div class="chart-title">Timing Slack Trend — WNS (ns)</div>{wns_svg}</div>
  </div>
  <div class="filters">
    <button class="fbtn active" data-filter="all">All ({total})</button>
    <button class="fbtn" data-filter="pynq-z2">pynq-z2 ({z2_n})</button>
    <button class="fbtn" data-filter="pynq-zu">pynq-zu ({zu_n})</button>
    <button class="fbtn" data-filter="fail">Failures</button>
  </div>
  <table>
    <thead><tr><th>Commit</th><th>Board</th><th>Mode</th><th>Status</th><th>Tests</th><th>Avg</th><th>Temp</th><th>WNS</th><th>LUT</th><th>Power</th><th>vs Baseline</th><th>Bundle SHA</th></tr></thead>
    <tbody id="runRows">
{rows}
    </tbody>
  </table>
</div>
<script>
document.querySelectorAll('.fbtn').forEach(btn => {{
  btn.addEventListener('click', () => {{
    document.querySelectorAll('.fbtn').forEach(b => b.classList.remove('active'));
    btn.classList.add('active');
    const f = btn.dataset.filter;
    document.querySelectorAll('#runRows tr').forEach(tr => {{
      const show = f === 'all' || (f === 'fail' ? tr.dataset.status !== 'PASS' : tr.dataset.board === f);
      tr.style.display = show ? '' : 'none';
    }});
  }});
}});
</script>
</body>
</html>
"#,
        z2_n = z2.len(),
        zu_n = zu.len(),
    );

    fs::write(out_path, html)
        .map_err(|e| format!("failed to write report '{}': {e}", out_path.display()))
}

fn board_summary_card(title: &str, runs: &[&RunRecord]) -> String {
    if runs.is_empty() {
        return format!(
            "<div class=\"card\"><div class=\"val\" style=\"color:#8b949e\">—</div><div class=\"lbl\">{title}</div><div class=\"mini\">No runs recorded yet</div></div>"
        );
    }
    let last = runs[runs.len() - 1];
    let pass_n = runs.iter().filter(|r| r.status == "PASS").count();
    let wns = last.ppa.wns_ns.map(|v| format!("{v:.2} ns")).unwrap_or_else(|| "—".into());
    let lut = last.ppa.lut.map(|v| v.to_string()).unwrap_or_else(|| "—".into());
    format!(
        "<div class=\"card\"><div class=\"val\">{:.3} ms</div><div class=\"lbl\">{title} · {pass_n}/{} pass</div><div class=\"mini\">WNS: {wns} · LUT: {lut} · {:.1} °C</div></div>",
        last.avg_latency_ms,
        runs.len(),
        last.temp_c
    )
}

fn build_spark_svg(_label: &str, pts: &[(&str, f64, &str)], color: &str, unit: &str) -> String {
    if pts.is_empty() {
        return "<svg viewBox=\"0 0 420 120\" width=\"100%\" height=\"120\"><text x=\"210\" y=\"65\" text-anchor=\"middle\" fill=\"#8b949e\" font-size=\"13\">No data points</text></svg>".into();
    }
    let w = 420.0;
    let h = 120.0;
    let pad_l = 44.0;
    let pad_r = 16.0;
    let pad_t = 16.0;
    let pad_b = 22.0;

    let min_v = pts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let max_v = pts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    let span = (max_v - min_v).max(0.01);
    let lo = min_v - span * 0.1;
    let hi = max_v + span * 0.1;

    let plot_w = w - pad_l - pad_r;
    let plot_h = h - pad_t - pad_b;
    let mut coords = Vec::with_capacity(pts.len());
    for (i, p) in pts.iter().enumerate() {
        let x = if pts.len() == 1 {
            pad_l + plot_w / 2.0
        } else {
            pad_l + (i as f64 / (pts.len() - 1) as f64) * plot_w
        };
        let y = pad_t + (1.0 - (p.1 - lo) / (hi - lo)) * plot_h;
        coords.push((x, y, p.0, p.1, p.2));
    }
    let poly = coords
        .iter()
        .map(|(x, y, _, _, _)| format!("{x:.1},{y:.1}"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut dots = String::new();
    for (x, y, c, v, b) in &coords {
        let fill = if *b == "pynq-zu" { "#fb923c" } else { color };
        dots.push_str(&format!(
            "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"4\" fill=\"{fill}\"><title>{} ({b}): {v:.3} {unit}</title></circle>",
            esc(c)
        ));
    }
    format!(
        "<svg viewBox=\"0 0 {w} {h}\" width=\"100%\" height=\"120\"><line x1=\"{pad_l}\" y1=\"{pad_t}\" x2=\"{pad_l}\" y2=\"{}\" stroke=\"#30363d\"/><line x1=\"{pad_l}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#30363d\"/><text x=\"{}\" y=\"{}\" text-anchor=\"end\" fill=\"#8b949e\" font-size=\"10\">{max_v:.2}</text><text x=\"{}\" y=\"{}\" text-anchor=\"end\" fill=\"#8b949e\" font-size=\"10\">{min_v:.2}</text><polyline fill=\"none\" stroke=\"{color}\" stroke-width=\"2\" points=\"{poly}\"/>{dots}</svg>",
        h - pad_b,
        h - pad_b,
        w - pad_r,
        h - pad_b,
        pad_l - 6.0,
        pad_t + 6.0,
        pad_l - 6.0,
        h - pad_b,
    )
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
