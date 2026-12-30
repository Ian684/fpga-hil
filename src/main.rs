use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use fpga_hil::base64;
use fpga_hil::config::{default_template, normalize_board, HilConfig};
use fpga_hil::fuzzer;
use fpga_hil::history::{self, RunRecord};
use fpga_hil::http;
use fpga_hil::json::{self, Json};
use fpga_hil::manifest::BundleManifest;
use fpga_hil::ppa::PpaMetrics;
use fpga_hil::report;
use fpga_hil::sha256::sha256_hex;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || args[0] == "--help" || args[0] == "-h" {
        print_usage();
        return ExitCode::SUCCESS;
    }

    let code = match args[0].as_str() {
        "init" => cmd_init(&args[1..]),
        "pack" => cmd_pack(&args[1..]),
        "run" => cmd_run(&args[1..]),
        "fuzz-dma" => cmd_fuzz_dma(&args[1..]),
        "reset" => cmd_reset(&args[1..]),
        "history" => cmd_history(&args[1..]),
        "report" => cmd_report(&args[1..]),
        other => {
            eprintln!("error: unknown subcommand '{other}'");
            print_usage();
            2
        }
    };
    ExitCode::from(code as u8)
}

fn print_usage() {
    println!(
        "fpga-hil v0.2.0 — Local-first FPGA HIL runner, DMA hang fuzzer & regression tracker

Usage:
  fpga-hil init     [--project NAME] [--board pynq-z2|pynq-zu] [--out fpga-hil.toml]
  fpga-hil pack     [--config fpga-hil.toml] [--out fpga-hil-bundle.json] [--format text|json]
  fpga-hil run      [--config fpga-hil.toml] [--host HOST:PORT] [--sta STA.json] [--util UTIL.json] [--no-history] [--format text|json]
  fpga-hil fuzz-dma [--host HOST:PORT] [--cases N] [--timeout-ms MS] [--repro-out repro_dma_hang.py] [--format text|json]
  fpga-hil reset    [--host HOST:PORT] [--timeout-ms MS]
  fpga-hil history  [--file fpga-hil-history.jsonl] [--format text|json]
  fpga-hil report   [--file fpga-hil-history.jsonl] [--out fpga-hil-report.html] [--threshold-pct 5.0]

Exit codes:
  0  PASS / success
  1  FAIL (test mismatch, DMA hang/fault, or latency regression)
  2  Configuration, I/O, or usage error"
    );
}

fn arg_val(args: &[String], flag: &str) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == flag {
            return args.get(i + 1).cloned();
        }
        i += 1;
    }
    None
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn cmd_init(args: &[String]) -> i32 {
    let project = arg_val(args, "--project").unwrap_or_else(|| "my-fpga-accel".into());
    let raw_board = arg_val(args, "--board").unwrap_or_else(|| "pynq-z2".into());
    let board = match normalize_board(&raw_board) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    let out = PathBuf::from(arg_val(args, "--out").unwrap_or_else(|| "fpga-hil.toml".into()));
    if out.exists() && !has_flag(args, "--force") {
        eprintln!("error: '{}' already exists (pass --force to overwrite)", out.display());
        return 2;
    }
    if let Err(e) = fs::write(&out, default_template(&project, &board)) {
        eprintln!("error: failed to write '{}': {e}", out.display());
        return 2;
    }
    println!("Initialized {}", out.display());
    0
}

