# Contributing

## Development requirements

- Rust 1.75 or newer.
- Python 3.12 for JSON Schema contract checks.

## Local verification

Run the same Rust checks used by CI:

    cargo fmt --all -- --check
    cargo clippy --all-targets --all-features -- -D warnings
    cargo test --all-targets --all-features
    cargo build --release --all-targets

To validate schemas against generated CLI documents:

    python -m pip install -r requirements-ci.txt
    cargo run --quiet -- analyze examples/ledger.json --output target/ci-report.json
    cargo run --quiet -- import-csv examples/ledger.csv --allocations examples/allocations.csv --output target/ci-csv-ledger.json
    cargo run --quiet -- import-fills examples/fills.json --output target/ci-fills-ledger.json
    cargo run --quiet -- reconcile examples/ledger.json examples/ledger.json --output target/ci-reconciliation.json
    cargo run --quiet -- convert-fx examples/ledger.json examples/fx-rates.json --reporting-currency USD --output target/ci-fx-conversion.json
    python scripts/validate_schemas.py

## Change requirements

- Preserve integer-only monetary arithmetic and checked aggregation.
- Preserve deterministic ordering; never depend on hash iteration or input order for output order.
- Add regression tests for every corrected defect.
- Update JSON Schema whenever a serialized contract changes.
- Keep importers strict: reject ambiguous or unknown source fields rather than guessing.
- Document externally observable behavior and compatibility implications.
- Do not claim exchange-specific compatibility without fixtures from that venue.

Every pull request should pass the full CI matrix on Ubuntu, Windows, and macOS.
