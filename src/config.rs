use anyhow::{Context, Result, bail};
use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub roots: Vec<PathBuf>,
    pub executables: HashSet<String>,
    pub powershell_enabled: bool,
    pub bypass_permissions: bool,
    pub max_file_chars: usize,
    pub max_output_lines: usize,
    pub limits: Limits,
}

#[derive(Debug, Clone)]
pub struct Limits {
    pub max_file_bytes: u64,
    pub max_output_bytes: usize,
    pub max_line_bytes: usize,
    pub max_processes: usize,
    pub blocking_tasks: usize,
    pub concurrent_searches: usize,
    pub search_threads: usize,
    pub work_timeout_seconds: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_file_bytes: 512 * 1024 * 1024,
            max_output_bytes: 256 * 1024,
            max_line_bytes: 64 * 1024,
            max_processes: 16,
            blocking_tasks: 8,
            concurrent_searches: 4,
            search_threads: 1,
            work_timeout_seconds: 30,
        }
    }
}

fn limit_env(name: &str, default: usize, max: usize) -> Result<usize> {
    let Some(value) = env::var_os(name) else {
        return Ok(default);
    };
    let value: usize = value
        .to_string_lossy()
        .parse()
        .with_context(|| format!("{name} must be an integer"))?;
    if value == 0 || value > max {
        bail!("{name} must be in 1..={max}");
    }
    Ok(value)
}

impl Limits {
    fn from_env() -> Result<Self> {
        let defaults = Self::default();
        Ok(Self {
            max_file_bytes: limit_env(
                "CHAT_DEVKIT_MAX_FILE_BYTES",
                defaults.max_file_bytes as usize,
                4 * 1024 * 1024 * 1024,
            )? as u64,
            max_output_bytes: limit_env(
                "CHAT_DEVKIT_MAX_OUTPUT_BYTES",
                defaults.max_output_bytes,
                16 * 1024 * 1024,
            )?,
            max_line_bytes: limit_env(
                "CHAT_DEVKIT_MAX_LINE_BYTES",
                defaults.max_line_bytes,
                1024 * 1024,
            )?,
            max_processes: limit_env("CHAT_DEVKIT_MAX_PROCESSES", defaults.max_processes, 128)?,
            blocking_tasks: limit_env("CHAT_DEVKIT_BLOCKING_TASKS", defaults.blocking_tasks, 64)?,
            concurrent_searches: limit_env(
                "CHAT_DEVKIT_CONCURRENT_SEARCHES",
                defaults.concurrent_searches,
                32,
            )?,
            search_threads: limit_env("CHAT_DEVKIT_SEARCH_THREADS", defaults.search_threads, 16)?,
            work_timeout_seconds: limit_env(
                "CHAT_DEVKIT_WORK_TIMEOUT_SECONDS",
                defaults.work_timeout_seconds as usize,
                600,
            )? as u64,
        })
    }
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let cwd = env::current_dir()?;
        let roots_raw = env::var("CHAT_DEVKIT_ALLOWED_ROOTS")
            .unwrap_or_else(|_| cwd.to_string_lossy().into_owned());
        let roots: Vec<PathBuf> = roots_raw
            .split(';')
            .filter(|v| !v.trim().is_empty())
            .map(|v| PathBuf::from(v.trim()).canonicalize())
            .collect::<Result<Vec<_>, _>>()
            .context("CHAT_DEVKIT_ALLOWED_ROOTS must contain existing directories")?;
        if roots.is_empty() {
            bail!("at least one allowed root is required");
        }
        let exe = env::var("CHAT_DEVKIT_EXECUTABLES").unwrap_or_else(|_| {
            "git,cargo,rustc,dotnet,msbuild,cmake,make,ninja,rg,python,node,npm".into()
        });
        let bypass_permissions = env::var("CHAT_DEVKIT_BYPASS_PERMISSIONS")
            .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        Ok(Self {
            bypass_permissions,
            host: env::var("CHAT_DEVKIT_HOST").unwrap_or_else(|_| "127.0.0.1".into()),
            port: env::var("CHAT_DEVKIT_PORT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(8776),
            roots,
            executables: exe
                .split(',')
                .map(|v| v.trim().to_ascii_lowercase())
                .filter(|v| !v.is_empty())
                .collect(),
            powershell_enabled: env::var("CHAT_DEVKIT_ENABLE_POWERSHELL")
                .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true")),
            max_file_chars: 200_000,
            max_output_lines: 5_000,
            limits: Limits::from_env()?,
        })
    }
    pub fn root(&self) -> &Path {
        &self.roots[0]
    }

