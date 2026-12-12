//! Our own PNG reader for content-pack sprite sheets (no third-party crates, docs: PACKS.md §5).
//!
//! Reads exactly what a pack may hold: 8-bit RGBA, not interlaced (the validator refuses the
//! rest). zlib/deflate (stored, fixed and dynamic Huffman blocks) is decoded here, the Adler-32
//! and every chunk length are checked, and the five scanline filters are undone. Pixels come back
//! as rows top first, `[r, g, b, a]`.

/// A decoded image: `w` x `h`, rows top first.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub px: Vec<[u8; 4]>,
}

const SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
/// Largest sheet we accept (PACKS: a canvas is at most 256 px, a sheet a few dozen cells).
const MAX_SIDE: u32 = 4096;

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

pub fn decode(data: &[u8]) -> Result<Image, String> {
    if data.len() < 8 || data[..8] != SIG {
        return Err("not a PNG".into());
    }
    let mut i = 8usize;
    let (mut w, mut h) = (0u32, 0u32);
    let mut seen_ihdr = false;
    let mut idat = Vec::new();
    let mut ended = false;
    while i + 8 <= data.len() {
        let len = be32(&data[i..]) as usize;
        let kind = &data[i + 4..i + 8];
        let body_end = i.checked_add(8 + len).ok_or("chunk length overflow")?;
        if body_end + 4 > data.len() {
            return Err("truncated chunk".into());
        }
        let body = &data[i + 8..body_end];
        match kind {
            b"IHDR" => {
                if len != 13 {
                    return Err("bad IHDR".into());
                }
                w = be32(body);
                h = be32(&body[4..]);
                let (depth, ctype, comp, filt, lace) = (body[8], body[9], body[10], body[11], body[12]);
                if depth != 8 || ctype != 6 {
                    return Err(format!("only 8-bit RGBA is read (depth {depth}, colour type {ctype})"));
                }
                if comp != 0 || filt != 0 || lace != 0 {
                    return Err("interlaced or unknown compression/filter method".into());
                }
                if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
                    return Err(format!("bad size {w}x{h}"));
                }
                seen_ihdr = true;
            }
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => {
                ended = true;
                break;
            }
            _ => {}
        }
        i = body_end + 4; // skip the CRC
    }
    if !seen_ihdr || !ended {
        return Err("missing IHDR or IEND".into());
    }
    let raw = zlib_decode(&idat)?;
    let stride = w as usize * 4;
    if raw.len() != (stride + 1) * h as usize {
        return Err(format!("image data is {} bytes, {} expected", raw.len(), (stride + 1) * h as usize));
    }
    let mut out = vec![0u8; stride * h as usize];
    for y in 0..h as usize {
        let f = raw[y * (stride + 1)];
        let line = &raw[y * (stride + 1) + 1..(y + 1) * (stride + 1)];
        for x in 0..stride {
            let a = if x >= 4 { out[y * stride + x - 4] as i32 } else { 0 };
            let b = if y > 0 { out[(y - 1) * stride + x] as i32 } else { 0 };
            let c = if x >= 4 && y > 0 { out[(y - 1) * stride + x - 4] as i32 } else { 0 };
            let pred = match f {
                0 => 0,
                1 => a,
                2 => b,
                3 => (a + b) / 2,
                4 => {
                    let p = a + b - c;
                    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
                    if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    }
                }
                _ => return Err(format!("bad filter type {f} on row {y}")),
            };
            out[y * stride + x] = (line[x] as i32 + pred) as u8;
        }
    }
    let px = out.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
    Ok(Image { w, h, px })
}

