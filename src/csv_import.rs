//! Strict CSV adapter for the canonical COSTGRAPH event-ledger format.

use std::io::Read;

use csv::{ReaderBuilder, StringRecord};
use thiserror::Error;

use crate::{analyze, AnalysisInput, CostCategory, CostGraphError, Event, EventKind};

/// CSV parsing or ledger-validation failure.
#[derive(Debug, Error)]
pub enum CsvImportError {
    #[error("invalid CSV: {0}")]
    Csv(#[from] csv::Error),
    #[error("CSV is missing required column: {0}")]
    MissingColumn(&'static str),
    #[error("CSV contains an unsupported column: {0}")]
    UnknownColumn(String),
    #[error("CSV contains duplicate column: {0}")]
    DuplicateColumn(String),
    #[error("row {row}, column {column}: {message}")]
    InvalidField {
        row: usize,
        column: &'static str,
        message: String,
    },
    #[error("invalid event ledger: {0}")]
    Ledger(#[from] CostGraphError),
}

/// Parse the canonical COSTGRAPH CSV format and validate the resulting ledger.
///
/// Required headers: `id,kind,amount_minor,currency`.
/// Optional headers: `operation_id,pool_id,description,cost_category`.
/// Amounts are integer minor units; decimal or floating-point amounts are rejected.
pub fn read_csv<R: Read>(reader: R) -> Result<AnalysisInput, CsvImportError> {
    let input = AnalysisInput {
        events: parse_events(reader)?,
        allocations: Vec::new(),
    };
    analyze(&input)?;
    Ok(input)
}

/// Parse events and weighted allocation rules from separate canonical CSV files.
///
/// Allocation headers: `pool_id,operation_id,weight`.
pub fn read_csv_with_allocations<R: Read, A: Read>(
    events_reader: R,
    allocations_reader: A,
) -> Result<AnalysisInput, CsvImportError> {
    let input = AnalysisInput {
        events: parse_events(events_reader)?,
        allocations: parse_allocations(allocations_reader)?,
    };
    analyze(&input)?;
    Ok(input)
}

fn parse_events<R: Read>(reader: R) -> Result<Vec<Event>, CsvImportError> {
    let mut csv = ReaderBuilder::new()
        .trim(csv::Trim::All)
        .flexible(false)
        .from_reader(reader);

    let headers = csv.headers()?.clone();
    let mut indexes = std::collections::BTreeMap::new();
    for (index, header) in headers.iter().enumerate() {
        let header = if index == 0 {
            header.strip_prefix('\u{feff}').unwrap_or(header)
        } else {
            header
        };
        if !matches!(
            header,
            "id" | "kind"
                | "amount_minor"
                | "currency"
                | "operation_id"
                | "pool_id"
                | "description"
                | "cost_category"
        ) {
            return Err(CsvImportError::UnknownColumn(header.to_owned()));
        }
        if indexes.insert(header.to_owned(), index).is_some() {
            return Err(CsvImportError::DuplicateColumn(header.to_owned()));
        }
    }

    for required in ["id", "kind", "amount_minor", "currency"] {
        if !indexes.contains_key(required) {
            return Err(CsvImportError::MissingColumn(required));
        }
    }

    let mut events = Vec::new();
    for (offset, record) in csv.records().enumerate() {
        let row = offset + 2;
        events.push(parse_event(&record?, &indexes, row)?);
    }
    Ok(events)
}

fn parse_allocations<R: Read>(reader: R) -> Result<Vec<crate::AllocationRule>, CsvImportError> {
    let mut csv = ReaderBuilder::new()
        .trim(csv::Trim::All)
        .flexible(false)
        .from_reader(reader);
    let headers = csv.headers()?.clone();
    let expected = ["pool_id", "operation_id", "weight"];
    let mut indexes = std::collections::BTreeMap::new();
    for (index, header) in headers.iter().enumerate() {
        let header = if index == 0 {
            header.strip_prefix('\u{feff}').unwrap_or(header)
        } else {
            header
        };
        if !expected.contains(&header) {
            return Err(CsvImportError::UnknownColumn(header.to_owned()));
        }
        if indexes.insert(header.to_owned(), index).is_some() {
            return Err(CsvImportError::DuplicateColumn(header.to_owned()));
        }
    }
    for required in expected {
        if !indexes.contains_key(required) {
            return Err(CsvImportError::MissingColumn(required));
        }
    }

    let mut pools: std::collections::BTreeMap<String, Vec<crate::AllocationWeight>> =
        std::collections::BTreeMap::new();
    for (offset, record) in csv.records().enumerate() {
        let row = offset + 2;
        let record = record?;
        let get = |name: &str| {
            indexes
                .get(name)
                .and_then(|index| record.get(*index))
                .unwrap_or("")
        };
        let pool_id = get("pool_id");
        let operation_id = get("operation_id");
        if pool_id.is_empty() || operation_id.is_empty() {
            return Err(CsvImportError::InvalidField {
                row,
                column: if pool_id.is_empty() {
                    "pool_id"
                } else {
                    "operation_id"
                },
                message: "value must not be empty".into(),
            });
        }
        let weight =
            get("weight")
                .parse::<u64>()
                .map_err(|error| CsvImportError::InvalidField {
                    row,
                    column: "weight",
                    message: format!("expected a positive integer weight: {error}"),
                })?;
        pools
            .entry(pool_id.to_owned())
            .or_default()
            .push(crate::AllocationWeight {
                operation_id: operation_id.to_owned(),
                weight,
            });
    }
    Ok(pools
        .into_iter()
        .map(|(pool_id, weights)| crate::AllocationRule { pool_id, weights })
        .collect())
}

fn parse_event(
    record: &StringRecord,
    indexes: &std::collections::BTreeMap<String, usize>,
    row: usize,
) -> Result<Event, CsvImportError> {
    let field = |name: &'static str| -> &str {
        indexes
            .get(name)
            .and_then(|index| record.get(*index))
            .unwrap_or("")
    };
    let required = |name: &'static str| -> Result<String, CsvImportError> {
        let value = field(name);
        if value.is_empty() {
            return Err(CsvImportError::InvalidField {
                row,
                column: name,
                message: "value must not be empty".into(),
            });
        }
        Ok(value.to_owned())
    };
    let kind = match required("kind")?.as_str() {
        "revenue" => EventKind::Revenue,
        "cost" => EventKind::Cost,
        value => {
            return Err(CsvImportError::InvalidField {
                row,
                column: "kind",
                message: format!("expected revenue or cost, got {value:?}"),
            });
        }
    };
    let amount_text = required("amount_minor")?;
    let amount_minor =
        amount_text
            .parse::<i64>()
            .map_err(|error| CsvImportError::InvalidField {
                row,
                column: "amount_minor",
                message: format!("expected a positive integer minor-unit amount: {error}"),
            })?;

    let cost_category = match field("cost_category") {
        "" => None,
        "exchange_fee" => Some(CostCategory::ExchangeFee),
        "network_fee" => Some(CostCategory::NetworkFee),
        "slippage" => Some(CostCategory::Slippage),
        "execution_cost" => Some(CostCategory::ExecutionCost),
        "other" => Some(CostCategory::Other),
        value => {
            return Err(CsvImportError::InvalidField {
                row,
                column: "cost_category",
                message: format!("unknown cost category {value:?}"),
            });
        }
    };

    Ok(Event {
        id: required("id")?,
        kind,
        amount_minor,
        currency: required("currency")?,
        operation_id: optional(field("operation_id")),
        pool_id: optional(field("pool_id")),
        description: optional(field("description")),
        cost_category,
    })
}

fn optional(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_quoted_fields_and_optional_categories() {
        let csv = "id,kind,amount_minor,currency,operation_id,pool_id,description,cost_category\n\
                   fee-1,cost,125,USD,op-1,,\"maker, taker fee\",exchange_fee\n\
                   rev-1,revenue,5000,USD,op-1,,,\n";
        let input = read_csv(csv.as_bytes()).unwrap();
        assert_eq!(input.events.len(), 2);
        assert_eq!(
            input.events[0].description.as_deref(),
            Some("maker, taker fee")
        );
        assert_eq!(
            input.events[0].cost_category,
            Some(CostCategory::ExchangeFee)
        );
        assert_eq!(input.events[1].cost_category, None);
    }

    #[test]
    fn imports_shared_costs_with_explicit_allocation_rules() {
        let events = "id,kind,amount_minor,currency,pool_id,cost_category\ngas,cost,101,USD,network,network_fee\n";
        let allocations = "pool_id,operation_id,weight\nnetwork,op-a,1\nnetwork,op-b,1\n";
        let input = read_csv_with_allocations(events.as_bytes(), allocations.as_bytes()).unwrap();
        let report = analyze(&input).unwrap();
        assert_eq!(report.cost_categories[0].attributed_cost_minor, 101);
        assert_eq!(report.cost_categories[0].operation_count, 2);
    }

    #[test]
    fn accepts_utf8_bom_in_event_and_allocation_headers() {
        let events = "\u{feff}id,kind,amount_minor,currency,pool_id\ngas,cost,101,USD,network\n";
        let allocations =
            "\u{feff}pool_id,operation_id,weight\nnetwork,op-a,1\nnetwork,op-b,1\n";
        let input =
            read_csv_with_allocations(events.as_bytes(), allocations.as_bytes()).unwrap();
        let report = analyze(&input).unwrap();
        assert_eq!(report.operations.len(), 2);
        assert_eq!(
            report.operations[0].allocated_cost_minor
                + report.operations[1].allocated_cost_minor,
            101
        );
    }

    #[test]
    fn rejects_decimal_amounts_instead_of_rounding() {
        let csv = "id,kind,amount_minor,currency,operation_id\nfee,cost,1.25,USD,op\n";
        let error = read_csv(csv.as_bytes()).unwrap_err();
        assert!(error.to_string().contains("row 2, column amount_minor"));
    }

    #[test]
    fn rejects_unknown_and_duplicate_headers() {
        let unknown = "id,kind,amount_minor,currency,operation_id,ammount\n";
        assert!(matches!(
            read_csv(unknown.as_bytes()),
            Err(CsvImportError::UnknownColumn(_))
        ));

        let duplicate = "id,kind,amount_minor,currency,id\n";
        assert!(matches!(
            read_csv(duplicate.as_bytes()),
            Err(CsvImportError::DuplicateColumn(_))
        ));
    }

    #[test]
    fn validates_imported_ledger_with_engine_rules() {
        let csv = "id,kind,amount_minor,currency,operation_id,pool_id\nfee,cost,10,USD,op,pool\n";
        assert!(matches!(
            read_csv(csv.as_bytes()),
            Err(CsvImportError::Ledger(CostGraphError::InvalidTarget(_)))
        ));
    }
}
