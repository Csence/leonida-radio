//! Ogg Opus output (RFC 7845). The extraction writes its files with this too, so a file built at
//! play time is identical to the extracted one (and both match what the Python extraction's
//! oggopus.py wrote).
use crate::error::{bad, Result};

const SERIAL: u32 = 0x5241_4449;
const PACKETS_PER_PAGE: usize = 50;

fn crc_table() -> &'static [u32; 256] {
    use std::sync::OnceLock;
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, e) in t.iter_mut().enumerate() {
            let mut r = (i as u32) << 24;
            for _ in 0..8 {
                r = if r & 0x8000_0000 != 0 {
                    (r << 1) ^ 0x04C1_1DB7
                } else {
                    r << 1
                };
            }
            *e = r;
        }
        t
    })
}

/// Ogg's CRC-32: polynomial 0x04C11DB7, not reflected, initial value 0, no final xor.
pub fn crc(data: &[u8]) -> u32 {
    let t = crc_table();
    data.iter()
        .fold(0u32, |c, &b| (c << 8) ^ t[((c >> 24) as u8 ^ b) as usize])
}

/// Samples (at 48 kHz) in an Opus packet, from its TOC byte (oggopus.frame_samples).
pub fn frame_samples(p: &[u8]) -> Result<u64> {
    let Some(&toc) = p.first() else {
        return bad("empty Opus packet");
    };
    let cfg = toc >> 3;
    let fs: u64 = if cfg < 12 {
        [480, 960, 1920, 2880][(cfg & 3) as usize]
    } else if cfg < 16 {
        [480, 960][(cfg & 1) as usize]
    } else {
        [120, 240, 480, 960][(cfg & 3) as usize]
    };
    let n = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => match p.get(1) {
            Some(b) => (b & 0x3f) as u64,
            None => return bad("truncated Opus packet"),
        },
    };
    Ok(fs * n)
}

fn enc_len(n: usize, out: &mut Vec<u8>) {
    if n < 252 {
        out.push(n as u8);
    } else {
        let a = 252 + (n & 3);
        out.push(a as u8);
        out.push(((n - a) >> 2) as u8);
    }
}

fn dec_len(p: &[u8], i: usize) -> Result<(usize, usize)> {
    let Some(&a) = p.get(i) else {
        return bad("truncated Opus packet");
    };
    if a < 252 {
        return Ok((a as usize, i + 1));
    }
    let Some(&b) = p.get(i + 1) else {
        return bad("truncated Opus packet");
    };
    Ok((a as usize + 4 * b as usize, i + 2))
}

/// A standard Opus packet in self-delimited framing (RFC 6716 appendix B), for every stream of a
/// multistream packet but the last (oggopus.self_delimit).
pub fn self_delimit(p: &[u8], out: &mut Vec<u8>) -> Result<()> {
    let Some(&toc) = p.first() else {
        return bad("empty Opus packet");
    };
    match toc & 3 {
        0 => {
            out.push(toc);
            enc_len(p.len() - 1, out);
            out.extend_from_slice(&p[1..]);
        }
        1 => {
            out.push(toc);
            enc_len((p.len() - 1) / 2, out);
            out.extend_from_slice(&p[1..]);
        }
        2 => {
            let (n1, j) = dec_len(p, 1)?;
            let Some(last) = p.len().checked_sub(j + n1) else {
                return bad("malformed Opus packet");
            };
            out.extend_from_slice(&p[..j]);
            enc_len(last, out);
            out.extend_from_slice(&p[j..]);
        }
        _ => {
            let Some(&fc) = p.get(1) else {
                return bad("truncated Opus packet");
            };
            let (vbr, pad, m) = (fc & 0x80 != 0, fc & 0x40 != 0, (fc & 0x3f) as usize);
            let mut j = 2;
            let mut padlen = 0;
            if pad {
                loop {
                    let Some(&b) = p.get(j) else {
                        return bad("truncated Opus packet");
                    };
                    j += 1;
                    padlen += if b == 255 { 254 } else { b as usize };
                    if b != 255 {
                        break;
                    }
                }
            }
            let size = if vbr {
                let mut sum = 0;
                for _ in 0..m.saturating_sub(1) {
                    let (n, nj) = dec_len(p, j)?;
                    sum += n;
                    j = nj;
                }
                p.len().checked_sub(j + padlen + sum)
            } else if m == 0 {
                None
            } else {
                p.len().checked_sub(j + padlen).map(|n| n / m)
            };
            let Some(size) = size else {
                return bad("malformed Opus packet");
            };
            out.extend_from_slice(&p[..j]);
            enc_len(size, out);
            out.extend_from_slice(&p[j..]);
        }
    }
    Ok(())
}

