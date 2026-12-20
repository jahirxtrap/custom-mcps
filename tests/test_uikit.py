from __future__ import annotations

import json

import pytest

TOOLS = [
    "bundle_mockup", "check_contrast", "check_mockup", "contrast", "design_guide", "find_pairs", "read_tokens",
    "review_context",
]
PNG = b"\x89PNG\r\n\x1a\n" + b"\x00" * 16
WOFF2 = b"wOF2" + b"\x00" * 16
SPRITE = (
    '<?xml version="1.0"?>\n<svg xmlns="http://www.w3.org/2000/svg">'
    '<symbol id="bell" viewBox="0 0 24 24"><path d="M1 1h2"/></symbol></svg>'
)


@pytest.fixture(scope="module")
def uikit(rust_server):
    return rust_server("uikit")


def _write(path, content):
    path.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(content, bytes):
        path.write_bytes(content)
    else:
        path.write_text(content, encoding="utf-8")
    return path


def test_uikit_registers_its_tools(uikit):
    assert uikit.tools() == TOOLS


def test_contrast_parses_every_notation_and_rounds_like_wcag(uikit):
    assert uikit.call("contrast", front="#000000", back="#ffffff") == {
        "front": "#000000", "back": "#ffffff", "ratio": 21.0, "aa_text": True, "aa_large": True, "aaa_text": True,
    }
    assert uikit.call("contrast", front="#767676", back="#fff")["ratio"] == 4.54
    assert uikit.call("contrast", front="#777777", back="#ffffff")["aa_text"] is False
    assert uikit.call("contrast", front="rgb(255, 255, 255)", back="hsl(0, 0%, 100%)")["front"] == "#ffffff"
    assert uikit.call("contrast", front="oklch(0% 0 0)", back="oklch(100% 0 0)")["ratio"] == 21.0
    assert uikit.call("contrast", front="#00000080", back="#fff")["front"] == "#00000080"
    assert "error" in uikit.call("contrast", front="nope", back="#fff")


def test_read_tokens_reads_source_objects_pack_json_and_css(uikit, tmp_path):
    _write(tmp_path / "brand.ts", (
        'export const t = {\n  light: {\n    surface: "#FFFFFF",\n    text: "#0F1111",\n    muted: "#555555",\n  },\n'
        '  dark: {\n    surface: "#15181E",\n    text: "#F4F6F8",\n    muted: "#999999",\n  },\n};\n'
    ))
    _write(tmp_path / "pack" / "night.json", json.dumps({"kind": "night", "accent": "#3f51b5", "colors": {
        "background": "#0a0a0a", "on-background": "#ededed", "line": "#333333"}}))
    _write(tmp_path / "tokens.css", ":root { --surface: #ffffff; --text: #111111; --line: #dddddd; }\n"
                                    ".dark { --surface: #0a0a0a; --text: #eeeeee; --line: #222222; }\n")
    read = uikit.call("read_tokens", path=str(tmp_path))
    assert set(read["themes"]) == {"light", "dark", "night", "tokens", "tokens:dark"}
    assert read["themes"]["dark"]["surface"] == [21.0, 24.0, 30.0, 1.0]
    assert "accent" in read["themes"]["night"]
    assert read["sources"]["night"].endswith("night.json")
    single = uikit.call("read_tokens", path=str(tmp_path / "tokens.css"))
    assert set(single["themes"]) == {"tokens", "dark"}


def test_find_pairs_reads_names_variant_maps_and_classes(uikit, tmp_path):
    tokens = _write(tmp_path / "theme.json", json.dumps({"kind": "light", "colors": {
        "surface": "#ffffff", "on-surface": "#111111", "primary": "#2563eb", "primarySoft": "#d6e2ff",
        "danger": "#e11d48", "danger-soft": "#ffe4e6", "text-muted": "#666666"}}))
    src = tmp_path / "src"
    _write(src / "Card.tsx", '<Box className="bg-app-surface text-app-text-muted p-md">x</Box>\n'
                             '<Box className="bg-app-primary-soft text-app-primary" />\n')
    _write(src / "badge.tsx", "const style = tva({ variants: { variant: {\n      danger: 'bg-app-danger-soft',\n"
                              "} } });\nconst textStyle = tva({ parentVariants: { variant: {\n"
                              "      danger: 'text-app-danger',\n} } });\n")
    found = uikit.call("find_pairs", path=str(tokens), src=str(src), prefix="app")
    pairs = {(entry["front"], entry["back"]): entry for entry in found}
    assert pairs[("on-surface", "surface")]["source"] == "named on-*"
    assert pairs[("text-muted", "surface")]["source"] == "used together"
    assert pairs[("text-muted", "surface")]["where"][0].startswith("Card.tsx:")
    assert pairs[("primary", "primarySoft")]["source"] == "used together"
    assert pairs[("danger", "danger-soft")]["variant"] == "badge.danger"
    assert [(entry["front"], entry["back"]) for entry in uikit.call("find_pairs", path=str(tokens))] == [
        ("on-surface", "surface"),
    ]


