//! Small helpers shared by the extraction steps.
use flate2::{Decompress, FlushDecompress, Status};
use serde::de::DeserializeOwned;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// A plain log line. With --json the server reads only the lines that start with '@@'; the rest is
/// log output.
pub fn log(line: impl AsRef<str>) {
    use std::io::Write;
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{}", line.as_ref());
    let _ = out.flush();
}

/// The parsed JSON file, or None when it is missing or unreadable (extract_all._load).
pub fn load_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = fs::read(path).ok()?;
    serde_json::from_slice(&text).ok()
}

/// `path` with ".part" added to its name.
pub fn part_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

/// Write to `path`.part and move it into place, so a cancelled run never leaves a half-written file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = part_path(path);
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)
}

pub struct Inflated {
    pub data: Vec<u8>,
    /// The stream ended (zlib's decompressobj().eof).
    pub eof: bool,
    /// Input bytes used, through the end of the stream when it ended.
    pub consumed: usize,
}

/// Inflate a zlib (`zlib` true) or raw DEFLATE stream from the start of `input`, like Python's
/// zlib.decompressobj().decompress(input, max_out). None where zlib would raise an error.
pub fn inflate(input: &[u8], zlib: bool, max_out: Option<usize>) -> Option<Inflated> {
    let mut d = Decompress::new(zlib);
    let mut data = Vec::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut eof = false;
    loop {
        let want = match max_out {
            Some(m) => (m - data.len()).min(buf.len()),
            None => buf.len(),
        };
        if want == 0 {
            break;
        }
        let (ti, to) = (d.total_in() as usize, d.total_out());
        let st = d.decompress(&input[ti..], &mut buf[..want], FlushDecompress::None).ok()?;
        let produced = (d.total_out() - to) as usize;
        data.extend_from_slice(&buf[..produced]);
        if st == Status::StreamEnd {
            eof = true;
            break;
        }
        if d.total_in() as usize == ti && produced == 0 {
            break; // the input ran out before the stream ended
        }
    }
    Some(Inflated { data, eof, consumed: d.total_in() as usize })
}

/// Why the extraction stopped: a code the player knows, a message, and the process exit code
/// (extract_all.ExtractError).
#[derive(Debug)]
pub struct Fail {
    pub code: String,
    pub message: String,
    pub exit: i32,
    pub details: Option<serde_json::Value>,
}

pub const EXIT_FAILED: i32 = 1;
pub const EXIT_GAME_MISSING: i32 = 2;
pub const EXIT_VERSION: i32 = 3;
pub const EXIT_DISK: i32 = 4;

impl Fail {
    pub fn new(code: &str, message: impl Into<String>, exit: i32) -> Fail {
        Fail { code: code.into(), message: message.into(), exit, details: None }
    }
    pub fn with_details(mut self, details: serde_json::Value) -> Fail {
        self.details = Some(details);
        self
    }
    /// Anything unexpected: code "failed", exit code 1.
    pub fn failed(message: impl Into<String>) -> Fail {
        Fail::new("failed", message, EXIT_FAILED)
    }
}

impl From<io::Error> for Fail {
    fn from(e: io::Error) -> Fail {
        Fail::failed(format!("OSError: {e}"))
    }
}

impl From<radio_runtime::Error> for Fail {
    fn from(e: radio_runtime::Error) -> Fail {
        Fail::failed(e.to_string())
    }
}
