use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf, absolute};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;

use compat::{file_name, order_key};
use ignore::WalkBuilder;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

const FIXED_NAMES: [&str; 7] = [
    ".git",
    ".hg",
    ".jj",
    ".svn",
    "__pycache__",
    "node_modules",
    "site-packages",
];
const FOREIGN_NAMES: [&str; 9] = [
    "__generated__",
    "bower_components",
    "dist",
    "generated",
    "third-party",
    "third_party",
    "thirdparty",
    "vendor",
    "vendors",
];
const CACHE_TAG: &str = "CACHEDIR.TAG";
const CACHE_SIGNATURE: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";
const ENVIRONMENT: &str = "pyvenv.cfg";
const MARKS: [&str; 11] = [
    ENVIRONMENT,
    "conda-meta/history",
    "composer/installed.json",
    ".cargo-checksum.json",
    ".modules.yaml",
    ".package-lock.json",
    ".yarn-integrity",
    ".yarn-state.yml",
    "buildOutputCleanup",
    "file-system.probe",
    "meson-info",
];
const CMAKE_CACHE: &str = "CMakeCache.txt";
const CMAKE_MANIFEST: &str = "CMakeLists.txt";
const OUTPUTS: [(&[&str], &[&str]); 15] = [
    (
        &[
            "build.gradle",
            "build.gradle.kts",
            "settings.gradle",
            "settings.gradle.kts",
        ],
        &["build", "out", ".gradle", ".kotlin", ".cxx", ".externalNativeBuild"],
    ),
    (&["Cargo.toml", "build.sbt", "pom.xml"], &["target"]),
    (
        &["package.json"],
        &[
            "build",
            "coverage",
            "out",
            "storybook-static",
            ".angular",
            ".astro",
            ".cache",
            ".expo",
            ".next",
            ".nuxt",
            ".output",
            ".parcel-cache",
            ".pnpm-store",
            ".svelte-check",
            ".svelte-kit",
            ".turbo",
            ".vite",
            ".yarn",
        ],
    ),
    (
        &["pyproject.toml", "setup.cfg", "setup.py"],
        &["*.egg-info", "build", "htmlcov", ".eggs", ".nox", ".tox"],
    ),
    (
        &["*.csproj", "*.fsproj", "*.sln", "*.slnx", "*.vbproj"],
        &["bin", "obj"],
    ),
    (&["pubspec.yaml"], &["build", ".dart_tool"]),
    (&["mix.exs"], &["_build", "deps"]),
    (&["Package.swift"], &[".build"]),
    (&["Podfile"], &["Pods"]),
    (&["build.zig"], &["zig-cache", "zig-out", ".zig-cache"]),
    (&["stack.yaml"], &[".stack-work"]),
    (&["cabal.project", "*.cabal"], &["dist-newstyle"]),
    (&["project.godot"], &[".godot", ".import"]),
    (
        &["ProjectSettings"],
        &["Library", "Logs", "Obj", "Temp", "UserSettings"],
    ),
    (&[CMAKE_MANIFEST], &["build"]),
];
const ATTRIBUTES: &str = ".gitattributes";
const DECLARED: [&str; 2] = ["linguist-generated", "linguist-vendored"];

struct Inner {
    base: PathBuf,
    whole: PathBuf,
    repository: bool,
    asked: bool,
    tracked: Vec<PathBuf>,
    holding: HashSet<PathBuf>,
    declared: Gitignore,
}

#[derive(Clone)]
pub struct Project(Arc<Inner>);

pub fn git(folder: &Path, args: &[&str]) -> io::Result<Output> {
    Command::new("git")
        .args([
            "--no-pager",
            "-c",
            "core.quotepath=off",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "safe.bareRepository=explicit",
            "-C",
        ])
        .arg(folder)
        .args(args)
        .stdin(Stdio::null())
        .output()
}

fn tracked_files(folder: &Path) -> Vec<PathBuf> {
    let listed = git(folder, &["ls-files", "-z"])
        .ok()
        .filter(|output| output.status.success());
    listed.map_or_else(Vec::new, |output| {
        String::from_utf8_lossy(&output.stdout)
            .split('\0')
            .filter(|name| !name.is_empty())
            .map(PathBuf::from)
            .collect()
    })
}

