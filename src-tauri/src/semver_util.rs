//! Tiny semver helpers shared by the CLI probes (Grok Build CLI version gates).
//!
//! Only `major.minor.patch` matters here: an optional `v` prefix and any
//! pre-release / build suffix are ignored.

/// Strip optional `v` / `V` prefix and parse `major.minor.patch` (extra suffix ignored).
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let s = raw.trim().trim_start_matches(['v', 'V']);
    if s.is_empty() {
        return None;
    }
    // Drop pre-release / build metadata: 1.2.3-beta.1+meta → 1.2.3
    let core = s.split(['-', '+']).next().unwrap_or(s);
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

/// True when `remote` is a higher semver than `current`.
#[allow(dead_code)]
pub fn is_remote_newer(current: &str, remote: &str) -> bool {
    match (parse_semver(current), parse_semver(remote)) {
        (Some(a), Some(b)) => b > a,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_semver_strips_v_and_prerelease() {
        assert_eq!(parse_semver("v0.1.5"), Some((0, 1, 5)));
        assert_eq!(parse_semver("0.1.5"), Some((0, 1, 5)));
        assert_eq!(parse_semver("1.2.3-beta.1"), Some((1, 2, 3)));
        assert_eq!(parse_semver("2.0"), Some((2, 0, 0)));
        assert!(parse_semver("").is_none());
        assert!(parse_semver("nope").is_none());
    }

    #[test]
    fn is_remote_newer_orders() {
        assert!(!is_remote_newer("0.1.5", "v0.1.5"));
        assert!(!is_remote_newer("0.1.5", "0.1.4"));
        assert!(is_remote_newer("0.1.5", "v0.1.6"));
        assert!(is_remote_newer("0.1.5", "0.2.0"));
        assert!(is_remote_newer("0.9.9", "1.0.0"));
        assert!(!is_remote_newer("bad", "0.1.0"));
    }
}
