use clap::{ArgGroup, Parser, Subcommand};
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Debug, Parser)]
#[command(name = mpp_reader::PROJECT_NAME, about = "Decode project-management files")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Inspect a project file.
    Inspect(Inspect),
}

#[derive(Debug, clap::Args)]
#[command(group(ArgGroup::new("format").args(["json", "summary"]).multiple(false)))]
struct Inspect {
    /// Input path, or - for standard input.
    file: PathBuf,
    /// Emit the complete decoded JSON structure (default).
    #[arg(long)]
    json: bool,
    /// Emit a human-readable summary.
    #[arg(long)]
    summary: bool,
    /// Indent JSON output.
    #[arg(long)]
    pretty: bool,
    /// Emit only diagnostics.
    #[arg(long, conflicts_with_all = ["summary", "quiet"])]
    diagnostics: bool,
    /// Omit diagnostics from complete JSON output.
    #[arg(long)]
    quiet: bool,
    /// Omit fields without stable output names.
    #[arg(long)]
    known_fields_only: bool,
    /// Omit Task Flag1 through Flag20.
    #[arg(long)]
    no_custom_flags: bool,
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Inspect(args) => inspect(args),
    }
}

fn inspect(args: Inspect) -> ExitCode {
    let bytes = match input(&args.file) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("mpp-reader: {error}");
            return ExitCode::from(2);
        }
    };
    let options = mpp_reader::ReadOptions {
        preserve_unknown_fields: !args.known_fields_only,
        include_custom_flags: !args.no_custom_flags,
    };
    let decoded = match mpp_reader::read_with_options(&bytes, &options) {
        Ok(decoded) => decoded,
        Err(error) => {
            eprintln!("mpp-reader: {error}");
            return ExitCode::from(1);
        }
    };
    if args.summary {
        let format = match decoded.source.format {
            mpp_reader::FormatId::Mpp14 => "mpp14",
            mpp_reader::FormatId::Mspdi => "mspdi",
            _ => "unknown",
        };
        println!("format: {format}");
        if let Some(producer) = &decoded.source.producer {
            println!("producer: {}", producer.application);
        }
        println!("tasks: {}", decoded.project.tasks.len());
        println!("relations: {}", decoded.project.relations.len());
        println!("calendars: {}", decoded.project.calendars.len());
        println!("resources: {}", decoded.project.resources.len());
        println!("assignments: {}", decoded.project.assignments.len());
        println!("diagnostics: {}", decoded.diagnostics.len());
        return ExitCode::SUCCESS;
    }
    let output = if args.diagnostics {
        serialize(&decoded.diagnostics, args.pretty)
    } else if args.quiet {
        let mut value = match serde_json::to_value(&decoded) {
            Ok(value) => value,
            Err(error) => {
                eprintln!("mpp-reader: could not serialize output: {error}");
                return ExitCode::from(3);
            }
        };
        if let Some(object) = value.as_object_mut() {
            object.remove("diagnostics");
        }
        serialize(&value, args.pretty)
    } else {
        serialize(&decoded, args.pretty)
    };
    match output {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("mpp-reader: could not serialize output: {error}");
            ExitCode::from(3)
        }
    }
}

fn input(path: &PathBuf) -> std::io::Result<Vec<u8>> {
    if path.as_os_str() == "-" {
        let mut bytes = Vec::new();
        std::io::stdin().read_to_end(&mut bytes)?;
        Ok(bytes)
    } else {
        std::fs::read(path)
    }
}

fn serialize(value: &impl serde::Serialize, pretty: bool) -> serde_json::Result<String> {
    if pretty {
        serde_json::to_string_pretty(value)
    } else {
        serde_json::to_string(value)
    }
}
