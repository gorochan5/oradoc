//! Integration tests for `oradoc::config`.
//!
//! Validates global singleton lifecycle, file-based loading, secret masking,
//! and adherence to SRS.md §5, §6.1, §7, §20.1 and FRD.md §16.

#![forbid(unsafe_code)]

use std::io::Write;
use oradoc::config::{
    self, Config, ConfigError, CredentialsConfig, ExtractionConfig, FilterConfig,
    DEFAULT_ORACLE_PORT, DEFAULT_POOL_MAX, DEFAULT_POOL_MIN,
};
use tempfile::NamedTempFile;

#[test]
fn test_integration_file_loading_and_singleton() {
    let toml_content = r#"
[credentials]
user = "app_user"
password = "super_secure_vault_pw"
host = "oracle-db.corp.net"
port = 1521
sid = "prod_pdb"
pool_min = 3
pool_max = 12

[configuration]
get_tables = true
get_views = true
get_functions = true
get_procedures = false
get_packages = true
get_indexes = false
get_triggers = true
get_synonyms = false

[filter]
include = ["FINANCE.*", "HR.EMPLOYEES"]
exclude = ["*.BACKUP", "FINANCE.LOG_*"]
"#;

    let mut temp_file = NamedTempFile::new().expect("create temp file");
    temp_file
        .write_all(toml_content.as_bytes())
        .expect("write temp file");

    // Load from file
    let loaded_config =
        Config::from_file(temp_file.path()).expect("loading from file should succeed");

    assert_eq!(loaded_config.credentials.user, "app_user");
    assert_eq!(
        loaded_config.credentials.password,
        "super_secure_vault_pw"
    );
    assert_eq!(loaded_config.credentials.host, "oracle-db.corp.net");
    assert_eq!(loaded_config.credentials.port, 1521);
    assert_eq!(loaded_config.credentials.sid, "prod_pdb");
    assert_eq!(loaded_config.credentials.pool_min, 3);
    assert_eq!(loaded_config.credentials.pool_max, 12);

    assert!(loaded_config.extraction.get_tables);
    assert!(loaded_config.extraction.get_views);
    assert!(loaded_config.extraction.get_functions);
    assert!(!loaded_config.extraction.get_procedures);
    assert!(loaded_config.extraction.get_packages);
    assert!(!loaded_config.extraction.get_indexes);
    assert!(loaded_config.extraction.get_triggers);
    assert!(!loaded_config.extraction.get_synonyms);

    assert_eq!(
        loaded_config.filter.include,
        vec!["FINANCE.*", "HR.EMPLOYEES"]
    );
    assert_eq!(
        loaded_config.filter.exclude,
        vec!["*.BACKUP", "FINANCE.LOG_*"]
    );

    // Filter logic checks
    assert!(!loaded_config.filter.is_included("FINANCE.LOG_2026"));
    assert!(!loaded_config.filter.is_included("HR.BACKUP"));
    assert!(loaded_config.filter.is_included("FINANCE.TRANSACTIONS"));
    assert!(loaded_config.filter.is_included("HR.EMPLOYEES"));
    assert!(!loaded_config.filter.is_included("SALES.CUSTOMERS"));

    // Masking check: verify that Debug representation never exposes the password
    let debug_repr = format!("{:?}", loaded_config);
    assert!(!debug_repr.contains("super_secure_vault_pw"));
    assert!(debug_repr.contains("[REDACTED]"));

    // Global singleton initialization check (SRS.md §6.1)
    let init_result = config::init(loaded_config.clone());
    assert!(
        init_result.is_ok(),
        "first initialization of CONFIG singleton should succeed"
    );

    // Global getter (SRS.md §6.1)
    let static_config = config::get();
    assert_eq!(static_config.credentials.user, "app_user");
    assert_eq!(static_config.credentials.host, "oracle-db.corp.net");
    assert_eq!(static_config.credentials.sid, "prod_pdb");

    // Repeated initialization MUST fail rather than overwrite (SRS.md §6.1)
    let second_init = config::init(loaded_config);
    assert_eq!(
        second_init,
        Err(ConfigError::AlreadyInitialized),
        "repeated initialization must fail with AlreadyInitialized"
    );
}

#[test]
fn test_integration_missing_file() {
    let missing_path = std::path::Path::new("non_existent_oradoc_config_file.toml");
    let result = Config::from_file(missing_path);
    assert!(matches!(result, Err(ConfigError::Io(_))));
}

#[test]
fn test_integration_filter_config_standalone() {
    let mut filter = FilterConfig::default();
    assert!(filter.is_empty());
    assert!(filter.is_included("SCHEMA.TABLE"));

    filter.include.push("SCHEMA.*".into());
    assert!(filter.is_included("SCHEMA.TABLE"));
    assert!(!filter.is_included("OTHER.TABLE"));

    filter.exclude.push("SCHEMA.PRIVATE_*".into());
    assert!(!filter.is_included("SCHEMA.PRIVATE_KEY"));
    assert!(filter.is_included("SCHEMA.PUBLIC_DATA"));
}

#[test]
fn test_integration_defaults_and_helpers() {
    let creds = CredentialsConfig::default();
    assert_eq!(creds.port, DEFAULT_ORACLE_PORT);
    assert_eq!(creds.pool_min, DEFAULT_POOL_MIN);
    assert_eq!(creds.pool_max, DEFAULT_POOL_MAX);

    // Default extraction has all object families enabled
    let extraction = ExtractionConfig::default();
    assert!(extraction.any_enabled());
    assert!(extraction.is_family_enabled("table"));
    assert!(extraction.is_family_enabled("VIEW"));
    assert!(extraction.is_family_enabled("FUNCTION"));
    assert!(extraction.is_family_enabled("procedure"));
    assert!(extraction.is_family_enabled("PACKAGE"));
    assert!(extraction.is_family_enabled("index"));
    assert!(extraction.is_family_enabled("TRIGGER"));
    assert!(extraction.is_family_enabled("SYNONYM"));
}
