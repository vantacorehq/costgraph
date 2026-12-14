//! Deterministic attribution of direct and shared economic costs.
//!
//! Monetary values use integer minor units. The engine never performs implicit
//! foreign-exchange conversion.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

mod csv_import;
pub use csv_import::{read_csv, read_csv_with_allocations, CsvImportError};
mod fills;
pub use fills::{fills_to_input, FillImportError, FillSide, TradeFill};
mod fx;
pub use fx::{
    convert_input_to_currency, FxConversionError, FxConversionRecord, FxConversionResult, FxRate,
};

/// A source event. Amounts are positive integer minor units.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub id: String,
    pub kind: EventKind,
    pub amount_minor: i64,
    pub currency: String,
    #[serde(default)]
    pub operation_id: Option<String>,
    #[serde(default)]
    pub pool_id: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub cost_category: Option<CostCategory>,
}

/// Cost classification used for expense attribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostCategory {
    ExchangeFee,
    NetworkFee,
    Slippage,
    ExecutionCost,
    Other,
}

/// Economic classification of an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Revenue,
    Cost,
}

/// A deterministic allocation rule for a shared cost pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllocationRule {
    pub pool_id: String,
    pub weights: Vec<AllocationWeight>,
}

/// Relative allocation weight for one operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllocationWeight {
    pub operation_id: String,
    pub weight: u64,
}

/// Complete analysis input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalysisInput {
    pub events: Vec<Event>,
    #[serde(default)]
    pub allocations: Vec<AllocationRule>,
}

/// One traceable contribution to an operation's economics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attribution {
    pub event_id: String,
    pub kind: EventKind,
    pub source_amount_minor: i64,
    pub attributed_amount_minor: i64,
    #[serde(default)]
    pub pool_id: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub cost_category: Option<CostCategory>,
}

/// Calculated economics for one operation in one currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationReport {
    pub operation_id: String,
    pub currency: String,
    pub revenue_minor: i64,
    pub direct_cost_minor: i64,
    pub allocated_cost_minor: i64,
    pub total_cost_minor: i64,
    pub net_minor: i64,
    /// Net profit margin in basis points; absent when revenue is zero.
    pub net_margin_bps: Option<i64>,
    /// Total cost as basis points of revenue; absent when revenue is zero.
    pub cost_to_revenue_bps: Option<i64>,
    pub attributions: Vec<Attribution>,
}

/// Consolidated economics for one currency across all operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrencySummary {
    pub currency: String,
    pub operation_count: usize,
    pub revenue_minor: i64,
    pub direct_cost_minor: i64,
    pub allocated_cost_minor: i64,
    pub total_cost_minor: i64,
    pub net_minor: i64,
    pub net_margin_bps: Option<i64>,
    pub cost_to_revenue_bps: Option<i64>,
}

/// Full result, sorted by operation ID and currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisReport {
    pub schema_version: u32,
    pub event_count: usize,
    pub operation_count: usize,
    pub operations: Vec<OperationReport>,
    pub currencies: Vec<CurrencySummary>,
    pub cost_categories: Vec<CostCategorySummary>,
}

/// Cost totals by currency and expense category.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostCategorySummary {
    pub currency: String,
    pub category: CostCategory,
    pub attributed_cost_minor: i64,
    pub event_count: usize,
    pub operation_count: usize,
}

/// Input validation, allocation, or arithmetic failure.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CostGraphError {
    #[error("event ID must not be empty")]
    EmptyEventId,
    #[error("duplicate event ID: {0}")]
    DuplicateEventId(String),
    #[error("event {0} has a non-positive amount")]
    NonPositiveAmount(String),
    #[error("event {0} must specify exactly one of operation_id or pool_id")]
    InvalidTarget(String),
    #[error("revenue event {0} must target an operation directly")]
    RevenueMustBeDirect(String),
    #[error("event {0} has an invalid currency code")]
    InvalidCurrency(String),
    #[error("revenue event {0} cannot have a cost category")]
    RevenueHasCostCategory(String),
    #[error("allocation rule has an empty pool ID")]
    EmptyPoolId,
    #[error("duplicate allocation rule for pool {0}")]
    DuplicateAllocationRule(String),
    #[error("allocation rule for pool {0} has no weights")]
    EmptyWeights(String),
    #[error("allocation rule for pool {0} contains an empty operation ID")]
    EmptyOperationId(String),
    #[error("allocation rule for pool {0} contains a zero weight")]
    ZeroWeight(String),
    #[error("allocation rule for pool {0} contains operation {1} more than once")]
    DuplicateWeight(String, String),
    #[error("shared cost pool {0} has no allocation rule")]
    MissingAllocationRule(String),
    #[error("allocation rule references unused pool {0}")]
    UnusedAllocationRule(String),
    #[error("integer overflow while calculating {0}")]
    Overflow(&'static str),
}

