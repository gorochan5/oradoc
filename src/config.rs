//! Configuration module for `oradoc`.
//!
//! Provides TOML deserialization, validation, secret masking, and
//! process-wide singleton management according to:
//! - SRS.md §5 (Configuration shape & semantics)
//! - SRS.md §6.1 (Global State & OnceLock singleton)
//! - SRS.md §7 (Oracle Connection Requirements & pool bounds)
//! - SRS.md §20.1 (Security Requirements & secret masking)
//! - FRD.md §16 (Configuration Tests & validation rules)

#![forbid(unsafe_code)]

use std::path::Path;
use std::sync::OnceLock;
use serde::{Deserialize, Serialize};

/// Global process-wide configuration singleton.
pub static CONFIG: OnceLock<Config> = OnceLock::new();

/// Default minimum number of sessions in the Oracle session pool (SRS.md §7).
pub const DEFAULT_POOL_MIN: u32 = 1;

/// Default maximum number of sessions in the Oracle session pool (SRS.md §7).
pub const DEFAULT_POOL_MAX: u32 = 5;

/// Default Oracle listener TCP port.
pub const DEFAULT_ORACLE_PORT: u16 = 1521;

const fn default_pool_min() -> u32 {
    DEFAULT_POOL_MIN
}

const fn default_pool_max() -> u32 {
    DEFAULT_POOL_MAX
}

const fn default_true() -> bool {
    true
}

/// Errors occurring during configuration loading, parsing, validation, or lifecycle management.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// Filesystem or I/O error when reading the configuration file.
    Io(String),
    /// TOML parsing or deserialization syntax/type error.
    Parse(String),
    /// A mandatory configuration field is empty or contains only whitespace.
    EmptyField(&'static str),
    /// Port is outside the valid TCP port range (1..=65535).
    InvalidPort(u16),
    /// Pool constraints violated (`pool_max == 0` or `pool_min > pool_max`).
    InvalidPoolBounds { min: u32, max: u32 },
    /// General configuration validation error.
    Validation(String),
    /// Repeated initialization of the global configuration singleton.
    AlreadyInitialized,
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "configuration I/O error: {msg}"),
            Self::Parse(msg) => write!(f, "configuration parse error: {msg}"),
            Self::EmptyField(field) => {
                write!(f, "configuration validation error: field '{field}' cannot be empty")
            }
            Self::InvalidPort(port) => {
                write!(
                    f,
                    "configuration validation error: port must be in range 1..=65535, got {port}"
                )
            }
            Self::InvalidPoolBounds { min, max } => {
                if *max == 0 {
                    write!(
                        f,
                        "configuration validation error: pool_max must be greater than 0, got 0"
                    )
                } else {
                    write!(
                        f,
                        "configuration validation error: pool_min ({min}) cannot be greater than pool_max ({max})"
                    )
                }
            }
            Self::Validation(msg) => write!(f, "configuration validation error: {msg}"),
            Self::AlreadyInitialized => {
                write!(f, "configuration has already been initialized")
            }
        }
    }
}

impl std::error::Error for ConfigError {}

impl From<std::io::Error> for ConfigError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

impl From<toml::de::Error> for ConfigError {
    fn from(err: toml::de::Error) -> Self {
        Self::Parse(err.to_string())
    }
}

/// Oracle connection credentials and session pool configuration.
///
/// Implements custom [`std::fmt::Debug`] to mask the password as `[REDACTED]`
/// in all logs and formatted output (SRS.md §20.1, FRD.md §15/§16).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialsConfig {
    /// Oracle database username/schema owner.
    pub user: String,
    /// Oracle user password (strictly redacted during `Debug`).
    pub password: String,
    /// Database host address or IP.
    pub host: String,
    /// Database listener TCP port (must be in `1..=65535`).
    pub port: u16,
    /// Oracle System Identifier (SID) or database service name.
    pub sid: String,
    /// Minimum pooled connections. Defaults to 1 (SRS.md §7).
    #[serde(default = "default_pool_min")]
    pub pool_min: u32,
    /// Maximum pooled connections. Defaults to 5 (SRS.md §7).
    #[serde(default = "default_pool_max")]
    pub pool_max: u32,
}

