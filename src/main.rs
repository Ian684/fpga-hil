use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use fpga_hil::compare::{self, GateLimits};
use fpga_hil::completions;
use fpga_hil::config::{default_template, normalize_board, HilConfig};
use fpga_hil::fuzzer;
use fpga_hil::history::{self, RunRecord};
use fpga_hil::http;
use fpga_hil::json::{self, Json};
use fpga_hil::junit;
use fpga_hil::manifest::BundleManifest;
use fpga_hil::ppa::PpaMetrics;
use fpga_hil::report;
use fpga_hil::sha256::sha256_hex;
use fpga_hil::sweep;
use fpga_hil::verify;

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
        "sweep" => cmd_sweep(&args[1..]),
        "bisect" => cmd_bisect(&args[1..]),
        "diff" => cmd_diff(&args[1..]),
        "check" => cmd_check(&args[1..]),
        "verify" => cmd_verify(&args[1..]),
        "export" => cmd_export(&args[1..]),
        "doctor" => cmd_doctor(&args[1..]),
        "junit" => cmd_junit(&args[1..]),
        "completions" => cmd_completions(&args[1..]),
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
        "fpga-hil v0.8.0 — Local-first HIL runner, DMA fuzzer & regression dashboard (PYNQ-Z2 & PYNQ-ZU)

Usage:
  fpga-hil init        [--project NAME] [--board pynq-z2|pynq-zu] [--out fpga-hil.toml]
  fpga-hil doctor      [--config fpga-hil.toml] [--host HOST:PORT] [--token TOK] [--format text|json]
  fpga-hil pack        [--config fpga-hil.toml] [--out fpga-hil-bundle.json] [--format text|json]
  fpga-hil run         [--config fpga-hil.toml] [--host HOST:PORT] [--token TOK] [--chunk-kb KB]
                       [--retries N] [--auto-reset] [--sta STA.json] [--util UTIL.json] [--power PWR.json]
                       [--no-history] [--format text|json]
  fpga-hil fuzz-dma    [--host HOST:PORT] [--board pynq-z2|pynq-zu] [--cases N] [--seed N] [--random M]
                       [--timeout-ms MS] [--all-faults] [--ila ILA.json] [--token TOK]
                       [--repro-out repro_dma_hang.py] [--format text|json]
  fpga-hil sweep       [--host HOST:PORT] [--board pynq-z2|pynq-zu] [--bursts 64,128,256,512,1024]
                       [--lengths 64,512,2048,4096] [--repeats N] [--html out.html]
                       [--token TOK] [--format text|json|csv|markdown]
  fpga-hil diff        [--file fpga-hil-history.jsonl] [--base COMMIT|INDEX] [--target COMMIT|INDEX]
                       [--base-board B] [--target-board B] [--threshold-pct 5.0] [--fail-on-regress]
                       [--format text|json|markdown]
  fpga-hil check       [--file fpga-hil-history.jsonl] [--board pynq-z2|pynq-zu] [--max-latency-ms MS]
                       [--min-wns-ns NS] [--max-lut N] [--max-bram N] [--max-dsp N] [--max-power-mw MW]
                       [--max-temp-c C] [--max-energy-mj MJ] [--format text|json|markdown]
  fpga-hil bisect      [--file fpga-hil-history.jsonl] [--board pynq-z2|pynq-zu] [--threshold-pct 5.0] [--format text|json]
  fpga-hil verify      [--file fpga-hil-history.jsonl] [--format text|json]
  fpga-hil export      [--file fpga-hil-history.jsonl] [--out history.csv] [--format csv|json]
  fpga-hil junit       [--file fpga-hil-history.jsonl] [--out junit.xml] [--suite fpga-hil]
  fpga-hil completions <bash|zsh|powershell>
  fpga-hil reset       [--host HOST:PORT] [--token TOK] [--timeout-ms MS]
  fpga-hil history     [--file fpga-hil-history.jsonl] [--format text|json]
  fpga-hil report      [--file fpga-hil-history.jsonl] [--out fpga-hil-report.html] [--threshold-pct 5.0]

Environment:
  FPGA_HIL_TOKEN    Optional Bearer token sent to fpga-hild when --token is omitted.

Exit codes:
  0  PASS / success
  1  FAIL (test mismatch, DMA fault, gate/regression failure, or bisect found culprit)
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

