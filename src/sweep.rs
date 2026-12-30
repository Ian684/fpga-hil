//! Burst/length Pareto sweep against `fpga-hild` `/dma/probe` with inline SVG scatter report.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::http;
use crate::json::{self, Json};

#[derive(Debug, Clone)]
pub struct SweepPoint {
    pub board: String,
    pub length_bytes: usize,
    pub burst_bytes: usize,
    pub ok: bool,
    pub avg_latency_ms: f64,
    pub throughput_mb_s: f64,
    pub pareto: bool,
    pub err_decode: Option<String>,
}

impl SweepPoint {
    pub fn to_json(&self) -> Json {
        json::obj(vec![
            ("board", Json::String(self.board.clone())),
            ("length_bytes", Json::Number(self.length_bytes as f64)),
            ("burst_bytes", Json::Number(self.burst_bytes as f64)),
            ("ok", Json::Bool(self.ok)),
            ("avg_latency_ms", Json::Number((self.avg_latency_ms * 1000.0).round() / 1000.0)),
            ("throughput_mb_s", Json::Number((self.throughput_mb_s * 1000.0).round() / 1000.0)),
            ("pareto", Json::Bool(self.pareto)),
            (
                "err_decode",
                self.err_decode.as_ref().map(|s| Json::String(s.clone())).unwrap_or(Json::Null),
            ),
        ])
    }
}

/// Mark non-dominated passing points (lower latency AND higher throughput).
pub fn mark_pareto_frontier(points: &mut [SweepPoint]) {
    let snapshot: Vec<(bool, f64, f64)> = points
        .iter()
        .map(|p| (p.ok, p.avg_latency_ms, p.throughput_mb_s))
        .collect();
    for (i, p) in points.iter_mut().enumerate() {
        if !p.ok {
            p.pareto = false;
            continue;
        }
        let dominated = snapshot.iter().enumerate().any(|(j, &(ok, lat, tp))| {
            j != i
                && ok
                && lat <= p.avg_latency_ms
                && tp >= p.throughput_mb_s
                && (lat < p.avg_latency_ms || tp > p.throughput_mb_s)
        });
        p.pareto = !dominated;
    }
}

pub fn run_sweep(
    host: &str,
    board: &str,
    bursts: &[usize],
    lengths: &[usize],
    repeats: usize,
    token: Option<&str>,
    timeout: Duration,
) -> Vec<SweepPoint> {
    let addr_width = if board == "pynq-zu" { 64 } else { 32 };
    let reps = repeats.max(1);
    let mut points = Vec::new();

    for &len in lengths {
        for &burst in bursts {
            let payload = json::obj(vec![
                ("label", Json::String(format!("sweep-l{len}-b{burst}"))),
                ("board", Json::String(board.into())),
                ("addr_width", Json::Number(addr_width as f64)),
                ("length_bytes", Json::Number(len as f64)),
                ("offset_bytes", Json::Number(0.0)),
                ("burst_bytes", Json::Number(burst as f64)),
                ("tlast_gap", Json::Number(0.0)),
                ("stall_cycles", Json::Number(0.0)),
                ("cache_dirty", Json::Bool(false)),
                ("reset_between", Json::Bool(false)),
            ])
            .to_json_compact();

            let mut ok = true;
            let mut err_decode = None;
            let mut total_ms = 0.0f64;

            for _ in 0..reps {
                let t0 = Instant::now();
                let res = http::post_json(host, "/dma/probe", &payload, token, timeout);
                total_ms += t0.elapsed().as_secs_f64() * 1000.0;
                match res {
                    Ok((200, body)) => {
                        let pass = json::parse(&body)
                            .ok()
                            .and_then(|j| j.get("ok").and_then(|v| v.as_bool()))
                            .unwrap_or(false);
                        if !pass {
                            ok = false;
                        }
                    }
                    Ok((_, body)) => {
                        ok = false;
                        err_decode = json::parse(&body)
                            .ok()
                            .and_then(|j| j.get("dma_status").and_then(|s| s.get("err_decode")).and_then(|v| v.as_str()).map(|s| s.to_string()));
                        break;
                    }
                    Err(e) => {
                        ok = false;
                        err_decode = Some(e);
                        break;
                    }
                }
            }

            let avg_ms = total_ms / (reps as f64);
            let tp_mb_s = if avg_ms > 0.0 {
                (len as f64 / (1024.0 * 1024.0)) / (avg_ms / 1000.0)
            } else {
                0.0
            };
            points.push(SweepPoint {
                board: board.into(),
                length_bytes: len,
                burst_bytes: burst,
                ok,
                avg_latency_ms: avg_ms,
                throughput_mb_s: tp_mb_s,
                pareto: false,
                err_decode,
            });
        }
    }

    mark_pareto_frontier(&mut points);
    points
}

pub fn render_csv(points: &[SweepPoint]) -> String {
    let mut s = String::from("board,length_bytes,burst_bytes,ok,avg_latency_ms,throughput_mb_s,pareto,err_decode\n");
    for p in points {
        s.push_str(&format!(
            "{},{},{},{},{:.3},{:.3},{},{}\n",
            p.board,
            p.length_bytes,
            p.burst_bytes,
            p.ok,
            p.avg_latency_ms,
            p.throughput_mb_s,
            p.pareto,
            p.err_decode.as_deref().unwrap_or("")
        ));
    }
    s
}

