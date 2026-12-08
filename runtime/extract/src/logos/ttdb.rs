//! Textures out of a TTDB texture pack (data/ttdb/*/*.ttpf, magic RDS5), as ttdb_textures.py of the
//! Python extraction read them.
//!
//! Layout, as worked out from ttdb_ui.ttpf (the chunk table and index fields as read by bcpack-rs,
//! https://github.com/Ahmet-Dedeler/bcpack-rs):
//!
//!   0x00  'RDS5'
//!   0x04  u32 entry count N (N - 1 chunks; the last entry only ends the table)
//!   0x08  u32 total unpacked size
//!   0x10  u32 offset of the ETPF texture index / 256
//!   0x18  N x 8-byte chunk entries (u32 a, u32 b):
//!           packed offset   (a & 0x3FFFFFF) * 256; the chunk runs to the next entry's offset
//!           codec           (a >> 24) & 0x3C: 0x20 zlib, 0x00 stored, 0x1C BCPack BC7,
//!                           0x04 / 0x0C / 0x10 / 0x14 BCPack BC1 / BC3 / BC4 / BC5 (not handled)
//!           unpacked offset ((a >> 30) | (b & 0xFFFFF) << 2) * 4 KB; b >> 20 is trailing zero padding
//!   ETPF  'ETPF', u32 texture count at +8, then 16-byte texture descriptors, then an 8-byte hash each:
//!           u32 w0: bits 0-13 width-1, bits 14-27 height-1, bits 28-31 mip count-1
//!           u32 w1: format (low 12 bits: 0x238/0x239 = BC1, 0x268/0x269 = BC3, 0x310/0x311/0x319 = BC7)
//!           u32 w2: bits 0-20 unpacked offset / 4 KB
//!
//! Texture data is unpacked as one address space; only mip 0 is read. BCn blocks are stored in 4 KB
//! tiles (block-index bits, LSB first: y y x x y x y x for 16-byte blocks, x y y x x y x y x for
//! 8-byte blocks), and the tiles are laid out row-major.
//!
//! Texture numbers are positions in the ETPF index. (Before December 2026 the reader started 175
//! entries into the index, so older notes number textures 175 lower.) BCPack is the Xbox Series
//! texture compression; bcpack.rs decodes its BC7 chunks, the other BCPack codecs read as not
//! decodable.
use super::bcn::Kind;
use super::bcpack;
use crate::util::{inflate, log};
use radio_runtime::error::u32_at;
use radio_runtime::Source;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

const CODEC_STORED: u32 = 0x00;
const CODEC_ZLIB: u32 = 0x20;
const CODEC_BCPACK_BC7: u32 = 0x1C;

/// 4 KB tile = 16x16 blocks of 16 bytes (BC3/BC7) or 32x16 blocks of 8 bytes (BC1).
fn swizzle(bpe: usize) -> (&'static str, usize, usize) {
    if bpe == 16 {
        ("yyxxyxyx", 16, 16)
    } else {
        ("xyyxxyxyx", 32, 16)
    }
}

/// Whole-texture patterns where the 4 KB-tile rule doesn't hold, found by searching every x/y bit
/// assignment for the smoothest image. Keyed by (blocks wide, blocks high, bytes per block).
fn whole(bw: usize, bh: usize, bpe: usize) -> Option<&'static str> {
    Some(match (bw, bh, bpe) {
        (32, 32, 16) => "yyxxyxyxxy",       // 128x128 BC3/BC7
        (64, 64, 16) => "yyxxyxyxxxyy",     // 256x256 BC3/BC7
        (128, 128, 16) => "xyxyyxyxyxyxxy", // 512x512 BC3/BC7
        (32, 32, 8) => "yxxyyxyxyx",        // 128x128 BC1
        (64, 64, 8) => "xyyxxyxyxxyy",      // 256x256 BC1
        (128, 128, 8) => "xyxxyyxyxyxyxy",  // 512x512 BC1
        _ => return None,
    })
}

