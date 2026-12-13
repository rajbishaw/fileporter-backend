//! Where a copy lives (user file, code project, dependency folder), how sure
//! we are a duplicate group can be cleaned, and a one-line reason.

use std::collections::{HashMap, HashSet};

use fp_core::dto::{CopyContext, DuplicateConfidence, DuplicateExclusions, FileKind};

/// Folder names whose contents are dependencies or build output.
pub const DEPENDENCY_DIRS: &[&str] = &[
    "node_modules",
    ".terraform",
    "vendor",
    "venv",
    ".venv",
    "site-packages",
    "__pycache__",
    "target",
    "build",
    "dist",
    ".gradle",
    "Pods",
    ".next",
    ".nuxt",
    "bower_components",
    ".tox",
    ".mypy_cache",
    ".pytest_cache",
];

/// File names that make their folder a code project.
pub const MARKER_NAMES: &[&str] = &[
    "package.json",
    "go.mod",
    "Cargo.toml",
    "pyproject.toml",
    "requirements.txt",
    "setup.py",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "composer.json",
    "Gemfile",
];

/// Extensions that make their folder a code project.
pub const MARKER_EXTS: &[&str] = &["sln", "csproj", "tf"];

/// Folder names that make their parent a code project.
pub const MARKER_DIRS: &[&str] = &[".git", ".terraform"];

/// Whether a file at `rel` can change which folders are projects: a marker
/// file, or anything in or named like a marker folder.
pub fn is_marker_path(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    MARKER_NAMES.contains(&name)
        || ext.as_deref().is_some_and(|e| MARKER_EXTS.contains(&e))
        || rel.split('/').any(|seg| MARKER_DIRS.contains(&seg))
}

pub fn context_str(c: CopyContext) -> &'static str {
    match c {
        CopyContext::User => "user",
        CopyContext::Project => "project",
        CopyContext::Dependency => "dependency",
    }
}

pub fn context_from(s: &str) -> CopyContext {
    match s {
        "project" => CopyContext::Project,
        "dependency" => CopyContext::Dependency,
        _ => CopyContext::User,
    }
}

pub fn confidence_str(c: DuplicateConfidence) -> &'static str {
    match c {
        DuplicateConfidence::Safe => "safe",
        DuplicateConfidence::Review => "review",
        DuplicateConfidence::Keep => "keep",
    }
}

pub fn confidence_from(s: &str) -> DuplicateConfidence {
    match s {
        "safe" => DuplicateConfidence::Safe,
        "keep" => DuplicateConfidence::Keep,
        _ => DuplicateConfidence::Review,
    }
}

/// Project folders of one scan (relative paths), found from its own files.
#[derive(Debug, Default, Clone)]
pub struct Projects {
    roots: HashSet<String>,
}

impl Projects {
    /// From the paths of marker files (see [`MARKER_NAMES`] etc.). The
    /// scanned folder itself only counts through a `.git` folder: a stray
    /// `package.json` in Downloads doesn't make all of Downloads a project.
    pub fn from_marker_paths<'a>(paths: impl IntoIterator<Item = &'a str>) -> Self {
        let mut roots = HashSet::new();
        for p in paths {
            let segs: Vec<&str> = p.split('/').collect();
            let (dirs, name) = segs.split_at(segs.len() - 1);
            let name = name[0];
            let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
            let is_marker = MARKER_NAMES.contains(&name)
                || ext.as_deref().is_some_and(|e| MARKER_EXTS.contains(&e));
            if is_marker && !dirs.is_empty() {
                roots.insert(dirs.join("/"));
            }
            for (i, d) in dirs.iter().enumerate() {
                if MARKER_DIRS.contains(d) && (i > 0 || *d == ".git") {
                    roots.insert(dirs[..i].join("/"));
                }
            }
        }
        Self { roots }
    }

    /// The nearest project folder holding `rel_dir` (itself included).
    pub fn root_of<'a>(&self, rel_dir: &'a str) -> Option<&'a str> {
        let mut d = rel_dir;
        loop {
            if self.roots.contains(d) {
                return Some(d);
            }
            if d.is_empty() {
                return None;
            }
            d = d.rsplit_once('/').map_or("", |(p, _)| p);
        }
    }

    pub fn is_root(&self, rel_dir: &str) -> bool {
        self.roots.contains(rel_dir)
    }
}