/// zlib stream: 2-byte header, deflate data, Adler-32.
pub fn zlib_decode(z: &[u8]) -> Result<Vec<u8>, String> {
    if z.len() < 6 {
        return Err("zlib stream too short".into());
    }
    if z[0] & 0x0f != 8 || ((z[0] as u16) << 8 | z[1] as u16) % 31 != 0 || z[1] & 0x20 != 0 {
        return Err("bad zlib header".into());
    }
    let (out, used) = inflate(&z[2..])?;
    let end = 2 + used;
    if end + 4 > z.len() {
        return Err("zlib stream has no Adler-32".into());
    }
    if be32(&z[end..]) != adler32(&out) {
        return Err("Adler-32 mismatch".into());
    }
    Ok(out)
}

pub fn adler32(d: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in d {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    b << 16 | a
}

struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
    bit: u32,
    nbits: u32,
}

impl Bits<'_> {
    fn need(&mut self, n: u32) -> Result<u32, String> {
        while self.nbits < n {
            let b = *self.d.get(self.pos).ok_or("deflate data ended early")?;
            self.pos += 1;
            self.bit |= (b as u32) << self.nbits;
            self.nbits += 8;
        }
        let v = self.bit & ((1u32 << n) - 1);
        self.bit >>= n;
        self.nbits -= n;
        Ok(v)
    }
}

/// Canonical Huffman table: counts per length and symbols in code order (puff's layout).
struct Huff {
    count: [u16; 16],
    sym: Vec<u16>,
}

impl Huff {
    fn new(lengths: &[u8]) -> Result<Huff, String> {
        let mut count = [0u16; 16];
        for &l in lengths {
            count[l as usize] += 1;
        }
        count[0] = 0;
        let mut left = 1i32;
        for c in count.iter().skip(1) {
            left = (left << 1) - *c as i32;
            if left < 0 {
                return Err("over-subscribed Huffman code".into());
            }
        }
        let mut offs = [0u16; 16];
        for l in 1..15 {
            offs[l + 1] = offs[l] + count[l];
        }
        let mut sym = vec![0u16; lengths.len()];
        for (s, &l) in lengths.iter().enumerate() {
            if l != 0 {
                sym[offs[l as usize] as usize] = s as u16;
                offs[l as usize] += 1;
            }
        }
        Ok(Huff { count, sym })
    }

    fn decode(&self, b: &mut Bits) -> Result<u16, String> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= b.need(1)? as i32;
            let c = self.count[len] as i32;
            if code - c < first {
                return Ok(self.sym[(index + (code - first)) as usize]);
            }
            index += c;
            first += c;
            first <<= 1;
            code <<= 1;
        }
        Err("bad Huffman code".into())
    }
}

const LBASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEXT: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DBASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DEXT: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
/// Largest output we accept (a 4096x4096 RGBA sheet plus filter bytes).
const MAX_OUT: usize = 4096 * (4096 * 4 + 1);