/// Block index -> (x, y) for a bit pattern like 'yyxxyxyxxxyy' (LSB first).
fn bits(pattern: &str, idx: usize) -> (usize, usize) {
    let (mut x, mut y, mut xi, mut yi) = (0, 0, 0, 0);
    for (k, c) in pattern.bytes().enumerate() {
        let bit = (idx >> k) & 1;
        if c == b'x' {
            x |= bit << xi;
            xi += 1;
        } else {
            y |= bit << yi;
            yi += 1;
        }
    }
    (x, y)
}

struct Chunk {
    off: u64,
    size: usize,
    codec: u32,
    vstart: u64,
    vlen: usize,
}

pub struct Texture {
    pub w: usize,
    pub h: usize,
    pub fmt: u32,
    pub start: u64,
}

/// An RGBA image, rows top to bottom.
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

pub struct Pack {
    src: Source,
    chunks: Vec<Chunk>,
    cache: RefCell<HashMap<usize, Option<Rc<Vec<u8>>>>>,
    pub textures: Vec<Texture>,
}

fn bad<T>(msg: &str) -> radio_runtime::Result<T> {
    radio_runtime::error::bad(msg)
}

impl Pack {
    pub fn open(path: &Path) -> radio_runtime::Result<Pack> {
        let src = Source::open(path)?;
        let head = src.read_at(0, 0x18)?;
        if head.get(..4) != Some(b"RDS5") {
            return bad("not a TTDB texture pack (no RDS5 header)");
        }
        let n = u32_at(&head, 4)? as usize;
        let etpf = u32_at(&head, 0x10)? as u64 * 256;
        let table = src.read_at(0x18, n * 8)?;
        let mut ent = Vec::with_capacity(n);
        for i in 0..n {
            ent.push((u32_at(&table, 8 * i)? as u64, u32_at(&table, 8 * i + 4)? as u64));
        }
        // chunk: packed offset, packed length incl. padding, codec, unpacked offset and length
        let chunks = ent
            .windows(2)
            .map(|w| {
                let ((a, b), (a2, b2)) = (w[0], w[1]);
                let (off, end) = ((a & 0x3FF_FFFF) * 256, (a2 & 0x3FF_FFFF) * 256);
                let v = ((a >> 30) | (b & 0xF_FFFF) << 2) * 4096;
                let v2 = ((a2 >> 30) | (b2 & 0xF_FFFF) << 2) * 4096;
                Chunk {
                    off,
                    size: end.saturating_sub(off) as usize,
                    codec: ((a >> 24) & 0x3C) as u32,
                    vstart: v,
                    vlen: v2.saturating_sub(v) as usize,
                }
            })
            .collect();
        let h = src.read_at(etpf, 12)?;
        if h.get(..4) != Some(b"ETPF") {
            return bad("no ETPF texture index in the texture pack");
        }
        let count = u32_at(&h, 8)? as usize;
        let desc = src.read_at(etpf + 16, 16 * count)?;
        let mut textures = Vec::with_capacity(count);
        for i in 0..count {
            let w0 = u32_at(&desc, 16 * i)?;
            let w1 = u32_at(&desc, 16 * i + 4)?;
            let w2 = u32_at(&desc, 16 * i + 8)?;
            textures.push(Texture {
                w: (w0 & 0x3FFF) as usize + 1,
                h: ((w0 >> 14) & 0x3FFF) as usize + 1,
                fmt: w1 & 0xFFF,
                start: (w2 & 0x1F_FFFF) as u64 * 4096,
            });
        }
        Ok(Pack { src, chunks, cache: RefCell::new(HashMap::new()), textures })
    }

    /// Unpacked bytes of chunk i, or None if its codec isn't handled or it doesn't decode.
    fn chunk(&self, i: usize) -> radio_runtime::Result<Option<Rc<Vec<u8>>>> {
        if let Some(c) = self.cache.borrow().get(&i) {
            return Ok(c.clone());
        }
        let c = &self.chunks[i];
        let mut out = None;
        if matches!(c.codec, CODEC_ZLIB | CODEC_STORED | CODEC_BCPACK_BC7) {
            let data = self.src.read_at(c.off, c.size)?;
            crate::util::pace(data.len());
            out = match c.codec {
                CODEC_ZLIB => match inflate(&data, true, None) {
                    Some(z) => Some(z.data),
                    None => return bad(&format!("texture chunk {i} doesn't inflate")),
                },
                CODEC_STORED => Some(data),
                _ => match bcpack::decode_bc7(&data, c.vlen) {
                    Ok(b) => Some(b),
                    Err(e) => {
                        log(format!("chunk {i}: BCPack BC7 not decodable ({e})"));
                        None
                    }
                },
            };
            if let Some(o) = out.as_mut() {
                o.resize(c.vlen, 0);
            }
        }
        let out = out.map(Rc::new);
        let mut cache = self.cache.borrow_mut();
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(i, out.clone());
        Ok(out)
    }

