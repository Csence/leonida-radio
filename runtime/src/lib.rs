//! Runtime audio layer for the Leonida Radio Player.
//!
//! In "play from the game files" mode the player doesn't extract the audio. When the player asks
//! for an audio file, the server calls this library, which reads the Opus packets for that file
//! straight from the game's audio.rpf and wraps them in an Ogg Opus file in memory. Nothing is
//! decoded or re-encoded, and the bytes are identical to the file the extraction would have written
//! (see check_against_library.py), so the player can't tell the two modes apart.
//!
//! The server loads this as a C library (radio_runtime.dll) through Python's ctypes. The C
//! functions are at the bottom of this file; server/audio_runtime.py is their Python side. The
//! extraction (runtime/extract, radio_extract.exe) links this crate and writes its files with it.
//! Every function is safe to call from several threads at once.

// The C functions share one safety contract, written once above them.
#![allow(clippy::missing_safety_doc)]

// awc, ogg and source are public for the extraction (runtime/extract), which writes the same files.
pub mod awc;
pub mod error;
pub mod ogg;
pub mod source;

use std::cell::RefCell;
use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

pub use error::{Error, Result};
pub use source::Source;

/// Gap between the parts of a joined podcast episode: 30 frames of 20 ms (as radio_extract joins them).
const GAP_FRAMES: usize = 30;
/// One 20 ms stereo CELT frame of digital silence.
const SILENCE: [u8; 3] = [0xFC, 0xFF, 0xFE];

/// Where a file's audio is in audio.rpf: a streamed container, or one clip of a speech bank.
/// The manifest writes these as "0x113d76000" and "0x116a32000:12".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Src {
    Stream(u64),
    BankClip(u64, usize),
}

impl Src {
    fn from_raw(off: u64, clip: i64) -> Src {
        if clip < 0 {
            Src::Stream(off)
        } else {
            Src::BankClip(off, clip as usize)
        }
    }
}

/// An open game archive.
pub struct Runtime {
    src: Source,
}

/// Are all of the first 200 packets stereo-coded? (export_station.is_stereo)
pub fn is_stereo(packets: &[Vec<u8>]) -> bool {
    packets
        .iter()
        .take(200)
        .all(|p| p.first().is_some_and(|b| b & 4 != 0))
}

impl Runtime {
    pub fn open(path: &Path) -> Result<Runtime> {
        Ok(Runtime {
            src: Source::open(path)?,
        })
    }

    pub fn archive_size(&self) -> u64 {
        self.src.len()
    }

    /// The per-channel packet lists that export_station writes for this source.
    fn channel_lists(&self, src: Src) -> Result<Vec<Vec<Vec<u8>>>> {
        match src {
            Src::BankClip(off, clip) => Ok(vec![awc::bank_clip_packets(&self.src, off, clip)?]),
            Src::Stream(off) => {
                let h = awc::read_streamed(&self.src, off)?;
                let mut pk = awc::channel_packets(&self.src, &h)?;
                // Club mixes such as The Vault keep music, crowd and ambience as separate stereo
                // layers. Keep the music layer (the loudest: lowest signed headroom), not one layer
                // per ear.
                if pk.len() > 1 && pk.iter().all(|p| is_stereo(p)) {
                    let signed: Vec<i32> = h
                        .channels
                        .iter()
                        .map(|c| c.headroom as i16 as i32)
                        .collect();
                    let min = *signed.iter().min().unwrap();
                    let music = signed.iter().position(|&s| s == min).unwrap();
                    pk = vec![pk.swap_remove(music)];
                }
                pk.truncate(2);
                Ok(pk)
            }
        }
    }

