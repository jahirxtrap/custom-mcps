from __future__ import annotations

import json

import pytest

TOOLS = ["check_format", "completeness", "find_unused", "i18n_guide", "locale_diff"]


def _write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data), encoding="utf-8")


@pytest.fixture(scope="module")
def i18n(rust_server):
    return rust_server("i18n")


@pytest.fixture
def flat(tmp_path):
    folder = tmp_path / "locales"
    _write(folder / "en.json", {"COMMON": {"SAVE": "Save", "HELLO": "Hi {name}"}, "BYE": "Bye"})
    _write(folder / "xx.json", {"COMMON": {"SAVE": "value", "HELLO": "value"}, "EXTRA": "x"})
    return folder


@pytest.fixture
def namespaced(tmp_path):
    folder = tmp_path / "ns-locales"
    _write(folder / "en" / "common.json", {"save": "Save", "cancel": "Cancel"})
    _write(folder / "en" / "cart.json", {"units_one": "{{count}} unit", "units_other": "{{count}} units"})
    _write(folder / "xx" / "common.json", {"save": "value", "cancel": "value"})
    _write(folder / "xx" / "cart.json", {
        "units_one": "{{count}} value", "units_many": "{{count}} values", "units_other": "{{count}} values",
    })
    return folder


def test_i18n_registers_its_tools(i18n):
    assert i18n.tools() == TOOLS
    assert i18n.info()["serverInfo"]["name"] == "i18n"


def test_locale_diff_flat(i18n, flat):
    report = i18n.call("locale_diff", path=str(flat))
    assert (report["base"], report["layout"], report["all_in_sync"]) == ("en", "flat", False)
    assert report["diff"]["xx"]["missing"] == ["BYE"] and report["diff"]["xx"]["extra"] == ["EXTRA"]


def test_locale_diff_extra_plural_form_is_not_a_diff(i18n, namespaced):
    report = i18n.call("locale_diff", path=str(namespaced))
    entry = report["diff"]["xx"]
    assert report["layout"] == "namespaced" and report["all_in_sync"] is True
    assert entry["missing"] == entry["extra"] == entry["plural_mismatch"] == []


def test_locale_diff_flags_plural_mismatch(i18n, tmp_path):
    _write(tmp_path / "loc" / "en" / "cart.json", {"units_one": "unit", "units_other": "units"})
    _write(tmp_path / "loc" / "xx" / "cart.json", {"units": "value"})
    mismatch = i18n.call("locale_diff", path=str(tmp_path / "loc"))["diff"]["xx"]["plural_mismatch"]
    assert mismatch == [{"key": "cart:units", "base": ["one", "other"], "locale": [""]}]


def test_completeness(i18n, flat, namespaced):
    assert i18n.call("completeness", path=str(flat))["completeness"]["xx"]["percent"] == 66.7
    assert i18n.call("completeness", path=str(namespaced))["completeness"]["xx"]["percent"] == 100.0


def test_check_format(i18n, flat, namespaced):
    report = i18n.call("check_format", path=str(flat))
    assert report["ok"] is False
    issue = {"locale": "xx", "key": "COMMON.HELLO", "expected": ["{name}"], "found": []}
    assert report["placeholder_issues"] == [issue]
    assert i18n.call("check_format", path=str(namespaced))["ok"] is True


def test_find_unused(i18n, tmp_path):
    _write(tmp_path / "loc" / "en.json", {"USED": "u", "DEAD": "d"})
    (tmp_path / "src").mkdir()
    (tmp_path / "src" / "app.tsx").write_text('const x = t("USED"); const y = t("MISSING");', encoding="utf-8")
    report = i18n.call("find_unused", path=str(tmp_path / "loc"), src=str(tmp_path / "src"))
    assert (report["used_not_declared"], report["declared_not_used"]) == (["MISSING"], ["DEAD"])


def test_find_unused_counts_keys_named_in_code_and_built_from_prefixes(i18n, tmp_path):
    keys = {"TITLE": "t", "REASON_DISK": "d", "REASON_NET": "n", "FILES_ONE": "f", "FILES_OTHER": "fs",
            "TYPE_FORK": "k", "DEAD": "x"}
    _write(tmp_path / "loc" / "en.json", keys)
    _write(tmp_path / "loc" / "ru.json", {**keys, "FILES_FEW": "f", "FILES_MANY": "f"})
    (tmp_path / "src").mkdir()
    (tmp_path / "src" / "View.svelte").write_text(
        '<script>\nconst labels = { title: "TITLE" };\nconst reason = t(`REASON_${code}`);\n'
        'plural("FILES", n);\nkeyed("TYPE_", name);\n</script>\n',
        encoding="utf-8",
    )
    report = i18n.call("find_unused", path=str(tmp_path / "loc"), src=str(tmp_path / "src"))
    assert (report["declared_not_used"], report["referenced"]) == (["DEAD"], 6)
    assert i18n.call("locale_diff", path=str(tmp_path / "loc"))["all_in_sync"] is True


def test_find_unused_resolves_namespaces_plurals_and_catalogue(i18n, namespaced, tmp_path):
    (tmp_path / "src").mkdir()
    source = 't("save"); t("cart:units", { count }); t("cart:gone");'
    (tmp_path / "src" / "app.tsx").write_text(source, encoding="utf-8")
    report = i18n.call("find_unused", path=str(namespaced), src=str(tmp_path / "src"))
    assert report["default_namespace"] == "common"
    assert report["used_not_declared"] == ["cart:gone"] and report["declared_not_used"] == []


def test_find_unused_ignore_list_and_custom_patterns(i18n, namespaced, tmp_path):
    (tmp_path / "src").mkdir()
    (tmp_path / "src" / "Item.java").write_text('Component.translatable("cart:units_one");', encoding="utf-8")
    ignored = i18n.call("find_unused", path=str(namespaced), src=str(tmp_path / "src"),
                    ignore="cart:units_one, cart:units_other")
    assert ignored["declared_not_used"] == []
    patterns = json.dumps([r'translatable\(\s*"([^"]+)"'])
    custom = i18n.call("find_unused", path=str(namespaced), src=str(tmp_path / "src"), patterns=patterns)
    assert custom["used"] == 1 and custom["declared_not_used"] == []


def test_missing_locales_and_broken_files(i18n, tmp_path):
    assert i18n.call("locale_diff", path=str(tmp_path / "none")) == {
        "error": "no locales found", "path": str(tmp_path / "none"),
    }
    (tmp_path / "bad").mkdir()
    (tmp_path / "bad" / "en.json").write_text("{not json", encoding="utf-8")
    assert "en.json" in i18n.call("check_format", path=str(tmp_path / "bad"))


def test_guide(i18n):
    text = i18n.call("i18n_guide")
    assert text.startswith("# i18n conventions") and "Interpolate, never concatenate" in text
