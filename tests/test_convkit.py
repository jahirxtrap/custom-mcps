from __future__ import annotations

import shutil
import subprocess
import tempfile
from pathlib import Path

import pytest
from conftest import binary, server

KINDS = ("comment", "doc_lines", "doc_long", "doc_repeats_name", "doc_rationale")
KIND_ORDER = {"comment": 0, "doc_lines": 1, "doc_long": 1, "doc_rationale": 2, "doc_repeats_name": 3}


def guide(topic=""):
    return server("devkit").call("conventions", topic=topic)


def topics():
    return [line[2:].split(" (", 1)[0] for line in guide().splitlines() if line.startswith("- ")]


def digest():
    done = subprocess.run([str(binary("devkit")), "hook", "digest"], capture_output=True, text=True, encoding="utf-8")
    return done.stdout.rstrip("\n")


def commit_style(path="", count=30):
    return server("devkit").call("commit_style", path=str(path), count=count)


def find_hardcoded(path, allow=None, exclude=""):
    return server("devkit").call("find_hardcoded", path=str(path), allow=",".join(allow or []), exclude=exclude)


def find_inconsistent(path, rare=2, grid=4, exclude=""):
    return server("devkit").call("find_inconsistent", path=str(path), rare=rare, grid=grid, exclude=exclude)


def find_format(path, exclude="", detail=False):
    return server("devkit").call("find_format", path=str(path), exclude=exclude, detail=detail)


def find_duplication(path, window=6, exclude="", detail=False):
    return server("devkit").call("find_duplication", path=str(path), window=window, exclude=exclude, detail=detail)


def find_limits(path, exclude="", detail=False):
    return server("devkit").call("find_limits", path=str(path), exclude=exclude, detail=detail)


def find_comments(path, exclude="", detail=False):
    return server("devkit").call("find_comments", path=str(path), exclude=exclude, detail=detail)


def review_text(text, suffix):
    with tempfile.TemporaryDirectory() as folder:
        file = Path(folder) / f"sample{suffix}"
        file.write_bytes(text.encode("utf-8"))
        report = find_comments(file, detail=True)
    items = [{key: value for key, value in item.items() if key != "file"} for kind in KINDS for item in report[kind]]
    return sorted(items, key=lambda item: (item["line"], KIND_ORDER[item["kind"]]))


_HAS_GIT = shutil.which("git") is not None


def _make_repo(tmp_path):
    repo = tmp_path / "repo"
    repo.mkdir()

    def g(*args):
        subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True)

    g("init", "-q")
    g("config", "user.email", "x@y.z")
    g("config", "user.name", "x")
    (repo / "a.txt").write_text("a", encoding="utf-8")
    g("add", "-A")
    g("commit", "-q", "-m", "feat: first thing")
    (repo / "b.txt").write_text("b", encoding="utf-8")
    g("add", "-A")
    g("commit", "-q", "-m", "fix: second thing")
    return repo


def test_topics():
    found = topics()
    assert {"commit", "hardcoding", "spacing", "format", "patterns", "naming"} <= set(found)
    assert {"ssot", "boundaries", "scope", "data", "i18n", "runtime", "verify"} <= set(found)


def test_guide_commit_issue_footers():
    text = guide("commit")
    assert "Closes: #12" in text
    assert "Refs: #12" in text
    assert "closes only the first" in text
    assert "interpret-trailers" in text
    assert "BREAKING CHANGE" in text
    assert "Co-Authored-By" in text


def test_guide_multistore_principles():
    assert "No emoji or pictographs" in guide("code")
    assert "Each layer knows only the one below" in guide("boundaries")
    assert "Derived values are computed by the database" in guide("data")
    runtime = guide("runtime")
    assert "No console.* in the frontend" in runtime
    assert "State is a row, not a log line" in runtime
    patterns = guide("patterns")
    assert "response_model on EVERY endpoint" in patterns
    assert "diff IS the review" in patterns
    assert "regenerated, never authored" in patterns
    verify = guide("verify")
    assert "A silenced rule is not a passing rule" in verify
    assert "put it in the linter" in verify
    assert "touch no database" in verify