def test_check_contrast_reports_failures_decorative_tokens_and_borders(uikit, tmp_path):
    _write(tmp_path / "theme" / "dark.json", json.dumps({"kind": "dark", "colors": {
        "background": "#0a0a0a", "surface": "#15181e", "on-surface": "#2a2f38", "text": "#f4f6f8"}}))
    report = uikit.call("check_contrast", path=str(tmp_path / "theme"))
    failure = report["report"]["dark"]["failures"][0]
    assert report["all_pass"] is False and report["themes"] == ["dark"]
    assert failure["front"] == "on-surface" and failure["back"] == "surface"
    assert failure["ratio"] < 4.5 and failure["required"] == 4.5

    decorative = _write(tmp_path / "t.json", json.dumps({"kind": "dark", "colors": {
        "logo": "#1a1a1a", "on-logo": "#1b1b1b", "surface": "#000000", "text": "#ffffff"}}))
    assert uikit.call("check_contrast", path=str(decorative))["report"]["dark"]["pairs"] == 0
    asked = uikit.call("check_contrast", path=str(decorative), include_decorative=True)
    assert asked["report"]["dark"]["pairs"] == 1

    border = _write(tmp_path / "b.json", json.dumps({"kind": "light", "colors": {
        "border": "#949494", "on-border": "#ffffff", "surface": "#ffffff"}}))
    row = uikit.call("check_contrast", path=str(border))["report"]["light"]["measured"][0]
    assert row["required"] == 3.0 and row["kind"] == "ui"

    empty = _write(tmp_path / "empty.ts", "export const label = 'nothing to measure here';\n")
    assert "error" in uikit.call("check_contrast", path=str(empty))


def test_review_context_finds_clears_and_ignores(uikit, tmp_path):
    _write(tmp_path / "loud" / "Panel.tsx", '<Button onPress={() => deleteItem(id)}>x</Button>\n'
                                            'const save = useMutation(api.save);\n'
                                            'return <Text>{error.message}</Text>;\n')
    _write(tmp_path / "loud" / "Empty.tsx", "<Box><Text>No results found</Text></Box>\n")
    signals = uikit.call("review_context", path=str(tmp_path / "loud"))["signals"]
    assert signals["destructive_without_confirm"]["count"] >= 1
    assert signals["status_without_feedback"]["count"] >= 1
    assert signals["raw_error_shown"]["count"] >= 1
    assert any("No results found" in hit["text"] for hit in signals["text_outside_i18n"]["hits"])

    _write(tmp_path / "safe" / "Safe.tsx", (
        "const onDelete = () => removeItem(id);\nconst busy = isPending;\n"
        "const ask = () => ConfirmDialog.open();\nconst save = useMutation(api.save);\n"
    ))
    safe = uikit.call("review_context", path=str(tmp_path / "safe"))["signals"]
    assert safe["destructive_without_confirm"]["count"] == 0 and safe["status_without_feedback"]["count"] == 0

    _write(tmp_path / "translated" / "Ok.tsx", '<Text>{t("empty.results")}</Text>\n')
    _write(tmp_path / "translated" / "i18n" / "Copy.tsx", "<Text>No results found</Text>\n")
    assert uikit.call("review_context", path=str(tmp_path / "translated"))["signals"]["text_outside_i18n"]["count"] == 0
    assert uikit.result("review_context", path=str(tmp_path / "missing")).is_error


def test_design_guide_topics_and_aliases(uikit):
    index = uikit.call("design_guide")
    assert index.startswith("Interface guide topics: heuristics, laws, contrast, targets, tokens, mockup")
    assert "Nielsen" in uikit.call("design_guide", topic="heuristics")
    assert uikit.call("design_guide", topic="nielsen") == uikit.call("design_guide", topic="heuristics")
    assert uikit.call("design_guide", topic=" WCAG ") == uikit.call("design_guide", topic="contrast")
    mockup = uikit.call("design_guide", topic="redesign")
    assert "ask the user first" in mockup and "check_mockup" in mockup
    assert "Unknown topic 'nope'" in uikit.call("design_guide", topic="nope")


