//! Normalized execution-fill adapter for trade economics.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{AnalysisInput, CostCategory, Event, EventKind};

/// Direction of an executed trade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FillSide {
    Buy,
    Sell,
}

/// One normalized execution fill. Amounts are integer minor units.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TradeFill {
    pub id: String,
    pub operation_id: String,
    pub side: FillSide,
    pub notional_minor: i64,
    pub currency: String,
    #[serde(default)]
    pub fee_minor: Option<i64>,
    #[serde(default)]
    pub fee_currency: Option<String>,
    #[serde(default)]
    pub order_id: Option<String>,
}

/// Validation failure while converting normalized fills into ledger events.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum FillImportError {
    #[error("fill ID must not be empty")]
    EmptyFillId,
    #[error("duplicate fill ID: {0}")]
    DuplicateFillId(String),
    #[error("fill {0} has an empty operation ID")]
    EmptyOperationId(String),
    #[error("fill {0} has a non-positive notional")]
    NonPositiveNotional(String),
    #[error("fill {0} has an invalid currency code")]
    InvalidCurrency(String),
    #[error("fill {0} has a negative fee")]
    NegativeFee(String),
    #[error("fill {0} specifies a fee currency without a fee amount")]
    FeeCurrencyWithoutFee(String),
    #[error("fill {0} has an invalid fee currency")]
    InvalidFeeCurrency(String),
    #[error("fill {0} has an empty order ID")]
    EmptyOrderId(String),
}

/// Convert normalized fills into auditable revenue and cost events.
///
/// Buy notional is a cost; sell notional is revenue. A positive fee becomes a
/// separate exchange-fee cost event. A zero fee is valid and creates no event.
/// When fee_currency is omitted, the fee is denominated in the fill's quote
/// currency. Callers provide notional in minor units; this adapter does not
/// infer prices or quantities.
pub fn fills_to_input(fills: &[TradeFill]) -> Result<AnalysisInput, FillImportError> {
    let mut ids = BTreeSet::new();
    let mut events = Vec::with_capacity(fills.len().saturating_mul(2));
    let mut ordered_fills: Vec<&TradeFill> = fills.iter().collect();
    ordered_fills.sort_by(|left, right| left.id.cmp(&right.id));

    for fill in ordered_fills {
        if fill.id.trim().is_empty() {
            return Err(FillImportError::EmptyFillId);
        }
        if !ids.insert(fill.id.as_str()) {
            return Err(FillImportError::DuplicateFillId(fill.id.clone()));
        }
        if fill.operation_id.trim().is_empty() {
            return Err(FillImportError::EmptyOperationId(fill.id.clone()));
        }
        if fill.notional_minor <= 0 {
            return Err(FillImportError::NonPositiveNotional(fill.id.clone()));
        }
        if !valid_currency(&fill.currency) {
            return Err(FillImportError::InvalidCurrency(fill.id.clone()));
        }
        if fill
            .order_id
            .as_ref()
            .is_some_and(|id| id.trim().is_empty())
        {
            return Err(FillImportError::EmptyOrderId(fill.id.clone()));
        }
        if fill.fee_minor.is_none() && fill.fee_currency.is_some() {
            return Err(FillImportError::FeeCurrencyWithoutFee(fill.id.clone()));
        }
        if let Some(fee) = fill.fee_minor {
            if fee < 0 {
                return Err(FillImportError::NegativeFee(fill.id.clone()));
            }
            if fill
                .fee_currency
                .as_ref()
                .is_some_and(|currency| !valid_currency(currency))
            {
                return Err(FillImportError::InvalidFeeCurrency(fill.id.clone()));
            }
        }

        let (kind, side) = match fill.side {
            FillSide::Buy => (EventKind::Cost, "buy"),
            FillSide::Sell => (EventKind::Revenue, "sell"),
        };
        let order = fill
            .order_id
            .as_deref()
            .map_or_else(String::new, |id| format!(", order {id}"));
        let description = format!("{side} fill {}{order}", fill.id);

        events.push(Event {
            id: format!("fill:{}:notional", fill.id),
            kind,
            amount_minor: fill.notional_minor,
            currency: fill.currency.clone(),
            operation_id: Some(fill.operation_id.clone()),
            pool_id: None,
            description: Some(description.clone()),
            cost_category: None,
        });

        if let Some(fee) = fill.fee_minor.filter(|fee| *fee > 0) {
            events.push(Event {
                id: format!("fill:{}:fee", fill.id),
                kind: EventKind::Cost,
                amount_minor: fee,
                currency: fill
                    .fee_currency
                    .as_deref()
                    .unwrap_or(&fill.currency)
                    .to_owned(),
                operation_id: Some(fill.operation_id.clone()),
                pool_id: None,
                description: Some(format!("exchange fee for {description}")),
                cost_category: Some(CostCategory::ExchangeFee),
            });
        }
    }

    Ok(AnalysisInput {
        events,
        allocations: Vec::new(),
    })
}

fn valid_currency(currency: &str) -> bool {
    currency.len() == 3 && currency.bytes().all(|byte| byte.is_ascii_uppercase())
}
