use std::{
    fs::File,
    io::{self, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::{Parser, Subcommand};
use costgraph::{
    analyze, convert_input_to_currency, fills_to_input, read_csv, read_csv_with_allocations,
    reconcile_events, AnalysisInput, FxRate, TradeFill,
};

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
    /// Import a canonical COSTGRAPH CSV ledger and emit normalized JSON.
    ImportCsv {
        /// Input CSV file.
        input: PathBuf,
        /// Optional weighted allocation-rules CSV file.
        #[arg(long)]
        allocations: Option<PathBuf>,
        /// Output JSON file. Writes to stdout when omitted.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Convert normalized execution fills into a validated event ledger.
    ImportFills {
        /// JSON document containing a fills array.
        input: PathBuf,
        /// Output JSON file. Writes to stdout when omitted.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Convert a ledger to one reporting currency using explicit rational FX rates.
    ConvertFx {
        /// Input JSON ledger file.
        input: PathBuf,
        /// JSON document containing a rates array.
        rates: PathBuf,
        /// Three-letter reporting currency.
        #[arg(long)]
        reporting_currency: String,
        /// Output JSON file. Writes to stdout when omitted.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Reconcile two ledger snapshots by stable source-event ID.
    Reconcile {
        /// Expected or baseline ledger JSON file.
        expected: PathBuf,
        /// Actual or newly imported ledger JSON file.
        actual: PathBuf,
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

fn read_ledger(path: &Path) -> Result<AnalysisInput, Box<dyn std::error::Error>> {
    let file = File::open(path)?;
    Ok(serde_json::from_reader(BufReader::new(file))?)
}

/// Read either a plain ledger or the ledger embedded in an FX conversion result.
/// The latter preserves the conversion provenance while remaining directly analyzable.
fn read_analysis_input(path: &Path) -> Result<AnalysisInput, Box<dyn std::error::Error>> {
    let file = File::open(path)?;
    let document: serde_json::Value = serde_json::from_reader(BufReader::new(file))?;
    if document.get("input").is_some() {
        let converted: costgraph::FxConversionResult = serde_json::from_value(document)?;
        Ok(converted.input)
    } else {
        Ok(serde_json::from_value(document)?)
    }
}

fn read_fx_rates(path: &Path) -> Result<Vec<FxRate>, Box<dyn std::error::Error>> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct FxRateDocument {
        rates: Vec<FxRate>,
    }

    let file = File::open(path)?;
    Ok(serde_json::from_reader::<_, FxRateDocument>(BufReader::new(file))?.rates)
}

fn write_json<T: serde::Serialize>(
    value: &T,
    output: Option<PathBuf>,
) -> Result<(), Box<dyn std::error::Error>> {
    match output {
        Some(path) => {
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
            {
                let mut writer = BufWriter::new(temporary.as_file_mut());
                serde_json::to_writer_pretty(&mut writer, value)?;
                writer.write_all(b"\n")?;
                writer.flush()?;
            }
            temporary.as_file().sync_all()?;
            temporary.persist(path)?;
        }
        None => {
            let stdout = io::stdout();
            serde_json::to_writer_pretty(stdout.lock(), value)?;
            println!();
        }
    }
    Ok(())
}

fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    match cli.command {
        Command::Analyze { input, output } => {
            let ledger = read_analysis_input(&input)?;
            let report = analyze(&ledger)?;
            write_json(&report, output)?;
        }
        Command::ImportCsv {
            input,
            allocations,
            output,
        } => {
            let file = File::open(input)?;
            let ledger = match allocations {
                Some(path) => {
                    let allocation_file = File::open(path)?;
                    read_csv_with_allocations(
                        BufReader::new(file),
                        BufReader::new(allocation_file),
                    )?
                }
                None => read_csv(BufReader::new(file))?,
            };
            write_json(&ledger, output)?;
        }
        Command::ImportFills { input, output } => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct FillDocument {
                fills: Vec<TradeFill>,
            }
            let file = File::open(input)?;
            let document: FillDocument = serde_json::from_reader(BufReader::new(file))?;
            let ledger = fills_to_input(&document.fills)?;
            write_json(&ledger, output)?;
        }
        Command::ConvertFx {
            input,
            rates,
            reporting_currency,
            output,
        } => {
            let ledger = read_ledger(&input)?;
            let rates = read_fx_rates(&rates)?;
            let converted = convert_input_to_currency(&ledger, &reporting_currency, &rates)?;
            write_json(&converted, output)?;
        }
        Command::Reconcile {
            expected,
            actual,
            output,
        } => {
            let expected_ledger = read_ledger(&expected)?;
            let actual_ledger = read_ledger(&actual)?;
            let report = reconcile_events(&expected_ledger, &actual_ledger)?;
            write_json(&report, output)?;
        }
    }
    Ok(())
}