fn cmd_pack(args: &[String]) -> i32 {
    let cfg_path = PathBuf::from(arg_val(args, "--config").unwrap_or_else(|| "fpga-hil.toml".into()));
    let out_path = PathBuf::from(arg_val(args, "--out").unwrap_or_else(|| "fpga-hil-bundle.json".into()));
    let fmt = arg_val(args, "--format").unwrap_or_else(|| "text".into());

    let cfg = match HilConfig::load(&cfg_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    let manifest = match BundleManifest::build(&cfg_path, &cfg) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    if let Err(e) = manifest.write_to(&out_path) {
        eprintln!("error: {e}");
        return 2;
    }

    if fmt == "json" {
        println!("{}", manifest.to_json().to_json_pretty());
    } else {
        println!(
            "Packed {} files -> {} (bundle_sha256: {})",
            manifest.files.len(),
            out_path.display(),
            &manifest.bundle_sha256[..16]
        );
    }
    0
}

fn cmd_reset(args: &[String]) -> i32 {
    let host = arg_val(args, "--host").unwrap_or_else(|| "127.0.0.1:8765".into());
    let timeout_ms = arg_val(args, "--timeout-ms")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(5000);
    match http::post_json(&host, "/reset", "{}", Duration::from_millis(timeout_ms)) {
        Ok((200, body)) => {
            println!("Board reset OK: {body}");
            0
        }
        Ok((code, body)) => {
            eprintln!("error: board reset returned HTTP {code}: {body}");
            1
        }
        Err(e) => {
            eprintln!("error: board reset failed: {e}");
            2
        }
    }
}

fn cmd_run(args: &[String]) -> i32 {
    let cfg_path = PathBuf::from(arg_val(args, "--config").unwrap_or_else(|| "fpga-hil.toml".into()));
    let fmt = arg_val(args, "--format").unwrap_or_else(|| "text".into());
    let no_history = has_flag(args, "--no-history");

    let cfg = match HilConfig::load(&cfg_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    let host = arg_val(args, "--host").unwrap_or_else(|| cfg.host.clone());

    let mut ppa = PpaMetrics::default();
    if let Some(sta_path) = arg_val(args, "--sta") {
        match PpaMetrics::load_sta(Path::new(&sta_path)) {
            Ok(m) => ppa.merge(&m),
            Err(e) => {
                eprintln!("error: {e}");
                return 2;
            }
        }
    }
    if let Some(util_path) = arg_val(args, "--util") {
        match PpaMetrics::load_util(Path::new(&util_path)) {
            Ok(m) => ppa.merge(&m),
            Err(e) => {
                eprintln!("error: {e}");
                return 2;
            }
        }
    }

    let manifest = match BundleManifest::build(&cfg_path, &cfg) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };

    let bit_path = HilConfig::resolve_path(&cfg_path, &cfg.bitstream);
    let hwh_path = HilConfig::resolve_path(&cfg_path, &cfg.hwh);
    let bit_bytes = match fs::read(&bit_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: failed to read bitstream '{}': {e}", bit_path.display());
            return 2;
        }
    };
    let hwh_bytes = match fs::read(&hwh_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: failed to read hwh '{}': {e}", hwh_path.display());
            return 2;
        }
    };

    let bit_sha = sha256_hex(&bit_bytes);
    let hwh_sha = sha256_hex(&hwh_bytes);
    let timeout = Duration::from_millis(cfg.timeout_ms);

    let deploy_body = json::obj(vec![
        ("project", Json::String(cfg.project.clone())),
        ("board", Json::String(cfg.board.clone())),
        ("bitstream_sha256", Json::String(bit_sha)),
        ("bitstream_b64", Json::String(base64::encode(&bit_bytes))),
        ("hwh_sha256", Json::String(hwh_sha)),
        ("hwh_b64", Json::String(base64::encode(&hwh_bytes))),
        ("bundle_sha256", Json::String(manifest.bundle_sha256.clone())),
        ("clock_mhz", Json::Number(cfg.clock_mhz)),
    ])
    .to_json_compact();

    let (dep_status, dep_resp) = match http::post_json(&host, "/deploy", &deploy_body, timeout) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: deploy failed against '{host}': {e}");
            return 2;
        }
    };
    if dep_status != 200 {
        eprintln!("error: board rejected deploy (HTTP {dep_status}): {dep_resp}");
        return 1;
    }
    let daemon_mode = json::parse(&dep_resp)
        .ok()
        .and_then(|j| j.get("mode").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| "mock".into());

    let mut passed_tests = 0u64;
    let mut failed_tests = 0u64;
    let mut all_latencies = Vec::new();
    let mut max_temp = 0.0f64;
    let mut results_json = Vec::new();

    for t in &cfg.tests {
        let in_path = HilConfig::resolve_path(&cfg_path, &t.input);
        let gold_path = HilConfig::resolve_path(&cfg_path, &t.golden);
        let in_bytes = match fs::read(&in_path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("error: failed to read input '{}': {e}", in_path.display());
                return 2;
            }
        };
        let gold_bytes = match fs::read(&gold_path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("error: failed to read golden '{}': {e}", gold_path.display());
                return 2;
            }
        };

        let req_body = json::obj(vec![
            ("name", Json::String(t.name.clone())),
            ("input_sha256", Json::String(sha256_hex(&in_bytes))),
            ("input_bytes", Json::Number(in_bytes.len() as f64)),
            ("input_b64", Json::String(base64::encode(&in_bytes))),
            ("golden_sha256", Json::String(sha256_hex(&gold_bytes))),
            ("golden_b64", Json::String(base64::encode(&gold_bytes))),
            ("repeats", Json::Number(t.repeats as f64)),
        ])
        .to_json_compact();

        let t_timeout = Duration::from_millis(t.timeout_ms);
        let (status, resp_body) = match http::post_json(&host, "/run", &req_body, t_timeout) {
            Ok(v) => v,
            Err(e) => {
                failed_tests += 1;
                results_json.push(json::obj(vec![
                    ("name", Json::String(t.name.clone())),
                    ("status", Json::String("FAIL".into())),
                    ("reason", Json::String(e)),
                ]));
                continue;
            }
        };
        let parsed = match json::parse(&resp_body) {
            Ok(j) => j,
            Err(e) => {
                failed_tests += 1;
                results_json.push(json::obj(vec![
                    ("name", Json::String(t.name.clone())),
                    ("status", Json::String("FAIL".into())),
                    ("reason", Json::String(format!("invalid JSON from board: {e}"))),
                ]));
                continue;
            }
        };
        let ok = status == 200
            && parsed.get("status").and_then(|v| v.as_str()) == Some("PASS");
        let avg_ms = parsed.get("avg_latency_ms").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let max_ms = parsed.get("max_latency_ms").and_then(|v| v.as_f64()).unwrap_or(avg_ms);
        let temp_c = parsed.get("temp_c").and_then(|v| v.as_f64()).unwrap_or(0.0);
        all_latencies.push((avg_ms, max_ms));
        if temp_c > max_temp {
            max_temp = temp_c;
        }
        if ok {
            passed_tests += 1;
        } else {
            failed_tests += 1;
        }
        results_json.push(parsed);
    }

    let avg_latency_ms = if all_latencies.is_empty() {
        0.0
    } else {
        all_latencies.iter().map(|x| x.0).sum::<f64>() / all_latencies.len() as f64
    };
    let max_latency_ms = all_latencies.iter().map(|x| x.1).fold(0.0f64, f64::max);
    let total_tests = passed_tests + failed_tests;
    let overall_status = if failed_tests == 0 { "PASS" } else { "FAIL" };
    // Never claim hardware verification unless the daemon actually ran in live `pynq` mode and passed.
    let hw_verified = daemon_mode == "pynq" && failed_tests == 0;

    let hist_path = HilConfig::resolve_path(&cfg_path, &cfg.history_file);
    let prev_baseline = history::load(&hist_path)
        .ok()
        .and_then(|rs| rs.into_iter().find(|r| r.status == "PASS"));

    let rec = RunRecord {
        timestamp_utc: history::now_unix_secs(),
        git_commit: history::current_git_commit(),
        project: cfg.project.clone(),
        board: cfg.board.clone(),
        mode: daemon_mode.clone(),
        hw_verified,
        status: overall_status.into(),
        bundle_sha256: manifest.bundle_sha256.clone(),
        total_tests,
        passed_tests,
        failed_tests,
        avg_latency_ms,
        max_latency_ms,
        temp_c: max_temp,
        ppa: ppa.clone(),
    };

    let regression_pct = prev_baseline
        .as_ref()
        .and_then(|b| history::detect_latency_regression(b, &rec, cfg.max_latency_regress_pct));

    if !no_history {
        if let Err(e) = history::append(&hist_path, &rec) {
            eprintln!("warning: {e}");
        }
    }

    if fmt == "json" {
        let out = json::obj(vec![
            ("schema_version", Json::String("1.0".into())),
            ("status", Json::String(overall_status.into())),
            ("mode", Json::String(daemon_mode)),
            ("hw_verified", Json::Bool(hw_verified)),
            ("project", Json::String(cfg.project)),
            ("board", Json::String(cfg.board)),
            ("bundle_sha256", Json::String(manifest.bundle_sha256)),
            ("passed_tests", Json::Number(passed_tests as f64)),
            ("failed_tests", Json::Number(failed_tests as f64)),
            ("avg_latency_ms", Json::Number((avg_latency_ms * 1000.0).round() / 1000.0)),
            ("max_latency_ms", Json::Number((max_latency_ms * 1000.0).round() / 1000.0)),
            ("temp_c", Json::Number((max_temp * 10.0).round() / 10.0)),
            ("ppa", ppa.to_json()),
            (
                "regression_pct",
                regression_pct.map(Json::Number).unwrap_or(Json::Null),
            ),
            ("results", Json::Array(results_json)),
        ]);
        println!("{}", out.to_json_pretty());
    } else {
        let mode_tag = if hw_verified { "pynq-hw VERIFIED" } else { &daemon_mode };
        println!(
            "fpga-hil RUN [{} | {} | {}] — {} ({}/{} passed) | avg={:.3}ms max={:.3}ms | temp={:.1}C | sha={}",
            cfg.project,
            cfg.board,
            mode_tag,
            overall_status,
            passed_tests,
            total_tests,
            avg_latency_ms,
            max_latency_ms,
            max_temp,
            &manifest.bundle_sha256[..12]
        );
        if ppa.wns_ns.is_some() || ppa.lut.is_some() {
            println!(
                "  PPA         : WNS={} ns | Fmax={} MHz | LUT={} | FF={} | BRAM={} | DSP={}",
                ppa.wns_ns.map(|v| format!("{v:.2}")).unwrap_or_else(|| "—".into()),
                ppa.fmax_mhz.map(|v| format!("{v:.1}")).unwrap_or_else(|| "—".into()),
                ppa.lut.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                ppa.ff.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                ppa.bram.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                ppa.dsp.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
            );
        }
        if let Some(pct) = regression_pct {
            println!(
                "  [REGRESSION] avg latency increased by +{pct:.1}% (threshold: {:.1}%)",
                cfg.max_latency_regress_pct
            );
        }
    }

    if failed_tests > 0 || regression_pct.is_some() {
        1
    } else {
        0
    }
}