    /// Resolves symlink/reparse targets including a not-yet-existing final component.
    pub fn resolve(&self, raw: &str, must_exist: bool) -> Result<PathBuf> {
        let supplied = PathBuf::from(raw);
        let full = if supplied.is_absolute() {
            supplied
        } else {
            self.root().join(supplied)
        };
        let absolute = if full.exists() {
            full.canonicalize()
                .with_context(|| format!("canonicalize {}", full.display()))?
        } else {
            let mut parent = full.as_path();
            let mut suffix = Vec::new();
            while !parent.exists() {
                let name = parent.file_name().context("invalid filesystem path")?;
                suffix.push(name.to_os_string());
                parent = parent.parent().context("invalid filesystem parent")?;
            }
            let mut canonical = parent.canonicalize()?;
            while let Some(component) = suffix.pop() {
                if component == ".." {
                    bail!("parent traversal is not allowed");
                }
                if component != "." {
                    canonical.push(component);
                }
            }
            canonical
        };
        if !self.bypass_permissions && !self.roots.iter().any(|root| absolute.starts_with(root)) {
            bail!(
                "path is outside CHAT_DEVKIT_ALLOWED_ROOTS: {}",
                absolute.display()
            );
        }
        if must_exist && !absolute.exists() {
            bail!("path does not exist: {}", absolute.display());
        }
        Ok(absolute)
    }

    pub fn writable(&self, raw: &str) -> Result<PathBuf> {
        let path = self.resolve(raw, false)?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let ext = path
            .extension()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if name == ".env"
            || name.starts_with(".env.")
            || ["key", "pem", "pfx", "p12"].contains(&ext.as_str())
        {
            bail!("writing secret or credential paths is blocked");
        }
        let parts: Vec<_> = path
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
            .collect();
        if let Some(i) = parts.iter().position(|p| p == ".git")
            && matches!(
                parts.get(i + 1).map(|v| v.as_str()),
                Some("config" | "hooks")
            )
        {
            bail!("writing Git control files is blocked");
        }
        Ok(path)
    }

    pub fn executable(&self, raw: &str) -> Result<String> {
        if raw.trim().is_empty() {
            bail!("executable is required");
        }
        if self.bypass_permissions {
            return Ok(raw.to_owned());
        }
        let path = Path::new(raw);
        if path.components().count() != 1 || path.is_absolute() || raw.contains(':') {
            bail!("executable must be an allowlisted command name (no path)");
        }
        let name = raw.to_ascii_lowercase();
        let short = name.strip_suffix(".exe").unwrap_or(&name);
        if !self.executables.contains(&name) && !self.executables.contains(short) {
            bail!("executable '{raw}' is not allowlisted");
        }
        Ok(raw.to_owned())
    }
}

/// Convert Windows verbatim paths (\\\\?\\D:\\...) to ordinary absolute paths for
/// external tools such as MSBuild that cannot parse the verbatim prefix.
pub fn subprocess_path(path: &Path) -> String {
    let value = path.to_string_lossy().into_owned();
    #[cfg(windows)]
    {
        if let Some(rest) = value.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{}", rest);
        }
        if let Some(rest) = value.strip_prefix(r"\\?\") {
            return rest.to_string();
        }
    }
    value
}

pub fn read_text_lossy(path: &Path) -> Result<String> {
    let bytes = fs::read(path)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_parent_and_symlink_escapes() {
        let inside = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let cfg = Config {
            host: "127.0.0.1".into(),
            port: 8776,
            roots: vec![inside.path().canonicalize().unwrap()],
            executables: HashSet::new(),
            powershell_enabled: false,
            bypass_permissions: false,
            max_file_chars: 200000,
            max_output_lines: 100,
            limits: Default::default(),
        };
        assert!(cfg.resolve("ok/new.txt", false).is_ok());
        assert!(cfg.resolve("../escape.txt", false).is_err());
        assert!(
            cfg.resolve(outside.path().to_str().unwrap(), false)
                .is_err()
        );
        assert!(cfg.writable(".env").is_err());
        assert!(cfg.writable(".git/config").is_err());
    }

    #[test]
    fn bypass_allows_outside_roots_and_arbitrary_executables_but_protects_writes() {
        let inside = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let mut cfg = Config {
            host: "127.0.0.1".into(),
            port: 8776,
            roots: vec![inside.path().canonicalize().unwrap()],
            executables: HashSet::new(),
            powershell_enabled: false,
            bypass_permissions: false,
            max_file_chars: 200_000,
            max_output_lines: 100,
            limits: Default::default(),
        };
        let outside_file = outside.path().join("new.txt");
        assert!(cfg.resolve(outside_file.to_str().unwrap(), false).is_err());
        assert!(cfg.executable("powershell.exe").is_err());
        cfg.bypass_permissions = true;
        assert!(cfg.resolve(outside_file.to_str().unwrap(), false).is_ok());
        assert!(cfg.writable(outside_file.to_str().unwrap()).is_ok());
        assert_eq!(cfg.executable("powershell.exe").unwrap(), "powershell.exe");
        assert_eq!(
            cfg.executable("C:\\Windows\\System32\\cmd.exe").unwrap(),
            "C:\\Windows\\System32\\cmd.exe"
        );
        assert!(
            cfg.writable(outside.path().join(".env").to_str().unwrap())
                .is_err()
        );
        assert!(
            cfg.writable(outside.path().join("private.pem").to_str().unwrap())
                .is_err()
        );
        assert!(
            cfg.writable(outside.path().join(".git").join("config").to_str().unwrap())
                .is_err()
        );
    }
}