    /// The packets as they appear in the Ogg file: one per frame, the channels of a multistream
    /// joined with all but the last in self-delimited framing (awcstream.write_ogg).
    fn file_packets(lists: &[Vec<Vec<u8>>]) -> Result<Vec<Vec<u8>>> {
        let n = lists.iter().map(|l| l.len()).min().unwrap_or(0);
        let last = lists.len() - 1;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let mut data = Vec::new();
            for l in &lists[..last] {
                ogg::self_delimit(&l[i], &mut data)?;
            }
            data.extend_from_slice(&lists[last][i]);
            out.push(data);
        }
        Ok(out)
    }

    /// The finished Ogg Opus file for one source.
    pub fn render(&self, src: Src) -> Result<Vec<u8>> {
        let lists = self.channel_lists(src)?;
        if lists.is_empty() {
            return error::bad("no audio channels");
        }
        let mut w = if lists.len() == 1 {
            let stereo = lists[0]
                .iter()
                .any(|p| p.first().is_some_and(|b| b & 4 != 0));
            if stereo {
                ogg::Writer::new(2, 1, 1, &[], 0)?
            } else {
                ogg::Writer::new(1, 1, 0, &[], 0)?
            }
        } else {
            let n = lists.len() as u8;
            let mapping: Vec<u8> = (0..n).collect();
            ogg::Writer::new(n, n, 0, &mapping, 1)?
        };
        for pk in Self::file_packets(&lists)? {
            // A multistream frame's length is the first stream's: its TOC byte starts the packet.
            let samples = ogg::frame_samples(&pk)?;
            w.add(pk, samples)?;
        }
        w.finish()
    }

    /// How much quieter than the file the game plays this source, in hundredths of a dB. The game's
    /// audio is peak-normalised when it's built (every file peaks at about -1 dBFS), and each
    /// channel's headroom records how far it was raised, so playback lowers it by that much again.
    /// For a stream it is the lowest of its channels: the music layer render() keeps from a layered
    /// container is the one with the lowest headroom.
    pub fn headroom(&self, src: Src) -> Result<i16> {
        match src {
            Src::BankClip(off, clip) => awc::bank_clip_headroom(&self.src, off, clip),
            Src::Stream(off) => {
                let h = awc::read_streamed(&self.src, off)?;
                Ok(h.channels.iter().map(|c| c.headroom as i16).min().unwrap_or(0))
            }
        }
    }

    /// Samples at 48 kHz in the file render() makes for this source: what a podcast's chapter
    /// times are counted in.
    pub fn samples(&self, src: Src) -> Result<u64> {
        let lists = self.channel_lists(src)?;
        if lists.is_empty() {
            return error::bad("no audio channels");
        }
        Self::file_packets(&lists)?
            .iter()
            .map(|p| ogg::frame_samples(p))
            .sum()
    }

    /// Several sources joined into one stereo file with 0.6 s of silence between them: a podcast
    /// episode as radio_extract writes it.
    pub fn render_joined(&self, parts: &[Src]) -> Result<Vec<u8>> {
        let mut w = ogg::Writer::new(2, 1, 1, &[], 0)?;
        for (k, &src) in parts.iter().enumerate() {
            if k > 0 {
                for _ in 0..GAP_FRAMES {
                    w.add(SILENCE.to_vec(), 960)?;
                }
            }
            let lists = self.channel_lists(src)?;
            if lists.is_empty() {
                return error::bad("no audio channels");
            }
            for pk in Self::file_packets(&lists)? {
                let samples = ogg::frame_samples(&pk)?;
                w.add(pk, samples)?;
            }
        }
        w.finish()
    }
}

// ---- C interface -----------------------------------------------------------------------------
//
// Conventions: functions return 0 on success and -1 on failure, after which rr_last_error() gives
// the reason (valid until the next call on the same thread). A buffer returned through `out`/`out_len`
// belongs to the caller, who gives it back with rr_free.
//
// # Safety
//
// The functions that take pointers are `unsafe`: `rt` must come from rr_open and not be closed yet,
// strings must be NUL-terminated, arrays must hold `n` elements, and out-pointers must be writable.

thread_local! {
    static LAST_ERROR: RefCell<CString> = RefCell::new(CString::default());
}

fn set_error(msg: String) {
    let c = CString::new(msg.replace('\0', " ")).unwrap_or_default();
    LAST_ERROR.with(|e| *e.borrow_mut() = c);
}

/// Run `f`, turning an error or a panic into -1 and a message.
fn guard(f: impl FnOnce() -> Result<()>) -> i32 {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            set_error(e.to_string());
            -1
        }
        Err(p) => {
            let msg = p
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".into());
            set_error(format!("internal error: {msg}"));
            -1
        }
    }
}

