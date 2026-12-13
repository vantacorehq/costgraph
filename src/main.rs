use std::{
    fs::File,
    io::{self, BufReader, BufWriter},
    path::PathBuf,
    process::ExitCode,
};

use clap::{Parser, Subcommand};
use costgraph::{analyze, AnalysisInput};

#[derive(Debug, Parser)]
#[command(
    name = "costgraph",
    version,
    about = "Deterministic economic cost attribution"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Analyze an event ledger and produce an attribution report.
    Analyze {
        /// Input JSON file.
        input: PathBuf,
        /// Output JSON file. Writes to stdout when omitted.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("costgraph: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    match cli.command {
        Command::Analyze { input, output } => {
            let file = File::open(&input)?;
            let ledger: AnalysisInput = serde_json::from_reader(BufReader::new(file))?;
            let report = analyze(&ledger)?;

            match output {
                Some(path) => {
                    let file = File::create(path)?;
                    serde_json::to_writer_pretty(BufWriter::new(file), &report)?;
                }
                None => {
                    let stdout = io::stdout();
                    serde_json::to_writer_pretty(stdout.lock(), &report)?;
                    println!();
                }
            }
        }
    }
    Ok(())
}
