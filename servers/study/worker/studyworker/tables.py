"""Table cells in either spec form, and the keys a block or slide does not use."""
from __future__ import annotations

from collections.abc import Callable
from typing import Any

TABLE_KEYS = {"header", "rows"}


def cells(spec: dict[str, Any]) -> tuple[list[str], list[list[str]]]:
    source = spec["table"] if isinstance(spec.get("table"), dict) else spec
    header = [str(cell) for cell in source.get("header", [])]
    rows = [[str(cell) for cell in row] for row in source.get("rows", [])]
    return header, rows


def has_table(spec: dict[str, Any]) -> bool:
    header, rows = cells(spec)
    return bool(header or rows)


def unused(items: Any, label: str, known: Callable[[dict[str, Any]], set[str]]) -> list[str]:
    found: list[str] = []
    for index, item in enumerate(items or []):
        if not isinstance(item, dict):
            continue
        allowed = known(item)
        found += [f"{label}[{index}].{key}" for key in item if key not in allowed]
        table = item.get("table")
        if "table" in allowed and isinstance(table, dict):
            found += [f"{label}[{index}].table.{key}" for key in table if key not in TABLE_KEYS]
    return found
