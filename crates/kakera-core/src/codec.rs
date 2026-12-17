//! Per-tile image codecs. Every tile is decodable on its own, so a lost
//! fragment only leaves a hole and can be re-requested.
//!
//! * `Dct16`: 16x16 tile, YCbCr 4:2:0, 8x8 DCT, JPEG luminance/chrominance
//!   quantisation tables scaled by quality, Exp-Golomb entropy coding.
//! * `Raw8`:  8x8 tile, RGB332 (1 byte / pixel, 64 bytes / tile). No compression.
//! * `Analog`: 16x16 tile scanned as Y (256) + Cb (64) + Cr (64) samples. The samples are
//!   not sent as bits but as FM-modulated analogue levels (see `analog.rs`); no error correction.

use image::{Rgb, RgbImage};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Codec {
    Dct16 = 0,
    Raw8 = 1,
    Analog = 2,
}

impl Codec {
    pub fn tile_size(self) -> u32 {
        match self {
            Codec::Dct16 | Codec::Analog => 16,
            Codec::Raw8 => 8,
        }
    }
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Codec::Dct16),
            1 => Some(Codec::Raw8),
            2 => Some(Codec::Analog),
            _ => None,
        }
    }
}

pub fn tiles_x(w: u32, c: Codec) -> u32 {
    w.div_ceil(c.tile_size())
}
pub fn tiles_y(h: u32, c: Codec) -> u32 {
    h.div_ceil(c.tile_size())
}
pub fn tile_count(w: u32, h: u32, c: Codec) -> u32 {
    tiles_x(w, c) * tiles_y(h, c)
}

// ---------------------------------------------------------------- bit io
pub struct BitWriter {
    pub buf: Vec<u8>,
    acc: u32,
    n: u32,
}
impl BitWriter {
    pub fn new() -> Self {
        Self { buf: Vec::new(), acc: 0, n: 0 }
    }
    pub fn put(&mut self, bits: u32, count: u32) {
        for i in (0..count).rev() {
            self.acc = (self.acc << 1) | ((bits >> i) & 1);
            self.n += 1;
            if self.n == 8 {
                self.buf.push(self.acc as u8);
                self.acc = 0;
                self.n = 0;
            }
        }
    }
    /// Unsigned Exp-Golomb.
    pub fn ue(&mut self, v: u32) {
        let x = v + 1;
        let len = 32 - x.leading_zeros();
        self.put(0, len - 1);
        self.put(x, len);
    }
    pub fn se(&mut self, v: i32) {
        let u = if v > 0 { (2 * v - 1) as u32 } else { (-2 * v) as u32 };
        self.ue(u);
    }
    pub fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.put(0, 8 - self.n);
        }
        self.buf
    }
}
pub struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
}
impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    pub fn bit(&mut self) -> Option<u32> {
        let b = *self.data.get(self.pos / 8)?;
        let v = (b >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Some(v as u32)
    }
    pub fn get(&mut self, count: u32) -> Option<u32> {
        let mut v = 0;
        for _ in 0..count {
            v = (v << 1) | self.bit()?;
        }
        Some(v)
    }
    pub fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 24 {
                return None;
            }
        }
        let rest = self.get(zeros)?;
        Some(((1 << zeros) | rest) - 1)
    }
    pub fn se(&mut self) -> Option<i32> {
        let u = self.ue()? as i32;
        Some(if u & 1 == 1 { (u + 1) / 2 } else { -(u / 2) })
    }
}

// ---------------------------------------------------------------- DCT
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27,
    20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58,
    59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
const Q_LUMA: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69,
    56, 14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104,
    113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];
const Q_CHROMA: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

fn qtable(base: &[u16; 64], quality: u8) -> [f32; 64] {
    let q = quality.clamp(1, 100) as u32;
    let s = if q < 50 { 5000 / q } else { 200 - 2 * q };
    let mut t = [0f32; 64];
    for i in 0..64 {
        t[i] = ((base[i] as u32 * s + 50) / 100).clamp(1, 255) as f32;
    }
    t
}

