//! Optional integration with `sta-digest`, `util-budget`, and `pwr-budget` JSON reports.

use std::fs;
use std::path::Path;

use crate::json::{self, Json};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PpaMetrics {
    pub wns_ns: Option<f64>,
    pub tns_ns: Option<f64>,
    pub fmax_mhz: Option<f64>,
    pub lut: Option<u64>,
    pub ff: Option<u64>,
    pub bram: Option<u64>,
    pub dsp: Option<u64>,
    pub power_mw: Option<f64>,
}

impl PpaMetrics {
    pub fn load_sta(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("failed to read STA report '{}': {e}", path.display()))?;
        let j = json::parse(&text)
            .map_err(|e| format!("invalid STA JSON '{}': {e}", path.display()))?;
        let sum = j.get("summary").unwrap_or(&j);
        Ok(Self {
            wns_ns: find_num(sum, &["wns_ns", "wns", "worst_negative_slack_ns"])
                .or_else(|| find_num(&j, &["wns_ns", "wns"])),
            tns_ns: find_num(sum, &["tns_ns", "tns", "total_negative_slack_ns"])
                .or_else(|| find_num(&j, &["tns_ns", "tns"])),
            fmax_mhz: find_num(sum, &["fmax_mhz", "fmax"])
                .or_else(|| find_num(&j, &["fmax_mhz", "fmax"])),
            ..Default::default()
        })
    }

    pub fn load_util(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("failed to read util report '{}': {e}", path.display()))?;
        let j = json::parse(&text)
            .map_err(|e| format!("invalid util JSON '{}': {e}", path.display()))?;
        let src = j.get("used").or_else(|| j.get("utilization")).unwrap_or(&j);
        Ok(Self {
            lut: find_u64(src, &["lut", "luts", "slice_luts"]),
            ff: find_u64(src, &["ff", "ffs", "registers"]),
            bram: find_u64(src, &["bram", "bram_tiles", "ramb36"]),
            dsp: find_u64(src, &["dsp", "dsps", "dsp48"]),
            ..Default::default()
        })
    }

    pub fn load_power(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("failed to read power report '{}': {e}", path.display()))?;
        let j = json::parse(&text)
            .map_err(|e| format!("invalid power JSON '{}': {e}", path.display()))?;
        let src = j.get("summary").or_else(|| j.get("power")).unwrap_or(&j);
        let power_mw = find_num(src, &["total_mw", "power_mw", "dynamic_mw"])
            .or_else(|| find_num(src, &["total_w", "power_w"]).map(|w| w * 1000.0));
        Ok(Self {
            power_mw,
            ..Default::default()
        })
    }

    pub fn merge(&mut self, other: &PpaMetrics) {
        if other.wns_ns.is_some() { self.wns_ns = other.wns_ns; }
        if other.tns_ns.is_some() { self.tns_ns = other.tns_ns; }
        if other.fmax_mhz.is_some() { self.fmax_mhz = other.fmax_mhz; }
        if other.lut.is_some() { self.lut = other.lut; }
        if other.ff.is_some() { self.ff = other.ff; }
        if other.bram.is_some() { self.bram = other.bram; }
        if other.dsp.is_some() { self.dsp = other.dsp; }
        if other.power_mw.is_some() { self.power_mw = other.power_mw; }
    }

    pub fn to_json(&self) -> Json {
        json::obj(vec![
            ("wns_ns", self.wns_ns.map(Json::Number).unwrap_or(Json::Null)),
            ("tns_ns", self.tns_ns.map(Json::Number).unwrap_or(Json::Null)),
            ("fmax_mhz", self.fmax_mhz.map(Json::Number).unwrap_or(Json::Null)),
            ("lut", self.lut.map(|v| Json::Number(v as f64)).unwrap_or(Json::Null)),
            ("ff", self.ff.map(|v| Json::Number(v as f64)).unwrap_or(Json::Null)),
            ("bram", self.bram.map(|v| Json::Number(v as f64)).unwrap_or(Json::Null)),
            ("dsp", self.dsp.map(|v| Json::Number(v as f64)).unwrap_or(Json::Null)),
            ("power_mw", self.power_mw.map(Json::Number).unwrap_or(Json::Null)),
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
    fn parses_sta_util_and_power_fields() {
        let sta = json::parse(r#"{"summary":{"wns_ns":1.42,"tns_ns":0.0,"fmax_mhz":53.8}}"#).unwrap();
        let util = json::parse(r#"{"used":{"luts":1240,"ff":880,"bram":18,"dsp":4}}"#).unwrap();
        let pwr = json::parse(r#"{"summary":{"total_w":0.85}}"#).unwrap();
        let mut p = PpaMetrics {
            wns_ns: sta.get("summary").and_then(|s| find_num(s, &["wns_ns"])),
            tns_ns: sta.get("summary").and_then(|s| find_num(s, &["tns_ns"])),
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
        let pw = pwr.get("summary").and_then(|s| find_num(s, &["total_w"]).map(|w| w * 1000.0));
        p.merge(&PpaMetrics {
            power_mw: pw,
            ..Default::default()
        });
        assert_eq!(p.wns_ns, Some(1.42));
        assert_eq!(p.tns_ns, Some(0.0));
        assert_eq!(p.fmax_mhz, Some(53.8));
        assert_eq!(p.lut, Some(1240));
        assert_eq!(p.bram, Some(18));
        assert_eq!(p.power_mw, Some(850.0));
    }
}