impl std::fmt::Debug for CredentialsConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CredentialsConfig")
            .field("user", &self.user)
            .field("password", &"[REDACTED]")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("sid", &self.sid)
            .field("pool_min", &self.pool_min)
            .field("pool_max", &self.pool_max)
            .finish()
    }
}

impl Default for CredentialsConfig {
    fn default() -> Self {
        Self {
            user: String::new(),
            password: String::new(),
            host: String::new(),
            port: DEFAULT_ORACLE_PORT,
            sid: String::new(),
            pool_min: DEFAULT_POOL_MIN,
            pool_max: DEFAULT_POOL_MAX,
        }
    }
}

impl CredentialsConfig {
    /// Validates Oracle credentials and pool boundary constraints.
    ///
    /// Rules enforced:
    /// - `user` non-empty (ignoring surrounding whitespace)
    /// - `password` non-empty
    /// - `host` non-empty (ignoring surrounding whitespace)
    /// - `sid` non-empty (ignoring surrounding whitespace)
    /// - `port` in `1..=65535` (`port != 0`)
    /// - `pool_max > 0`
    /// - `pool_min <= pool_max`
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.user.trim().is_empty() {
            return Err(ConfigError::EmptyField("credentials.user"));
        }
        if self.password.is_empty() || self.password.trim().is_empty() {
            return Err(ConfigError::EmptyField("credentials.password"));
        }
        if self.host.trim().is_empty() {
            return Err(ConfigError::EmptyField("credentials.host"));
        }
        if self.sid.trim().is_empty() {
            return Err(ConfigError::EmptyField("credentials.sid"));
        }
        if self.port == 0 {
            return Err(ConfigError::InvalidPort(0));
        }
        if self.pool_max == 0 {
            return Err(ConfigError::InvalidPoolBounds {
                min: self.pool_min,
                max: 0,
            });
        }
        if self.pool_min > self.pool_max {
            return Err(ConfigError::InvalidPoolBounds {
                min: self.pool_min,
                max: self.pool_max,
            });
        }
        Ok(())
    }

    /// Constructs an Oracle Easy Connect connection string (e.g. `//0.0.0.0:1521/xe`).
    #[must_use]
    pub fn easy_connect_string(&self) -> String {
        format!("//{}:{}/{}", self.host, self.port, self.sid)
    }

    /// Constructs a full Oracle TNS connection descriptor.
    #[must_use]
    pub fn connection_descriptor(&self) -> String {
        format!(
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST={})(PORT={}))(CONNECT_DATA=(SID={})))",
            self.host, self.port, self.sid
        )
    }
}

/// Enables or disables extraction by Oracle object family (SRS.md §5, §8).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractionConfig {
    /// Extract Oracle tables (`TABLE`).
    #[serde(default = "default_true")]
    pub get_tables: bool,
    /// Extract Oracle views (`VIEW`).
    #[serde(default = "default_true")]
    pub get_views: bool,
    /// Extract stored functions (`FUNCTION`).
    #[serde(default = "default_true")]
    pub get_functions: bool,
    /// Extract stored procedures (`PROCEDURE`).
    #[serde(default = "default_true")]
    pub get_procedures: bool,
    /// Extract packages (spec & body) (`PACKAGE`).
    #[serde(default = "default_true")]
    pub get_packages: bool,
    /// Extract indexes (`INDEX`).
    #[serde(default = "default_true")]
    pub get_indexes: bool,
    /// Extract triggers (`TRIGGER`).
    #[serde(default = "default_true")]
    pub get_triggers: bool,
    /// Extract synonyms (`SYNONYM`).
    #[serde(default = "default_true")]
    pub get_synonyms: bool,
}