fn ignored(folder: &Path) -> bool {
    git(folder, &["check-ignore", "--quiet", "--", "."]).is_ok_and(|output| output.status.success())
}

fn declared_in(root: &Path) -> Gitignore {
    let mut rules = GitignoreBuilder::new(root);
    for line in fs::read_to_string(root.join(ATTRIBUTES)).unwrap_or_default().lines() {
        let mut words = line.split_whitespace();
        let Some(pattern) = words.next().filter(|pattern| !pattern.starts_with(['#', '!', '['])) else {
            continue;
        };
        for word in words {
            let (name, value) = word.split_once('=').unwrap_or((word, "true"));
            let off = name.starts_with(['-', '!']) || value == "false";
            if DECLARED.contains(&name.trim_start_matches(['-', '!'])) {
                let _ = rules.add_line(None, &format!("{}{pattern}", if off { "!" } else { "" }));
            }
        }
    }
    rules.build().unwrap_or_else(|_| Gitignore::empty())
}

fn matches(pattern: &str, name: &str) -> bool {
    pattern
        .strip_prefix('*')
        .map_or(pattern == name, |ending| name.ends_with(ending))
}

fn cache(folder: &Path) -> bool {
    let mut start = [0; CACHE_SIGNATURE.len()];
    File::open(folder.join(CACHE_TAG))
        .and_then(|mut tag| tag.read_exact(&mut start))
        .is_ok_and(|()| start == CACHE_SIGNATURE)
}

fn names(folder: &Path) -> HashSet<String> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

fn marked(folder: &Path) -> bool {
    let inside = names(folder);
    let mark = |mark: &&str| {
        let first = mark.split('/').next().unwrap_or(mark);
        inside.contains(first) && folder.join(mark).exists()
    };
    (inside.contains(CACHE_TAG) && cache(folder))
        || MARKS.iter().any(mark)
        || (inside.contains(CMAKE_CACHE) && !inside.contains(CMAKE_MANIFEST))
}

fn built(folder: &Path, name: &str) -> bool {
    let mut makers = OUTPUTS
        .iter()
        .filter(|(_, made)| made.iter().any(|pattern| matches(pattern, name)))
        .flat_map(|(manifests, _)| manifests.iter())
        .peekable();
    if makers.peek().is_none() {
        return false;
    }
    let beside = folder.parent().map(names).unwrap_or_default();
    makers.any(|manifest| beside.iter().any(|name| matches(manifest, name)))
}

pub fn foreign(folder: &Path) -> bool {
    let name = file_name(folder);
    FIXED_NAMES.contains(&name.as_str())
        || FOREIGN_NAMES.contains(&name.to_lowercase().as_str())
        || marked(folder)
        || built(folder, &name)
}

pub fn environments(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join(ENVIRONMENT).is_file())
        .collect();
    found.sort();
    found
}

fn order(path: &Path) -> Vec<(bool, String)> {
    let depth = path.components().count();
    path.components()
        .enumerate()
        .map(|(index, part)| (index + 1 < depth, order_key(&part.as_os_str().to_string_lossy())))
        .collect()
}

impl Inner {
    fn foreign(&self, inner: &Path) -> bool {
        let folder = self.whole.join(inner);
        let name = file_name(inner);
        if FIXED_NAMES.contains(&name.as_str()) {
            return true;
        }
        if self.declared.matched(folder.join("any"), false).is_whitelist() {
            return false;
        }
        FOREIGN_NAMES.contains(&name.to_lowercase().as_str())
            || marked(&folder)
            || (!self.holding.contains(inner) && built(&folder, &name))
    }

    fn owns(&self, inner: &Path) -> bool {
        let mut folders: Vec<&Path> = inner
            .ancestors()
            .skip(1)
            .filter(|folder| !folder.as_os_str().is_empty())
            .collect();
        folders.reverse();
        !folders.into_iter().any(|folder| self.foreign(folder)) && self.written(inner)
    }

    fn written(&self, inner: &Path) -> bool {
        !self.declared.matched(self.whole.join(inner), false).is_ignore()
    }
}

