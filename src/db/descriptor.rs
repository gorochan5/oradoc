//! Oracle connection descriptor builder supporting Easy Connect and TNS connect descriptors.
//!
//! Complies with SRS.md §7 item 2:
//! "Construct the Oracle connection descriptor from host, port, and SID."
//!
//! Provides 100% safe Rust implementation for constructing Oracle connect strings.

#![forbid(unsafe_code)]

use std::fmt;

/// Target database identifier: either a System Identifier (SID) or an Oracle Service Name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DatabaseTarget {
    /// Oracle System Identifier (e.g. "xe", "orcl").
    Sid(String),
    /// Oracle Service Name (e.g. "xe", "orclpdb1.localdomain").
    ServiceName(String),
}

impl fmt::Display for DatabaseTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sid(sid) => write!(f, "SID={sid}"),
            Self::ServiceName(sn) => write!(f, "SERVICE_NAME={sn}"),
        }
    }
}

/// Target format for the generated connection descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DescriptorFormat {
    /// Universal TNS connect descriptor: `(DESCRIPTION=(ADDRESS=...)(CONNECT_DATA=...))`
    #[default]
    Tns,
    /// Easy Connect syntax: `//host:port/service_name` or `//host:port/sid`
    EasyConnect,
    /// Easy Connect Plus syntax (Oracle 19c+): `//host:port/?sid=sid` when SID is used
    EasyConnectPlus,
}

/// Errors that can occur when building an Oracle connection descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DescriptorError {
    /// Host name/IP was not provided or is empty.
    EmptyHost,
    /// Port was specified as 0.
    InvalidPort(u16),
    /// Neither SID nor service name was specified.
    MissingTarget,
    /// An identifier contains invalid characters (e.g. parentheses or whitespace) that would corrupt descriptor syntax.
    InvalidIdentifier {
        field: &'static str,
        value: String,
        reason: &'static str,
    },
}

impl fmt::Display for DescriptorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyHost => write!(f, "database host cannot be empty"),
            Self::InvalidPort(p) => write!(f, "database port must be greater than 0, got {p}"),
            Self::MissingTarget => write!(
                f,
                "neither SID nor service name was specified; at least one database target is required"
            ),
            Self::InvalidIdentifier { field, value, reason } => {
                write!(f, "invalid value for {field} ('{value}'): {reason}")
            }
        }
    }
}

impl std::error::Error for DescriptorError {}

/// Builder for constructing Oracle connection descriptors.
///
/// Supports:
/// - Full TNS connect descriptors: `(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=...)(PORT=...))(CONNECT_DATA=(SID=...)))`
/// - Easy Connect strings: `//host:port/service_name` or `//host:port/sid`
/// - Easy Connect Plus strings: `//host:port/?sid=sid`
/// - Configurable protocol (defaults to "TCP"), port (defaults to 1521), SID, service name, server type, and instance name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectDescriptorBuilder {
    host: Option<String>,
    port: u16,
    protocol: String,
    sid: Option<String>,
    service_name: Option<String>,
    server: Option<String>,
    instance_name: Option<String>,
    format: DescriptorFormat,
}

impl Default for ConnectDescriptorBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl ConnectDescriptorBuilder {
    /// Creates a new `ConnectDescriptorBuilder` with default TCP protocol and port 1521.
    pub fn new() -> Self {
        Self {
            host: None,
            port: 1521,
            protocol: "TCP".to_string(),
            sid: None,
            service_name: None,
            server: None,
            instance_name: None,
            format: DescriptorFormat::Tns,
        }
    }

    /// Convenience constructor from basic connection credentials.
    pub fn from_credentials(
        host: impl Into<String>,
        port: u16,
        sid: Option<impl Into<String>>,
        service_name: Option<impl Into<String>>,
    ) -> Self {
        let mut builder = Self::new().host(host).port(port);
        if let Some(s) = sid {
            builder = builder.sid(s);
        }
        if let Some(sn) = service_name {
            builder = builder.service_name(sn);
        }
        builder
    }

    /// Sets the database host (hostname or IP address).
    pub fn host(mut self, host: impl Into<String>) -> Self {
        self.host = Some(host.into());
        self
    }

