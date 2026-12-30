//! Integration tests covering the compiled `fpga-hil` CLI binary.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_fpga-hil")
}

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("fpga-hil-it-{label}-{nanos}"));
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn init_pack_and_reject_unsupported_board() {
    let dir = temp_dir("init-pack");
    let cfg = dir.join("fpga-hil.toml");
    let manifest = dir.join("bundle.json");

    // Unsupported board must fail with exit code 2
    let bad = Command::new(bin_path())
        .args(["init", "--board", "kv260", "--out", cfg.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));

    // ZU alias initializes cleanly
    let ok = Command::new(bin_path())
        .args(["init", "--project", "zu-it", "--board", "zu", "--out", cfg.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(ok.status.code(), Some(0));

    // Populate dummy artifacts and pack
    fs::write(dir.join("design.bit"), b"BIT").unwrap();
    fs::write(dir.join("design.hwh"), b"HWH").unwrap();
    fs::write(dir.join("input.bin"), b"IN").unwrap();
    fs::write(dir.join("golden.bin"), b"GOLD").unwrap();

    let pk = Command::new(bin_path())
        .args([
            "pack",
            "--config",
            cfg.to_str().unwrap(),
            "--out",
            manifest.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert_eq!(pk.status.code(), Some(0));
    let out = String::from_utf8(pk.stdout).unwrap();
    assert!(out.contains("\"board\": \"pynq-zu\""));
    assert!(out.contains("\"schema_version\": \"1.0\""));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bisect_and_report_render_svg_dashboard() {
    let dir = temp_dir("bisect-report");
    let hist = dir.join("hist.jsonl");
    let html = dir.join("dash.html");

    let lines = [
        r#"{"schema_version":"1.0","timestamp_utc":1,"git_commit":"c1","project":"p","board":"pynq-z2","mode":"mock","hw_verified":false,"status":"PASS","bundle_sha256":"aaa111","total_tests":1,"passed_tests":1,"failed_tests":0,"avg_latency_ms":1.5,"max_latency_ms":1.6,"temp_c":47.2,"ppa":{"wns_ns":1.42,"lut":1240,"power_mw":850}}"#,
        r#"{"schema_version":"1.0","timestamp_utc":2,"git_commit":"c2","project":"p","board":"pynq-z2","mode":"mock","hw_verified":false,"status":"PASS","bundle_sha256":"bbb222","total_tests":1,"passed_tests":1,"failed_tests":0,"avg_latency_ms":1.55,"max_latency_ms":1.65,"temp_c":47.4,"ppa":{"wns_ns":-0.25,"lut":1260,"power_mw":860}}"#,
        r#"{"schema_version":"1.0","timestamp_utc":3,"git_commit":"c3","project":"p","board":"pynq-zu","mode":"mock","hw_verified":false,"status":"PASS","bundle_sha256":"ccc333","total_tests":1,"passed_tests":1,"failed_tests":0,"avg_latency_ms":1.08,"max_latency_ms":1.20,"temp_c":51.8,"ppa":{"wns_ns":1.90,"lut":1190,"power_mw":1120}}"#,
    ];
    fs::write(&hist, lines.join("\n") + "\n").unwrap();

    let bi = Command::new(bin_path())
        .args(["bisect", "--file", hist.to_str().unwrap(), "--board", "z2", "--format", "json"])
        .output()
        .unwrap();
    assert_eq!(bi.status.code(), Some(1));
    let bi_out = String::from_utf8(bi.stdout).unwrap();
    assert!(bi_out.contains("\"git_commit\": \"c2\""));
    assert!(bi_out.contains("WNS=-0.25ns"));

    let rp = Command::new(bin_path())
        .args(["report", "--file", hist.to_str().unwrap(), "--out", html.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(rp.status.code(), Some(0));
    let rendered = fs::read_to_string(&html).unwrap();
    assert!(rendered.contains("<polyline"));
    assert!(rendered.contains("PYNQ-Z2"));
    assert!(rendered.contains("PYNQ-ZU"));

    // diff Z2 vs ZU (speedup + energy per run)
    let df = Command::new(bin_path())
        .args([
            "diff",
            "--file", hist.to_str().unwrap(),
            "--base-board", "z2",
            "--base", "c1",
            "--target-board", "zu",
            "--target", "c3",
            "--format", "json",
        ])
        .output()
        .unwrap();
    assert_eq!(df.status.code(), Some(0));
    let df_out = String::from_utf8(df.stdout).unwrap();
    assert!(df_out.contains("\"speedup_x\""));
    assert!(df_out.contains("\"target_energy_mj\""));

    // check CI gate with markdown output
    let ck = Command::new(bin_path())
        .args([
            "check",
            "--file", hist.to_str().unwrap(),
            "--board", "z2",
            "--min-wns-ns", "0.0",
            "--max-lut", "1300",
            "--format", "markdown",
        ])
        .output()
        .unwrap();
    assert_eq!(ck.status.code(), Some(1));
    let ck_out = String::from_utf8(ck.stdout).unwrap();
    assert!(ck_out.contains("wns_ns"));
    assert!(ck_out.contains("FAIL"));

    // export JUnit XML
    let junit_path = dir.join("junit.xml");
    let ju = Command::new(bin_path())
        .args(["junit", "--file", hist.to_str().unwrap(), "--out", junit_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(ju.status.code(), Some(0));
    let xml = fs::read_to_string(&junit_path).unwrap();
    assert!(xml.contains("failures=\"1\""));
    assert!(xml.contains("WNS=-0.25 ns"));

    // doctor preflight on dummy config (offline daemon -> WARN, exit 0)
    let cfg = dir.join("fpga-hil.toml");
    let _ = Command::new(bin_path())
        .args(["init", "--board", "z2", "--out", cfg.to_str().unwrap()])
        .output()
        .unwrap();
    fs::write(dir.join("design.bit"), b"BIT").unwrap();
    fs::write(dir.join("design.hwh"), b"HWH").unwrap();
    fs::write(dir.join("input.bin"), b"IN").unwrap();
    fs::write(dir.join("golden.bin"), b"GOLD").unwrap();
    let dr = Command::new(bin_path())
        .args(["doctor", "--config", cfg.to_str().unwrap(), "--host", "127.0.0.1:19999", "--format", "json"])
        .output()
        .unwrap();
    assert_eq!(dr.status.code(), Some(0));
    assert!(String::from_utf8(dr.stdout).unwrap().contains("\"WARN\""));

    // verify ledger integrity
    let vf = Command::new(bin_path())
        .args(["verify", "--file", hist.to_str().unwrap(), "--format", "json"])
        .output()
        .unwrap();
    assert_eq!(vf.status.code(), Some(0));
    assert!(String::from_utf8(vf.stdout).unwrap().contains("\"PASS\""));

    // export CSV
    let csv_path = dir.join("hist.csv");
    let ex = Command::new(bin_path())
        .args(["export", "--file", hist.to_str().unwrap(), "--out", csv_path.to_str().unwrap(), "--format", "csv"])
        .output()
        .unwrap();
    assert_eq!(ex.status.code(), Some(0));
    let csv = fs::read_to_string(&csv_path).unwrap();
    assert!(csv.contains("energy_mj"));
    assert!(csv.contains("pynq-zu"));

    // shell completions
    let cp = Command::new(bin_path()).args(["completions", "powershell"]).output().unwrap();
    assert_eq!(cp.status.code(), Some(0));
    assert!(String::from_utf8(cp.stdout).unwrap().contains("Register-ArgumentCompleter"));

    let _ = fs::remove_dir_all(&dir);
}
