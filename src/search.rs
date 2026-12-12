use crate::{config::Config, work::WorkControl};
use anyhow::{Result, bail};
use globset::{Glob, GlobMatcher};
use ignore::{WalkBuilder, WalkState};
use regex::{Regex, RegexBuilder};
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

const SKIP: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "obj",
    "bin",
    ".venv",
    "__pycache__",
    ".worktrees",
    ".runtime",
    ".target-validation",
    ".target-workflow-validation",
];
fn matcher(pattern: &str) -> Result<GlobMatcher> {
    Ok(Glob::new(pattern)?.compile_matcher())
}
fn excluded(path: &Path) -> bool {
    path.file_name()
        .and_then(|x| x.to_str())
        .is_some_and(|x| SKIP.contains(&x))
}
type Visitor<'a> = Box<dyn FnMut(Result<ignore::DirEntry, ignore::Error>) -> WalkState + Send + 'a>;

fn walk<'a>(
    base: &Path,
    include_ignored: bool,
    threads: usize,
    mut visitor: impl FnMut() -> Visitor<'a>,
) {
    let mut b = WalkBuilder::new(base);
    b.hidden(false)
        .ignore(!include_ignored)
        .git_ignore(!include_ignored)
        .git_global(!include_ignored)
        .git_exclude(!include_ignored)
        .require_git(false)
        .follow_links(false)
        .threads(threads)
        .filter_entry(move |e| {
            e.depth() == 0
                || !(e.file_type().is_some_and(|t| t.is_dir())
                    && (e.file_name() == ".git" || (!include_ignored && excluded(e.path()))))
        });
    if threads == 1 {
        let mut visit = visitor();
        for entry in b.build() {
            if matches!(visit(entry), WalkState::Quit) {
                break;
            }
        }
    } else {
        b.build_parallel().run(visitor);
    }
}
fn matches(glob: &GlobMatcher, p: &Path, base: &Path) -> bool {
    glob.is_match(p.file_name().unwrap_or_default())
        || glob.is_match(p.strip_prefix(base).unwrap_or(p))
}
pub fn find(
    cfg: &Config,
    root: &str,
    pattern: &str,
    limit: usize,
    dirs: bool,
    include_ignored: bool,
    control: &WorkControl,
) -> Result<Value> {
    let base = cfg.resolve(root, true)?;
    if !base.is_dir() {
        bail!("root is not a directory");
    }
    let glob = matcher(pattern)?;
    let cap = limit.clamp(1, 2000);
    let results = Arc::new(Mutex::new(Vec::<Value>::new()));
    let count = Arc::new(AtomicUsize::new(0));
    walk(&base, include_ignored, cfg.limits.search_threads, || {
        let (results, count, base, glob) =
            (results.clone(), count.clone(), base.clone(), glob.clone());
        Box::new(move |entry| {
            if control.check().is_err() || count.load(Ordering::Relaxed) >= cap {
                return WalkState::Quit;
            }
            let Ok(entry) = entry else {
                return WalkState::Continue;
            };
            let p = entry.path();
            if p == base {
                return WalkState::Continue;
            }
            let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
            if (dirs || !is_dir) && matches(&glob, p, &base) {
                let mut rows = results.lock().unwrap();
                if rows.len() < cap {
                    let meta = entry.metadata().ok();
                    rows.push(json!({"path":p.display().to_string(),"relative_path":p.strip_prefix(&base).unwrap_or(p).to_string_lossy(),
                        "type":if is_dir{"directory"}else{"file"},"size":meta.as_ref().and_then(|m|if m.is_file(){Some(m.len())}else{None})}));
                    count.store(rows.len(), Ordering::Relaxed);
                }
            }
            WalkState::Continue
        })
    });
    control.check()?;
    let mut rows = Arc::try_unwrap(results).unwrap().into_inner().unwrap();
    rows.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Ok(json!({"result":rows}))
}
#[allow(clippy::too_many_arguments)]
pub fn search(
    cfg: &Config,
    root: &str,
    query: &str,
    pattern: &str,
    regex: bool,
    case: bool,
    limit: usize,
    include_ignored: bool,
    control: &WorkControl,
) -> Result<Value> {
    if query.is_empty() {
        bail!("query is required");
    }
    let base = cfg.resolve(root, true)?;
    if !base.is_dir() {
        bail!("root is not a directory");
    }
    let glob = matcher(pattern)?;
    let expression = if regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    let matcher: Regex = RegexBuilder::new(&expression)
        .case_insensitive(!case)
        .build()?;
    let cap = limit.clamp(1, 2000);
    let results = Arc::new(Mutex::new(Vec::<Value>::new()));
    let count = Arc::new(AtomicUsize::new(0));
    walk(&base, include_ignored, cfg.limits.search_threads, || {
        let (results, count, base, glob, matcher) = (
            results.clone(),
            count.clone(),
            base.clone(),
            glob.clone(),
            matcher.clone(),
        );
        Box::new(move |entry| {
            if control.check().is_err() || count.load(Ordering::Relaxed) >= cap {
                return WalkState::Quit;
            }
            let Ok(entry) = entry else {
                return WalkState::Continue;
            };
            let p = entry.path();
            if !entry.file_type().is_some_and(|t| t.is_file()) || !matches(&glob, p, &base) {
                return WalkState::Continue;
            }
            if entry.metadata().is_ok_and(|m| m.len() > 2_000_000) {
                return WalkState::Continue;
            }
            let Ok(file) = fs::File::open(p) else {
                return WalkState::Continue;
            };
            let mut bytes = Vec::new();
            if file.take(2_000_001).read_to_end(&mut bytes).is_err() || bytes.len() > 2_000_000 {
                return WalkState::Continue;
            }
            let Ok(text) = String::from_utf8(bytes) else {
                return WalkState::Continue;
            };
            let mut local = Vec::new();
            for (index, line) in text.lines().enumerate() {
                if control.check().is_err() || count.load(Ordering::Relaxed) >= cap {
                    return WalkState::Quit;
                }
                for found in matcher.find_iter(line) {
                    local.push(json!({"path":p.display().to_string(),
                        "relative_path":p.strip_prefix(&base).unwrap_or(p).to_string_lossy(),
                        "line":index+1,"column":line[..found.start()].chars().count()+1,
                        "text":line.chars().take(500).collect::<String>()}));
                    if local.len() >= cap {
                        break;
                    }
                }
                if local.len() >= cap {
                    break;
                }
            }
            if !local.is_empty() {
                let mut rows = results.lock().unwrap();
                let remaining = cap.saturating_sub(rows.len());
                rows.extend(local.into_iter().take(remaining));
                count.store(rows.len(), Ordering::Relaxed);
            }
            WalkState::Continue
        })
    });
    control.check()?;
    let mut rows = Arc::try_unwrap(results).unwrap().into_inner().unwrap();
    rows.sort_by(|a, b| {
        a["path"]
            .as_str()
            .cmp(&b["path"].as_str())
            .then(a["line"].as_u64().cmp(&b["line"].as_u64()))
            .then(a["column"].as_u64().cmp(&b["column"].as_u64()))
    });
    Ok(json!({"result":rows}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_matches_skips_target() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("one.rs"), "one\nhello rust\n").unwrap();
        fs::create_dir(dir.path().join("target")).unwrap();
        fs::write(dir.path().join("target").join("hidden.rs"), "hello rust").unwrap();
        let c = Config {
            host: "127.0.0.1".into(),
            port: 8776,
            roots: vec![dir.path().canonicalize().unwrap()],
            executables: Default::default(),
            powershell_enabled: false,
            bypass_permissions: false,
            max_file_chars: 200000,
            max_output_lines: 5000,
            limits: Default::default(),
        };
        let control = WorkControl::new(std::time::Duration::from_secs(30));
        let found = find(&c, ".", "*.rs", 100, false, false, &control).unwrap();
        assert_eq!(found["result"].as_array().unwrap().len(), 1);
        let rows = search(&c, ".", "hello", "*.rs", false, false, 100, false, &control).unwrap();
        assert_eq!(rows["result"].as_array().unwrap().len(), 1);
        assert_eq!(rows["result"][0]["line"], 2);

        fs::write(dir.path().join(".gitignore"), "ignored.rs\n").unwrap();
        fs::write(dir.path().join("ignored.rs"), "hello rust").unwrap();
        fs::create_dir(dir.path().join(".runtime")).unwrap();
        fs::write(dir.path().join(".runtime/generated.rs"), "hello rust").unwrap();
        for threads in [1, 2] {
            let mut cfg = c.clone();
            cfg.limits.search_threads = threads;
            assert_eq!(
                find(&cfg, ".", "*.rs", 100, false, false, &control).unwrap()["result"]
                    .as_array()
                    .unwrap()
                    .len(),
                1
            );
            assert_eq!(
                search(
                    &cfg, ".", "hello", "*.rs", false, false, 100, true, &control
                )
                .unwrap()["result"]
                    .as_array()
                    .unwrap()
                    .len(),
                4
            );
        }
        let expired = WorkControl::new(std::time::Duration::ZERO);
        assert!(find(&c, ".", "*.rs", 100, false, false, &expired).is_err());
        assert!(search(&c, ".", "hello", "*.rs", false, false, 100, true, &expired).is_err());
    }
}
