//! Small, session-scoped build -> validation -> release pipeline.
//! Release processes belong to the current MCP runtime; they are not adopted
//! after a DevKit restart. JSON validation/release evidence stays on disk.
use crate::{
    config::{Config, subprocess_path},
    files, output,
    process::ProcessManager,
};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    process::Command,
    sync::{Mutex, OwnedMutexGuard, RwLock, Semaphore},
};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize)]
struct Step {
    name: String,
    task_id: String,
    exit_code: Option<i32>,
    elapsed_ms: u128,
    status: String,
}
#[derive(Clone, Debug, Serialize)]
struct Validation {
    validation_id: String,
    repo: String,
    git_head: String,
    kind: String,
    artifact: String,
    artifact_sha256: Option<String>,
    status: String,
    current_step: Option<String>,
    steps: Vec<Step>,
    tests_passed: Option<u32>,
    error: Option<String>,
    evidence_path: String,
    created_at: u64,
    finished_at: Option<u64>,
}
#[derive(Clone, Debug, Serialize)]
struct Release {
    release_id: String,
    validation_id: String,
    repo: String,
    artifact: String,
    task_id: String,
    pid: Option<u32>,
    health_url: String,
    status: String,
    health: String,
    evidence_path: String,
    error: Option<String>,
    started_at: u64,
}
type Records<T> = Arc<RwLock<HashMap<String, Arc<Mutex<T>>>>>;

