use std::fmt;
use std::io;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Format(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "reading the game file failed: {e}"),
            Error::Format(m) => write!(f, "{m}"),
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

pub fn bad<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Format(msg.into()))
}

/// Little-endian reads that fail instead of panicking when the data is too short.
pub fn u16_at(b: &[u8], p: usize) -> Result<u16> {
    match b.get(p..p + 2) {
        Some(s) => Ok(u16::from_le_bytes([s[0], s[1]])),
        None => bad(format!("truncated data: u16 at {p:#x}, {} bytes", b.len())),
    }
}

pub fn u32_at(b: &[u8], p: usize) -> Result<u32> {
    match b.get(p..p + 4) {
        Some(s) => Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]])),
        None => bad(format!("truncated data: u32 at {p:#x}, {} bytes", b.len())),
    }
}

pub fn u64_at(b: &[u8], p: usize) -> Result<u64> {
    match b.get(p..p + 8) {
        Some(s) => Ok(u64::from_le_bytes(s.try_into().unwrap())),
        None => bad(format!("truncated data: u64 at {p:#x}, {} bytes", b.len())),
    }
}
