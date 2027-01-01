# i18n MCP server

A standalone, engine-agnostic MCP server for **translation health**: keep your locale files
in sync, complete, and consistent. All tools are **read-only**.

It reads both layouts and detects which one it is looking at:

| Layout | Looks like | Keys become |
|---|---|---|
| one file per locale | `lang/en_us.json`, `lang/es_es.json` | `some.dot.path` |
| one folder per locale | `locales/en/common.json`, `locales/es/cart.json` | `common:save`, `cart:units` |

Nested objects are flattened to dot-paths, and **keys are matched without their plural
suffix**, so a locale carrying more CLDR forms than the base (Spanish `_many` against English
`_one`/`_other`) is not reported as a difference — while a key pluralized on one side only,
which silently breaks the `count` lookup, is.

Written in Rust on [`rmcp`](https://docs.rs/rmcp), the official Rust SDK for MCP: one static binary
of about 4 MB that is ready in a hundredth of a second and holds 5-8 MB while it runs. It answers
exactly what the earlier Python version answered: before the switch both were called over MCP with
the same 833 requests (synthetic edge cases and real locale folders) and returned the same JSON.

## Tools

| Tool | Purpose |
|---|---|
| `locale_diff` | Per locale: keys missing vs the base, keys the base lacks, and plural forms that disagree. |
| `completeness` | Percentage of base keys translated in each locale. |
| `check_format` | Placeholders (`{{name}}`, `{name}`, `{0}`, `%s`) that differ from the base, and empty values. |
| `find_unused` | Cross keys with code: asked-but-undeclared (broken) and declared-but-unasked (dead). A key the code names as a whole string (a map, a table of labels) or builds from a prefix (`` `PREFIX_${x}` ``, `"PREFIX_" + x`, a `"PREFIX_"` passed along) counts as used. Plural suffixes are matched in any case (`_one`, `_ONE`). |
| `i18n_guide` | Embedded conventions: text as data, namespaces, pluralization, interpolation, locale formatting. |

## Usage

Point `path` at the folder holding the locales; the base is auto-detected (`en`/`en_us`) or
set with `base`:

```
locale_diff   path=packages/core/src/i18n/locales
completeness  path=assets/mymod/lang  base=en_us
find_unused   path=packages/core/src/i18n/locales  src=apps
find_unused   path=... src=... default_ns=common  ignore=orders:status.delivered,orders:status.failed
```

On the namespaced layout an unprefixed `t("save")` resolves to `default_ns` (`common`), and
that namespace is **exempt from the dead-key report** because it is the shared catalogue and may
legitimately run ahead of its callers. `ignore` takes the keys only a variable ever names — one
per enum value the API publishes. `patterns` is an optional JSON array of regexes (default
matches `t("KEY")` and `tr("KEY")`). What is not the project's own source is skipped whatever its
folder is called: what git ignores, dependencies, virtual environments, caches and build output.

## Output contract

Every tool returns structured JSON (it reports; it never rewrites translations).

## Install as a Claude Code plugin

```
/plugin install i18n --marketplace jahirxtrap/custom-mcps
```

The plugin needs [uv](https://docs.astral.sh/uv/), which runs `launch.py`: on the first start of each
version it downloads the binary for your system (Windows, macOS or Linux, x86_64 or ARM64) from this
repository's GitHub release `i18n-<version>`, checks it against the release's `SHA256SUMS`, keeps it
in the plugin's `bin/` folder and starts it; later starts run the kept binary. It stays on that
version until you update the plugin.

Build it from a checkout with `cargo build --release -p i18n-mcp` (the binary lands in
`target/release`); `scripts/register.py` registers that binary for any MCP client, see the
[root README](../../README.md#use-it-from-claude-code).
