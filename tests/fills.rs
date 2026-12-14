use costgraph::{
    analyze, fills_to_input, CostCategory, EventKind, FillImportError, FillSide, TradeFill,
};

fn fill(id: &str, side: FillSide, notional_minor: i64) -> TradeFill {
    TradeFill {
        id: id.into(),
        operation_id: "arb-1".into(),
        side,
        notional_minor,
        currency: "USD".into(),
        fee_minor: Some(12),
        fee_currency: None,
        order_id: Some(format!("order-{id}")),
    }
}

#[test]
fn converts_buy_sell_and_fees_into_distinct_ledger_events() {
    let input = fills_to_input(&[
        fill("buy-1", FillSide::Buy, 10_000),
        fill("sell-1", FillSide::Sell, 10_500),
    ])
    .unwrap();
    assert_eq!(input.events.len(), 4);
    assert_eq!(input.events[0].kind, EventKind::Cost);
    assert_eq!(
        input.events[1].cost_category,
        Some(CostCategory::ExchangeFee)
    );
    assert_eq!(input.events[2].kind, EventKind::Revenue);
    let report = analyze(&input).unwrap();
    assert_eq!(report.operations[0].revenue_minor, 10_500);
    assert_eq!(report.operations[0].direct_cost_minor, 10_024);
    assert_eq!(report.operations[0].net_minor, 476);
}

#[test]
fn fee_can_be_denominated_in_a_separate_currency() {
    let mut trade = fill("buy", FillSide::Buy, 10_000);
    trade.fee_currency = Some("EUR".into());
    let input = fills_to_input(&[trade]).unwrap();
    assert_eq!(input.events[1].currency, "EUR");
}

#[test]
fn fee_defaults_to_fill_currency() {
    let input = fills_to_input(&[fill("buy", FillSide::Buy, 100)]).unwrap();
    assert_eq!(input.events[1].currency, "USD");
}

#[test]
fn zero_fee_is_valid_and_does_not_create_a_cost_event() {
    let mut trade = fill("zero-fee", FillSide::Buy, 100);
    trade.fee_minor = Some(0);
    let input = fills_to_input(&[trade]).unwrap();
    assert_eq!(input.events.len(), 1);
    assert_eq!(input.events[0].amount_minor, 100);
}

#[test]
fn rejects_duplicate_fill_ids() {
    let error = fills_to_input(&[
        fill("same", FillSide::Buy, 100),
        fill("same", FillSide::Sell, 100),
    ])
    .unwrap_err();
    assert_eq!(error, FillImportError::DuplicateFillId("same".into()));
}

#[test]
fn rejects_invalid_amounts_currencies_and_fee_pairing() {
    let mut invalid = fill("bad", FillSide::Buy, 100);
    invalid.notional_minor = 0;
    assert_eq!(
        fills_to_input(&[invalid]).unwrap_err(),
        FillImportError::NonPositiveNotional("bad".into())
    );

    let mut invalid = fill("bad-currency", FillSide::Buy, 100);
    invalid.currency = "usd".into();
    assert_eq!(
        fills_to_input(&[invalid]).unwrap_err(),
        FillImportError::InvalidCurrency("bad-currency".into())
    );

    let mut invalid = fill("fee-currency", FillSide::Buy, 100);
    invalid.fee_minor = None;
    invalid.fee_currency = Some("USD".into());
    assert_eq!(
        fills_to_input(&[invalid]).unwrap_err(),
        FillImportError::FeeCurrencyWithoutFee("fee-currency".into())
    );

    let mut invalid = fill("negative-fee", FillSide::Buy, 100);
    invalid.fee_minor = Some(-1);
    assert_eq!(
        fills_to_input(&[invalid]).unwrap_err(),
        FillImportError::NegativeFee("negative-fee".into())
    );
}

#[test]
fn generated_event_ids_are_stable_and_fill_specific() {
    let input = fills_to_input(&[fill("execution-42", FillSide::Sell, 900)]).unwrap();
    assert_eq!(input.events[0].id, "fill:execution-42:notional");
    assert_eq!(input.events[1].id, "fill:execution-42:fee");
}

#[test]
fn fill_conversion_is_independent_of_input_order() {
    let first = fill("z-fill", FillSide::Sell, 500);
    let second = fill("a-fill", FillSide::Buy, 300);

    let forward = fills_to_input(&[first.clone(), second.clone()]).unwrap();
    let reverse = fills_to_input(&[second, first]).unwrap();

    assert_eq!(forward, reverse);
}

#[test]
fn rejects_whitespace_only_fill_identifiers() {
    let mut blank_id = fill("blank-id", FillSide::Buy, 100);
    blank_id.id = "   ".into();
    assert!(fills_to_input(&[blank_id]).is_err());

    let mut blank_operation = fill("blank-operation", FillSide::Buy, 100);
    blank_operation.operation_id = "  ".into();
    assert!(fills_to_input(&[blank_operation]).is_err());

    let mut blank_order = fill("blank-order", FillSide::Buy, 100);
    blank_order.order_id = Some(" ".into());
    assert!(fills_to_input(&[blank_order]).is_err());
}