fn cmd_fuzz_dma(args: &[String]) -> i32 {
    let host = arg_val(args, "--host").unwrap_or_else(|| "127.0.0.1:8765".into());
    let cases = arg_val(args, "--cases")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(8);
    let timeout_ms = arg_val(args, "--timeout-ms")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(3000);
    let repro_out = PathBuf::from(arg_val(args, "--repro-out").unwrap_or_else(|| "repro_dma_hang.py".into()));
    let fmt = arg_val(args, "--format").unwrap_or_else(|| "text".into());

    let outcome = match fuzzer::run_fuzzer(&host, cases, Duration::from_millis(timeout_ms), Some(&repro_out)) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };

    if fmt == "json" {
        println!("{}", outcome.to_json().to_json_pretty());
    } else if outcome.failures == 0 {
        println!(
            "fpga-hil fuzz-dma [{}] — PASS ({}/{} DMA boundary cases passed)",
            host, outcome.passed, outcome.total_cases
        );
    } else {
        println!(
            "fpga-hil fuzz-dma [{}] — FAIL ({} failed / {} total)",
            host, outcome.failures, outcome.total_cases
        );
        if let Some(reason) = &outcome.first_reason {
            println!("  first fault : {reason}");
        }
        if let Some(min) = &outcome.minimized {
            println!(
                "  minimized   : len={} offset={} burst={} stall={} tlast_gap={} reset={}",
                min.length_bytes, min.offset_bytes, min.burst_bytes, min.stall_cycles, min.tlast_gap, min.reset_between
            );
        }
        if let Some(script) = &outcome.repro_script {
            println!("  repro script: {script}");
        }
    }

    if outcome.failures == 0 { 0 } else { 1 }
}

