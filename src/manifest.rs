//! Immutable SHA-256 bundle manifest packer and verifier (`schema_version: "1.0"`).

use std::fs;
use std::path::Path;

use crate::config::HilConfig;
use crate::json::{self, Json};
use crate::sha256::sha256_file_hex;

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub role: String,
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone)]
pub struct BundleManifest {
    pub schema_version: String,
    pub project: String,
    pub board: String,
    pub clock_mhz: f64,
    pub files: Vec<FileEntry>,
    pub bundle_sha256: String,
}

impl BundleManifest {
    pub fn build(config_path: &Path, cfg: &HilConfig) -> Result<Self, String> {
        let mut files = Vec::new();
        for (role, rel) in [("bitstream", &cfg.bitstream), ("hwh", &cfg.hwh)] {
            let full = HilConfig::resolve_path(config_path, rel);
            let (sha256, bytes) = sha256_file_hex(&full)
                .map_err(|e| format!("failed to hash {role} '{}': {e}", full.display()))?;
            files.push(FileEntry {
                role: role.into(),
                path: rel.clone(),
                sha256,
                bytes,
            });
        }
        for t in &cfg.tests {
            for (kind, rel) in [("input", &t.input), ("golden", &t.golden)] {
                let full = HilConfig::resolve_path(config_path, rel);
                let (sha256, bytes) = sha256_file_hex(&full).map_err(|e| {
                    format!("failed to hash test '{}' {kind} '{}': {e}", t.name, full.display())
                })?;
                files.push(FileEntry {
                    role: format!("test:{}:{kind}", t.name),
                    path: rel.clone(),
                    sha256,
                    bytes,
                });
            }
        }
        let mut canonical = String::new();
        for f in &files {
            canonical.push_str(&format!("{}|{}|{}|{}\n", f.role, f.path, f.sha256, f.bytes));
        }
        let bundle_sha256 = crate::sha256::sha256_hex(canonical.as_bytes());
        Ok(Self {
            schema_version: "1.0".into(),
            project: cfg.project.clone(),
            board: cfg.board.clone(),
            clock_mhz: cfg.clock_mhz,
            files,
            bundle_sha256,
        })
    }

    pub fn to_json(&self) -> Json {
        let entries = self
            .files
            .iter()
            .map(|f| {
                json::obj(vec![
                    ("role", Json::String(f.role.clone())),
                    ("path", Json::String(f.path.clone())),
                    ("sha256", Json::String(f.sha256.clone())),
                    ("bytes", Json::Number(f.bytes as f64)),
                ])
            })
            .collect();
        json::obj(vec![
            ("schema_version", Json::String(self.schema_version.clone())),
            ("project", Json::String(self.project.clone())),
            ("board", Json::String(self.board.clone())),
            ("clock_mhz", Json::Number(self.clock_mhz)),
            ("bundle_sha256", Json::String(self.bundle_sha256.clone())),
            ("files", Json::Array(entries)),
        ])
    }

    pub fn write_to(&self, path: &Path) -> Result<(), String> {
        fs::write(path, self.to_json().to_json_pretty() + "\n")
            .map_err(|e| format!("failed to write manifest '{}': {e}", path.display()))
    }
}