/// The folder part of a relative path (`""` at the top).
pub fn parent(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(p, _)| p)
}

/// Index of the first folder segment that is a dependency folder.
fn dependency_segment(rel_dir: &str) -> Option<usize> {
    if rel_dir.is_empty() {
        return None;
    }
    rel_dir
        .split('/')
        .position(|s| DEPENDENCY_DIRS.contains(&s))
}

/// Context of a file at `rel` (relative to the scanned folder).
pub fn classify(rel: &str, projects: &Projects) -> CopyContext {
    classify_dir(parent(rel), projects)
}

/// Context of anything inside folder `rel_dir`.
pub fn classify_dir(rel_dir: &str, projects: &Projects) -> CopyContext {
    if dependency_segment(rel_dir).is_some() {
        CopyContext::Dependency
    } else if projects.root_of(rel_dir).is_some() {
        CopyContext::Project
    } else {
        CopyContext::User
    }
}

/// The group's context: `project` if any copy is in a project, else
/// `dependency` if any copy is in a dependency folder, else `user`.
pub fn group_context(ctxs: impl IntoIterator<Item = CopyContext>) -> CopyContext {
    let mut out = CopyContext::User;
    for c in ctxs {
        match c {
            CopyContext::Project => return CopyContext::Project,
            CopyContext::Dependency => out = CopyContext::Dependency,
            CopyContext::User => {}
        }
    }
    out
}

/// A name without a copy suffix: "x (1).pdf", "x copy.pdf", "x copy 2.pdf",
/// "x - Copy.pdf", "x - Copy (2).pdf" all give ("x", "pdf", true).
pub fn strip_copy_suffix(name: &str) -> (String, String, bool) {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, e.to_lowercase()),
        _ => (name, String::new()),
    };
    let mut s = stem.trim_end();
    let mut copy = false;
    // " (n)"
    if let Some(inner) = s.strip_suffix(')') {
        if let Some((head, n)) = inner.rsplit_once(" (") {
            if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) {
                s = head;
                copy = true;
            }
        }
    }
    let lower = s.to_lowercase();
    if lower.len() != s.len() {
        // Lowercasing changed byte lengths (rare scripts): compare as is.
        return (lower, ext, copy);
    }
    for suffix in [" - copy", " copy"] {
        if let Some(head) = lower.strip_suffix(suffix) {
            s = &s[..head.len()];
            copy = true;
            break;
        }
        // " copy 2"
        if let Some((head, n)) = lower.rsplit_once(' ') {
            if !n.is_empty()
                && n.chars().all(|c| c.is_ascii_digit())
                && head.ends_with(suffix)
                && !copy
            {
                s = &s[..head.len() - suffix.len()];
                copy = true;
                break;
            }
        }
    }
    (s.to_lowercase(), ext, copy)
}

/// True when every name is the same base name and at least one has a copy
/// suffix ("x.pdf", "x (1).pdf").
pub fn copy_named<'a>(names: impl IntoIterator<Item = &'a str>) -> bool {
    let mut base: Option<(String, String)> = None;
    let mut any = false;
    for n in names {
        let (b, e, c) = strip_copy_suffix(n);
        any |= c;
        match &base {
            None => base = Some((b, e)),
            Some(x) if *x != (b, e) => return false,
            _ => {}
        }
    }
    any
}

fn media(k: FileKind) -> bool {
    matches!(
        k,
        FileKind::Image
            | FileKind::Video
            | FileKind::Audio
            | FileKind::Document
            | FileKind::Archive
    )
}