fn cmd_history(args: &[String]) -> i32 {
    let path = PathBuf::from(arg_val(args, "--file").unwrap_or_else(|| "fpga-hil-history.jsonl".into()));
    let fmt = arg_val(args, "--format").unwrap_or_else(|| "text".into());
    let records = match history::load(&path) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    if fmt == "json" {
        let arr = records.iter().map(|r| r.to_json()).collect();
        println!("{}", Json::Array(arr).to_json_pretty());
    } else if records.is_empty() {
        println!("No history records in '{}'.", path.display());
    } else {
        println!("{:<10} {:<8} {:<6} {:<6} {:>9} {:>7} {:>7} {:>6}", "COMMIT", "BOARD", "MODE", "STATUS", "AVG_MS", "TEMP", "WNS", "LUT");
        for r in &records {
            let mode = if r.hw_verified { "pynq*" } else { &r.mode };
            let wns = r.ppa.wns_ns.map(|v| format!("{v:.2}")).unwrap_or_else(|| "—".into());
            let lut = r.ppa.lut.map(|v| v.to_string()).unwrap_or_else(|| "—".into());
            println!(
                "{:<10} {:<8} {:<6} {:<6} {:>9.3} {:>6.1}C {:>7} {:>6}",
                r.git_commit, r.board, mode, r.status, r.avg_latency_ms, r.temp_c, wns, lut
            );
        }
    }
    0
}

fn cmd_report(args: &[String]) -> i32 {
    let hist_path = PathBuf::from(arg_val(args, "--file").unwrap_or_else(|| "fpga-hil-history.jsonl".into()));
    let out_path = PathBuf::from(arg_val(args, "--out").unwrap_or_else(|| "fpga-hil-report.html".into()));
    let threshold = arg_val(args, "--threshold-pct")
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(5.0);
    let records = match history::load(&hist_path) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    if let Err(e) = report::write_html_report(Path::new(&out_path), &records, threshold) {
        eprintln!("error: {e}");
        return 2;
    }
    println!("Wrote HTML report ({} runs) -> {}", records.len(), out_path.display());
    0
}
