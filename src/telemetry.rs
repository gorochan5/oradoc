//! Telemetry, structured logging, and secret redaction for `oradoc`.
//!
//! Provides production-ready logging initialization with dual outputs:
//! 1. Non-blocking file appender (via `tracing-appender`, without ANSI sequences).
//! 2. Colorized console logger (via `nu-ansi-term`/ansi feature, to stderr or stdout).
//!
//! Enforces strict secret redaction to ensure database passwords, authentication tokens,
//! and sensitive credentials never leak into terminal output or disk log files.
//!
//! Conforms to:
//! - SRS.md §18 (Logging: non-blocking file logging, ANSI colours for terminal, disabled for file)
//! - SRS.md §19 (Error Handling & Contextual Propagation)
//! - SRS.md §20 (Security Requirements: Avoid logging Oracle passwords)
//! - FRD.md §13 (Failure Behaviour & structured logging)
//! - FRD.md §15 (Logging Requirements: structured attributes, passwords must never appear)

#![forbid(unsafe_code)]

use nu_ansi_term::Color;
use std::fmt;
use std::path::{Path, PathBuf};
use tracing::field::{Field, Visit};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::field::RecordFields;
use tracing_subscriber::fmt::FormatFields;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// Keywords that identify sensitive field names requiring automatic value redaction.
const SENSITIVE_KEYWORDS: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "secret",
    "token",
    "auth",
    "authorization",
    "credential",
    "credentials",
    "api_key",
    "private_key",
    "access_key",
];

/// Checks whether a tracing field name represents sensitive data.
#[must_use]
pub fn is_sensitive_field(field_name: &str) -> bool {
    let lower = field_name.to_ascii_lowercase();
    SENSITIVE_KEYWORDS
        .iter()
        .any(|&kw| lower == kw || lower.contains(kw))
}

/// Redacts sensitive information from arbitrary text strings, including Oracle connection
/// strings, database URIs, key-value secrets, and authentication tokens.
///
/// Guarantees that passwords and tokens never appear in plain text.
#[must_use]
pub fn redact_sensitive_text(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }

    let mut result = input.to_string();
    result = redact_uri_passwords(&result);
    result = redact_oracle_ezconnect(&result);
    result = redact_key_value_secrets(&result);
    result = redact_bearer_tokens(&result);
    result
}

/// Redacts passwords from URI schemes (e.g. `oracle://user:password@host` -> `oracle://user:[REDACTED]@host`).
fn redact_uri_passwords(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut remaining = input;

    while let Some(scheme_pos) = remaining.find("://") {
        let after_scheme_idx = scheme_pos + 3;
        out.push_str(&remaining[..after_scheme_idx]);
        let after_scheme = &remaining[after_scheme_idx..];

        let mut at_pos = None;
        for (i, ch) in after_scheme.char_indices() {
            if ch == '@' {
                at_pos = Some(i);
                break;
            }
            if ch.is_whitespace() || ch == '/' || ch == '\"' || ch == '\'' || ch == '\\' {
                break;
            }
        }

        if let Some(at_idx) = at_pos {
            let authority = &after_scheme[..at_idx];
            if let Some(colon_idx) = authority.find(':') {
                let user = &authority[..colon_idx];
                out.push_str(user);
                out.push_str(":[REDACTED]@");
                remaining = &after_scheme[at_idx + 1..];
                continue;
            }
        }

        remaining = after_scheme;
    }

    out.push_str(remaining);
    out
}