def test_guide_new_principles():
    assert "authoritative definition per fact" in guide("ssot")
    assert "exclusive capability" in guide("boundaries")
    assert "dead code" in guide("scope")
    assert "does production need this row" in guide("data")
    assert "while True: sleep(n); check()" in guide("runtime")
    assert "not evidence" in guide("verify")


def test_guide_limits_shares_the_floors_of_find_limits(tmp_path):
    text = guide("limits")
    assert "Pad to a minimum width, never to a maximum" in text
    assert "COUNT(*) + 1" in text and "page by keyset" in text and "year 2100" in text
    note = find_limits(str(tmp_path))["note"]
    floors = text.split("realistic floor: ")[1].split(". A tighter")[0]
    assert floors.startswith("people's names") and f"({floors})" in note


def test_guide_i18n_pluralization():
    text = guide("i18n")
    assert "key_one / key_other" in text
    assert "Intl.PluralRules" in text
    assert "Interpolate, never concatenate" in text
    assert "name_es / name_en" in text
    assert "camelCase names the KEY, never the suffix" in text
    assert "countOne" in text


def test_guide_never_mentions_an_envelope():
    assert all("envelope" not in guide(topic).lower() for topic in topics())
    patterns = guide("patterns")
    assert "returns its typed model directly" in patterns
    assert "response_model on EVERY endpoint" in patterns


def test_guide_index_topic_and_unknown():
    index = guide()
    assert "- commit (" in index and "- naming (" in index and "## commit" not in index
    assert len(index) < 3000
    one = guide("hardcoding")
    assert "## hardcoding" in one and "## commit" not in one
    assert guide("Commit ") == guide("commit")
    unknown = guide("commits")
    assert unknown.startswith("Unknown topic 'commits'.") and "Did you mean 'commit'?" in unknown
    assert len(unknown) < 400 and "## " not in unknown
    assert "Did you mean" not in guide("zzz")


def test_digest_carries_the_core_topics_only():
    text = digest()
    assert all(f"## {name}" in text for name in ("code", "commit", "ssot", "dry"))
    assert "## naming" not in text and "conventions(topic)" in text and "naming" in text


def test_find_hardcoded_flags(tmp_path):
    src = tmp_path / "src"
    src.mkdir()
    (src / "Screen.kt").write_text("val c = Color(0xFFAA1133)\nval s = 16.dp\n", encoding="utf-8")
    markup = '<div className="bg-blue-500" style={{padding: "12px"}}>#ffffff</div>\n'
    (src / "ui.tsx").write_text(markup, encoding="utf-8")
    (src / "themes.ts").write_text('export const c = "#ffffff"\n', encoding="utf-8")
    report = find_hardcoded(str(src))
    files = {h["file"] for h in report["hits"]}
    assert any("Screen.kt" in f for f in files)
    assert any("ui.tsx" in f for f in files)
    assert not any("themes.ts" in f for f in files)
    kinds = {k for h in report["hits"] for k in h["kinds"]}
    assert {"color-literal", "size", "raw-tailwind"} <= kinds


def test_find_hardcoded_skips_vendored(tmp_path):
    vendor = tmp_path / "node_modules"
    vendor.mkdir()
    (vendor / "lib.ts").write_text('const c = "#ffffff"\n', encoding="utf-8")
    assert find_hardcoded(str(tmp_path))["scanned_files"] == 0


def test_find_hardcoded_skips_token_folder_and_vendored_components(tmp_path):
    tokens = tmp_path / "theme" / "themes"
    tokens.mkdir(parents=True)
    (tokens / "brand.ts").write_text('export const bg = "#1B1E24"\n', encoding="utf-8")
    ui = tmp_path / "app" / "components" / "ui" / "badge"
    ui.mkdir(parents=True)
    (ui / "index.tsx").write_text('const c = "#ffffff"\n', encoding="utf-8")
    mine = tmp_path / "app" / "screens"
    mine.mkdir(parents=True)
    (mine / "Home.tsx").write_text('const c = "#ffffff"\n', encoding="utf-8")

    report = find_hardcoded(str(tmp_path))
    files = {hit["file"] for hit in report["hits"]}
    assert any("Home.tsx" in f for f in files)
    assert not any("brand.ts" in f for f in files)
    assert not any("badge" in f for f in files)


