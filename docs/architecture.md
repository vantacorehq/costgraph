# Architecture

COSTGRAPH is a deterministic transformation pipeline from source events to attributed operation economics.

## Processing model

    Normalized JSON / canonical CSV / normalized fills
                        |
                        v
              Strict input validation
                        |
                        v
         Optional explicit FX normalization
                        |
                        v
          Event and allocation validation
                        |
                        v
             Direct event attribution
                        |
                        v
       Shared-pool largest-remainder split
                        |
                        v
      Checked aggregation by operation/currency
                        |
                        v
         Ratios, categories, currency rollups
                        |
                        v
              Deterministic JSON report

Each stage has a narrow contract. Importers normalize external records; the analysis engine owns validation and accounting arithmetic; the CLI owns file I/O and serialization.

## Core invariants

### Monetary representation

- Monetary values are positive i64 minor-unit amounts at input boundaries.
- Aggregated totals use checked i64 arithmetic. Overflow is an error.
- Ratios use an i128 intermediate and integer basis points.
- Currency codes are exactly three uppercase ASCII letters.
- Different currencies remain separate unless the caller explicitly requests FX conversion.

### Shared-cost allocation

For a source amount A and positive integer weights wᵢ, each initial share is floor(A × wᵢ / Σw).

The remaining minor units are assigned by descending fractional remainder. Operation ID is the deterministic tie-breaker. The resulting shares sum exactly to the source amount.

Allocation uses u128 intermediates and checked conversions. Each shared source event is allocated independently, preserving its provenance.

### FX normalization

Rates are caller-supplied rational values in target minor units per source minor unit. COSTGRAPH does not fetch, infer, or triangulate rates.

- One direct rate is required for every non-reporting currency in the ledger.
- Missing, duplicate, unused, identity, and misdirected rates are rejected.
- Conversion uses integer arithmetic; halfway values round away from zero.
- Every converted event receives a provenance record.
- Conversion happens before shared-cost allocation.

### Determinism

- Ordered maps and sets define report ordering.
- Operation reports are ordered by operation ID and currency.
- Attribution records and FX provenance are ordered by stable event ID.
- Fill imports sort by fill ID before creating event records.
- Allocation remainder ties use operation ID, not input order.

### Reconciliation semantics

Reconciliation compares source events by stable event ID:

- matched_event_count: IDs present in both snapshots, including changed events.
- changed_events: IDs present on both sides whose event payload differs.
- missing_events: IDs present only in the expected snapshot.
- unexpected_events: IDs present only in the actual snapshot.

Currency impact totals count each source event once. Allocation-rule changes are intentionally outside event-level reconciliation.

## Trust boundaries

COSTGRAPH can validate structure, internal consistency, arithmetic safety, and deterministic transformations. It cannot establish whether an upstream exchange export is complete, whether a fill is genuine, whether an FX rate is economically correct, or whether an operation's business definition is appropriate. Those facts must be supplied and verified by the integrating system.

The CSV and fills adapters accept explicit normalized contracts. They do not guess venue-specific field mappings, infer prices or quantities, or silently round decimal values.