def _web_app(tmp_path):
    app = tmp_path / "web"
    dependencies = {"@lucide/svelte": "^1", "@fontsource-variable/inter": "^5"}
    _write(app / "package.json", json.dumps({"dependencies": dependencies}))
    _write(app / "src" / "app.css", ":root { --surface: #15181e; --text-body-md: 0.875rem; --radius-panel: 12px;\n"
           "  --font-sans: 'Inter Variable', sans-serif; --shadow-float: 0 4px 12px rgb(0 0 0 / 0.3); }\n"
           ".row { padding: 8px 12px; height: 52px; border-radius: 6px; }\n")
    _write(app / "tailwind.config.js", (
        "export default { theme: { fontFamily: { sans: ['Inter Variable', 'sans-serif'],\n"
        "  mono: ['JetBrains Mono', 'monospace'] } } }\n"
    ))
    _write(app / "src" / "Panel.svelte", '<script>import X from "@lucide/svelte/icons/x";</script>\n'
           '<div class="flex gap-2 px-3 h-8 rounded-lg text-sm shadow-sm"><X size={16} /></div>\n')
    return app


def _compose_app(tmp_path):
    app = tmp_path / "android"
    _write(app / "app" / "build.gradle.kts", 'implementation("androidx.compose.material:material-icons-extended")\n')
    _write(app / "app" / "src" / "Theme.kt", (
        "val Surface = Color(0xFF15181E)\nval CornerPanel = 12.dp\nval Gap = 8.dp\n"
        "val Body = TextStyle(fontSize = 14.sp, fontFamily = FontFamily(Font(R.font.inter)))\n"
    ))
    _write(app / "app" / "src" / "Row.kt", (
        "Row(Modifier.padding(16.dp).height(52.dp).clip(RoundedCornerShape(CornerPanel)))\n"
        "Icon(Icons.Default.Add, null)\n"
    ))
    return app


def test_check_mockup_reads_web_and_compose_apps_the_same_way(uikit, tmp_path):
    web = uikit.call("check_mockup", mockup="<p>x</p>", path=str(_web_app(tmp_path)))["app_design"]
    assert web["colors"] == 2 and web["variables"] == 5
    assert web["fonts"] == ["inter", "jetbrains mono"]
    assert web["lengths"] == {"spacing": 2, "size": 2, "type": 1, "radius": 3}
    assert web["shadows"] == 2 and web["icons"] == ["@lucide/svelte", "lucide"]
    android = uikit.call("check_mockup", mockup="<p>x</p>", path=str(_compose_app(tmp_path)))["app_design"]
    assert android["colors"] == 1 and android["fonts"] == ["inter"]
    assert android["lengths"]["type"] == 1 and android["lengths"]["spacing"] == 1
    assert android["icons"] == ["material-icons"]


def test_check_mockup_reports_only_what_the_app_never_uses(uikit, tmp_path):
    app = _web_app(tmp_path)
    mockup = _write(tmp_path / "mock.html", (
        '<link href="https://unpkg.com/lucide@latest/dist/lucide.css" rel="stylesheet">\n'
        '<script src="https://kit.fontawesome.com/abc.js"></script>\n'
        "<style>:root { --bg: #15181e; --mine: #c084fc; }\n"
        ".card { background: var(--bg); color: var(--surface); border: 1px solid var(--ghost);\n"
        "  outline-color: var(--scripted); caret-color: var(--flagged);\n"
        "  font: 500 14px/20px 'Inter Variable', sans-serif; padding: 8px 13px; border-radius: 7px;\n"
        "  width: 1180px; height: 52px; box-shadow: 0 1px 2px #00000040; }\n"
        ".title { font-family: 'Comic Neue', Roboto, sans-serif; font-size: 17px; margin-top: 300px; }\n"
        ".pill { font-family: ui-monospace, Consolas, monospace; border-radius: 999px; }</style>\n"
        '<div class="card rounded-xl p-2 gap-5"></div>\n'
        '<script>el.style.cssText = "--scripted:" + tint; el.style.setProperty("--flagged", tint);</script>\n'
    ))
    report = uikit.call("check_mockup", mockup=str(mockup), path=str(app))
    findings = report["findings"]
    assert report["mockup"] == "mock.html"
    assert [item["value"] for item in findings["colors"]] == ["#c084fc"]
    assert findings["variables"] == [{"value": "--ghost"}]
    assert [item["value"] for item in findings["fonts"]] == ["comic neue"]
    assert findings["spacing"] == [
        {"value": 13.0, "count": 1, "closest": 12.0},
        {"value": 20.0, "count": 1, "closest": 12.0},
    ]
    assert findings["type"] == [{"value": 17.0, "count": 1, "closest": 14.0}]
    assert findings["radius"] == [{"value": 7.0, "count": 1, "closest": 6.0}]
    assert "size" not in findings and "shadows" not in findings
    assert findings["icons"] == [{"value": "fontawesome", "count": 1}]
    assert report["total"] == 8

    html = "<style>.row { padding: 16px; height: 52px; border-radius: 12px; font-size: 14px; margin: 9px; }</style>"
    compose = uikit.call("check_mockup", mockup=html, path=str(_compose_app(tmp_path)))
    assert compose["findings"] == {"spacing": [{"value": 9.0, "count": 1, "closest": 8.0}]} and compose["total"] == 1