impl Default for ExtractionConfig {
    fn default() -> Self {
        Self {
            get_tables: true,
            get_views: true,
            get_functions: true,
            get_procedures: true,
            get_packages: true,
            get_indexes: true,
            get_triggers: true,
            get_synonyms: true,
        }
    }
}

impl ExtractionConfig {
    /// Returns `true` if at least one object family is enabled for extraction.
    #[must_use]
    pub const fn any_enabled(&self) -> bool {
        self.get_tables
            || self.get_views
            || self.get_functions
            || self.get_procedures
            || self.get_packages
            || self.get_indexes
            || self.get_triggers
            || self.get_synonyms
    }

    /// Checks whether a given object family is enabled for extraction (case-insensitive).
    #[must_use]
    pub fn is_family_enabled(&self, family: &str) -> bool {
        match family.to_ascii_uppercase().as_str() {
            "TABLE" | "TABLES" => self.get_tables,
            "VIEW" | "VIEWS" => self.get_views,
            "FUNCTION" | "FUNCTIONS" => self.get_functions,
            "PROCEDURE" | "PROCEDURES" => self.get_procedures,
            "PACKAGE" | "PACKAGES" => self.get_packages,
            "INDEX" | "INDEXES" => self.get_indexes,
            "TRIGGER" | "TRIGGERS" => self.get_triggers,
            "SYNONYM" | "SYNONYMS" => self.get_synonyms,
            _ => false,
        }
    }
}

/// Generic include/exclude filtering rules applied to object identifiers (SRS.md §5.1, FRD.md §6).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterConfig {
    /// Patterns permitted for extraction. Empty means all non-excluded items are allowed.
    #[serde(default)]
    pub include: Vec<String>,
    /// Patterns explicitly rejected. Exclusions take precedence over inclusions.
    #[serde(default)]
    pub exclude: Vec<String>,
}

impl FilterConfig {
    /// Returns `true` if no effective filter rules are defined.
    ///
    /// A list consisting entirely of blank strings is treated as empty —
    /// this prevents `include = ["", ""]` from silently skipping every object.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.effective_include().is_empty() && self.effective_exclude().is_empty()
    }

    /// Returns only the non-blank include patterns.
    fn effective_include(&self) -> Vec<&str> {
        self.include.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect()
    }

    /// Returns only the non-blank exclude patterns.
    fn effective_exclude(&self) -> Vec<&str> {
        self.exclude.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect()
    }

    /// Evaluates whether an object identifier is allowed by the filter rules.
    ///
    /// Semantics per FRD.md §6:
    /// 1. Exclusions take precedence over inclusions.
    /// 2. If any pattern in `exclude` matches, object is rejected (`false`).
    /// 3. If `include` is empty (or contains only blank strings), object is accepted (`true`).
    /// 4. Otherwise, object is accepted only if at least one pattern in `include` matches.
    #[must_use]
    pub fn is_included(&self, identifier: &str) -> bool {
        let eff_exclude = self.effective_exclude();
        let eff_include = self.effective_include();

        if self.matches_any_strs(&eff_exclude, identifier) {
            return false;
        }
        if eff_include.is_empty() {
            return true;
        }
        self.matches_any_strs(&eff_include, identifier)
    }


    fn matches_any_strs(&self, patterns: &[&str], identifier: &str) -> bool {
        patterns.iter().any(|pattern| {
            let pat = pattern.trim();
            if pat.is_empty() {
                return false;
            }
            if pat == "*" || pat.eq_ignore_ascii_case(identifier) {
                return true;
            }
            // Prefix wildcard matching (e.g. "HR.*" matches "HR.EMPLOYEES")
            if let Some(prefix) = pat.strip_suffix('*') {
                return identifier
                    .to_ascii_uppercase()
                    .starts_with(&prefix.to_ascii_uppercase());
            }
            // Suffix wildcard matching (e.g. "*_LOG" matches "ERROR_LOG")
            if let Some(suffix) = pat.strip_prefix('*') {
                return identifier
                    .to_ascii_uppercase()
                    .ends_with(&suffix.to_ascii_uppercase());
            }
            false
        })
    }
}

