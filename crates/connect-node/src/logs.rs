//! The node's log, kept for `paln` and the web page, and optionally in a
//! file that rotates.
//!
//! Lines logged under [`PRIVATE_TARGET`] (the one-time web setup code) go
//! to standard output only: never into the tail the interfaces show, nor
//! into the log file.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use serde::{Deserialize, Serialize};
use tracing_subscriber::Layer as _;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{EnvFilter, filter};

/// Target of log lines that must reach standard output only.
pub const PRIVATE_TARGET: &str = "palveni_node::private";
/// Lines the tail keeps.
pub const TAIL_LINES: usize = 2000;
/// Longest line kept, in bytes.
pub const MAX_LINE: usize = 1024;
/// Size at which the log file rotates (one older file is kept).
pub const FILE_BYTES: u64 = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub seq: u64,
    pub line: String,
}

#[derive(Default)]
struct Tail {
    lines: VecDeque<LogLine>,
    next: u64,
    partial: String,
}

/// The last [`TAIL_LINES`] lines, numbered.
#[derive(Clone, Default)]
pub struct LogTail {
    inner: Arc<Mutex<Tail>>,
}

impl LogTail {
    pub fn push(&self, line: &str) {
        let mut tail = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let mut line = line.trim_end().to_owned();
        if line.len() > MAX_LINE {
            let mut end = MAX_LINE;
            while !line.is_char_boundary(end) {
                end -= 1;
            }
            line.truncate(end);
            line.push('…');
        }
        tail.next += 1;
        let seq = tail.next;
        tail.lines.push_back(LogLine { seq, line });
        while tail.lines.len() > TAIL_LINES {
            tail.lines.pop_front();
        }
    }

    /// Lines after `after` (0 for all kept), at most `limit`, newest last.
    pub fn since(&self, after: u64, limit: usize) -> Vec<LogLine> {
        let tail = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let newer: Vec<&LogLine> = tail.lines.iter().filter(|l| l.seq > after).collect();
        let skip = newer.len().saturating_sub(limit);
        newer.into_iter().skip(skip).cloned().collect()
    }

    fn write_bytes(&self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        let complete: Vec<String> = {
            let mut tail = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            tail.partial.push_str(&text);
            let mut lines = Vec::new();
            while let Some(end) = tail.partial.find('\n') {
                lines.push(tail.partial[..end].to_owned());
                tail.partial.drain(..=end);
            }
            lines
        };
        for line in complete {
            self.push(&line);
        }
    }
}

pub struct TailWriter(LogTail);

impl Write for TailWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write_bytes(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for LogTail {
    type Writer = TailWriter;

    fn make_writer(&'a self) -> Self::Writer {
        TailWriter(self.clone())
    }
}

struct Rotating {
    path: PathBuf,
    file: Option<File>,
    written: u64,
}

/// A log file that moves aside to `<name>.1` at [`FILE_BYTES`].
#[derive(Clone)]
pub struct LogFile {
    inner: Arc<Mutex<Rotating>>,
}

impl LogFile {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let file = open_append(path)?;
        let written = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        Ok(Self {
            inner: Arc::new(Mutex::new(Rotating {
                path: path.to_owned(),
                file: Some(file),
                written,
            })),
        })
    }
}

fn open_append(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

pub struct FileWriter(LogFile);

impl Write for FileWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut rotating = self.0.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if rotating.written + buf.len() as u64 > FILE_BYTES && rotating.written > 0 {
            rotating.file = None;
            let mut older = rotating.path.clone().into_os_string();
            older.push(".1");
            let _ = std::fs::rename(&rotating.path, older);
            rotating.file = Some(open_append(&rotating.path)?);
            rotating.written = 0;
        }
        if let Some(file) = rotating.file.as_mut() {
            file.write_all(buf)?;
        }
        rotating.written += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let mut rotating = self.0.inner.lock().unwrap_or_else(PoisonError::into_inner);
        match rotating.file.as_mut() {
            Some(file) => file.flush(),
            None => Ok(()),
        }
    }
}

impl<'a> MakeWriter<'a> for LogFile {
    type Writer = FileWriter;

    fn make_writer(&'a self) -> Self::Writer {
        FileWriter(self.clone())
    }
}

fn default_filter() -> EnvFilter {
    EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "info,iroh=warn,noq=warn,portmapper=warn".into())
}

fn not_private() -> filter::FilterFn {
    filter::filter_fn(|meta| meta.target() != PRIVATE_TARGET)
}

/// Logs to standard output and the returned tail, and to `file` if given.
pub fn init(file: Option<&Path>) -> anyhow::Result<LogTail> {
    let tail = LogTail::default();
    let file = file.map(LogFile::open).transpose()?;
    let stdout = tracing_subscriber::fmt::layer().with_filter(default_filter());
    let tail_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(tail.clone())
        .with_filter(default_filter())
        .with_filter(not_private());
    let file_layer = file.map(|file| {
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(file)
            .with_filter(default_filter())
            .with_filter(not_private())
    });
    tracing_subscriber::registry()
        .with(stdout)
        .with(tail_layer)
        .with(file_layer)
        .try_init()?;
    Ok(tail)
}

/// Logging for embedded apps (such as Android) where a node host may be
/// stopped and restarted multiple times within the same OS process.
/// Installs the global subscriber once and reuses the shared [`LogTail`].
pub fn init_shared(file: Option<&Path>) -> LogTail {
    static SHARED_TAIL: OnceLock<LogTail> = OnceLock::new();
    SHARED_TAIL
        .get_or_init(|| {
            let tail = LogTail::default();
            let file_layer = file.and_then(|path| LogFile::open(path).ok()).map(|file| {
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_writer(file)
                    .with_filter(default_filter())
                    .with_filter(not_private())
            });
            let tail_layer = tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(tail.clone())
                .with_filter(default_filter())
                .with_filter(not_private());
            let _ = tracing_subscriber::registry()
                .with(tail_layer)
                .with(file_layer)
                .try_init();
            tail
        })
        .clone()
}

/// Logging for one-shot commands: standard output only.
pub fn init_plain() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(default_filter())
        .try_init();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tail_keeps_the_newest_lines_whole() {
        let tail = LogTail::default();
        let mut writer = tail.make_writer();
        writer.write_all(b"first line\nsecond ").unwrap();
        writer.write_all(b"line\n").unwrap();
        let lines = tail.since(0, 10);
        assert_eq!(
            lines.iter().map(|l| l.line.as_str()).collect::<Vec<_>>(),
            ["first line", "second line"]
        );
        assert_eq!(tail.since(lines[0].seq, 10).len(), 1);
        for n in 0..(TAIL_LINES + 10) {
            tail.push(&format!("line {n}"));
        }
        let all = tail.since(0, usize::MAX);
        assert_eq!(all.len(), TAIL_LINES);
        assert_eq!(all.last().unwrap().line, format!("line {}", TAIL_LINES + 9));
        assert_eq!(tail.since(0, 3).len(), 3);
        tail.push(&"字".repeat(MAX_LINE));
        assert!(tail.since(0, 1)[0].line.len() <= MAX_LINE + '…'.len_utf8());
    }

    #[test]
    fn the_file_rotates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("node.log");
        let file = LogFile::open(&path).unwrap();
        let mut writer = file.make_writer();
        let chunk = vec![b'x'; 4096];
        for _ in 0..(FILE_BYTES / 4096 + 2) {
            writer.write_all(&chunk).unwrap();
        }
        writer.flush().unwrap();
        assert!(dir.path().join("node.log.1").exists());
        assert!(std::fs::metadata(&path).unwrap().len() < FILE_BYTES);
    }
}