type CategoryKey = (String, CostCategory);
type CategoryAccumulator = (i64, BTreeSet<String>, BTreeSet<String>);

#[derive(Debug, Default)]
struct Totals {
    revenue: i64,
    direct_cost: i64,
    allocated_cost: i64,
}

/// Analyze events and allocate shared costs using deterministic largest
/// remainder rounding. No floating-point arithmetic is used.
pub fn analyze(input: &AnalysisInput) -> Result<AnalysisReport, CostGraphError> {
    let mut event_ids = BTreeSet::new();
    let mut rules = BTreeMap::new();
    let mut used_pools = BTreeSet::new();

    for rule in &input.allocations {
        if rule.pool_id.trim().is_empty() {
            return Err(CostGraphError::EmptyPoolId);
        }
        if rules.contains_key(&rule.pool_id) {
            return Err(CostGraphError::DuplicateAllocationRule(
                rule.pool_id.clone(),
            ));
        }
        if rule.weights.is_empty() {
            return Err(CostGraphError::EmptyWeights(rule.pool_id.clone()));
        }
        let mut operation_ids = BTreeSet::new();
        for weight in &rule.weights {
            if weight.operation_id.trim().is_empty() {
                return Err(CostGraphError::EmptyOperationId(rule.pool_id.clone()));
            }
            if weight.weight == 0 {
                return Err(CostGraphError::ZeroWeight(rule.pool_id.clone()));
            }
            if !operation_ids.insert(weight.operation_id.as_str()) {
                return Err(CostGraphError::DuplicateWeight(
                    rule.pool_id.clone(),
                    weight.operation_id.clone(),
                ));
            }
        }
        rules.insert(rule.pool_id.clone(), rule);
    }

    let mut totals: BTreeMap<(String, String), Totals> = BTreeMap::new();
    let mut attributions: BTreeMap<(String, String), Vec<Attribution>> = BTreeMap::new();
    let mut shared_events: BTreeMap<String, Vec<&Event>> = BTreeMap::new();

    for event in &input.events {
        if event.id.trim().is_empty() {
            return Err(CostGraphError::EmptyEventId);
        }
        if !event_ids.insert(event.id.as_str()) {
            return Err(CostGraphError::DuplicateEventId(event.id.clone()));
        }
        if event.amount_minor <= 0 {
            return Err(CostGraphError::NonPositiveAmount(event.id.clone()));
        }
        if event.currency.len() != 3
            || !event.currency.bytes().all(|byte| byte.is_ascii_uppercase())
        {
            return Err(CostGraphError::InvalidCurrency(event.id.clone()));
        }

        if event.kind == EventKind::Revenue && event.cost_category.is_some() {
            return Err(CostGraphError::RevenueHasCostCategory(event.id.clone()));
        }

        match (&event.operation_id, &event.pool_id) {
            (Some(operation_id), None) if !operation_id.trim().is_empty() => {
                let entry = totals
                    .entry((operation_id.clone(), event.currency.clone()))
                    .or_default();
                match event.kind {
                    EventKind::Revenue => {
                        entry.revenue = checked_add(entry.revenue, event.amount_minor, "revenue")?;
                    }
                    EventKind::Cost => {
                        entry.direct_cost =
                            checked_add(entry.direct_cost, event.amount_minor, "direct cost")?;
                    }
                }
                attributions
                    .entry((operation_id.clone(), event.currency.clone()))
                    .or_default()
                    .push(Attribution {
                        event_id: event.id.clone(),
                        kind: event.kind,
                        source_amount_minor: event.amount_minor,
                        attributed_amount_minor: event.amount_minor,
                        pool_id: None,
                        description: event.description.clone(),
                        cost_category: event.cost_category,
                    });
            }
            (None, Some(pool_id))
                if !pool_id.trim().is_empty() && event.kind == EventKind::Cost =>
            {
                shared_events
                    .entry(pool_id.clone())
                    .or_default()
                    .push(event);
            }
            (None, Some(_)) if event.kind == EventKind::Revenue => {
                return Err(CostGraphError::RevenueMustBeDirect(event.id.clone()));
            }
            _ => return Err(CostGraphError::InvalidTarget(event.id.clone())),
        }
    }

    for (pool_id, events) in &shared_events {
        let rule = rules
            .get(pool_id)
            .ok_or_else(|| CostGraphError::MissingAllocationRule(pool_id.clone()))?;
        used_pools.insert(pool_id.clone());

        for event in events {
            let shares = allocate(event.amount_minor, &rule.weights)?;
            for (operation_id, amount) in shares {
                let entry = totals
                    .entry((operation_id.clone(), event.currency.clone()))
                    .or_default();
                entry.allocated_cost = checked_add(entry.allocated_cost, amount, "allocated cost")?;
                attributions
                    .entry((operation_id.clone(), event.currency.clone()))
                    .or_default()
                    .push(Attribution {
                        event_id: event.id.clone(),
                        kind: EventKind::Cost,
                        source_amount_minor: event.amount_minor,
                        attributed_amount_minor: amount,
                        pool_id: Some(pool_id.clone()),
                        description: event.description.clone(),
                        cost_category: event.cost_category,
                    });
            }
        }
    }

    for pool_id in rules.keys() {
        if !used_pools.contains(pool_id) {
            return Err(CostGraphError::UnusedAllocationRule(pool_id.clone()));
        }
    }

    let mut operations = Vec::with_capacity(totals.len());
    for ((operation_id, currency), value) in totals {
        let total_cost = checked_add(value.direct_cost, value.allocated_cost, "total cost")?;
        let net = value
            .revenue
            .checked_sub(total_cost)
            .ok_or(CostGraphError::Overflow("net result"))?;
        let mut operation_attributions = attributions
            .remove(&(operation_id.clone(), currency.clone()))
            .unwrap_or_default();
        operation_attributions.sort_by(|left, right| left.event_id.cmp(&right.event_id));
        operations.push(OperationReport {
            operation_id,
            currency,
            revenue_minor: value.revenue,
            direct_cost_minor: value.direct_cost,
            allocated_cost_minor: value.allocated_cost,
            total_cost_minor: total_cost,
            net_minor: net,
            net_margin_bps: ratio_bps(net, value.revenue)?,
            cost_to_revenue_bps: ratio_bps(total_cost, value.revenue)?,
            attributions: operation_attributions,
        });
    }

    let mut currency_totals: BTreeMap<String, Totals> = BTreeMap::new();
    let mut currency_operation_counts: BTreeMap<String, usize> = BTreeMap::new();
    for operation in &operations {
        let totals = currency_totals
            .entry(operation.currency.clone())
            .or_default();
        totals.revenue = checked_add(totals.revenue, operation.revenue_minor, "currency revenue")?;
        totals.direct_cost = checked_add(
            totals.direct_cost,
            operation.direct_cost_minor,
            "currency direct cost",
        )?;
        totals.allocated_cost = checked_add(
            totals.allocated_cost,
            operation.allocated_cost_minor,
            "currency allocated cost",
        )?;
        let count = currency_operation_counts
            .entry(operation.currency.clone())
            .or_default();
        *count = count
            .checked_add(1)
            .ok_or(CostGraphError::Overflow("currency operation count"))?;
    }

    let mut currencies = Vec::with_capacity(currency_totals.len());
    for (currency, totals) in currency_totals {
        let total_cost = checked_add(
            totals.direct_cost,
            totals.allocated_cost,
            "currency total cost",
        )?;
        let net = totals
            .revenue
            .checked_sub(total_cost)
            .ok_or(CostGraphError::Overflow("currency net result"))?;
        currencies.push(CurrencySummary {
            operation_count: currency_operation_counts[&currency],
            currency,
            revenue_minor: totals.revenue,
            direct_cost_minor: totals.direct_cost,
            allocated_cost_minor: totals.allocated_cost,
            total_cost_minor: total_cost,
            net_minor: net,
            net_margin_bps: ratio_bps(net, totals.revenue)?,
            cost_to_revenue_bps: ratio_bps(total_cost, totals.revenue)?,
        });
    }

    let mut category_totals: BTreeMap<CategoryKey, CategoryAccumulator> = BTreeMap::new();
    for operation in &operations {
        for attribution in &operation.attributions {
            if attribution.kind != EventKind::Cost || attribution.attributed_amount_minor == 0 {
                continue;
            }
            let category = attribution.cost_category.unwrap_or(CostCategory::Other);
            let entry = category_totals
                .entry((operation.currency.clone(), category))
                .or_insert_with(|| (0, BTreeSet::new(), BTreeSet::new()));
            entry.0 = checked_add(
                entry.0,
                attribution.attributed_amount_minor,
                "category cost",
            )?;
            entry.1.insert(attribution.event_id.clone());
            entry.2.insert(operation.operation_id.clone());
        }
    }
    let cost_categories = category_totals
        .into_iter()
        .map(
            |((currency, category), (attributed_cost_minor, events, operations))| {
                CostCategorySummary {
                    currency,
                    category,
                    attributed_cost_minor,
                    event_count: events.len(),
                    operation_count: operations.len(),
                }
            },
        )
        .collect();

    Ok(AnalysisReport {
        schema_version: 1,
        event_count: input.events.len(),
        operation_count: operations
            .iter()
            .map(|operation| operation.operation_id.as_str())
            .collect::<BTreeSet<_>>()
            .len(),
        operations,
        currencies,
        cost_categories,
    })
}

