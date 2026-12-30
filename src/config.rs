//! Minimal `fpga-hil.toml` configuration parser and template initializer.

use std::fs;
use std::path::{Path, PathBuf};

pub const SUPPORTED_BOARDS: &[&str] = &["pynq-z2", "pynq-zu"];

pub fn normalize_board(raw: &str) -> Result<String, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "z2" | "pynq-z2" => Ok("pynq-z2".into()),
        "zu" | "pynq-zu" => Ok("pynq-zu".into()),
        other => Err(format!(
            "unsupported board '{other}' (supported: pynq-z2, pynq-zu)"
        )),
    }
}

#[derive(Debug, Clone)]
pub struct TestCase {
    pub name: String,
    pub input: String,
    pub golden: String,
    pub timeout_ms: u64,
    pub repeats: u32,
}

#[derive(Debug, Clone)]
pub struct HilConfig {
    pub project: String,
    pub board: String,
    pub host: String,
    pub bitstream: String,
    pub hwh: String,
    pub clock_mhz: f64,
    pub timeout_ms: u64,
    pub history_file: String,
    pub max_latency_regress_pct: f64,
    pub tests: Vec<TestCase>,
}

impl Default for HilConfig {
    fn default() -> Self {
        Self {
            project: "my-fpga-accel".into(),
            board: "pynq-z2".into(),
            host: "127.0.0.1:8765".into(),
            bitstream: "design.bit".into(),
            hwh: "design.hwh".into(),
            clock_mhz: 50.0,
            timeout_ms: 5000,
            history_file: "fpga-hil-history.jsonl".into(),
            max_latency_regress_pct: 5.0,
            tests: Vec::new(),
        }
    }
}

impl HilConfig {
    pub fn load(path: &Path) -> Result<Self, String> {
        let content = fs::read_to_string(path)
            .map_err(|e| format!("failed to read config '{}': {e}", path.display()))?;
        Self::parse(&content)
    }

    pub fn parse(content: &str) -> Result<Self, String> {
        let mut cfg = HilConfig::default();
        let mut section = String::new();
        let mut current_test: Option<TestCase> = None;

        for (lineno, raw_line) in content.lines().enumerate() {
            let line = strip_comment(raw_line).trim();
            if line.is_empty() {
                continue;
            }
            if line == "[[tests]]" {
                if let Some(t) = current_test.take() {
                    cfg.tests.push(t);
                }
                section = "tests".into();
                current_test = Some(TestCase {
                    name: String::new(),
                    input: String::new(),
                    golden: String::new(),
                    timeout_ms: cfg.timeout_ms,
                    repeats: 1,
                });
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                if let Some(t) = current_test.take() {
                    cfg.tests.push(t);
                }
                section = line[1..line.len() - 1].trim().to_string();
                continue;
            }
            let (k, v) = line
                .split_once('=')
                .ok_or_else(|| format!("line {}: expected key = value", lineno + 1))?;
            let key = k.trim();
            let val = v.trim();

            match section.as_str() {
                "" | "project" => match key {
                    "project" | "name" => cfg.project = unquote(val)?,
                    "board" => cfg.board = normalize_board(&unquote(val)?)?,
                    "host" => cfg.host = unquote(val)?,
                    "bitstream" => cfg.bitstream = unquote(val)?,
                    "hwh" => cfg.hwh = unquote(val)?,
                    "clock_mhz" => cfg.clock_mhz = parse_f64(val, lineno)?,
                    "timeout_ms" => cfg.timeout_ms = parse_u64(val, lineno)?,
                    "history_file" => cfg.history_file = unquote(val)?,
                    "max_latency_regress_pct" => cfg.max_latency_regress_pct = parse_f64(val, lineno)?,
                    other => return Err(format!("line {}: unknown key '{other}'", lineno + 1)),
                },
                "tests" => {
                    let t = current_test
                        .as_mut()
                        .ok_or_else(|| format!("line {}: missing [[tests]] header", lineno + 1))?;
                    match key {
                        "name" => t.name = unquote(val)?,
                        "input" => t.input = unquote(val)?,
                        "golden" => t.golden = unquote(val)?,
                        "timeout_ms" => t.timeout_ms = parse_u64(val, lineno)?,
                        "repeats" => t.repeats = parse_u64(val, lineno)? as u32,
                        other => return Err(format!("line {}: unknown test key '{other}'", lineno + 1)),
                    }
                }
                other => return Err(format!("line {}: unknown section '[{other}]'", lineno + 1)),
            }
        }
        if let Some(t) = current_test.take() {
            cfg.tests.push(t);
        }
        if cfg.tests.is_empty() {
            return Err("config must define at least one [[tests]] entry".into());
        }
        for t in &cfg.tests {
            if t.name.is_empty() || t.input.is_empty() || t.golden.is_empty() {
                return Err("each [[tests]] entry requires name, input, and golden".into());
            }
        }
        Ok(cfg)
    }

    pub fn resolve_path(config_path: &Path, rel: &str) -> PathBuf {
        let p = Path::new(rel);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            config_path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(p)
        }
    }
}

pub fn default_template(project: &str, board: &str) -> String {
    format!(
        r#"project = "{project}"
board = "{board}"
host = "127.0.0.1:8765"
bitstream = "design.bit"
hwh = "design.hwh"
clock_mhz = 50.0
timeout_ms = 5000
history_file = "fpga-hil-history.jsonl"
max_latency_regress_pct = 5.0

[[tests]]
name = "smoke"
input = "input.bin"
golden = "golden.bin"
repeats = 3
timeout_ms = 5000
"#
    )
}

fn strip_comment(line: &str) -> &str {
    let mut in_str = false;
    let mut prev = '\0';
    for (i, ch) in line.char_indices() {
        if ch == '"' && prev != '\\' {
            in_str = !in_str;
        } else if ch == '#' && !in_str {
            return &line[..i];
        }
        prev = ch;
    }
    line
}

fn unquote(val: &str) -> Result<String, String> {
    if val.len() >= 2 && val.starts_with('"') && val.ends_with('"') {
        Ok(val[1..val.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\"))
    } else {
        Err(format!("expected quoted string, got '{val}'"))
    }
}

fn parse_u64(val: &str, lineno: usize) -> Result<u64, String> {
    val.parse::<u64>()
        .map_err(|_| format!("line {}: invalid integer '{val}'", lineno + 1))
}

fn parse_f64(val: &str, lineno: usize) -> Result<f64, String> {
    val.parse::<f64>()
        .map_err(|_| format!("line {}: invalid number '{val}'", lineno + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_default_template() {
        let cfg = HilConfig::parse(&default_template("fault-v", "pynq-z2")).unwrap();
        assert_eq!(cfg.project, "fault-v");
        assert_eq!(cfg.board, "pynq-z2");
        assert_eq!(cfg.tests.len(), 1);
        assert_eq!(cfg.tests[0].repeats, 3);
    }

    #[test]
    fn validates_supported_boards_only() {
        assert_eq!(normalize_board("z2").unwrap(), "pynq-z2");
        assert_eq!(normalize_board("pynq-z2").unwrap(), "pynq-z2");
        assert_eq!(normalize_board("zu").unwrap(), "pynq-zu");
        assert_eq!(normalize_board("pynq-zu").unwrap(), "pynq-zu");
        assert!(normalize_board("kv260").is_err());
    }
}