    /// n bytes of the unpacked address space from the texture's start, or None.
    fn raw(&self, t: &Texture, n: usize) -> radio_runtime::Result<Option<Vec<u8>>> {
        let u = t.start;
        let first = self.chunks.partition_point(|c| c.vstart <= u);
        if first == 0 {
            return Ok(None);
        }
        let mut i = first - 1;
        let pos = (u - self.chunks[i].vstart) as usize;
        let mut out = Vec::with_capacity(pos + n);
        while out.len() < pos + n {
            if i >= self.chunks.len() {
                return Ok(None);
            }
            let Some(c) = self.chunk(i)? else {
                return Ok(None);
            };
            out.extend_from_slice(&c);
            i += 1;
        }
        Ok(Some(out[pos..pos + n].to_vec()))
    }

    /// Mip 0 of texture t, or None if its format or layout isn't handled.
    pub fn image(&self, t: &Texture) -> radio_runtime::Result<Option<Image>> {
        let (kind, bpe) = match t.fmt {
            0x310 | 0x311 | 0x319 => (Kind::Bc7, 16),
            0x268 | 0x269 => (Kind::Bc3, 16),
            0x238 | 0x239 => (Kind::Bc1, 8),
            _ => return Ok(None),
        };
        let (bw, bh) = (t.w / 4, t.h / 4);
        let n = bw * bh;
        // block storage index -> block position
        let place: Box<dyn Fn(usize) -> (usize, usize)> = match whole(bw, bh, bpe) {
            Some(pattern) => Box::new(move |k| bits(pattern, k)),
            None => {
                let (pattern, tw, th) = swizzle(bpe);
                if bw % tw != 0 || bh % th != 0 {
                    return Ok(None); // smaller than one 4 KB tile: layout not worked out yet
                }
                let tiles_x = bw / tw;
                Box::new(move |k| {
                    let (tile, inner) = (k / (tw * th), k % (tw * th));
                    let (x, y) = bits(pattern, inner);
                    ((tile % tiles_x) * tw + x, (tile / tiles_x) * th + y)
                })
            }
        };
        let Some(data) = self.raw(t, n * bpe)? else {
            return Ok(None);
        };
        // The image is the blocks' grid; a pixel outside it (a width not a multiple of 4) stays clear.
        let (w, h) = (t.w, t.h);
        let mut rgba = vec![0u8; bw * 4 * bh * 4 * 4];
        let stride = bw * 4 * 4;
        for (k, block) in data.chunks_exact(kind.block_bytes()).enumerate() {
            let (bx, by) = place(k);
            let px = kind.decode(block);
            for row in 0..4 {
                let o = (by * 4 + row) * stride + bx * 16;
                for col in 0..4 {
                    rgba[o + col * 4..o + col * 4 + 4].copy_from_slice(&px[row * 4 + col]);
                }
            }
        }
        Ok(Some(Image { w: bw * 4, h: bh * 4, rgba }).map(|im| crop(im, w, h)))
    }
}

/// The blocks cover a multiple of 4 pixels; numpy's reshape to (h, w) needs w and h to be that size
/// already, so other sizes don't occur in what's read. Kept for safety.
fn crop(im: Image, w: usize, h: usize) -> Image {
    if im.w == w && im.h == h {
        return im;
    }
    let (w, h) = (w.min(im.w), h.min(im.h));
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        rgba.extend_from_slice(&im.rgba[y * im.w * 4..y * im.w * 4 + w * 4]);
    }
    Image { w, h, rgba }
}