fn resolve_token(args: &[String]) -> Option<String> {
    arg_val(args, "--token").or_else(|| env::var("FPGA_HIL_TOKEN").ok()).filter(|s| !s.is_empty())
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
    println!("Initialized {} (board={board})", out.display());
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
            "Packed {} files -> {} (board={}, bundle_sha256={})",
            manifest.files.len(),
            out_path.display(),
            manifest.board,
            &manifest.bundle_sha256[..16]
        );
    }
    0
}

fn cmd_reset(args: &[String]) -> i32 {
    let host = arg_val(args, "--host").unwrap_or_else(|| "127.0.0.1:8765".into());
    let token = resolve_token(args);
    let timeout_ms = arg_val(args, "--timeout-ms")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(5000);
    match http::post_json(&host, "/reset", "{}", token.as_deref(), Duration::from_millis(timeout_ms)) {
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
    let auto_reset = has_flag(args, "--auto-reset");
    let retries = arg_val(args, "--retries").and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let token = resolve_token(args);
    let chunk_size = arg_val(args, "--chunk-kb")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1024)
        .saturating_mul(1024);

    let cfg = match HilConfig::load(&cfg_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return 2;
        }
    };
    let host = arg_val(args, "--host").unwrap_or_else(|| cfg.host.clone());

    let mut ppa = PpaMetrics::default();
    if let Some(p) = arg_val(args, "--sta") {
        match PpaMetrics::load_sta(Path::new(&p)) {
            Ok(m) => ppa.merge(&m),
            Err(e) => { eprintln!("error: {e}"); return 2; }
        }
    }
    if let Some(p) = arg_val(args, "--util") {
        match PpaMetrics::load_util(Path::new(&p)) {
            Ok(m) => ppa.merge(&m),
            Err(e) => { eprintln!("error: {e}"); return 2; }
        }
    }
    if let Some(p) = arg_val(args, "--power") {
        match PpaMetrics::load_power(Path::new(&p)) {
            Ok(m) => ppa.merge(&m),
            Err(e) => { eprintln!("error: {e}"); return 2; }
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
        Err(e) => { eprintln!("error: failed to read bitstream '{}': {e}", bit_path.display()); return 2; }
    };
    let hwh_bytes = match fs::read(&hwh_path) {
        Ok(b) => b,
        Err(e) => { eprintln!("error: failed to read hwh '{}': {e}", hwh_path.display()); return 2; }
    };
    let bit_sha = sha256_hex(&bit_bytes);
    let hwh_sha = sha256_hex(&hwh_bytes);
    let timeout = Duration::from_millis(cfg.timeout_ms);

    // Stream binary artifacts in chunks before triggering /deploy
    if let Err(e) = http::upload_chunked_retry(&host, "design.bit", &bit_bytes, &bit_sha, chunk_size, token.as_deref(), timeout, retries) {
        eprintln!("error: {e}");
        return 2;
    }
    if let Err(e) = http::upload_chunked_retry(&host, "design.hwh", &hwh_bytes, &hwh_sha, chunk_size, token.as_deref(), timeout, retries) {
        eprintln!("error: {e}");
        return 2;
    }

    let deploy_body = json::obj(vec![
        ("project", Json::String(cfg.project.clone())),
        ("board", Json::String(cfg.board.clone())),
        ("bitstream_sha256", Json::String(bit_sha)),
        ("hwh_sha256", Json::String(hwh_sha)),
        ("bundle_sha256", Json::String(manifest.bundle_sha256.clone())),
        ("clock_mhz", Json::Number(cfg.clock_mhz)),
    ])
    .to_json_compact();

    let (dep_status, dep_resp) = match http::post_json(&host, "/deploy", &deploy_body, token.as_deref(), timeout) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: deploy failed against '{host}': {e}");
            return 2;
        }
    };
    if dep_status != 200 {
        eprintln!("error: daemon rejected deploy (HTTP {dep_status}): {dep_resp}");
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
            Err(e) => { eprintln!("error: failed to read input '{}': {e}", in_path.display()); return 2; }
        };
        let gold_bytes = match fs::read(&gold_path) {
            Ok(b) => b,
            Err(e) => { eprintln!("error: failed to read golden '{}': {e}", gold_path.display()); return 2; }
        };
        let in_sha = sha256_hex(&in_bytes);
        let gold_sha = sha256_hex(&gold_bytes);
        let in_name = format!("in_{}.bin", t.name);
        let gold_name = format!("gold_{}.bin", t.name);
        if let Err(e) = http::upload_chunked_retry(&host, &in_name, &in_bytes, &in_sha, chunk_size, token.as_deref(), timeout, retries) {
            eprintln!("error: {e}");
            return 2;
        }
        if let Err(e) = http::upload_chunked_retry(&host, &gold_name, &gold_bytes, &gold_sha, chunk_size, token.as_deref(), timeout, retries) {
            eprintln!("error: {e}");
            return 2;
        }

        let req_body = json::obj(vec![
            ("name", Json::String(t.name.clone())),
            ("input_name", Json::String(in_name)),
            ("input_sha256", Json::String(in_sha)),
            ("input_bytes", Json::Number(in_bytes.len() as f64)),
            ("golden_name", Json::String(gold_name)),
            ("golden_sha256", Json::String(gold_sha)),
            ("repeats", Json::Number(t.repeats as f64)),
        ])
        .to_json_compact();

        let t_timeout = Duration::from_millis(t.timeout_ms);
        let mut run_resp = http::post_json(&host, "/run", &req_body, token.as_deref(), t_timeout);
        if auto_reset && !matches!(&run_resp, Ok((200, _))) {
            let _ = http::post_json(&host, "/reset", "{}", token.as_deref(), t_timeout);
            run_resp = http::post_json(&host, "/run", &req_body, token.as_deref(), t_timeout);
        }
        let (status, resp_body) = match run_resp {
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
                    ("reason", Json::String(format!("invalid JSON from daemon: {e}"))),
                ]));
                continue;
            }
        };
        let ok = status == 200 && parsed.get("status").and_then(|v| v.as_str()) == Some("PASS");
        let avg_ms = parsed.get("avg_latency_ms").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let max_ms = parsed.get("max_latency_ms").and_then(|v| v.as_f64()).unwrap_or(avg_ms);
        let temp_c = parsed.get("temp_c").and_then(|v| v.as_f64()).unwrap_or(0.0);
        all_latencies.push((avg_ms, max_ms));
        if temp_c > max_temp { max_temp = temp_c; }
        if ok { passed_tests += 1; } else { failed_tests += 1; }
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
    let hw_verified = daemon_mode == "pynq" && failed_tests == 0;

    let hist_path = HilConfig::resolve_path(&cfg_path, &cfg.history_file);
    let prev_baseline = history::load(&hist_path)
        .ok()
        .and_then(|rs| rs.into_iter().find(|r| r.board == cfg.board && r.status == "PASS"));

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
            ("regression_pct", regression_pct.map(Json::Number).unwrap_or(Json::Null)),
            ("results", Json::Array(results_json)),
        ]);
        println!("{}", out.to_json_pretty());
    } else {
        println!(
            "fpga-hil RUN [{} | {} | {}] — {} ({}/{} passed) | avg={:.3}ms max={:.3}ms | temp={:.1}C | sha={}",
            cfg.project,
            cfg.board,
            daemon_mode,
            overall_status,
            passed_tests,
            total_tests,
            avg_latency_ms,
            max_latency_ms,
            max_temp,
            &manifest.bundle_sha256[..12]
        );
        if ppa.wns_ns.is_some() || ppa.lut.is_some() || ppa.power_mw.is_some() {
            println!(
                "  PPA         : WNS={} ns | TNS={} ns | Fmax={} MHz | LUT={} | FF={} | BRAM={} | DSP={} | Power={} mW",
                ppa.wns_ns.map(|v| format!("{v:.2}")).unwrap_or_else(|| "—".into()),
                ppa.tns_ns.map(|v| format!("{v:.2}")).unwrap_or_else(|| "—".into()),
                ppa.fmax_mhz.map(|v| format!("{v:.1}")).unwrap_or_else(|| "—".into()),
                ppa.lut.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                ppa.ff.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                ppa.bram.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                ppa.dsp.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                ppa.power_mw.map(|v| format!("{v:.0}")).unwrap_or_else(|| "—".into()),
            );
        }
        if let Some(pct) = regression_pct {
            println!(
                "  [REGRESSION] avg latency increased by +{pct:.1}% (threshold: {:.1}%)",
                cfg.max_latency_regress_pct
            );
        }
    }

    if failed_tests > 0 || regression_pct.is_some() { 1 } else { 0 }
}

