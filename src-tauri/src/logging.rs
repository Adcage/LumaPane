//! Dual-output sanitized rolling logger built on `tracing`, `tracing-subscriber`, and `tracing-appender`.

use std::env;
use std::fs;
use std::io;
use std::path::Path;

use serde_json::{Map, Value};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{fmt, EnvFilter};

const REDACTED_PLACEHOLDER: &str = "[REDACTED]";
/// Maximum number of daily rolling log files retained in `logs/` to prevent unbounded disk growth.
pub const DEFAULT_MAX_LOG_FILES: usize = 14;

const SENSITIVE_KEY_TOKENS: [&str; 10] = [
    "password",
    "secret",
    "token",
    "api_key",
    "apikey",
    "authorization",
    "cookie",
    "dsn",
    "private_key",
    "privatekey",
];

/// RAII guard that flushes queued non-blocking file logs when dropped.
pub struct LogGuard(#[allow(dead_code)] WorkerGuard);

/// Initializes the global `tracing` subscriber with a daily rolling file sink and
/// an optional stdout sink in development/debug builds.
///
/// Calling this function multiple times in the same process (for example across test cases)
/// is safe: subsequent calls return `Ok(None)` without panicking.
pub fn init_logging(log_dir: &Path, default_level: &str) -> io::Result<Option<LogGuard>> {
    fs::create_dir_all(log_dir)?;

    let file_appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("lumapane.log")
        .max_log_files(DEFAULT_MAX_LOG_FILES)
        .build(log_dir)
        .map_err(io::Error::other)?;
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

    let env_filter = build_env_filter(default_level);

    let file_layer = fmt::layer()
        .with_writer(non_blocking)
        .with_ansi(false)
        .with_target(true)
        .with_level(true);

    let enable_console = cfg!(debug_assertions)
        || env::var("APP_ENV")
            .ok()
            .as_deref()
            .is_some_and(|val| val.eq_ignore_ascii_case("development"));

    let console_layer = enable_console.then(|| {
        fmt::layer()
            .with_writer(io::stdout)
            .with_target(true)
            .with_level(true)
    });

    let init_result = tracing_subscriber::registry()
        .with(env_filter)
        .with(file_layer)
        .with(console_layer)
        .try_init();

    match init_result {
        Ok(()) => Ok(Some(LogGuard(guard))),
        Err(_) => Ok(None),
    }
}

fn build_env_filter(default_level: &str) -> EnvFilter {
    let raw_filter = env::var("RUST_LOG")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| env::var("LOG_LEVEL").ok().filter(|v| !v.trim().is_empty()))
        .unwrap_or_else(|| {
            let trimmed = default_level.trim();
            if trimmed.is_empty() {
                "info".to_string()
            } else {
                trimmed.to_string()
            }
        });

    EnvFilter::try_new(&raw_filter).unwrap_or_else(|_| EnvFilter::new("info"))
}