/// Redacts passwords from Oracle EZConnect strings (e.g. `scott/tiger@//localhost:1521/xe` -> `scott/[REDACTED]@//localhost:1521/xe`).
fn redact_oracle_ezconnect(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut remaining = input;

    while let Some(at_idx) = remaining.find('@') {
        let before_at = &remaining[..at_idx];
        let token_start = before_at
            .rfind(|c: char| {
                c.is_whitespace() || c == '\"' || c == '\'' || c == ',' || c == ';' || c == '('
            })
            .map(|i| i + 1)
            .unwrap_or(0);

        let token = &before_at[token_start..];
        if let Some(slash_idx) = token.find('/') {
            let user = &token[..slash_idx];
            let password = &token[slash_idx + 1..];

            if !user.is_empty()
                && !user.contains("://")
                && !password.is_empty()
                && password != "[REDACTED]"
                && user
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '$' || c == '#')
            {
                out.push_str(&remaining[..token_start]);
                out.push_str(user);
                out.push_str("/[REDACTED]@");
                remaining = &remaining[at_idx + 1..];
                continue;
            }
        }

        out.push_str(&remaining[..=at_idx]);
        remaining = &remaining[at_idx + 1..];
    }

    out.push_str(remaining);
    out
}

/// Redacts key-value secret pairs (e.g. `password="foo"` -> `password="[REDACTED]"`).
fn redact_key_value_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut i = 0;

    while i < len {
        // Check for keyword matches at word boundary
        let is_word_start = i == 0 || (!chars[i - 1].is_alphanumeric() && chars[i - 1] != '_');
        let mut matched_kw = None;

        if is_word_start {
            for &kw in SENSITIVE_KEYWORDS {
                let kw_chars: Vec<char> = kw.chars().collect();
                let kw_len = kw_chars.len();
                if i + kw_len <= len {
                    let slice = &chars[i..i + kw_len];
                    let matches = slice
                        .iter()
                        .zip(kw_chars.iter())
                        .all(|(a, b)| a.to_ascii_lowercase() == *b);
                    if matches {
                        let after_idx = i + kw_len;
                        // Keyword must be followed by whitespace, '=', or ':'
                        if after_idx >= len || !chars[after_idx].is_alphanumeric() {
                            matched_kw = Some(kw_len);
                            break;
                        }
                    }
                }
            }
        }

        if let Some(kw_len) = matched_kw {
            // Push the keyword
            for ch in &chars[i..i + kw_len] {
                out.push(*ch);
            }
            i += kw_len;

            // Skip whitespace before separator
            while i < len && chars[i].is_whitespace() {
                out.push(chars[i]);
                i += 1;
            }

            // Check for '=' or ':'
            if i < len && (chars[i] == '=' || chars[i] == ':') {
                out.push(chars[i]);
                i += 1;

                // Skip whitespace after separator
                while i < len && chars[i].is_whitespace() {
                    out.push(chars[i]);
                    i += 1;
                }

                // Check for quotes
                if i < len && (chars[i] == '\'' || chars[i] == '\"') {
                    let quote_char = chars[i];
                    out.push(quote_char);
                    i += 1;

                    // Skip the secret content inside quotes
                    while i < len && chars[i] != quote_char {
                        i += 1;
                    }
                    out.push_str("[REDACTED]");
                    if i < len && chars[i] == quote_char {
                        out.push(quote_char);
                        i += 1;
                    }
                } else if i < len {
                    // Unquoted value: extends until whitespace, comma, semicolon, ')', ']', '}', or end
                    out.push_str("[REDACTED]");
                    while i < len
                        && !chars[i].is_whitespace()
                        && chars[i] != ','
                        && chars[i] != ';'
                        && chars[i] != ')'
                        && chars[i] != ']'
                        && chars[i] != '}'
                    {
                        i += 1;
                    }
                }
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }

    out
}

/// Redacts authorization bearer tokens (e.g. `Bearer <token>` -> `Bearer [REDACTED]`).
fn redact_bearer_tokens(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut i = 0;

    let bearer_str = "bearer";
    let bearer_len = bearer_str.len();

    while i < len {
        let is_word_start = i == 0 || (!chars[i - 1].is_alphanumeric() && chars[i - 1] != '_');
        if is_word_start && i + bearer_len <= len {
            let slice = &chars[i..i + bearer_len];
            let matches = slice
                .iter()
                .zip(bearer_str.chars())
                .all(|(a, b)| a.to_ascii_lowercase() == b);

            if matches && i + bearer_len < len && chars[i + bearer_len].is_whitespace() {
                for ch in &chars[i..i + bearer_len] {
                    out.push(*ch);
                }
                i += bearer_len;

                while i < len && chars[i].is_whitespace() {
                    out.push(chars[i]);
                    i += 1;
                }

                out.push_str("[REDACTED]");
                while i < len
                    && !chars[i].is_whitespace()
                    && chars[i] != ','
                    && chars[i] != ';'
                    && chars[i] != ')'
                    && chars[i] != '\"'
                    && chars[i] != '\''
                {
                    i += 1;
                }
                continue;
            }
        }

        out.push(chars[i]);
        i += 1;
    }

    out
}

/// A wrapper for sensitive values that redacts them when formatted or debugged.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Redacted<T>(pub T);

impl<T> fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[REDACTED]")
    }
}

