# modkit MCP server

An MCP server for **multiloader mod workspaces** — the mechanical, repetitive half of mod-dev
that complements `minecraft-dev` (which handles the API/decompile side). A version folder is any
Gradle project with loader subprojects (fabric/forge/neoforge/quilt) or a `common` one, whatever
its name, and **no mod name or house rule is hardcoded**: whether `common/` holds Java, which loaders
a folder for a given Minecraft version carries, whether mixins use the `<modid>$` prefix and how
JSON files end are read from the other mods of the same workspace. All tools are **read-only**.

Written in Rust on [`rmcp`](https://docs.rs/rmcp), the official Rust SDK for MCP: one static binary
of about 3 MB, ready in a hundredth of a second. It answers exactly what the earlier Python version
answered: before the switch both were called over MCP with the same 2944 requests (every tool over
the 183 version folders of a real workspace) and returned the same JSON.

## Tools

| Tool | Purpose |
|---|---|
| `list_mods` | Inventory: every mod under a root (two levels deep) + its version folders, their loaders and the most recent one. |
| `mod_info` | A version folder's `gradle.properties` + the Java version expected for its MC version. |
| `loader_sync` | Compare loaders' Java; report same-path files that differ (entrypoints differ by design). |
| `check_structure` | Gradle files in place, Java matches MC, mixin configs on every loader, plus the workspace's own conventions read from its other version folders (`conventions` shows each with how many agree). |
| `check_json` | Scan assets/data JSON for the files that break the folder's own convention on the trailing newline and line endings, and empty files. |
| `check_access` | Access Widener / Transformer presence + cross-loader parity + `.aw` header vs MC version. |
| `find_symbol` | Find an API/class/method across all loaders' Java; returns file + line per hit. |
| `port_plan` | Plan a port to another Minecraft version, writing nothing: each `gradle.properties` value with the one it should take, learned from the mods of the workspace already on the target (or by swapping the Minecraft version inside the value), properties they gained, the target folder, Java per side, which mods are ported and which are not, and the primers and misode changelog to read. |
| `release_check` | Before publishing a version folder: a version and a changelog, the version's step from the same mod's previous Minecraft version (same, next, skips, lower), each loader's `publishMods` targets (ids, game versions against `minecraft_version`, whether each token is set) and whether Modrinth already has the version. |
| `decompile_guide` | The strategy for reading the MC/loader API with `minecraft-dev` + `mcmodding-mcp`: per-loader decompile jars and merge steps (incl. the NeoForge sources-jar step), vanilla source, and migration refs (primers/misode/mcasset). |

## What it does NOT do

It does not analyze API changes, decompile, or diff Minecraft versions — that is
`minecraft-dev`'s job. `modkit` stays the mechanical layer (inventory, structure, sync,
search, port plans, release checks) and `decompile_guide` only **points** to `minecraft-dev`'s
tools, it does not run them. It never writes a file nor publishes: `port_plan` and `release_check`
report, and the build publishes. Publishing order is intentionally excluded (it is mod-specific,
not generic).

## Embedded conventions

Generic Minecraft knowledge (a Java-per-MC table in `src/props.rs`, the Access Widener header per
version in `src/checks.rs`, the decompile strategy in `src/guide.rs`) — never a specific mod. A
house rule applies once 80 % of at least two other version folders agree on it, so a workspace that
keeps shared code in `common/` and one that copies it into each loader are both checked against
themselves.

## minecraft-dev (its own setup)

`decompile_guide` points to the **minecraft-dev** MCP (`@mcdxai/minecraft-dev-mcp`), the tool for
decompiling and reading the MC/loader API. Register it with this server's own setup:

```bash
uv run python servers/modkit/setup.py
```

mcmodding-mcp is intentionally not installed: it is optional, rarely needed, and harder to set up.

## Run / register

```bash
cargo build --release -p modkit-mcp  # the binary lands in target/release
uv run python scripts/register.py    # register every server (this one included) at user scope
```

## Install as a Claude Code plugin

```
/plugin install modkit --marketplace jahirxtrap/custom-mcps
```

The plugin needs [uv](https://docs.astral.sh/uv/), which runs `launch.py`: on the first start of each
version it downloads the binary for your system (Windows, macOS or Linux, x86_64 or ARM64) from this
repository's GitHub release `modkit-<version>`, checks it against the release's `SHA256SUMS`, keeps
it in the plugin's `bin/` folder and starts it; later starts run the kept binary. It stays on that
version until you update the plugin. The minecraft-dev setup above is still its own step. To register
it on its own for any MCP client instead, see the [root README](../../README.md#use-it-from-claude-code).
