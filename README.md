# COSTGRAPH


<p align="center">
  <img src="docs/architecture.svg" alt="Deterministic cost attribution" width="100%">
</p>
[![CI](https://github.com/vantacorehq/costgraph/actions/workflows/ci.yml/badge.svg)](https://github.com/vantacorehq/costgraph/actions/workflows/ci.yml)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org/)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**Deterministic economic cost attribution engine in Rust.**

COSTGRAPH turns financial and operational events into explainable operation-level economics. It attributes direct costs, allocates shared costs with exact integer arithmetic, and produces deterministic reports that can be audited back to source events.

## What it does

- Attributes revenue and direct costs to individual operations.
- Allocates shared cost pools using explicit weighted rules.
- Uses integer minor units; no floating-point monetary arithmetic.
- Uses deterministic largest-remainder allocation, preserving every minor unit.
- Keeps currencies separate by default and supports explicit, auditable FX normalization with rational rates.
- Rejects duplicate event IDs, ambiguous targets, invalid currencies, missing rules, and arithmetic overflow.
- Produces stable, sorted JSON reports.
- Reconciles two valid ledgers by stable event ID, identifying missing, unexpected, and changed source events.
- Classifies expenses as exchange fees, network fees, slippage, execution costs, or other, with per-currency attributed-cost rollups.
- Converts normalized buy/sell execution fills and their fees into stable, auditable ledger events.

## Documentation

- [Architecture and invariants](docs/architecture.md)
- [Contributing and local verification](CONTRIBUTING.md)

## Quick start

Requires Rust 1.85 or newer.

```sh
cargo test --all-targets
cargo bench --bench engine
cargo run --release -- analyze examples/ledger.json
```

Import a canonical CSV ledger and emit normalized JSON:

```sh
cargo run --release -- import-csv examples/ledger.csv --allocations examples/allocations.csv --output imported-ledger.json
cargo run --release -- analyze imported-ledger.json
```

Write the report to a file:

```sh
cargo run --release -- analyze examples/ledger.json --output report.json
```

Import normalized execution fills into the event ledger:
```sh
cargo run --release -- import-fills examples/fills.json --output fills-ledger.json
cargo run --release -- analyze fills-ledger.json
```

The input document contains a top-level `fills` array matching [schemas/fills.schema.json](schemas/fills.schema.json). Each fill requires a stable execution ID, operation ID, side, notional in integer minor units, and quote currency. Buy notional becomes a cost; sell notional becomes revenue. A positive fee becomes a separate exchange-fee cost event, optionally in a different currency. A zero fee is valid and produces no fee event. If fee currency is omitted, the fill currency is used. Fill IDs generate deterministic event IDs. Fills and their generated events are sorted by fill ID, so permuting the input array does not change the normalized ledger. Unknown JSON fields are rejected rather than silently ignored across ledger, allocation, fill, and FX-rate JSON inputs. Order IDs are retained in attribution descriptions. The adapter expects normalized fills; it does not parse venue-specific exports, infer quantities or prices, or silently convert decimal amounts.

Normalize a ledger into one reporting currency using an explicit rates document:

```sh
cargo run --release -- convert-fx examples/ledger.json examples/fx-rates.json --reporting-currency USD --output normalized-ledger.json
cargo run --release -- analyze normalized-ledger.json
```

The rates document has a top-level `rates` array matching [schemas/fx-rates.schema.json](schemas/fx-rates.schema.json). A working direct EUR-to-USD example is provided in [examples/fx-rates.json](examples/fx-rates.json). The ledger example includes both USD and EUR events, so the FX command performs an actual conversion. The conversion output contains the normalized ledger and event-level FX provenance. The `analyze` command accepts this conversion document directly: it analyzes the embedded normalized ledger while leaving the original conversion document and its provenance intact.

Compare two ledger snapshots and emit a machine-readable reconciliation report:

```sh
cargo run --release -- reconcile expected.json actual.json --output reconciliation.json
```

The command exits unsuccessfully if either ledger is invalid or cannot be read. A valid reconciliation report distinguishes missing, unexpected, and changed event IDs. `matched_event_count` counts stable IDs present in both snapshots, including events that are also listed as changed.

## Input model

An input document contains `events` and optional `allocations`. COSTGRAPH also provides a strict CSV adapter that converts its canonical event format into the same JSON input model. The event CSV requires `id`, `kind`, `amount_minor`, and `currency`; optional columns are `operation_id`, `pool_id`, `description`, and `cost_category`. Shared pools use a separate allocation CSV with `pool_id`, `operation_id`, and `weight` columns, supplied through `--allocations`. UTF-8 BOM headers are accepted. Unknown or duplicate headers, malformed values, non-integer amounts, and invalid ledgers are rejected with row and column context. The importer does not guess exchange-specific column meanings or round decimal values; map source exports into this explicit contract before importing. See [examples/ledger.csv](examples/ledger.csv) and [examples/allocations.csv](examples/allocations.csv).

Each event has:
- `id`: unique source-event identifier.
- `kind`: `revenue` or `cost`.
- `amount_minor`: positive integer amount in the currency's minor unit.
- `currency`: three uppercase ASCII letters.
- `cost_category`: optional cost classification: `exchange_fee`, `network_fee`, `slippage`, `execution_cost`, or `other`. It is valid only for cost events; omitted categories are grouped under `other`.
- `operation_id`: direct attribution target, or
- `pool_id`: shared-cost pool.

Exactly one of `operation_id` and `pool_id` must be present. Revenue must be assigned directly to an operation. Shared pools are for costs.

An allocation rule defines positive integer weights for the operations that share a cost pool. The engine distributes each shared event independently. If a division leaves residual minor units, they are assigned by descending fractional remainder, with operation ID as a stable tie-breaker.

See [examples/ledger.json](examples/ledger.json). The machine-readable input contract is [schemas/input.schema.json](schemas/input.schema.json).

## Output

Each operation/currency pair includes:
- `revenue_minor`
- `direct_cost_minor`
- `allocated_cost_minor`
- `total_cost_minor`
- `net_minor`

Every operation also includes an `attributions` list. Each line identifies its source event, original amount, attributed amount, event kind, optional shared pool, source description, and cost category. Attribution lines are sorted by event ID, so a caller can trace each reported total back to its input records.

Each operation also reports `net_margin_bps` and `cost_to_revenue_bps`. These are integer basis-point ratios calculated with a wide intermediate; both are `null` when revenue is zero.

The report includes a `cost_categories` rollup alongside operation-level and currency results. It reports attributed expense amounts per currency and category, counting each source event once and each affected operation once. Shared costs are included at their allocated amounts, so category totals reconcile to attributed cost totals. Unclassified expenses are grouped under `other`.

The report includes a `currencies` rollup alongside operation-level results. Each currency summary consolidates revenue, direct costs, allocated costs, total costs, net result, operation count, and profitability ratios. Currency totals are calculated independently and are never combined across currencies.

The report includes the schema version and input event count. Its global `operation_count` counts distinct operation IDs across all currencies; each currency summary counts only operations represented in that currency. Results are sorted by operation ID and currency. Consumers can validate the output shape against [schemas/report.schema.json](schemas/report.schema.json).

## Ledger reconciliation

Compare an expected ledger snapshot with an imported or observed snapshot:

```rust
use costgraph::{reconcile_events, AnalysisInput};

let expected: AnalysisInput = serde_json::from_str(expected_json)?;
let actual: AnalysisInput = serde_json::from_str(actual_json)?;
let diff = reconcile_events(&expected, &actual)?;

println!("matched: {}", diff.matched_event_count);
println!("missing: {}", diff.missing_events.len());
println!("unexpected: {}", diff.unexpected_events.len());
println!("changed: {}", diff.changed_events.len());
```

Events are matched by stable `id`. A same-ID event with any changed field is reported as changed; IDs found on only one side are reported as missing or unexpected. Both ledgers must pass normal COSTGRAPH validation first. The comparison is event-level: allocation-rule changes are not included in this diff. The report also includes a per-currency economic impact summary: expected and actual revenue, source costs, net result, and the net delta (actual minus expected). Shared-pool costs are counted once at source in this comparison; allocation rules are intentionally excluded from the event-level diff. Currencies are never combined. The output contract is [schemas/reconciliation.schema.json](schemas/reconciliation.schema.json).

## Explicit FX normalization

FX conversion is an opt-in preprocessing step. Supply one direct rational rate for every source currency that must be converted into the reporting currency. A rate is expressed as target minor units per source minor unit; for example, 108/100 converts one EUR minor unit into 1.08 USD minor units. The caller supplies the rate and its stable ID. COSTGRAPH does not fetch prices, infer rates, or triangulate through intermediate currencies.

```rust
use costgraph::{convert_input_to_currency, FxRate};

let converted = convert_input_to_currency(
    &input,
    "USD",
    &[FxRate {
        rate_id: "eur-usd-close-2026-12-14".into(),
        from_currency: "EUR".into(),
        to_currency: "USD".into(),
        numerator: 108,
        denominator: 100,
    }],
)?;
let report = analyze(&converted.input)?;
println!("analysis: {}", serde_json::to_string_pretty(&report)?);
println!("fx provenance: {}", serde_json::to_string_pretty(&converted.conversions)?);
```

Conversion uses integer arithmetic and rounds half-way values away from zero. It rejects missing, duplicate, unused, zero, or misdirected rates; results that round a positive event to zero; overflow; and any converted ledger that fails normal validation. The source input is never mutated. Every converted event receives a provenance record containing its original amount, converted amount, source/target currencies, rate ID, and exact ratio. Shared costs are converted before allocation, so allocation conservation remains exact in the reporting currency.

Validate rate documents against [schemas/fx-rates.schema.json](schemas/fx-rates.schema.json) and conversion results against [schemas/fx-conversion.schema.json](schemas/fx-conversion.schema.json).

## Library usage

```rust
use costgraph::{analyze, AnalysisInput};

let input: AnalysisInput = serde_json::from_str(json_text)?;
let report = analyze(&input)?;
println!("{}", serde_json::to_string_pretty(&report)?);
```

## Design guarantees

- **Deterministic:** identical input produces identical output.
- **Exact allocation:** all allocated minor units are conserved; exhaustive test cases exercise multiple weight distributions and amounts.
- **Auditable:** the input events and allocation rules are explicit; the engine does not silently invent missing costs.
- **Currency-safe by default:** operation and consolidated totals remain separate by currency unless the caller supplies explicit direct FX rates. Every converted event retains rate-level provenance.
- **Decision-ready ratios:** net margin and cost-to-revenue are emitted as integer basis points, with undefined ratios represented as `null` when revenue is zero.
- **Fail closed:** invalid or incomplete attribution inputs return errors rather than silently generating a misleading report.

## Performance evidence

`cargo bench --bench engine` measures analysis, event reconciliation, and explicit FX normalization over a deterministic 10,000-event ledger, reporting p50/p99 latency and p50 throughput across 51 rounds. CI archives the release benchmark output from Ubuntu. The fixture is in-memory and does not include filesystem, database, exchange API, or FX-rate-provider latency.

## Scope

COSTGRAPH is an attribution engine, not a bank ledger, accounting system, trading strategy, tax calculator, or FX pricing service. It calculates from the events and allocation rules supplied by its caller. It does not claim that source data is complete or independently verified.

## License

MIT. See [LICENSE](LICENSE).