/// oggopus.OggOpusWriter, writing into memory.
pub struct Writer {
    out: Vec<u8>,
    seq: u32,
    pending: Vec<Vec<u8>>,
    granule: u64,
}

impl Writer {
    /// `family` 0: mono or stereo. Otherwise a multistream with `streams`, `coupled` and `mapping`.
    pub fn new(
        channels: u8,
        streams: u8,
        coupled: u8,
        mapping: &[u8],
        family: u8,
    ) -> Result<Writer> {
        let mut w = Writer {
            out: Vec::new(),
            seq: 0,
            pending: Vec::new(),
            granule: 0,
        };
        let mut head = b"OpusHead".to_vec();
        head.push(1); // version
        head.push(channels);
        head.extend_from_slice(&0u16.to_le_bytes()); // pre-skip
        head.extend_from_slice(&48000u32.to_le_bytes());
        head.extend_from_slice(&0i16.to_le_bytes()); // output gain
        head.push(family);
        if family != 0 {
            head.push(streams);
            head.push(coupled);
            head.extend_from_slice(mapping);
        }
        w.page(&[head], 0, 0x02)?;
        let mut tags = b"OpusTags".to_vec();
        tags.extend_from_slice(&7u32.to_le_bytes());
        tags.extend_from_slice(b"awc2ogg");
        tags.extend_from_slice(&0u32.to_le_bytes());
        w.page(&[tags], 0, 0)?;
        Ok(w)
    }

    fn page(&mut self, packets: &[Vec<u8>], granule: u64, flags: u8) -> Result<()> {
        let mut lacing = Vec::new();
        for pk in packets {
            lacing.extend(std::iter::repeat_n(0xffu8, pk.len() / 255));
            lacing.push((pk.len() % 255) as u8);
        }
        if lacing.len() > 255 {
            return bad("an Ogg page would need more than 255 segments");
        }
        let start = self.out.len();
        self.out.extend_from_slice(b"OggS");
        self.out.push(0);
        self.out.push(flags);
        self.out.extend_from_slice(&granule.to_le_bytes());
        self.out.extend_from_slice(&SERIAL.to_le_bytes());
        self.out.extend_from_slice(&self.seq.to_le_bytes());
        self.out.extend_from_slice(&[0; 4]); // CRC, filled in below
        self.out.push(lacing.len() as u8);
        self.out.extend_from_slice(&lacing);
        for pk in packets {
            self.out.extend_from_slice(pk);
        }
        let c = crc(&self.out[start..]);
        self.out[start + 22..start + 26].copy_from_slice(&c.to_le_bytes());
        self.seq += 1;
        Ok(())
    }

    pub fn add(&mut self, packet: Vec<u8>, samples: u64) -> Result<()> {
        self.pending.push(packet);
        self.granule += samples;
        if self.pending.len() >= PACKETS_PER_PAGE {
            let pending = std::mem::take(&mut self.pending);
            self.page(&pending, self.granule, 0)?;
        }
        Ok(())
    }

    /// The last page (always written, even when empty) and the finished file.
    pub fn finish(mut self) -> Result<Vec<u8>> {
        let pending = std::mem::take(&mut self.pending);
        self.page(&pending, self.granule, 0x04)?;
        Ok(self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_matches_ogg_reference() {
        // CRC-32/MPEG-2 without the initial 0xFFFFFFFF and final xor, as Ogg uses it.
        assert_eq!(crc(b""), 0);
        assert_eq!(crc(b"123456789"), 0x89A1_897F);
    }

    #[test]
    fn frame_sizes() {
        assert_eq!(frame_samples(&[0xFC]).unwrap(), 960); // CELT FB 20 ms
        assert_eq!(frame_samples(&[0xFD, 0]).unwrap(), 1920); // two frames
        assert_eq!(frame_samples(&[0x03, 0x03]).unwrap(), 480 * 3); // SILK NB 10 ms, code 3, 3 frames
    }

    #[test]
    fn self_delimit_code0() {
        let mut out = Vec::new();
        self_delimit(&[0xFC, 1, 2, 3], &mut out).unwrap();
        assert_eq!(out, vec![0xFC, 3, 1, 2, 3]);
    }
}
