use std::{
    fs,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

fn fixture_dir() -> std::path::PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("costgraph-cli-{}-{id}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn reconcile_command_emits_machine_readable_diff() {
    let dir = fixture_dir();
    let expected = dir.join("expected.json");
    let actual = dir.join("actual.json");

    fs::write(
        &expected,
        r#"{"events":[
            {"id":"keep","kind":"revenue","amount_minor":100,"currency":"USD","operation_id":"A"},
            {"id":"gone","kind":"cost","amount_minor":10,"currency":"USD","operation_id":"A"}
        ]}"#,
    )
    .unwrap();
    fs::write(
        &actual,
        r#"{"events":[
            {"id":"keep","kind":"revenue","amount_minor":100,"currency":"USD","operation_id":"A"},
            {"id":"new","kind":"cost","amount_minor":15,"currency":"USD","operation_id":"A"}
        ]}"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("reconcile")
        .arg(&expected)
        .arg(&actual)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["matched_event_count"], 1);
    assert_eq!(report["missing_events"][0]["expected"]["id"], "gone");
    assert_eq!(report["unexpected_events"][0]["actual"]["id"], "new");
    assert_eq!(report["changed_events"].as_array().unwrap().len(), 0);

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reconcile_command_rejects_invalid_input() {
    let dir = fixture_dir();
    let expected = dir.join("expected.json");
    let actual = dir.join("actual.json");

    fs::write(
        &expected,
        r#"{"events":[
            {"id":"duplicate","kind":"revenue","amount_minor":100,"currency":"USD","operation_id":"A"},
            {"id":"duplicate","kind":"revenue","amount_minor":200,"currency":"USD","operation_id":"A"}
        ]}"#,
    )
    .unwrap();
    fs::write(
        &actual,
        r#"{"events":[
            {"id":"valid","kind":"revenue","amount_minor":100,"currency":"USD","operation_id":"A"}
        ]}"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("reconcile")
        .arg(&expected)
        .arg(&actual)
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("duplicate event ID"));

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn analyze_command_atomically_replaces_report_output() {
    let dir = fixture_dir();
    let input = dir.join("ledger.json");
    let output_path = dir.join("report.json");
    fs::write(
        &input,
        r#"{"events":[{"id":"revenue","kind":"revenue","amount_minor":5000,"currency":"USD","operation_id":"op-1"}]}"#,
    )
    .unwrap();
    fs::write(&output_path, "previous report").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("analyze")
        .arg(&input)
        .arg("--output")
        .arg(&output_path)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(&output_path).unwrap()).unwrap();
    assert_eq!(report["operations"][0]["operation_id"], "op-1");
    assert_eq!(report["operations"][0]["revenue_minor"], 5000);

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_analysis_preserves_existing_report_file() {
    let dir = fixture_dir();
    let input = dir.join("invalid.json");
    let output_path = dir.join("report.json");
    fs::write(&input, r#"{"events":[{"id":"bad","kind":"cost","amount_minor":0,"currency":"USD","operation_id":"op-1"}]}"#).unwrap();
    fs::write(&output_path, "known-good-report").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("analyze")
        .arg(&input)
        .arg("--output")
        .arg(&output_path)
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert_eq!(
        fs::read_to_string(&output_path).unwrap(),
        "known-good-report"
    );

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn import_csv_command_emits_validated_json_ledger() {
    let dir = fixture_dir();
    let input = dir.join("ledger.csv");
    fs::write(
        &input,
        "id,kind,amount_minor,currency,operation_id,cost_category\nfee-1,cost,125,USD,op-1,exchange_fee\nrev-1,revenue,5000,USD,op-1,\n",
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("import-csv")
        .arg(&input)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let ledger: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(ledger["events"][0]["id"], "fee-1");
    assert_eq!(ledger["events"][0]["cost_category"], "exchange_fee");
    assert_eq!(ledger["events"][1]["kind"], "revenue");

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn import_csv_command_rejects_non_integer_amounts() {
    let dir = fixture_dir();
    let input = dir.join("invalid.csv");
    fs::write(
        &input,
        "id,kind,amount_minor,currency,operation_id\nfee-1,cost,1.25,USD,op-1\n",
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("import-csv")
        .arg(&input)
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("amount_minor"));

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn import_csv_command_accepts_shared_allocation_rules() {
    let dir = fixture_dir();
    let input = dir.join("ledger.csv");
    let allocations = dir.join("allocations.csv");
    fs::write(
        &input,
        "id,kind,amount_minor,currency,pool_id,cost_category\ngas,cost,101,USD,network,network_fee\n",
    )
    .unwrap();
    fs::write(
        &allocations,
        "pool_id,operation_id,weight\nnetwork,op-a,1\nnetwork,op-b,1\n",
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("import-csv")
        .arg(&input)
        .arg("--allocations")
        .arg(&allocations)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let ledger: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(ledger["allocations"].as_array().unwrap().len(), 1);
    assert_eq!(
        ledger["allocations"][0]["weights"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn convert_fx_command_emits_normalized_ledger_and_provenance() {
    let dir = fixture_dir();
    let input = dir.join("ledger.json");
    let rates = dir.join("rates.json");
    fs::write(
        &input,
        r#"{"events":[
            {"id":"revenue-eur","kind":"revenue","amount_minor":101,"currency":"EUR","operation_id":"op-1"},
            {"id":"fee-usd","kind":"cost","amount_minor":20,"currency":"USD","operation_id":"op-1"}
        ]}"#,
    )
    .unwrap();
    fs::write(
        &rates,
        r#"{"rates":[{"rate_id":"eur-usd-close","from_currency":"EUR","to_currency":"USD","numerator":3,"denominator":2}]}"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("convert-fx")
        .arg(&input)
        .arg(&rates)
        .arg("--reporting-currency")
        .arg("USD")
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["reporting_currency"], "USD");
    assert_eq!(result["input"]["events"][0]["amount_minor"], 152);
    assert_eq!(result["input"]["events"][0]["currency"], "USD");
    assert_eq!(result["input"]["events"][1]["amount_minor"], 20);
    assert_eq!(result["conversions"][0]["rate_id"], "eur-usd-close");
    assert_eq!(result["conversions"][0]["source_amount_minor"], 101);
    assert_eq!(result["conversions"][0]["converted_amount_minor"], 152);

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn convert_fx_command_rejects_missing_currency_rates() {
    let dir = fixture_dir();
    let input = dir.join("ledger.json");
    let rates = dir.join("rates.json");
    fs::write(
        &input,
        r#"{"events":[{"id":"revenue-eur","kind":"revenue","amount_minor":101,"currency":"EUR","operation_id":"op-1"}]}"#,
    )
    .unwrap();
    fs::write(&rates, r#"{"rates":[]}"#).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("convert-fx")
        .arg(&input)
        .arg(&rates)
        .arg("--reporting-currency")
        .arg("USD")
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("missing direct FX rate from EUR"));

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn converted_fx_document_flows_directly_into_analysis() {
    let dir = fixture_dir();
    let input = dir.join("ledger.json");
    let rates = dir.join("rates.json");
    let converted = dir.join("converted.json");

    fs::write(
        &input,
        r#"{"events":[
            {"id":"revenue-eur","kind":"revenue","amount_minor":101,"currency":"EUR","operation_id":"op-1"},
            {"id":"fee-usd","kind":"cost","amount_minor":20,"currency":"USD","operation_id":"op-1"}
        ]}"#,
    )
    .unwrap();
    fs::write(
        &rates,
        r#"{"rates":[{"rate_id":"eur-usd-close","from_currency":"EUR","to_currency":"USD","numerator":3,"denominator":2}]}"#,
    )
    .unwrap();

    let conversion = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("convert-fx")
        .arg(&input)
        .arg(&rates)
        .arg("--reporting-currency")
        .arg("USD")
        .arg("--output")
        .arg(&converted)
        .output()
        .unwrap();
    assert!(
        conversion.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&conversion.stderr)
    );

    let analysis = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("analyze")
        .arg(&converted)
        .output()
        .unwrap();
    assert!(
        analysis.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&analysis.stderr)
    );

    let report: serde_json::Value = serde_json::from_slice(&analysis.stdout).unwrap();
    assert_eq!(report["operations"][0]["currency"], "USD");
    assert_eq!(report["operations"][0]["revenue_minor"], 152);
    assert_eq!(report["operations"][0]["direct_cost_minor"], 20);
    assert_eq!(report["operations"][0]["net_minor"], 132);

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn import_fills_command_emits_validated_trade_ledger() {
    let dir = fixture_dir();
    let input = dir.join("fills.json");
    fs::write(
        &input,
        r#"{"fills":[
            {"id":"buy-1","operation_id":"arb-1","side":"buy","notional_minor":10000,"currency":"USD","fee_minor":10},
            {"id":"sell-1","operation_id":"arb-1","side":"sell","notional_minor":10500,"currency":"USD","fee_minor":11}
        ]}"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("import-fills")
        .arg(&input)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let ledger: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(ledger["events"].as_array().unwrap().len(), 4);
    assert_eq!(ledger["events"][0]["id"], "fill:buy-1:notional");
    assert_eq!(ledger["events"][0]["kind"], "cost");
    assert_eq!(ledger["events"][1]["cost_category"], "exchange_fee");
    assert_eq!(ledger["events"][2]["kind"], "revenue");

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn import_fills_command_rejects_duplicate_execution_ids() {
    let dir = fixture_dir();
    let input = dir.join("fills.json");
    fs::write(
        &input,
        r#"{"fills":[
            {"id":"same","operation_id":"arb-1","side":"buy","notional_minor":100,"currency":"USD"},
            {"id":"same","operation_id":"arb-1","side":"sell","notional_minor":110,"currency":"USD"}
        ]}"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("import-fills")
        .arg(&input)
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("duplicate fill ID"));

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn import_fills_command_orders_events_by_fill_id() {
    let dir = fixture_dir();
    let input = dir.join("fills.json");
    fs::write(
        &input,
        r#"{"fills":[
            {"id":"z-fill","operation_id":"op","side":"sell","notional_minor":200,"currency":"USD"},
            {"id":"a-fill","operation_id":"op","side":"buy","notional_minor":100,"currency":"USD"}
        ]}"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("import-fills")
        .arg(&input)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let ledger: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(ledger["events"][0]["id"], "fill:a-fill:notional");
    assert_eq!(ledger["events"][1]["id"], "fill:z-fill:notional");

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn import_fills_command_rejects_unknown_fill_fields() {
    let dir = fixture_dir();
    let input = dir.join("fills.json");
    fs::write(
        &input,
        r#"{"fills":[{
            "id":"fill-1",
            "operation_id":"op",
            "side":"buy",
            "notional_minor":100,
            "currency":"USD",
            "net_profit":999
        }]}"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("import-fills")
        .arg(&input)
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown field"));

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn import_fills_command_preserves_existing_output_on_invalid_input() {
    let dir = fixture_dir();
    let input = dir.join("fills.json");
    let output_path = dir.join("ledger.json");
    fs::write(
        &input,
        r#"{"fills":[{
            "id":"bad",
            "operation_id":"op",
            "side":"buy",
            "notional_minor":0,
            "currency":"USD"
        }]}"#,
    )
    .unwrap();
    fs::write(&output_path, "previous ledger").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("import-fills")
        .arg(&input)
        .arg("--output")
        .arg(&output_path)
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert_eq!(fs::read_to_string(&output_path).unwrap(), "previous ledger");

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn analyze_command_rejects_unknown_ledger_fields() {
    let dir = fixture_dir();
    let input = dir.join("ledger.json");
    fs::write(
        &input,
        r#"{"events":[{"id":"rev","kind":"revenue","amount_minor":100,"currency":"USD","operation_id":"op","ammount_minor":999}]}"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("analyze")
        .arg(&input)
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown field"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn convert_fx_command_rejects_unknown_rate_fields() {
    let dir = fixture_dir();
    let input = dir.join("ledger.json");
    let rates = dir.join("rates.json");
    fs::write(
        &input,
        r#"{"events":[{"id":"rev","kind":"revenue","amount_minor":100,"currency":"EUR","operation_id":"op"}]}"#,
    )
    .unwrap();
    fs::write(
        &rates,
        r#"{"rates":[{"rate_id":"eur-usd","from_currency":"EUR","to_currency":"USD","numerator":1,"denominator":1,"exchange_rate_source":"unverified"}]}"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("convert-fx")
        .arg(&input)
        .arg(&rates)
        .arg("--reporting-currency")
        .arg("USD")
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown field"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn analyze_command_rejects_unknown_fields_in_fx_conversion_envelope() {
    let dir = fixture_dir();
    let input = dir.join("converted.json");
    fs::write(
        &input,
        r#"{"reporting_currency":"USD","input":{"events":[],"allocations":[]},"conversions":[],"conversion_provenance":[]}"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("analyze")
        .arg(&input)
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown field"));
    fs::remove_dir_all(dir).unwrap();
}


#[test]
fn reconcile_command_counts_changed_ids_as_matched() {
    let dir = fixture_dir();
    let expected = dir.join("expected.json");
    let actual = dir.join("actual.json");

    fs::write(
        &expected,
        r#"{"events":[{"id":"stable-id","kind":"revenue","amount_minor":100,"currency":"USD","operation_id":"op-1"}]}"#,
    )
    .unwrap();
    fs::write(
        &actual,
        r#"{"events":[{"id":"stable-id","kind":"revenue","amount_minor":125,"currency":"USD","operation_id":"op-1"}]}"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_costgraph"))
        .arg("reconcile")
        .arg(&expected)
        .arg(&actual)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["matched_event_count"], 1);
    assert_eq!(report["changed_events"].as_array().unwrap().len(), 1);
    assert_eq!(report["changed_events"][0]["expected"]["amount_minor"], 100);
    assert_eq!(report["changed_events"][0]["actual"]["amount_minor"], 125);
    assert!(report["missing_events"].as_array().unwrap().is_empty());
    assert!(report["unexpected_events"].as_array().unwrap().is_empty());

    fs::remove_dir_all(dir).unwrap();
}