fn is_sensitive_key(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .map(|ch| {
            if ch == '-' {
                '_'
            } else {
                ch.to_ascii_lowercase()
            }
        })
        .collect();

    SENSITIVE_KEY_TOKENS
        .iter()
        .any(|token| normalized.contains(token))
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn is_unquoted_value_delimiter(b: u8) -> bool {
    b.is_ascii_whitespace() || matches!(b, b',' | b';' | b'&' | b'}' | b']' | b')' | b'"' | b'\'')
}

fn skip_horizontal_spaces(bytes: &[u8], mut idx: usize) -> usize {
    while idx < bytes.len() && matches!(bytes[idx], b' ' | b'\t') {
        idx += 1;
    }
    idx
}

fn consume_unquoted_token(bytes: &[u8], mut idx: usize) -> usize {
    while idx < bytes.len() && !is_unquoted_value_delimiter(bytes[idx]) {
        idx += 1;
    }
    idx
}

fn consume_quoted_value(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut idx = start + 1;
    while idx < bytes.len() {
        if bytes[idx] == b'\\' && idx + 1 < bytes.len() {
            idx += 2;
            continue;
        }
        if bytes[idx] == quote {
            return idx + 1;
        }
        idx += 1;
    }
    bytes.len()
}

fn starts_with_auth_scheme(slice: &str) -> Option<usize> {
    for scheme in ["bearer", "basic"] {
        if slice.len() > scheme.len()
            && slice.is_char_boundary(scheme.len())
            && slice[..scheme.len()].eq_ignore_ascii_case(scheme)
        {
            let next_byte = slice.as_bytes()[scheme.len()];
            if matches!(next_byte, b' ' | b'\t') {
                return Some(scheme.len());
            }
        }
    }
    None
}

/// Redacts sensitive credential fragments inside free-form log strings.
#[must_use]
pub fn redact_sensitive_text(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        let prev_is_ident = i > 0 && is_ident_byte(bytes[i - 1]);
        if !prev_is_ident && is_ident_byte(bytes[i]) {
            let mut ident_end = i;
            while ident_end < bytes.len() && is_ident_byte(bytes[ident_end]) {
                ident_end += 1;
            }
            let ident = &input[i..ident_end];

            if ident.eq_ignore_ascii_case("bearer") {
                let after_spaces = skip_horizontal_spaces(bytes, ident_end);
                if after_spaces > ident_end && after_spaces < bytes.len() {
                    let token_end = consume_unquoted_token(bytes, after_spaces);
                    if token_end > after_spaces {
                        out.push_str(&input[i..after_spaces]);
                        out.push_str(REDACTED_PLACEHOLDER);
                        i = token_end;
                        continue;
                    }
                }
            }

            if is_sensitive_key(ident) {
                let after_ident = skip_horizontal_spaces(bytes, ident_end);
                if after_ident < bytes.len() && matches!(bytes[after_ident], b'=' | b':') {
                    let val_start = skip_horizontal_spaces(bytes, after_ident + 1);
                    if val_start >= bytes.len() {
                        out.push_str(&input[i..val_start]);
                        i = val_start;
                        continue;
                    }

                    if matches!(bytes[val_start], b'"' | b'\'') {
                        let quote = bytes[val_start] as char;
                        let val_end = consume_quoted_value(bytes, val_start);
                        out.push_str(&input[i..val_start]);
                        out.push(quote);
                        out.push_str(REDACTED_PLACEHOLDER);
                        if val_end > val_start + 1 && bytes[val_end - 1] == bytes[val_start] {
                            out.push(quote);
                        }
                        i = val_end;
                        continue;
                    }

                    if let Some(scheme_len) = starts_with_auth_scheme(&input[val_start..]) {
                        let cred_start = skip_horizontal_spaces(bytes, val_start + scheme_len);
                        let cred_end = consume_unquoted_token(bytes, cred_start);
                        if cred_end > cred_start {
                            out.push_str(&input[i..val_start]);
                            out.push_str(REDACTED_PLACEHOLDER);
                            i = cred_end;
                            continue;
                        }
                    }

                    let val_end = consume_unquoted_token(bytes, val_start);
                    out.push_str(&input[i..val_start]);
                    if val_end > val_start {
                        out.push_str(REDACTED_PLACEHOLDER);
                        i = val_end;
                    } else {
                        i = val_start;
                    }
                    continue;
                }
            }

            out.push_str(ident);
            i = ident_end;
            continue;
        }

        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    out
}

fn truncate_str(input: &str, max_str_len: usize) -> String {
    let total_chars = input.chars().count();
    if total_chars <= max_str_len {
        return input.to_string();
    }

    let prefix: String = input.chars().take(max_str_len).collect();
    let truncated = total_chars - max_str_len;
    format!("{prefix}...[truncated {truncated} chars]")
}

/// Recursively sanitizes JSON payloads by redacting sensitive keys and truncating oversized strings.
#[must_use]
pub fn sanitize_json_value(value: &Value, max_str_len: usize) -> Value {
    match value {
        Value::Object(map) => {
            let mut sanitized = Map::with_capacity(map.len());
            for (key, val) in map {
                if is_sensitive_key(key) {
                    sanitized.insert(key.clone(), Value::String(REDACTED_PLACEHOLDER.to_string()));
                } else {
                    sanitized.insert(key.clone(), sanitize_json_value(val, max_str_len));
                }
            }
            Value::Object(sanitized)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| sanitize_json_value(item, max_str_len))
                .collect(),
        ),
        Value::String(text) => {
            let redacted = redact_sensitive_text(text);
            Value::String(truncate_str(&redacted, max_str_len))
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => value.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::json;

    use super::{
        init_logging, redact_sensitive_text, sanitize_json_value, DEFAULT_MAX_LOG_FILES,
    };

    fn unique_temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!("lumapane-{label}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn sanitize_json_value_redacts_sensitive_keys_case_insensitively() {
        let payload = json!({
            "module": "ipc",
            "password": "my-secret-password",
            "apiKey": "sk-live-123456",
            "api_key": "sk-underscore-999",
            "Authorization": "Bearer super-secret-jwt",
            "nested": {
                "clientSecret": "top-secret",
                "accessToken": "tok-abc",
                "cookie": "sid=xyz",
                "sentryDsn": "https://key@sentry.io/1",
                "private_key": "-----BEGIN PRIVATE KEY-----",
                "safeField": "ok"
            },
            "items": [
                { "token": "item-token", "label": "visible" }
            ]
        });

        let sanitized = sanitize_json_value(&payload, 128);

        assert_eq!(sanitized["module"], json!("ipc"));
        assert_eq!(sanitized["password"], json!("[REDACTED]"));
        assert_eq!(sanitized["apiKey"], json!("[REDACTED]"));
        assert_eq!(sanitized["api_key"], json!("[REDACTED]"));
        assert_eq!(sanitized["Authorization"], json!("[REDACTED]"));
        assert_eq!(sanitized["nested"]["clientSecret"], json!("[REDACTED]"));
        assert_eq!(sanitized["nested"]["accessToken"], json!("[REDACTED]"));
        assert_eq!(sanitized["nested"]["cookie"], json!("[REDACTED]"));
        assert_eq!(sanitized["nested"]["sentryDsn"], json!("[REDACTED]"));
        assert_eq!(sanitized["nested"]["private_key"], json!("[REDACTED]"));
        assert_eq!(sanitized["nested"]["safeField"], json!("ok"));
        assert_eq!(sanitized["items"][0]["token"], json!("[REDACTED]"));
        assert_eq!(sanitized["items"][0]["label"], json!("visible"));
    }

    #[test]
    fn sanitize_json_value_truncates_long_strings_including_unicode() {
        let ascii_long = "a".repeat(25);
        let unicode_long = "中".repeat(12);
        let payload = json!({
            "ascii": ascii_long,
            "unicode": unicode_long,
            "short": "exact10chr"
        });

        let sanitized = sanitize_json_value(&payload, 10);

        assert_eq!(
            sanitized["ascii"],
            json!("aaaaaaaaaa...[truncated 15 chars]")
        );
        assert_eq!(
            sanitized["unicode"],
            json!("中中中中中中中中中中...[truncated 2 chars]")
        );
        assert_eq!(sanitized["short"], json!("exact10chr"));
    }

    #[test]
    fn redact_sensitive_text_masks_inline_credentials_and_preserves_safe_text() {
        let line = "request failed authorization: Bearer secret-jwt-123 password=hunter2 token=\"tok_999\" action=patch_config";
        let redacted = redact_sensitive_text(line);

        assert!(
            !redacted.contains("secret-jwt-123"),
            "bearer token leaked: {redacted}"
        );
        assert!(!redacted.contains("hunter2"), "password leaked: {redacted}");
        assert!(!redacted.contains("tok_999"), "token leaked: {redacted}");
        assert!(
            redacted.contains("[REDACTED]"),
            "redacted marker missing: {redacted}"
        );
        assert!(
            redacted.contains("action=patch_config"),
            "safe text altered: {redacted}"
        );
    }

    #[test]
    fn redact_sensitive_text_does_not_duplicate_empty_values() {
        assert_eq!(
            redact_sensitive_text("password=&action=ok"),
            "password=&action=ok"
        );
        assert_eq!(redact_sensitive_text("token=, next=1"), "token=, next=1");
        assert_eq!(redact_sensitive_text("secret="), "secret=");
    }

    #[test]
    fn init_logging_returns_error_without_panicking_when_log_dir_is_file() {
        let dir = unique_temp_dir("logs-file-conflict");
        fs::create_dir_all(&dir).expect("temp dir should be created");
        let file_path = dir.join("not-a-dir");
        fs::write(&file_path, b"occupied").expect("blocking file should be created");

        let result = init_logging(&file_path, "info");
        assert!(
            result.is_err(),
            "init_logging should return Err when target is a file"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn init_logging_creates_directory_and_is_safe_on_repeated_calls() {
        let dir1 = unique_temp_dir("logs-first");
        let dir2 = unique_temp_dir("logs-second");

        assert!(!dir1.exists());
        let first = init_logging(&dir1, "info").expect("first init_logging must succeed");
        assert!(dir1.is_dir(), "first log directory should be created");

        tracing::info!(
            module = "logging_test",
            action = "init_check",
            "smoke log event"
        );

        let second = init_logging(&dir2, "debug").expect("second init_logging must not fail");
        assert!(dir2.is_dir(), "second log directory should also be created");
        assert!(
            second.is_none(),
            "second init_logging should return Ok(None) when global subscriber is already set"
        );

        drop(first);
        let _ = fs::remove_dir_all(&dir1);
        let _ = fs::remove_dir_all(&dir2);
    }

    #[test]
    fn rolling_log_retention_cap_is_bounded_and_positive() {
        const {
            assert!(DEFAULT_MAX_LOG_FILES >= 7);
            assert!(DEFAULT_MAX_LOG_FILES <= 30);
        }
    }
}
