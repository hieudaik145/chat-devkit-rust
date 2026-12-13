use crate::{config::Config, work::WorkControl};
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
fn hunk_range(start: &str, count: Option<&str>) -> Result<(usize, usize)> {
    let start: usize = start.parse()?;
    let count: usize = count.unwrap_or("1").parse()?;
    // Empty ranges denote the position after start lines, including line zero.
    let index = if count == 0 {
        start
    } else {
        start.checked_sub(1).context("invalid hunk line number")?
    };
    Ok((index, count))
}

fn parse_hunk_header(line: &str) -> Result<((usize, usize), (usize, usize))> {
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(?: .*)?$").unwrap()
    });
    let cap = RE.captures(line).context("invalid unified hunk header")?;
    Ok((
        hunk_range(&cap[1], cap.get(2).map(|m| m.as_str()))?,
        hunk_range(&cap[3], cap.get(4).map(|m| m.as_str()))?,
    ))
}

#[derive(Clone, Copy)]
struct TextLine<'a> {
    text: &'a str,
    ending: &'a str,
}

fn split_line(line: &str) -> TextLine<'_> {
    if let Some(text) = line.strip_suffix("\r\n") {
        TextLine {
            text,
            ending: "\r\n",
        }
    } else if let Some(text) = line.strip_suffix('\n') {
        TextLine { text, ending: "\n" }
    } else {
        TextLine {
            text: line,
            ending: "",
        }
    }
}

fn patched_text(previous: &str, diff: &str) -> Result<(String, usize)> {
    let lines: Vec<_> = previous.split_inclusive('\n').map(split_line).collect();
    let ending = lines
        .iter()
        .find(|line| !line.ending.is_empty())
        .map(|line| line.ending)
        .unwrap_or("\n");
    let mut rows = diff.lines().peekable();
    // Accept hunk-only patches or a single ordinary Git/unified-diff preamble.
    // The explicit tool path is the sole target; reject multi-file patches.
    if rows
        .peek()
        .is_some_and(|row| row.starts_with("diff --git "))
    {
        rows.next();
        if rows.peek().is_some_and(|row| row.starts_with("index ")) {
            rows.next();
        }
    }
    if rows.peek().is_some_and(|row| row.starts_with("--- ")) {
        rows.next();
        if !rows.next().is_some_and(|row| row.starts_with("+++ ")) {
            bail!("missing unified diff new-file header");
        }
    }
    let mut output = Vec::new();
    let mut cursor = 0usize;
    let mut hunks = 0usize;
    while let Some(header) = rows.next() {
        let ((old_index, old_count), (new_index, new_count)) = parse_hunk_header(header)?;
        let old_end = old_index
            .checked_add(old_count)
            .context("hunk range overflow")?;
        if old_index < cursor || old_end > lines.len() || (old_count == 0 && new_count == 0) {
            bail!("invalid or overlapping hunk range");
        }
        output.extend_from_slice(&lines[cursor..old_index]);
        cursor = old_index;
        if output.len() != new_index {
            bail!("new hunk position does not match preceding changes");
        }
        let mut added = 0usize;
        while cursor < old_end || added < new_count {
            let row = rows.next().context("incomplete unified diff hunk")?;
            let marker = row.as_bytes().first().copied().context("empty patch row")?;
            if !matches!(marker, b' ' | b'-' | b'+') {
                bail!("unexpected patch row: {row}");
            }
            let text = &row[1..];
            let no_newline = rows.peek() == Some(&"\\ No newline at end of file");
            if no_newline {
                rows.next();
            }
            if marker != b'+' {
                if cursor >= old_end {
                    bail!("hunk contains too many source lines");
                }
                let line = lines[cursor];
                if line.text != text || line.ending.is_empty() != no_newline {
                    bail!(
                        "patch context or line ending mismatch at line {}",
                        cursor + 1
                    );
                }
                cursor += 1;
                if marker == b' ' {
                    output.push(line);
                }
            } else {
                output.push(TextLine {
                    text,
                    ending: if no_newline { "" } else { ending },
                });
            }
            if marker != b'-' {
                added += 1;
                if added > new_count {
                    bail!("hunk contains too many output lines");
                }
            }
        }
        hunks += 1;
    }
    if hunks == 0 {
        bail!("no unified diff hunks found");
    }
    output.extend_from_slice(&lines[cursor..]);
    let mut text = String::new();
    for (index, line) in output.iter().enumerate() {
        if line.ending.is_empty() && index + 1 != output.len() {
            bail!("missing newline before another output line");
        }
        text.push_str(line.text);
        text.push_str(line.ending);
    }
    Ok((text, hunks))
}

