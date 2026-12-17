use costgraph::{
    analyze, convert_input_to_currency, AllocationRule, AllocationWeight, AnalysisInput, Event,
    EventKind, FxConversionError, FxRate,
};

fn direct(id: &str, kind: EventKind, amount: i64, currency: &str) -> Event {
    Event {
        id: id.into(),
        kind,
        amount_minor: amount,
        currency: currency.into(),
        operation_id: Some("op".into()),
        pool_id: None,
        description: Some("source record".into()),
        cost_category: None,
    }
}

fn shared(id: &str, amount: i64, currency: &str) -> Event {
    Event {
        id: id.into(),
        kind: EventKind::Cost,
        amount_minor: amount,
        currency: currency.into(),
        operation_id: None,
        pool_id: Some("infra".into()),
        description: Some("shared source record".into()),
        cost_category: None,
    }
}

fn rate(id: &str, from: &str, to: &str, numerator: u64, denominator: u64) -> FxRate {
    FxRate {
        rate_id: id.into(),
        from_currency: from.into(),
        to_currency: to.into(),
        numerator,
        denominator,
    }
}

#[test]
fn converts_multiple_currencies_with_exact_rational_rounding_and_provenance() {
    let input = AnalysisInput {
        events: vec![
            direct("usd-revenue", EventKind::Revenue, 10_000, "USD"),
            direct("eur-cost", EventKind::Cost, 101, "EUR"),
            direct("gbp-cost", EventKind::Cost, 50, "GBP"),
        ],
        allocations: vec![],
    };
    let result = convert_input_to_currency(
        &input,
        "USD",
        &[
            rate("eur-usd", "EUR", "USD", 3, 2),
            rate("gbp-usd", "GBP", "USD", 2, 1),
        ],
    )
    .unwrap();

    assert_eq!(result.reporting_currency, "USD");
    assert_eq!(result.input.events[0].amount_minor, 10_000);
    assert_eq!(result.input.events[0].currency, "USD");
    assert_eq!(result.input.events[1].amount_minor, 152);
    assert_eq!(result.input.events[2].amount_minor, 100);
    assert_eq!(result.conversions.len(), 2);
    assert_eq!(result.conversions[0].event_id, "eur-cost");
    assert_eq!(result.conversions[0].source_amount_minor, 101);
    assert_eq!(result.conversions[0].converted_amount_minor, 152);
    assert_eq!(result.conversions[0].rate_id, "eur-usd");
    assert_eq!(result.conversions[1].event_id, "gbp-cost");
    assert_eq!(input.events[1].currency, "EUR");
    assert_eq!(input.events[1].amount_minor, 101);

    let report = analyze(&result.input).unwrap();
    assert_eq!(report.currencies.len(), 1);
    assert_eq!(report.currencies[0].currency, "USD");
    assert_eq!(report.currencies[0].revenue_minor, 10_000);
    assert_eq!(report.currencies[0].total_cost_minor, 252);
    assert_eq!(report.currencies[0].net_minor, 9_748);
}

#[test]
fn converts_shared_cost_before_exact_allocation() {
    let input = AnalysisInput {
        events: vec![shared("shared-eur", 101, "EUR")],
        allocations: vec![AllocationRule {
            pool_id: "infra".into(),
            weights: vec![
                AllocationWeight {
                    operation_id: "A".into(),
                    weight: 1,
                },
                AllocationWeight {
                    operation_id: "B".into(),
                    weight: 1,
                },
            ],
        }],
    };
    let converted =
        convert_input_to_currency(&input, "USD", &[rate("eur-usd", "EUR", "USD", 3, 2)]).unwrap();
    let report = analyze(&converted.input).unwrap();
    let allocated: i64 = report
        .operations
        .iter()
        .map(|operation| operation.allocated_cost_minor)
        .sum();
    assert_eq!(allocated, 152);
}

#[test]
fn rejects_missing_rates_and_unused_rates() {
    let input = AnalysisInput {
        events: vec![direct("eur", EventKind::Revenue, 100, "EUR")],
        allocations: vec![],
    };
    assert_eq!(
        convert_input_to_currency(&input, "USD", &[]).unwrap_err(),
        FxConversionError::MissingRate("EUR".into())
    );
    assert_eq!(
        convert_input_to_currency(&input, "USD", &[rate("unused", "GBP", "USD", 1, 1)])
            .unwrap_err(),
        FxConversionError::MissingRate("EUR".into())
    );
    let usd_only = AnalysisInput {
        events: vec![direct("usd", EventKind::Revenue, 100, "USD")],
        allocations: vec![],
    };
    assert_eq!(
        convert_input_to_currency(&usd_only, "USD", &[rate("unused", "EUR", "USD", 1, 1)])
            .unwrap_err(),
        FxConversionError::UnusedRate("unused".into())
    );
}