fn cmd_fuzz_dma(args: &[String]) -> i32 {
    let host = arg_val(args, "--host").unwrap_or_else(|| "127.0.0.1:8765".into());
    let raw_board = arg_val(args, "--board").unwrap_or_else(|| "pynq-z2".into());
    let board = match normalize_board(&raw_board) {
        Ok(b) => b,
        Err(e) => { eprintln!("error: {e}"); return 2; }
    };
    let cases = arg_val(args, "--cases").and_then(|s| s.parse::<usize>().ok()).unwrap_or(9);
    let timeout_ms = arg_val(args, "--timeout-ms").and_then(|s| s.parse::<u64>().ok()).unwrap_or(3000);
    let repro_out = PathBuf::from(arg_val(args, "--repro-out").unwrap_or_else(|| "repro_dma_hang.py".into()));
    let ila_buf = arg_val(args, "--ila").map(PathBuf::from);
    let token = resolve_token(args);
    let fmt = arg_val(args, "--format").unwrap_or_else(|| "text".into());

    let all_faults = has_flag(args, "--all-faults");
    let seed = arg_val(args, "--seed").and_then(|s| s.parse::<u64>().ok());
    let random_count = arg_val(args, "--random").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
    let outcome = match fuzzer::run_fuzzer(
        &host,
        &board,
        cases,
        token.as_deref(),
        Duration::from_millis(timeout_ms),
        Some(&repro_out),
        ila_buf.as_deref(),
        all_faults,
        seed,
        random_count,
    ) {
        Ok(o) => o,
        Err(e) => { eprintln!("error: {e}"); return 2; }
    };

    if fmt == "json" {
        println!("{}", outcome.to_json().to_json_pretty());
    } else if outcome.failures == 0 {
        println!(
            "fpga-hil fuzz-dma [{} | {}] — PASS ({}/{} DMA boundary cases passed)",
            host, board, outcome.passed, outcome.total_cases
        );
    } else if all_faults && !outcome.fault_clusters.is_empty() {
        println!(
            "fpga-hil fuzz-dma [{} | {}] — FAIL ({} distinct fault classes across {} failing / {} total cases)",
            host, board, outcome.fault_clusters.len(), outcome.failures, outcome.total_cases
        );
        for c in &outcome.fault_clusters {
            println!(
                "  [{}] ({} hits) len={} offset={} burst={} stall={} tlast_gap={} cache_dirty={} reset={}",
                c.fault_code, c.count, c.minimized.length_bytes, c.minimized.offset_bytes,
                c.minimized.burst_bytes, c.minimized.stall_cycles, c.minimized.tlast_gap,
                c.minimized.cache_dirty, c.minimized.reset_between
            );
            if let Some(script) = &c.repro_script {
                println!("    repro: {script}");
            }
        }
        if let Some(ila) = &outcome.ila_correlation {
            println!("  ila digest  : {}", ila.to_json_compact());
        }
    } else {
        println!(
            "fpga-hil fuzz-dma [{} | {}] — FAIL ({} failed / {} total)",
            host, board, outcome.failures, outcome.total_cases
        );
        if let Some(reason) = &outcome.first_reason {
            println!("  first fault : {reason}");
        }
        if let Some(min) = &outcome.minimized {
            println!(
                "  minimized   : len={} offset={} burst={} stall={} tlast_gap={} cache_dirty={} reset={}",
                min.length_bytes, min.offset_bytes, min.burst_bytes, min.stall_cycles, min.tlast_gap, min.cache_dirty, min.reset_between
            );
        }
        if let Some(ila) = &outcome.ila_correlation {
            println!("  ila digest  : {}", ila.to_json_compact());
        }
        if let Some(script) = &outcome.repro_script {
            println!("  repro script: {script}");
        }
    }
    if outcome.failures == 0 { 0 } else { 1 }
}

