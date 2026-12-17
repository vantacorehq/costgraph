//! Explicit, auditable foreign-exchange normalization.
//!
//! Rates are rational target-minor-units per source-minor-unit. No floating
//! point, implicit triangulation, or network rate lookup is performed.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{analyze, AnalysisInput, CostGraphError};

/// An explicit direct conversion rate into a reporting currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxRate {
    pub rate_id: String,
    pub from_currency: String,
    pub to_currency: String,
    pub numerator: u64,
    pub denominator: u64,
}

/// Provenance for one converted source event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxConversionRecord {
    pub event_id: String,
    pub rate_id: String,
    pub source_currency: String,
    pub target_currency: String,
    pub source_amount_minor: i64,
    pub converted_amount_minor: i64,
    pub numerator: u64,
    pub denominator: u64,
}

/// Converted ledger plus a record for every event whose currency changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxConversionResult {
    pub reporting_currency: String,
    pub input: AnalysisInput,
    pub conversions: Vec<FxConversionRecord>,
}

/// FX policy or conversion failure.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum FxConversionError {
    #[error("invalid reporting currency code")]
    InvalidReportingCurrency,
    #[error("invalid currency code in FX rate {0}")]
    InvalidRateCurrency(String),
    #[error("FX rate ID must not be empty")]
    EmptyRateId,
    #[error("duplicate FX rate ID: {0}")]
    DuplicateRateId(String),
    #[error("duplicate FX rate for source currency {0}")]
    DuplicateSourceCurrency(String),
    #[error("FX rate {0} must target the reporting currency directly")]
    WrongRateTarget(String),
    #[error("FX rate {0} must have positive numerator and denominator")]
    NonPositiveRate(String),
    #[error("FX rate {0} cannot convert a currency to itself")]
    IdentityRate(String),
    #[error("missing direct FX rate from {0}")]
    MissingRate(String),
    #[error("unused FX rate: {0}")]
    UnusedRate(String),
    #[error("event {0} rounds to zero in the reporting currency")]
    RoundsToZero(String),
    #[error("converted amount overflows for event {0}")]
    AmountOverflow(String),
    #[error(transparent)]
    InvalidLedger(#[from] CostGraphError),
}

/// Convert every event to one reporting currency using explicit direct rates.
///
/// Rates express target minor units per source minor unit. For example, if one
/// EUR minor unit is worth 1.08 USD minor units, use numerator 108 and
/// denominator 100. Half-way values round away from zero. A rate is required
/// for every non-reporting currency present in the ledger; unused rates are
/// rejected. The input and converted ledgers are both fully validated.
pub fn convert_input_to_currency(
    input: &AnalysisInput,
    reporting_currency: &str,
    rates: &[FxRate],
) -> Result<FxConversionResult, FxConversionError> {
    if !valid_currency(reporting_currency) {
        return Err(FxConversionError::InvalidReportingCurrency);
    }
    analyze(input)?;

    let mut by_source = BTreeMap::<String, &FxRate>::new();
    let mut rate_ids = BTreeSet::new();
    for rate in rates {
        if rate.rate_id.trim().is_empty() {
            return Err(FxConversionError::EmptyRateId);
        }
        if !rate_ids.insert(rate.rate_id.as_str()) {
            return Err(FxConversionError::DuplicateRateId(rate.rate_id.clone()));
        }
        if !valid_currency(&rate.from_currency) || !valid_currency(&rate.to_currency) {
            return Err(FxConversionError::InvalidRateCurrency(rate.rate_id.clone()));
        }
        if rate.from_currency == rate.to_currency {
            return Err(FxConversionError::IdentityRate(rate.rate_id.clone()));
        }
        if rate.to_currency != reporting_currency {
            return Err(FxConversionError::WrongRateTarget(rate.rate_id.clone()));
        }
        if rate.numerator == 0 || rate.denominator == 0 {
            return Err(FxConversionError::NonPositiveRate(rate.rate_id.clone()));
        }
        if by_source.insert(rate.from_currency.clone(), rate).is_some() {
            return Err(FxConversionError::DuplicateSourceCurrency(
                rate.from_currency.clone(),
            ));
        }
    }

    let mut converted = input.clone();
    let mut used_rates = BTreeSet::new();
    let mut conversions = Vec::new();

    for event in &mut converted.events {
        if event.currency == reporting_currency {
            continue;
        }
        let source_currency = event.currency.clone();
        let rate = by_source
            .get(&source_currency)
            .copied()
            .ok_or_else(|| FxConversionError::MissingRate(source_currency.clone()))?;
        let amount = i128::from(event.amount_minor) * i128::from(rate.numerator);
        let denominator = i128::from(rate.denominator);
        let quotient = amount / denominator;
        let remainder = amount % denominator;
        let rounded = if remainder.abs() * 2 >= denominator {
            quotient + amount.signum()
        } else {
            quotient
        };
        let converted_amount = i64::try_from(rounded)
            .map_err(|_| FxConversionError::AmountOverflow(event.id.clone()))?;
        if converted_amount == 0 {
            return Err(FxConversionError::RoundsToZero(event.id.clone()));
        }

        conversions.push(FxConversionRecord {
            event_id: event.id.clone(),
            rate_id: rate.rate_id.clone(),
            source_currency,
            target_currency: reporting_currency.to_owned(),
            source_amount_minor: event.amount_minor,
            converted_amount_minor: converted_amount,
            numerator: rate.numerator,
            denominator: rate.denominator,
        });
        used_rates.insert(rate.rate_id.as_str());
        event.amount_minor = converted_amount;
        event.currency = reporting_currency.to_owned();
    }

    for rate in rates {
        if !used_rates.contains(rate.rate_id.as_str()) {
            return Err(FxConversionError::UnusedRate(rate.rate_id.clone()));
        }
    }

    conversions.sort_by(|left, right| left.event_id.cmp(&right.event_id));
    analyze(&converted)?;

    Ok(FxConversionResult {
        reporting_currency: reporting_currency.to_owned(),
        input: converted,
        conversions,
    })
}

fn valid_currency(currency: &str) -> bool {
    currency.len() == 3 && currency.bytes().all(|byte| byte.is_ascii_uppercase())
}
