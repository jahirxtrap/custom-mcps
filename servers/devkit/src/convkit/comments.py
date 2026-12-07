"""Comments and docstrings that break the no-comments convention, found per comment family."""
from __future__ import annotations

import ast
import io
import re
import tokenize
from pathlib import Path
from typing import Any

from .analyze import _DETAIL_LIMIT, _SUMMARY_LIMIT, _fragments, _vendored

_HASH_EXT = (".gd", ".sh", ".ps1")
_SLASH_EXT = (
    ".java", ".kt", ".kts", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".rs", ".go", ".cs", ".dart",
    ".swift", ".c", ".h", ".cpp", ".hpp", ".css", ".scss", ".less",
)
_MARKUP_EXT = (".html", ".svelte", ".vue")
_SQL_EXT = (".sql",)
_JS_EXT = (".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".svelte", ".vue")
_RAW_DIRECTIVE = re.compile(
    r"^(?:#!|#\[|#requires|#region|#endregion|#(?:include|define|if|ifdef|ifndef|endif|else|elif|pragma|undef|error"
    r"|import)\b|/// ?<reference|//go:|//line |//export |//nolint|// ?\+build|(?://|/\*)# sourceMappingURL|/\*!"
    r"|<!DOCTYPE|<!--\s*\[if|<!\[endif|<!--\s*#|--sql\b)",
    re.IGNORECASE,
)
_TOOL_WORDS = {
    "hash": r"noqa\b|type:|pragma\b|fmt:|pylint:|ruff:|mypy:|isort:|pyright:|pyre-|nosec\b|flake8:|pytype:|yapf:"
    r"|autopep8:|codespell:|ty:|pyrefly:|shellcheck\b|gdlint|gdformat|warning-ignore|%%|-\*-|vim:|coding[:=]",
    "slash": r"eslint|prettier-ignore|stylelint-|biome-ignore|oxlint|tslint:|jshint|deno-lint-ignore|deno-fmt-ignore"
    r"|istanbul ignore|[cv]8 ignore|@ts-|@jsx|@vitest-environment|@jest-environment|@refresh|@flow\b|webpack\w+\s*:"
    r"|@vite-ignore|svelte-ignore|noinspection|@formatter:|ktlint-|checkstyle:|nopmd|nosonar|nolint|clang-format"
    r"|iwyu pragma|cppcheck-suppress|resharper |swiftlint:|swiftformat:|ignore:|ignore_for_file:|coverage:ignore"
    r"|region\b|endregion\b|@license|@preserve",
    "js": r"globals?\s|exported\s",
    "markup": r"svelte-ignore|prettier-ignore|eslint|htmlmin:",
    "sql": r"migrate:(?:up|down)|\+goose\s|\+migrate\s|liquibase formatted sql|changeset\s|rollback\b|precondition"
    r"|atlas:|name:|noqa\b|sqlfluff:|squawk-ignore",
}
_SPDX = r"spdx-(?:license-identifier|filecopyrighttext):"
_TOOLS = {family: re.compile(rf"(?:{words}|{_SPDX})", re.IGNORECASE) for family, words in _TOOL_WORDS.items()}
_MARKERS = (("{/*", "slash"), ("/*", "slash"), ("//", "slash"), ("<!--", "markup"), ("--", "sql"), ("#", "hash"))
_TYPE_TAG = re.compile(
    r"^@(?:type|satisfies|typedef|callback|import|template|enum|jsx\w*|license|preserve|vitest-environment"
    r"|jest-environment)\b"
)
_SCRIPT_METADATA = re.compile(r"(?m)^# /// [a-zA-Z0-9-]+$\s(?:^#(?:| .*)$\s)+^# ///$")
_GENERATED = re.compile(r"@generated|do not edit|should not be edited|auto-?generated (?:file|code)\b", re.IGNORECASE)
_GENERATED_HEADER = 10
_COMMENT_START = ("#", "//", "/*", "*", "<!--", "--", '"""', "'''")
_GO_DECLARATION = re.compile(r"^(?:func|type|var|const|package)\b")
_COMPONENT = "@component"
_RATIONALE = re.compile(
    r"\b(?:because|so that|to avoid|in order to|due to|workaround|hack|todo|fixme)\b|note:", re.IGNORECASE
)
_DECLARED = re.compile(
    r"\b(?:class|interface|object|fun|fn|function|def|struct|enum|trait|type|record|val|var|let|const|mod|func)"
    r"\s+([A-Za-z_]\w*)"
)
_NAMED = re.compile(r"([A-Za-z_]\w*)\s*(?:\(|=|:|;)")
_WORD = re.compile(r"[A-Z]?[a-z]+|[A-Z]+(?![a-z])")
_DOC_WORD = re.compile(r"[A-Za-z]+")
_STOP = {
    "the", "a", "an", "of", "to", "for", "and", "or", "in", "on", "its", "this", "that", "it", "is", "are",
    "be", "with", "by", "from", "as", "at", "one", "all", "every", "each", "into", "under", "over",
    "return", "returns", "get", "gets", "set", "sets", "given", "when", "if", "then",
}
_DOC_MARKERS = ("/**", "*/", "///", "//!", "##")
_MATCH_PREFIX = 4
_CLIP = 120
_DOC_MAX = 100
_KINDS = ("comment", "doc_lines", "doc_long", "doc_repeats_name", "doc_rationale")


def families(suffix: str) -> set[str]:
    """The comment families a file extension carries; empty when the check does not read that file."""
    suffix = suffix.lower()
    js = {"js"} if suffix in _JS_EXT else set()
    if suffix == ".py":
        return {"python"}
    if suffix == ".gd":
        return {"hash", "gddoc"}
    if suffix == ".go":
        return {"slash", "godoc"}
    if suffix in _HASH_EXT:
        return {"hash"}
    if suffix in _SLASH_EXT:
        return {"slash"} | js
    if suffix in _MARKUP_EXT:
        return {"markup", "slash"} | js
    if suffix in _SQL_EXT:
        return {"sql", "slash"}
    return set()


def _directive(stripped: str, kinds: set[str]) -> bool:
    """Whether a comment line is an instruction a tool reads rather than prose for a reader."""
    if _RAW_DIRECTIVE.match(stripped):
        return True
    for marker, family in _MARKERS:
        if stripped.startswith(marker) and family in kinds:
            body = stripped[len(marker):].lstrip("*! ").strip()
            checked = (family, "js") if family == "slash" and "js" in kinds else (family,)
            return any(_TOOLS[name].match(body) for name in checked)
    return False


def _generated(lines: list[str]) -> bool:
    return any(
        line.strip().startswith(_COMMENT_START) and _GENERATED.search(line) for line in lines[:_GENERATED_HEADER]
    )


def _clip(text: str) -> str:
    text = text.strip()
    return text if len(text) <= _CLIP else text[: _CLIP - 1] + "…"


def _same_word(a: str, b: str) -> bool:
    return a == b or (min(len(a), len(b)) >= _MATCH_PREFIX and (a.startswith(b) or b.startswith(a)))


def repeats_name(doc: str, name: str) -> bool:
    """Whether every content word of the docstring is already in the name it describes."""
    identifier = [word.lower() for word in _WORD.findall(name)]
    content = [word.lower() for word in _DOC_WORD.findall(doc) if word.lower() not in _STOP]
    return bool(content) and bool(identifier) and all(
        any(_same_word(word, part) for part in identifier) for word in content
    )


def _doc_findings(content: list[str], line: int, name: str, source_line: str) -> list[dict[str, Any]]:
    findings: list[dict[str, Any]] = []
    text = _clip(source_line)
    joined = " ".join(content)
    if len(content) > 1:
        findings.append({"line": line, "kind": "doc_lines", "lines": len(content), "name": name, "text": text})
    elif len(joined) > _DOC_MAX:
        findings.append({"line": line, "kind": "doc_long", "chars": len(joined), "name": name, "text": text})
    if _RATIONALE.search(joined):
        findings.append({"line": line, "kind": "doc_rationale", "name": name, "text": text})
    if name and repeats_name(joined, name):
        findings.append({"line": line, "kind": "doc_repeats_name", "name": name, "text": text})
    return findings


def _declared_name(lines: list[str], start: int) -> str:
    for line in lines[start:]:
        stripped = line.strip()
        declared = _DECLARED.search(stripped)
        if not stripped or (stripped.startswith(("@", "}", ")", "]")) and not declared):
            continue
        match = declared or _NAMED.search(stripped)
        return match.group(1) if match else ""
    return ""


def _comment_blocks(numbers: list[int], lines: list[str]) -> list[dict[str, Any]]:
    findings: list[dict[str, Any]] = []
    previous_whole = -1
    for number in numbers:
        whole = lines[number - 1].lstrip().startswith("#")
        if whole and previous_whole == number - 1:
            findings[-1]["lines"] += 1
        else:
            findings.append({"line": number, "kind": "comment", "lines": 1, "text": _clip(lines[number - 1])})
        previous_whole = number if whole else -1
    return findings


def _metadata_lines(text: str) -> set[int]:
    covered: set[int] = set()
    for match in _SCRIPT_METADATA.finditer(text):
        first = text.count("\n", 0, match.start()) + 1
        covered.update(range(first, first + match.group(0).count("\n") + 1))
    return covered


def _python(text: str, lines: list[str]) -> list[dict[str, Any]]:
    metadata = _metadata_lines(text)
    try:
        numbers = [
            token.start[0]
            for token in tokenize.generate_tokens(io.StringIO(text).readline)
            if token.type == tokenize.COMMENT
            and token.start[0] not in metadata
            and not _directive(token.string, {"hash"})
        ]
        findings = _comment_blocks(numbers, lines)
    except (tokenize.TokenError, SyntaxError):
        findings = _by_lines(lines, {"hash"})
    try:
        tree = ast.parse(text)
    except (SyntaxError, ValueError):
        return findings
    for node in ast.walk(tree):
        if not isinstance(node, (ast.Module, ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)):
            continue
        doc = ast.get_docstring(node, clean=False)
        if doc is None or getattr(node, "decorator_list", None):
            continue
        line = node.body[0].lineno
        content = [item.strip() for item in doc.splitlines() if item.strip()]
        findings.extend(_doc_findings(content, line, getattr(node, "name", ""), lines[line - 1]))
    return sorted(findings, key=lambda item: item["line"])


def _block_end(lines: list[str], start: int, opener: int, closer: str) -> int:
    if closer in lines[start].strip()[opener:]:
        return start
    for index in range(start + 1, len(lines)):
        if closer in lines[index]:
            return index
    return len(lines) - 1


def _run(lines: list[str], start: int, prefix: str) -> int:
    index = start
    while index + 1 < len(lines) and lines[index + 1].strip().startswith(prefix):
        index += 1
    return index


def _doc_content(raw: list[str]) -> list[str]:
    content = []
    for item in raw:
        stripped = item.strip()
        for marker in _DOC_MARKERS:
            stripped = stripped.replace(marker, " ")
        stripped = stripped.strip().lstrip("*").strip()
        if stripped:
            content.append(stripped)
    return content


def _doc_prefix(stripped: str, kinds: set[str]) -> str | None:
    if "slash" in kinds and stripped.startswith(("///", "//!")):
        return stripped[:3]
    if "gddoc" in kinds and stripped.startswith("##"):
        return "##"
    return None


def _comment_end(lines: list[str], index: int, stripped: str, kinds: set[str]) -> int | None:
    if "slash" in kinds and stripped.startswith("{/*"):
        return _block_end(lines, index, 3, "*/")
    if "slash" in kinds and stripped.startswith("/*"):
        return _block_end(lines, index, 2, "*/")
    if "markup" in kinds and stripped.startswith("<!--"):
        return _block_end(lines, index, 4, "-->")
    if "slash" in kinds and stripped.startswith("//"):
        return _run(lines, index, "//")
    if "hash" in kinds and stripped.startswith("#"):
        return _run(lines, index, "#")
    if "sql" in kinds and stripped.startswith("--"):
        return _run(lines, index, "--")
    return None


def _component_doc(lines: list[str], index: int, stripped: str, kinds: set[str]) -> int | None:
    if "markup" not in kinds or not stripped.startswith("<!--"):
        return None
    if not stripped[4:].lstrip().startswith(_COMPONENT):
        return None
    return _block_end(lines, index, 4, "-->")


def _component_content(raw: list[str]) -> list[str]:
    cleaned = (item.replace("<!--", " ").replace("-->", " ").replace(_COMPONENT, " ").strip() for item in raw)
    return [item for item in cleaned if item]


def _go_doc(lines: list[str], index: int, stripped: str, kinds: set[str]) -> int | None:
    if "godoc" not in kinds or not stripped.startswith("//") or stripped.startswith("///"):
        return None
    end = _run(lines, index, "//")
    following = lines[end + 1].strip() if end + 1 < len(lines) else ""
    return end if _GO_DECLARATION.match(following) else None


def _by_lines(lines: list[str], kinds: set[str]) -> list[dict[str, Any]]:
    findings: list[dict[str, Any]] = []
    index = 0
    while index < len(lines):
        stripped = lines[index].strip()
        if not stripped or _directive(stripped, kinds):
            index += 1
            continue
        number = index + 1
        component = _component_doc(lines, index, stripped, kinds)
        if component is not None:
            findings.extend(_doc_findings(_component_content(lines[index : component + 1]), number, "", lines[index]))
            index = component + 1
            continue
        go_doc = _go_doc(lines, index, stripped, kinds)
        if go_doc is not None:
            content = [line.strip()[2:].strip() for line in lines[index : go_doc + 1] if line.strip()[2:].strip()]
            findings.extend(_doc_findings(content, number, _declared_name(lines, go_doc + 1), lines[index]))
            index = go_doc + 1
            continue
        doc_prefix = _doc_prefix(stripped, kinds)
        if "slash" in kinds and stripped.startswith("/**") and not stripped.startswith("/**/"):
            end = _block_end(lines, index, 3, "*/")
        elif doc_prefix:
            end = _run(lines, index, doc_prefix)
        else:
            end = None
        if end is not None:
            content = _doc_content(lines[index : end + 1])
            if not (content and _TYPE_TAG.match(content[0])):
                findings.extend(_doc_findings(content, number, _declared_name(lines, end + 1), lines[index]))
            index = end + 1
            continue
        end = _comment_end(lines, index, stripped, kinds)
        if end is None:
            index += 1
            continue
        findings.append({"line": number, "kind": "comment", "lines": end - index + 1, "text": _clip(lines[index])})
        index = end + 1
    return findings


def review_text(text: str, suffix: str) -> list[dict[str, Any]]:
    """Every comment, plus each docstring that is long, repeats its name or carries rationale."""
    kinds = families(suffix)
    if not kinds:
        return []
    lines = text.splitlines()
    if _generated(lines):
        return []
    if "python" in kinds:
        return _python(text, lines)
    return _by_lines(lines, kinds)


def find_comments(path: str, exclude: str = "", detail: bool = False) -> dict[str, Any]:
    """Comments and convention-breaking docstrings across a tree, by kind, with complete counts."""
    base = Path(path)
    limit = _DETAIL_LIMIT if detail else _SUMMARY_LIMIT
    fragments = _fragments(exclude)
    hits: dict[str, list[dict[str, Any]]] = {kind: [] for kind in _KINDS}
    scanned = 0
    for file in (base.rglob("*") if base.is_dir() else [base]):
        if not file.is_file() or _vendored(file, fragments) or not families(file.suffix):
            continue
        scanned += 1
        rel = str(file.relative_to(base)) if base.is_dir() else str(file)
        for finding in review_text(file.read_text(encoding="utf-8", errors="replace"), file.suffix):
            hits[finding["kind"]].append({"file": rel, **finding})
    return {
        "scanned_files": scanned,
        **{kind: hits[kind][:limit] for kind in _KINDS},
        **{f"{kind}_count": len(hits[kind]) for kind in _KINDS},
        "detail": detail,
        "note": "comment = a comment line or block, except what a tool reads: linter and type-checker "
        "pragmas in line or block form, migration markers (dbmate, goose, sql-migrate, Liquibase, Atlas), "
        "PEP 723 script metadata, JSDoc type annotations, shebangs, attributes, SPDX lines and source maps; "
        "doc_lines = a docstring over one line; doc_long = a one-line docstring over 100 characters; "
        "doc_repeats_name = a docstring whose words are all in the name it describes; doc_rationale = a "
        "docstring explaining why. A generated file (a header saying do not edit, @generated) is not read. "
        "Python is read with its tokenizer and ast, the other families (// and /* */, <!-- -->, --, #) by "
        "line; Go doc comments and Svelte @component blocks count as docstrings. The docstring of a "
        "decorated definition is data for the decorator (a tool's or a route's description) and is not "
        "checked. Lists are cut at the limit; the counts are complete; detail=true lists more.",
    }
