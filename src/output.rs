use anyhow::{Context, Result};
use std::{
    collections::VecDeque,
    process::{ExitStatus, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader},
    process::Command,
};

pub fn prefix(text: &str, max_bytes: usize) -> &str {
    let mut end = text.len().min(max_bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub fn tail(text: &str, max_bytes: usize) -> &str {
    let mut start = text.len().saturating_sub(max_bytes);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

pub struct Line {
    pub text: String,
    pub truncated: bool,
}

pub struct BoundedLines<R> {
    reader: BufReader<R>,
    limit: usize,
}

impl<R: AsyncRead + Unpin> BoundedLines<R> {
    pub fn new(reader: R, limit: usize) -> Self {
        Self {
            reader: BufReader::new(reader),
            limit,
        }
    }

    pub async fn next(&mut self) -> std::io::Result<Option<Line>> {
        let mut bytes = Vec::new();
        let mut saw_bytes = false;
        let mut truncated = false;
        loop {
            let data = self.reader.fill_buf().await?;
            if data.is_empty() {
                if !saw_bytes {
                    return Ok(None);
                }
                break;
            }
            saw_bytes = true;
            let newline = memchr::memchr(b'\n', data);
            let len = newline.unwrap_or(data.len());
            let take = len.min(self.limit.saturating_sub(bytes.len()));
            bytes.extend_from_slice(&data[..take]);
            truncated |= take < len;
            self.reader.consume(len + usize::from(newline.is_some()));
            if newline.is_some() {
                if !truncated && bytes.last() == Some(&b'\r') {
                    bytes.pop();
                }
                break;
            }
        }
        let text = String::from_utf8_lossy(&bytes);
        let bounded = prefix(&text, self.limit);
        truncated |= bounded.len() != text.len();
        Ok(Some(Line {
            text: bounded.to_owned(),
            truncated,
        }))
    }
}

#[derive(Debug)]
pub struct OutputBuffer {
    lines: VecDeque<String>,
    pub bytes: usize,
    pub truncated: bool,
    max_lines: usize,
    pub max_bytes: usize,
}

impl OutputBuffer {
    pub fn new(max_lines: usize, max_bytes: usize) -> Self {
        Self {
            lines: VecDeque::new(),
            bytes: 0,
            truncated: false,
            max_lines,
            max_bytes,
        }
    }

    pub fn push(&mut self, line: Line) {
        let text = prefix(&line.text, self.max_bytes.saturating_sub(1));
        self.truncated |= line.truncated || text.len() != line.text.len();
        let cost = text.len() + 1;
        while self.lines.len() >= self.max_lines || self.bytes + cost > self.max_bytes {
            let Some(old) = self.lines.pop_front() else {
                break;
            };
            self.bytes -= old.len() + 1;
            self.truncated = true;
        }
        self.bytes += cost;
        self.lines.push_back(text.to_owned());
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn output(&self, tail_lines: usize) -> String {
        let start = self.lines.len().saturating_sub(tail_lines);
        let mut text = String::with_capacity(self.bytes);
        for (index, line) in self.lines.iter().skip(start).enumerate() {
            if index != 0 {
                text.push('\n');
            }
            text.push_str(line);
        }
        text
    }
}

async fn capture_tail(
    mut reader: impl AsyncRead + Unpin,
    cap: usize,
) -> std::io::Result<(String, bool)> {
    let mut retained = VecDeque::with_capacity(cap.min(8192));
    let mut block = [0u8; 8192];
    let mut truncated = false;
    loop {
        let size = reader.read(&mut block).await?;
        if size == 0 {
            break;
        }
        if size >= cap {
            truncated |= !retained.is_empty() || size > cap;
            retained.clear();
            retained.extend(&block[size - cap..size]);
        } else {
            let remove = (retained.len() + size).saturating_sub(cap);
            truncated |= remove != 0;
            retained.drain(..remove);
            retained.extend(&block[..size]);
        }
    }
    let text = String::from_utf8_lossy(retained.make_contiguous());
    let bounded = tail(&text, cap);
    truncated |= bounded.len() != text.len();
    Ok((bounded.to_owned(), truncated))
}

pub struct CapturedCommand {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

pub async fn capture(
    command: &mut Command,
    cap: usize,
    timeout: Duration,
) -> Result<CapturedCommand> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let stdout = child.stdout.take().context("stdout missing")?;
    let stderr = child.stderr.take().context("stderr missing")?;
    // Drain both streams even after their retained tails fill, so children can finish.
    let (status, (stdout, out_truncated), (stderr, err_truncated)) =
        tokio::time::timeout(timeout, async {
            tokio::try_join!(
                child.wait(),
                capture_tail(stdout, cap),
                capture_tail(stderr, cap)
            )
        })
        .await
        .context("command timed out")??;
    Ok(CapturedCommand {
        status,
        stdout,
        stderr,
        truncated: out_truncated || err_truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn huge_line_is_bounded_and_drain_reaches_the_following_line() {
        let (mut writer, reader) = tokio::io::duplex(128);
        let producer = tokio::spawn(async move {
            for _ in 0..1024 {
                writer.write_all(&[b'x'; 1024]).await.unwrap();
            }
            writer.write_all(b"\r\nlast\r\n\nend\r").await.unwrap();
        });
        let mut lines = BoundedLines::new(reader, 64);
        let first = lines.next().await.unwrap().unwrap();
        assert_eq!(first.text.len(), 64);
        assert!(first.truncated);
        assert_eq!(lines.next().await.unwrap().unwrap().text, "last");
        assert_eq!(lines.next().await.unwrap().unwrap().text, "");
        assert_eq!(lines.next().await.unwrap().unwrap().text, "end\r");
        assert!(lines.next().await.unwrap().is_none());
        producer.await.unwrap();
    }

    #[tokio::test]
    async fn byte_budget_handles_invalid_utf8_and_keeps_recent_lines() {
        let input: &[u8] = b"\xff\xff\nnext\n";
        let mut lines = BoundedLines::new(input, 4);
        let first = lines.next().await.unwrap().unwrap();
        assert!(first.text.len() <= 4);
        assert!(first.truncated);
        let mut output = OutputBuffer::new(5, 8);
        output.push(first);
        output.push(lines.next().await.unwrap().unwrap());
        assert_eq!(output.output(100), "next");
        assert!(output.truncated);
        assert!(output.bytes <= 8);
        let (captured, truncated) = capture_tail(&b"0123456789"[..], 4).await.unwrap();
        assert_eq!(captured, "6789");
        assert!(truncated);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn capture_drains_both_streams_and_times_out_a_child() {
        let mut command = Command::new("powershell.exe");
        command.args(["-NoProfile", "-NonInteractive", "-Command", "[Console]::Out.Write(('o' * 100000)); [Console]::Error.Write(('e' * 100000)); [Console]::Out.Write('END')"]);
        let output = capture(&mut command, 1024, Duration::from_secs(10))
            .await
            .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout.len(), 1024);
        assert!(output.stdout.ends_with("END"));
        assert_eq!(output.stderr.len(), 1024);
        assert!(output.truncated);
        let mut command = Command::new("powershell.exe");
        command.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Sleep -Seconds 30",
        ]);
        assert!(
            capture(&mut command, 1024, Duration::from_millis(50))
                .await
                .is_err()
        );
    }
}