/// A source event present in the expected ledger but absent from the actual ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingEvent {
    pub expected: Event,
}

/// A source event present in the actual ledger but absent from the expected ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnexpectedEvent {
    pub actual: Event,
}

/// A source event whose stable ID exists in both ledgers but whose data differs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedEvent {
    pub expected: Event,
    pub actual: Event,
}

/// Deterministic event-level reconciliation between two valid ledgers.
/// Allocation rules are deliberately outside this event comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconciliationReport {
    pub schema_version: u32,
    pub matched_event_count: usize,
    pub missing_events: Vec<MissingEvent>,
    pub unexpected_events: Vec<UnexpectedEvent>,
    pub changed_events: Vec<ChangedEvent>,
    pub currency_impacts: Vec<CurrencyImpact>,
}

/// Source-ledger economic totals for one currency on both sides of a reconciliation.
/// Shared costs are counted once at source; allocation rules are not part of this comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrencyImpact {
    pub currency: String,
    pub expected_revenue_minor: i64,
    pub expected_cost_minor: i64,
    pub expected_net_minor: i64,
    pub actual_revenue_minor: i64,
    pub actual_cost_minor: i64,
    pub actual_net_minor: i64,
    /// Actual net minus expected net. Positive means the actual ledger improved.
    pub net_delta_minor: i64,
}

