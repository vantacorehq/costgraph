#!/usr/bin/env python3
"""Validate JSON Schema contracts and the repository's executable examples."""

from __future__ import annotations

import json
from pathlib import Path

from jsonschema import Draft202012Validator
from referencing import Registry, Resource

ROOT = Path(__file__).resolve().parents[1]
SCHEMA_DIR = ROOT / "schemas"

schemas: dict[str, dict] = {}
registry = Registry()

for path in sorted(SCHEMA_DIR.glob("*.schema.json")):
    schema = json.loads(path.read_text(encoding="utf-8"))
    Draft202012Validator.check_schema(schema)
    schemas[path.name] = schema
    resource = Resource.from_contents(schema)
    registry = registry.with_resource(
        schema.get("$id", path.resolve().as_uri()),
        resource,
    )


def validate(schema_name: str, document_path: Path) -> None:
    schema = schemas[schema_name]
    instance = json.loads(document_path.read_text(encoding="utf-8"))
    validator = Draft202012Validator(schema, registry=registry)
    errors = sorted(
        validator.iter_errors(instance),
        key=lambda error: (tuple(map(str, error.absolute_path)), error.message),
    )
    if errors:
        details = "; ".join(
            f"{document_path.relative_to(ROOT)} at {list(error.absolute_path)}: {error.message}"
            for error in errors
        )
        raise SystemExit(details)
    print(f"validated {document_path.relative_to(ROOT)} against {schema_name}")



def expect_rejected(schema_name: str, instance: dict, label: str) -> None:
    validator = Draft202012Validator(schemas[schema_name], registry=registry)
    if not list(validator.iter_errors(instance)):
        raise SystemExit(f"{label}: invalid document was accepted by {schema_name}")
    print(f"rejected invalid {label} against {schema_name}")


expect_rejected(
    "input.schema.json",
    {
        "events": [
            {
                "id": "   ",
                "kind": "revenue",
                "amount_minor": 1,
                "currency": "USD",
                "operation_id": "op-1",
            }
        ]
    },
    "whitespace-only event ID",
)
expect_rejected(
    "input.schema.json",
    {
        "events": [
            {
                "id": "event-1",
                "kind": "revenue",
                "amount_minor": 9223372036854775808,
                "currency": "USD",
                "operation_id": "op-1",
            }
        ]
    },
    "amount outside i64",
)
expect_rejected(
    "fills.schema.json",
    {
        "fills": [
            {
                "id": "fill-1",
                "operation_id": "op-1",
                "side": "buy",
                "notional_minor": 1,
                "currency": "USD",
                "unexpected": True,
            }
        ]
    },
    "unknown fill field",
)
expect_rejected(
    "fx-rates.schema.json",
    {
        "rates": [
            {
                "rate_id": "eur-usd",
                "from_currency": "EUR",
                "to_currency": "USD",
                "numerator": 18446744073709551616,
                "denominator": 1,
            }
        ]
    },
    "FX rate outside u64",
)



expect_rejected(
    "report.schema.json",
    {
        "schema_version": 1,
        "event_count": 0,
        "operation_count": 0,
        "operations": [],
        "currencies": [],
        "cost_categories": [],
        "unreviewed_extension": True,
    },
    "unknown report field",
)

validate("input.schema.json", ROOT / "examples" / "ledger.json")
validate("fills.schema.json", ROOT / "examples" / "fills.json")
validate("fx-rates.schema.json", ROOT / "examples" / "fx-rates.json")
validate("input.schema.json", ROOT / "target" / "ci-csv-ledger.json")
validate("input.schema.json", ROOT / "target" / "ci-fills-ledger.json")
validate("report.schema.json", ROOT / "target" / "ci-report.json")
validate("reconciliation.schema.json", ROOT / "target" / "ci-reconciliation.json")
validate("fx-conversion.schema.json", ROOT / "target" / "ci-fx-conversion.json")