impl Project {
    pub fn open(base: &Path) -> Self {
        let whole = absolute(base).unwrap_or_else(|_| base.to_path_buf());
        let root = whole.ancestors().find(|folder| folder.join(".git").exists());
        let tracked = root.map_or_else(Vec::new, |_| tracked_files(&whole));
        let hidden = root.is_some() && tracked.is_empty() && ignored(&whole);
        let holding = tracked
            .iter()
            .flat_map(|file| file.ancestors().skip(1))
            .map(Path::to_path_buf)
            .collect();
        Self(Arc::new(Inner {
            base: base.to_path_buf(),
            repository: root.is_some(),
            asked: hidden || marked(&whole),
            declared: declared_in(root.unwrap_or(&whole)),
            whole,
            tracked,
            holding,
        }))
    }

    pub fn owns(&self, file: &Path) -> bool {
        let inner = file
            .strip_prefix(&self.0.base)
            .or_else(|_| file.strip_prefix(&self.0.whole));
        inner.is_ok_and(|inner| self.0.owns(inner))
    }

    pub fn files(&self) -> Vec<PathBuf> {
        let (project, rules) = (Arc::clone(&self.0), !self.0.asked);
        let mut walk = WalkBuilder::new(&self.0.whole);
        walk.hidden(false)
            .ignore(rules)
            .git_ignore(rules)
            .git_exclude(rules)
            .git_global(rules)
            .parents(rules && self.0.repository)
            .require_git(self.0.repository)
            .filter_entry(move |entry| {
                let inner = entry.path().strip_prefix(&project.whole).unwrap_or(Path::new(""));
                if entry.depth() == 0 {
                    true
                } else if entry.file_type().is_some_and(|kind| kind.is_dir()) {
                    !project.foreign(inner)
                } else {
                    entry.file_name() != OsStr::new(".git")
                }
            });
        let mut found: HashSet<PathBuf> = walk
            .build()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_type()
                    .is_some_and(|kind| kind.is_file() || (kind.is_symlink() && entry.path().is_file()))
            })
            .filter_map(|entry| entry.path().strip_prefix(&self.0.whole).ok().map(Path::to_path_buf))
            .filter(|inner| self.0.written(inner))
            .collect();
        for inner in &self.0.tracked {
            if !found.contains(inner) && self.0.whole.join(inner).is_file() && self.0.owns(inner) {
                found.insert(inner.clone());
            }
        }
        let mut ordered: Vec<PathBuf> = found.into_iter().collect();
        ordered.sort_by_cached_key(|inner| order(inner));
        ordered.into_iter().map(|inner| self.0.base.join(inner)).collect()
    }
}