fn select_record<'a>(
    records: &'a [RunRecord],
    selector: Option<&str>,
    board_filter: Option<&str>,
    pick_last: bool,
) -> Option<&'a RunRecord> {
    let scoped: Vec<&RunRecord> = records
        .iter()
        .filter(|r| board_filter.map(|b| r.board == b).unwrap_or(true))
        .collect();
    if scoped.is_empty() {
        return None;
    }
    if let Some(sel) = selector {
        if let Ok(idx) = sel.parse::<usize>() {
            return scoped.get(idx).copied();
        }
        return scoped.iter().rev().find(|r| r.git_commit == sel).copied();
    }
    if pick_last {
        scoped.last().copied()
    } else {
        scoped.first().copied()
    }
}

fn cmd_diff(args: &[String]) -> i32 {
    let path = PathBuf::from(arg_val(args, "--file").unwrap_or_else(|| "fpga-hil-history.jsonl".into()));
    let fmt = arg_val(args, "--format").unwrap_or_else(|| "text".into());
    let threshold = arg_val(args, "--threshold-pct").and_then(|s| s.parse::<f64>().ok()).unwrap_or(5.0);
    let fail_on_regress = has_flag(args, "--fail-on-regress");
    let base_sel = arg_val(args, "--base");
    let target_sel = arg_val(args, "--target");
    let base_board = match arg_val(args, "--base-board") {
        Some(raw) => match normalize_board(&raw) { Ok(b) => Some(b), Err(e) => { eprintln!("error: {e}"); return 2; } },
        None => None,
    };
    let target_board = match arg_val(args, "--target-board") {
        Some(raw) => match normalize_board(&raw) { Ok(b) => Some(b), Err(e) => { eprintln!("error: {e}"); return 2; } },
        None => None,
    };

    let records = match history::load(&path) {
        Ok(r) => r,
        Err(e) => { eprintln!("error: {e}"); return 2; }
    };
    let Some(base) = select_record(&records, base_sel.as_deref(), base_board.as_deref(), false) else {
        eprintln!("error: could not resolve --base record in '{}'", path.display());
        return 2;
    };
    let Some(target) = select_record(&records, target_sel.as_deref(), target_board.as_deref(), true) else {
        eprintln!("error: could not resolve --target record in '{}'", path.display());
        return 2;
    };
    let diff = compare::compute_diff(base, target, threshold);
    match fmt.as_str() {
        "json" => println!("{}", diff.to_json().to_json_pretty()),
        "markdown" => print!("{}", diff.to_markdown()),
        _ => print!("{}", diff.to_text()),
    }
    if fail_on_regress && diff.regressed { 1 } else { 0 }
}

