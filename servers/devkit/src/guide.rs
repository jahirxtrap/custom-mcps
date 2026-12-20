use crate::difflib::close_match;
use crate::limits::floors;
use compat::PyText;

const TOPICS: &[(&str, &[&str])] = &[
    (
        "commit",
        &[
            r#"Conventional commits: feat / fix / chore / refactor / docs. Short, lowercase subject ('feat: tab system'). Match the repo's existing style first (run commit_style)."#,
            r#"Issue references go in a footer, one blank line after the subject, never in the subject: 'Closes: #12' when the commit finishes it, 'Refs: #12' when it only advances it. The one-line rule governs the SUBJECT only -- when a commit answers an issue the footer is required."#,
            r#"One footer line per issue ('Closes: #12' then 'Closes: #14'); a comma-separated list closes only the first. Another repo takes 'Closes: owner/repo#12' and needs push access there."#,
            r#"Keywords: close/closes/closed, fix/fixes/fixed, resolve/resolves/resolved (GitHub and GitLab). Use the colon form -- both work, but only 'Closes: #12' is a git trailer interpret-trailers can read. It fires only once the commit lands on the default branch, and it does not create the linked-pull-request entry (only the PR description does). 'Refs:' closes nothing; it leaves a cross-reference."#,
            r#"The type describes the change, not the issue: a reported bug is 'fix:', a requested capability is 'feat:'. The footer ties it to the report."#,
            r#"A change that breaks a consumer is marked -- 'feat!:' or a 'BREAKING CHANGE: <what breaks>' footer: a removed method, a changed signature, a renamed config key, an incompatible save format. It bumps no version (releases track the platform version, not semver); it makes the derived changelog lead with the break and warns a published library's dependents."#,
            r#"An issue somebody else opened is closed from the tracker with a comment naming the release that carries it -- the keyword closes it silently and the reporter learns nothing."#,
            r#"NEVER add Co-Authored-By or any attribution footer."#,
            r#"A just-made commit that is not pushed yet is fixed by amending it, never by a fixup commit."#,
            r#"Changelog: plain past-tense bullets (Added/Fixed/Updated/Removed), no headers, versions or dates, derived from the commits since the last release; replace the whole file."#,
        ],
    ),
    (
        "code",
        &[
            r#"No comments. Self-explanatory names; a short docstring only when a constraint cannot be expressed in code itself."#,
            r#"A docstring is one purely descriptive line. Rationale ('why' / 'how') belongs in the MR or the chat, never in the source -- no inline rationale, no TODO essays."#,
            r#"The only documentation that lives inside the code is documentation as DATA, and there it is mandatory: the database COMMENT on every table and column, and the i18n label files. A migration without them is incomplete."#,
            r#"English for code and diagnostics; respond to the user in Spanish."#,
            r#"No emoji or pictographs anywhere in the source, in either language."#,
            r#"Latest stable versions of everything; nothing obsolete."#,
            r#"Terse, expression-oriented; trust platform guarantees over defensive boilerplate."#,
            r#"Imports at the top of the file."#,
        ],
    ),
    (
        "ssot",
        &[
            r#"One authoritative definition per fact; everything else references or derives it, never copies it."#,
            r#"A derived fact is never entered by hand: do not build a manual-entry form for something another module should produce -- leave it read-only until that source exists."#,
            r#"A pointer to the owner instead of a copied value is the sign a split was designed right."#,
            r#"Specs and architecture docs are an INPUT to the design, not the source of truth; the SSOT lives in the code and the data."#,
            r#"Configuration is read in ONE module and the rest of the code asks that module, never the environment directly. Where the config file lives is one definition too."#,
            r#"A form never restates a constraint the API already publishes: generate the validation schema from the contract and validate with it. A hand-written length, regex or required flag is a second source of truth that drifts the day the backend changes."#,
            r#"A hand-declared entity type in a screen is a bug -- it means the endpoint is untyped upstream. Fix the response type at the source instead of patching the shape in the UI."#,
            r#"Declare a resource once and render it per platform; copying a resource config into the second platform is the mistake this rule exists to prevent."#,
        ],
    ),
    (
        "dry",
        &[
            r#"Extract LOGIC into reusable modules; keep UI construction where it is (do not over-extract widgets)."#,
            r#"Check the component/util catalog before building anything new -- most primitives already exist."#,
            r#"Before writing a helper, search for it. A helper both apps need belongs in the shared package, never copied into the second one."#,
            r#"Prefer a maintained library over writing the widget yourself (auth buttons, captcha, phone parsing, tables, forms); check the registry before building from scratch."#,
            r#"No duplicated code; unify into shared methods/components."#,
            r#"Thin routers/handlers delegate to services; the UI never calls the network (axios/fetch) directly -- it goes through a service."#,
        ],
    ),
    (
        "boundaries",
        &[
            r#"Shared code is an ambient capability: it holds MECHANISMS -- anything any module may legitimately use. A capability that belongs to one module exclusively stays in that module, or everyone can import it and bypass the boundary."#,
            r#"'How many modules use it today' is the wrong test -- it punishes whoever needs it first. Ask instead: is this a mechanism, or one module's exclusive capability?"#,
            r#"Share the logic, inject the platform: types, API client, auth and i18n live once in the shared package; each app supplies only its platform glue (storage implementation, base URL, navigation, screens). Never duplicate shared logic inside an app."#,
            r#"Within a module the port (interface + value objects) lives in the domain layer and its adapter in the infrastructure layer."#,
            r#"Each layer knows only the one below: the route holds the HTTP surface, the service holds the decision in the product's own words, the repository is the ONLY place that speaks SQL. Routes and services do not import the ORM at all -- a repository publishes an interface and a test hands the service an in-memory twin."#,
            r#"Modules that own separate capabilities do not import each other; they talk through published contracts and events."#,
        ],
    ),
    (
        "scope",
        &[
            r#"Nothing is left dangling. A system built end to end, wired to nothing and called by nobody, is dead code however good it looks."#,
            r#"Preparing the ground IS allowed when the consumer is real, named and on its way -- say who it is for. If the honest answer is 'maybe someone, someday', it is a dead system."#,
            r#"Build the destination, not the current state. A document describing a migration away from a system you do not have is protecting a legacy owner, not describing work to do."#,
            r#"Verify ownership before building: search whether those entities already have an owner in what is already built."#,
        ],
    ),
    (
        "hardcoding",
        &[
            r#"No hardcoded user-facing text -- use i18n keys (t()/tr()); never t('KEY') || 'fallback'."#,
            r#"No hardcoded colors or sizes -- use tokens from one place (themes.ts / Palette.kt). No scattered #hex, Color(0xFF...), .dp/.sp, or raw Tailwind palette classes."#,
            r#"No secrets in the repo: configuration comes from the environment, the real env file is gitignored, and only the .example template is committed. Never a credential, connection string or key in code."#,
            r#"Reference lists (countries, currencies, timezones) are data in a table, not literals in code -- see the data topic."#,
            r#"New content is data (JSON) + a registry, not a new class; no magic numbers."#,
            r#"Icons come from a library, not inline <svg>."#,
        ],
    ),
    (
        "data",
        &[
            r#"The question is never 'is this a table or a row?' -- it is 'does production need this row?'. Schema plus the reference catalogs production genuinely needs go in a migration; anything that exists only so you can develop goes in the ONE dev seeder."#,
            r#"A catalog derived from declarations in code is never seeded and never hand-edited: it is generated from the declaration, and a check fails on drift."#,
            r#"Reference data comes from a maintained library, is written into the migration as literal rows, and lives in a table. Never hardcoded in application code, never a partial sample, never imported at runtime -- the migration is deterministic and its checksum covers it."#,
            r#"A test fixture in a migration ships your test data to a customer; a reference catalog in the dev seed makes production start without it."#,
            r#"All schema changes go through migrations; every migration has a working down(), and the runner tracks applied versions with a source checksum. Never hand-edit the database."#,
            r#"Always scaffold a migration with the generator -- never hand-name the file or pick its timestamp; only edit the generated up/down."#,
            r#"The schema is defined by the migrations. The ORM reflects the database, never the reverse -- never generate DDL from ORM metadata, and when you change one, change the other."#,
            r#"Derived values are computed by the database (triggers), not recomputed in application code: an endpoint that recalculates a total is a second source of truth. Keep the list of triggers written down and complete, the same way every column carries its comment."#,
            r#"Timestamps are timezone-aware; every table and column carries an English comment; connection and schema come from the environment."#,
            r#"In development migrations are NOT immutable -- fix them in place, reconcile the recorded checksum, then prove the whole set applies from scratch on a throwaway database. Once live this flips: applied migrations are immutable and changes go forward."#,
            r#"Numbers are stored as numeric types with digits only, no symbols and no formatting. A phone number is digits; a monetary amount always sits beside an explicit currency-code column."#,
        ],
    ),
    (
        "limits",
        &[
            r#"A value that keeps growing (a counter, a sequence, an id, a total, a year) takes no ceiling from its type or its format: store it in a type that cannot run out while the product lives (BIGINT, NUMERIC, unbounded text) and let its display grow with it."#,
            r#"A ceiling that is real (a regulator's width, a protocol field, a printed label) is decided on purpose, checked where the value enters, and refused loudly past it -- never truncated, wrapped or allowed to collide with an older value."#,
            r#"Pad to a minimum width, never to a maximum. SQL lpad/rpad cut a longer value and to_char masks it (lpad('100000', 5, '0') is '10000'), so the 100,000th number repeats an earlier one. A formatter that grows (zfill, %05d) or a CASE that pads only below the width is the safe form."#,
            r#"Years keep all four digits. A year taken % 100 or formatted YY wraps in 2100 and sorts wrong before that; when a code needs it shorter, count from a base year (year - 2000), which keeps growing instead of wrapping."#,
            r#"A value someone else issues is stored as it arrives, under a cap no shorter than its realistic floor: {FLOORS}. A tighter cap fails on the first long real value, and it fails in production."#,
            r#"The next number of a series never comes from COUNT(*) + 1 or MAX() + 1 read and then written: a delete repeats it and two concurrent requests take the same one. Use a sequence or identity column, or a counter row incremented atomically (UPDATE ... RETURNING) under a unique constraint."#,
            r#"A job that works through a backlog drains it. A LIMIT per run is a batch size, not a cap: loop until a batch comes back short, or page by keyset; otherwise any inflow above N per run leaves a backlog that grows forever."#,
            r#"A counter, total or id is never a 16-bit or 8-bit integer (32,767 / 127), and INTEGER (2,147,483,647) is the wrong default for anything that counts events."#,
            r#"The ORM and the schema state the same cap: a model saying String(20) over a TEXT column rejects or cuts what the database would take (see data: the ORM reflects the database)."#,
            r#"Test the edges of every capacity: the last value that fits, the first that does not, and a far date (year 2100, a counter past 10^n). find_limits lists the places to look; each one gets a decision, not a silent pass."#,
        ],
    ),
    (
        "i18n",
        &[
            r#"Code is English -- identifiers, keys, enum values, column names, docstrings. The UI language is always DATA: never code, never a fixed column."#,
            r#"Translatable labels are a locale map stored as data ({'en': ..., 'es': ...}) with a required base locale and optional others. Per-language columns (name_es / name_en) do not scale -- never use them."#,
            r#"Adding a language must be data only: no backend and no frontend code change. That is the test of whether the rule is being honoured."#,
            r#"Never blur the two locale concepts: a translatable label is a MAP; a language preference (which language someone wants) is a scalar locale-code column."#,
            r#"Catalog rows carry a stable English key plus the localized labels: the key identifies, the labels display."#,
            r#"Business logic returns an i18n KEY, never user-facing text; the screen renders t(key), so logic stays decoupled from copy."#,
            r#"Pluralization is a locale rule, never an if. count === 1 ? 'item' : 'items' breaks the moment a language has more than two forms -- CLDR defines up to six categories (zero, one, two, few, many, other). Pass the number to the library (i18next: t(key, {count}) resolving key_one / key_other / key_few / key_many through Intl.PluralRules) so a new locale stays just keys."#,
            r#"Interpolate, never concatenate. One string with placeholders ('Hello {{name}}, you have {{count}} messages'), not fragments glued together in code -- word order and grammar differ per language, and a translator cannot fix a sentence they never see whole."#,
            r#"camelCase names the KEY, never the suffix. The library looks up <key><separator><CLDR category> (count_one, count_many, count_other) and those category names are fixed by the standard -- renaming one to countOne makes the lookup miss and the plural fall back silently."#,
            r#"The underscore is the library's reserved grammar (plurals and context), so keep it out of the key body: in an all-snake_case key like trad_text_column_one nobody can tell the suffix from the name, and a content key ending in _few / _many / _two collides with a real CLDR category. camelCase body + underscore only for suffixes keeps it unambiguous."#,
            r#"Gendered or state-dependent variants use the library's context (key_male / key_female), not a string assembled by branching -- same rule, the suffix keeps the library's format."#,
            r#"Dates, numbers, currency and lists are formatted by locale at the edge (Intl.DateTimeFormat / NumberFormat / RelativeTimeFormat / ListFormat); store raw values and format on display."#,
            r#"A key is a MEANING, not a string: never reuse one key in two places because the words happen to match today. Group keys in per-feature namespaces."#,
            r#"Missing keys fall back to the base locale, configured once (fallbackLng), not patched per call site."#,
            r#"Translated text runs 30-50% longer than English: never size a control to fit the English string."#,
        ],
    ),
    (
        "runtime",
        &[
            r#"Fail closed: no privileged access without a fully resolved context, and any gap in the chain denies with a machine-readable reason."#,
            r#"Never fail silently. Anything that will never succeed raises with a declared reason instead of passing quietly -- a caller must be able to tell 'nothing to do' from 'broken'."#,
            r#"Push, never poll. No timers: if a deadline is knowable, sleep until it and let a notification recompute it; if it is not knowable, there is an event to listen for. 'while True: sleep(n); check()' is the banned pattern, and a single drain on reconnect is the only exception."#,
            r#"Only real errors are logged. No debug/info/warning narration, no 'started / finished / retrying' lines. Write a log line when something is broken and a human must act, and say what is now degraded. A transient failure a retry handles, or an outcome already recorded in a row, is not logged -- the data is the record."#,
            r#"That covers your own logger calls, not the framework's startup banner or access log -- never silence those."#,
            r#"No console.* in the frontend, ever: in production it is noise in the user's console and a way to leak a token or a user object."#,
            r#"State is a row, not a log line. A transition, a status, a ledger movement -- that is the record, and it is queryable, ordered and auditable in a way a log line never is."#,
        ],
    ),
    (
        "verify",
        &[
            r#"Lint, type-check and tests passing is not evidence that it works. Run it live against the real dependencies before calling it done."#,
            r#"Every capability that crosses a boundary gets a smoke script that drives it end to end against the real services -- and the script is RUN, not written and left."#,
            r#"Confirm behaviour with a live request, not by inspecting framework internals: a framework can stop populating the attribute you were reading and the inspection quietly lies."#,
            r#"Audit by parsing the AST and looking inside the thing that actually does the work; a file-level grep is not an audit."#,
            r#"A test arrives with the capability it tests, never in a later sweep. Unit tests run against in-memory doubles and touch no database, so the suite is seconds long and a failure is always about the rule, never the environment; what doubles cannot reach -- trigger behaviour, a provider's wire format, a migration applying -- is the smoke script's job."#,
            r#"A silenced rule is not a passing rule. Either the code is wrong, or the rule is and then the rule gets fixed for everybody -- never a disable comment to get green."#,
            r#"A convention worth having is worth enforcing: put it in the linter, not only in a document. Docs advise; the linter is what blocks a merge."#,
            r#"Verify the code before repeating a claim about it -- a status list that is repeated instead of re-checked goes stale and misleads."#,
            r#"Report the reasoning, not just the change: say what duplication was avoided and why."#,
        ],
    ),
    (
        "design",
        &[
            r#"Centralize tokens (colors, sizes, accents) in one file; expose a semantic palette."#,
            r#"Unified, catalogued components so the whole system looks consistent (Form*/Modal* on web, SettingsGroup/PreferenceRow on Compose)."#,
            r#"The component library owns component styling (className / tokens); global stylesheets hold layout helpers only, never component styles."#,
            r#"One accent/theme system; everything else stays neutral and token-driven."#,
        ],
    ),
    (
        "spacing",
        &[
            r#"One spacing scale from a single source (Compose: a Dimens/theme object; web: the Tailwind scale or CSS vars). Gaps, margins and paddings all come from it, not arbitrary values."#,
            r#"Spacing stays on a base grid (steps of 4, ideally 8): 4/8/12/16/24/32. Avoid off-grid one-offs (5, 13, 18) and values used only once or twice; snap them to the nearest step."#,
            r#"One type scale for text sizes from the theme (Compose: MaterialTheme.typography; web: text-* or a font-size token). No inline .sp or font-size px one-offs."#,
            r#"Symmetry and rhythm: equal padding on matched sides, the same gap between sibling items, the same spacing for the same relationship across screens. Reuse one token per semantic role (screen padding, list gap) so it changes in one place."#,
        ],
    ),
    (
        "format",
        &[
            r#"Imports at the top; never use a fully-qualified class name inline (import it and use the short name). Remove unused imports."#,
            r#"Consistent indentation matching the file/language; never mix tabs and spaces, and don't drop 4-space blocks into a 2-space project (or vice versa)."#,
            r#"Data files (JSON) follow the project's existing format: indent unit (2 spaces for MC assets/data), no spurious trailing newline, and do NOT reorder/alphabetize keys unless the project already does (watch JSON.stringify/json.dump defaults)."#,
            r#"When editing a file, preserve its existing format; change only what you must, don't reformat the whole file. Prefer the project's formatter (ruff/prettier/ktlint) over ad-hoc style."#,
        ],
    ),
    (
        "patterns",
        &[
            r#"An endpoint returns its typed model directly and an error carries its real HTTP status, so the client and its validation schemas generate from the contract (OpenAPI -> orval + zod). That means a response_model on EVERY endpoint, a readable operation_id derived from the function name, and the generator running in CI so any drift fails the build. Two routes may never share an operation_id -- the client keys off it and a collision silently drops one hook."#,
            r#"The contract loop runs in order, in the same commit: export the OpenAPI, regenerate the client, typecheck. The front breaking there is the point. Commit the OpenAPI file: its diff IS the review of what the API change did to every consumer."#,
            r#"Generated and vendored code is regenerated, never authored: editing it by hand is the bug, not the shortcut. Do not lint it either -- fix the generator or the source."#,
            r#"Auto-discovery: drop a file (router / MCP tool / server) and it registers itself; no manual wiring."#,
            r#"Data-driven: add content via JSON + a registry, with base/patch inheritance; never a class per item."#,
            r#"Extract logic to reusable modules (services / RefCounted); the UI stays in the panel."#,
            r#"Version contract for client/server apps (pyproject supported-app / supported-cli)."#,
            r#"Storage/config lives in a single module, not scattered."#,
            r#"A new module must look like the ones that already exist: same naming, same guards, same error shapes, same list shape, same file layout."#,
            r#"Reuse the existing base classes and shared components instead of re-deriving them."#,
        ],
    ),
    (
        "docs",
        &[
            r#"README is the public showcase (prose, capabilities); CLAUDE.md is the internal guide (architecture, how to extend, hard rules)."#,
            r#"README style: no em-dash; parentheses for inline info; '=>' for 'leads to'; ':' after bold names."#,
            r#"No trailing newline in README or data JSON (last byte is the last visible character)."#,
        ],
    ),
    (
        "naming",
        &[
            r#"Consistent, prose-based names with related words; do not mix get/fetch/load (or build/make/create) for the same idea -- names should read as one coherent system."#,
            r#"By context: components PascalCase; hooks useXxx; vars/functions camelCase; locale keys camelCase, grouped in nested objects inside a per-feature namespace file (customers.json -> columns.createdAt) -- that is the base key only, plural and context suffixes keep the library's format (see i18n); backend wire fields snake_case; Java vars named by type."#,
        ],
    ),
];
const CORE: [&str; 4] = ["code", "commit", "ssot", "dry"];
const INDEX_WIDTH: usize = 90;
const CLOSE_ENOUGH: f64 = 0.6;
const FLOORS: &str = "{FLOORS}";