pub fn files(base: &Path) -> Vec<PathBuf> {
    if base.is_dir() {
        Project::open(base).files()
    } else {
        vec![base.to_path_buf()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("sources-{}", compat::uuid_hex()));
            fs::create_dir_all(&path).expect("folder");
            Self(path)
        }

        fn write(&self, name: &str, body: &str) -> &Self {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            fs::write(path, body).expect("file");
            self
        }

        fn git(&self, args: &[&str]) -> &Self {
            let whole = [&["-c", "user.name=t", "-c", "user.email=t@example.com"], args].concat();
            assert!(git(&self.0, &whole).expect("git").status.success(), "{args:?}");
            self
        }

        fn own(&self) -> Vec<String> {
            self.own_in("")
        }

        fn own_in(&self, inner: &str) -> Vec<String> {
            let base = self.0.join(inner);
            files(&base)
                .iter()
                .map(|file| {
                    file.strip_prefix(&base)
                        .expect("inside")
                        .to_string_lossy()
                        .replace('\\', "/")
                })
                .collect()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn tools_are_known_by_their_mark_whatever_the_folder_is_called() {
        let folder = Folder::new();
        let tag = String::from_utf8_lossy(CACHE_SIGNATURE).into_owned();
        folder
            .write("app.py", "")
            .write(".env/pyvenv.cfg", "")
            .write(".env/lib/a.py", "")
            .write("whatever/pyvenv.cfg", "")
            .write("whatever/lib/a.py", "")
            .write("conda/conda-meta/history", "")
            .write("conda/a.py", "")
            .write("artifacts/CACHEDIR.TAG", &tag)
            .write("artifacts/debug/a.rs", "")
            .write("deps-js/.modules.yaml", "")
            .write("deps-js/left/index.js", "")
            .write("php-deps/composer/installed.json", "{}")
            .write("php-deps/a/a.php", "")
            .write("obj-x64/CMakeCache.txt", "")
            .write("obj-x64/gen.c", "")
            .write("state/buildOutputCleanup/cache.properties", "")
            .write("state/a.kt", "")
            .write("notes/CACHEDIR.TAG", "not the signature")
            .write("notes/z.py", "");
        assert_eq!(folder.own(), ["app.py", "notes/CACHEDIR.TAG", "notes/z.py"]);
        assert_eq!(
            environments(&folder.0)
                .iter()
                .map(|path| file_name(path))
                .collect::<Vec<_>>(),
            [".env", "whatever"]
        );
    }

    #[test]
    fn a_build_folder_is_output_only_beside_its_manifest() {
        let folder = Folder::new();
        folder
            .write("mod/build.gradle", "")
            .write("mod/build/Made.java", "")
            .write("mod/.gradle/x.kts", "")
            .write("mod/src/A.java", "")
            .write("net/App.csproj", "")
            .write("net/obj/G.cs", "")
            .write("net/P.cs", "")
            .write("scripts/build/pack.py", "")
            .write("scripts/target/aim.py", "")
            .write("cmake/CMakeCache.txt", "")
            .write("cmake/CMakeLists.txt", "")
            .write("cmake/main.c", "")
            .write("web/vendor/lib.js", "")
            .write("web/node_modules/a/i.js", "");
        let own = folder.own();
        assert!(
            own.iter()
                .all(|file| !file.contains("Made") && !file.contains(".gradle/") && !file.contains("obj/"))
        );
        for kept in [
            "mod/src/A.java",
            "net/P.cs",
            "scripts/build/pack.py",
            "scripts/target/aim.py",
            "cmake/main.c",
        ] {
            assert!(own.iter().any(|file| file == kept), "{kept} in {own:?}");
        }
        assert!(!own.iter().any(|file| file.starts_with("web/")));
    }

    #[test]
    fn git_decides_what_it_ignores_and_what_it_keeps() {
        let folder = Folder::new();
        folder
            .write("package.json", "{}")
            .write(".gitignore", ".anything/\n*.log\nlib/\n")
            .write(".anything/deep/a.js", "")
            .write("run.log", "")
            .write("lib/kept.js", "")
            .write("lib/loose.js", "")
            .write("build/webpack.js", "")
            .write("out/made.js", "")
            .write("sub/.gitignore", "secret.js\n")
            .write("sub/secret.js", "")
            .write("sub/open.js", "")
            .git(&["init", "-q"])
            .git(&["add", "-f", "lib/kept.js", "build/webpack.js", "package.json"]);
        assert_eq!(
            folder.own(),
            [
                ".gitignore",
                "package.json",
                "build/webpack.js",
                "lib/kept.js",
                "sub/.gitignore",
                "sub/open.js"
            ]
        );
        assert_eq!(folder.own_in(".anything"), ["deep/a.js"]);
        assert_eq!(folder.own_in("sub"), [".gitignore", "open.js"]);
    }

    #[test]
    fn a_project_says_what_is_generated_or_vendored_in_its_attributes() {
        let folder = Folder::new();
        folder
            .write(
                ".gitattributes",
                "api/** linguist-generated=true\n*.pb.go linguist-generated\nvendor/** -linguist-vendored\n",
            )
            .write("api/client.ts", "")
            .write("a.pb.go", "")
            .write("a.go", "")
            .write("vendor/ours.go", "");
        assert_eq!(folder.own(), [".gitattributes", "a.go", "vendor/ours.go"]);
        let project = Project::open(&folder.0);
        assert!(project.owns(&folder.0.join("vendor/ours.go")) && !project.owns(&folder.0.join("api/client.ts")));
    }

    #[test]
    fn a_project_may_live_inside_a_folder_named_like_an_output() {
        let folder = Folder::new();
        folder.write("build/app/main.py", "").write("build/app/dist/a.py", "");
        assert_eq!(folder.own_in("build/app"), ["main.py"]);
        assert_eq!(folder.own_in("build/app/dist"), ["a.py"]);
    }
}