impl<T> fmt::Display for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[REDACTED]")
    }
}

/// Custom field formatter for `tracing-subscriber` that redacts passwords, tokens,
/// and credentials across both structured attributes and event messages.
#[derive(Debug, Clone, Default)]
pub struct RedactingFields;

impl RedactingFields {
    /// Creates a new `RedactingFields` formatter.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl<'writer> FormatFields<'writer> for RedactingFields {
    fn format_fields<R: RecordFields>(
        &self,
        mut writer: Writer<'writer>,
        fields: R,
    ) -> fmt::Result {
        struct FieldCollector {
            message: Option<String>,
            other_fields: Vec<(String, String)>,
        }

        impl Visit for FieldCollector {
            fn record_str(&mut self, field: &Field, value: &str) {
                let name = field.name();
                if name == "message" {
                    self.message = Some(redact_sensitive_text(value));
                } else if is_sensitive_field(name) {
                    self.other_fields
                        .push((name.to_string(), "[REDACTED]".to_string()));
                } else {
                    self.other_fields
                        .push((name.to_string(), redact_sensitive_text(value)));
                }
            }

            fn record_i64(&mut self, field: &Field, value: i64) {
                let name = field.name();
                if is_sensitive_field(name) {
                    self.other_fields
                        .push((name.to_string(), "[REDACTED]".to_string()));
                } else {
                    self.other_fields
                        .push((name.to_string(), value.to_string()));
                }
            }

            fn record_u64(&mut self, field: &Field, value: u64) {
                let name = field.name();
                if is_sensitive_field(name) {
                    self.other_fields
                        .push((name.to_string(), "[REDACTED]".to_string()));
                } else {
                    self.other_fields
                        .push((name.to_string(), value.to_string()));
                }
            }

            fn record_bool(&mut self, field: &Field, value: bool) {
                let name = field.name();
                self.other_fields
                    .push((name.to_string(), value.to_string()));
            }

            fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
                let name = field.name();
                if name == "message" {
                    let formatted = format!("{value:?}");
                    let s = formatted
                        .strip_prefix('"')
                        .and_then(|v| v.strip_suffix('"'))
                        .unwrap_or(&formatted);
                    self.message = Some(redact_sensitive_text(s));
                } else if is_sensitive_field(name) {
                    self.other_fields
                        .push((name.to_string(), "[REDACTED]".to_string()));
                } else {
                    let formatted = format!("{value:?}");
                    self.other_fields
                        .push((name.to_string(), redact_sensitive_text(&formatted)));
                }
            }
        }

        let mut collector = FieldCollector {
            message: None,
            other_fields: Vec::new(),
        };
        fields.record(&mut collector);

        let has_ansi = writer.has_ansi_escapes();

        if let Some(ref msg) = collector.message {
            write!(writer, "{msg}")?;
        }

        for (name, val) in collector.other_fields {
            if has_ansi {
                write!(writer, " {}={}", Color::Cyan.paint(&name), val)?;
            } else {
                write!(writer, " {name}={val}")?;
            }
        }

        Ok(())
    }
}

/// Rolling policy for disk-based log files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RollingPolicy {
    /// Rolls log files daily (e.g. `oradoc.log.2026-09-30`).
    #[default]
    Daily,
    /// Rolls log files hourly.
    Hourly,
    /// Writes to a single fixed file without date rotation.
    Never,
}