#[derive(Debug, Clone, Default)]
struct LedgerCurrencyTotals {
    revenue: i64,
    cost: i64,
}

/// Compare source events by stable event ID. Both inputs are fully validated
/// by the analysis engine before comparison. Results are sorted by event ID.
pub fn reconcile_events(
    expected: &AnalysisInput,
    actual: &AnalysisInput,
) -> Result<ReconciliationReport, CostGraphError> {
    analyze(expected)?;
    analyze(actual)?;

    let expected_by_id: BTreeMap<&str, &Event> = expected
        .events
        .iter()
        .map(|event| (event.id.as_str(), event))
        .collect();
    let actual_by_id: BTreeMap<&str, &Event> = actual
        .events
        .iter()
        .map(|event| (event.id.as_str(), event))
        .collect();

    let mut missing_events = Vec::new();
    let mut unexpected_events = Vec::new();
    let mut changed_events = Vec::new();
    let mut matched_event_count = 0_usize;

    for (event_id, expected_event) in &expected_by_id {
        match actual_by_id.get(event_id) {
            None => missing_events.push(MissingEvent {
                expected: (*expected_event).clone(),
            }),
            Some(actual_event) => {
                matched_event_count = matched_event_count
                    .checked_add(1)
                    .ok_or(CostGraphError::Overflow("matched event count"))?;
                if *actual_event != *expected_event {
                    changed_events.push(ChangedEvent {
                        expected: (*expected_event).clone(),
                        actual: (*actual_event).clone(),
                    });
                }
            }
        }
    }

    for (event_id, actual_event) in &actual_by_id {
        if !expected_by_id.contains_key(event_id) {
            unexpected_events.push(UnexpectedEvent {
                actual: (*actual_event).clone(),
            });
        }
    }

    let expected_totals = ledger_currency_totals(expected)?;
    let actual_totals = ledger_currency_totals(actual)?;
    let currencies: BTreeSet<String> = expected_totals
        .keys()
        .chain(actual_totals.keys())
        .cloned()
        .collect();
    let mut currency_impacts = Vec::with_capacity(currencies.len());

    for currency in currencies {
        let expected = expected_totals.get(&currency).cloned().unwrap_or_default();
        let actual = actual_totals.get(&currency).cloned().unwrap_or_default();
        let expected_net = expected
            .revenue
            .checked_sub(expected.cost)
            .ok_or(CostGraphError::Overflow("expected reconciliation net"))?;
        let actual_net = actual
            .revenue
            .checked_sub(actual.cost)
            .ok_or(CostGraphError::Overflow("actual reconciliation net"))?;
        let net_delta = actual_net
            .checked_sub(expected_net)
            .ok_or(CostGraphError::Overflow("reconciliation net delta"))?;

        currency_impacts.push(CurrencyImpact {
            currency,
            expected_revenue_minor: expected.revenue,
            expected_cost_minor: expected.cost,
            expected_net_minor: expected_net,
            actual_revenue_minor: actual.revenue,
            actual_cost_minor: actual.cost,
            actual_net_minor: actual_net,
            net_delta_minor: net_delta,
        });
    }

    Ok(ReconciliationReport {
        schema_version: 1,
        matched_event_count,
        missing_events,
        unexpected_events,
        changed_events,
        currency_impacts,
    })
}

