//! Positional reads from the game archive. Several HTTP requests are served at once, so reads never
//! move a shared file cursor: each one names its own offset.
use std::fs::File;
use std::io;
use std::path::Path;

pub struct Source {
    file: File,
    len: u64,
}

impl Source {
    pub fn open(path: &Path) -> io::Result<Source> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Ok(Source { file, len })
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    /// Up to `len` bytes from `off`: fewer only at the end of the file (like Python's f.read).
    pub fn read_at(&self, off: u64, len: usize) -> io::Result<Vec<u8>> {
        let avail = self.len.saturating_sub(off).min(len as u64) as usize;
        let mut buf = vec![0u8; avail];
        let mut done = 0;
        while done < avail {
            let n = read_once(&self.file, &mut buf[done..], off + done as u64)?;
            if n == 0 {
                break;
            }
            done += n;
        }
        buf.truncate(done);
        Ok(buf)
    }
}

#[cfg(windows)]
fn read_once(f: &File, buf: &mut [u8], off: u64) -> io::Result<usize> {
    use std::os::windows::fs::FileExt;
    f.seek_read(buf, off)
}

#[cfg(unix)]
fn read_once(f: &File, buf: &mut [u8], off: u64) -> io::Result<usize> {
    use std::os::unix::fs::FileExt;
    f.read_at(buf, off)
}
