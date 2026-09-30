//! Command-line argument parsing and CLI handling for `oradoc`.
//!
//! Conforms to:
//! - SRS.md §23 (CLI Expectations: `oradoc`, `oradoc --config <PATH>`, `oradoc --test`)
//! - FRD.md §2 (UC-01 Validate configuration, UC-02 Validate Oracle connectivity)
//! - FRD.md §11 (Extraction Orchestration)
//! - FRD.md §14 (Extraction Summary)

#![forbid(unsafe_code)]

use std::fmt;
use std::path::{Path, PathBuf};

/// Default configuration file name (SRS.md §5).
pub const DEFAULT_CONFIG_FILE: &str = "oradoc.toml";

/// Default root documentation directory (SRS.md §13).
pub const DEFAULT_OUTPUT_DIR: &str = "schema";

/// Errors occurring during command-line argument parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    /// An option that requires a parameter value was passed without one.
    MissingArgument(String),
    /// An unrecognized option or flag was encountered.
    UnknownOption(String),
    /// An unexpected positional argument was passed.
    UnexpectedPositional(String),
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingArgument(opt) => {
                write!(f, "error: option '{opt}' requires a value but none was provided")
            }
            Self::UnknownOption(opt) => {
                write!(f, "error: unrecognized option '{opt}'. Run 'oradoc --help' for usage.")
            }
            Self::UnexpectedPositional(arg) => {
                write!(f, "error: unexpected positional argument '{arg}'. Run 'oradoc --help' for usage.")
            }
        }
    }
}

impl std::error::Error for CliError {}

/// Parsed command-line arguments for `oradoc`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliArgs {
    /// Path to TOML configuration file (defaults to `oradoc.toml`).
    pub config_path: PathBuf,
    /// Indicates whether `--config` was explicitly specified on the command line.
    pub explicit_config: bool,
    /// Flag `--check-config`: validate configuration file syntax & semantics, then exit.
    pub check_config: bool,
    /// Flag `--check-connection`: test Oracle database connectivity (`SELECT 1 FROM DUAL`), then exit.
    pub check_connection: bool,
    /// Flag `--offline-demo`: run end-to-end 13-stage pipeline using offline mock ERP schema fixtures without Oracle.
    pub offline_demo: bool,
    /// Root output directory where generated documentation is written (defaults to `schema`).
    pub output_dir: PathBuf,
    /// Flag `--help` or `-h`.
    pub help: bool,
    /// Flag `--version` or `-V`.
    pub version: bool,
}

impl Default for CliArgs {
    fn default() -> Self {
        Self {
            config_path: PathBuf::from(DEFAULT_CONFIG_FILE),
            explicit_config: false,
            check_config: false,
            check_connection: false,
            offline_demo: false,
            output_dir: PathBuf::from(DEFAULT_OUTPUT_DIR),
            help: false,
            version: false,
        }
    }
}

impl CliArgs {
    /// Parses arguments from the process environment (`std::env::args().skip(1)`).
    pub fn parse() -> Result<Self, CliError> {
        Self::parse_from(std::env::args().skip(1))
    }

    /// Parses arguments from any iterator of string-like values.
    pub fn parse_from<I, T>(args: I) -> Result<Self, CliError>
    where
        I: IntoIterator<Item = T>,
        T: AsRef<str>,
    {
        let mut cli = Self::default();
        let mut iter = args.into_iter();

        while let Some(arg_item) = iter.next() {
            let arg = arg_item.as_ref();

            if arg == "-h" || arg == "--help" {
                cli.help = true;
            } else if arg == "-V" || arg == "--version" {
                cli.version = true;
            } else if arg == "--check-config" || arg == "--test" {
                // Support both FRD `--check-config` and SRS §23 `--test`
                cli.check_config = true;
            } else if arg == "--check-connection" || arg == "--check-conn" {
                cli.check_connection = true;
            } else if arg == "--offline-demo" || arg == "--offline" || arg == "--demo" {
                cli.offline_demo = true;
            } else if arg == "-c" || arg == "--config" {
                if let Some(val) = iter.next() {
                    cli.config_path = PathBuf::from(val.as_ref());
                    cli.explicit_config = true;
                } else {
                    return Err(CliError::MissingArgument(arg.to_string()));
                }
            } else if let Some(val) = arg.strip_prefix("--config=") {
                if val.trim().is_empty() {
                    return Err(CliError::MissingArgument("--config".to_string()));
                }
                cli.config_path = PathBuf::from(val);
                cli.explicit_config = true;
            } else if arg == "-o" || arg == "--output-dir" || arg == "--output" {
                if let Some(val) = iter.next() {
                    cli.output_dir = PathBuf::from(val.as_ref());
                } else {
                    return Err(CliError::MissingArgument(arg.to_string()));
                }
            } else if let Some(val) = arg.strip_prefix("--output-dir=") {
                if val.trim().is_empty() {
                    return Err(CliError::MissingArgument("--output-dir".to_string()));
                }
                cli.output_dir = PathBuf::from(val);
            } else if let Some(val) = arg.strip_prefix("--output=") {
                if val.trim().is_empty() {
                    return Err(CliError::MissingArgument("--output".to_string()));
                }
                cli.output_dir = PathBuf::from(val);
            } else if arg.starts_with('-') {
                return Err(CliError::UnknownOption(arg.to_string()));
            } else {
                return Err(CliError::UnexpectedPositional(arg.to_string()));
            }
        }

        Ok(cli)
    }

