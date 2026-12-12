"""Hard capacities written into code and schemas: where a value that keeps growing will one day stop."""
from __future__ import annotations

import os
import re
from pathlib import Path
from typing import Any

from .analyze import _DETAIL_LIMIT, _SKIP_DIRS, _SUMMARY_LIMIT, _fragments, _vendored

_EXT = (
    ".py", ".sql", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".java", ".kt", ".kts", ".go", ".rs", ".cs",
    ".prisma", ".rb", ".php", ".dart", ".swift",
)
_OUTSIDE = (
    ("people's names, emails and user names",
     re.compile(r"e_?mail|user_?name|handle|login|(?:customer|contact|client|profile|sender|recipient|user|display)"
                r"_?(?:full_|first_|last_)?name", re.IGNORECASE), 255),
    ("any *_id stored as text, which another system issued",
     re.compile(r"external|(?:^|_)id$|_id_", re.IGNORECASE), 64),
    ("phones", re.compile(r"phone|mobile|cellular", re.IGNORECASE), 32),
    ("ticket, invoice and order numbers",
     re.compile(r"ticket_?(?:number|no|code)|folio|invoice_?(?:number|no)|order_?(?:number|no)|serial|tracking",
                re.IGNORECASE), 32),
)
_NOT_ISSUED = re.compile(r"tax|vat|national|passport|document|_(?:type|kind|status)$", re.IGNORECASE)
_RANDOM_BOUND = re.compile(r"random\(\)\s*\*\s*(\d+)", re.IGNORECASE)
_LITERAL = re.compile(r"""^(?:'[^']*'|"[^"]*"|\d+)$""")
_UNREACHABLE = 999_999_999
_EXERCISE = re.compile(
    r"(?:^|[\\/_.-])(?:tests?|specs?|fixtures?|seeds?|seeder|seeding|smoke|mocks?|stubs?|e2e)(?:$|[\\/_.-])",
    re.IGNORECASE,
)
_SELECT = re.compile(r"\bSELECT\b", re.IGNORECASE)
_GROWING = re.compile(
    r"(?:^|_)(?:count|counter|total|seq|sequence|number|num|qty|quantity|amount|size|length|views|hits|attempts|"
    r"retries|id)(?:$|_)|(?:Count|Counter|Total|Number|Id)$",
)
_PAD = re.compile(r"\b(?:lpad|rpad)\s*\(\s*([^,]{1,80}?)\s*,\s*(\d+)\s*(?:,\s*'([^']*)')?\s*\)", re.IGNORECASE)
_TO_CHAR = re.compile(r"\bto_char\s*\(\s*([^,]{1,80}?)\s*,\s*'(?:FM)?([09]{2,})'", re.IGNORECASE)
_YEAR_MOD = re.compile(
    r"(?:\b\w*(?:year|yr)\w*|EXTRACT\s*\(\s*YEAR[^)]*\)(?:\s*::\s*\w+)?)\s*%\s*100\b", re.IGNORECASE
)
_YEAR_SHORT = re.compile(r"\bto_char\s*\([^,]+,\s*'[^']*(?<!Y)YY(?!Y)|strftime\(\s*['\"][^'\"]*%y")
_ID_WORDS = re.compile(r"number|code|ticket|folio|serial|seq|counter|ref|invoice", re.IGNORECASE)
_SMALL = re.compile(r"\b(SMALLINT|TINYINT|SmallInteger|SmallAutoField|smallint|tinyint|int2|Int16|SmallInt)\b")
_SMALL_CAPACITY = {"tinyint": 127}
_VARCHAR = re.compile(
    r"\b(?:VARCHAR|varchar|VarChar|CHARACTER VARYING|character varying|String|CharField|Char)\s*"
    r"\(\s*(?:max_length\s*=\s*)?(\d+)\s*\)|\bmax_length\s*=\s*(\d+)"
)
_WORD = re.compile(r"\b([A-Za-z_][A-Za-z0-9_]*)\b")
_TYPE_WORDS = {
    "alter", "column", "type", "add", "varchar", "string", "charfield", "char", "character", "varying", "mapped",
    "mapped_column", "models", "sa", "db", "str", "if", "not", "exists", "table", "max_length", "field",
    "optional", "nullable", "true", "false", "none", "default", "constr", "annotated", "self", "create", "smallint",
    "tinyint", "smallinteger", "int2", "int16", "integer", "int", "declare", "const", "let",
    "var", "val", "public", "private", "short", "unsigned", "null",
}
_LIMIT = re.compile(r"\bLIMIT\s+(\d+)\b(?!\s*OFFSET)", re.IGNORECASE)
_PAGED = re.compile(r"\bOFFSET\b|:after|after_key|cursor|>\s*:\w+|\bkeyset\b", re.IGNORECASE)
_JOB = re.compile(
    r"(?<![a-z])(?:daemons?|workers?|jobs?|cron|schedul\w*|tasks?|sweep\w*|cleanup|purge\w*|expir\w*|timeouts?|"
    r"poll\w*|consumers?|queues?|batch\w*|pending|reminders?|retry|retries|sync|ticks?|periodic|background)(?![a-z])"
)
_CAMEL = re.compile(r"(?<=[a-z0-9])(?=[A-Z])")
_COUNT_NEXT = re.compile(r"\bCOUNT\s*\(\s*\*?\s*\w*\s*\)\s*\+\s*1\b|\.count\(\s*\)\s*\+\s*1\b", re.IGNORECASE)
_DEF = re.compile(r"^\s*(?:async\s+)?def\s+(\w+)|^\s*(?:export\s+)?(?:async\s+)?function\s+(\w+)|^\s*fun\s+(\w+)")
_ROLLBACK = re.compile(r"(?:^|_)(?:down|downgrade|rollback|revert)(?:_|$)|^(?:down|downgrade|rollback)", re.I)
_MIGRATION_DIRS = {"migrations", "migration", "alembic", "versions", "migrate", "db_migrations"}
_FUNCTION_DEF = re.compile(r"\bCREATE\s+(?:OR\s+REPLACE\s+)?FUNCTION\s+(?:[\w{}\"]+\.)?\"?(\w+)", re.IGNORECASE)
_FUNCTION_END = re.compile(r"\$\w*\$\s*;|\bLANGUAGE\s+\w+\s*;")
_TABLE_DEF = re.compile(
    r"\b(?:CREATE\s+TABLE(?:\s+IF\s+NOT\s+EXISTS)?|ALTER\s+TABLE(?:\s+IF\s+EXISTS)?(?:\s+ONLY)?)\s+"
    r"(?:[\w{}\"]+\.)?\"?(\w+)",
    re.IGNORECASE,
)
_COLUMN_DEF = re.compile(
    r"\bALTER\s+COLUMN\s+\"?(\w+)\"?\s+(?:SET\s+DATA\s+)?TYPE\b|\bADD\s+COLUMN\s+(?:IF\s+NOT\s+EXISTS\s+)?\"?(\w+)"
    r"|^\s*\"?(\w+)\"?\s+(?:VARCHAR|CHARACTER\s+VARYING|TEXT|CHAR|SMALLINT|INTEGER|BIGINT|NUMERIC|INT)\b",
    re.IGNORECASE,
)
_VERSION = re.compile(r"^(\d[\d_]*)")
_DROP_TABLE = re.compile(r"\bDROP\s+TABLE\s+(?:IF\s+EXISTS\s+)?(?:[\w{}\"]+\.)?\"?(\w+)", re.IGNORECASE)
_CONTEXT = 12
_KINDS = ("truncating_pad", "two_digit_year", "short_identifier", "small_int", "fixed_batch", "count_next")