/// Root configuration structure corresponding to `oradoc.toml` (SRS.md §5).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// Database credentials and pool configuration (`[credentials]`).
    pub credentials: CredentialsConfig,
    /// Object family extraction toggles (`[configuration]` or `[extraction]`).
    #[serde(rename = "configuration", alias = "extraction", default)]
    pub extraction: ExtractionConfig,
    /// Generic include/exclude filtering rules (`[filter]`).
    #[serde(default)]
    pub filter: FilterConfig,
}

impl Config {
    /// Deserializes and validates configuration from a TOML string.
    pub fn from_toml(content: &str) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(content)?;
        config.validate()?;
        Ok(config)
    }

    /// Reads, deserializes, and validates configuration from a TOML file path.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path_ref = path.as_ref();
        let content = std::fs::read_to_string(path_ref).map_err(|err| {
            ConfigError::Io(format!(
                "failed to read configuration file '{}': {err}",
                path_ref.display()
            ))
        })?;
        Self::from_toml(&content)
    }

    /// Validates all configuration sections according to business rules.
    pub fn validate(&self) -> Result<(), ConfigError> {
        self.credentials.validate()?;
        Ok(())
    }

    /// Serializes the configuration to a formatted TOML string.
    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }

    /// Accessor for extraction configuration.
    #[must_use]
    pub const fn extraction(&self) -> &ExtractionConfig {
        &self.extraction
    }

    /// Accessor for extraction configuration, named after the `[configuration]` TOML table.
    #[must_use]
    pub const fn configuration(&self) -> &ExtractionConfig {
        &self.extraction
    }

    /// Accessor for filter configuration.
    #[must_use]
    pub const fn filter(&self) -> &FilterConfig {
        &self.filter
    }

    /// Accessor for credentials configuration.
    #[must_use]
    pub const fn credentials(&self) -> &CredentialsConfig {
        &self.credentials
    }
}

/// Initializes the global immutable configuration singleton (SRS.md §6.1).
///
/// Validates the configuration before storing. Repeated calls fail with
/// [`ConfigError::AlreadyInitialized`] rather than overwriting.
pub fn init(config: Config) -> Result<(), ConfigError> {
    config.validate()?;
    CONFIG
        .set(config)
        .map_err(|_| ConfigError::AlreadyInitialized)
}

/// Initializes the global configuration singleton and returns a static reference.
pub fn init_and_get(config: Config) -> Result<&'static Config, ConfigError> {
    init(config)?;
    Ok(get())
}

/// Reads a configuration file, validates it, and initializes the global singleton.
pub fn init_from_file(path: impl AsRef<Path>) -> Result<&'static Config, ConfigError> {
    let config = Config::from_file(path)?;
    init_and_get(config)
}

/// Returns a reference to the process-wide immutable configuration (SRS.md §6.1).
///
/// # Panics
/// Calling `get()` before initialization is a programming error and will panic.
#[must_use]
pub fn get() -> &'static Config {
    CONFIG
        .get()
        .expect("CONFIG has not been initialized. Call config::init() before calling config::get().")
}

/// Returns an `Option` referencing the global configuration if initialized.
#[must_use]
pub fn try_get() -> Option<&'static Config> {
    CONFIG.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_TOML: &str = r#"
[credentials]
user = "scott"
password = "tiger_secret_password"
host = "127.0.0.1"
port = 1521
sid = "xe"
pool_min = 2
pool_max = 8

[configuration]
get_tables = true
get_views = true
get_functions = false
get_procedures = true
get_packages = false
get_indexes = true
get_triggers = true
get_synonyms = false