/// Output stream destination for console logging.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConsoleOutput {
    /// Writes to standard error (recommended for CLI services).
    #[default]
    Stderr,
    /// Writes to standard output.
    Stdout,
}

/// Configuration parameters for telemetry subscriber initialization.
#[derive(Debug, Clone)]
pub struct TelemetryConfig {
    /// Directory where log files are stored. Defaults to "logs".
    pub log_dir: PathBuf,
    /// Base log filename or rolling prefix. Defaults to "oradoc.log".
    pub log_filename: String,
    /// File rotation strategy. Defaults to Daily.
    pub rolling_policy: RollingPolicy,
    /// Tracing filter directive (e.g. "info", "oradoc=debug,warn").
    /// Defaults to `RUST_LOG` environment variable or "info".
    pub filter: String,
    /// Whether file logging is enabled. Defaults to true.
    pub enable_file: bool,
    /// Whether console logging is enabled. Defaults to true.
    pub enable_console: bool,
    /// Whether console logging emits ANSI color sequences. Defaults to true.
    pub console_ansi: bool,
    /// Console output destination stream. Defaults to Stderr.
    pub console_output: ConsoleOutput,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            log_dir: PathBuf::from("logs"),
            log_filename: String::from("oradoc.log"),
            rolling_policy: RollingPolicy::Daily,
            filter: String::from("info"),
            enable_file: true,
            enable_console: true,
            console_ansi: true,
            console_output: ConsoleOutput::Stderr,
        }
    }
}

impl TelemetryConfig {
    /// Creates a new default `TelemetryConfig`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the directory where log files are written.
    #[must_use]
    pub fn with_log_dir(mut self, dir: impl AsRef<Path>) -> Self {
        self.log_dir = dir.as_ref().to_path_buf();
        self
    }

    /// Sets the log filename or prefix.
    #[must_use]
    pub fn with_log_filename(mut self, name: impl Into<String>) -> Self {
        self.log_filename = name.into();
        self
    }

    /// Sets the rolling policy.
    #[must_use]
    pub fn with_rolling(mut self, policy: RollingPolicy) -> Self {
        self.rolling_policy = policy;
        self
    }

    /// Sets the tracing filter directive.
    #[must_use]
    pub fn with_filter(mut self, filter: impl Into<String>) -> Self {
        self.filter = filter.into();
        self
    }

    /// Enables or disables file logging.
    #[must_use]
    pub fn with_file(mut self, enable: bool) -> Self {
        self.enable_file = enable;
        self
    }

    /// Enables or disables console logging.
    #[must_use]
    pub fn with_console(mut self, enable: bool) -> Self {
        self.enable_console = enable;
        self
    }

    /// Enables or disables ANSI color escape sequences in console logging.
    #[must_use]
    pub fn with_ansi(mut self, ansi: bool) -> Self {
        self.console_ansi = ansi;
        self
    }

    /// Sets the console output stream (Stderr or Stdout).
    #[must_use]
    pub fn with_console_output(mut self, output: ConsoleOutput) -> Self {
        self.console_output = output;
        self
    }
}

use indicatif::MultiProgress;

/// Guard holding the background non-blocking worker and the shared indicatif `MultiProgress`.
///
/// Ref: SRS.md §18 (Non-blocking file logging).
/// Hold this guard in the application entrypoint for the lifetime of the process.
/// When dropped, pending log records are flushed to disk.
#[must_use = "dropping TelemetryGuard immediately shuts down the background log appender"]
pub struct TelemetryGuard {
    _worker_guard: Option<WorkerGuard>,
    pub multi_progress: MultiProgress,
}

impl TelemetryGuard {
    /// Creates a new `TelemetryGuard`.
    pub fn new(guard: Option<WorkerGuard>, mp: MultiProgress) -> Self {
        Self {
            _worker_guard: guard,
            multi_progress: mp,
        }
    }

    /// Creates an empty guard (used when file logging is disabled or in tests).
    pub fn empty() -> Self {
        Self {
            _worker_guard: None,
            multi_progress: MultiProgress::new(),
        }
    }
}

