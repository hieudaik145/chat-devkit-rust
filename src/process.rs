use crate::{
    config::{Config, Limits, subprocess_path},
    output::{BoundedLines, OutputBuffer},
};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    process::Stdio,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    process::Command,
    sync::{Mutex, Notify, RwLock, Semaphore, mpsc},
    task::JoinSet,
};
use uuid::Uuid;

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
#[derive(Debug)]
struct State {
    id: String,
    command: Vec<String>,
    cwd: String,
    pid: Option<u32>,
    created_at: f64,
    finished_at: Option<f64>,
    return_code: Option<i32>,
    running: bool,
    output_complete: bool,
    output: OutputBuffer,
}
struct Entry {
    state: Mutex<State>,
    notify: Notify,
    cancel: mpsc::Sender<()>,
}
#[derive(Clone)]
pub struct ProcessManager {
    inner: Arc<RwLock<HashMap<String, Arc<Entry>>>>,
    slots: Arc<Semaphore>,
}
impl Default for ProcessManager {
    fn default() -> Self {
        Self::new(Limits::default().max_processes)
    }
}
impl ProcessManager {
    pub fn new(max_processes: usize) -> Self {
        Self {
            inner: Arc::new(RwLock::new(HashMap::new())),
            slots: Arc::new(Semaphore::new(max_processes)),
        }
    }
    pub async fn start(
        &self,
        cfg: &Config,
        exe: &str,
        args: Vec<String>,
        cwd: &str,
    ) -> Result<Value> {
        let executable = cfg.executable(exe)?;
        self.spawn(cfg, &executable, args, cwd).await
    }
    pub async fn powershell(&self, cfg: &Config, script: &str, cwd: &str) -> Result<Value> {
        if !cfg.powershell_enabled && !cfg.bypass_permissions {
            bail!("PowerShell is disabled; set CHAT_DEVKIT_ENABLE_POWERSHELL=true explicitly");
        }
        if script.trim().is_empty() {
            bail!("PowerShell script must not be empty");
        }
        self.spawn(
            cfg,
            "powershell.exe",
            vec![
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                script.into(),
            ],
            cwd,
        )
        .await
    }
    async fn spawn(&self, cfg: &Config, exe: &str, args: Vec<String>, cwd: &str) -> Result<Value> {
        let permit = self
            .slots
            .clone()
            .try_acquire_owned()
            .context("active process limit reached; wait for or stop an existing process")?;
        let path = cfg.resolve(cwd, true)?;
        if !path.is_dir() {
            bail!("cwd is not a directory");
        }
        let mut cmd = Command::new(exe);
        cmd.args(&args)
            .current_dir(subprocess_path(&path))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().with_context(|| format!("spawn {exe}"))?;
        let stdout = child.stdout.take().context("stdout missing")?;
        let stderr = child.stderr.take().context("stderr missing")?;
        let mut command = vec![exe.to_string()];
        command.extend(args);
        let id = Uuid::new_v4().simple().to_string()[..12].to_string();
        let (tx, mut rx) = mpsc::channel(1);
        let state = State {
            id: id.clone(),
            command,
            cwd: path.display().to_string(),
            pid: child.id(),
            created_at: now(),
            finished_at: None,
            return_code: None,
            running: true,
            output_complete: false,
            output: OutputBuffer::new(cfg.max_output_lines, cfg.limits.max_output_bytes),
        };
        let entry = Arc::new(Entry {
            state: Mutex::new(state),
            notify: Notify::new(),
            cancel: tx,
        });
        {
            let mut map = self.inner.write().await;
            // Bound completed process metadata while retaining active handles.
            if map.len() >= 128 {
                let keys: Vec<_> = map.keys().cloned().collect();
                for key in keys {
                    if map.len() < 128 {
                        break;
                    }
                    if let Some(row) = map.get(&key)
                        && !row.state.lock().await.running
                    {
                        map.remove(&key);
                    }
                }
            }
            map.insert(id.clone(), entry.clone());
        }
        let limit = cfg
            .limits
            .max_line_bytes
            .min(cfg.limits.max_output_bytes.saturating_sub(1));
        let mut drains = JoinSet::new();
        drains.spawn(drain(stdout, entry.clone(), limit));
        drains.spawn(drain(stderr, entry.clone(), limit));
        let finish = entry.clone();
        tokio::spawn(async move {
            let result = tokio::select! {
                status=child.wait()=>status,
                _=rx.recv()=>{let _=child.kill().await;child.wait().await}
            };
            // Descendants can inherit pipes even after the owned child exits.
            // Bound the final drain; never terminate independent descendants.
            let output_complete = finish_drains(&mut drains).await;
            let mut s = finish.state.lock().await;
            s.return_code = result.ok().and_then(|x| x.code());
            s.output_complete = output_complete;
            s.output.truncated |= !output_complete;
            s.running = false;
            s.finished_at = Some(now());
            drop(permit);
            drop(s);
            finish.notify.notify_waiters();
        });
        self.status(&id).await
    }
    async fn get(&self, id: &str) -> Result<Arc<Entry>> {
        self.inner
            .read()
            .await
            .get(id)
            .cloned()
            .context("unknown task_id")
    }
    pub async fn status(&self, id: &str) -> Result<Value> {
        let item = self.get(id).await?;
        let s = item.state.lock().await;
        Ok(
            json!({"task_id":s.id,"command":s.command,"cwd":s.cwd,"pid":s.pid,
            "running":s.running,"return_code":s.return_code,"created_at":s.created_at,
            "finished_at":s.finished_at,"buffered_lines":s.output.len(),"output_complete":s.output_complete,"output_truncated":s.output.truncated,
            "buffered_bytes":s.output.bytes,"max_output_bytes":s.output.max_bytes}),
        )
    }
    pub async fn output(&self, id: &str, tail_lines: usize) -> Result<Value> {
        let item = self.get(id).await?;
        let s = item.state.lock().await;
        let tail = tail_lines.clamp(1, 5000);
        let output = s.output.output(tail);
        Ok(
            json!({"task_id":s.id,"command":s.command,"cwd":s.cwd,"pid":s.pid,
            "running":s.running,"return_code":s.return_code,"created_at":s.created_at,
            "finished_at":s.finished_at,"buffered_lines":s.output.len(),"output_complete":s.output_complete,"output_truncated":s.output.truncated,
            "buffered_bytes":s.output.bytes,"max_output_bytes":s.output.max_bytes,
            "tail_lines":tail,"output":output}),
        )
    }
    pub async fn wait(&self, id: &str, timeout_seconds: f64, tail_lines: usize) -> Result<Value> {
        if !timeout_seconds.is_finite() {
            bail!("timeout_seconds must be finite");
        }
        let item = self.get(id).await?;
        let notified = item.notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let done = {
            let s = item.state.lock().await;
            !s.running
        };
        if !done {
            let _ = tokio::time::timeout(
                Duration::from_secs_f64(timeout_seconds.clamp(0.0, 60.0)),
                notified,
            )
            .await;
        }
        let mut value = self.output(id, tail_lines).await?;
        value["wait_seconds"] = json!(timeout_seconds.clamp(0.0, 60.0));
        value["wait_timed_out"] = json!(value["running"] == true);
        Ok(value)
    }
    pub async fn kill(&self, id: &str) -> Result<Value> {
        let entry = self.get(id).await?;
        if entry.state.lock().await.running {
            // Duplicate cancellation or a child that already exited is harmless.
            // wait() reports the actual terminal state rather than the send result.
            let _ = entry.cancel.try_send(());
        }
        self.wait(id, 5.0, 200).await
    }
}
async fn finish_drains(drains: &mut JoinSet<std::io::Result<()>>) -> bool {
    let result = tokio::time::timeout(Duration::from_secs(1), async {
        let mut complete = true;
        while let Some(result) = drains.join_next().await {
            complete &= matches!(result, Ok(Ok(())));
        }
        complete
    })
    .await;
    match result {
        Ok(complete) => complete,
        Err(_) => {
            // Abort and join collectors so no late writes can follow completion.
            drains.shutdown().await;
            false
        }
    }
}