fn cmd_check(args: &[String]) -> i32 {
    let path = PathBuf::from(arg_val(args, "--file").unwrap_or_else(|| "fpga-hil-history.jsonl".into()));
    let fmt = arg_val(args, "--format").unwrap_or_else(|| "text".into());
    let board_filter = match arg_val(args, "--board") {
        Some(raw) => match normalize_board(&raw) { Ok(b) => Some(b), Err(e) => { eprintln!("error: {e}"); return 2; } },
        None => None,
    };
    let limits = GateLimits {
        max_latency_ms: arg_val(args, "--max-latency-ms").and_then(|s| s.parse().ok()),
        min_wns_ns: arg_val(args, "--min-wns-ns").and_then(|s| s.parse().ok()),
        max_lut: arg_val(args, "--max-lut").and_then(|s| s.parse().ok()),
        max_bram: arg_val(args, "--max-bram").and_then(|s| s.parse().ok()),
        max_dsp: arg_val(args, "--max-dsp").and_then(|s| s.parse().ok()),
        max_power_mw: arg_val(args, "--max-power-mw").and_then(|s| s.parse().ok()),
        max_temp_c: arg_val(args, "--max-temp-c").and_then(|s| s.parse().ok()),
        max_energy_mj: arg_val(args, "--max-energy-mj").and_then(|s| s.parse().ok()),
    };

    let records = match history::load(&path) {
        Ok(r) => r,
        Err(e) => { eprintln!("error: {e}"); return 2; }
    };
    let Some(latest) = select_record(&records, None, board_filter.as_deref(), true) else {
        eprintln!("error: no matching run record found in '{}'", path.display());
        return 2;
    };
    let outcomes = compare::evaluate_gates(latest, &limits);
    let all_pass = outcomes.iter().all(|g| g.passed);
    match fmt.as_str() {
        "json" => println!("{}", compare::gates_to_json(latest, &outcomes).to_json_pretty()),
        "markdown" => print!("{}", compare::gates_to_markdown(latest, &outcomes)),
        _ => {
            println!("fpga-hil check [{} | {}] — {}", latest.board, latest.git_commit, if all_pass { "PASS" } else { "FAIL" });
            for g in &outcomes {
                println!("  [{}] {:<16} actual={:<12} limit={}", if g.passed { "PASS" } else { "FAIL" }, g.name, g.actual, g.limit);
            }
        }
    }
    if all_pass { 0 } else { 1 }
}

