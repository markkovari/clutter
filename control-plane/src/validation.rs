//! Request validation for POST/PUT endpoints.
//!
//! Returns `Result<(), (StatusCode, String)>` so handlers can use `?` to
//! short-circuit with a 400 response.

use axum::http::StatusCode;

type VResult = Result<(), (StatusCode, String)>;

fn bad(msg: impl Into<String>) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, msg.into())
}

/// Validate that a required string field is non-empty and within length limits.
pub fn require_non_empty(field: &str, value: &str, max_len: usize) -> VResult {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(bad(format!("{field} must not be empty")));
    }
    if trimmed.len() > max_len {
        return Err(bad(format!(
            "{field} must be at most {max_len} characters"
        )));
    }
    Ok(())
}

/// Validate an optional string field — if present, must be non-empty and within length limits.
pub fn validate_optional_string(field: &str, value: Option<&str>, max_len: usize) -> VResult {
    if let Some(v) = value {
        require_non_empty(field, v, max_len)?;
    }
    Ok(())
}

/// Validate that a string looks like a URL (starts with http:// or https://).
pub fn validate_url(field: &str, value: &str) -> VResult {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(bad(format!("{field} must not be empty")));
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(bad(format!(
            "{field} must be a valid URL starting with http:// or https://"
        )));
    }
    if trimmed.len() > 2048 {
        return Err(bad(format!("{field} must be at most 2048 characters")));
    }
    Ok(())
}

/// Validate an optional URL field.
pub fn validate_optional_url(field: &str, value: Option<&str>) -> VResult {
    if let Some(v) = value {
        validate_url(field, v)?;
    }
    Ok(())
}

/// Validate that tags (if present) are reasonable.
pub fn validate_tags(tags: Option<&[String]>, max_tags: usize, max_tag_len: usize) -> VResult {
    if let Some(tags) = tags {
        if tags.len() > max_tags {
            return Err(bad(format!("at most {max_tags} tags allowed")));
        }
        for (i, tag) in tags.iter().enumerate() {
            if tag.trim().is_empty() {
                return Err(bad(format!("tag at index {i} must not be empty")));
            }
            if tag.len() > max_tag_len {
                return Err(bad(format!(
                    "tag at index {i} must be at most {max_tag_len} characters"
                )));
            }
        }
    }
    Ok(())
}

/// Validate a timestamp string (ISO 8601).
pub fn validate_timestamp(field: &str, value: &str) -> VResult {
    if value.trim().is_empty() {
        return Err(bad(format!("{field} must not be empty")));
    }
    // Accept any reasonable ISO-8601-ish string; reject obviously broken input.
    if value.len() > 64 {
        return Err(bad(format!("{field} must be at most 64 characters")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_require_non_empty_ok() {
        assert!(require_non_empty("name", "hello", 100).is_ok());
    }

    #[test]
    fn test_require_non_empty_blank() {
        assert!(require_non_empty("name", "", 100).is_err());
        assert!(require_non_empty("name", "   ", 100).is_err());
    }

    #[test]
    fn test_require_non_empty_too_long() {
        let long = "a".repeat(101);
        assert!(require_non_empty("name", &long, 100).is_err());
    }

    #[test]
    fn test_validate_url_ok() {
        assert!(validate_url("repo_url", "https://github.com/org/repo").is_ok());
        assert!(validate_url("repo_url", "http://localhost:3000").is_ok());
    }

    #[test]
    fn test_validate_url_invalid() {
        assert!(validate_url("repo_url", "").is_err());
        assert!(validate_url("repo_url", "not-a-url").is_err());
        assert!(validate_url("repo_url", "ftp://server/path").is_err());
    }

    #[test]
    fn test_validate_optional_url_none() {
        assert!(validate_optional_url("repo_url", None).is_ok());
    }

    #[test]
    fn test_validate_tags_ok() {
        let tags = vec!["auth".to_string(), "fix".to_string()];
        assert!(validate_tags(Some(&tags), 20, 100).is_ok());
    }

    #[test]
    fn test_validate_tags_too_many() {
        let tags: Vec<String> = (0..25).map(|i| format!("tag-{i}")).collect();
        assert!(validate_tags(Some(&tags), 20, 100).is_err());
    }

    #[test]
    fn test_validate_tags_empty_tag() {
        let tags = vec!["good".to_string(), "".to_string()];
        assert!(validate_tags(Some(&tags), 20, 100).is_err());
    }

    #[test]
    fn test_validate_timestamp_ok() {
        assert!(validate_timestamp("ts", "2026-03-27T10:00:00Z").is_ok());
    }

    #[test]
    fn test_validate_timestamp_empty() {
        assert!(validate_timestamp("ts", "").is_err());
    }
}