    /// Sets the Oracle listener port (default: 1521).
    pub fn port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    /// Sets the network protocol (default: "TCP").
    pub fn protocol(mut self, protocol: impl Into<String>) -> Self {
        self.protocol = protocol.into();
        self
    }

    /// Sets the Oracle System Identifier (SID).
    pub fn sid(mut self, sid: impl Into<String>) -> Self {
        self.sid = Some(sid.into());
        self
    }

    /// Sets the Oracle Service Name.
    pub fn service_name(mut self, service_name: impl Into<String>) -> Self {
        self.service_name = Some(service_name.into());
        self
    }

    /// Sets the database target identifier using the [`DatabaseTarget`] enum.
    pub fn target(mut self, target: DatabaseTarget) -> Self {
        match target {
            DatabaseTarget::Sid(sid) => {
                self.sid = Some(sid);
            }
            DatabaseTarget::ServiceName(sn) => {
                self.service_name = Some(sn);
            }
        }
        self
    }

    /// Sets the server execution model (e.g. "DEDICATED" or "SHARED").
    pub fn server(mut self, server: impl Into<String>) -> Self {
        self.server = Some(server.into());
        self
    }

    /// Sets the Oracle instance name.
    pub fn instance_name(mut self, instance_name: impl Into<String>) -> Self {
        self.instance_name = Some(instance_name.into());
        self
    }

    /// Sets the target descriptor output format.
    pub fn format(mut self, format: DescriptorFormat) -> Self {
        self.format = format;
        self
    }

    /// Returns the configured host, if any.
    pub fn get_host(&self) -> Option<&str> {
        self.host.as_deref()
    }

    /// Returns the configured port.
    pub fn get_port(&self) -> u16 {
        self.port
    }

    /// Returns the configured protocol.
    pub fn get_protocol(&self) -> &str {
        &self.protocol
    }

    /// Returns the configured SID, if any.
    pub fn get_sid(&self) -> Option<&str> {
        self.sid.as_deref()
    }

    /// Returns the configured service name, if any.
    pub fn get_service_name(&self) -> Option<&str> {
        self.service_name.as_deref()
    }

    /// Returns the configured server model, if any.
    pub fn get_server(&self) -> Option<&str> {
        self.server.as_deref()
    }

    /// Returns the configured instance name, if any.
    pub fn get_instance_name(&self) -> Option<&str> {
        self.instance_name.as_deref()
    }

    /// Validates the configured parameters before descriptor generation.
    fn validate(&self) -> Result<(&str, &str), DescriptorError> {
        let host = match &self.host {
            Some(h) if !h.trim().is_empty() => h.trim(),
            _ => return Err(DescriptorError::EmptyHost),
        };

        if self.port == 0 {
            return Err(DescriptorError::InvalidPort(0));
        }

        Self::check_safe_identifier("host", host)?;
        Self::check_safe_identifier("protocol", &self.protocol)?;

        if self.sid.is_none() && self.service_name.is_none() {
            return Err(DescriptorError::MissingTarget);
        }

        if let Some(sid) = &self.sid {
            Self::check_safe_identifier("sid", sid)?;
        }
        if let Some(sn) = &self.service_name {
            Self::check_safe_identifier("service_name", sn)?;
        }
        if let Some(srv) = &self.server {
            Self::check_safe_identifier("server", srv)?;
        }
        if let Some(inst) = &self.instance_name {
            Self::check_safe_identifier("instance_name", inst)?;
        }

        Ok((host, &self.protocol))
    }

    /// Checks that an identifier contains no characters that would corrupt TNS grammar.
    fn check_safe_identifier(field: &'static str, val: &str) -> Result<(), DescriptorError> {
        if val.is_empty() {
            return Err(DescriptorError::InvalidIdentifier {
                field,
                value: val.to_string(),
                reason: "cannot be empty",
            });
        }
        if val.chars().any(|c| c.is_whitespace() || c == '(' || c == ')' || c == '=' || c.is_control()) {
            return Err(DescriptorError::InvalidIdentifier {
                field,
                value: val.to_string(),
                reason: "contains forbidden characters (whitespace, parentheses, '=' or control characters)",
            });
        }
        Ok(())
    }