/// One copy, for confidence and reason.
pub struct Copy<'a> {
    pub rel_path: &'a str,
    pub name: &'a str,
    pub kind: FileKind,
    pub context: CopyContext,
    /// Display name of the scanned folder it's in.
    pub root_name: &'a str,
    /// Its project folder (relative), if any.
    pub project: Option<&'a str>,
}

pub fn confidence(group: CopyContext, copies: &[Copy<'_>]) -> DuplicateConfidence {
    if group != CopyContext::User {
        return DuplicateConfidence::Keep;
    }
    if copies.iter().all(|c| media(c.kind)) || copy_named(copies.iter().map(|c| c.name)) {
        DuplicateConfidence::Safe
    } else {
        DuplicateConfidence::Review
    }
}

/// "1,324".
pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn last_segment(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

/// The npm package folder holding `rel` (the part up to the package after
/// the last node_modules, `@scope/name` included).
fn npm_package(rel: &str) -> Option<&str> {
    let i = rel.rfind("node_modules/")? + "node_modules/".len();
    let rest = &rel[i..];
    let mut parts = rest.splitn(3, '/');
    let first = parts.next()?;
    let len = if first.starts_with('@') {
        first.len() + 1 + parts.next()?.len()
    } else {
        first.len()
    };
    // A file directly in node_modules isn't in a package.
    rest.get(len..).filter(|r| r.starts_with('/'))?;
    Some(&rel[..i + len])
}

/// The outermost dependency folder name of a path.
fn dependency_name(rel: &str) -> Option<&str> {
    let dir = parent(rel);
    dependency_segment(dir).and_then(|i| dir.split('/').nth(i))
}

fn noun(k: FileKind) -> &'static str {
    match k {
        FileKind::Image => "photo",
        FileKind::Video => "video",
        FileKind::Audio => "audio file",
        FileKind::Document => "document",
        FileKind::Archive => "archive",
        FileKind::Code => "code file",
        FileKind::Other => "file",
    }
}

/// One plain line explaining a group.
pub fn reason(group: CopyContext, copies: &[Copy<'_>]) -> String {
    let n = copies.len();
    let first = &copies[0];
    let same_name = copies.iter().all(|c| c.name == first.name);
    let what = if same_name {
        format!("{} copies of {}", thousands(n), first.name)
    } else {
        format!("{} identical files", thousands(n))
    };
    match group {
        CopyContext::Dependency => {
            let names: HashSet<&str> = copies
                .iter()
                .filter_map(|c| dependency_name(c.rel_path))
                .collect();
            let all_npm = names.len() == 1 && names.contains("node_modules");
            if all_npm {
                let pkgs: HashSet<&str> = copies
                    .iter()
                    .filter_map(|c| npm_package(c.rel_path))
                    .collect();
                if pkgs.len() == n {
                    return format!("{what}, each inside a different npm package");
                }
            }
            let mut names: Vec<&str> = names.into_iter().collect();
            names.sort();
            if names.len() == 1 {
                format!("{what} inside {} folders", names[0])
            } else {
                format!("{what} inside dependency and build folders")
            }
        }
        CopyContext::Project => {
            let projects: HashSet<(&str, &str)> = copies
                .iter()
                .filter_map(|c| c.project.map(|p| (c.root_name, p)))
                .collect();
            if projects.len() >= 2 {
                format!(
                    "{what} in {} different code projects",
                    thousands(projects.len())
                )
            } else {
                let (root, p) = projects.into_iter().next().unwrap_or((first.root_name, ""));
                let name = if p.is_empty() { root } else { last_segment(p) };
                format!("{what} inside the code project “{name}”")
            }
        }
        CopyContext::User => {
            if copy_named(copies.iter().map(|c| c.name)) {
                let orig = copies.iter().find(|c| !strip_copy_suffix(c.name).2);
                let copy = copies.iter().find(|c| strip_copy_suffix(c.name).2);
                if let (Some(o), Some(c)) = (orig, copy) {
                    return format!("“{}” is a copy of “{}”", c.name, o.name);
                }
                return format!("{what}, named like copies");
            }
            let kinds: HashSet<FileKind> = copies.iter().map(|c| c.kind).collect();
            let thing = if kinds.len() == 1 {
                noun(first.kind)
            } else {
                "file"
            };
            let times = if n == 2 {
                "twice".to_string()
            } else {
                format!("{} times", thousands(n))
            };
            let dirs: HashSet<(&str, &str)> = copies
                .iter()
                .map(|c| (c.root_name, parent(c.rel_path)))
                .collect();
            let place = if dirs.len() == 1 {
                let d = parent(first.rel_path);
                if d.is_empty() {
                    first.root_name.to_string()
                } else {
                    last_segment(d).to_string()
                }
            } else {
                format!("{} different folders", thousands(dirs.len()))
            };
            format!("Same {thing} saved {times} in {place}")
        }
    }
}

/// Case-insensitive glob with `*` and `?`.
pub fn glob(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let s: Vec<char> = name.to_lowercase().chars().collect();
    let (mut pi, mut si) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Exclusions made ready for matching.
pub struct Excluder {
    patterns: Vec<String>,
    rel_folders: Vec<String>,
    abs_folders: Vec<std::path::PathBuf>,
}

impl Excluder {
    pub fn new(ex: &DuplicateExclusions) -> Self {
        let mut rel_folders = Vec::new();
        let mut abs_folders = Vec::new();
        for f in &ex.folders {
            let f = f.trim();
            if f.is_empty() {
                continue;
            }
            let p = std::path::Path::new(f);
            if p.is_absolute() {
                // Canonical even if it doesn't exist yet (its nearest
                // existing parent is), so it compares with scan roots.
                abs_folders.push(fp_fs::paths::resolve_lenient(p));
            } else {
                let norm = f.replace('\\', "/").trim_matches('/').to_string();
                if !norm.is_empty() {
                    rel_folders.push(norm);
                }
            }
        }
        Self {
            patterns: ex
                .patterns
                .iter()
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect(),
            rel_folders,
            abs_folders,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty() && self.rel_folders.is_empty() && self.abs_folders.is_empty()
    }

    /// Whether a file (name, path relative to `root`) is excluded.
    pub fn excludes(&self, root: &std::path::Path, rel: &str, name: &str) -> bool {
        if self.patterns.iter().any(|p| glob(p, name)) {
            return true;
        }
        if self.rel_folders.iter().any(|f| {
            rel.len() > f.len() && rel.starts_with(f.as_str()) && rel.as_bytes()[f.len()] == b'/'
        }) {
            return true;
        }
        !self.abs_folders.is_empty() && {
            let abs = fp_fs::scan::rel_to_path(root, rel);
            self.abs_folders
                .iter()
                .any(|f| fp_fs::paths::is_within(&abs, f))
        }
    }
}

/// Per-scan context data for building groups.
pub struct ScanContext {
    pub root: std::path::PathBuf,
    pub root_name: String,
    pub projects: Projects,
}

/// Count of copies per context; handy in tests.
pub fn count_contexts(ctxs: &[CopyContext]) -> HashMap<CopyContext, usize> {
    let mut m = HashMap::new();
    for c in ctxs {
        *m.entry(*c).or_insert(0) += 1;
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn projects(paths: &[&str]) -> Projects {
        Projects::from_marker_paths(paths.iter().copied())
    }

    #[test]
    fn classifies_dependency_project_and_user() {
        let p = projects(&[
            "code/web/package.json",
            "code/infra/main.tf",
            "code/api/.git/HEAD",
            "package.json",
            "code/tool/App.csproj",
        ]);
        assert_eq!(classify("code/web/src/a.js", &p), CopyContext::Project);
        assert_eq!(
            classify("code/web/node_modules/x/LICENSE", &p),
            CopyContext::Dependency
        );
        assert_eq!(classify("code/infra/vars.json", &p), CopyContext::Project);
        assert_eq!(classify("code/api/src/main.go", &p), CopyContext::Project);
        assert_eq!(classify("code/tool/Program.cs", &p), CopyContext::Project);
        // A stray package.json at the top doesn't make everything a project.
        assert_eq!(classify("photo.jpg", &p), CopyContext::User);
        assert_eq!(classify("Pictures/photo.jpg", &p), CopyContext::User);
        // Dependency folders count even outside a project.
        assert_eq!(classify("old/venv/lib/x.py", &p), CopyContext::Dependency);
        // Only folder segments count, not the file name.
        assert_eq!(classify("notes/build", &p), CopyContext::User);
        assert_eq!(p.root_of("code/web/src"), Some("code/web"));
        // .git at the top makes the scanned folder a project.
        let top = projects(&[".git/config"]);
        assert_eq!(classify("a.txt", &top), CopyContext::Project);
    }

    #[test]
    fn group_context_is_most_protective() {
        use CopyContext::*;
        assert_eq!(group_context([User, User]), User);
        assert_eq!(group_context([Dependency, Dependency]), Dependency);
        assert_eq!(group_context([User, Dependency]), Dependency);
        assert_eq!(group_context([Dependency, Project, User]), Project);
    }

    #[test]
    fn copy_names() {
        assert_eq!(
            strip_copy_suffix("x (1).pdf"),
            ("x".into(), "pdf".into(), true)
        );
        assert_eq!(
            strip_copy_suffix("x copy.PDF"),
            ("x".into(), "pdf".into(), true)
        );
        assert_eq!(
            strip_copy_suffix("x copy 2.pdf"),
            ("x".into(), "pdf".into(), true)
        );
        assert_eq!(
            strip_copy_suffix("x - Copy (2).pdf"),
            ("x".into(), "pdf".into(), true)
        );
        assert_eq!(
            strip_copy_suffix("x.pdf"),
            ("x".into(), "pdf".into(), false)
        );
        assert!(!strip_copy_suffix("photocopy.pdf").2);
        assert!(copy_named(["x.pdf", "x (1).pdf"]));
        assert!(!copy_named(["x.pdf", "y (1).pdf"]));
        assert!(!copy_named(["x.pdf", "x.pdf"]));
    }

    fn copy<'a>(rel: &'a str, kind: FileKind, ctx: CopyContext) -> Copy<'a> {
        Copy {
            rel_path: rel,
            name: rel.rsplit('/').next().unwrap(),
            kind,
            context: ctx,
            root_name: "Downloads",
            project: None,
        }
    }

    #[test]
    fn confidence_and_reasons() {
        use CopyContext::*;
        let photos = [
            copy("IMG_1.jpg", FileKind::Image, User),
            copy("IMG_2.jpg", FileKind::Image, User),
        ];
        assert_eq!(confidence(User, &photos), DuplicateConfidence::Safe);
        assert_eq!(reason(User, &photos), "Same photo saved twice in Downloads");

        let named = [
            copy("a/notes.txt", FileKind::Other, User),
            copy("b/notes (1).txt", FileKind::Other, User),
        ];
        assert_eq!(confidence(User, &named), DuplicateConfidence::Safe);
        assert_eq!(
            reason(User, &named),
            "“notes (1).txt” is a copy of “notes.txt”"
        );

        let code = [
            copy("a/x.js", FileKind::Code, User),
            copy("b/y.js", FileKind::Code, User),
            copy("c/y.js", FileKind::Code, User),
        ];
        assert_eq!(confidence(User, &code), DuplicateConfidence::Review);
        assert_eq!(
            reason(User, &code),
            "Same code file saved 3 times in 3 different folders"
        );

        let lic: Vec<String> = (0..1324)
            .map(|i| format!("p/node_modules/pkg{i}/LICENSE"))
            .collect();
        let lic: Vec<Copy> = lic
            .iter()
            .map(|r| copy(r, FileKind::Other, Dependency))
            .collect();
        assert_eq!(confidence(Dependency, &lic), DuplicateConfidence::Keep);
        assert_eq!(
            reason(Dependency, &lic),
            "1,324 copies of LICENSE, each inside a different npm package"
        );
        let tf = [
            copy("a/.terraform/m/x.tf", FileKind::Code, Dependency),
            copy("b/.terraform/m/x.tf", FileKind::Code, Dependency),
        ];
        assert_eq!(
            reason(Dependency, &tf),
            "2 copies of x.tf inside .terraform folders"
        );

        let mut proj = [
            copy("web/logo.png", FileKind::Image, Project),
            copy("api/logo.png", FileKind::Image, Project),
        ];
        proj[0].project = Some("web");
        proj[1].project = Some("api");
        assert_eq!(confidence(Project, &proj), DuplicateConfidence::Keep);
        assert_eq!(
            reason(Project, &proj),
            "2 copies of logo.png in 2 different code projects"
        );
        proj[1].project = Some("web");
        assert_eq!(
            reason(Project, &proj),
            "2 copies of logo.png inside the code project “web”"
        );
    }

    #[test]
    fn globs_and_exclusions() {
        assert!(glob("*.tf", "main.TF"));
        assert!(glob("LICENSE", "license"));
        assert!(glob("a?c*", "abcdef"));
        assert!(!glob("*.json", "a.jsonx"));
        let ex = Excluder::new(&DuplicateExclusions {
            folders: vec!["code/old/".into(), "/nowhere/abs".into()],
            patterns: vec!["*.tf".into()],
        });
        // An absolute root on every OS ("/r" isn't absolute on Windows).
        let root_buf = std::path::PathBuf::from(if cfg!(windows) { r"C:\r" } else { "/r" });
        let root = root_buf.as_path();
        assert!(ex.excludes(root, "x/main.tf", "main.tf"));
        assert!(ex.excludes(root, "code/old/a.txt", "a.txt"));
        assert!(!ex.excludes(root, "code/older/a.txt", "a.txt"));
        assert!(!ex.excludes(root, "a.txt", "a.txt"));
        let abs = Excluder::new(&DuplicateExclusions {
            folders: vec![root.join("sub").to_string_lossy().into_owned()],
            patterns: vec![],
        });
        assert!(abs.excludes(root, "sub/a.txt", "a.txt"));
        assert!(!abs.excludes(root, "subway/a.txt", "a.txt"));
    }

    #[test]
    fn absolute_exclusion_of_a_folder_that_doesnt_exist_yet() {
        // Typed as the user sees it (on macOS the temp folder is reached
        // through the /var symlink); the scan root is canonical.
        let dir = tempfile::tempdir().unwrap();
        let root = fp_fs::paths::canonicalize(dir.path()).unwrap();
        let typed = dir.path().join("Later").join("Old");
        let ex = Excluder::new(&DuplicateExclusions {
            folders: vec![typed.to_string_lossy().into_owned()],
            patterns: vec![],
        });
        assert!(ex.excludes(&root, "Later/Old/a.txt", "a.txt"));
        assert!(!ex.excludes(&root, "Later/a.txt", "a.txt"));
    }

    #[test]
    fn npm_packages() {
        assert_eq!(
            npm_package("p/node_modules/a/LICENSE"),
            Some("p/node_modules/a")
        );
        assert_eq!(
            npm_package("node_modules/@s/b/lib/x.js"),
            Some("node_modules/@s/b")
        );
        assert_eq!(npm_package("node_modules/.package-lock.json"), None);
        assert_eq!(thousands(1324), "1,324");
        assert_eq!(thousands(999), "999");
    }
}
