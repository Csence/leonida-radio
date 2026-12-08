//! A minimal PNG writer for 8-bit RGBA images (what Pillow's Image.save wrote for the logos). Each
//! row gets the filter with the smallest sum of absolute differences, as libpng chooses.
use super::ttdb::Image;
use flate2::write::ZlibEncoder;
use flate2::{Compression, Crc};
use std::io::Write;

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut crc = Crc::new();
    crc.update(kind);
    crc.update(data);
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc.sum().to_be_bytes());
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (a as i16, b as i16, c as i16);
    let p = ia + ib - ic;
    let (pa, pb, pc) = ((p - ia).abs(), (p - ib).abs(), (p - ic).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// The filtered scanlines: a filter byte, then the row.
fn filter(im: &Image) -> Vec<u8> {
    const BPP: usize = 4;
    let stride = im.w * BPP;
    let zero = vec![0u8; stride];
    let mut out = Vec::with_capacity((stride + 1) * im.h);
    let mut cand = vec![0u8; stride];
    let mut best = vec![0u8; stride];
    for y in 0..im.h {
        let row = &im.rgba[y * stride..(y + 1) * stride];
        let up = if y > 0 { &im.rgba[(y - 1) * stride..y * stride] } else { &zero[..] };
        let mut best_kind = 0u8;
        let mut best_sum = u64::MAX;
        for kind in 0..5u8 {
            for i in 0..stride {
                let a = if i >= BPP { row[i - BPP] } else { 0 };
                let b = up[i];
                let c = if i >= BPP { up[i - BPP] } else { 0 };
                cand[i] = row[i].wrapping_sub(match kind {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((a as u16 + b as u16) / 2) as u8,
                    _ => paeth(a, b, c),
                });
            }
            let sum: u64 = cand.iter().map(|&v| (v as i8).unsigned_abs() as u64).sum();
            if sum < best_sum {
                best_sum = sum;
                best_kind = kind;
                best.copy_from_slice(&cand);
            }
        }
        out.push(best_kind);
        out.extend_from_slice(&best);
    }
    out
}

pub fn encode(im: &Image) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(im.w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(im.h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit, RGBA, deflate, adaptive filtering, no interlace
    chunk(&mut out, b"IHDR", &ihdr);
    let mut z = ZlibEncoder::new(Vec::new(), Compression::new(6));
    z.write_all(&filter(im)).unwrap();
    chunk(&mut out, b"IDAT", &z.finish().unwrap());
    chunk(&mut out, b"IEND", &[]);
    out
}