fn ledger_currency_totals(
    input: &AnalysisInput,
) -> Result<BTreeMap<String, LedgerCurrencyTotals>, CostGraphError> {
    let mut totals = BTreeMap::<String, LedgerCurrencyTotals>::new();

    for event in &input.events {
        let entry = totals.entry(event.currency.clone()).or_default();
        match event.kind {
            EventKind::Revenue => {
                entry.revenue = checked_add(entry.revenue, event.amount_minor, "ledger revenue")?;
            }
            EventKind::Cost => {
                entry.cost = checked_add(entry.cost, event.amount_minor, "ledger cost")?;
            }
        }
    }

    Ok(totals)
}

/// Calculate a ratio in basis points using a wide intermediate. A zero
/// denominator is represented as None rather than a fabricated percentage.
fn ratio_bps(numerator: i64, denominator: i64) -> Result<Option<i64>, CostGraphError> {
    if denominator == 0 {
        return Ok(None);
    }
    let scaled = i128::from(numerator)
        .checked_mul(10_000)
        .ok_or(CostGraphError::Overflow("basis-point scaling"))?
        / i128::from(denominator);
    let value =
        i64::try_from(scaled).map_err(|_| CostGraphError::Overflow("basis-point conversion"))?;
    Ok(Some(value))
}

fn checked_add(left: i64, right: i64, label: &'static str) -> Result<i64, CostGraphError> {
    left.checked_add(right)
        .ok_or(CostGraphError::Overflow(label))
}