def test_find_hardcoded_exclude_fragment(tmp_path):
    data = tmp_path / "data" / "shared"
    data.mkdir(parents=True)
    (data / "dump.ts").write_text('const c = "#ffffff"\n', encoding="utf-8")
    assert find_hardcoded(str(tmp_path))["hit_count"] == 1
    assert find_hardcoded(str(tmp_path), exclude="data/")["hit_count"] == 0


def test_find_inconsistent_reads_utility_classes(tmp_path):
    src = tmp_path / "src"
    src.mkdir()
    markup = (
        '<Box className="gap-md px-lg py-md">\n'
        '<Text className="gap-md px-lg text-sm">x</Text>\n'
        '<View className="gap-xxl gap-x-md space-y-lg" />\n'
    )
    (src / "Screen.tsx").write_text(markup, encoding="utf-8")
    report = find_inconsistent(str(src), rare=1)
    used = dict(report["utility_spacing"]["values"])
    assert used["md"] == 4
    assert used["lg"] == 3
    assert "x" not in used and "y" not in used
    assert "xxl" in report["utility_spacing"]["outliers"]
    assert dict(report["utility_text"]["values"])["sm"] == 1


def test_find_inconsistent(tmp_path):
    src = tmp_path / "src"
    src.mkdir()
    kt = "Spacer(Modifier.height(8.dp))\nrow(16.dp)\nText(fontSize = 13.sp)\nfoo(5.dp)\n"
    (src / "Screen.kt").write_text(kt, encoding="utf-8")
    (src / "ui.tsx").write_text('<div className="p-[13px]">x</div>\n', encoding="utf-8")
    report = find_inconsistent(str(src), rare=1, grid=4)
    spacing = dict(report["spacing"]["values"])
    assert {"8", "16", "5"} <= set(spacing)
    assert "5" in report["spacing"]["off_grid"]
    assert "13" in dict(report["text_size"]["values"])
    assert report["arbitrary"] and "p-[13px]" in report["arbitrary"][0]["text"]


def test_find_format(tmp_path):
    src = tmp_path / "src"
    src.mkdir()
    java = (
        "package com.x;\n"
        "import java.util.List;\n"
        "import java.util.Map;\n"
        "class Foo {\n"
        "    List<String> a = new java.util.ArrayList<>();\n"
        "}\n"
    )
    (src / "Foo.java").write_text(java, encoding="utf-8")
    (src / "two.json").write_text('{\n  "a": 1\n}\n', encoding="utf-8")
    (src / "four.json").write_text('{\n    "a": 1\n}\n', encoding="utf-8")
    (src / "b.json").write_text('{\n  "b": 2\n}\n', encoding="utf-8")
    report = find_format(str(src))
    assert any("ArrayList" in h["match"] for h in report["inline_fqn"])
    assert any(u["name"] == "Map" for u in report["unused_imports"])
    assert report["json_style"]["majority"] == "2sp"
    assert any("four.json" in o["file"] for o in report["json_style"]["outliers"])
    assert (report["unused_import_count"], report["json_style"]["outlier_count"], report["detail"]) == (1, 1, False)


def test_find_format_cuts_lists_but_keeps_counts(tmp_path):
    src = tmp_path / "src"
    src.mkdir()
    imports = "".join(f"import x.y.Thing{i};\n" for i in range(30))
    (src / "Many.java").write_text(f"package p;\n{imports}class Many {{}}\n", encoding="utf-8")
    summary = find_format(str(src))
    assert (len(summary["unused_imports"]), summary["unused_import_count"]) == (25, 30)
    assert len(find_format(str(src), detail=True)["unused_imports"]) == 30