[filter]
include = ["HR.*", "SCOTT.EMP"]
exclude = ["SYS.*", "*_TEMP"]
"#;

    #[test]
    fn test_valid_configuration() {
        let config = Config::from_toml(VALID_TOML).expect("valid TOML should parse and validate");
        assert_eq!(config.credentials.user, "scott");
        assert_eq!(config.credentials.password, "tiger_secret_password");
        assert_eq!(config.credentials.host, "127.0.0.1");
        assert_eq!(config.credentials.port, 1521);
        assert_eq!(config.credentials.sid, "xe");
        assert_eq!(config.credentials.pool_min, 2);
        assert_eq!(config.credentials.pool_max, 8);

        assert!(config.extraction.get_tables);
        assert!(config.extraction.get_views);
        assert!(!config.extraction.get_functions);
        assert!(config.extraction.get_procedures);
        assert!(!config.extraction.get_packages);
        assert!(config.extraction.get_indexes);
        assert!(config.extraction.get_triggers);
        assert!(!config.extraction.get_synonyms);

        assert_eq!(config.filter.include, vec!["HR.*", "SCOTT.EMP"]);
        assert_eq!(config.filter.exclude, vec!["SYS.*", "*_TEMP"]);
    }

    #[test]
    fn test_missing_required_fields() {
        // Missing user
        let toml = r#"
[credentials]
password = "secret"
host = "127.0.0.1"
port = 1521
sid = "xe"
"#;
        assert!(matches!(Config::from_toml(toml), Err(ConfigError::Parse(_))));

        // Missing password
        let toml = r#"
[credentials]
user = "scott"
host = "127.0.0.1"
port = 1521
sid = "xe"
"#;
        assert!(matches!(Config::from_toml(toml), Err(ConfigError::Parse(_))));

        // Missing host
        let toml = r#"
[credentials]
user = "scott"
password = "secret"
port = 1521
sid = "xe"
"#;
        assert!(matches!(Config::from_toml(toml), Err(ConfigError::Parse(_))));

        // Missing port
        let toml = r#"
[credentials]
user = "scott"
password = "secret"
host = "127.0.0.1"
sid = "xe"
"#;
        assert!(matches!(Config::from_toml(toml), Err(ConfigError::Parse(_))));

        // Missing sid
        let toml = r#"
[credentials]
user = "scott"
password = "secret"
host = "127.0.0.1"
port = 1521
"#;
        assert!(matches!(Config::from_toml(toml), Err(ConfigError::Parse(_))));

        // Missing [credentials] table completely
        let toml = r#"
[configuration]
get_tables = true
"#;
        assert!(matches!(Config::from_toml(toml), Err(ConfigError::Parse(_))));
    }

    #[test]
    fn test_empty_user() {
        let toml = r#"
[credentials]
user = ""
password = "secret"
host = "127.0.0.1"
port = 1521
sid = "xe"
"#;
        assert_eq!(
            Config::from_toml(toml),
            Err(ConfigError::EmptyField("credentials.user"))
        );

        let toml_whitespace = r#"
[credentials]
user = "   "
password = "secret"
host = "127.0.0.1"
port = 1521
sid = "xe"
"#;
        assert_eq!(
            Config::from_toml(toml_whitespace),
            Err(ConfigError::EmptyField("credentials.user"))
        );
    }

    #[test]
    fn test_empty_password() {
        let toml = r#"
[credentials]
user = "scott"
password = ""
host = "127.0.0.1"
port = 1521
sid = "xe"
"#;
        assert_eq!(
            Config::from_toml(toml),
            Err(ConfigError::EmptyField("credentials.password"))
        );

        let toml_whitespace = r#"
[credentials]
user = "scott"
password = "   "
host = "127.0.0.1"
port = 1521
sid = "xe"
"#;
        assert_eq!(
            Config::from_toml(toml_whitespace),
            Err(ConfigError::EmptyField("credentials.password"))
        );
    }

    #[test]
    fn test_empty_host() {
        let toml = r#"
[credentials]
user = "scott"
password = "secret"
host = ""
port = 1521
sid = "xe"
"#;
        assert_eq!(
            Config::from_toml(toml),
            Err(ConfigError::EmptyField("credentials.host"))
        );
    }

    #[test]
    fn test_invalid_sid() {
        let toml = r#"
[credentials]
user = "scott"
password = "secret"
host = "127.0.0.1"
port = 1521
sid = ""
"#;
        assert_eq!(
            Config::from_toml(toml),
            Err(ConfigError::EmptyField("credentials.sid"))
        );
    }

    #[test]
    fn test_invalid_port() {
        // Port 0 is rejected by validation
        let toml = r#"
[credentials]
user = "scott"
password = "secret"
host = "127.0.0.1"
port = 0
sid = "xe"
"#;
        assert_eq!(Config::from_toml(toml), Err(ConfigError::InvalidPort(0)));

        // Out-of-range port (> 65535) rejected during TOML integer parsing
        let toml_overflow = r#"
[credentials]
user = "scott"
password = "secret"
host = "127.0.0.1"
port = 70000
sid = "xe"
"#;
        assert!(matches!(
            Config::from_toml(toml_overflow),
            Err(ConfigError::Parse(_))
        ));
    }

    #[test]
    fn test_invalid_pool_bounds() {
        // pool_max == 0
        let toml = r#"
[credentials]
user = "scott"
password = "secret"
host = "127.0.0.1"
port = 1521
sid = "xe"
pool_min = 0
pool_max = 0
"#;
        assert_eq!(
            Config::from_toml(toml),
            Err(ConfigError::InvalidPoolBounds { min: 0, max: 0 })
        );

        // pool_min > pool_max
        let toml_inverted = r#"
[credentials]
user = "scott"
password = "secret"
host = "127.0.0.1"
port = 1521
sid = "xe"
pool_min = 10
pool_max = 5
"#;
        assert_eq!(
            Config::from_toml(toml_inverted),
            Err(ConfigError::InvalidPoolBounds { min: 10, max: 5 })
        );

        // pool_min == pool_max is valid
        let toml_equal = r#"
[credentials]
user = "scott"
password = "secret"
host = "127.0.0.1"
port = 1521
sid = "xe"
pool_min = 5
pool_max = 5
"#;
        assert!(Config::from_toml(toml_equal).is_ok());
    }

    #[test]
    fn test_default_values() {
        // Omits pool_min and pool_max, omits [configuration], omits [filter]
        let toml = r#"
[credentials]
user = "scott"
password = "secret"
host = "127.0.0.1"
port = 1521
sid = "xe"
"#;
        let config = Config::from_toml(toml).expect("defaults should apply cleanly");
        assert_eq!(config.credentials.pool_min, 1);
        assert_eq!(config.credentials.pool_max, 5);

        // All extraction flags default to true
        assert!(config.extraction.get_tables);
        assert!(config.extraction.get_views);
        assert!(config.extraction.get_functions);
        assert!(config.extraction.get_procedures);
        assert!(config.extraction.get_packages);
        assert!(config.extraction.get_indexes);
        assert!(config.extraction.get_triggers);
        assert!(config.extraction.get_synonyms);

        // Filter lists default to empty
        assert!(config.filter.include.is_empty());
        assert!(config.filter.exclude.is_empty());
        assert!(config.filter.is_empty());
    }

    #[test]
    fn test_filter_deserialization_and_evaluation() {
        let toml = r#"
[credentials]
user = "scott"
password = "secret"
host = "127.0.0.1"
port = 1521
sid = "xe"

[filter]
include = ["HR.*", "SCOTT.EMP", "*_REPORT"]
exclude = ["SYS.*", "HR.SALARIES", "*_TEMP"]
"#;
        let config = Config::from_toml(toml).expect("filter TOML should parse");
        let filter = &config.filter;

        // Exclusion precedence over inclusion
        assert!(!filter.is_included("HR.SALARIES"));
        assert!(!filter.is_included("SYS.DUAL"));
        assert!(!filter.is_included("HR.TEST_TEMP"));

        // Inclusions matching
        assert!(filter.is_included("HR.EMPLOYEES"));
        assert!(filter.is_included("SCOTT.EMP"));
        assert!(filter.is_included("FINANCE.MONTHLY_REPORT"));

        // Not in include list when include is non-empty
        assert!(!filter.is_included("SALES.ORDERS"));

        // Empty filter allows everything
        let empty_filter = FilterConfig::default();
        assert!(empty_filter.is_included("ANY_SCHEMA.ANY_OBJECT"));
    }

    #[test]
    fn test_object_configuration_flags() {
        let toml = r#"
[credentials]
user = "scott"
password = "secret"
host = "127.0.0.1"
port = 1521
sid = "xe"

[configuration]
get_tables = false
get_views = true
get_functions = false
get_procedures = true
get_packages = false
get_indexes = true
get_triggers = false
get_synonyms = true
"#;
        let config = Config::from_toml(toml).expect("configuration flags should parse");
        assert!(!config.extraction.get_tables);
        assert!(config.extraction.get_views);
        assert!(!config.extraction.get_functions);
        assert!(config.extraction.get_procedures);
        assert!(!config.extraction.get_packages);
        assert!(config.extraction.get_indexes);
        assert!(!config.extraction.get_triggers);
        assert!(config.extraction.get_synonyms);

        assert!(config.extraction.is_family_enabled("VIEW"));
        assert!(config.extraction.is_family_enabled("views"));
        assert!(!config.extraction.is_family_enabled("TABLE"));
        assert!(!config.extraction.is_family_enabled("tables"));
        assert!(config.extraction.any_enabled());
    }

    #[test]
    fn test_credentials_debug_masking() {
        let creds = CredentialsConfig {
            user: "scott".to_string(),
            password: "TopSecretPassword999!".to_string(),
            host: "db.internal.lan".to_string(),
            port: 1521,
            sid: "orcl".to_string(),
            pool_min: 2,
            pool_max: 10,
        };

        let debug_output = format!("{creds:?}");
        let pretty_debug_output = format!("{creds:#?}");

        // The actual secret MUST NOT appear in debug representation
        assert!(!debug_output.contains("TopSecretPassword999!"));
        assert!(!pretty_debug_output.contains("TopSecretPassword999!"));

        // Redacted placeholder MUST appear
        assert!(debug_output.contains("[REDACTED]"));
        assert!(pretty_debug_output.contains("[REDACTED]"));

        // Other operational fields MUST remain visible for diagnostics
        assert!(debug_output.contains("scott"));
        assert!(debug_output.contains("db.internal.lan"));
        assert!(debug_output.contains("1521"));
        assert!(debug_output.contains("orcl"));

        // Full Config debug test
        let config = Config {
            credentials: creds,
            extraction: ExtractionConfig::default(),
            filter: FilterConfig::default(),
        };
        let config_debug = format!("{config:?}");
        assert!(!config_debug.contains("TopSecretPassword999!"));
        assert!(config_debug.contains("[REDACTED]"));
    }

    #[test]
    fn test_oracle_descriptor_helpers() {
        let creds = CredentialsConfig {
            user: "scott".to_string(),
            password: "tiger".to_string(),
            host: "10.0.0.5".to_string(),
            port: 1521,
            sid: "prod_db".to_string(),
            pool_min: 1,
            pool_max: 5,
        };

        assert_eq!(creds.easy_connect_string(), "//10.0.0.5:1521/prod_db");
        assert_eq!(
            creds.connection_descriptor(),
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=10.0.0.5)(PORT=1521))(CONNECT_DATA=(SID=prod_db)))"
        );
    }

    #[test]
    fn test_roundtrip_toml_serialization() {
        let config = Config::from_toml(VALID_TOML).expect("valid TOML");
        let serialized = config.to_toml().expect("serialization should succeed");
        let roundtrip = Config::from_toml(&serialized).expect("roundtrip should parse");
        assert_eq!(config, roundtrip);
    }
}