/// Allocate an integer amount proportionally. Remainders are assigned by
/// descending fractional remainder, then ascending operation ID.
fn allocate(
    amount: i64,
    weights: &[AllocationWeight],
) -> Result<Vec<(String, i64)>, CostGraphError> {
    let total_weight = weights.iter().try_fold(0_u128, |sum, item| {
        sum.checked_add(u128::from(item.weight))
            .ok_or(CostGraphError::Overflow("weight total"))
    })?;

    let mut shares = Vec::with_capacity(weights.len());
    let mut assigned = 0_i64;

    for item in weights {
        let numerator = u128::try_from(amount)
            .map_err(|_| CostGraphError::Overflow("allocation amount"))?
            .checked_mul(u128::from(item.weight))
            .ok_or(CostGraphError::Overflow("allocation product"))?;
        let quotient = numerator / total_weight;
        let remainder = numerator % total_weight;
        let base =
            i64::try_from(quotient).map_err(|_| CostGraphError::Overflow("allocation share"))?;
        assigned = checked_add(assigned, base, "allocated amount")?;
        shares.push((item.operation_id.clone(), base, remainder));
    }

    let leftover = amount
        .checked_sub(assigned)
        .ok_or(CostGraphError::Overflow("allocation remainder"))?;
    let leftover =
        usize::try_from(leftover).map_err(|_| CostGraphError::Overflow("allocation remainder"))?;

    let mut priority: Vec<usize> = (0..shares.len()).collect();
    priority.sort_by(|left, right| {
        shares[*right]
            .2
            .cmp(&shares[*left].2)
            .then_with(|| shares[*left].0.cmp(&shares[*right].0))
    });

    for index in priority.into_iter().take(leftover) {
        shares[index].1 = checked_add(shares[index].1, 1, "rounded allocation")?;
    }

    shares.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(shares
        .into_iter()
        .map(|(operation_id, amount, _)| (operation_id, amount))
        .collect())
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn json_input_rejects_unknown_fields_at_every_input_level() {
        let unknown_root = r#"{"events":[],"allocatons":[]}"#;
        assert!(serde_json::from_str::<AnalysisInput>(unknown_root).is_err());

        let unknown_event = r#"{"events":[{"id":"r","kind":"revenue","amount_minor":1,"currency":"USD","operation_id":"op","ammount_minor":9}]}"#;
        assert!(serde_json::from_str::<AnalysisInput>(unknown_event).is_err());

        let unknown_rule = r#"{"events":[{"id":"c","kind":"cost","amount_minor":1,"currency":"USD","pool_id":"p"}],"allocations":[{"pool_id":"p","weights":[{"operation_id":"op","weight":1,"percentage":100}]}]}"#;
        assert!(serde_json::from_str::<AnalysisInput>(unknown_rule).is_err());

        let unknown_weight = r#"{"events":[{"id":"c","kind":"cost","amount_minor":1,"currency":"USD","pool_id":"p"}],"allocations":[{"pool_id":"p","weights":[{"operation_id":"op","weight":1}],"strategy":"equal"}]}"#;
        assert!(serde_json::from_str::<AnalysisInput>(unknown_weight).is_err());
    }
    #[test]
    fn largest_remainder_is_exact_and_deterministic() {
        let weights = vec![
            AllocationWeight {
                operation_id: "b".into(),
                weight: 1,
            },
            AllocationWeight {
                operation_id: "a".into(),
                weight: 1,
            },
            AllocationWeight {
                operation_id: "c".into(),
                weight: 1,
            },
        ];
        let first = allocate(10, &weights).unwrap();
        let second = allocate(10, &weights).unwrap();
        assert_eq!(first, second);
        assert_eq!(
            first,
            vec![("a".into(), 4), ("b".into(), 3), ("c".into(), 3)]
        );
        assert_eq!(first.iter().map(|(_, amount)| amount).sum::<i64>(), 10);
    }

    #[test]
    fn cost_categories_roll_up_direct_and_allocated_expenses() {
        let input: AnalysisInput = serde_json::from_str(
            r#"{
                "events": [
                    {"id":"rev-a","kind":"revenue","amount_minor":10000,"currency":"USD","operation_id":"A"},
                    {"id":"fee-a","kind":"cost","amount_minor":300,"currency":"USD","operation_id":"A","cost_category":"exchange_fee"},
                    {"id":"shared-gas","kind":"cost","amount_minor":101,"currency":"USD","pool_id":"gas","cost_category":"network_fee"}
                ],
                "allocations": [
                    {"pool_id":"gas","weights":[{"operation_id":"A","weight":1},{"operation_id":"B","weight":1}]}
                ]
            }"#,
        )
        .unwrap();

        let report = analyze(&input).unwrap();
        assert_eq!(report.cost_categories.len(), 2);
        assert_eq!(
            report.cost_categories[0].category,
            CostCategory::ExchangeFee
        );
        assert_eq!(report.cost_categories[0].attributed_cost_minor, 300);
        assert_eq!(report.cost_categories[0].event_count, 1);
        assert_eq!(report.cost_categories[0].operation_count, 1);
        assert_eq!(report.cost_categories[1].category, CostCategory::NetworkFee);
        assert_eq!(report.cost_categories[1].attributed_cost_minor, 101);
        assert_eq!(report.cost_categories[1].event_count, 1);
        assert_eq!(report.cost_categories[1].operation_count, 2);
    }

    #[test]
    fn revenue_cannot_be_assigned_a_cost_category() {
        let input: AnalysisInput = serde_json::from_str(
            r#"{"events":[{"id":"rev","kind":"revenue","amount_minor":100,"currency":"USD","operation_id":"A","cost_category":"slippage"}]}"#,
        )
        .unwrap();
        assert_eq!(
            analyze(&input),
            Err(CostGraphError::RevenueHasCostCategory("rev".into()))
        );
    }

    #[test]
    fn allocation_conserves_every_minor_unit_across_weight_sets() {
        let weight_sets = [
            vec![1_u64],
            vec![1, 1],
            vec![1, 2, 3],
            vec![7, 11, 13, 17],
            vec![u32::MAX as u64, 1, 9],
        ];

        for weights in weight_sets {
            let rules: Vec<_> = weights
                .iter()
                .enumerate()
                .map(|(index, weight)| AllocationWeight {
                    operation_id: format!("operation-{index:02}"),
                    weight: *weight,
                })
                .collect();

            for amount in 1..=512_i64 {
                let shares = allocate(amount, &rules).unwrap();
                assert_eq!(
                    shares.iter().map(|(_, share)| *share).sum::<i64>(),
                    amount,
                    "allocation did not conserve amount {amount} for weights {weights:?}"
                );
                assert!(shares.iter().all(|(_, share)| *share >= 0));
                assert!(shares.iter().all(|(_, share)| *share <= amount));
            }
        }
    }

    #[test]
    fn allocation_is_independent_of_input_order() {
        let a = AllocationWeight {
            operation_id: "a".into(),
            weight: 7,
        };
        let b = AllocationWeight {
            operation_id: "b".into(),
            weight: 3,
        };
        assert_eq!(
            allocate(101, &[a.clone(), b.clone()]).unwrap(),
            allocate(101, &[b, a]).unwrap()
        );
    }
}