    /// Returns a reference to the active configuration path.
    #[must_use]
    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    /// Returns a reference to the target output directory.
    #[must_use]
    pub fn output_dir(&self) -> &Path {
        &self.output_dir
    }
}

/// Prints formatted CLI usage and help information to standard output.
pub fn print_help() {
    let help_text = format!(
        "\
{name} {version}
{description}

USAGE:
    oradoc [OPTIONS]

OPTIONS:
    -c, --config <PATH>       Path to TOML configuration file [default: {default_config}]
        --check-config        Validate configuration file syntax & semantics, then exit
        --check-connection    Test Oracle database connectivity (SELECT 1 FROM DUAL), then exit
        --offline-demo        Run full 13-stage extraction pipeline using mock ERP schema fixtures
    -o, --output-dir <DIR>    Target output directory for generated documentation [default: {default_output}]
    -h, --help                Print help information
    -V, --version             Print version information

EXAMPLES:
    # Run full extraction with default oradoc.toml:
    oradoc

    # Run extraction using specific configuration:
    oradoc --config prod.toml --output-dir docs/schema

    # Validate configuration syntax and pool bounds:
    oradoc --config prod.toml --check-config

    # Probe live Oracle database connectivity:
    oradoc --config prod.toml --check-connection

    # Run offline demonstration using mock ERP schema:
    oradoc --offline-demo --output-dir target/demo_schema
",
        name = env!("CARGO_PKG_NAME"),
        version = env!("CARGO_PKG_VERSION"),
        description = "Automated Oracle schema documentation extraction service for AI agents.",
        default_config = DEFAULT_CONFIG_FILE,
        default_output = DEFAULT_OUTPUT_DIR,
    );
    print!("{help_text}");
}

/// Prints application version to standard output.
pub fn print_version() {
    println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_cli_args() {
        let cli = CliArgs::parse_from(Vec::<&str>::new()).expect("empty args should yield defaults");
        assert_eq!(cli.config_path, PathBuf::from("oradoc.toml"));
        assert!(!cli.explicit_config);
        assert!(!cli.check_config);
        assert!(!cli.check_connection);
        assert!(!cli.offline_demo);
        assert_eq!(cli.output_dir, PathBuf::from("schema"));
        assert!(!cli.help);
        assert!(!cli.version);
    }

    #[test]
    fn test_parse_config_flag() {
        let cli = CliArgs::parse_from(["--config", "custom/db.toml"]).expect("should parse --config");
        assert_eq!(cli.config_path, PathBuf::from("custom/db.toml"));
        assert!(cli.explicit_config);

        let cli_short = CliArgs::parse_from(["-c", "short.toml"]).expect("should parse -c");
        assert_eq!(cli_short.config_path, PathBuf::from("short.toml"));
        assert!(cli_short.explicit_config);

        let cli_eq = CliArgs::parse_from(["--config=eq.toml"]).expect("should parse --config=val");
        assert_eq!(cli_eq.config_path, PathBuf::from("eq.toml"));
        assert!(cli_eq.explicit_config);
    }

    #[test]
    fn test_parse_output_dir_flag() {
        let cli = CliArgs::parse_from(["--output-dir", "out/schema"]).expect("should parse --output-dir");
        assert_eq!(cli.output_dir, PathBuf::from("out/schema"));

        let cli_short = CliArgs::parse_from(["-o", "short_out"]).expect("should parse -o");
        assert_eq!(cli_short.output_dir, PathBuf::from("short_out"));

        let cli_eq = CliArgs::parse_from(["--output-dir=eq_dir"]).expect("should parse --output-dir=val");
        assert_eq!(cli_eq.output_dir, PathBuf::from("eq_dir"));
    }

    #[test]
    fn test_action_flags() {
        let cli_check_cfg = CliArgs::parse_from(["--check-config"]).unwrap();
        assert!(cli_check_cfg.check_config);

        let cli_test = CliArgs::parse_from(["--test"]).unwrap();
        assert!(cli_test.check_config);

        let cli_check_conn = CliArgs::parse_from(["--check-connection"]).unwrap();
        assert!(cli_check_conn.check_connection);

        let cli_demo = CliArgs::parse_from(["--offline-demo"]).unwrap();
        assert!(cli_demo.offline_demo);

        let cli_help = CliArgs::parse_from(["--help"]).unwrap();
        assert!(cli_help.help);

        let cli_version = CliArgs::parse_from(["--version"]).unwrap();
        assert!(cli_version.version);
    }

    #[test]
    fn test_missing_argument_error() {
        let err = CliArgs::parse_from(["--config"]).unwrap_err();
        assert_eq!(err, CliError::MissingArgument("--config".to_string()));

        let err_o = CliArgs::parse_from(["-o"]).unwrap_err();
        assert_eq!(err_o, CliError::MissingArgument("-o".to_string()));
    }

    #[test]
    fn test_unknown_option_error() {
        let err = CliArgs::parse_from(["--invalid-flag"]).unwrap_err();
        assert_eq!(err, CliError::UnknownOption("--invalid-flag".to_string()));
    }

    #[test]
    fn test_unexpected_positional_error() {
        let err = CliArgs::parse_from(["extra_argument"]).unwrap_err();
        assert_eq!(err, CliError::UnexpectedPositional("extra_argument".to_string()));
    }
}
