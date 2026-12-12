use crate::{
    config::{Config, read_text_lossy},
    work::WorkControl,
};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path, sync::LazyLock};

pub fn sha(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}
pub fn list(cfg: &Config, raw: &str, limit: usize) -> Result<Value> {
    let path = cfg.resolve(raw, true)?;
    let mut entries = Vec::new();
    for entry in fs::read_dir(&path)?.take(limit.clamp(1, 2000)) {
        let entry = entry?;
        let meta = entry.metadata()?;
        entries.push(json!({"name":entry.file_name().to_string_lossy(),"path":entry.path().display().to_string(),
            "type":if meta.is_dir(){"directory"}else{"file"},"size":if meta.is_file(){Some(meta.len())}else{None}}));
    }
    entries.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(json!({"result":entries}))
}
pub fn read(
    cfg: &Config,
    path: &str,
    start_line: usize,
    end_line: Option<usize>,
    limit: usize,
    control: &WorkControl,
) -> Result<Value> {
    let resolved = cfg.resolve(path, true)?;
    if !resolved.is_file() {
        bail!("not a regular file: {}", resolved.display());
    }
    let start = start_line.max(1);
    if end_line.is_some_and(|e| e < start) {
        bail!("end_line must be >= start_line");
    }
    let cap = limit.clamp(1, cfg.max_file_chars);
    let file = fs::File::open(&resolved)?;
    if file.metadata()?.len() > cfg.limits.max_file_bytes {
        bail!("file exceeds CHAT_DEVKIT_MAX_FILE_BYTES");
    }
    let (total_lines, content, digest, truncated) = scan_text(
        file,
        start,
        end_line,
        cap,
        cfg.limits.max_file_bytes,
        control,
    )?;
    let end = end_line.unwrap_or(total_lines).min(total_lines);
    Ok(
        json!({"path":resolved.display().to_string(),"start_line":start,
        "end_line":end,"total_lines":total_lines,"truncated":truncated,"sha256":digest,"content":content}),
    )
}

fn scan_text(
    mut reader: impl Read,
    start: usize,
    end: Option<usize>,
    cap: usize,
    max_bytes: u64,
    control: &WorkControl,
) -> Result<(usize, String, String, bool)> {
    let mut block = [0u8; 64 * 1024];
    let mut digest = Sha256::new();
    // Four bytes per Unicode scalar plus lookahead preserves lossy UTF-8 at chunk boundaries.
    let retained_limit = cap * 4 + 8;
    let mut retained = Vec::new();
    let mut overflow = false;
    let mut bytes_read = 0u64;
    let mut line = 1usize;
    let mut selected_lines = 0usize;
    let mut line_started = false;
    let mut last_byte = None;
    loop {
        control.check()?;
        let size = reader.read(&mut block)?;
        if size == 0 {
            break;
        }
        bytes_read += size as u64;
        if bytes_read > max_bytes {
            bail!("file exceeds CHAT_DEVKIT_MAX_FILE_BYTES");
        }
        let chunk = &block[..size];
        digest.update(chunk);
        last_byte = chunk.last().copied();
        if overflow || line > end.unwrap_or(usize::MAX) {
            line += memchr::memchr_iter(b'\n', chunk).count();
            continue;
        }
        let mut offset = 0;
        for stop in memchr::memchr_iter(b'\n', chunk)
            .map(|i| i + 1)
            .chain(std::iter::once(size))
        {
            let piece = &chunk[offset..stop];
            offset = stop;
            if piece.is_empty() {
                continue;
            }
            let newline = piece.last() == Some(&b'\n');
            if !overflow && line >= start && line <= end.unwrap_or(usize::MAX) {
                if !line_started {
                    if selected_lines != 0 {
                        retained.push(b'\n');
                    }
                    selected_lines += 1;
                    line_started = true;
                }
                let data = &piece[..piece.len() - usize::from(newline)];
                let take = data
                    .len()
                    .min(retained_limit.saturating_sub(retained.len()));
                retained.extend_from_slice(&data[..take]);
                overflow = take < data.len() || retained.len() >= retained_limit;
                if newline && !overflow && retained.last() == Some(&b'\r') {
                    retained.pop();
                }
            }
            if newline {
                line += 1;
                line_started = false;
            }
        }
    }
    let total = line - 1 + usize::from(last_byte.is_some_and(|byte| byte != b'\n'));
    let mut content = String::from_utf8_lossy(&retained).into_owned();
    let boundary = content.char_indices().nth(cap).map(|(offset, _)| offset);
    let truncated = overflow || boundary.is_some();
    if let Some(boundary) = boundary {
        content.truncate(boundary);
    }
    Ok((total, content, hex::encode(digest.finalize()), truncated))
}

