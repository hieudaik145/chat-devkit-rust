use crate::{config::Config, output};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use tokio::process::Command;

async fn git(cfg: &Config, cwd: &Path, args: &[&str]) -> Result<Value> {
    cfg.executable("git")?;
    let mut command = Command::new("git");
    command.args(args).current_dir(cwd).kill_on_drop(true);
    let result = output::capture(
        &mut command,
        cfg.limits.max_output_bytes,
        Duration::from_secs(90),
    )
    .await
    .context("git failed")?;
    let combined = result.stdout + &result.stderr;
    let bounded = output::tail(&combined, cfg.limits.max_output_bytes);
    let cap = cfg.max_file_chars;
    let start = bounded
        .char_indices()
        .rev()
        .nth(cap.saturating_sub(1))
        .map(|(index, _)| index)
        .unwrap_or(0);
    let truncated = result.truncated || bounded.len() != combined.len() || start != 0;
    let output = &bounded[start..];
    let mut command = vec!["git".to_string()];
    command.extend(args.iter().map(|arg| (*arg).to_string()));
    Ok(json!({"command":command,"cwd":cwd.display().to_string(),
        "return_code":result.status.code(),"output":output,"output_truncated":truncated,
        "max_output_bytes":cfg.limits.max_output_bytes}))
}
pub async fn simple(cfg: &Config, repo: &str, args: &[&str]) -> Result<Value> {
    let cwd = cfg.resolve(repo, true)?;
    git(cfg, &cwd, args).await
}
pub async fn branch(cfg: &Config, repo: &str) -> Result<Value> {
    let cwd = cfg.resolve(repo, true)?;
    let (branch, head) = tokio::try_join!(
        git(cfg, &cwd, &["branch", "--show-current"]),
        git(cfg, &cwd, &["rev-parse", "HEAD"])
    )?;
    Ok(
        json!({"cwd":cwd.display().to_string(),"branch":branch["output"].as_str().unwrap_or("").trim(),
        "head":if head["return_code"]==0{Some(head["output"].as_str().unwrap_or("").trim())}else{None},
        "return_code":if branch["return_code"]==0 && head["return_code"]==0{0}else{1}}),
    )
}
pub async fn snapshot(cfg: &Config, repo: &str, include_diff: bool) -> Result<Value> {
    let cwd = cfg.resolve(repo, true)?;
    let (status, branch, head, unstaged, staged) = tokio::try_join!(
        git(cfg, &cwd, &["status", "--short", "--branch"]),
        git(cfg, &cwd, &["branch", "--show-current"]),
        git(cfg, &cwd, &["rev-parse", "HEAD"]),
        git(cfg, &cwd, &["diff", "--stat"]),
        git(cfg, &cwd, &["diff", "--staged", "--stat"])
    )?;
    let mut result = json!({"cwd":cwd.display().to_string(),"branch":branch["output"].as_str().unwrap_or("").trim(),
        "head":head["output"].as_str().unwrap_or("").trim(),
        "status":status["output"],"unstaged_diff_stat":unstaged["output"],"staged_diff_stat":staged["output"],
        "return_code":if status["return_code"]==0 && branch["return_code"]==0 && head["return_code"]==0{0}else{1}});
    if include_diff {
        let (diff, staged_diff) = tokio::try_join!(
            git(cfg, &cwd, &["diff"]),
            git(cfg, &cwd, &["diff", "--staged"])
        )?;
        result["diff"] = diff["output"].clone();
        result["staged_diff"] = staged_diff["output"].clone();
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn git_status_in_temp_repo() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().canonicalize().unwrap();
        let init = Command::new("git")
            .arg("init")
            .current_dir(&cwd)
            .output()
            .await
            .unwrap();
        assert!(init.status.success());
        let cfg = Config {
            host: "127.0.0.1".into(),
            port: 8776,
            roots: vec![cwd],
            executables: ["git".to_string()].into_iter().collect(),
            powershell_enabled: false,
            bypass_permissions: false,
            max_file_chars: 200_000,
            max_output_lines: 100,
            limits: Default::default(),
        };
        let result = simple(&cfg, ".", &["status", "--short", "--branch"])
            .await
            .unwrap();
        assert_eq!(result["return_code"], 0);
        assert!(
            result["output"]
                .as_str()
                .unwrap()
                .contains("No commits yet")
        );
    }
}