def test_check_mockup_reads_the_linked_stylesheets_of_a_mockup_file(uikit, tmp_path):
    app = tmp_path / "app"
    _write(app / "tokens.css", ":root { --surface: #15181e; --radius-md: 8px; }\n")
    folder = tmp_path / "mock"
    _write(folder / "index.html", '<link rel="stylesheet" href="style.css"><div class="card"></div>\n')
    _write(folder / "style.css", '@import "base.css";\n.card { border-radius: 7px; }\n')
    _write(folder / "base.css", ".card { color: #c084fc; }\n")
    report = uikit.call("check_mockup", mockup=str(folder / "index.html"), path=str(app))
    assert report["findings"]["radius"] == [{"value": 7.0, "count": 1, "closest": 8.0}]
    assert [item["value"] for item in report["findings"]["colors"]] == ["#c084fc"]


def _local_mockup(tmp_path):
    folder = tmp_path / "mock"
    _write(folder / "index.html", (
        "<!doctype html><html><head>\n"
        '<link rel="icon" href="img/icon.png">\n'
        '<link rel="preconnect" href="https://fonts.gstatic.com">\n'
        '<link rel="stylesheet" href="css/app.css" media="screen">\n'
        '<script src="js/early.js"></script>\n'
        '<script defer src="js/app.js"></script>\n'
        "</head><body style=\"background:url('img/bg.png')\">\n"
        '<img src="img/logo.png" srcset="img/logo.png 1x, img/logo@2x.png 2x" alt="">\n'
        '<svg><use href="img/icons.svg#bell"></use></svg>\n'
        "<p>Hello</p>\n"
        "</body></html>\n"
    ))
    _write(folder / "css" / "app.css", '@import "tokens.css";\n.card { background: url(../img/bg.png); }\n')
    _write(folder / "css" / "tokens.css", (
        '@font-face { font-family: "App"; src: url("../fonts/app.woff2") format("woff2"); }\n'
        ":root { --surface: #111111; }\n"
    ))
    _write(folder / "js" / "early.js", "window.early = 1;\n")
    _write(folder / "js" / "app.js", 'document.body.dataset.ready = "1";\nfetch("data.json");\n')
    _write(folder / "data.json", "{}")
    for name in ("icon.png", "bg.png", "logo.png", "logo@2x.png"):
        _write(folder / "img" / name, PNG)
    _write(folder / "img" / "icons.svg", SPRITE)
    _write(folder / "fonts" / "app.woff2", WOFF2)
    return folder


