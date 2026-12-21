from __future__ import annotations

import pytest

TOOLS = [
    "check_access", "check_json", "check_structure", "decompile_guide", "find_symbol", "list_mods", "loader_sync",
    "mod_info",
]
CODE = "package com.x;\nclass Foo {}\n"
STALE = "package com.x;\nclass Foo { int stale; }\n"


@pytest.fixture(scope="module")
def modkit(rust_server):
    return rust_server("modkit")


def _make_mod(root, mod_name, modid, version, java_version, *, sync=True, java_in_common=False, bad_json=False):
    folder = root / mod_name / f"{modid}-{version}-multi"
    folder.mkdir(parents=True)
    (folder / "settings.gradle").write_text("include 'fabric'\n", encoding="utf-8")
    (folder / "build.gradle").write_text("subprojects {}\n", encoding="utf-8")
    (folder / "gradle.properties").write_text(
        f"mod_id={modid}\njavaVersion={java_version}\nminecraft_version={version}\n", encoding="utf-8"
    )
    for loader in ("fabric", "forge", "neoforge"):
        java = folder / loader / "src" / "main" / "java" / "com" / "x"
        java.mkdir(parents=True)
        (java / "Foo.java").write_text(STALE if loader == "forge" and not sync else CODE, encoding="utf-8")
    lang = folder / "common" / "src" / "main" / "resources" / "assets" / modid / "lang"
    lang.mkdir(parents=True)
    body = '{\n  "key": "value"\n}'
    (lang / "en_us.json").write_bytes((body + "\n" if bad_json else body).encode("utf-8"))
    if java_in_common:
        common = folder / "common" / "src" / "main" / "java" / "com" / "x"
        common.mkdir(parents=True)
        (common / "Bad.java").write_text("package com.x;\nclass Bad {}\n", encoding="utf-8")
    return folder


def _resources(folder, loader):
    path = folder / loader / "src" / "main" / "resources"
    path.mkdir(parents=True, exist_ok=True)
    return path


def _add_at(folder, loader):
    meta = _resources(folder, loader) / "META-INF"
    meta.mkdir(parents=True, exist_ok=True)
    (meta / "accesstransformer.cfg").write_text("public net.x.Y z\n", encoding="utf-8")


@pytest.fixture
def workspace(tmp_path):
    _make_mod(tmp_path, "Foo Mod", "foomod", "26.1.2", 25)
    _make_mod(tmp_path, "Foo Mod", "foomod", "26.2", 25)
    _make_mod(tmp_path, "Bar Mod", "barmod", "1.21.11", 21, sync=False, java_in_common=True, bad_json=True)
    return tmp_path


def test_modkit_registers_all_tools(modkit):
    assert modkit.tools() == TOOLS


def test_list_mods_orders_versions_and_picks_the_latest(modkit, workspace):
    mods = modkit.call("list_mods", root=str(workspace))
    assert [mod["mod"] for mod in mods] == ["Bar Mod", "Foo Mod"]
    foo = mods[1]
    assert [version["version"] for version in foo["versions"]] == ["26.1.2", "26.2"]
    assert foo["latest"]["dir"] == "foomod-26.2-multi"


def test_mod_info_reads_properties_and_the_expected_java(modkit, workspace):
    info = modkit.call("mod_info", path=str(workspace / "Foo Mod" / "foomod-26.1.2-multi"))
    assert (info["mc_version"], info["expected_java"], info["properties"]["mod_id"]) == ("26.1.2", 25, "foomod")
    assert info["loaders"] == ["fabric", "forge", "neoforge"]


def test_loader_sync_detects_drift(modkit, workspace):
    drift = modkit.call("loader_sync", path=str(workspace / "Bar Mod" / "barmod-1.21.11-multi"))
    assert drift["differing"] == ["com/x/Foo.java"] and drift["differing_count"] == 1
    assert modkit.call("loader_sync", path=str(workspace / "Foo Mod" / "foomod-26.2-multi"))["differing"] == []


def test_check_structure(modkit, workspace, tmp_path):
    report = modkit.call("check_structure", path=str(workspace / "Bar Mod" / "barmod-1.21.11-multi"))
    assert report["ok"] is False and any("common" in issue for issue in report["issues"])
    mismatch = modkit.call("check_structure", path=str(_make_mod(tmp_path, "Baz", "baz", "26.2", 21)))
    assert any("Java 25" in issue for issue in mismatch["issues"])


def _prefixed(folder, modid):
    bad = folder / "fabric" / "src" / "main" / "java" / "com" / "x" / "Bad.java"
    bad.parent.mkdir(parents=True, exist_ok=True)
    bad.write_text(f"package com.x;\nclass Bad {{ int {modid}$field; }}\n", encoding="utf-8")


