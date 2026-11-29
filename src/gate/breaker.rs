use crate::types::Digest;

/// Normalizes volatile runtime noise (timestamps, temp directories, PIDs) while preserving
/// meaningful diagnostic tokens for failure fingerprinting (§13.2).
pub fn normalize_failure_text(raw: &str, workspace_prefix: Option<&str>) -> String {
    let mut s = raw.to_string();
    if let Some(ws) = workspace_prefix
        && !ws.is_empty()
    {
        s = s.replace(ws, "<WORKSPACE>");
    }
    // Strip temp directory prefixes commonly seen on macOS/Linux
    let mut lines = Vec::new();
    for line in s.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Normalize ISO-like timestamps (YYYY-MM-DDTHH:MM:SS...)
        let normalized_words: Vec<String> = trimmed
            .split_whitespace()
            .map(|tok| {
                if looks_like_timestamp(tok) {
                    "<TIMESTAMP>".to_string()
                } else if tok.contains("/var/folders/") || tok.contains("/tmp/") {
                    "<TMPPATH>".to_string()
                } else if tok.ends_with("ms") && tok[..tok.len() - 2].parse::<f64>().is_ok() {
                    "<DUR>".to_string()
                } else {
                    tok.to_string()
                }
            })
            .collect();
        lines.push(normalized_words.join(" "));
    }
    lines.join("\n")
}

pub fn compute_failure_signature(
    failed_obligations: &[String],
    failed_checks: &[String],
    categories: &[String],
    normalized_summary: &str,
) -> String {
    let mut obs = failed_obligations.to_vec();
    obs.sort();
    obs.dedup();
    let mut chks = failed_checks.to_vec();
    chks.sort();
    chks.dedup();
    let mut cats = categories.to_vec();
    cats.sort();
    cats.dedup();

    let canonical = format!(
        "fail-v1|obs={}|chk={}|cat={}|msg={}",
        obs.join(","),
        chks.join(","),
        cats.join(","),
        normalized_summary
    );
    Digest::from_sha256_bytes(canonical.as_bytes()).to_string()
}

fn looks_like_timestamp(tok: &str) -> bool {
    let b = tok.as_bytes();
    b.len() >= 19
        && b[0..4].iter().all(|c| c.is_ascii_digit())
        && b[4] == b'-'
        && b[5..7].iter().all(|c| c.is_ascii_digit())
        && b[7] == b'-'
        && b[8..10].iter().all(|c| c.is_ascii_digit())
        && (b[10] == b'T' || b[10] == b' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_timestamps_and_durations() {
        let a = normalize_failure_text("2026-11-29T10:00:01Z FAIL TestFoo 12.3ms", Some("/tmp/ws1"));
        let b = normalize_failure_text("2026-11-29T10:05:99Z FAIL TestFoo 98.1ms", Some("/tmp/ws2"));
        assert_eq!(a, b);
    }
}