fn give(buf: Vec<u8>, out: *mut *mut u8, out_len: *mut usize) {
    let boxed = buf.into_boxed_slice();
    let len = boxed.len();
    let ptr = Box::into_raw(boxed) as *mut u8;
    unsafe {
        *out = ptr;
        *out_len = len;
    }
}

/// The library's version, for the settings page.
#[no_mangle]
pub extern "C" fn rr_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr() as *const c_char
}

/// The message for the last failed call on this thread.
#[no_mangle]
pub extern "C" fn rr_last_error() -> *const c_char {
    LAST_ERROR.with(|e| e.borrow().as_ptr())
}

/// Open audio.rpf (`path` is UTF-8). Returns null on failure.
#[no_mangle]
pub unsafe extern "C" fn rr_open(path: *const c_char) -> *mut Runtime {
    let mut rt = None;
    let ok = guard(|| {
        if path.is_null() {
            return error::bad("no path given");
        }
        let p = unsafe { CStr::from_ptr(path) }
            .to_str()
            .map_err(|_| Error::Format("the path is not valid UTF-8".into()))?;
        rt = Some(Runtime::open(Path::new(p))?);
        Ok(())
    });
    match (ok, rt) {
        (0, Some(rt)) => Box::into_raw(Box::new(rt)),
        _ => std::ptr::null_mut(),
    }
}

/// Close what rr_open opened.
#[no_mangle]
pub unsafe extern "C" fn rr_close(rt: *mut Runtime) {
    if !rt.is_null() {
        drop(unsafe { Box::from_raw(rt) });
    }
}

/// The size of the opened archive in bytes.
#[no_mangle]
pub unsafe extern "C" fn rr_archive_size(rt: *const Runtime) -> u64 {
    if rt.is_null() {
        return 0;
    }
    unsafe { &*rt }.archive_size()
}

/// Build the Ogg Opus file for the container at `off` (`clip` -1), or for clip `clip` of the bank
/// at `off`.
#[no_mangle]
pub unsafe extern "C" fn rr_render(
    rt: *const Runtime,
    off: u64,
    clip: i64,
    out: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    guard(|| {
        if rt.is_null() || out.is_null() || out_len.is_null() {
            return error::bad("null argument");
        }
        let buf = unsafe { &*rt }.render(Src::from_raw(off, clip))?;
        give(buf, out, out_len);
        Ok(())
    })
}

/// Join `n` sources (offsets and clip numbers as in rr_render) into one podcast episode file.
#[no_mangle]
pub unsafe extern "C" fn rr_render_joined(
    rt: *const Runtime,
    offs: *const u64,
    clips: *const i64,
    n: usize,
    out: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    guard(|| {
        if rt.is_null()
            || out.is_null()
            || out_len.is_null()
            || (n > 0 && (offs.is_null() || clips.is_null()))
        {
            return error::bad("null argument");
        }
        let (offs, clips) = if n == 0 {
            (&[][..], &[][..])
        } else {
            unsafe {
                (
                    std::slice::from_raw_parts(offs, n),
                    std::slice::from_raw_parts(clips, n),
                )
            }
        };
        let parts: Vec<Src> = offs
            .iter()
            .zip(clips)
            .map(|(&o, &c)| Src::from_raw(o, c))
            .collect();
        let buf = unsafe { &*rt }.render_joined(&parts)?;
        give(buf, out, out_len);
        Ok(())
    })
}

/// The number of 48 kHz samples in the file rr_render would build, into `*samples`.
#[no_mangle]
pub unsafe extern "C" fn rr_samples(
    rt: *const Runtime,
    off: u64,
    clip: i64,
    samples: *mut u64,
) -> i32 {
    guard(|| {
        if rt.is_null() || samples.is_null() {
            return error::bad("null argument");
        }
        let n = unsafe { &*rt }.samples(Src::from_raw(off, clip))?;
        unsafe { *samples = n };
        Ok(())
    })
}

/// Give back a buffer from rr_render or rr_render_joined.
#[no_mangle]
pub unsafe extern "C" fn rr_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) });
    }
}