def test_check_structure_mixins_parity_and_modid_prefix(modkit, tmp_path):
    folder = _make_mod(tmp_path, "Mix", "mix", "26.2", 25)
    _make_mod(tmp_path, "Plain", "plain", "26.2", 25)
    _make_mod(tmp_path, "Other", "other", "26.2", 25)
    (_resources(folder, "fabric") / "mix.mixins.json").write_text("{}", encoding="utf-8")
    _prefixed(folder, "mix")
    report = modkit.call("check_structure", path=str(folder))
    assert "forge missing mix.mixins.json (other loaders have it)" in report["issues"]
    assert any("'mix$' prefix" in issue and "2 of 2" in issue for issue in report["issues"])
    assert report["conventions"]["modid_prefix"] == {"value": False, "agree": 2, "of": 2}


def test_conventions_come_from_the_workspace_not_from_a_fixed_rule(modkit, tmp_path):
    for name in ("alpha", "beta", "gamma"):
        project = tmp_path / name
        (project / "common" / "src" / "main" / "java" / "com" / name).mkdir(parents=True)
        (project / "common" / "src" / "main" / "java" / "com" / name / "Shared.java").write_text("class Shared {}\n")
        for loader in ("fabric", "neoforge"):
            (project / loader / "src" / "main" / "java").mkdir(parents=True)
        (project / "settings.gradle.kts").write_text('include("common")\n', encoding="utf-8")
        (project / "build.gradle.kts").write_text("plugins {}\n", encoding="utf-8")
        (project / "gradle.properties").write_text(f"mod_id={name}\nminecraft_version=1.21.1\n", encoding="utf-8")
        lang = project / "common" / "src" / "main" / "resources" / "assets" / name / "lang"
        lang.mkdir(parents=True)
        for locale in ("en_us", "es_es"):
            (lang / f"{locale}.json").write_bytes(b'{"a": "b"}\n')
        _prefixed(project, name)
    gamma = tmp_path / "gamma" / "common" / "src" / "main" / "resources" / "assets" / "gamma" / "lang"
    (gamma / "de_de.json").write_bytes(b'{"a": "b"}')
    mods = modkit.call("list_mods", root=str(tmp_path))
    assert [(mod["mod"], mod["latest"]["version"], mod["latest"]["loaders"]) for mod in mods] == [
        ("alpha", "1.21.1", ["fabric", "neoforge"]), ("beta", "1.21.1", ["fabric", "neoforge"]),
        ("gamma", "1.21.1", ["fabric", "neoforge"]),
    ]
    structure = modkit.call("check_structure", path=str(tmp_path / "gamma"))
    assert structure["issues"] == [] and structure["conventions"]["java_in_common"]["value"] is True
    json_report = modkit.call("check_json", path=str(tmp_path / "gamma"))
    assert json_report["conventions"]["trailing_newline"]["value"] is True
    assert [violation["problems"] for violation in json_report["violations"]] == [["no trailing newline"]]


def test_check_json(modkit, workspace):
    report = modkit.call("check_json", path=str(workspace / "Bar Mod" / "barmod-1.21.11-multi"))
    assert report["clean"] is False and report["violations"][0]["problems"] == ["trailing newline"]
    assert modkit.call("check_json", path=str(workspace / "Foo Mod" / "foomod-26.2-multi"))["clean"] is True


def test_find_symbol(modkit, workspace):
    report = modkit.call("find_symbol", path=str(workspace / "Foo Mod" / "foomod-26.2-multi"), symbol="class Foo")
    assert report["count"] == 3 and report["hits"][0] == {
        "loader": "fabric", "file": "fabric/src/main/java/com/x/Foo.java", "line": 2, "text": "class Foo {}",
    }


def test_check_access(modkit, tmp_path):
    parity = _make_mod(tmp_path, "Acc", "acc", "26.2", 25)
    (_resources(parity, "fabric") / "acc.aw").write_bytes(b"accessWidener\tv2\tofficial\n")
    _add_at(parity, "forge")
    report = modkit.call("check_access", path=str(parity))
    assert report["has_aw"] is True and report["ok"] is False
    assert any("neoforge missing" in issue for issue in report["issues"])

    header = _make_mod(tmp_path, "Acc2", "acc2", "26.2", 25)
    (_resources(header, "fabric") / "acc2.aw").write_bytes(b"accessWidener\tv1\tnamed\n")
    _add_at(header, "forge")
    _add_at(header, "neoforge")
    assert any("expects v2/official" in issue for issue in modkit.call("check_access", path=str(header))["issues"])
    assert modkit.call("check_access", path=str(_make_mod(tmp_path, "No", "noacc", "26.2", 25)))["ok"] is True


def test_decompile_guide(modkit):
    assert "minecraft-dev" in modkit.call("decompile_guide").lower()
    assert "net.neoforged" in modkit.call("decompile_guide", topic="neoforge")
    assert modkit.call("decompile_guide", topic="nope").startswith("Unknown topic 'nope'.")