def test_bundle_inlines_every_local_resource_and_verifies_the_result(uikit, tmp_path):
    folder = _local_mockup(tmp_path)
    original = (folder / "index.html").read_bytes()
    report = uikit.call("bundle_mockup", mockup=str(folder / "index.html"))
    out = folder / "index.bundle.html"
    assert report["written"] and report["out"] == str(out.resolve())
    assert (folder / "index.html").read_bytes() == original
    html = out.read_text(encoding="utf-8")
    gone = ("css/app.css", "js/app.js", "img/logo.png", "img/bg.png", "fonts/app.woff2", "icons.svg", "preconnect")
    assert not [name for name in gone if name in html]
    assert '<style media="screen">' in html and "--surface: #111111" in html
    assert "data:font/woff2;base64," in html and "data:image/png;base64," in html
    assert html.index("window.early") < html.index("</head>")
    assert html.index("<p>Hello</p>") < html.index("document.body.dataset.ready") < html.index("</body>")
    assert html.index('id="bell"') < html.index('href="#bell"')
    kinds = sorted(entry["kind"] for entry in report["embedded"])
    assert kinds == [
        "font", "icon", "image", "image", "image", "script", "script", "sprite", "stylesheet", "stylesheet",
    ]
    assert [item["ref"] for item in report["dropped"]] == ["https://fonts.gstatic.com"]
    reasons = {(item["file"], item["line"], item["reason"]) for item in report["warnings"]}
    assert ("js/app.js", 2, "fetch() at runtime, left as is") in reasons
    assert ("js/app.js", 2, "data.json is loaded by a script at runtime, left as is") in reasons
    assert report["left"] == [] and report["verified"] and report["failed"] == []


def test_bundle_skips_unused_font_subsets_and_refuses_private_or_credentialed_hosts(uikit, tmp_path):
    page = _write(tmp_path / "faces.html", (
        '<style>@font-face { font-family: "A"; src: url("fonts/cyr.woff2"); unicode-range: U+0400-045F; }\n'
        '@font-face { font-family: "A"; src: url("fonts/lat.woff2"); unicode-range: U+0000-00FF; }</style>'
        '<p>\u00e0 \u00e9 \u00ee</p><img src="http://127.0.0.1/x.png"><img src="https://user:pw@example.org/y.png">'
    ))
    _write(tmp_path / "fonts" / "lat.woff2", WOFF2)
    report = uikit.call("bundle_mockup", mockup=str(page))
    assert report["font_faces_dropped"] == 1 and report["written"]
    html = (tmp_path / "faces.bundle.html").read_text(encoding="utf-8")
    assert "data:font/woff2;base64," in html and "U+0400" not in html
    reasons = {item["ref"]: item["reason"] for item in report["failed"]}
    assert reasons == {
        "http://127.0.0.1/x.png": "not a public host",
        "https://user:pw@example.org/y.png": "carries credentials",
    }
    assert report["verified"]
    off = uikit.call("bundle_mockup", mockup=str(page), out=str(tmp_path / "off.html"), remote=False)
    assert {item["reason"] for item in off["failed"]} == {"remote resources are off"} and off["verified"]


def test_bundle_leaves_module_imports_media_and_frames_as_reported_references(uikit, tmp_path):
    folder = tmp_path / "mock"
    _write(folder / "index.html", (
        '<script type="module" src="js/main.js"></script>\n'
        '<video src="clip.mp4" poster="img/poster.png"></video>\n'
        '<iframe src="other.html"></iframe>\n'
        '<script type="module">\nimport { go } from "./js/util.js";\ngo();\n</script>\n'
    ))
    _write(folder / "js" / "main.js", 'import { go } from "./util.js";\ngo();\n')
    _write(folder / "js" / "util.js", "export const go = () => 1;\n")
    _write(folder / "img" / "poster.png", PNG)
    report = uikit.call("bundle_mockup", mockup=str(folder / "index.html"))
    html = (folder / "index.bundle.html").read_text(encoding="utf-8")
    assert '<script type="module" src="js/main.js"></script>' in html and "data:image/png" in html
    reasons = [(item["file"], item["line"], item["reason"]) for item in report["warnings"]]
    assert ("js/main.js", 1, "module imports ./util.js, so it stays a reference") in reasons
    assert ("index.html", 5, "module imports ./js/util.js, so it stays a reference") in reasons
    assert ("index.html", 2, "<video> is not bundled") in reasons
    assert ("index.html", 3, "<iframe> is not bundled") in reasons
    assert sorted(item["ref"] for item in report["left"]) == ["clip.mp4", "js/main.js", "other.html"]
    assert report["verified"]


def test_bundle_refuses_files_outside_its_folder_and_files_that_are_not_web_assets(uikit, tmp_path):
    _write(tmp_path / "secret.png", PNG)
    folder = tmp_path / "mock"
    _write(folder / "index.html", '<img src="../secret.png"><img src="notes"><link rel="stylesheet" href="x.txt">\n')
    _write(folder / "notes", "not an image at all")
    _write(folder / "x.txt", "body{}")
    report = uikit.call("bundle_mockup", mockup=str(folder / "index.html"))
    reasons = {item["ref"]: item["reason"] for item in report["failed"]}
    assert reasons[str((tmp_path / "secret.png").resolve())] == "outside the mockup's folder"
    assert reasons["notes"].startswith("not an image") and reasons["x.txt"].startswith("not a stylesheet")
    assert report["written"] is False and report["out"] is None and report["verified"]
    widened = uikit.call(
        "bundle_mockup", mockup=str(folder / "index.html"), out=str(tmp_path / "wide.html"), root=str(tmp_path)
    )
    assert {"ref": "secret.png", "kind": "image"}.items() <= widened["embedded"][0].items()