def test_find_duplication(tmp_path):
    src = tmp_path / "src"
    src.mkdir()
    block = "\n".join(f"line content number {i} here" for i in range(6))
    (src / "a.py").write_text(block + "\nunique a\n", encoding="utf-8")
    (src / "b.py").write_text("unique b\n" + block + "\n", encoding="utf-8")
    report = find_duplication(str(src), window=6)
    assert report["duplicate_blocks"] >= 1
    assert report["files"] == {"a.py": 1, "b.py": 1} and report["detail"] is False
    assert len(report["blocks"][0]["sample"]) <= 120


def test_find_duplication_summary_and_detail(tmp_path):
    src = tmp_path / "src"
    src.mkdir()
    for index in range(12):
        block = "\n".join(f"block {index} line {i} with content" for i in range(6))
        for copy in range(7):
            (src / f"f{index}_{copy}.py").write_text(block + "\n", encoding="utf-8")
    summary = find_duplication(str(src), window=6)
    assert summary["duplicate_blocks"] == 12 and len(summary["blocks"]) == 10
    assert all(len(block["occurrences"]) == 5 for block in summary["blocks"])
    assert len(summary["files"]) == 10
    detail = find_duplication(str(src), window=6, detail=True)
    assert len(detail["blocks"]) == 12 and all(len(block["occurrences"]) == 7 for block in detail["blocks"])


def _capacities(report, kind, field="capacity"):
    return sorted(hit[field] for hit in report[kind])


def test_find_limits_flags_each_capacity_and_what_it_holds(tmp_path):
    (tmp_path / "migrations").mkdir()
    (tmp_path / "app").mkdir()
    (tmp_path / "tests").mkdir()
    (tmp_path / "migrations" / "001_tickets.sql").write_text(
        "CREATE TABLE ticket (\n"
        "    ticket_number VARCHAR(15),\n"
        "    contact_email VARCHAR(320),\n"
        "    status VARCHAR(10),\n"
        "    retry_count SMALLINT\n"
        ");\n"
        "CREATE OR REPLACE FUNCTION next_ticket() RETURNS text AS $$\n"
        "BEGIN\n"
        "    v_year := EXTRACT(YEAR FROM CURRENT_DATE)::INTEGER % 100;\n"
        "    RETURN lpad(v_year::text, 2, '0') || lpad(v_counter::text, 5, '0');\n"
        "END;\n"
        "$$ LANGUAGE plpgsql;\n",
        encoding="utf-8",
    )
    (tmp_path / "app" / "worker.py").write_text(
        "def drain_pending(db):\n    return db.execute('SELECT id FROM outbox WHERE sent = false LIMIT 20')\n",
        encoding="utf-8",
    )
    (tmp_path / "app" / "feed.py").write_text(
        "def recent(db):\n    return db.execute('SELECT id FROM post ORDER BY id DESC LIMIT 20')\n", encoding="utf-8"
    )
    (tmp_path / "app" / "dao.py").write_text(
        "def next_code(db):\n    return db.scalar('SELECT COUNT(*) + 1 FROM product')\n\n\n"
        "def label(n):\n    return str(n).zfill(5)\n",
        encoding="utf-8",
    )
    (tmp_path / "app" / "report.sql").write_text(
        "SELECT CASE WHEN n < 100000 THEN lpad(n::text, 5, '0') ELSE n::text END FROM ticket;\n"
        "SELECT to_char(seq, 'FM0000') FROM ticket;\n"
        "SELECT lpad('7', 3, '0'), to_char(42, '000');\n",
        encoding="utf-8",
    )
    (tmp_path / "tests" / "test_codes.py").write_text("CODE = \"lpad(n::text, 3, '0')\"\n", encoding="utf-8")

    report = find_limits(str(tmp_path))
    assert report["scanned_files"] == 5
    assert _capacities(report, "truncating_pad") == [99, 9999, 99999]
    assert [hit["capacity"] for hit in report["two_digit_year"]] == ["year 2099"]
    assert [(hit["column"], hit["capacity"]) for hit in report["short_identifier"]] == [("ticket_number", 15)]
    assert [(hit["column"], hit["capacity"]) for hit in report["small_int"]] == [("retry_count", 32767)]
    assert [(hit["function"], hit["capacity"]) for hit in report["fixed_batch"]] == [("drain_pending", 20)]
    assert [hit["file"].replace("\\", "/") for hit in report["count_next"]] == ["app/dao.py"]
    assert (report["in_migrations"], report["in_code"], report["superseded"]) == (5, 3, 0)
    assert all(hit.get("migration") for hit in report["two_digit_year"])
    assert "conventions('limits')" in report["note"]

    (tmp_path / "migrations" / "002_unbounded.sql").write_text(
        "ALTER TABLE ticket ALTER COLUMN ticket_number TYPE TEXT;\n"
        "CREATE OR REPLACE FUNCTION next_ticket() RETURNS text AS $$\n"
        "BEGIN\n"
        "    RETURN EXTRACT(YEAR FROM CURRENT_DATE)::text || v_counter::text;\n"
        "END;\n"
        "$$ LANGUAGE plpgsql;\n"
        "UPDATE ticket SET code = lpad(code, 5, '0');\n",
        encoding="utf-8",
    )
    fixed = find_limits(str(tmp_path))
    assert _capacities(fixed, "truncating_pad") == [9999]
    assert (fixed["two_digit_year_count"], fixed["short_identifier_count"], fixed["small_int_count"]) == (0, 0, 1)
    assert (fixed["superseded"], fixed["one_off"]) == (4, 1)