fn cmd_doctor(args: &[String]) -> i32 {
    let cfg_path = PathBuf::from(arg_val(args, "--config").unwrap_or_else(|| "fpga-hil.toml".into()));
    let fmt = arg_val(args, "--format").unwrap_or_else(|| "text".into());
    let token = resolve_token(args);
    let mut checks: Vec<(&str, &str, String)> = Vec::new();
    let mut failed = false;

    let cfg = match HilConfig::load(&cfg_path) {
        Ok(c) => {
            checks.push(("config", "PASS", format!("loaded {} (board={})", cfg_path.display(), c.board)));
            Some(c)
        }
        Err(e) => {
            failed = true;
            checks.push(("config", "FAIL", e));
            None
        }
    };

    if let Some(ref c) = cfg {
        match BundleManifest::build(&cfg_path, c) {
            Ok(m) => checks.push((
                "artifacts",
                "PASS",
                format!("{} files hashed (bundle={})", m.files.len(), &m.bundle_sha256[..12]),
            )),
            Err(e) => {
                failed = true;
                checks.push(("artifacts", "FAIL", e));
            }
        }

        let host = arg_val(args, "--host").unwrap_or_else(|| c.host.clone());
        match http::get_json(&host, "/health", token.as_deref(), Duration::from_millis(2000)) {
            Ok((200, body)) => {
                if let Ok(j) = json::parse(&body) {
                    let dboard = j.get("board").and_then(|v| v.as_str()).unwrap_or("unknown");
                    let dmode = j.get("mode").and_then(|v| v.as_str()).unwrap_or("unknown");
                    let auth_req = j.get("auth_required").and_then(|v| v.as_bool()).unwrap_or(false);
                    if dboard == c.board {
                        checks.push(("daemon", "PASS", format!("{host} healthy (board={dboard}, mode={dmode})")));
                    } else {
                        failed = true;
                        checks.push(("daemon", "FAIL", format!("board mismatch: config='{}' vs daemon='{dboard}'", c.board)));
                    }
                    if auth_req && token.is_none() {
                        failed = true;
                        checks.push(("auth", "FAIL", "daemon requires Bearer token (--token or FPGA_HIL_TOKEN)".into()));
                    } else {
                        checks.push(("auth", "PASS", if auth_req { "token configured".into() } else { "no token required".into() }));
                    }
                } else {
                    failed = true;
                    checks.push(("daemon", "FAIL", "invalid JSON from /health".into()));
                }
            }
            Ok((code, _)) => {
                failed = true;
                checks.push(("daemon", "FAIL", format!("{host}/health returned HTTP {code}")));
            }
            Err(e) => {
                checks.push(("daemon", "WARN", format!("unreachable ({host}): {e}")));
            }
        }
    }

    if fmt == "json" {
        let arr = checks
            .iter()
            .map(|(k, st, msg)| {
                json::obj(vec![
                    ("check", Json::String((*k).into())),
                    ("status", Json::String((*st).into())),
                    ("detail", Json::String(msg.clone())),
                ])
            })
            .collect();
        println!(
            "{}",
            json::obj(vec![
                ("schema_version", Json::String("1.0".into())),
                ("status", Json::String(if failed { "FAIL" } else { "PASS" }.into())),
                ("checks", Json::Array(arr)),
            ])
            .to_json_pretty()
        );
    } else {
        println!("fpga-hil doctor — {}", if failed { "FAIL" } else { "OK" });
        for (k, st, msg) in &checks {
            println!("  [{st:<4}] {k:<10} {msg}");
        }
    }
    if failed { 1 } else { 0 }
}

fn cmd_junit(args: &[String]) -> i32 {
    let hist_path = PathBuf::from(arg_val(args, "--file").unwrap_or_else(|| "fpga-hil-history.jsonl".into()));
    let out_path = PathBuf::from(arg_val(args, "--out").unwrap_or_else(|| "junit.xml".into()));
    let suite = arg_val(args, "--suite").unwrap_or_else(|| "fpga-hil".into());
    let records = match history::load(&hist_path) {
        Ok(r) => r,
        Err(e) => { eprintln!("error: {e}"); return 2; }
    };
    if let Err(e) = junit::write_junit_xml(&out_path, &records, &suite) {
        eprintln!("error: {e}");
        return 2;
    }
    println!("Wrote JUnit XML ({} runs) -> {}", records.len(), out_path.display());
    0
}