    /// Builds a full TNS connect descriptor string.
    ///
    /// Example output:
    /// `(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=127.0.0.1)(PORT=1521))(CONNECT_DATA=(SID=xe)))`
    pub fn build_tns(&self) -> Result<String, DescriptorError> {
        let (host, protocol) = self.validate()?;

        let mut connect_data = String::new();
        if let Some(sn) = &self.service_name {
            connect_data.push_str(&format!("(SERVICE_NAME={sn})"));
        }
        if let Some(sid) = &self.sid {
            connect_data.push_str(&format!("(SID={sid})"));
        }
        if let Some(server) = &self.server {
            connect_data.push_str(&format!("(SERVER={server})"));
        }
        if let Some(inst) = &self.instance_name {
            connect_data.push_str(&format!("(INSTANCE_NAME={inst})"));
        }

        let descriptor = format!(
            "(DESCRIPTION=(ADDRESS=(PROTOCOL={protocol})(HOST={host})(PORT={}))(CONNECT_DATA={connect_data}))",
            self.port
        );

        Ok(descriptor)
    }

    /// Builds an Easy Connect connect string.
    ///
    /// Syntax: `//host:port/service_name` or `//host:port/sid`
    /// If server or instance is specified, appends `:server` and `/instance`.
    pub fn build_easy_connect(&self) -> Result<String, DescriptorError> {
        let (host, _) = self.validate()?;

        let target = if let Some(sn) = &self.service_name {
            sn.as_str()
        } else if let Some(sid) = &self.sid {
            sid.as_str()
        } else {
            return Err(DescriptorError::MissingTarget);
        };

        let mut ec = format!("//{host}:{}/{target}", self.port);

        if let Some(server) = &self.server {
            ec.push(':');
            ec.push_str(server);
        }
        if let Some(inst) = &self.instance_name {
            ec.push('/');
            ec.push_str(inst);
        }

        Ok(ec)
    }

    /// Builds an Easy Connect Plus connect string (Oracle 19c+).
    ///
    /// If SID is provided without service name, formats as `//host:port/?sid=sid`.
    /// If service name is provided, formats as standard Easy Connect `//host:port/service_name`.
    pub fn build_easy_connect_plus(&self) -> Result<String, DescriptorError> {
        let (host, _) = self.validate()?;

        if let Some(sn) = &self.service_name {
            let mut ec = format!("//{host}:{}/{sn}", self.port);
            if let Some(server) = &self.server {
                ec.push(':');
                ec.push_str(server);
            }
            if let Some(inst) = &self.instance_name {
                ec.push('/');
                ec.push_str(inst);
            }
            if let Some(sid) = &self.sid {
                ec.push_str(&format!("?sid={sid}"));
            }
            Ok(ec)
        } else if let Some(sid) = &self.sid {
            Ok(format!("//{host}:{}/?sid={sid}", self.port))
        } else {
            Err(DescriptorError::MissingTarget)
        }
    }

    /// Builds the connection descriptor according to the configured [`DescriptorFormat`].
    pub fn build(&self) -> Result<String, DescriptorError> {
        match self.format {
            DescriptorFormat::Tns => self.build_tns(),
            DescriptorFormat::EasyConnect => self.build_easy_connect(),
            DescriptorFormat::EasyConnectPlus => self.build_easy_connect_plus(),
        }
    }
}

impl fmt::Display for ConnectDescriptorBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.build() {
            Ok(desc) => write!(f, "{desc}"),
            Err(e) => write!(f, "<invalid descriptor: {e}>"),
        }
    }
}

/// Helper to determine if a string looks like a raw TNS descriptor.
pub fn is_tns_descriptor(s: &str) -> bool {
    let trimmed = s.trim();
    trimmed.starts_with('(') && trimmed.ends_with(')') && trimmed.to_ascii_uppercase().contains("DESCRIPTION")
}