fn dct_basis() -> [[f32; 8]; 8] {
    let mut c = [[0f32; 8]; 8];
    for (u, row) in c.iter_mut().enumerate() {
        let a = if u == 0 { (1.0f32 / 8.0).sqrt() } else { (2.0f32 / 8.0).sqrt() };
        for (x, v) in row.iter_mut().enumerate() {
            *v = a * (((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI) / 16.0).cos();
        }
    }
    c
}

fn fdct(b: &[f32; 64], c: &[[f32; 8]; 8]) -> [f32; 64] {
    let mut tmp = [0f32; 64];
    let mut out = [0f32; 64];
    for y in 0..8 {
        for u in 0..8 {
            tmp[y * 8 + u] = (0..8).map(|x| c[u][x] * b[y * 8 + x]).sum();
        }
    }
    for v in 0..8 {
        for u in 0..8 {
            out[v * 8 + u] = (0..8).map(|y| c[v][y] * tmp[y * 8 + u]).sum();
        }
    }
    out
}
fn idct(f: &[f32; 64], c: &[[f32; 8]; 8]) -> [f32; 64] {
    let mut tmp = [0f32; 64];
    let mut out = [0f32; 64];
    for v in 0..8 {
        for x in 0..8 {
            tmp[v * 8 + x] = (0..8).map(|u| c[u][x] * f[v * 8 + u]).sum();
        }
    }
    for y in 0..8 {
        for x in 0..8 {
            out[y * 8 + x] = (0..8).map(|v| c[v][y] * tmp[v * 8 + x]).sum();
        }
    }
    out
}

pub(crate) fn get_px(img: &RgbImage, x: u32, y: u32) -> [f32; 3] {
    let p = img.get_pixel(x.min(img.width() - 1), y.min(img.height() - 1));
    [p[0] as f32, p[1] as f32, p[2] as f32]
}
pub(crate) fn rgb_to_ycc(p: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = p;
    [
        0.299 * r + 0.587 * g + 0.114 * b,
        -0.168_736 * r - 0.331_264 * g + 0.5 * b + 128.0,
        0.5 * r - 0.418_688 * g - 0.081_312 * b + 128.0,
    ]
}
pub(crate) fn ycc_to_rgb(y: f32, cb: f32, cr: f32) -> [u8; 3] {
    let cb = cb - 128.0;
    let cr = cr - 128.0;
    [
        (y + 1.402 * cr).round().clamp(0.0, 255.0) as u8,
        (y - 0.344_136 * cb - 0.714_136 * cr).round().clamp(0.0, 255.0) as u8,
        (y + 1.772 * cb).round().clamp(0.0, 255.0) as u8,
    ]
}

/// Extract the six 8x8 blocks (Y0..Y3, Cb, Cr) of a 16x16 tile, level shifted.
fn tile_blocks(img: &RgbImage, tx: u32, ty: u32) -> [[f32; 64]; 6] {
    let mut blocks = [[0f32; 64]; 6];
    let mut cb = [0f32; 256];
    let mut cr = [0f32; 256];
    for y in 0..16 {
        for x in 0..16 {
            let ycc = rgb_to_ycc(get_px(img, tx * 16 + x, ty * 16 + y));
            let bi = ((y / 8) * 2 + x / 8) as usize;
            blocks[bi][((y % 8) * 8 + x % 8) as usize] = ycc[0] - 128.0;
            cb[(y * 16 + x) as usize] = ycc[1];
            cr[(y * 16 + x) as usize] = ycc[2];
        }
    }
    for y in 0..8 {
        for x in 0..8 {
            let avg = |p: &[f32; 256]| {
                (p[(2 * y) * 16 + 2 * x]
                    + p[(2 * y) * 16 + 2 * x + 1]
                    + p[(2 * y + 1) * 16 + 2 * x]
                    + p[(2 * y + 1) * 16 + 2 * x + 1])
                    / 4.0
            };
            blocks[4][y * 8 + x] = avg(&cb) - 128.0;
            blocks[5][y * 8 + x] = avg(&cr) - 128.0;
        }
    }
    blocks
}

fn encode_dct(img: &RgbImage, tx: u32, ty: u32, quality: u8) -> Vec<u8> {
    let c = dct_basis();
    let ql = qtable(&Q_LUMA, quality);
    let qc = qtable(&Q_CHROMA, quality);
    let blocks = tile_blocks(img, tx, ty);
    let mut w = BitWriter::new();
    w.put(quality as u32, 7);
    let mut prev_dc = [0i32; 3];
    for (bi, b) in blocks.iter().enumerate() {
        let comp = if bi < 4 { 0 } else { bi - 3 };
        let q = if bi < 4 { &ql } else { &qc };
        let f = fdct(b, &c);
        let mut z = [0i32; 64];
        for i in 0..64 {
            z[i] = (f[ZIGZAG[i]] / q[ZIGZAG[i]]).round() as i32;
        }
        w.se(z[0] - prev_dc[comp]);
        prev_dc[comp] = z[0];
        let nz: Vec<usize> = (1..64).filter(|&i| z[i] != 0).collect();
        w.ue(nz.len() as u32);
        let mut last = 0;
        for &i in &nz {
            w.ue((i - last - 1) as u32);
            w.se(z[i]);
            last = i;
        }
    }
    w.finish()
}

fn decode_dct(data: &[u8], img: &mut RgbImage, tx: u32, ty: u32) -> Option<()> {
    let c = dct_basis();
    let mut r = BitReader::new(data);
    let quality = r.get(7)? as u8;
    let ql = qtable(&Q_LUMA, quality);
    let qc = qtable(&Q_CHROMA, quality);
    let mut prev_dc = [0i32; 3];
    let mut pix = [[0f32; 64]; 6];
    for bi in 0..6 {
        let comp = if bi < 4 { 0 } else { bi - 3 };
        let q = if bi < 4 { &ql } else { &qc };
        let mut z = [0i32; 64];
        z[0] = prev_dc[comp] + r.se()?;
        prev_dc[comp] = z[0];
        let n = r.ue()? as usize;
        let mut pos = 0;
        for _ in 0..n {
            pos += r.ue()? as usize + 1;
            if pos > 63 {
                return None;
            }
            z[pos] = r.se()?;
        }
        let mut f = [0f32; 64];
        for i in 0..64 {
            f[ZIGZAG[i]] = z[i] as f32 * q[ZIGZAG[i]];
        }
        pix[bi] = idct(&f, &c);
    }
    for y in 0..16u32 {
        for x in 0..16u32 {
            let (px, py) = (tx * 16 + x, ty * 16 + y);
            if px >= img.width() || py >= img.height() {
                continue;
            }
            let bi = ((y / 8) * 2 + x / 8) as usize;
            let yy = pix[bi][((y % 8) * 8 + x % 8) as usize] + 128.0;
            let ci = ((y / 2) * 8 + x / 2) as usize;
            let rgb = ycc_to_rgb(yy, pix[4][ci] + 128.0, pix[5][ci] + 128.0);
            img.put_pixel(px, py, Rgb(rgb));
        }
    }
    Some(())
}

/// Encode tile `index` so that it fits in `max_bytes`; quality is lowered if needed.
pub fn encode_tile(img: &RgbImage, codec: Codec, index: u32, quality: u8, max_bytes: usize) -> Vec<u8> {
    let tx = index % tiles_x(img.width(), codec);
    let ty = index / tiles_x(img.width(), codec);
    match codec {
        Codec::Dct16 => {
            let mut q = quality.clamp(1, 100);
            loop {
                let d = encode_dct(img, tx, ty, q);
                if d.len() <= max_bytes || q == 1 {
                    return d;
                }
                q = (q as f32 * 0.8) as u8;
                q = q.max(1);
            }
        }
        Codec::Analog => crate::analog::encode_tile(img, tx, ty),
        Codec::Raw8 => {
            let mut v = Vec::with_capacity(64);
            for y in 0..8 {
                for x in 0..8 {
                    let p = get_px(img, tx * 8 + x, ty * 8 + y);
                    let r = (p[0] as u8) >> 5;
                    let g = (p[1] as u8) >> 5;
                    let b = (p[2] as u8) >> 6;
                    v.push((r << 5) | (g << 2) | b);
                }
            }
            v
        }
    }
}

pub fn decode_tile(data: &[u8], codec: Codec, index: u32, img: &mut RgbImage) -> bool {
    let tx = index % tiles_x(img.width(), codec);
    let ty = index / tiles_x(img.width(), codec);
    match codec {
        Codec::Dct16 => decode_dct(data, img, tx, ty).is_some(),
        // analogue tiles arrive as unit scans, not as standalone fragments
        Codec::Analog => false,
        Codec::Raw8 => {
            if data.len() != 64 {
                return false;
            }
            for y in 0..8u32 {
                for x in 0..8u32 {
                    let (px, py) = (tx * 8 + x, ty * 8 + y);
                    if px < img.width() && py < img.height() {
                        let v = data[(y * 8 + x) as usize];
                        let r = ((v >> 5) & 7) as u32 * 255 / 7;
                        let g = ((v >> 2) & 7) as u32 * 255 / 7;
                        let b = (v & 3) as u32 * 255 / 3;
                        img.put_pixel(px, py, Rgb([r as u8, g as u8, b as u8]));
                    }
                }
            }
            true
        }
    }
}