async fn drain<T: tokio::io::AsyncRead + Unpin>(
    reader: T,
    entry: Arc<Entry>,
    cap: usize,
) -> std::io::Result<()> {
    let mut lines = BoundedLines::new(reader, cap);
    while let Some(line) = lines.next().await? {
        let mut state = entry.state.lock().await;
        state.output.push(line);
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn final_drain_is_bounded_and_collector_errors_are_visible() {
        let mut drains = JoinSet::new();
        drains.spawn(async { Ok(()) });
        assert!(finish_drains(&mut drains).await);
        drains.spawn(async { Err(std::io::Error::other("pipe error")) });
        assert!(!finish_drains(&mut drains).await);
        drains.spawn(std::future::pending::<std::io::Result<()>>());
        assert!(!finish_drains(&mut drains).await);
        assert!(drains.is_empty());
    }

    #[tokio::test]
    async fn process_output_and_wait() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config {
            host: "127.0.0.1".into(),
            port: 8776,
            roots: vec![dir.path().canonicalize().unwrap()],
            executables: ["git".into()].into_iter().collect(),
            powershell_enabled: false,
            bypass_permissions: false,
            max_file_chars: 200000,
            max_output_lines: 100,
            limits: Default::default(),
        };
        let pm = ProcessManager::new(1);
        let started = pm
            .start(
                &cfg,
                "git",
                vec!["--version".into()],
                dir.path().to_str().unwrap(),
            )
            .await
            .unwrap();
        let result = pm
            .wait(started["task_id"].as_str().unwrap(), 15.0, 100)
            .await
            .unwrap();
        assert_eq!(result["return_code"], 0);
        assert_eq!(result["output_complete"], true);
        assert_eq!(result["wait_timed_out"], false);
        assert!(result["output"].as_str().unwrap().contains("git version"));
        assert!(pm.powershell(&cfg, "Write-Host 'no'", ".").await.is_err());
    }
    #[cfg(windows)]
    #[tokio::test]
    async fn cancel_long_running_child() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config {
            host: "127.0.0.1".into(),
            port: 8776,
            roots: vec![dir.path().canonicalize().unwrap()],
            executables: Default::default(),
            powershell_enabled: false,
            bypass_permissions: false,
            max_file_chars: 200_000,
            max_output_lines: 100,
            limits: Default::default(),
        };
        let pm = ProcessManager::new(1);
        let started = pm
            .spawn(
                &cfg,
                "powershell.exe",
                vec![
                    "-NoProfile".into(),
                    "-NonInteractive".into(),
                    "-Command".into(),
                    "Start-Sleep -Seconds 30".into(),
                ],
                dir.path().to_str().unwrap(),
            )
            .await
            .unwrap();
        let task_id = started["task_id"].as_str().unwrap();
        assert!(
            pm.spawn(&cfg, "git", vec!["--version".into()], ".")
                .await
                .is_err()
        );
        let cancelled = pm.kill(task_id).await.unwrap();
        assert_eq!(cancelled["running"], false);
        assert_eq!(pm.status(task_id).await.unwrap()["running"], false);
        let next = pm
            .spawn(&cfg, "git", vec!["--version".into()], ".")
            .await
            .unwrap();
        assert_eq!(
            pm.wait(next["task_id"].as_str().unwrap(), 10.0, 1)
                .await
                .unwrap()["return_code"],
            0
        );
    }
    #[cfg(windows)]
    #[tokio::test]
    async fn bypass_enables_powershell_and_outside_root_cwd() {
        let inside = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let cfg = Config {
            host: "127.0.0.1".into(),
            port: 8776,
            roots: vec![inside.path().canonicalize().unwrap()],
            executables: Default::default(),
            powershell_enabled: false,
            bypass_permissions: true,
            max_file_chars: 200_000,
            max_output_lines: 100,
            limits: Default::default(),
        };
        let pm = ProcessManager::default();
        let started = pm
            .powershell(
                &cfg,
                "Write-Output 'BYPASS_PROCESS_PROOF'",
                outside.path().to_str().unwrap(),
            )
            .await
            .unwrap();
        let result = pm
            .wait(started["task_id"].as_str().unwrap(), 20.0, 100)
            .await
            .unwrap();
        assert_eq!(result["return_code"], 0);
        assert!(
            result["output"]
                .as_str()
                .unwrap()
                .contains("BYPASS_PROCESS_PROOF")
        );
    }
}