/// Helper to determine if a string looks like an Easy Connect descriptor.
pub fn is_easy_connect(s: &str) -> bool {
    let trimmed = s.trim();
    trimmed.starts_with("//") || (trimmed.contains(':') && trimmed.contains('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tns_with_sid() {
        let desc = ConnectDescriptorBuilder::new()
            .host("0.0.0.0")
            .port(1521)
            .sid("xe")
            .build_tns()
            .unwrap();

        assert_eq!(
            desc,
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=0.0.0.0)(PORT=1521))(CONNECT_DATA=(SID=xe)))"
        );
    }

    #[test]
    fn test_tns_with_service_name() {
        let desc = ConnectDescriptorBuilder::new()
            .host("db.local")
            .port(1522)
            .service_name("orclpdb1.localdomain")
            .build_tns()
            .unwrap();

        assert_eq!(
            desc,
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=db.local)(PORT=1522))(CONNECT_DATA=(SERVICE_NAME=orclpdb1.localdomain)))"
        );
    }

    #[test]
    fn test_tns_with_both_and_server() {
        let desc = ConnectDescriptorBuilder::new()
            .host("oracle-srv")
            .port(1521)
            .service_name("orcl")
            .sid("orcl1")
            .server("DEDICATED")
            .instance_name("inst1")
            .build_tns()
            .unwrap();

        assert_eq!(
            desc,
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=oracle-srv)(PORT=1521))(CONNECT_DATA=(SERVICE_NAME=orcl)(SID=orcl1)(SERVER=DEDICATED)(INSTANCE_NAME=inst1)))"
        );
    }

    #[test]
    fn test_tns_custom_protocol() {
        let desc = ConnectDescriptorBuilder::new()
            .host("secure-db")
            .port(2484)
            .protocol("TCPS")
            .sid("prod")
            .build_tns()
            .unwrap();

        assert_eq!(
            desc,
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCPS)(HOST=secure-db)(PORT=2484))(CONNECT_DATA=(SID=prod)))"
        );
    }

    #[test]
    fn test_easy_connect_service_name() {
        let ec = ConnectDescriptorBuilder::new()
            .host("0.0.0.0")
            .port(1521)
            .service_name("xe")
            .build_easy_connect()
            .unwrap();

        assert_eq!(ec, "//0.0.0.0:1521/xe");
    }

    #[test]
    fn test_easy_connect_sid() {
        let ec = ConnectDescriptorBuilder::new()
            .host("0.0.0.0")
            .port(1521)
            .sid("xe")
            .build_easy_connect()
            .unwrap();

        assert_eq!(ec, "//0.0.0.0:1521/xe");
    }

    #[test]
    fn test_easy_connect_plus_sid() {
        let ec = ConnectDescriptorBuilder::new()
            .host("0.0.0.0")
            .port(1521)
            .sid("xe")
            .build_easy_connect_plus()
            .unwrap();

        assert_eq!(ec, "//0.0.0.0:1521/?sid=xe");
    }

    #[test]
    fn test_validation_missing_host() {
        let err = ConnectDescriptorBuilder::new()
            .sid("xe")
            .build_tns()
            .unwrap_err();

        assert_eq!(err, DescriptorError::EmptyHost);
    }

    #[test]
    fn test_validation_zero_port() {
        let err = ConnectDescriptorBuilder::new()
            .host("localhost")
            .port(0)
            .sid("xe")
            .build_tns()
            .unwrap_err();

        assert_eq!(err, DescriptorError::InvalidPort(0));
    }

    #[test]
    fn test_validation_missing_target() {
        let err = ConnectDescriptorBuilder::new()
            .host("localhost")
            .build_tns()
            .unwrap_err();

        assert_eq!(err, DescriptorError::MissingTarget);
    }

    #[test]
    fn test_validation_invalid_parenthesis() {
        let err = ConnectDescriptorBuilder::new()
            .host("localhost")
            .sid("xe)injection")
            .build_tns()
            .unwrap_err();

        match err {
            DescriptorError::InvalidIdentifier { field, .. } => assert_eq!(field, "sid"),
            other => panic!("expected InvalidIdentifier, got {other:?}"),
        }
    }

    #[test]
    fn test_from_credentials() {
        let builder = ConnectDescriptorBuilder::from_credentials("10.0.0.1", 1521, Some("xe"), None::<String>);
        assert_eq!(
            builder.build().unwrap(),
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=10.0.0.1)(PORT=1521))(CONNECT_DATA=(SID=xe)))"
        );
    }

    #[test]
    fn test_helpers() {
        let tns = "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=0.0.0.0)(PORT=1521))(CONNECT_DATA=(SID=xe)))";
        assert!(is_tns_descriptor(tns));
        assert!(!is_tns_descriptor("//localhost:1521/xe"));

        assert!(is_easy_connect("//localhost:1521/xe"));
        assert!(is_easy_connect("localhost:1521/xe"));
        assert!(!is_easy_connect(tns));
    }
}