pub fn patch(cfg: &Config, path: &str, diff: &str) -> Result<Value> {
    let target = cfg.writable(path)?;
    let mut previous = String::new();
    let file = fs::File::open(&target)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() > cfg.limits.max_file_bytes {
        bail!("patch target must be a regular file within CHAT_DEVKIT_MAX_FILE_BYTES");
    }
    file.take(cfg.limits.max_file_bytes + 1)
        .read_to_string(&mut previous)
        .context("patch target must contain valid UTF-8")?;
    if previous.len() as u64 > cfg.limits.max_file_bytes {
        bail!("patch target exceeds CHAT_DEVKIT_MAX_FILE_BYTES");
    }
    let (output, hunks) = patched_text(&previous, diff)?;
    if output.len() as u64 > cfg.limits.max_file_bytes {
        bail!("patched file exceeds CHAT_DEVKIT_MAX_FILE_BYTES");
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
        assert_eq!(fs::read_to_string(&p).unwrap(), "one\nthree\n");
        assert!(patch(&c, name, "@@ -1,1 +1,1 @@\n-fake\n+bad").is_err());
    }

    #[test]
    fn unified_patch_preserves_bytes_and_handles_exact_ranges() {
        let cases = [
            ("-- old\n", "@@ -1 +1 @@\n--- old\n+++ new", "++ new\n"),
            (
                "alpha\r\nbeta\r\n",
                "@@ -1,2 +1,2 @@\n alpha\n-beta\n+gamma",
                "alpha\r\ngamma\r\n",
            ),
            ("a\r\nb\nc\r\n", "@@ -2 +2 @@\n-b\n+B", "a\r\nB\r\nc\r\n"),
            (
                "alpha\n",
                "@@ -1 +1 @@\n-alpha\n+gamma\n\\ No newline at end of file",
                "gamma",
            ),
            (
                "alpha",
                "@@ -1 +1 @@\n-alpha\n\\ No newline at end of file\n+gamma",
                "gamma\n",
            ),
            ("a\nb\n", "@@ -1,0 +2 @@\n+X", "a\nX\nb\n"),
            ("", "@@ -0,0 +1 @@\n+new", "new\n"),
            ("a\nb\n", "@@ -1 +0,0 @@\n-a", "b\n"),
            (
                "a\nb\nc\n",
                "@@ -1,0 +2 @@\n+X\n@@ -3 +4 @@\n-c\n+C",
                "a\nX\nb\nC\n",
            ),
            (
                "a\n",
                "diff --git a/x b/x\nindex 123..456 100644\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+A",
                "A\n",
            ),
        ];
        for (old, diff, expected) in cases {
            assert_eq!(patched_text(old, diff).unwrap().0, expected, "{diff}");
        }
    }

    #[test]
    fn malformed_patch_never_modifies_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let c = cfg(dir.path());
        let p = dir.path().join("patch.txt");
        let old = b"alpha\r\nbeta\r\n";
        fs::write(&p, old).unwrap();
        for diff in [
            "@@ -1,2 +1,2 @@\n-alpha\n+gamma",
            "@@ -1 +1 @@\n-alpha\n+gamma\n+extra",
            "@@ -1 +2 @@\n-alpha\n+gamma",
            "@@ -1 +1 @@\n-alpha\n+gamma\n--- a/other\n+++ b/other\n@@ -2 +2 @@\n-beta\n+other",
            "@@ -1 +1 @@\n-alpha\n+gamma\n@@ -1 +1 @@\n-alpha\n+other",
            "@@ -1 +1 @@\n-alpha\n+gamma\n\\ No newline at end of file",
            "@@ -1 +1 @@\n-alpha\n",
            "@@ -1 +1 @@\n\u{00e9}\n+gamma",
            "@@ -1 +1 @@\n\n+gamma",
        ] {
            assert!(patch(&c, p.to_str().unwrap(), diff).is_err(), "{diff}");
            assert_eq!(fs::read(&p).unwrap(), old);
        }
        fs::write(&p, b"\xff\n").unwrap();
        assert!(patch(&c, p.to_str().unwrap(), "@@ -1 +1 @@\n-old\n+new").is_err());
        assert_eq!(fs::read(&p).unwrap(), b"\xff\n");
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
