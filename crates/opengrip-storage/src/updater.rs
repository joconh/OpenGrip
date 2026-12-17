//! Opt-in SemVer update checker for OpenGrip GitHub Releases (zero background telemetry).

use anyhow::{Result, anyhow};
use serde_json::Value;

pub const GITHUB_LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/joconh/OpenGrip/releases/latest";
pub const GITHUB_RELEASES_PAGE_URL: &str = "https://github.com/joconh/OpenGrip/releases";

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
    let tag = match val.get("tag_name").and_then(Value::as_str) {
        Some(tag) => tag,
        None => {
            if let Some(msg) = val.get("message").and_then(Value::as_str) {
                return Err(anyhow!("GitHub Releases API error: {msg}"));
            }
            return Err(anyhow!("Missing tag_name in release metadata"));
        }
    };
    let url = val
        .get("html_url")
        .and_then(Value::as_str)
        .unwrap_or(GITHUB_RELEASES_PAGE_URL)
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
    fn parses_semver_variants_and_rejects_invalid() {
        assert_eq!(
            SemVer::parse("1.2.3"),
            Some(SemVer {
                major: 1,
                minor: 2,
                patch: 3
            })
        );
        assert_eq!(
            SemVer::parse("  V2.10.4  "),
            Some(SemVer {
                major: 2,
                minor: 10,
                patch: 4
            })
        );
        assert_eq!(
            SemVer::parse("1.2"),
            Some(SemVer {
                major: 1,
                minor: 2,
                patch: 0
            })
        );
        assert_eq!(
            SemVer::parse("v1.2.3-beta.1"),
            Some(SemVer {
                major: 1,
                minor: 2,
                patch: 3
            })
        );

        assert_eq!(SemVer::parse(""), None);
        assert_eq!(SemVer::parse("1"), None);
        assert_eq!(SemVer::parse("abc.def"), None);
        assert_eq!(SemVer::parse("1.2.x"), None);
    }

    #[test]
    fn compares_semver_and_parses_release_json() {
        assert!(is_newer_version("0.15.0", "v0.16.0"));
        assert!(!is_newer_version("0.16.0", "v0.16.0"));
        assert!(!is_newer_version("0.16.0", "v0.15.9"));
        assert!(!is_newer_version("invalid", "v0.16.0"));
        assert!(!is_newer_version("0.16.0", "invalid"));

        // Update available
        let payload = r#"{"tag_name":"v0.17.0","html_url":"https://github.com/joconh/OpenGrip/releases/tag/v0.17.0"}"#;
        let res = parse_github_release_json("0.16.0", payload).unwrap();
        assert!(res.update_available);
        assert_eq!(res.current_version, "0.16.0");
        assert_eq!(res.latest_version, "v0.17.0");
        assert_eq!(
            res.release_url,
            "https://github.com/joconh/OpenGrip/releases/tag/v0.17.0"
        );
        assert!(res.summary.contains("Update available"));

        // Up-to-date branch + missing html_url falls back to default releases URL
        let up_to_date = r#"{"tag_name":"v0.17.0"}"#;
        let res2 = parse_github_release_json("0.17.0", up_to_date).unwrap();
        assert!(!res2.update_available);
        assert_eq!(res2.release_url, GITHUB_RELEASES_PAGE_URL);
        assert_eq!(
            GITHUB_LATEST_RELEASE_API_URL,
            "https://api.github.com/repos/joconh/OpenGrip/releases/latest"
        );
        assert!(res2.summary.contains("up to date"));

        // Error branches: invalid JSON, GitHub API error payload, and missing tag_name
        assert!(parse_github_release_json("0.17.0", "{not json").is_err());
        let api_err =
            parse_github_release_json("0.17.0", r#"{"message":"API rate limit exceeded"}"#)
                .unwrap_err()
                .to_string();
        assert!(api_err.contains("API rate limit exceeded"));
        assert!(
            parse_github_release_json("0.17.0", r#"{"html_url":"https://example.com"}"#).is_err()
        );
    }
}