def test_find_limits_follows_drops_and_skips_rollbacks(tmp_path):
    versions = tmp_path / "versions"
    versions.mkdir()
    (versions / "0001_legacy.py").write_text(
        "def upgrade():\n"
        "    op.execute('CREATE TABLE legacy (order_number VARCHAR(10))')\n\n\n"
        "def downgrade():\n"
        "    op.execute('ALTER TABLE legacy ALTER COLUMN order_number TYPE VARCHAR(8)')\n",
        encoding="utf-8",
    )
    assert _capacities(find_limits(str(tmp_path)), "short_identifier") == [10]
    (versions / "0002_drop.py").write_text("def upgrade():\n    op.execute('DROP TABLE legacy')\n", encoding="utf-8")
    dropped = find_limits(str(tmp_path))
    assert (dropped["short_identifier_count"], dropped["superseded"]) == (0, 1)
    assert find_limits(str(tmp_path), exclude="versions")["scanned_files"] == 0


def test_find_limits_cuts_lists_but_keeps_counts(tmp_path):
    lines = "".join(f"SELECT lpad(code_{i}::text, 4, '0');\n" for i in range(30))
    (tmp_path / "codes.sql").write_text(lines, encoding="utf-8")
    summary = find_limits(str(tmp_path))
    assert (len(summary["truncating_pad"]), summary["truncating_pad_count"]) == (25, 30)
    assert len(find_limits(str(tmp_path), detail=True)["truncating_pad"]) == 30


@pytest.mark.skipif(not _HAS_GIT, reason="git not available")
def test_commit_style(tmp_path):
    report = commit_style(str(_make_repo(tmp_path)), 30)
    assert report["sampled"] == 2
    assert "feat" in report["prefixes"] and "fix" in report["prefixes"]
    assert report["conventional_percent"] == 100.0


@pytest.mark.skipif(not _HAS_GIT, reason="git not available")
def test_commit_style_takes_any_folder_inside_the_repo(tmp_path):
    repo = _make_repo(tmp_path)
    inner = repo / "src"
    inner.mkdir()
    report = commit_style(str(inner), 30)
    assert report["sampled"] == 2 and report["path"] == str(inner)
    assert "error" in commit_style(str(tmp_path / "nowhere"), 30)