#[derive(Clone)]
pub struct WorkflowManager {
    validations: Records<Validation>,
    releases: Records<Release>,
    release_guard: Arc<Mutex<()>>,
    validation_slots: Arc<Semaphore>,
}
impl Default for WorkflowManager {
    fn default() -> Self {
        Self {
            validations: Default::default(),
            releases: Default::default(),
            release_guard: Default::default(),
            validation_slots: Arc::new(Semaphore::new(2)),
        }
    }
}
async fn record<T>(store: &Records<T>, id: &str) -> Result<Arc<Mutex<T>>> {
    store
        .read()
        .await
        .get(id)
        .cloned()
        .context("unknown workflow ID")
}
fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
async fn evidence_dir() -> Result<PathBuf> {
    let root = std::env::current_dir()?.join(".runtime").join("workflows");
    tokio::fs::create_dir_all(&root).await?;
    Ok(root)
}
async fn persist<T: Serialize + Clone + Send + Sync + 'static>(
    path: &str,
    value: &T,
) -> Result<()> {
    let file = PathBuf::from(path);
    let value = value.clone();
    tokio::task::spawn_blocking(move || persist_sync(&file, &value))
        .await
        .context("evidence writer failed")?
}
fn persist_sync(file: &Path, value: &impl Serialize) -> Result<()> {
    let tmp = file.with_extension(format!("{}.tmp", Uuid::new_v4().simple()));
    fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    if let Err(error) = fs::rename(&tmp, file) {
        let _ = fs::remove_file(&tmp);
        return Err(error.into());
    }
    Ok(())
}
async fn persist_locked<T: Serialize + Send + Sync + 'static>(
    path: String,
    row: OwnedMutexGuard<T>,
) -> Result<OwnedMutexGuard<T>> {
    tokio::task::spawn_blocking(move || {
        // The writer owns the record lock until rename finishes, including on request cancellation.
        persist_sync(Path::new(&path), &*row)?;
        Ok(row)
    })
    .await
    .context("evidence writer failed")?
}
async fn sha(path: &Path) -> Result<String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || files::sha_file(&path))
        .await
        .context("artifact hash worker failed")?
}
async fn git_output(repo: &str, args: &[&str]) -> Result<String> {
    let output = output::capture(
        Command::new("git").arg("-C").arg(repo).args(args),
        256 * 1024,
        Duration::from_secs(90),
    )
    .await?;
    if !output.status.success() {
        bail!(
            "git {} failed: code {:?}",
            args.join(" "),
            output.status.code()
        );
    }
    if output.truncated {
        bail!("git output exceeded workflow capture limit");
    }
    Ok(output.stdout.trim().to_owned())
}
async fn git_identity(repo: &str, allow_dirty: bool) -> Result<String> {
    let head = git_output(repo, &["rev-parse", "HEAD"]).await?;
    if !allow_dirty
        && !git_output(repo, &["status", "--porcelain"])
            .await?
            .is_empty()
    {
        bail!("repository is dirty; commit changes or explicitly set allow_dirty=true");
    }
    Ok(head)
}
fn scoped_artifact(cfg: &Config, repo: &Path, raw: &str, must_exist: bool) -> Result<PathBuf> {
    if raw.trim().is_empty() {
        bail!("artifact path is required");
    }
    let supplied = Path::new(raw);
    let full = if supplied.is_absolute() {
        supplied.to_path_buf()
    } else {
        repo.join(supplied)
    };
    let path = cfg.resolve(&subprocess_path(&full), must_exist)?;
    if !path.starts_with(repo) {
        bail!("artifact must remain inside the selected repository");
    }
    Ok(path)
}
async fn push_step(store: &Records<Validation>, id: &str, step: Step) -> Result<()> {
    let item = record(store, id).await?;
    let mut row = item.lock_owned().await;
    row.steps.push(step);
    row.current_step = None;
    let _row = persist_locked(row.evidence_path.clone(), row).await?;
    Ok(())
}
#[allow(clippy::too_many_arguments)]
async fn execute_validation(
    cfg: Arc<Config>,
    processes: ProcessManager,
    store: Records<Validation>,
    id: String,
    repo: PathBuf,
    artifact: PathBuf,
    kind: String,
    project: Option<String>,
    test_project: Option<String>,
    configuration: String,
    allow_dirty: bool,
) -> Result<()> {
    let workdir = subprocess_path(&repo);
    let head = git_identity(&workdir, allow_dirty).await?;
    {
        let item = record(&store, &id).await?;
        let mut row = item.lock().await;
        row.git_head = head.clone();
    }

    let commands: Vec<(&str, &str, Vec<String>)> = if kind == "cargo" {
        if !repo.join("Cargo.toml").is_file() {
            bail!("Cargo.toml not found at repository root");
        }
        let profile = if configuration.eq_ignore_ascii_case("debug") {
            "debug"
        } else {
            "release"
        };
        let mut build = vec!["build".into()];
        if profile == "release" {
            build.push("--release".into());
        }
        vec![
            ("fmt", "cargo", vec!["fmt".into(), "--check".into()]),
            (
                "clippy",
                "cargo",
                vec![
                    "clippy".into(),
                    "--all-targets".into(),
                    "--".into(),
                    "-D".into(),
                    "warnings".into(),
                ],
            ),
            ("test", "cargo", vec!["test".into(), "--all-targets".into()]),
            ("build", "cargo", build),
        ]
    } else if kind == "dotnet" {
        let raw = project.context("project is required when kind=dotnet")?;
        let file = scoped_artifact(&cfg, &repo, &raw, true)?;
        let project = subprocess_path(&file);
        let (test, separate_test_project) = if let Some(t) = test_project {
            (
                subprocess_path(&scoped_artifact(&cfg, &repo, &t, true)?),
                true,
            )
        } else {
            (project.clone(), false)
        };
        let mut test_args = vec![
            "test".into(),
            test,
            "--configuration".into(),
            configuration.clone(),
        ];
        if !separate_test_project {
            test_args.push("--no-build".into());
        }
        vec![
            (
                "build",
                "dotnet",
                vec![
                    "build".into(),
                    project,
                    "--configuration".into(),
                    configuration,
                ],
            ),
            ("test", "dotnet", test_args),
        ]
    } else {
        bail!("kind must be cargo or dotnet");
    };

    let mut verified_tests = 0u32;
    let cargo_tests_re = regex::Regex::new(r"test result: ok\.\s+(\d+) passed")?;
    let dotnet_tests_re = regex::Regex::new(r"(?i)(?:total tests:\s*|passed:\s*)(\d+)")?;
    for (name, exe, args) in commands {
        {
            let item = record(&store, &id).await?;
            let mut row = item.lock_owned().await;
            row.current_step = Some(name.to_owned());
            let _row = persist_locked(row.evidence_path.clone(), row).await?;
        }
        let started_at = std::time::Instant::now();
        let started = processes
            .start(&cfg, exe, args, &workdir)
            .await
            .with_context(|| format!("unable to launch {name}"))?;
        let task = started["task_id"]
            .as_str()
            .context("missing build task id")?
            .to_owned();
        let deadline = std::time::Instant::now() + Duration::from_secs(600);
        let final_result = loop {
            let row = processes.wait(&task, 30.0, 100).await?;
            if row["running"] == false {
                break row;
            }
            if std::time::Instant::now() > deadline {
                let _ = processes.kill(&task).await;
                bail!("{name} timed out after 600 seconds");
            }
        };
        let code = final_result["return_code"].as_i64().map(|n| n as i32);
        push_step(
            &store,
            &id,
            Step {
                name: name.into(),
                task_id: task,
                exit_code: code,
                elapsed_ms: started_at.elapsed().as_millis(),
                status: if code == Some(0) { "PASS" } else { "FAIL" }.into(),
            },
        )
        .await?;
        if code != Some(0) {
            bail!("{name} failed with exit code {code:?}");
        }
        if name == "test" {
            let output = final_result["output"].as_str().unwrap_or("");
            if kind == "cargo" {
                for item in cargo_tests_re.captures_iter(output) {
                    verified_tests += item[1].parse::<u32>().unwrap_or(0);
                }
            } else {
                for item in dotnet_tests_re.captures_iter(output) {
                    verified_tests = verified_tests.max(item[1].parse::<u32>().unwrap_or(0));
                }
            }
            if verified_tests == 0 {
                bail!("test command exited 0 but no executed tests were proven in its output");
            }
            let item = record(&store, &id).await?;
            item.lock().await.tests_passed = Some(verified_tests);
        }
    }
    if git_identity(&workdir, allow_dirty).await? != head {
        bail!("Git HEAD changed during validation");
    }
    if !artifact.is_file() {
        bail!("validated artifact missing: {}", artifact.display());
    }
    let digest = sha(&artifact).await?;
    let item = record(&store, &id).await?;
    let mut row = item.lock().await;
    row.artifact_sha256 = Some(digest);
    Ok(())
}
impl WorkflowManager {
    #[allow(clippy::too_many_arguments)]
    pub async fn build_validate(
        &self,
        cfg: Arc<Config>,
        processes: ProcessManager,
        repo: &str,
        kind: &str,
        artifact: &str,
        project: Option<String>,
        test_project: Option<String>,
        configuration: &str,
        allow_dirty: bool,
    ) -> Result<Value> {
        let slot = self
            .validation_slots
            .clone()
            .try_acquire_owned()
            .context("two validations are already running; retry later")?;
        let root = cfg.resolve(repo, true)?;
        if !root.is_dir() {
            bail!("repo is not a directory");
        }
        let artifact = scoped_artifact(&cfg, &root, artifact, false)?;
        if configuration != "Release" && configuration != "Debug" {
            bail!("configuration must be Release or Debug");
        }
        if kind != "cargo" && kind != "dotnet" {
            bail!("kind must be cargo or dotnet");
        }
        let id = Uuid::new_v4().simple().to_string()[..12].to_string();
        let evidence_path = evidence_dir().await?.join(format!("validation-{id}.json"));
        let record = Validation {
            validation_id: id.clone(),
            repo: subprocess_path(&root),
            git_head: String::new(),
            kind: kind.into(),
            artifact: subprocess_path(&artifact),
            artifact_sha256: None,
            status: "RUNNING".into(),
            current_step: None,
            steps: Vec::new(),
            tests_passed: None,
            error: None,
            evidence_path: subprocess_path(&evidence_path),
            created_at: timestamp(),
            finished_at: None,
        };
        persist(&record.evidence_path, &record).await?;
        self.validations
            .write()
            .await
            .insert(id.clone(), Arc::new(Mutex::new(record)));
        let store = self.validations.clone();
        let key = id.clone();
        let kind = kind.to_owned();
        let configuration = configuration.to_owned();
        tokio::spawn(async move {
            let _slot = slot;
            let result = execute_validation(
                cfg,
                processes,
                store.clone(),
                key.clone(),
                root,
                artifact,
                kind,
                project,
                test_project,
                configuration,
                allow_dirty,
            )
            .await;
            if let Ok(item) = crate::workflow::record(&store, &key).await {
                let mut row = item.clone().lock_owned().await;
                row.status = if result.is_ok() { "PASS" } else { "FAIL" }.into();
                row.error = result.err().map(|err| err.to_string());
                row.finished_at = Some(timestamp());
                row.current_step = None;
                if let Err(error) = persist_locked(row.evidence_path.clone(), row).await {
                    let mut row = item.lock().await;
                    row.status = "FAIL".into();
                    row.error = Some(format!("persist validation evidence: {error}"));
                    tracing::warn!(validation_id = %key, "validation evidence write failed");
                }
            }
        });
        Ok(json!({"validation_id":id,"status":"RUNNING","check_with":"validation_status"}))
    }
    pub async fn validation_status(&self, id: &str) -> Result<Value> {
        let item = record(&self.validations, id).await?;
        let row = item.lock().await;
        Ok(serde_json::to_value(&*row)?)
    }
    pub async fn release_run(
        &self,
        cfg: &Config,
        processes: &ProcessManager,
        validation_id: &str,
        health_url: &str,
        args: Vec<String>,
        timeout_seconds: f64,
    ) -> Result<Value> {
        // Serialize release admission/health checks so concurrent MCP calls
        // cannot launch the same validation twice.
        let _guard = self.release_guard.lock().await;
        let item = record(&self.validations, validation_id).await?;
        let validation = item.lock().await.clone();
        if validation.status != "PASS" {
            bail!("validation is not PASS");
        }
        let expected = validation
            .artifact_sha256
            .as_deref()
            .context("missing artifact digest")?;
        let repo = cfg.resolve(&validation.repo, true)?;
        let artifact = scoped_artifact(cfg, &repo, &validation.artifact, true)?;
        if sha(&artifact).await? != expected {
            bail!("artifact SHA changed since validation");
        }
        if git_identity(&validation.repo, false).await? != validation.git_head {
            bail!("repository is dirty or Git HEAD no longer matches validation");
        }
        let current = std::env::current_exe()?.canonicalize()?;
        if artifact == current {
            bail!("release_run cannot replace the currently serving DevKit executable");
        }
        if !timeout_seconds.is_finite() || timeout_seconds <= 0.0 {
            bail!("health_timeout_seconds must be positive and finite");
        }
        let (host, port, path) = parse_health_url(health_url)?;
        if check_health(host, port, path).await {
            bail!(
                "target health endpoint already responds; refusing to reuse/replace running service"
            );
        }
        {
            let rows: Vec<_> = self.releases.read().await.values().cloned().collect();
            for item in rows {
                let row = item.lock().await;
                if row.validation_id == validation_id && row.status == "RUNNING" {
                    bail!("this validation already has a running release");
                }
            }
        }
        // Executable artifacts run directly; .NET framework-dependent DLLs use
        // the dotnet host, preserving the verified SHA of the DLL itself.
        let task = if artifact
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))
        {
            let mut host_args = vec![subprocess_path(&artifact)];
            host_args.extend(args);
            processes
                .start(cfg, "dotnet", host_args, &validation.repo)
                .await?
        } else {
            processes
                .spawn(cfg, &subprocess_path(&artifact), args, &validation.repo)
                .await?
        };
        let task_id = task["task_id"]
            .as_str()
            .context("release task ID missing")?
            .to_owned();
        let release_id = Uuid::new_v4().simple().to_string()[..12].to_string();
        let path_on_disk = evidence_dir()
            .await?
            .join(format!("release-{release_id}.json"));
        let mut row = Release {
            release_id: release_id.clone(),
            validation_id: validation_id.into(),
            repo: validation.repo,
            artifact: subprocess_path(&artifact),
            task_id: task_id.clone(),
            pid: task["pid"].as_u64().map(|p| p as u32),
            health_url: health_url.into(),
            status: "STARTING".into(),
            health: "UNKNOWN".into(),
            evidence_path: subprocess_path(&path_on_disk),
            error: None,
            started_at: timestamp(),
        };
        let deadline =
            std::time::Instant::now() + Duration::from_secs_f64(timeout_seconds.clamp(1.0, 30.0));
        let good = loop {
            if check_health(host, port, path).await {
                break true;
            }
            if processes.status(&task_id).await?["running"] == false {
                break false;
            }
            if std::time::Instant::now() >= deadline {
                break false;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        if good {
            row.status = "RUNNING".into();
            row.health = "PASS".into();
        } else {
            let _ = processes.kill(&task_id).await;
            row.status = "ROLLED_BACK".into();
            row.health = "FAIL".into();
            row.error = Some("startup health check failed; new process terminated".into());
        }
        persist(&row.evidence_path, &row).await?;
        self.releases
            .write()
            .await
            .insert(release_id, Arc::new(Mutex::new(row.clone())));
        Ok(serde_json::to_value(row)?)
    }
    pub async fn release_status(&self, processes: &ProcessManager, id: &str) -> Result<Value> {
        let item = record(&self.releases, id).await?;
        // Serialize updates of this record only; unrelated workflow status reads stay responsive.
        let mut row = item.lock_owned().await;
        let process = processes.status(&row.task_id).await?;
        row.status = if row.status == "ROLLED_BACK" {
            "ROLLED_BACK".into()
        } else if process["running"] == true {
            "RUNNING".into()
        } else {
            "EXITED".into()
        };
        if row.status == "RUNNING" {
            let (host, port, path) = parse_health_url(&row.health_url)?;
            row.health = if check_health(host, port, path).await {
                "PASS"
            } else {
                "FAIL"
            }
            .into();
        } else if row.status == "ROLLED_BACK" {
            row.health = "FAIL".into();
        } else {
            row.health = "NOT_RUNNING".into();
        }
        let row = persist_locked(row.evidence_path.clone(), row).await?;
        Ok(json!({"release":&*row,"process":process}))
    }
}
fn parse_health_url(url: &str) -> Result<(&str, u16, &str)> {
    let rest = url
        .strip_prefix("http://")
        .context("health_url must use http:// loopback")?;
    let (host_port, rest_path) = rest.split_once('/').context("health_url requires a path")?;
    let (host, port) = host_port
        .split_once(':')
        .context("health_url requires explicit port")?;
    if host != "127.0.0.1" && host != "localhost" {
        bail!("health_url must use loopback host");
    }
    let port: u16 = port.parse().context("invalid health port")?;
    if port == 0
        || rest_path.is_empty()
        || !rest_path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/-._".contains(&c))
    {
        bail!("invalid health_url path or port");
    }
    Ok((host, port, &url[url.len() - rest_path.len() - 1..]))
}
async fn check_health(host: &str, port: u16, path: &str) -> bool {
    let operation = async {
        let mut stream = TcpStream::connect((host, port)).await?;
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).await?;
        let mut bytes = vec![0u8; 4096];
        let size = stream.read(&mut bytes).await?;
        Ok::<bool, std::io::Error>(size >= 12 && bytes[..size].starts_with(b"HTTP/1.1 200"))
    };
    matches!(
        tokio::time::timeout(Duration::from_secs(1), operation).await,
        Ok(Ok(true))
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_non_loopback_health_and_invalid_paths() {
        assert!(parse_health_url("https://127.0.0.1:7777/healthz").is_err());
        assert!(parse_health_url("http://example.com:7777/healthz").is_err());
        assert!(parse_health_url("http://127.0.0.1:7777/healthz").is_ok());
        assert!(parse_health_url("http://127.0.0.1:7777/healthz?x=1").is_err());
    }

    #[tokio::test]
    async fn cancelled_persistence_cannot_overwrite_a_newer_record() {
        struct SlowRecord {
            revision: u32,
            gate: std::sync::Mutex<
                Option<(
                    tokio::sync::oneshot::Sender<()>,
                    std::sync::mpsc::Receiver<()>,
                )>,
            >,
        }
        impl Serialize for SlowRecord {
            fn serialize<S: serde::Serializer>(
                &self,
                serializer: S,
            ) -> std::result::Result<S::Ok, S::Error> {
                if let Some((started, finish)) = self.gate.lock().unwrap().take() {
                    let _ = started.send(());
                    finish.recv().unwrap();
                }
                self.revision.serialize(serializer)
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("evidence.json")
            .to_string_lossy()
            .into_owned();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (finish_tx, finish_rx) = std::sync::mpsc::channel();
        let item = Arc::new(Mutex::new(SlowRecord {
            revision: 1,
            gate: std::sync::Mutex::new(Some((started_tx, finish_rx))),
        }));
        let row = item.clone().lock_owned().await;
        let request = tokio::spawn(persist_locked(path.clone(), row));
        started_rx.await.unwrap();
        request.abort();
        assert!(request.await.is_err());
        assert!(item.try_lock().is_err());
        finish_tx.send(()).unwrap();
        let mut row = tokio::time::timeout(Duration::from_secs(5), item.lock_owned())
            .await
            .unwrap();
        row.revision = 2;
        let _row = persist_locked(path.clone(), row).await.unwrap();
        assert_eq!(fs::read_to_string(path).unwrap().trim(), "2");
    }
}