pub fn sha_file(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut digest = Sha256::new();
    let mut block = [0u8; 64 * 1024];
    loop {
        let size = file.read(&mut block)?;
        if size == 0 {
            break;
        }
        digest.update(&block[..size]);
    }
    Ok(hex::encode(digest.finalize()))
}
pub fn read_many(
    cfg: &Config,
    paths: &[String],
    start: usize,
    end: Option<usize>,
    max_chars: usize,
    control: &WorkControl,
) -> Result<Value> {
    if paths.is_empty() || paths.len() > 20 {
        bail!("read_files accepts 1..20 paths");
    }
    let budget = (cfg.max_file_chars / paths.len()).min(max_chars.max(1));
    let files = paths
        .iter()
        .map(|p| read(cfg, p, start, end, budget, control))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"count":files.len(),"max_chars_per_file":budget,"files":files}))
}
fn write_atomic(target: &Path, bytes: &[u8]) -> Result<()> {
    let parent = target.parent().context("missing parent")?;
    if !parent.is_dir() {
        bail!("parent directory does not exist: {}", parent.display());
    }
    let tmp = parent.join(format!(".chat-devkit-{}.tmp", uuid::Uuid::new_v4()));
    fs::write(&tmp, bytes)?;
    if let Err(e) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(e).context("atomic rename failed");
    }
    Ok(())
}
pub fn write(
    cfg: &Config,
    path: &str,
    content: &str,
    create: bool,
    expected: Option<&str>,
) -> Result<Value> {
    let target = cfg.writable(path)?;
    if !create && !target.is_file() {
        bail!("file not found and create=false");
    }
    let old = if target.exists() {
        Some(sha_file(&target)?)
    } else {
        None
    };
    if let Some(want) = expected
        && old.as_deref() != Some(want)
    {
        bail!("expected_sha256 mismatch; refusing overwrite");
    }
    write_atomic(&target, content.as_bytes())?;
    Ok(
        json!({"path":target.display().to_string(),"created":old.is_none(),"old_sha256":old,
        "new_sha256":sha(content.as_bytes()),"bytes":content.len()}),
    )
}
fn parse_hunk_header(line: &str) -> Result<usize> {
    static RE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^@@ -(\d+)(?:,\d+)? \+\d+(?:,\d+)? @@").unwrap());
    let cap = RE.captures(line).context("invalid unified hunk header")?;
    Ok(cap[1].parse::<usize>()?.saturating_sub(1))
}
pub fn patch(cfg: &Config, path: &str, diff: &str) -> Result<Value> {
    let target = cfg.writable(path)?;
    let previous = read_text_lossy(&target)?;
    let trailing = previous.ends_with('\n');
    let mut lines: Vec<String> = previous.lines().map(str::to_owned).collect();
    let mut iterator = diff.lines().peekable();
    let mut offset: isize = 0;
    let mut hunks = 0usize;
    while let Some(line) = iterator.next() {
        if !line.starts_with("@@ ") {
            continue;
        }
        hunks += 1;
        let old_index = parse_hunk_header(line)?;
        let position = (old_index as isize + offset)
            .try_into()
            .context("negative hunk offset")?;
        let mut index: usize = position;
        if index > lines.len() {
            bail!("hunk starts past end of file");
        }
        while let Some(row) = iterator.peek().copied() {
            if row.starts_with("@@ ") || row.starts_with("--- ") || row.starts_with("+++ ") {
                break;
            }
            iterator.next();
            if row.starts_with("\\ No newline") {
                continue;
            }
            let (marker, text) = row.split_at(1);
            match marker {
                " " => {
                    if lines.get(index).map(String::as_str) != Some(text) {
                        bail!("patch context mismatch at line {}", index + 1);
                    }
                    index += 1;
                }
                "-" => {
                    if lines.get(index).map(String::as_str) != Some(text) {
                        bail!("patch removal mismatch at line {}", index + 1);
                    }
                    lines.remove(index);
                    offset -= 1;
                }
                "+" => {
                    lines.insert(index, text.to_string());
                    index += 1;
                    offset += 1;
                }
                _ => bail!("unexpected line in patch: {row}"),
            }
        }
    }
    if hunks == 0 {
        bail!("no unified diff hunks found");
    }
    let mut output = lines.join("\n");
    if trailing || diff.contains("\n+\n") {
        output.push('\n');
    }
    write_atomic(&target, output.as_bytes())?;
    Ok(
        json!({"path":target.display().to_string(),"hunks":hunks,"old_sha256":sha(previous.as_bytes()),
        "new_sha256":sha(output.as_bytes()),"bytes":output.len()}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    fn cfg(p: &Path) -> Config {
        Config {
            host: "127.0.0.1".into(),
            port: 8776,
            roots: vec![p.canonicalize().unwrap()],
            executables: Default::default(),
            powershell_enabled: false,
            bypass_permissions: false,
            max_file_chars: 200000,
            max_output_lines: 5000,
            limits: Default::default(),
        }
    }
    #[test]
    fn read_write_patch_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let c = cfg(dir.path());
        let p = dir.path().join("test.txt");
        let name = p.to_str().unwrap();
        let out = write(&c, name, "one\ntwo\n", true, None).unwrap();
        assert!(write(&c, name, "no", true, Some("stale")).is_err());
        let x = read(
            &c,
            name,
            1,
            None,
            200,
            &WorkControl::new(std::time::Duration::from_secs(30)),
        )
        .unwrap();
        assert_eq!(x["content"], "one\ntwo");
        assert_eq!(out["created"], true);
        assert!(patch(&c, name, "@@ -1,2 +1,2 @@\n one\n-two\n+three").is_ok());
        assert_eq!(read_text_lossy(&p).unwrap(), "one\nthree\n");
        assert!(patch(&c, name, "@@ -1,1 +1,1 @@\n-fake\n+bad").is_err());
    }

    #[test]
    fn streaming_matches_line_ranges_lossy_utf8_and_character_limits() {
        struct Chunks<'a> {
            data: &'a [u8],
            size: usize,
        }
        impl Read for Chunks<'_> {
            fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
                let size = self.data.len().min(self.size).min(output.len());
                output[..size].copy_from_slice(&self.data[..size]);
                self.data = &self.data[size..];
                Ok(size)
            }
        }
        let inputs: &[&[u8]] = &[
            b"",
            b"\n",
            b"\r",
            b"a\r\nb\n\nlast\r",
            b"a\xff\xe2\x82\xac\r\n\xf0\x9f\x9a\x80\n\xe2\x82",
            b"\r\r\n\r\n",
        ];
        let control = WorkControl::new(std::time::Duration::from_secs(30));
        for input in inputs {
            let text = String::from_utf8_lossy(input);
            let lines: Vec<_> = text.lines().collect();
            for chunk_size in [1, 2, 3, 65536] {
                for start in [1usize, 2, 4, 99] {
                    for end in [None, Some(start), Some(start + 2)] {
                        for cap in [1, 2, 3, 16] {
                            let stop = end.unwrap_or(lines.len()).min(lines.len());
                            let expected = lines.get(start - 1..stop).unwrap_or(&[]).join("\n");
                            let (count, actual, digest, truncated) = scan_text(
                                Chunks {
                                    data: input,
                                    size: chunk_size,
                                },
                                start,
                                end,
                                cap,
                                1024,
                                &control,
                            )
                            .unwrap();
                            assert_eq!(count, lines.len());
                            assert_eq!(
                                actual,
                                expected.chars().take(cap).collect::<String>(),
                                "input={input:?} chunk={chunk_size} start={start} end={end:?} cap={cap}"
                            );
                            assert_eq!(truncated, expected.chars().count() > cap);
                            assert_eq!(digest, sha(input));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn large_unterminated_line_is_bounded_and_input_limit_is_enforced() {
        let control = WorkControl::new(std::time::Duration::from_secs(30));
        let bytes = 4 * 1024 * 1024;
        let (lines, text, _, truncated) = scan_text(
            std::io::repeat(b'x').take(bytes),
            1,
            None,
            30,
            bytes,
            &control,
        )
        .unwrap();
        assert_eq!(lines, 1);
        assert_eq!(text, "x".repeat(30));
        assert!(truncated);
        assert!(
            scan_text(
                std::io::repeat(b'x').take(bytes),
                1,
                Some(1),
                30,
                1024,
                &control
            )
            .is_err()
        );
    }
}