def floors() -> str:
    return "; ".join(f"{label} {floor}" for label, _, floor in _OUTSIDE)


def _digits(width: int) -> int:
    return 10 ** width - 1


def _job(name: str) -> bool:
    return bool(_JOB.search(_CAMEL.sub("_", name).lower()))


def _column(line: str, start: int) -> str:
    names = [name for name in _WORD.findall(line[:start]) if name.lower() not in _TYPE_WORDS]
    return names[-1] if names else ""


def _guarded(line: str, width: int) -> bool:
    bound = rf"(?:<\s*1{'0' * width}\b|<=\s*{'9' * width}\b|BETWEEN\s+\d+\s+AND\s+{'9' * width}\b)"
    return bool(re.search(rf"\bCASE\s+WHEN\b.*{bound}", line, re.IGNORECASE))


def _files(base: Path):
    if base.is_file():
        yield base
        return
    for folder, dirs, names in os.walk(base):
        dirs[:] = [name for name in dirs if name not in _SKIP_DIRS]
        for name in names:
            yield Path(folder, name)


def _version(path: Path) -> int:
    found = _VERSION.match(path.name)
    return int(found.group(1).replace("_", "")) if found else 0


def _scan(lines: list[str], path: str) -> tuple[list[dict[str, Any]], list[tuple[tuple[str, ...], int]]]:
    found: list[dict[str, Any]] = []
    definitions: list[tuple[tuple[str, ...], int]] = []
    function = ""
    sql_function = ""
    table = ""
    job_file = _job(path)

    def add(kind: str, number: int, **extra: Any) -> None:
        column = extra.get("column")
        key = ("function", sql_function.lower()) if sql_function else ("column", table.lower(), column.lower()) \
            if column and table else None
        found.append({"line": number, "kind": kind, "text": lines[number - 1].strip()[:140], "key": key, **extra})

    for number, line in enumerate(lines, 1):
        declared = _DEF.match(line)
        if declared:
            function = next(name for name in declared.groups() if name)
        if function and _ROLLBACK.search(function):
            continue
        created = _FUNCTION_DEF.search(line)
        if created:
            sql_function = created.group(1)
            definitions.append((("function", sql_function.lower()), number))
        named = _TABLE_DEF.search(line)
        if named:
            table = named.group(1)
        dropped = _DROP_TABLE.search(line)
        if dropped:
            definitions.append((("drop", dropped.group(1).lower()), number))
        column_def = _COLUMN_DEF.search(line)
        if column_def and table and not sql_function:
            name = next(group for group in column_def.groups() if group)
            definitions.append((("column", table.lower(), name.lower()), number))
        for match in _PAD.finditer(line):
            width = int(match.group(2))
            bounded = _RANDOM_BOUND.search(match.group(1))
            reachable = _digits(width) < _UNREACHABLE and not (bounded and int(bounded.group(1)) <= 10 ** width)
            growing = not _LITERAL.match(match.group(1))
            if match.group(3) in (None, "0", " ") and reachable and growing and not _guarded(line, width):
                add("truncating_pad", number, capacity=_digits(width))
        for match in _TO_CHAR.finditer(line):
            if _digits(len(match.group(2))) < _UNREACHABLE and not _LITERAL.match(match.group(1)):
                add("truncating_pad", number, capacity=_digits(len(match.group(2))))
        if _YEAR_MOD.search(line) or (_YEAR_SHORT.search(line) and _ID_WORDS.search(line)):
            add("two_digit_year", number, capacity="year 2099")
        for match in _VARCHAR.finditer(line):
            size = int(match.group(1) or match.group(2))
            name = _column(line, match.start())
            floor = next((floor for _, pattern, floor in _OUTSIDE if pattern.search(name)), 0)
            if size < floor and not _NOT_ISSUED.search(name):
                add("short_identifier", number, column=name, capacity=size)
        for match in _SMALL.finditer(line):
            name = _column(line, match.start())
            if name and _GROWING.search(name):
                add("small_int", number, column=name, capacity=_SMALL_CAPACITY.get(match.group(1).lower(), 32767))
        for match in _LIMIT.finditer(line):
            window = "\n".join(lines[max(0, number - _CONTEXT): number + 3])
            if int(match.group(1)) > 1 and (job_file or _job(function)) and not _PAGED.search(window):
                add("fixed_batch", number, capacity=int(match.group(1)), function=function)
        if _COUNT_NEXT.search(line) and _SELECT.search("\n".join(lines[max(0, number - 3): number])):
            add("count_next", number)
        if sql_function and _FUNCTION_END.search(line):
            sql_function = ""
    return found, definitions