#[test]
fn rejects_duplicate_rates_and_non_direct_targets() {
    let input = AnalysisInput {
        events: vec![direct("eur", EventKind::Revenue, 100, "EUR")],
        allocations: vec![],
    };
    assert_eq!(
        convert_input_to_currency(
            &input,
            "USD",
            &[
                rate("one", "EUR", "USD", 1, 1),
                rate("two", "EUR", "USD", 2, 1),
            ],
        )
        .unwrap_err(),
        FxConversionError::DuplicateSourceCurrency("EUR".into())
    );
    assert_eq!(
        convert_input_to_currency(&input, "USD", &[rate("eur-gbp", "EUR", "GBP", 1, 1)])
            .unwrap_err(),
        FxConversionError::WrongRateTarget("eur-gbp".into())
    );
}

#[test]
fn rounds_positive_and_negative_halfway_fx_values_away_from_zero() {
    let input = AnalysisInput {
        events: vec![
            direct("positive-half", EventKind::Revenue, 5, "EUR"),
            direct("negative-half", EventKind::Cost, -5, "EUR"),
            direct("negative-below-half", EventKind::Cost, -4, "EUR"),
        ],
        allocations: vec![],
    };
    let converted = convert_input_to_currency(
        &input,
        "USD",
        &[rate("eur-usd", "EUR", "USD", 1, 2)],
    )
    .unwrap();

    let amounts: std::collections::BTreeMap<_, _> = converted
        .input
        .events
        .iter()
        .map(|event| (event.id.as_str(), event.amount_minor))
        .collect();
    assert_eq!(amounts["positive-half"], 3);
    assert_eq!(amounts["negative-half"], -3);
    assert_eq!(amounts["negative-below-half"], -2);
}

#[test]
fn rejects_zero_rounding_and_overflow() {
    let small = AnalysisInput {
        events: vec![direct("tiny", EventKind::Cost, 1, "EUR")],
        allocations: vec![],
    };
    assert_eq!(
        convert_input_to_currency(&small, "USD", &[rate("tiny-rate", "EUR", "USD", 1, 10)])
            .unwrap_err(),
        FxConversionError::RoundsToZero("tiny".into())
    );

    let large = AnalysisInput {
        events: vec![direct("large", EventKind::Revenue, i64::MAX, "EUR")],
        allocations: vec![],
    };
    assert_eq!(
        convert_input_to_currency(
            &large,
            "USD",
            &[rate("large-rate", "EUR", "USD", u64::MAX, 1)],
        )
        .unwrap_err(),
        FxConversionError::AmountOverflow("large".into())
    );
}

#[test]
fn rejects_invalid_currency_rate_id_and_zero_ratio() {
    let input = AnalysisInput {
        events: vec![direct("eur", EventKind::Revenue, 100, "EUR")],
        allocations: vec![],
    };
    assert_eq!(
        convert_input_to_currency(&input, "usd", &[rate("eur-usd", "EUR", "USD", 1, 1)])
            .unwrap_err(),
        FxConversionError::InvalidReportingCurrency
    );
    assert_eq!(
        convert_input_to_currency(&input, "USD", &[rate("", "EUR", "USD", 1, 1)]).unwrap_err(),
        FxConversionError::EmptyRateId
    );
    assert_eq!(
        convert_input_to_currency(&input, "USD", &[rate("zero", "EUR", "USD", 0, 1)]).unwrap_err(),
        FxConversionError::NonPositiveRate("zero".into())
    );
}

#[test]
fn rejects_whitespace_only_fx_rate_ids() {
    let input = AnalysisInput {
        events: vec![direct("eur", EventKind::Revenue, 100, "EUR")],
        allocations: vec![],
    };
    assert_eq!(
        convert_input_to_currency(&input, "USD", &[rate("  ", "EUR", "USD", 1, 1)]).unwrap_err(),
        FxConversionError::EmptyRateId
    );
}