pub fn render_markdown(points: &[SweepPoint]) -> String {
    let mut s = String::from("| Board | Length (B) | Burst (B) | Status | Avg (ms) | Throughput (MB/s) | Pareto |\n| --- | ---: | ---: | --- | ---: | ---: | --- |\n");
    for p in points {
        s.push_str(&format!(
            "| `{}` | {} | {} | {} | {:.3} | {:.3} | {} |\n",
            p.board,
            p.length_bytes,
            p.burst_bytes,
            if p.ok { "PASS" } else { "FAIL" },
            p.avg_latency_ms,
            p.throughput_mb_s,
            if p.pareto { "★" } else { "" }
        ));
    }
    s
}

pub fn write_html_pareto(path: &Path, board: &str, points: &[SweepPoint]) -> Result<(), String> {
    let max_lat = points.iter().map(|p| p.avg_latency_ms).fold(0.01f64, f64::max);
    let max_tp = points.iter().map(|p| p.throughput_mb_s).fold(0.01f64, f64::max);
    let (w, h, pad) = (760.0f64, 340.0f64, 52.0f64);
    let mut dots = String::new();
    for p in points {
        let x = pad + (p.avg_latency_ms / max_lat) * (w - pad * 1.5);
        let y = (h - pad) - (p.throughput_mb_s / max_tp) * (h - pad * 1.6);
        let (r, color) = if !p.ok {
            (4.5, "#f85149")
        } else if p.pareto {
            (6.5, "#38bdf8")
        } else {
            (4.5, "#8b949e")
        };
        dots.push_str(&format!(
            "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"{r}\" fill=\"{color}\"><title>len={} B, burst={} B | {:.3} ms | {:.3} MB/s{}</title></circle>",
            p.length_bytes,
            p.burst_bytes,
            p.avg_latency_ms,
            p.throughput_mb_s,
            if p.pareto { " [PARETO]" } else { "" }
        ));
    }

    let html = format!(
        r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>fpga-hil sweep — {board}</title>
<style>
  body {{ margin:0; background:#0d1117; color:#e6edf3; font-family:ui-sans-serif,system-ui,sans-serif; }}
  .wrap {{ max-width:920px; margin:0 auto; padding:32px 24px; }}
  .card {{ background:#161b22; border:1px solid #30363d; border-radius:12px; padding:18px; margin-bottom:20px; }}
  table {{ width:100%; border-collapse:collapse; font-size:13px; }}
  th, td {{ padding:8px 10px; border-bottom:1px solid #21262d; text-align:left; }}
  th {{ color:#8b949e; }}
  .star {{ color:#38bdf8; font-weight:700; }}
</style></head><body><div class="wrap">
  <h1>fpga-hil sweep — {board}</h1>
  <p style="color:#8b949e">Blue circles denote non-dominated Pareto-optimal points (higher throughput, lower latency).</p>
  <div class="card">
    <svg viewBox="0 0 {w} {h}" width="100%" height="320">
      <line x1="{pad}" y1="20" x2="{pad}" y2="{}" stroke="#30363d"/>
      <line x1="{pad}" y1="{}" x2="{}" y2="{}" stroke="#30363d"/>
      <text x="{}" y="{}" text-anchor="middle" fill="#8b949e" font-size="12">Avg Latency (ms) →</text>
      <text x="16" y="{}" text-anchor="middle" fill="#8b949e" font-size="12" transform="rotate(-90 16 {})">Throughput (MB/s) →</text>
      {dots}
    </svg>
  </div>
  <div class="card"><table><thead><tr><th>Length (B)</th><th>Burst (B)</th><th>Status</th><th>Avg (ms)</th><th>Throughput (MB/s)</th><th>Pareto</th></tr></thead><tbody>
  {}
  </tbody></table></div>
</div></body></html>"##,
        h - pad,
        h - pad,
        w - 20.0,
        h - pad,
        w / 2.0,
        h - 12.0,
        h / 2.0,
        h / 2.0,
        points.iter().map(|p| format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{:.3}</td><td>{:.3}</td><td class=\"star\">{}</td></tr>",
            p.length_bytes, p.burst_bytes,
            if p.ok { "PASS" } else { "FAIL" },
            p.avg_latency_ms, p.throughput_mb_s,
            if p.pareto { "★" } else { "" }
        )).collect::<Vec<_>>().join("\n")
    );
    fs::write(path, html).map_err(|e| format!("failed to write sweep report '{}': {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_exact_pareto_frontier() {
        let mut pts = vec![
            SweepPoint { board: "pynq-z2".into(), length_bytes: 64, burst_bytes: 64, ok: true, avg_latency_ms: 1.0, throughput_mb_s: 1.0, pareto: false, err_decode: None },
            SweepPoint { board: "pynq-z2".into(), length_bytes: 64, burst_bytes: 128, ok: true, avg_latency_ms: 1.5, throughput_mb_s: 0.8, pareto: false, err_decode: None },
            SweepPoint { board: "pynq-z2".into(), length_bytes: 4096, burst_bytes: 512, ok: true, avg_latency_ms: 1.2, throughput_mb_s: 3.4, pareto: false, err_decode: None },
            SweepPoint { board: "pynq-z2".into(), length_bytes: 4096, burst_bytes: 1024, ok: false, avg_latency_ms: 0.5, throughput_mb_s: 9.0, pareto: false, err_decode: Some("CROSS_4K".into()) },
        ];
        mark_pareto_frontier(&mut pts);
        assert!(pts[0].pareto);
        assert!(!pts[1].pareto);
        assert!(pts[2].pareto);
        assert!(!pts[3].pareto);
    }
}