#[cfg(test)]
mod reconciliation_tests {
    use super::*;

    fn event(id: &str, amount_minor: i64) -> Event {
        Event {
            id: id.into(),
            kind: EventKind::Revenue,
            amount_minor,
            currency: "USD".into(),
            operation_id: Some("operation-1".into()),
            pool_id: None,
            description: None,
            cost_category: None,
        }
    }

    #[test]
    fn matched_count_includes_changed_events_with_the_same_stable_id() {
        let expected = AnalysisInput {
            events: vec![event("changed", 100), event("missing", 50)],
            allocations: vec![],
        };
        let actual = AnalysisInput {
            events: vec![event("changed", 125), event("unexpected", 75)],
            allocations: vec![],
        };

        let report = reconcile_events(&expected, &actual).unwrap();

        assert_eq!(report.matched_event_count, 1);
        assert_eq!(report.changed_events.len(), 1);
        assert_eq!(report.changed_events[0].expected.id, "changed");
        assert_eq!(report.changed_events[0].actual.amount_minor, 125);
        assert_eq!(report.missing_events.len(), 1);
        assert_eq!(report.missing_events[0].expected.id, "missing");
        assert_eq!(report.unexpected_events.len(), 1);
        assert_eq!(report.unexpected_events[0].actual.id, "unexpected");
    }
}