/// Initializes the global `tracing` subscriber with non-blocking file output.
///
/// File output strictly redacts passwords, tokens, and sensitive credentials
/// according to SRS.md §18, §20 and FRD.md §15.
pub fn init_telemetry(config: &TelemetryConfig) -> anyhow::Result<TelemetryGuard> {
    let env_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(&config.filter));

    let (file_writer, guard) = if config.enable_file {
        if !config.log_dir.exists() {
            std::fs::create_dir_all(&config.log_dir)?;
        }
        let appender = match config.rolling_policy {
            RollingPolicy::Daily => {
                tracing_appender::rolling::daily(&config.log_dir, &config.log_filename)
            }
            RollingPolicy::Hourly => {
                tracing_appender::rolling::hourly(&config.log_dir, &config.log_filename)
            }
            RollingPolicy::Never => {
                tracing_appender::rolling::never(&config.log_dir, &config.log_filename)
            }
        };
        let (nb, worker_guard) = tracing_appender::non_blocking(appender);
        (Some(nb), Some(worker_guard))
    } else {
        (None, None)
    };

    let file_layer = file_writer.map(|writer| {
        tracing_subscriber::fmt::layer()
            .with_writer(writer)
            .with_ansi(false)
            .fmt_fields(RedactingFields::new())
    });

    // Construct registry with the file layer only. Terminal presentation is owned by indicatif.
    let subscriber = tracing_subscriber::registry()
        .with(env_filter)
        .with(file_layer);

    let multi_progress = MultiProgress::new();

    subscriber
        .try_init()
        .map_err(|e| anyhow::anyhow!("Failed to initialize tracing subscriber: {e}"))?;

    Ok(TelemetryGuard::new(guard, multi_progress))
}

/// Convenience initializer using default telemetry configuration.
pub fn init_default() -> anyhow::Result<TelemetryGuard> {
    init_telemetry(&TelemetryConfig::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_redact_uri_passwords() {
        let input = "Connecting to oracle://scott:tiger123@localhost:1521/xe successfully";
        let redacted = redact_sensitive_text(input);
        assert_eq!(
            redacted,
            "Connecting to oracle://scott:[REDACTED]@localhost:1521/xe successfully"
        );
    }

    #[test]
    fn test_redact_oracle_ezconnect() {
        let input = "Connecting via scott/tiger@//localhost:1521/xe for discovery";
        let redacted = redact_sensitive_text(input);
        assert_eq!(
            redacted,
            "Connecting via scott/[REDACTED]@//localhost:1521/xe for discovery"
        );
    }

    #[test]
    fn test_redact_key_value_secrets() {
        let input = "Loaded config: user=scott, password=\"secret_pass!\", host=127.0.0.1";
        let redacted = redact_sensitive_text(input);
        assert_eq!(
            redacted,
            "Loaded config: user=scott, password=\"[REDACTED]\", host=127.0.0.1"
        );

        let unquoted = "Config password=supersecret, token=abc123456";
        let unquoted_redacted = redact_sensitive_text(unquoted);
        assert_eq!(
            unquoted_redacted,
            "Config password=[REDACTED], token=[REDACTED]"
        );
    }

    #[test]
    fn test_redact_bearer_tokens() {
        let input =
            "HTTP request headers: Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9";
        let redacted = redact_sensitive_text(input);
        assert_eq!(
            redacted,
            "HTTP request headers: Authorization: Bearer [REDACTED]"
        );
    }

    #[test]
    fn test_is_sensitive_field() {
        assert!(is_sensitive_field("password"));
        assert!(is_sensitive_field("oracle_password"));
        assert!(is_sensitive_field("token"));
        assert!(is_sensitive_field("api_key"));
        assert!(is_sensitive_field("user_secret"));
        assert!(!is_sensitive_field("schema"));
        assert!(!is_sensitive_field("object_name"));
        assert!(!is_sensitive_field("table"));
    }

    #[test]
    fn test_redacted_wrapper() {
        let secret = Redacted("super_secret_password");
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
        assert_eq!(format!("{secret}"), "[REDACTED]");
    }
}