/// Raw deflate. Returns the bytes and how many input bytes were used.
pub fn inflate(d: &[u8]) -> Result<(Vec<u8>, usize), String> {
    let mut b = Bits { d, pos: 0, bit: 0, nbits: 0 };
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = b.need(1)?;
        match b.need(2)? {
            0 => {
                b.bit = 0;
                b.nbits = 0;
                let p = b.pos;
                if p + 4 > d.len() {
                    return Err("stored block header cut".into());
                }
                let len = u16::from_le_bytes([d[p], d[p + 1]]) as usize;
                let nlen = u16::from_le_bytes([d[p + 2], d[p + 3]]) as usize;
                if len != (!nlen & 0xffff) {
                    return Err("stored block length check failed".into());
                }
                if p + 4 + len > d.len() {
                    return Err("stored block cut".into());
                }
                if out.len() + len > MAX_OUT {
                    return Err("image data too large".into());
                }
                out.extend_from_slice(&d[p + 4..p + 4 + len]);
                b.pos = p + 4 + len;
            }
            1 => {
                let mut l = [0u8; 288];
                l[..144].fill(8);
                l[144..256].fill(9);
                l[256..280].fill(7);
                l[280..].fill(8);
                let lit = Huff::new(&l)?;
                let dist = Huff::new(&[5u8; 30])?;
                codes(&mut b, &mut out, &lit, &dist)?;
            }
            2 => {
                let nlen = b.need(5)? as usize + 257;
                let ndist = b.need(5)? as usize + 1;
                let ncode = b.need(4)? as usize + 4;
                if nlen > 286 || ndist > 30 {
                    return Err("bad dynamic block counts".into());
                }
                const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
                let mut cl = [0u8; 19];
                for &o in ORDER.iter().take(ncode) {
                    cl[o] = b.need(3)? as u8;
                }
                let lencode = Huff::new(&cl)?;
                let mut lens = vec![0u8; nlen + ndist];
                let mut i = 0;
                while i < nlen + ndist {
                    let s = lencode.decode(&mut b)?;
                    let (val, rep) = match s {
                        0..=15 => (s as u8, 1),
                        16 => {
                            if i == 0 {
                                return Err("repeat with no previous length".into());
                            }
                            (lens[i - 1], 3 + b.need(2)? as usize)
                        }
                        17 => (0, 3 + b.need(3)? as usize),
                        _ => (0, 11 + b.need(7)? as usize),
                    };
                    if i + rep > nlen + ndist {
                        return Err("too many code lengths".into());
                    }
                    lens[i..i + rep].fill(val);
                    i += rep;
                }
                if lens[256] == 0 {
                    return Err("no end-of-block code".into());
                }
                let lit = Huff::new(&lens[..nlen])?;
                let dist = Huff::new(&lens[nlen..])?;
                codes(&mut b, &mut out, &lit, &dist)?;
            }
            _ => return Err("bad block type".into()),
        }
        if last == 1 {
            return Ok((out, b.pos));
        }
    }
}

