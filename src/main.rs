//! `oradoc` binary entrypoint.
//!
//! Conforms to:
//! - SRS.md §23 (CLI Expectations: `oradoc`, `oradoc --config <PATH>`, `oradoc --test`)
//! - FRD.md §14 (Process Exit Codes: 0 = success, 1 = partial failure, 2 = fatal init)

#![forbid(unsafe_code)]

use oradoc::cli::CliArgs;
use oradoc::orchestrator;

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let args = match CliArgs::parse() {
        Ok(args) => args,
        Err(err) => {
            eprintln!("{err}");
            return std::process::ExitCode::from(2);
        }
    };

    let exit_code = orchestrator::run(args).await;
    std::process::ExitCode::from(exit_code.as_i32() as u8)
}
