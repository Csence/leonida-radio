//! AWC audio containers inside audio.rpf, as the extraction (radio_extract) reads them. Ported from
//! awc.py, awcstream.py and catalog2.py of the Python extraction. The two kinds the player uses:
//!
//! * **Streamed** containers (songs, idents, ads, news, mixes, talk): one stream of interleaved
//!   blocks, each holding a run of 0x800-byte pages per channel. A page is a list of
//!   length-prefixed (u16) Opus packets; a zero length pads to the next page.
//! * **Banks** (DJ lines): many short streams, each one a packed list of length-prefixed packets.
//!   A bank clip is addressed by its index among the streams that have both a format (0x76) and a
//!   data (0x55) chunk, the same numbering catalog2.json gives them.
use crate::error::{bad, u16_at, u32_at, u64_at, Result};
use crate::source::Source;

const PAGE: usize = 0x800;
const TAG_STREAM_FORMAT: u8 = 0x48;
const TAG_DATA: u8 = 0x55;
const TAG_BANK_FORMAT: u8 = 0x76;

#[derive(Clone, Copy, Debug)]
pub struct Chunk {
    pub tag: u8,
    pub off: usize,
    pub size: usize,
}

#[derive(Debug, Clone)]
pub struct Stream {
    /// The low 29 bits of the stream's table entry (its name hash).
    pub id: u32,
    pub chunks: Vec<Chunk>,
}

impl Stream {
    /// The chunk with this tag. Like the Python dict built from the list, a later duplicate wins.
    pub fn chunk(&self, tag: u8) -> Option<Chunk> {
        self.chunks.iter().rev().find(|c| c.tag == tag).copied()
    }
}

#[derive(Clone)]
pub struct Header {
    pub flags: u16,
    pub streams: Vec<Stream>,
    /// One past the furthest chunk byte, relative to the container start.
    pub end: usize,
}

/// awc.parse_header: an 'ADAT' version 1 header at the start of `b`.
pub fn parse_header(b: &[u8]) -> Result<Header> {
    if b.get(0..4) != Some(b"ADAT") {
        return bad("not an AWC container (no ADAT header)");
    }
    let ver = u16_at(b, 4)?;
    let flags = u16_at(b, 6)?;
    let n = u32_at(b, 8)? as usize;
    if ver != 1 || n == 0 || n >= 50000 {
        return bad(format!(
            "unsupported AWC header (version {ver}, {n} streams)"
        ));
    }
    let mut o = 16;
    if flags & 0x40 != 0 {
        o += 4;
    }
    if flags & 1 != 0 {
        o += 2 * n;
    }
    if flags & 0x20 != 0 {
        o += 4 + 4 * n;
    }
    let mut raw = Vec::with_capacity(n);
    for i in 0..n {
        raw.push(u32_at(b, o + 4 * i)?);
    }
    o += 4 * n;
    let mut streams = Vec::with_capacity(n);
    let mut end = 0;
    let mut ci = 0;
    for r in raw {
        let count = (r >> 29) as usize;
        let mut chunks = Vec::with_capacity(count);
        for _ in 0..count {
            let c = u64_at(b, o + 8 * ci)?;
            ci += 1;
            let ch = Chunk {
                tag: (c >> 56) as u8,
                off: (c & 0xfff_ffff) as usize,
                size: ((c >> 28) & 0xfff_ffff) as usize,
            };
            end = end.max(ch.off + ch.size);
            chunks.push(ch);
        }
        streams.push(Stream {
            id: r & 0x1fff_ffff,
            chunks,
        });
    }
    Ok(Header {
        flags,
        streams,
        end,
    })
}

/// The header bytes of the container at `off`: the first 4 KB, or the data offset plus 4 KB when
/// the header is longer (the same amount awcstream.read_container reads).
pub fn header_bytes(src: &Source, off: u64) -> Result<Vec<u8>> {
    let b = src.read_at(off, 4096)?;
    let doff = u32_at(&b, 12)? as usize;
    if doff + 4096 > b.len() {
        return Ok(src.read_at(off, doff + 4096)?);
    }
    Ok(b)
}

pub struct Channel {
    pub samples: u32,
    pub headroom: u16,
    pub rate: u16,
}

pub struct Streamed {
    pub off: u64,
    pub block_count: usize,
    pub block_size: usize,
    pub channels: Vec<Channel>,
    pub data: Chunk,
    pub header: Header,
}

