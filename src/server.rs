use crate::{
    config::{Config, subprocess_path},
    files, git,
    params::*,
    process::ProcessManager,
    search,
    telemetry::{self, Metrics},
    work::{WorkControl, WorkPool},
    workflow::WorkflowManager,
};
use anyhow::{Context, Result};
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    handler::server::{
        router::tool::ToolRouter,
        tool::ToolCallContext,
        wrapper::{Json, Parameters},
    },
    model::{CallToolRequestParams, CallToolResponse},
    service::RequestContext,
    tool, tool_handler, tool_router,
};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::{Mutex, Semaphore};

#[derive(Clone)]
pub struct DevServer {
    pub cfg: Arc<Config>,
    pub processes: ProcessManager,
    pub writes: Arc<Mutex<()>>,
    pub workflows: WorkflowManager,
    router: Arc<ToolRouter<Self>>,
    metrics: Arc<Metrics>,
    blocking: WorkPool,
    searches: WorkPool,
    requests: Arc<Semaphore>,
}
impl DevServer {
    pub fn new(cfg: Arc<Config>) -> Self {
        Self {
            processes: ProcessManager::new(cfg.limits.max_processes),
            blocking: WorkPool::new(cfg.limits.blocking_tasks, cfg.limits.work_timeout_seconds),
            searches: WorkPool::new(
                cfg.limits.concurrent_searches,
                cfg.limits.work_timeout_seconds,
            ),
            cfg,
            writes: Arc::new(Mutex::new(())),
            workflows: WorkflowManager::default(),
            router: Arc::new(Self::tool_router()),
            metrics: Arc::new(Metrics::default()),
            requests: Arc::new(Semaphore::new(128)),
        }
    }
    async fn async_work<F>(&self, task: F) -> Result<Json<Value>, ErrorData>
    where
        F: std::future::Future<Output = Result<Value>> + Send,
    {
        wrap(self.blocking.run_async(task).await)
    }
    async fn blocking<F>(&self, task: F) -> Result<Json<Value>, ErrorData>
    where
        F: FnOnce(&WorkControl) -> Result<Value> + Send + 'static,
    {
        wrap(self.blocking.run(task).await)
    }
}
fn failure(error: impl std::fmt::Display) -> ErrorData {
    ErrorData::internal_error(error.to_string(), None)
}
fn wrap(value: Result<Value>) -> Result<Json<Value>, ErrorData> {
    value.map(Json).map_err(failure)
}
fn project_path(cfg: &Config, raw: &str) -> Result<(String, String)> {
    let resolved = cfg.resolve(raw, true)?;
    let folder = if resolved.is_dir() {
        resolved.clone()
    } else {
        resolved.parent().context("missing parent")?.to_path_buf()
    };
    Ok((subprocess_path(&resolved), subprocess_path(&folder)))
}