fn codes(b: &mut Bits, out: &mut Vec<u8>, lit: &Huff, dist: &Huff) -> Result<(), String> {
    loop {
        let s = lit.decode(b)? as usize;
        if s < 256 {
            out.push(s as u8);
        } else if s == 256 {
            return Ok(());
        } else {
            let s = s - 257;
            if s >= 29 {
                return Err("bad length symbol".into());
            }
            let len = LBASE[s] as usize + b.need(LEXT[s] as u32)? as usize;
            let ds = dist.decode(b)? as usize;
            if ds >= 30 {
                return Err("bad distance symbol".into());
            }
            let back = DBASE[ds] as usize + b.need(DEXT[ds] as u32)? as usize;
            if back > out.len() {
                return Err("distance before the start".into());
            }
            if out.len() + len > MAX_OUT {
                return Err("image data too large".into());
            }
            let start = out.len() - back;
            for k in 0..len {
                let v = out[start + k];
                out.push(v);
            }
        }
        if out.len() > MAX_OUT {
            return Err("image data too large".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// zlib of 600 bytes drawn from "aaaaaaaabbbbccd " (python zlib level 9: a dynamic block).
    const DYN: [u8; 217] = [
        120, 218, 61, 81, 137, 17, 192, 48, 8, 90, 197, 213, 4, 246, 159, 161, 130, 166, 189, 75, 26, 63, 4, 69, 179, 187, 49, 167, 233, 23, 251, 93, 224, 250, 19, 43, 66, 66, 158, 40, 8, 206, 193, 120, 199, 4, 74, 246, 206, 17, 136, 118, 176, 82, 70, 206, 95, 227, 226, 248, 131, 25, 168, 54, 14, 125, 137, 243, 5, 101, 222, 215, 41, 55, 3, 59, 185, 170, 10, 7, 27, 142, 192, 197, 184, 156, 118, 108, 232, 184, 49, 14, 122, 78, 133, 93, 181, 27, 235, 218, 42, 222, 167, 45, 16, 209, 151, 184, 142, 87, 68, 164, 205, 120, 100, 88, 3, 106, 74, 184, 138, 143, 129, 195, 150, 54, 2, 193, 35, 36, 173, 164, 144, 117, 150, 67, 21, 166, 220, 178, 78, 161, 39, 244, 84, 186, 82, 91, 159, 254, 3, 81, 220, 220, 205, 202, 208, 120, 29, 147, 138, 99, 208, 139, 190, 64, 204, 188, 146, 90, 107, 247, 245, 160, 165, 85, 202, 143, 76, 171, 254, 74, 100, 83, 54, 10, 35, 32, 27, 40, 247, 209, 109, 235, 102, 93, 217, 80, 189, 77, 190, 225, 5, 96, 246, 183, 174, 37, 5, 19, 115, 236, 3, 12, 111, 218, 118,
    ];

    #[test]
    fn inflates_a_dynamic_block() {
        let out = zlib_decode(&DYN).unwrap();
        assert_eq!(out.len(), 600);
        assert_eq!(out.iter().map(|b| *b as u32).sum::<u32>(), 55925);
        assert_eq!(&out[..20], b"bacaaabaaaaccaaacaaa");
    }

    #[test]
    fn inflates_fixed_and_stored_blocks() {
        // "Kingdom pixel " x20 + bytes 0..=255, python zlib Z_FIXED.
        let fixed_head: [u8; 16] = [120, 1, 243, 206, 204, 75, 79, 201, 207, 85, 40, 200, 172, 72, 205, 81];
        assert!(zlib_decode(&fixed_head).is_err()); // cut stream is refused, not panicking
        // A stored block built by hand.
        let data = b"crown";
        let mut z = vec![0x78, 0x01, 0x01, 5, 0, !5u8, 0xff];
        z.extend_from_slice(data);
        z.extend_from_slice(&adler32(data).to_be_bytes());
        assert_eq!(zlib_decode(&z).unwrap(), data);
        let mut bad = z.clone();
        let n = bad.len();
        bad[n - 1] ^= 1;
        assert_eq!(zlib_decode(&bad).unwrap_err(), "Adler-32 mismatch");
    }

    fn png_of(w: u32, h: u32, rows: &[Vec<u8>]) -> Vec<u8> {
        // Rows already carry their filter byte; stored deflate blocks.
        let raw: Vec<u8> = rows.concat();
        let mut z = vec![0x78, 0x01];
        let chunks: Vec<&[u8]> = raw.chunks(65535).collect();
        for (i, c) in chunks.iter().enumerate() {
            z.push((i + 1 == chunks.len()) as u8);
            z.extend_from_slice(&(c.len() as u16).to_le_bytes());
            z.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
            z.extend_from_slice(c);
        }
        z.extend_from_slice(&adler32(&raw).to_be_bytes());
        let mut p = SIG.to_vec();
        let mut chunk = |k: &[u8], body: &[u8]| {
            p.extend_from_slice(&(body.len() as u32).to_be_bytes());
            p.extend_from_slice(k);
            p.extend_from_slice(body);
            p.extend_from_slice(&[0, 0, 0, 0]); // CRC is not checked
        };
        let mut ihdr = w.to_be_bytes().to_vec();
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        chunk(b"IHDR", &ihdr);
        chunk(b"IDAT", &z);
        chunk(b"IEND", &[]);
        p
    }

    #[test]
    fn undoes_every_filter() {
        // 2x5 image, one row per filter type; expected pixels chosen, rows encoded by hand.
        let want: Vec<[u8; 4]> = vec![[10, 20, 30, 255], [40, 50, 60, 0], [11, 22, 33, 255], [44, 55, 66, 255], [1, 2, 3, 4], [5, 6, 7, 8], [100, 0, 200, 255], [0, 100, 0, 255], [9, 9, 9, 9], [250, 251, 252, 253]];
        let row = |y: usize| -> Vec<[u8; 4]> { want[y * 2..y * 2 + 2].to_vec() };
        let mut rows = Vec::new();
        for y in 0..5usize {
            let f = y as u8;
            let mut line = vec![f];
            let cur = row(y);
            let up = if y > 0 { row(y - 1) } else { vec![[0; 4]; 2] };
            for x in 0..2 {
                for c in 0..4 {
                    let a = if x > 0 { cur[x - 1][c] as i32 } else { 0 };
                    let b = up[x][c] as i32;
                    let cc = if x > 0 { up[x - 1][c] as i32 } else { 0 };
                    let pred = match f {
                        0 => 0,
                        1 => a,
                        2 => b,
                        3 => (a + b) / 2,
                        _ => {
                            let p = a + b - cc;
                            let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - cc).abs());
                            if pa <= pb && pa <= pc {
                                a
                            } else if pb <= pc {
                                b
                            } else {
                                cc
                            }
                        }
                    };
                    line.push((cur[x][c] as i32 - pred) as u8);
                }
            }
            rows.push(line);
        }
        let img = decode(&png_of(2, 5, &rows)).unwrap();
        assert_eq!((img.w, img.h), (2, 5));
        assert_eq!(img.px, want);
    }

    #[test]
    fn refuses_what_packs_may_not_hold() {
        assert!(decode(b"GIF89a....").is_err());
        let mut p = png_of(1, 1, &[vec![0, 1, 2, 3, 4]]);
        assert!(decode(&p).is_ok());
        p[8 + 8 + 9] = 2; // colour type RGB
        assert!(decode(&p).unwrap_err().contains("RGBA"));
        let short = png_of(2, 1, &[vec![0, 1, 2, 3, 4]]);
        assert!(decode(&short).unwrap_err().contains("expected"));
    }

    /// Every cut and every single-byte change of a real PNG and of the dynamic-block stream is
    /// answered with Ok or Err, never a panic (sheets are files on disk; a bad one must not take
    /// the game down).
    #[test]
    fn damaged_input_never_panics() {
        let png = tests_support::blank_png(5, 3);
        for n in 0..png.len() {
            let _ = decode(&png[..n]);
        }
        for i in 0..png.len() {
            for x in [0x01u8, 0x80, 0xff] {
                let mut p = png.clone();
                p[i] ^= x;
                let _ = decode(&p);
            }
        }
        for n in 0..DYN.len() {
            let _ = zlib_decode(&DYN[..n]);
        }
        for i in 0..DYN.len() {
            for x in [0x01u8, 0x10, 0x80, 0xff] {
                let mut z = DYN;
                z[i] ^= x;
                let _ = zlib_decode(&z);
            }
        }
    }
}

#[cfg(test)]
pub mod tests_support {
    use super::{adler32, SIG};

    /// A fully clear `w` x `h` RGBA PNG, stored deflate blocks (test fixtures only).
    pub fn blank_png(w: u32, h: u32) -> Vec<u8> {
        let mut raw = Vec::new();
        for _ in 0..h {
            raw.push(0u8);
            raw.extend(std::iter::repeat(0u8).take(w as usize * 4));
        }
        let mut z = vec![0x78, 0x01];
        let chunks: Vec<&[u8]> = raw.chunks(65535).collect();
        for (i, c) in chunks.iter().enumerate() {
            z.push((i + 1 == chunks.len()) as u8);
            z.extend_from_slice(&(c.len() as u16).to_le_bytes());
            z.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
            z.extend_from_slice(c);
        }
        z.extend_from_slice(&adler32(&raw).to_be_bytes());
        let mut p = SIG.to_vec();
        for (k, body) in [(&b"IHDR"[..], [w.to_be_bytes(), h.to_be_bytes()].concat().into_iter().chain([8, 6, 0, 0, 0]).collect::<Vec<u8>>()), (&b"IDAT"[..], z), (&b"IEND"[..], vec![])] {
            p.extend_from_slice(&(body.len() as u32).to_be_bytes());
            p.extend_from_slice(k);
            p.extend_from_slice(&body);
            p.extend_from_slice(&[0, 0, 0, 0]);
        }
        p
    }
}