def test_review_text_python_reads_comments_and_docstrings():
    text = (
        '"""Tokens read from a theme."""\n'
        "import re  # noqa: F401\n"
        "# The API rejects a body over this size\n"
        "LIMIT = 10  # bytes\n"
        'MARK = "# not a comment"\n'
        "\n\n"
        "def read_tokens(path):\n"
        '    """Read the tokens."""\n'
        "    return path\n\n\n"
        "def parse(text):\n"
        '    """Parse the text.\n\n    Handles both layouts.\n    """\n'
        "    return text\n\n\n"
        "def load(cache):\n"
        '    """Warm the cache first, because the first read is slow."""\n'
        "    return cache\n\n\n"
        "def measure(pairs):\n"
        '    """Contrast ratio of every pair, failures first."""\n'
        "    return pairs\n\n\n"
        "@tool\n"
        "def described():\n"
        '    """Measure the tree.\n\n    The client shows this text, because it is the tool description.\n    """\n'
        "    return 1\n"
        "# first of a block\n"
        "# second of a block\n\n\n"
        "def storages():\n"
        '    """Every account\'s secure storage folder, keyed by the config dir it runs with, '
        'empty for the primary one, as a dict."""\n'
        "    return {}\n"
    )
    found = review_text(text, ".py")
    assert [(item["line"], item["kind"]) for item in found] == [
        (3, "comment"), (4, "comment"), (9, "doc_repeats_name"), (14, "doc_lines"), (22, "doc_rationale"),
        (38, "comment"), (43, "doc_long"),
    ]
    assert found[1]["text"] == "LIMIT = 10  # bytes" and found[2]["name"] == "read_tokens"
    assert found[-2]["lines"] == 2 and found[0]["lines"] == 1 and found[-1]["chars"] == 114


def test_review_text_typescript_doc_blocks_and_directives():
    text = (
        "// @ts-expect-error legacy\n"
        "// Datacenter IPs get a captcha from YouTube; cookies\n"
        "// are the way around it.\n"
        'const url = "http://example.com";\n'
        "/** Reads tokens. */\n"
        "export function readTokens() {}\n"
        "/**\n * Pads a node so its height lands on a whole pixel.\n * Keeps what follows still.\n */\n"
        "export function pad() {}\n"
        "/** Keeps every child height on a whole device pixel. */\n"
        "export const settle = () => {};\n"
        "{/* layout */}\n"
    )
    found = review_text(text, ".tsx")
    assert [(item["line"], item["kind"], item.get("lines")) for item in found] == [
        (2, "comment", 2), (5, "doc_repeats_name", None), (7, "doc_lines", 2), (14, "comment", 1),
    ]


def test_review_text_markup_sql_and_unknown_files():
    svelte = "<!-- svelte-ignore a11y -->\n<!-- header -->\n<div></div>\n"
    assert [item["line"] for item in review_text(svelte, ".svelte")] == [2]
    assert [item["line"] for item in review_text("-- name: get_user\n-- the slow one\nselect 1;\n", ".sql")] == [2]
    assert review_text("# Title\n", ".md") == []


def test_find_comments_counts_a_tree_and_skips_vendored(tmp_path):
    (tmp_path / "a.py").write_text("# why\nx = 1\n", encoding="utf-8")
    (tmp_path / "b.kt").write_text("/** Builds the row. */\nfun buildRow() = 1\n", encoding="utf-8")
    (tmp_path / "node_modules").mkdir()
    (tmp_path / "node_modules" / "c.js").write_text("// vendored\n", encoding="utf-8")
    report = find_comments(str(tmp_path))
    assert report["scanned_files"] == 2
    assert report["comment_count"] == 1 and report["comment"][0]["file"] == "a.py"
    assert report["doc_repeats_name_count"] == 1 and report["doc_repeats_name"][0]["name"] == "buildRow"
    assert report["doc_lines_count"] == 0 and report["doc_rationale_count"] == 0