def test_bundle_writes_nothing_for_a_self_contained_mockup_and_never_overwrites_it(uikit, tmp_path):
    page = _write(tmp_path / "solo.html", '<style>body{color:#111}</style><img src="data:image/png;base64,AAAA">'
                                          '<a href="https://x.org">x</a>')
    report = uikit.call("bundle_mockup", mockup=str(page))
    assert report["written"] is False and not (tmp_path / "solo.bundle.html").exists()
    assert report["left"] == [] and report["verified"]
    assert uikit.result("bundle_mockup", mockup=str(page), out=str(page)).is_error


def test_bundle_strips_scripts_handlers_and_links_out_of_an_inlined_sprite(uikit, tmp_path):
    folder = tmp_path / "mock"
    _write(folder / "index.html", '<svg><use href="icons.svg#bell"/></svg><svg><use href="evil.svg#x"/></svg>\n')
    _write(folder / "icons.svg", (
        '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">'
        '<script>alert(1)</script><foreignObject><div/></foreignObject>'
        '<symbol id="bell" onload="alert(2)" viewBox="0 0 24 24"><a href="javascript:alert(3)"><path d="M1 1h2"/></a>'
        '<use xlink:href="#bell-dot"/></symbol><symbol id="bell-dot"><circle r="1"/></symbol></svg>'
    ))
    _write(folder / "evil.svg", '<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY lol "lol">]>'
                                '<svg xmlns="http://www.w3.org/2000/svg"><symbol id="x">&lol;</symbol></svg>')
    report = uikit.call("bundle_mockup", mockup=str(folder / "index.html"))
    html = (folder / "index.bundle.html").read_text(encoding="utf-8")
    for absent in ("<script", "foreignObject", "onload", "javascript:"):
        assert absent not in html
    assert 'id="bell"' in html and 'xlink:href="#bell-dot"' in html and 'href="#bell"' in html
    assert '<path d="M1 1h2" />' in html
    stripped = next(item for item in report["warnings"] if item["file"] == "icons.svg")["reason"]
    assert "<script>" in stripped and "<foreignObject>" in stripped and "onload=" in stripped and "href=" in stripped
    assert {"ref": "evil.svg", "reason": "not a well-formed SVG without a DTD"} in report["failed"]
    assert report["verified"]


def test_bundle_follows_the_url_rules_and_never_reaches_a_network_share(uikit, tmp_path):
    folder = tmp_path / "mock"
    _write(folder / "index.html", (
        '<img src="\\\\attacker\\share\\a.png"><img src="file://attacker/share/b.png">'
        '<img src="//attacker/share/c.png"><img src="img\\d.png"><img src="C:/secret.png">\n'
    ))
    _write(folder / "img" / "d.png", PNG)
    report = uikit.call("bundle_mockup", mockup=str(folder / "index.html"), remote=False)
    reasons = {item["ref"]: item["reason"] for item in report["failed"]}
    assert reasons["https://attacker/share/a.png"] == "remote resources are off"
    assert reasons["network:file://attacker/share/b.png"] == "a network path"
    assert reasons["https://attacker/share/c.png"] == "remote resources are off"
    assert reasons["unsupported:C:/secret.png"] == "not a local path"
    assert [entry["ref"] for entry in report["embedded"]] == ["img/d.png"]


def test_bundle_reports_what_a_page_still_loads_and_parses_srcset(uikit, tmp_path):
    page = _write(tmp_path / "left.html", (
        '<img srcset="a.png 1x, data:image/png;base64,AA== 2x"><a href="b.html">b</a>'
        "<div style=\"background:url('c.png')\"></div><style>@import 'd.css'; /* url(e.png) */</style>"
        '<img srcset="x.png 1x,y.png  2x , z.png">'
    ))
    report = uikit.call("bundle_mockup", mockup=str(page))
    assert [item["ref"] for item in report["left"]] == ["a.png", "c.png", "d.css", "x.png", "y.png", "z.png"]