#[tool_router]
impl DevServer {
    #[tool(description = "Describe native Rust Chat DevKit server, limits, and allowed roots.")]
    fn server_info(&self) -> Json<Value> {
        Json(
            json!({"name":"chat-devkit","version":env!("CARGO_PKG_VERSION"),
            "rust":true,"pid":std::process::id(),
            "build_profile":env!("CHAT_DEVKIT_BUILD_PROFILE"),"git_revision":env!("CHAT_DEVKIT_GIT_REVISION"),
            "endpoint":format!("http://{}:{}/mcp",self.cfg.host,self.cfg.port),
            "allowed_roots":self.cfg.roots.iter().map(|p|p.display().to_string()).collect::<Vec<_>>(),
            "allowed_executables":self.cfg.executables,
            "powershell_enabled":self.cfg.powershell_enabled || self.cfg.bypass_permissions,
            "bypass_permissions":self.cfg.bypass_permissions}),
        )
    }
    #[tool(
        description = "Get resource limits and measured per-tool latency, queue time, errors and cancellations since startup."
    )]
    fn throughput_info(&self) -> Json<Value> {
        Json(json!({"search_backend":"native-ignore-parallel-regex",
            "batch_read_max_files":20,"process_wait_max_seconds":60,
            "max_file_chars":self.cfg.max_file_chars,
            "max_output_lines":self.cfg.max_output_lines,
            "max_file_bytes":self.cfg.limits.max_file_bytes,
            "max_output_bytes":self.cfg.limits.max_output_bytes,"max_line_bytes":self.cfg.limits.max_line_bytes,
            "max_active_processes":self.cfg.limits.max_processes,"process_record_limit":128,
            "blocking_tasks":self.cfg.limits.blocking_tasks,"concurrent_searches":self.cfg.limits.concurrent_searches,
            "search_threads":self.cfg.limits.search_threads,"work_timeout_seconds":self.cfg.limits.work_timeout_seconds,
            "work_admission_multiplier":crate::work::ADMISSION_MULTIPLIER,"max_tool_requests":128,"max_active_validations":2,
            "metrics":self.metrics.snapshot()}))
    }
    #[tool(description = "List the contents of an allowed directory.")]
    async fn list_directory(
        &self,
        Parameters(p): Parameters<PathArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        let cfg = self.cfg.clone();
        self.blocking(move |_| files::list(&cfg, &p.path, p.limit))
            .await
    }
    #[tool(description = "Read a UTF-8 compatible file with optional line range.")]
    async fn read_file(
        &self,
        Parameters(p): Parameters<ReadArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        let cfg = self.cfg.clone();
        self.blocking(move |control| {
            files::read(
                &cfg,
                &p.path,
                p.start_line,
                p.end_line,
                cfg.max_file_chars,
                control,
            )
        })
        .await
    }
    #[tool(description = "Read up to 20 text files in one MCP call.")]
    async fn read_files(
        &self,
        Parameters(p): Parameters<ReadsArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        let cfg = self.cfg.clone();
        self.blocking(move |control| {
            files::read_many(
                &cfg,
                &p.paths,
                p.start_line,
                p.end_line,
                p.max_chars_per_file,
                control,
            )
        })
        .await
    }
    #[tool(description = "Find files recursively by glob under an allowed root.")]
    async fn find_files(
        &self,
        Parameters(p): Parameters<FindArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        let cfg = self.cfg.clone();
        wrap(
            self.searches
                .run(move |control| {
                    search::find(
                        &cfg,
                        &p.root,
                        &p.pattern,
                        p.limit,
                        p.include_directories,
                        p.include_ignored,
                        control,
                    )
                })
                .await,
        )
    }
    #[tool(description = "Parallel text search in allowed workspaces with regex and glob options.")]
    async fn search_text(
        &self,
        Parameters(p): Parameters<SearchArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        let cfg = self.cfg.clone();
        wrap(
            self.searches
                .run(move |control| {
                    search::search(
                        &cfg,
                        &p.root,
                        &p.query,
                        &p.pattern,
                        p.regex,
                        p.case_sensitive,
                        p.limit,
                        p.include_ignored,
                        control,
                    )
                })
                .await,
        )
    }
    #[tool(
        description = "Atomically create or replace text; optional expected_sha256 prevents stale writes."
    )]
    async fn write_file(
        &self,
        Parameters(p): Parameters<WriteArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        let queued = telemetry::QueueTimer::new();
        let lock = self.writes.clone().lock_owned().await;
        drop(queued);
        let cfg = self.cfg.clone();
        self.blocking(move |_| {
            let _lock = lock;
            files::write(
                &cfg,
                &p.path,
                &p.content,
                p.create,
                p.expected_sha256.as_deref(),
            )
        })
        .await
    }
    #[tool(description = "Apply exact unified diff hunks atomically to one allowed file.")]
    async fn apply_patch(
        &self,
        Parameters(p): Parameters<PatchArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        let queued = telemetry::QueueTimer::new();
        let lock = self.writes.clone().lock_owned().await;
        drop(queued);
        let cfg = self.cfg.clone();
        self.blocking(move |_| {
            let _lock = lock;
            files::patch(&cfg, &p.path, &p.patch)
        })
        .await
    }
    #[tool(description = "Run git status --short --branch.")]
    async fn git_status(
        &self,
        Parameters(p): Parameters<RepoArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        self.async_work(git::simple(
            &self.cfg,
            &p.repo,
            &["status", "--short", "--branch"],
        ))
        .await
    }
    #[tool(description = "Get git diff (optionally staged).")]
    async fn git_diff(
        &self,
        Parameters(p): Parameters<DiffArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        let args = if p.staged {
            vec!["diff", "--staged"]
        } else {
            vec!["diff"]
        };
        self.async_work(git::simple(&self.cfg, &p.repo, &args))
            .await
    }
    #[tool(description = "Get current branch and HEAD.")]
    async fn git_branch(
        &self,
        Parameters(p): Parameters<RepoArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        self.async_work(git::branch(&self.cfg, &p.repo)).await
    }
    #[tool(description = "Get bounded status, branch, HEAD and diff summary in one call.")]
    async fn git_snapshot(
        &self,
        Parameters(p): Parameters<SnapshotArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        self.async_work(git::snapshot(&self.cfg, &p.repo, p.include_diff))
            .await
    }
    #[tool(
        description = "Launch an allowlisted executable with argv and cwd; returns managed task_id."
    )]
    async fn run_process(
        &self,
        Parameters(p): Parameters<ProcessArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        wrap(
            self.processes
                .start(&self.cfg, &p.executable, p.args, &p.cwd)
                .await,
        )
    }
    #[tool(
        description = "Launch PowerShell only if CHAT_DEVKIT_ENABLE_POWERSHELL=true; returns task_id."
    )]
    async fn run_powershell(
        &self,
        Parameters(p): Parameters<ShellArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        wrap(
            self.processes
                .powershell(&self.cfg, &p.script, &p.cwd)
                .await,
        )
    }
    #[tool(description = "Get status of a task created by Chat DevKit.")]
    async fn process_status(
        &self,
        Parameters(p): Parameters<TaskArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        wrap(self.processes.status(&p.task_id).await)
    }
    #[tool(description = "Get bounded buffered stdout and stderr for a managed task.")]
    async fn process_output(
        &self,
        Parameters(p): Parameters<OutputArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        wrap(self.processes.output(&p.task_id, p.tail_lines).await)
    }
    #[tool(description = "Wait up to 60 seconds for a task and return output and exit status.")]
    async fn process_wait(
        &self,
        Parameters(p): Parameters<WaitArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        wrap(
            self.processes
                .wait(&p.task_id, p.timeout_seconds, p.tail_lines)
                .await,
        )
    }
    #[tool(
        description = "Terminate a task created by Chat DevKit, not arbitrary system processes."
    )]
    async fn kill_process(
        &self,
        Parameters(p): Parameters<TaskArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        wrap(self.processes.kill(&p.task_id).await)
    }
    #[tool(description = "Launch dotnet build and return managed task id.")]
    async fn dotnet_build(
        &self,
        Parameters(p): Parameters<DotnetBuildArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        let (project, cwd) = project_path(&self.cfg, &p.project).map_err(failure)?;
        let mut args = vec![
            "build".into(),
            project,
            "--configuration".into(),
            p.configuration,
        ];
        if p.no_restore {
            args.push("--no-restore".into());
        }
        wrap(self.processes.start(&self.cfg, "dotnet", args, &cwd).await)
    }
    #[tool(description = "Launch dotnet test and return managed task id.")]
    async fn dotnet_test(
        &self,
        Parameters(p): Parameters<DotnetTestArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        let (project, cwd) = project_path(&self.cfg, &p.project).map_err(failure)?;
        let mut args = vec![
            "test".into(),
            project,
            "--configuration".into(),
            p.configuration,
        ];
        if p.no_build {
            args.push("--no-build".into());
        }
        wrap(self.processes.start(&self.cfg, "dotnet", args, &cwd).await)
    }
    #[tool(
        description = "Run Cargo or .NET build/test validation asynchronously and persist per-step evidence; requires a Git repository and explicit artifact."
    )]
    async fn build_validate(
        &self,
        Parameters(p): Parameters<BuildValidateArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        wrap(
            self.workflows
                .build_validate(
                    self.cfg.clone(),
                    self.processes.clone(),
                    &p.repo,
                    &p.kind,
                    &p.artifact,
                    p.project,
                    p.test_project,
                    &p.configuration,
                    p.allow_dirty,
                )
                .await,
        )
    }
    #[tool(
        description = "Get build validation status, per-step exit codes, test count, artifact SHA and evidence path."
    )]
    async fn validation_status(
        &self,
        Parameters(p): Parameters<ValidationStatusArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        wrap(self.workflows.validation_status(&p.validation_id).await)
    }
    #[tool(
        description = "Launch validated executable with SHA and Git checks; verify loopback health and stop failed startup. Cannot replace current DevKit server."
    )]
    async fn release_run(
        &self,
        Parameters(p): Parameters<ReleaseRunArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        wrap(
            self.workflows
                .release_run(
                    &self.cfg,
                    &self.processes,
                    &p.validation_id,
                    &p.health_url,
                    p.args,
                    p.health_timeout_seconds,
                )
                .await,
        )
    }
    #[tool(
        description = "Inspect managed release process, health and persisted evidence; stop using kill_process with its task_id."
    )]
    async fn release_status(
        &self,
        Parameters(p): Parameters<ReleaseStatusArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        wrap(
            self.workflows
                .release_status(&self.processes, &p.release_id)
                .await,
        )
    }
    #[tool(description = "Launch msbuild and return managed task id.")]
    async fn msbuild(
        &self,
        Parameters(p): Parameters<MsbuildArgs>,
    ) -> Result<Json<Value>, ErrorData> {
        let (project, cwd) = project_path(&self.cfg, &p.project).map_err(failure)?;
        let mut args = vec![project, format!("/p:Configuration={}", p.configuration)];
        if let Some(platform) = p.platform_name {
            args.push(format!("/p:Platform={platform}"));
        }
        if p.restore {
            args.push("/restore".into());
        }
        // Prefer standalone MSBuild when installed (e.g. Visual Studio).
        // .NET SDK installations may only expose `dotnet msbuild`; fall back
        // strictly when the executable is missing, not on build failures or
        // permission errors.
        let started = self
            .processes
            .start(&self.cfg, "msbuild", args.clone(), &cwd)
            .await;
        let started = match started {
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                let mut sdk_args = vec!["msbuild".into()];
                sdk_args.extend(args);
                self.processes
                    .start(&self.cfg, "dotnet", sdk_args, &cwd)
                    .await
            }
            other => other,
        };
        wrap(started)
    }
}
#[tool_handler(
    router = self.router,
    name = "chat-devkit",
    version = "0.1.0",
    instructions = "Independent Rust MCP development toolkit. Use for files, search, Git, processes and builds."
)]
impl ServerHandler for DevServer {
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let tool = self
            .router
            .get(&request.name)
            .map(|tool| tool.name.to_string())
            .unwrap_or_else(|| "unknown".into());
        let mut call = self.metrics.begin(tool, context.id.to_string());
        let Ok(_permit) = self.requests.try_acquire() else {
            call.finish("error", 0);
            return Err(ErrorData::internal_error(
                "request limit reached; retry later",
                None,
            ));
        };
        let cancellation = context.ct.clone();
        let tcc = ToolCallContext::new(self, request, context);
        let result = telemetry::scope(call.timing.clone(), async {
            tokio::select! {
                biased;
                _ = cancellation.cancelled() => Err(ErrorData::internal_error("tool call cancelled", None)),
                result = self.router.call(tcc) => result,
            }
        }).await;
        let outcome = if cancellation.is_cancelled() {
            "cancelled"
        } else if result.is_err()
            || matches!(&result, Ok(CallToolResponse::Complete(value)) if value.is_error == Some(true))
        {
            "error"
        } else {
            "ok"
        };
        let bytes = match &result {
            Ok(CallToolResponse::Complete(value)) => telemetry::json_bytes(value),
            _ => 0,
        };
        call.finish(outcome, bytes);
        result
    }
}