fn cmd_sweep(args: &[String]) -> i32 {
    let host = arg_val(args, "--host").unwrap_or_else(|| "127.0.0.1:8765".into());
    let raw_board = arg_val(args, "--board").unwrap_or_else(|| "pynq-z2".into());
    let board = match normalize_board(&raw_board) {
        Ok(b) => b,
        Err(e) => { eprintln!("error: {e}"); return 2; }
    };
    let parse_list = |flag: &str, default: Vec<usize>| -> Vec<usize> {
        arg_val(args, flag)
            .map(|s| s.split(',').filter_map(|p| p.trim().parse::<usize>().ok()).filter(|&n| n > 0).collect::<Vec<_>>())
            .filter(|v| !v.is_empty())
            .unwrap_or(default)
    };
    let bursts = parse_list("--bursts", vec![64, 128, 256, 512, 1024]);
    let lengths = parse_list("--lengths", vec![64, 512, 2048, 4096]);
    let repeats = arg_val(args, "--repeats").and_then(|s| s.parse::<usize>().ok()).unwrap_or(3);
    let timeout_ms = arg_val(args, "--timeout-ms").and_then(|s| s.parse::<u64>().ok()).unwrap_or(3000);
    let token = resolve_token(args);
    let fmt = arg_val(args, "--format").unwrap_or_else(|| "text".into());
    let html_out = arg_val(args, "--html").map(PathBuf::from);

    let points = sweep::run_sweep(&host, &board, &bursts, &lengths, repeats, token.as_deref(), Duration::from_millis(timeout_ms));
    if let Some(ref p) = html_out {
        if let Err(e) = sweep::write_html_pareto(p, &board, &points) {
            eprintln!("error: {e}");
            return 2;
        }
    }
    match fmt.as_str() {
        "json" => println!("{}", Json::Array(points.iter().map(|p| p.to_json()).collect()).to_json_pretty()),
        "csv" => print!("{}", sweep::render_csv(&points)),
        "markdown" => print!("{}", sweep::render_markdown(&points)),
        _ => {
            println!("fpga-hil sweep [{host} | {board}] ({} points)", points.len());
            println!("{:<10} {:<10} {:<6} {:>10} {:>12} {:>6}", "LEN_B", "BURST_B", "OK", "AVG_MS", "MB/s", "PARETO");
            for p in &points {
                println!(
                    "{:<10} {:<10} {:<6} {:>10.3} {:>12.3} {:>6}",
                    p.length_bytes, p.burst_bytes, if p.ok { "PASS" } else { "FAIL" },
                    p.avg_latency_ms, p.throughput_mb_s, if p.pareto { "★" } else { "" }
                );
            }
            if let Some(p) = html_out {
                println!("Wrote Pareto HTML report -> {}", p.display());
            }
        }
    }
    0
}

fn cmd_verify(args: &[String]) -> i32 {
    let path = PathBuf::from(arg_val(args, "--file").unwrap_or_else(|| "fpga-hil-history.jsonl".into()));
    let fmt = arg_val(args, "--format").unwrap_or_else(|| "text".into());
    let rep = match verify::verify_file(&path) {
        Ok(r) => r,
        Err(e) => { eprintln!("error: {e}"); return 2; }
    };
    if fmt == "json" {
        println!("{}", rep.to_json().to_json_pretty());
    } else if rep.ok() {
        println!("fpga-hil verify — PASS ({}/{} records valid)", rep.valid_records, rep.total_lines);
    } else {
        println!("fpga-hil verify — FAIL ({} issue(s) in {} line(s))", rep.issues.len(), rep.total_lines);
        for i in &rep.issues {
            println!("  line {}: [{}] {}", i.line, i.field, i.message);
        }
    }
    if rep.ok() { 0 } else { 1 }
}

fn cmd_export(args: &[String]) -> i32 {
    let path = PathBuf::from(arg_val(args, "--file").unwrap_or_else(|| "fpga-hil-history.jsonl".into()));
    let fmt = arg_val(args, "--format").unwrap_or_else(|| "csv".into());
    let out_path = arg_val(args, "--out").map(PathBuf::from);
    let records = match history::load(&path) {
        Ok(r) => r,
        Err(e) => { eprintln!("error: {e}"); return 2; }
    };
    let content = match fmt.as_str() {
        "json" => Json::Array(records.iter().map(|r| r.to_json()).collect()).to_json_pretty() + "\n",
        "csv" => verify::export_csv(&records),
        other => { eprintln!("error: unsupported export format '{other}' (use csv or json)"); return 2; }
    };
    if let Some(out) = out_path {
        if let Err(e) = fs::write(&out, &content) {
            eprintln!("error: failed to write '{}': {e}", out.display());
            return 2;
        }
        println!("Exported {} records ({fmt}) -> {}", records.len(), out.display());
    } else {
        print!("{content}");
    }
    0
}

