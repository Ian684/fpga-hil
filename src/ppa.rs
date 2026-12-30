//! Optional integration with `sta-digest` and `util-budget` JSON reports.

use std::fs;
use std::path::Path;

use crate::json::{self, Json};

#[derive(Debug, Clone, Default)]
pub struct PpaMetrics {
    pub wns_ns: Option<f64>,
    pub fmax_mhz: Option<f64>,
    pub lut: Option<u64>,
    pub ff: Option<u64>,
    pub bram: Option<u64>,
    pub dsp: Option<u64>,
}

impl PpaMetrics {
    pub fn load_sta(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("failed to read STA report '{}': {e}", path.display()))?;
        let j = json::parse(&text)
            .map_err(|e| format!("invalid STA JSON '{}': {e}", path.display()))?;
        let mut m = Self::default();
        m.wns_ns = find_num(&j, &["wns_ns", "wns", "worst_negative_slack_ns"])
            .or_else(|| j.get("summary").and_then(|s| find_num(s, &["wns_ns", "wns"])));
        m.fmax_mhz = find_num(&j, &["fmax_mhz", "fmax"])
            .or_else(|| j.get("summary").and_then(|s| find_num(s, &["fmax_mhz", "fmax"])));
        Ok(m)
    }

    pub fn load_util(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("failed to read util report '{}': {e}", path.display()))?;
        let j = json::parse(&text)
            .map_err(|e| format!("invalid util JSON '{}': {e}", path.display()))?;
        let mut m = Self::default();
        let src = j.get("used").or_else(|| j.get("utilization")).unwrap_or(&j);
        m.lut = find_u64(src, &["lut", "luts", "slice_luts"]);
        m.ff = find_u64(src, &["ff", "ffs", "registers"]);
        m.bram = find_u64(src, &["bram", "bram_tiles", "ramb36"]);
        m.dsp = find_u64(src, &["dsp", "dsps", "dsp48"]);
        Ok(m)
    }

    pub fn merge(&mut self, other: &PpaMetrics) {
        if other.wns_ns.is_some() { self.wns_ns = other.wns_ns; }
        if other.fmax_mhz.is_some() { self.fmax_mhz = other.fmax_mhz; }
        if other.lut.is_some() { self.lut = other.lut; }
        if other.ff.is_some() { self.ff = other.ff; }
        if other.bram.is_some() { self.bram = other.bram; }
        if other.dsp.is_some() { self.dsp = other.dsp; }
    }

    pub fn to_json(&self) -> Json {
        json::obj(vec![
            ("wns_ns", self.wns_ns.map(Json::Number).unwrap_or(Json::Null)),
            ("fmax_mhz", self.fmax_mhz.map(Json::Number).unwrap_or(Json::Null)),
            ("lut", self.lut.map(|v| Json::Number(v as f64)).unwrap_or(Json::Null)),
            ("ff", self.ff.map(|v| Json::Number(v as f64)).unwrap_or(Json::Null)),
            ("bram", self.bram.map(|v| Json::Number(v as f64)).unwrap_or(Json::Null)),
            ("dsp", self.dsp.map(|v| Json::Number(v as f64)).unwrap_or(Json::Null)),
        ])
    }
}

fn find_num(j: &Json, keys: &[&str]) -> Option<f64> {
    for k in keys {
        if let Some(v) = j.get(k).and_then(|x| x.as_f64()) {
            return Some(v);
        }
    }
    None
}

fn find_u64(j: &Json, keys: &[&str]) -> Option<u64> {
    for k in keys {
        if let Some(v) = j.get(k).and_then(|x| x.as_u64()) {
            return Some(v);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sta_and_util_fields() {
        let sta = json::parse(r#"{"summary":{"wns_ns":1.42,"fmax_mhz":53.8}}"#).unwrap();
        let util = json::parse(r#"{"used":{"luts":1240,"ff":880,"bram":18,"dsp":4}}"#).unwrap();
        let mut p = PpaMetrics {
            wns_ns: sta.get("summary").and_then(|s| find_num(s, &["wns_ns"])),
            fmax_mhz: sta.get("summary").and_then(|s| find_num(s, &["fmax_mhz"])),
            ..Default::default()
        };
        let u = util.get("used").unwrap();
        p.merge(&PpaMetrics {
            lut: find_u64(u, &["luts"]),
            ff: find_u64(u, &["ff"]),
            bram: find_u64(u, &["bram"]),
            dsp: find_u64(u, &["dsp"]),
            ..Default::default()
        });
        assert_eq!(p.wns_ns, Some(1.42));
        assert_eq!(p.fmax_mhz, Some(53.8));
        assert_eq!(p.lut, Some(1240));
        assert_eq!(p.bram, Some(18));
    }
}