/// awcstream.read_container.
pub fn read_streamed(src: &Source, off: u64) -> Result<Streamed> {
    let b = header_bytes(src, off)?;
    let h = parse_header(&b)?;
    let s0 = h.streams[0].clone();
    let (Some(fmt), Some(data)) = (s0.chunk(TAG_STREAM_FORMAT), s0.chunk(TAG_DATA)) else {
        return bad(format!("{off:#x} is not a streamed AWC container"));
    };
    let fo = fmt.off;
    let block_count = u32_at(&b, fo)? as usize;
    let block_size = u32_at(&b, fo + 4)? as usize;
    let nch = u32_at(&b, fo + 8)? as usize;
    if nch == 0 || nch > 64 || block_size == 0 {
        return bad(format!(
            "{off:#x}: unexpected stream format ({nch} channels, block size {block_size})"
        ));
    }
    let mut channels = Vec::with_capacity(nch);
    for i in 0..nch {
        let e = fo + 12 + 16 * i;
        channels.push(Channel {
            samples: u32_at(&b, e + 4)?,
            headroom: u16_at(&b, e + 8)?,
            rate: u16_at(&b, e + 10)?,
        });
    }
    Ok(Streamed {
        off,
        block_count,
        block_size,
        channels,
        data,
        header: h,
    })
}

/// The packets in one channel's run of pages (also the layout of a bank clip's data).
pub fn page_packets(b: &[u8], mut p: usize, end: usize, out: &mut Vec<Vec<u8>>) -> Result<()> {
    while p + 2 < end {
        let len = u16_at(b, p)? as usize;
        if len == 0 {
            p = (p / PAGE + 1) * PAGE; // padding to the next page
            continue;
        }
        let a = (p + 2).min(b.len());
        let z = (p + 2 + len).min(b.len());
        out.push(b[a..z].to_vec());
        p += 2 + len;
    }
    Ok(())
}

/// awcstream.channel_packets: every channel's Opus packets, all blocks joined.
pub fn channel_packets(src: &Source, h: &Streamed) -> Result<Vec<Vec<Vec<u8>>>> {
    let nch = h.channels.len();
    let mut out: Vec<Vec<Vec<u8>>> = vec![Vec::new(); nch];
    for blk in 0..h.block_count {
        let start = blk * h.block_size;
        if start >= h.data.size {
            return bad(format!(
                "{:#x}: block {blk} lies past the end of the audio data",
                h.off
            ));
        }
        let want = h.block_size.min(h.data.size - start);
        let b = src.read_at(h.off + (h.data.off + start) as u64, want)?;
        let mut counts = Vec::with_capacity(nch);
        for c in 0..nch {
            let ne = u32_at(&b, c * 0x18 + 4)? as i32;
            if ne < 0 {
                return bad(format!("{:#x}: negative page count in block {blk}", h.off));
            }
            counts.push(ne as usize);
        }
        let hdr = nch * 0x18 + 4 * counts.iter().sum::<usize>();
        let mut pos = (hdr + 0x7ff) & !0x7ff;
        for (c, ne) in counts.into_iter().enumerate() {
            let end = pos + ne * PAGE;
            page_packets(&b, pos, end, &mut out[c])?;
            pos = end;
        }
    }
    Ok(out)
}

/// The headroom of clip `index` of the bank at `off`: the signed u16 at +10 of its format chunk
/// (0x76), in hundredths of a dB. See `Runtime::headroom`.
pub fn bank_clip_headroom(src: &Source, off: u64, index: usize) -> Result<i16> {
    let b = header_bytes(src, off)?;
    let h = parse_header(&b)?;
    let clip = h
        .streams
        .iter()
        .filter(|s| s.chunk(TAG_BANK_FORMAT).is_some() && s.chunk(TAG_DATA).is_some())
        .nth(index);
    let Some(clip) = clip else {
        return bad(format!("the bank at {off:#x} has no clip {index}"));
    };
    let fmt = clip.chunk(TAG_BANK_FORMAT).unwrap();
    let fb = src.read_at(off + fmt.off as u64, 12)?;
    Ok(u16_at(&fb, 10)? as i16)
}

/// catalog2.bank_packets for clip `index` of the bank at `off`.
pub fn bank_clip_packets(src: &Source, off: u64, index: usize) -> Result<Vec<Vec<u8>>> {
    let b = header_bytes(src, off)?;
    let h = parse_header(&b)?;
    let clip = h
        .streams
        .iter()
        .filter(|s| s.chunk(TAG_BANK_FORMAT).is_some() && s.chunk(TAG_DATA).is_some())
        .nth(index);
    let Some(clip) = clip else {
        return bad(format!("the bank at {off:#x} has no clip {index}"));
    };
    let data = clip.chunk(TAG_DATA).unwrap();
    if data.off + data.size > h.end {
        return bad(format!("{off:#x}: clip {index} lies outside the bank"));
    }
    let buf = src.read_at(off + data.off as u64, data.size)?;
    let mut out = Vec::new();
    page_packets(&buf, 0, buf.len(), &mut out)?;
    Ok(out)
}
