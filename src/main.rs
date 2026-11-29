#![forbid(unsafe_code)]

use clap::Parser;
use kov::cli::args::Cli;
use kov::cli::service::CommandService;
use kov::error::{ExitCode, StructuredError, redact_secrets};
use std::io::IsTerminal;
use std::process;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let wants_human = args.iter().any(|a| a == "--human");
    let wants_json = args.iter().any(|a| a == "--json");
    let is_json = if wants_json {
        true
    } else if wants_human {
        false
    } else {
        !std::io::stdout().is_terminal()
    };

    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => {
            use clap::error::ErrorKind;
            if matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) {
                let _ = e.print();
                process::exit(0);
            }
            if is_json {
                let err = StructuredError {
                    protocol_version: "1.0".to_string(),
                    status: "ERROR".to_string(),
                    reason_code: "CLI_ARGUMENT_ERROR".to_string(),
                    message: redact_secrets(&e.to_string()),
                    retryable: false,
                    exit_code: ExitCode::InvalidTransition.as_i32(),
                };
                if let Ok(s) = serde_json::to_string(&err) {
                    println!("{s}");
                }
            } else {
                eprintln!("{}", redact_secrets(&e.to_string()));
            }
            process::exit(ExitCode::InvalidTransition.as_i32());
        }
    };

    match CommandService::execute(&cli) {
        Ok(out) => {
            if let Some(raw) = out.raw_stdout {
                println!("{raw}");
            } else if is_json {
                if let Some(json) = out.envelope_json {
                    println!("{json}");
                }
            } else {
                println!("{}", out.human_text);
            }
            process::exit(out.exit_code.as_i32());
        }
        Err(err) => {
            if is_json {
                let se = StructuredError {
                    protocol_version: "1.0".to_string(),
                    status: "ERROR".to_string(),
                    reason_code: err.reason_code().to_string(),
                    message: err.message().to_string(),
                    retryable: err.retryable(),
                    exit_code: err.exit_code().as_i32(),
                };
                if let Ok(s) = serde_json::to_string(&se) {
                    println!("{s}");
                }
            } else {
                eprintln!("[{}] {}", err.reason_code(), err.message());
            }
            process::exit(err.exit_code().as_i32());
        }
    }
}