def find_limits(path: str, exclude: str = "", detail: bool = False) -> dict[str, Any]:
    """Every hard capacity in code and schemas, by kind, with what it holds; places to look, not verdicts."""
    base = Path(path)
    limit = _DETAIL_LIMIT if detail else _SUMMARY_LIMIT
    fragments = _fragments(exclude)
    collected: list[dict[str, Any]] = []
    latest: dict[tuple[str, ...], tuple[int, str, int]] = {}
    scanned = 0
    for file in _files(base):
        if file.suffix.lower() not in _EXT or _vendored(file, fragments):
            continue
        rel = file.relative_to(base) if base.is_dir() else file
        if _EXERCISE.search(str(rel)):
            continue
        scanned += 1
        migration = any(part.lower() in _MIGRATION_DIRS for part in rel.parts[:-1])
        found, definitions = _scan(file.read_text(encoding="utf-8", errors="replace").splitlines(), str(rel))
        version = _version(rel)
        for finding in found:
            finding["position"] = (version, str(rel), finding["line"]) if migration else None
            collected.append({"file": str(rel), **({"migration": True} if migration else {}), **finding})
        if migration:
            for key, number in definitions:
                position = (version, str(rel), number)
                if key not in latest or (position[0], position[2]) > (latest[key][0], latest[key][2]):
                    latest[key] = position
    hits: dict[str, list[dict[str, Any]]] = {kind: [] for kind in _KINDS}
    superseded = one_off = 0
    for finding in collected:
        key, position = finding.pop("key"), finding.pop("position")
        if position and key is None and "column" not in finding:
            one_off += 1
            continue
        candidates = [latest.get(key)] if key and position else []
        if key and position and key[0] == "column":
            candidates.append(latest.get(("drop", key[1])))
        if any(newer and (newer[0] > position[0] or (newer[1] == position[1] and newer[2] > position[2]))
               for newer in candidates):
            superseded += 1
            continue
        hits[finding["kind"]].append(finding)
    in_migrations = sum(1 for items in hits.values() for item in items if item.get("migration"))
    return {
        "scanned_files": scanned,
        **{kind: hits[kind][:limit] for kind in _KINDS},
        **{f"{kind}_count": len(hits[kind]) for kind in _KINDS},
        "in_code": sum(len(items) for items in hits.values()) - in_migrations,
        "in_migrations": in_migrations,
        "superseded": superseded,
        "one_off": one_off,
        "detail": detail,
        "note": "Places to look, not verdicts. truncating_pad = lpad/rpad/to_char to a fixed width, which cuts a "
        "longer value instead of growing (a CASE that keeps the value under the width clears it); "
        "two_digit_year = a year reduced to two digits (% 100, YY), which wraps in 2100; short_identifier = a "
        f"length cap on a value that comes from outside or keeps growing, under its realistic floor ({floors()}); "
        "small_int = a 16-bit or 8-bit integer on a counter, total or id; "
        "fixed_batch = a LIMIT in a job or daemon with no paging, which handles only the first N rows each run; "
        "count_next = the next number taken from COUNT(*) + 1, which repeats once a row is deleted. Hits in "
        "migrations are marked: a later migration may have changed them in a way a scan cannot follow (a loop, "
        "dynamic SQL), so check the live schema. Not counted: definitions a later migration redefines "
        "(superseded), data statements a migration ran once (one_off), rollback functions, tests, seeds and "
        "fixtures, pads of a constant, and capacities of a billion and up. Lists are cut at the limit; the counts "
        "are complete; detail=true lists more. What to do with each: conventions('limits').",
    }
