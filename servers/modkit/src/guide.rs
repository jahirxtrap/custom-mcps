use compat::PyText;

const TOPICS: [(&str, &str); 6] = [
    ("overview", OVERVIEW),
    ("vanilla", VANILLA),
    ("fabric", FABRIC),
    ("forge", FORGE),
    ("neoforge", NEOFORGE),
    ("migration", MIGRATION),
];

pub fn decompile_guide(topic: &str) -> String {
    let key = topic.py_strip().to_lowercase();
    if key.is_empty() {
        return TOPICS.iter().map(|(_, text)| *text).collect::<Vec<_>>().join("\n\n");
    }
    if let Some((_, text)) = TOPICS.iter().find(|(name, _)| *name == key) {
        return text.to_string();
    }
    let names: Vec<&str> = TOPICS.iter().map(|(name, _)| *name).collect();
    format!("Unknown topic '{topic}'. Available: {}", names.join(", "))
}

const OVERVIEW: &str = r###"# Decompile & API reference strategy (multiloader)

modkit covers the mechanical workspace half; for the actual Minecraft / loader API use the
minecraft-dev MCP (package @mcdxai/minecraft-dev-mcp) — the mandatory tool for mod development
(decompile vanilla and the loaders). Never rely on training data: Minecraft changes a lot between
versions. Register it with the modkit setup (servers/modkit/setup.py).

Priority for any API question:
1. minecraft-dev: decompiled vanilla source (get_minecraft_source / search_minecraft_code) and
   decompiled loader source (search_mod_code). Always mojmap.
2. mcmodding-mcp (package mcmodding-mcp): optional, only for Fabric/NeoForge-specific API (rare)
   and harder to set up; most mods use vanilla API + Mixins.
3. External doc links last.

Mapping: always mojmap (unobfuscated on 26.1+, and the preferred choice on older versions too).

Loader decompile naming convention (do NOT invent 'forge-api' / 'fabric-api'):
- modId = fabric | forge | neoforge
- modVersion = the MC version (e.g. "1.21.1", "26.1.2")
One decompile per loader/version holds MC patched + that loader's API together, cached under
decompiled-mods/<loader>/<mcversion>/mojmap/."###;

const VANILLA: &str = r###"## Vanilla Minecraft
- decompile_minecraft_version(version, mapping="mojmap") once, then get_minecraft_source and
  search_minecraft_code to read classes, methods, fields and content.
- compare_versions / compare_versions_detailed to diff two versions during a migration.
- Vanilla is independent of the loaders; the Fabric merge below does NOT need vanilla in it."###;

const FABRIC: &str = r###"## Fabric (uber-jar merge required, every version)
Fabric API ships as an uber-jar with 40+ nested module jars in META-INF/jars/; split and repackage.
Source uber-jar:
  ~/.gradle/caches/modules-2/files-2.1/net.fabricmc.fabric-api/fabric-api/<api>/<hash>/fabric-api-<api>.jar
  jar xf <uber> META-INF/jars/
  mkdir merged && for j in META-INF/jars/*.jar; do (cd merged && jar xf "../$j"); done
  (cd merged && jar cf /tmp/fabric-api-<mc>-merged.jar .)
  decompile_mod_jar(jarPath="/tmp/fabric-api-<mc>-merged.jar", mapping="mojmap",
                    modId="fabric", modVersion="<mc>")"###;

const FORGE: &str = r###"## Forge
26.1+: single jar, decompile directly (already MC patched + Forge API):
  <project>/.gradle/mavenizer/repo/net/minecraftforge/forge/<forge>/forge-<forge>.jar
  decompile_mod_jar(jarPath=<that>, mapping="mojmap", modId="forge", modVersion="<mc>")

pre-26.1 (1.20.1 / 1.21.1 / 1.21.11): MUST merge. binpatched.jar has only net.minecraft.* and
com.mojang.*; the net.minecraftforge.* hooks/events live ONLY in universal[-srg].jar. Use both.
  MC patched: ~/.gradle/caches/forge_gradle/minecraft_user_repo/.../forge-<forge>-binpatched.jar
  Forge API : ~/.gradle/caches/forge_gradle/maven_downloader/.../forge-<forge>-universal-srg.jar (1.21.1+)
              ~/.gradle/caches/forge_gradle/maven_downloader/.../forge-<forge>-universal.jar (1.20.1)
  Merge both into one jar (jar xf each into merged/, then jar cf), then
  decompile_mod_jar(... modId="forge", modVersion="<mc>")."###;

const NEOFORGE: &str = r###"## NeoForge (TWO steps: the patched-merged jar has NO net.neoforged API)
The patched-merged jar contains ONLY patched Minecraft; the NeoForge API (events, payloads, FML,
registries, capabilities) is NOT in it. Do both:
1. decompile_mod_jar(modId="neoforge", modVersion="<mc>", mapping="mojmap", jarPath=
   "<project>/neoforge/build/moddev/artifacts/minecraft-patched-<neoforge>-merged.jar") -> patched MC.
2. Add the NeoForge API from its PURE sources jar (javadoc + param names, better than the universal):
   ~/.gradle/caches/modules-2/files-2.1/net.neoforged/neoforge/<neoforge>/<hash>/neoforge-<neoforge>-sources.jar
   DEST=<the folder step 1 decompiled into: minecraft-dev-mcp's data dir, decompiled-mods/neoforge/<mc>/mojmap>
   (cd "$DEST" && jar xf "<sources.jar>" net/neoforged)   it is 100% net.neoforged, won't clobber MC
3. index_mod(modId="neoforge", modVersion="<mc>", mapping="mojmap", force=true) to rebuild the index.
4. Verify: search_mod_code for "PayloadRegistrar|RegisterPayloadHandlersEvent" must return hits."###;

const MIGRATION: &str = r###"## Version migration references
- NeoForge primers (Java/API breaks), per target version. The branch prefix is NOT stable, try BOTH:
  https://github.com/ChampionAsh5357/neoforged-github/blob/port/<v>/primers/<v>/index.md     (26.2 onward)
  https://github.com/ChampionAsh5357/neoforged-github/blob/update/<v>/primers/<v>/index.md   (26.1 and earlier)
  A 404 on one prefix is not proof of absence. If both miss, list the real branches:
  git ls-remote --heads https://github.com/ChampionAsh5357/neoforged-github.git
- misode changelog (data/pack/registry/component changes; check on EVERY bump, incl. minor & snapshots):
  https://misode.github.io/versions/?id=<v>&tab=changelog
- mcasset.cloud (vanilla assets; copy Mojang phrasing per locale for translation):
  https://mcasset.cloud/<v>/assets/minecraft/lang/<locale>.json
- analyze_mixin validates mixins against the target MC; validate_access_widener checks .aw files."###;