fn cmd_completions(args: &[String]) -> i32 {
    let Some(shell) = args.first() else {
        eprintln!("error: specify shell (bash, zsh, or powershell)");
        return 2;
    };
    match completions::generate(shell) {
        Ok(script) => { print!("{script}"); 0 }
        Err(e) => { eprintln!("error: {e}"); 2 }
    }
}

fn cmd_bisect(args: &[String]) -> i32 {
    let path = PathBuf::from(arg_val(args, "--file").unwrap_or_else(|| "fpga-hil-history.jsonl".into()));
    let fmt = arg_val(args, "--format").unwrap_or_else(|| "text".into());
    let threshold = arg_val(args, "--threshold-pct").and_then(|s| s.parse::<f64>().ok()).unwrap_or(5.0);
    let board_filter = match arg_val(args, "--board") {
        Some(raw) => match normalize_board(&raw) {
            Ok(b) => Some(b),
            Err(e) => { eprintln!("error: {e}"); return 2; }
        },
        None => None,
    };

    let records = match history::load(&path) {
        Ok(r) => r,
        Err(e) => { eprintln!("error: {e}"); return 2; }
    };
    match history::bisect_first_bad(&records, threshold, board_filter.as_deref()) {
        None => {
            if fmt == "json" {
                println!("{}", json::obj(vec![("status", Json::String("CLEAN".into()))]).to_json_pretty());
            } else {
                println!("bisect: no failing or regressed run found.");
            }
            0
        }
        Some(b) => {
            if fmt == "json" {
                println!("{}", json::obj(vec![
                    ("status", Json::String("FOUND".into())),
                    ("index", Json::Number(b.index as f64)),
                    ("steps", Json::Number(b.steps as f64)),
                    ("reason", Json::String(b.reason)),
                    ("culprit", b.culprit.to_json()),
                ]).to_json_pretty());
            } else {
                println!(
                    "bisect: first bad run at index #{} ({} steps) — commit={} board={} reason={}",
                    b.index, b.steps, b.culprit.git_commit, b.culprit.board, b.reason
                );
            }
            1
        }
    }
}

fn cmd_history(args: &[String]) -> i32 {
    let path = PathBuf::from(arg_val(args, "--file").unwrap_or_else(|| "fpga-hil-history.jsonl".into()));
    let fmt = arg_val(args, "--format").unwrap_or_else(|| "text".into());
    let records = match history::load(&path) {
        Ok(r) => r,
        Err(e) => { eprintln!("error: {e}"); return 2; }
    };
    if fmt == "json" {
        println!("{}", Json::Array(records.iter().map(|r| r.to_json()).collect()).to_json_pretty());
    } else if records.is_empty() {
        println!("No history records in '{}'.", path.display());
    } else {
        println!("{:<10} {:<8} {:<6} {:<6} {:>9} {:>7} {:>7} {:>6} {:>7}", "COMMIT", "BOARD", "MODE", "STATUS", "AVG_MS", "TEMP", "WNS", "LUT", "PWR_MW");
        for r in &records {
            let wns = r.ppa.wns_ns.map(|v| format!("{v:.2}")).unwrap_or_else(|| "—".into());
            let lut = r.ppa.lut.map(|v| v.to_string()).unwrap_or_else(|| "—".into());
            let pwr = r.ppa.power_mw.map(|v| format!("{v:.0}")).unwrap_or_else(|| "—".into());
            println!(
                "{:<10} {:<8} {:<6} {:<6} {:>9.3} {:>6.1}C {:>7} {:>6} {:>7}",
                r.git_commit, r.board, r.mode, r.status, r.avg_latency_ms, r.temp_c, wns, lut, pwr
            );
        }
    }
    0
}

fn cmd_report(args: &[String]) -> i32 {
    let hist_path = PathBuf::from(arg_val(args, "--file").unwrap_or_else(|| "fpga-hil-history.jsonl".into()));
    let out_path = PathBuf::from(arg_val(args, "--out").unwrap_or_else(|| "fpga-hil-report.html".into()));
    let threshold = arg_val(args, "--threshold-pct").and_then(|s| s.parse::<f64>().ok()).unwrap_or(5.0);
    let records = match history::load(&hist_path) {
        Ok(r) => r,
        Err(e) => { eprintln!("error: {e}"); return 2; }
    };
    if let Err(e) = report::write_html_report(Path::new(&out_path), &records, threshold) {
        eprintln!("error: {e}");
        return 2;
    }
    println!("Wrote HTML dashboard ({} runs) -> {}", records.len(), out_path.display());
    0
}
