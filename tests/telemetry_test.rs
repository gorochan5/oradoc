use oradoc::telemetry::{
    is_sensitive_field, redact_sensitive_text, ConsoleOutput, Redacted, RollingPolicy,
    TelemetryConfig,
};

#[test]
fn test_redact_uri_passwords() {
    let raw = "Connecting to oracle://hr_user:SecretPass123!@192.168.1.100:1521/orclpdb";
    let redacted = redact_sensitive_text(raw);
    assert_eq!(
        redacted,
        "Connecting to oracle://hr_user:[REDACTED]@192.168.1.100:1521/orclpdb"
    );
}

#[test]
fn test_redact_ezconnect() {
    let raw = "Connecting via scott/tiger@//localhost:1521/xe";
    let redacted = redact_sensitive_text(raw);
    assert_eq!(
        redacted,
        "Connecting via scott/[REDACTED]@//localhost:1521/xe"
    );
}

#[test]
fn test_redact_key_values() {
    let raw = "config: host=127.0.0.1, password=\"supersecret\", token='abc-123-xyz', user=scott";
    let redacted = redact_sensitive_text(raw);
    assert_eq!(
        redacted,
        "config: host=127.0.0.1, password=\"[REDACTED]\", token='[REDACTED]', user=scott"
    );

    let unquoted = "Config password=plain_secret token=plain_token";
    let redacted_unquoted = redact_sensitive_text(unquoted);
    assert_eq!(
        redacted_unquoted,
        "Config password=[REDACTED] token=[REDACTED]"
    );
}

#[test]
fn test_redact_bearer_auth() {
    let raw = "Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9";
    let redacted = redact_sensitive_text(raw);
    assert_eq!(redacted, "Authorization: Bearer [REDACTED]");
}

#[test]
fn test_sensitive_field_names() {
    assert!(is_sensitive_field("password"));
    assert!(is_sensitive_field("db_password"));
    assert!(is_sensitive_field("token"));
    assert!(is_sensitive_field("access_token"));
    assert!(is_sensitive_field("secret"));
    assert!(is_sensitive_field("api_key"));
    assert!(is_sensitive_field("credential"));
    assert!(!is_sensitive_field("schema"));
    assert!(!is_sensitive_field("object_name"));
    assert!(!is_sensitive_field("owner"));
}

#[test]
fn test_redacted_wrapper() {
    let secret = Redacted("super_secret_db_password");
    assert_eq!(format!("{secret}"), "[REDACTED]");
    assert_eq!(format!("{secret:?}"), "[REDACTED]");
}

#[test]
fn test_telemetry_config_builder() {
    let config = TelemetryConfig::new()
        .with_log_dir("custom_logs")
        .with_log_filename("app.log")
        .with_filter("oradoc=debug")
        .with_rolling(RollingPolicy::Never)
        .with_ansi(false)
        .with_console_output(ConsoleOutput::Stdout);

    assert_eq!(config.log_dir, std::path::PathBuf::from("custom_logs"));
    assert_eq!(config.log_filename, "app.log");
    assert_eq!(config.filter, "oradoc=debug");
    assert_eq!(config.rolling_policy, RollingPolicy::Never);
    assert!(!config.console_ansi);
    assert_eq!(config.console_output, ConsoleOutput::Stdout);
}