pub fn topics() -> Vec<&'static str> {
    TOPICS.iter().map(|(name, _)| *name).collect()
}

fn rules(name: &str) -> Vec<String> {
    TOPICS
        .iter()
        .find(|(topic, _)| *topic == name)
        .map(|(_, rules)| rules.iter().map(|rule| rule.replace(FLOORS, &floors())).collect())
        .unwrap_or_default()
}

fn render(names: &[&str]) -> String {
    let mut lines = vec!["# Developer conventions".to_string()];
    for name in names {
        lines.push(String::new());
        lines.push(format!("## {name}"));
        lines.extend(rules(name).iter().map(|rule| format!("- {rule}")));
    }
    lines.join("\n")
}

pub fn index() -> String {
    let mut lines = vec![
        "# Developer conventions: topics".to_string(),
        String::new(),
        "Call conventions(topic) for the rules of one topic.".to_string(),
    ];
    for (name, _) in TOPICS {
        let all = rules(name);
        let first = all[0].split(". ").next().unwrap_or_default().trim_end_matches('.');
        let clipped: String = first.chars().take(INDEX_WIDTH).collect();
        lines.push(format!("- {name} ({} rules): {clipped}", all.len()));
    }
    lines.join("\n")
}

pub fn digest() -> String {
    let others: Vec<&str> = topics().into_iter().filter(|name| !CORE.contains(name)).collect();
    format!(
        "{}\n\nThe other topics come from conventions(topic): {}.",
        render(&CORE),
        others.join(", ")
    )
}

pub fn guide(topic: &str) -> String {
    let key = topic.py_strip().to_lowercase();
    if key.is_empty() {
        return index();
    }
    if let Some(name) = topics().into_iter().find(|name| *name == key) {
        return render(&[name]);
    }
    let hint = close_match(&key, &topics(), CLOSE_ENOUGH)
        .map(|name| format!(" Did you mean '{name}'?"))
        .unwrap_or_default();
    format!("Unknown topic '{topic}'.{hint} Topics: {}.", topics().join(", "))
}