def test_review_text_leaves_migration_markers_alone():
    dbmate = "-- migrate:up\ncreate table item (id bigint);\n\n-- migrate:down\ndrop table item;\n"
    assert review_text(dbmate, ".sql") == []
    goose = "-- +goose Up\n-- +goose StatementBegin\nselect 1;\n-- +goose StatementEnd\n-- +goose Down\n"
    assert review_text(goose, ".sql") == []
    liquibase = "--liquibase formatted sql\n--changeset jahir:1\ncreate table t (id int);\n--rollback drop table t;\n"
    assert review_text(liquibase, ".sql") == []
    assert [item["line"] for item in review_text("-- migrate:up\n-- the slow one\nselect 1;\n", ".sql")] == [2]


def test_review_text_leaves_tool_pragmas_alone_in_every_family():
    tsx = (
        "/* eslint-disable react-hooks/set-state-in-effect */\n"
        "{/* eslint-disable-next-line @next/next/no-img-element */}\n"
        "/* global window */\n"
        "/* istanbul ignore next */\n"
        "/*! preserved banner */\n"
        "// @vitest-environment jsdom\n"
        "/** @type {import('next').NextConfig} */\n"
        "const nextConfig = {};\n"
        "// SPDX-License-Identifier: MIT\n"
        "//# sourceMappingURL=app.js.map\n"
        "// a real comment\n"
    )
    assert [item["text"] for item in review_text(tsx, ".tsx")] == ["// a real comment"]
    assert [item["text"] for item in review_text("/* global background */\na { color: red; }\n", ".css")] == [
        "/* global background */"
    ]
    python = "x = 1  # pyright: ignore[reportUnknownMemberType]\ny = 2  # nosec\n# %%\nz = 3  # real\n"
    assert [item["line"] for item in review_text(python, ".py")] == [4]
    gdscript = "# gdlint: disable=max-line-length\n#warning-ignore-all:return_value_discarded\n# real\nvar a = 1\n"
    assert [item["line"] for item in review_text(gdscript, ".gd")] == [3]


def test_review_text_reads_pep723_metadata_as_data():
    script = (
        "# /// script\n"
        "# requires-python = \">=3.11\"\n"
        "# dependencies = [\n"
        "#   \"requests\",\n"
        "# ]\n"
        "# ///\n"
        "import requests\n"
        "# real comment\n"
    )
    assert [item["line"] for item in review_text(script, ".py")] == [8]


def test_review_text_skips_generated_files_but_not_files_that_mention_generation():
    next_env = (
        '/// <reference types="next" />\nimport "./.next/types/routes.d.ts";\n\n'
        "// NOTE: This file should not be edited\n// see https://nextjs.org/docs for more information.\n"
    )
    assert review_text(next_env, ".ts") == []
    assert review_text("# Auto-generated API stub. Do not edit.\n# comment\nvar a = 1\n", ".gd") == []
    header = "/**\n * Generated from manifest.py\n * Do not edit manually.\n */\nexport const a = 1;\n"
    assert review_text(header, ".ts") == []
    script = '#!/usr/bin/env python3\n"""\nCreate a migration file with auto-generated timestamp ID.\n"""\n# real\n'
    assert [item["kind"] for item in review_text(script, ".py")] == ["comment"]


def test_review_text_reads_go_doc_and_svelte_component_as_docstrings():
    go = (
        "// ReadTokens reads the tokens.\n"
        "func ReadTokens() {}\n\n"
        "// Package loader scans mods.\n"
        "// It reads every loader.\n"
        "package loader\n\n"
        "// stray note\n\n"
        "var x = 1\n"
    )
    found = review_text(go, ".go")
    assert [(item["line"], item["kind"]) for item in found] == [
        (1, "doc_repeats_name"), (4, "doc_lines"), (8, "comment"),
    ]
    svelte = "<!-- @component Row of the device list. -->\n<!-- section -->\n<div></div>\n"
    assert [(item["line"], item["kind"]) for item in review_text(svelte, ".svelte")] == [(2, "comment")]
