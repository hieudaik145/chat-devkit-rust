use schemars::JsonSchema;
use serde::Deserialize;
fn dot() -> String {
    ".".to_string()
}
fn star() -> String {
    "*".to_string()
}
fn read_cap() -> usize {
    50_000
}
fn search_cap() -> usize {
    200
}
fn dir_cap() -> usize {
    300
}
fn process_tail() -> usize {
    200
}
fn wait_seconds() -> f64 {
    20.0
}
fn line_one() -> usize {
    1
}
fn debug() -> String {
    "Debug".into()
}

#[derive(Deserialize, JsonSchema)]
pub struct PathArgs {
    #[serde(default = "dot")]
    pub path: String,
    #[serde(default = "dir_cap")]
    pub limit: usize,
}
#[derive(Deserialize, JsonSchema)]
pub struct ReadArgs {
    pub path: String,
    #[serde(default = "line_one")]
    pub start_line: usize,
    pub end_line: Option<usize>,
}
#[derive(Deserialize, JsonSchema)]
pub struct ReadsArgs {
    pub paths: Vec<String>,
    #[serde(default = "line_one")]
    pub start_line: usize,
    pub end_line: Option<usize>,
    #[serde(default = "read_cap")]
    pub max_chars_per_file: usize,
}
#[derive(Deserialize, JsonSchema)]
pub struct FindArgs {
    #[serde(default = "dot")]
    pub root: String,
    #[serde(default = "star")]
    pub pattern: String,
    #[serde(default = "dir_cap")]
    pub limit: usize,
    #[serde(default)]
    pub include_directories: bool,
    #[serde(default)]
    pub include_ignored: bool,
}
#[derive(Deserialize, JsonSchema)]
pub struct SearchArgs {
    pub query: String,
    #[serde(default = "dot")]
    pub root: String,
    #[serde(default = "star")]
    pub pattern: String,
    #[serde(default)]
    pub regex: bool,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default = "search_cap")]
    pub limit: usize,
    #[serde(default)]
    pub include_ignored: bool,
}
#[derive(Deserialize, JsonSchema)]
pub struct WriteArgs {
    pub path: String,
    pub content: String,
    #[serde(default = "truth")]
    pub create: bool,
    pub expected_sha256: Option<String>,
}
fn truth() -> bool {
    true
}
#[derive(Deserialize, JsonSchema)]
pub struct PatchArgs {
    pub path: String,
    pub patch: String,
}
#[derive(Deserialize, JsonSchema)]
pub struct RepoArgs {
    #[serde(default = "dot")]
    pub repo: String,
}
#[derive(Deserialize, JsonSchema)]
pub struct DiffArgs {
    #[serde(default = "dot")]
    pub repo: String,
    #[serde(default)]
    pub staged: bool,
}
#[derive(Deserialize, JsonSchema)]
pub struct SnapshotArgs {
    #[serde(default = "dot")]
    pub repo: String,
    #[serde(default)]
    pub include_diff: bool,
}
#[derive(Deserialize, JsonSchema)]
pub struct ProcessArgs {
    pub executable: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "dot")]
    pub cwd: String,
}
#[derive(Deserialize, JsonSchema)]
pub struct ShellArgs {
    pub script: String,
    #[serde(default = "dot")]
    pub cwd: String,
}
#[derive(Deserialize, JsonSchema)]
pub struct TaskArgs {
    pub task_id: String,
}
#[derive(Deserialize, JsonSchema)]
pub struct OutputArgs {
    pub task_id: String,
    #[serde(default = "process_tail")]
    pub tail_lines: usize,
}
#[derive(Deserialize, JsonSchema)]
pub struct WaitArgs {
    pub task_id: String,
    #[serde(default = "wait_seconds")]
    pub timeout_seconds: f64,
    #[serde(default = "process_tail")]
    pub tail_lines: usize,
}
#[derive(Deserialize, JsonSchema)]
pub struct DotnetBuildArgs {
    pub project: String,
    #[serde(default = "debug")]
    pub configuration: String,
    #[serde(default)]
    pub no_restore: bool,
}
#[derive(Deserialize, JsonSchema)]
pub struct DotnetTestArgs {
    pub project: String,
    #[serde(default = "debug")]
    pub configuration: String,
    #[serde(default)]
    pub no_build: bool,
}
#[derive(Deserialize, JsonSchema)]
pub struct MsbuildArgs {
    pub project: String,
    #[serde(default = "debug")]
    pub configuration: String,
    pub platform_name: Option<String>,
    #[serde(default)]
    pub restore: bool,
}

fn release() -> String {
    "Release".into()
}
fn cargo_kind() -> String {
    "cargo".into()
}
fn health_timeout() -> f64 {
    12.0
}
#[derive(Deserialize, JsonSchema)]
pub struct BuildValidateArgs {
    pub repo: String,
    #[serde(default = "cargo_kind")]
    pub kind: String,
    pub artifact: String,
    pub project: Option<String>,
    pub test_project: Option<String>,
    #[serde(default = "release")]
    pub configuration: String,
    #[serde(default)]
    pub allow_dirty: bool,
}
#[derive(Deserialize, JsonSchema)]
pub struct ValidationStatusArgs {
    pub validation_id: String,
}
#[derive(Deserialize, JsonSchema)]
pub struct ReleaseRunArgs {
    pub validation_id: String,
    pub health_url: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "health_timeout")]
    pub health_timeout_seconds: f64,
}
#[derive(Deserialize, JsonSchema)]
pub struct ReleaseStatusArgs {
    pub release_id: String,
}
