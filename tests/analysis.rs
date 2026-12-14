use costgraph::{
    analyze, reconcile_events, AllocationRule, AllocationWeight, AnalysisInput, Event, EventKind,
};

fn event(
    id: &str,
    kind: EventKind,
    amount_minor: i64,
    operation_id: Option<&str>,
    pool_id: Option<&str>,
) -> Event {
    Event {
        id: id.into(),
        kind,
        amount_minor,
        currency: "USD".into(),
        operation_id: operation_id.map(str::to_owned),
        pool_id: pool_id.map(str::to_owned),
        description: None,
        cost_category: None,
    }
}

#[test]
fn attributes_direct_and_shared_costs_exactly() {
    let input = AnalysisInput {
        events: vec![
            event("rev-a", EventKind::Revenue, 10_000, Some("A"), None),
            event("cost-a", EventKind::Cost, 1_000, Some("A"), None),
            event("rev-b", EventKind::Revenue, 8_000, Some("B"), None),
            event("shared", EventKind::Cost, 1_001, None, Some("overhead")),
        ],
        allocations: vec![AllocationRule {
            pool_id: "overhead".into(),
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

    let report = analyze(&input).unwrap();
    assert_eq!(report.operation_count, 2);
    assert_eq!(report.operations[0].operation_id, "A");
    assert_eq!(report.operations[0].direct_cost_minor, 1_000);
    assert_eq!(report.operations[0].allocated_cost_minor, 501);
    assert_eq!(report.operations[0].net_minor, 8_499);
    assert_eq!(report.operations[0].attributions.len(), 3);
    let shared_trace = report.operations[0]
        .attributions
        .iter()
        .find(|item| item.event_id == "shared")
        .unwrap();
    assert_eq!(shared_trace.source_amount_minor, 1_001);
    assert_eq!(shared_trace.attributed_amount_minor, 501);
    assert_eq!(shared_trace.pool_id.as_deref(), Some("overhead"));
    assert_eq!(report.operations[1].allocated_cost_minor, 500);
    assert_eq!(report.operations[1].net_minor, 7_500);
    assert_eq!(
        report
            .operations
            .iter()
            .map(|item| item.allocated_cost_minor)
            .sum::<i64>(),
        1_001
    );
    assert_eq!(report.operations[0].net_margin_bps, Some(8_499));
    assert_eq!(report.operations[0].cost_to_revenue_bps, Some(1_501));
    assert_eq!(report.currencies.len(), 1);
    assert_eq!(report.currencies[0].currency, "USD");
    assert_eq!(report.currencies[0].operation_count, 2);
    assert_eq!(report.currencies[0].revenue_minor, 18_000);
    assert_eq!(report.currencies[0].total_cost_minor, 2_001);
    assert_eq!(report.currencies[0].net_minor, 15_999);
    assert_eq!(report.currencies[0].net_margin_bps, Some(8_888));
}

#[test]
fn rejects_duplicate_event_ids() {
    let input = AnalysisInput {
        events: vec![
            event("same", EventKind::Revenue, 100, Some("A"), None),
            event("same", EventKind::Cost, 20, Some("A"), None),
        ],
        allocations: vec![],
    };
    assert!(analyze(&input).is_err());
}

#[test]
fn rejects_missing_shared_cost_rule() {
    let input = AnalysisInput {
        events: vec![event("shared", EventKind::Cost, 100, None, Some("rent"))],
        allocations: vec![],
    };
    assert!(analyze(&input).is_err());
}

#[test]
fn rejects_ambiguous_event_target() {
    let input = AnalysisInput {
        events: vec![event("bad", EventKind::Cost, 100, Some("A"), Some("pool"))],
        allocations: vec![],
    };
    assert!(analyze(&input).is_err());
}

#[test]
fn global_operation_count_deduplicates_operations_across_currencies() {
    let mut eur = event("eur-revenue", EventKind::Revenue, 500, Some("A"), None);
    eur.currency = "EUR".into();
    let input = AnalysisInput {
        events: vec![
            event("usd-revenue", EventKind::Revenue, 700, Some("A"), None),
            eur,
            event("other-op", EventKind::Revenue, 900, Some("B"), None),
        ],
        allocations: vec![],
    };

    let report = analyze(&input).unwrap();
    assert_eq!(report.operation_count, 2);
    assert_eq!(report.operations.len(), 3);
    assert_eq!(report.currencies[0].operation_count, 1);
    assert_eq!(report.currencies[1].operation_count, 2);
}
#[test]
fn keeps_currencies_separate_without_implicit_fx() {
    let mut eur = event("eur-revenue", EventKind::Revenue, 500, Some("A"), None);
    eur.currency = "EUR".into();
    let input = AnalysisInput {
        events: vec![
            event("usd-revenue", EventKind::Revenue, 700, Some("A"), None),
            eur,
        ],
        allocations: vec![],
    };
    let report = analyze(&input).unwrap();
    assert_eq!(report.operations.len(), 2);
    assert_eq!(report.operations[0].currency, "EUR");
    assert_eq!(report.operations[1].currency, "USD");
}

#[test]
fn shared_allocations_conserve_every_minor_unit() {
    let weights = vec![
        AllocationWeight {
            operation_id: "A".into(),
            weight: 7,
        },
        AllocationWeight {
            operation_id: "B".into(),
            weight: 3,
        },
        AllocationWeight {
            operation_id: "C".into(),
            weight: 11,
        },
    ];

    for amount in 1..=250 {
        let input = AnalysisInput {
            events: vec![event("shared", EventKind::Cost, amount, None, Some("pool"))],
            allocations: vec![AllocationRule {
                pool_id: "pool".into(),
                weights: weights.clone(),
            }],
        };
        let report = analyze(&input).unwrap();
        let allocated = report
            .operations
            .iter()
            .map(|operation| operation.allocated_cost_minor)
            .sum::<i64>();
        assert_eq!(allocated, amount, "amount {amount}");
    }
}

#[test]
fn rejects_direct_cost_overflow() {
    let input = AnalysisInput {
        events: vec![
            event("large", EventKind::Cost, i64::MAX, Some("A"), None),
            event("overflow", EventKind::Cost, 1, Some("A"), None),
        ],
        allocations: vec![],
    };
    assert!(analyze(&input).is_err());
}

#[test]
fn rejects_non_iso_currency_codes() {
    let mut invalid = event("bad-currency", EventKind::Revenue, 100, Some("A"), None);
    invalid.currency = "usd".into();
    let input = AnalysisInput {
        events: vec![invalid],
        allocations: vec![],
    };
    assert!(analyze(&input).is_err());
}

#[test]
fn zero_revenue_has_no_percentage_metrics() {
    let input = AnalysisInput {
        events: vec![event("cost", EventKind::Cost, 125, Some("operation"), None)],
        allocations: vec![],
    };
    let report = analyze(&input).unwrap();
    let operation = &report.operations[0];
    assert_eq!(operation.net_minor, -125);
    assert_eq!(operation.net_margin_bps, None);
    assert_eq!(operation.cost_to_revenue_bps, None);
    assert_eq!(report.currencies[0].net_margin_bps, None);
    assert_eq!(report.currencies[0].cost_to_revenue_bps, None);
}

#[test]
fn currency_rollups_never_mix_different_currencies() {
    let mut eur_cost = event("eur-cost", EventKind::Cost, 300, Some("A"), None);
    eur_cost.currency = "EUR".into();
    let input = AnalysisInput {
        events: vec![
            event("usd-revenue", EventKind::Revenue, 1_000, Some("A"), None),
            eur_cost,
        ],
        allocations: vec![],
    };
    let report = analyze(&input).unwrap();
    assert_eq!(report.currencies.len(), 2);
    assert_eq!(report.currencies[0].currency, "EUR");
    assert_eq!(report.currencies[0].net_minor, -300);
    assert_eq!(report.currencies[1].currency, "USD");
    assert_eq!(report.currencies[1].net_minor, 1_000);
}

#[test]
fn reconciles_missing_unexpected_and_changed_events() {
    let expected = AnalysisInput {
        events: vec![
            event("same", EventKind::Revenue, 100, Some("A"), None),
            event("missing", EventKind::Cost, 20, Some("A"), None),
            event("changed", EventKind::Cost, 30, Some("A"), None),
        ],
        allocations: vec![],
    };
    let actual = AnalysisInput {
        events: vec![
            event("same", EventKind::Revenue, 100, Some("A"), None),
            event("changed", EventKind::Cost, 35, Some("A"), None),
            event("new", EventKind::Cost, 10, Some("B"), None),
        ],
        allocations: vec![],
    };

    let report = reconcile_events(&expected, &actual).unwrap();
    assert_eq!(report.matched_event_count, 1);
    assert_eq!(report.missing_events.len(), 1);
    assert_eq!(report.missing_events[0].expected.id, "missing");
    assert_eq!(report.unexpected_events.len(), 1);
    assert_eq!(report.unexpected_events[0].actual.id, "new");
    assert_eq!(report.changed_events.len(), 1);
    assert_eq!(report.changed_events[0].expected.amount_minor, 30);
    assert_eq!(report.changed_events[0].actual.amount_minor, 35);
}

#[test]
fn reconciliation_is_independent_of_input_order() {
    let first = AnalysisInput {
        events: vec![
            event("a", EventKind::Revenue, 100, Some("A"), None),
            event("b", EventKind::Cost, 10, Some("A"), None),
        ],
        allocations: vec![],
    };
    let second = AnalysisInput {
        events: vec![
            event("b", EventKind::Cost, 10, Some("A"), None),
            event("a", EventKind::Revenue, 100, Some("A"), None),
        ],
        allocations: vec![],
    };
    let report = reconcile_events(&first, &second).unwrap();
    assert_eq!(report.matched_event_count, 2);
    assert!(report.missing_events.is_empty());
    assert!(report.unexpected_events.is_empty());
    assert!(report.changed_events.is_empty());
}

#[test]
fn reconciliation_rejects_invalid_ledgers() {
    let valid = AnalysisInput {
        events: vec![event("a", EventKind::Revenue, 100, Some("A"), None)],
        allocations: vec![],
    };
    let invalid = AnalysisInput {
        events: vec![
            event("duplicate", EventKind::Revenue, 100, Some("A"), None),
            event("duplicate", EventKind::Revenue, 200, Some("A"), None),
        ],
        allocations: vec![],
    };
    assert!(reconcile_events(&valid, &invalid).is_err());
}

#[test]
fn reconciliation_reports_currency_level_economic_impact() {
    let mut expected_eur = event("eur-cost", EventKind::Cost, 25, Some("A"), None);
    expected_eur.currency = "EUR".into();
    let expected = AnalysisInput {
        events: vec![
            event("revenue", EventKind::Revenue, 1_000, Some("A"), None),
            event("direct-fee", EventKind::Cost, 100, Some("A"), None),
            event("shared-fee", EventKind::Cost, 40, None, Some("overhead")),
            expected_eur,
        ],
        allocations: vec![AllocationRule {
            pool_id: "overhead".into(),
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
    let actual = AnalysisInput {
        events: vec![
            event("revenue", EventKind::Revenue, 1_200, Some("A"), None),
            event("direct-fee", EventKind::Cost, 120, Some("A"), None),
            event("shared-fee", EventKind::Cost, 60, None, Some("overhead")),
        ],
        allocations: expected.allocations.clone(),
    };

    let report = reconcile_events(&expected, &actual).unwrap();
    assert_eq!(report.currency_impacts.len(), 2);

    let usd = &report.currency_impacts[1];
    assert_eq!(usd.currency, "USD");
    assert_eq!(usd.expected_revenue_minor, 1_000);
    assert_eq!(usd.expected_cost_minor, 140);
    assert_eq!(usd.expected_net_minor, 860);
    assert_eq!(usd.actual_revenue_minor, 1_200);
    assert_eq!(usd.actual_cost_minor, 180);
    assert_eq!(usd.actual_net_minor, 1_020);
    assert_eq!(usd.net_delta_minor, 160);

    let eur = &report.currency_impacts[0];
    assert_eq!(eur.currency, "EUR");
    assert_eq!(eur.expected_net_minor, -25);
    assert_eq!(eur.actual_net_minor, 0);
    assert_eq!(eur.net_delta_minor, 25);
}

#[test]
fn rejects_whitespace_only_event_and_allocation_identifiers() {
    let mut invalid_event = event("valid", EventKind::Revenue, 10, Some("   "), None);
    invalid_event.id = "   ".into();
    let input = AnalysisInput {
        events: vec![invalid_event],
        allocations: vec![],
    };
    assert!(analyze(&input).is_err());

    let input = AnalysisInput {
        events: vec![event("shared", EventKind::Cost, 10, None, Some("pool"))],
        allocations: vec![AllocationRule {
            pool_id: "pool".into(),
            weights: vec![AllocationWeight {
                operation_id: "  ".into(),
                weight: 1,
            }],
        }],
    };
    assert!(analyze(&input).is_err());
}
