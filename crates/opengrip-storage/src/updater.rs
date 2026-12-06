//! Opt-in SemVer update checker for OpenGrip GitHub Releases (zero background telemetry).

use anyhow::{Result, anyhow};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let clean = raw.trim().trim_start_matches(['v', 'V']);
        let base = clean.split('-').next().unwrap_or(clean);
        let mut parts = base.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next().unwrap_or("0").parse().ok()?;
        Some(Self {
            major,
            minor,
            patch,
        })
    }
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (SemVer::parse(current), SemVer::parse(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    pub summary: String,
}

/// Parse a GitHub `/releases/latest` JSON payload into an `UpdateCheckResult`.
pub fn parse_github_release_json(
    current_version: &str,
    json_str: &str,
) -> Result<UpdateCheckResult> {
    let val: Value = serde_json::from_str(json_str)
        .map_err(|e| anyhow!("Invalid release metadata JSON: {e}"))?;
    let tag = val
        .get("tag_name")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing tag_name in release metadata"))?;
    let url = val
        .get("html_url")
        .and_then(Value::as_str)
        .unwrap_or("https://github.com/joaquinocon/OpenGrip/releases")
        .to_string();
    let update_available = is_newer_version(current_version, tag);
    let summary = if update_available {
        format!("Update available: {current_version} → {tag}")
    } else {
        format!("OpenGrip {current_version} is up to date (latest: {tag})")
    };
    Ok(UpdateCheckResult {
        current_version: current_version.to_string(),
        latest_version: tag.to_string(),
        update_available,
        release_url: url,
        summary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_and_parses_release_json() {
        assert!(is_newer_version("0.15.0", "v0.16.0"));
        assert!(!is_newer_version("0.16.0", "v0.16.0"));
        assert!(!is_newer_version("0.16.0", "v0.15.9"));

        let payload = r#"{"tag_name":"v0.17.0","html_url":"https://github.com/joaquinocon/OpenGrip/releases/tag/v0.17.0"}"#;
        let res = parse_github_release_json("0.16.0", payload).unwrap();
        assert!(res.update_available);
        assert_eq!(res.latest_version, "v0.17.0");
    }
}
