//! Analogue mode: the picture part of every fragment is scanned and sent as an
//! FM-modulated level (Y or C) on the lanes, like SSTV. No error correction.
//!
//! ```text
//! burst = preamble | digital header slot (all lanes, RS) | unit slot 0 | unit slot 1 | ...
//! unit slot = on every lane at once:  SYNC (3 px) | PORCH (2 px) | 256 pixels
//! ```
//! One pixel lasts one symbol (1/baud s). A lane's instantaneous frequency is
//! `centre + D * level(v)` with `D = shift`:
//!
//! | value          | offset from centre |
//! |----------------|--------------------|
//! | sync           | -0.5 D             |
//! | porch / black  | -0.3 D             |
//! | white (255)    | +0.5 D             |
//!
//! Units: tiles are taken in raster order, two at a time (group g = tiles 2g, 2g+1):
//! unit 3g = Y of tile 2g, unit 3g+1 = Y of tile 2g+1, unit 3g+2 = Cb,Cr of both
//! (Cb(2g) 64, Cr(2g) 64, Cb(2g+1) 64, Cr(2g+1) 64). Unit u is sent on lane
//! `u % lanes` in unit slot `u / lanes`; unused units carry mid grey.

use crate::codec::{get_px, rgb_to_ycc, tiles_x, tiles_y, ycc_to_rgb, Codec};
use crate::config::ModemConfig;
use image::{Rgb, RgbImage};
use std::f64::consts::TAU;

pub const UNIT_PIXELS: usize = 256;
pub const SYNC_PX: usize = 3;
pub const PORCH_PX: usize = 2;
pub const HEAD_PX: usize = SYNC_PX + PORCH_PX;
/// Pixels (symbols) per unit slot on the air.
pub const UNIT_TOTAL: usize = HEAD_PX + UNIT_PIXELS;
/// Black-level pixels after the last unit slot, so the receiver's filters see the end of the picture.
pub const TAIL_PX: usize = 2;
/// Bytes per tile as produced by `encode_tile`: Y 256, Cb 64, Cr 64.
pub const TILE_BYTES: usize = 384;

const SYNC_LEVEL: f32 = -0.5;
const BLACK_LEVEL: f32 = -0.3;
const SPAN: f32 = 0.8;

pub type Unit = [u8; UNIT_PIXELS];

/// Offset from the lane centre (in units of D) for pixel value `v`.
fn level(v: u8) -> f32 {
    BLACK_LEVEL + SPAN * v as f32 / 255.0
}
fn value_from_level(l: f32) -> u8 {
    (((l - BLACK_LEVEL) / SPAN) * 255.0).round().clamp(0.0, 255.0) as u8
}

pub fn unit_count(tiles: usize) -> usize {
    3 * tiles.div_ceil(2)
}
pub fn slot_count(tiles: usize, lanes: usize) -> usize {
    unit_count(tiles).div_ceil(lanes)
}
/// Airtime of the unit section in symbols.
pub fn symbols(tiles: usize, lanes: usize) -> usize {
    slot_count(tiles, lanes) * UNIT_TOTAL + TAIL_PX
}

// ------------------------------------------------------------------ sender side

/// Scan one tile: Y (256, raster), Cb (8x8 of 2x2 averages), Cr (8x8).
pub fn encode_tile(img: &RgbImage, tx: u32, ty: u32) -> Vec<u8> {
    let mut y = [0u8; 256];
    let mut cb = [0f32; 256];
    let mut cr = [0f32; 256];
    for j in 0..16u32 {
        for i in 0..16u32 {
            let c = rgb_to_ycc(get_px(img, tx * 16 + i, ty * 16 + j));
            y[(j * 16 + i) as usize] = c[0].round().clamp(0.0, 255.0) as u8;
            cb[(j * 16 + i) as usize] = c[1];
            cr[(j * 16 + i) as usize] = c[2];
        }
    }
    let mut out = Vec::with_capacity(TILE_BYTES);
    out.extend_from_slice(&y);
    for p in [&cb, &cr] {
        for j in 0..8 {
            for i in 0..8 {
                let a = p[2 * j * 16 + 2 * i] + p[2 * j * 16 + 2 * i + 1] + p[(2 * j + 1) * 16 + 2 * i] + p[(2 * j + 1) * 16 + 2 * i + 1];
                out.push((a / 4.0).round().clamp(0.0, 255.0) as u8);
            }
        }
    }
    out
}

/// Units in transmission order. `tiles` holds `encode_tile` output indexed by tile number.
pub fn build_units(tiles: &[Vec<u8>]) -> Vec<Unit> {
    let tile = |i: usize| -> Option<&Vec<u8>> { tiles.get(i).filter(|t| t.len() == TILE_BYTES) };
    let mut out = Vec::new();
    for g in 0..tiles.len().div_ceil(2) {
        let (a, b) = (tile(2 * g), tile(2 * g + 1));
        for t in [a, b] {
            let mut u = [128u8; UNIT_PIXELS];
            if let Some(t) = t {
                u.copy_from_slice(&t[..256]);
            }
            out.push(u);
        }
        let mut c = [128u8; UNIT_PIXELS];
        for (k, t) in [a, b].into_iter().enumerate() {
            if let Some(t) = t {
                c[128 * k..128 * k + 64].copy_from_slice(&t[256..320]);
                c[128 * k + 64..128 * k + 128].copy_from_slice(&t[320..384]);
            }
        }
        out.push(c);
    }
    out
}

/// Frequency (Hz, absolute) for every pixel of `lane`'s unit section.
pub fn lane_pixel_freqs(cfg: &ModemConfig, lane: usize, units: &[Unit]) -> Vec<f32> {
    let d = cfg.shift;
    let c = cfg.center(lane);
    let slots = units.len().div_ceil(cfg.lanes);
    let mut out = Vec::with_capacity(slots * UNIT_TOTAL);
    let grey = [128u8; UNIT_PIXELS];
    for s in 0..slots {
        let u = units.get(s * cfg.lanes + lane).unwrap_or(&grey);
        out.extend(std::iter::repeat(c + d * SYNC_LEVEL).take(SYNC_PX));
        out.extend(std::iter::repeat(c + d * BLACK_LEVEL).take(PORCH_PX));
        out.extend(u.iter().map(|&v| c + d * level(v)));
    }
    out.extend(std::iter::repeat(c + d * BLACK_LEVEL).take(TAIL_PX));
    out
}

// ------------------------------------------------------------------ receiver side

/// Y / Cb / Cr planes being filled in by incoming units; keeps the RGB image in step.
pub struct Planes {
    tiles: usize,
    tx: u32,
    y: Vec<u8>,
    cb: Vec<u8>,
    cr: Vec<u8>,
    pw: usize,
}

impl Planes {
    pub fn new(w: u32, h: u32) -> Self {
        let (tx, ty) = (tiles_x(w, Codec::Analog), tiles_y(h, Codec::Analog));
        let (pw, ph) = (tx as usize * 16, ty as usize * 16);
        Self {
            tiles: (tx * ty) as usize,
            tx,
            y: vec![64; pw * ph],
            cb: vec![128; pw * ph / 4],
            cr: vec![128; pw * ph / 4],
            pw,
        }
    }
    fn paint(&self, t: usize, img: &mut RgbImage) {
        let (x0, y0) = ((t as u32 % self.tx) * 16, (t as u32 / self.tx) * 16);
        for j in 0..16u32 {
            for i in 0..16u32 {
                let (px, py) = (x0 + i, y0 + j);
                if px >= img.width() || py >= img.height() {
                    continue;
                }
                let yy = self.y[py as usize * self.pw + px as usize] as f32;
                let ci = (py as usize / 2) * (self.pw / 2) + px as usize / 2;
                img.put_pixel(px, py, Rgb(ycc_to_rgb(yy, self.cb[ci] as f32, self.cr[ci] as f32)));
            }
        }
    }
    /// Store unit `u` and repaint the tiles it touches. Returns the tile whose luma arrived
    /// (so the caller can mark it received).
    pub fn put_unit(&mut self, u: usize, data: &[u8], img: &mut RgbImage) -> Option<usize> {
        if data.len() != UNIT_PIXELS || u >= unit_count(self.tiles) {
            return None;
        }
        let (g, kind) = (u / 3, u % 3);
        let pw = self.pw;
        match kind {
            0 | 1 => {
                let t = 2 * g + kind;
                if t >= self.tiles {
                    return None;
                }
                let (x0, y0) = ((t as u32 % self.tx) as usize * 16, (t as u32 / self.tx) as usize * 16);
                for j in 0..16 {
                    self.y[(y0 + j) * pw + x0..(y0 + j) * pw + x0 + 16].copy_from_slice(&data[j * 16..j * 16 + 16]);
                }
                self.paint(t, img);
                Some(t)
            }
            _ => {
                for k in 0..2 {
                    let t = 2 * g + k;
                    if t >= self.tiles {
                        continue;
                    }
                    let (x0, y0) = ((t as u32 % self.tx) as usize * 8, (t as u32 / self.tx) as usize * 8);
                    for j in 0..8 {
                        let row = (y0 + j) * (pw / 2) + x0;
                        self.cb[row..row + 8].copy_from_slice(&data[128 * k + j * 8..128 * k + j * 8 + 8]);
                        self.cr[row..row + 8].copy_from_slice(&data[128 * k + 64 + j * 8..128 * k + 64 + j * 8 + 8]);
                    }
                    self.paint(t, img);
                }
                None
            }
        }
    }
}

/// What a perfect receiver shows for these tiles (sender-side preview).
pub fn preview(img: &RgbImage, tile_data: &[Vec<u8>]) -> RgbImage {
    let mut out = RgbImage::from_pixel(img.width(), img.height(), Rgb([64, 64, 64]));
    let mut p = Planes::new(img.width(), img.height());
    for (u, unit) in build_units(tile_data).iter().enumerate() {
        p.put_unit(u, unit, &mut out);
    }
    out
}

pub struct UnitRx {
    pub slot: usize,
    pub lane: usize,
    pub unit: usize,
    pub data: Vec<u8>,
}

pub struct AnalogResult {
    pub units: Vec<UnitRx>,
    /// first sample after the part that was processed
    pub end: usize,
    /// every unit slot was inside the buffer
    pub complete: bool,
}

/// FM-demodulated frequency (Hz relative to `fc`) of one lane, on a grid of
/// `dec` samples. Entry k is the mean frequency over the `dec` samples that end at
/// sample `w0 + k*dec`, i.e. it sits at time `w0 + (k - 0.5) * dec`.
fn fm_track(x: &[f32], fs: f64, fc: f64, h: &[f32], w0: isize, count: usize, dec: usize) -> Vec<f32> {
    let half = (h.len() - 1) / 2;
    let first = w0 - half as isize;
    let n = (count - 1) * dec + 2 * half + 1;
    let w = -TAU * fc / fs;
    let (mut s, mut c) = (first as f64 * w).rem_euclid(TAU).sin_cos();
    let (ds, dc) = w.sin_cos();
    let mut re = vec![0f32; n];
    let mut im = vec![0f32; n];
    for i in 0..n {
        let idx = first + i as isize;
        if idx >= 0 {
            if let Some(&v) = x.get(idx as usize) {
                re[i] = v * c as f32;
                im[i] = v * s as f32;
            }
        }
        let (ns, nc) = (s * dc + c * ds, c * dc - s * ds);
        s = ns;
        c = nc;
        if i % 4096 == 4095 {
            let m = (s * s + c * c).sqrt();
            s /= m;
            c /= m;
        }
    }
    let z: Vec<(f32, f32)> = (0..count)
        .map(|k| {
            let base = k * dec;
            let (mut a, mut b) = (0f32, 0f32);
            for (j, &hj) in h.iter().enumerate() {
                a += hj * re[base + j];
                b += hj * im[base + j];
            }
            (a, b)
        })
        .collect();
    let scale = (fs / (dec as f64 * TAU)) as f32;
    let mut out = vec![0f32; count];
    for k in 1..count {
        let (a, b) = z[k];
        let (pa, pb) = z[k - 1];
        // z[k] * conj(z[k-1])
        let (re, im) = (a * pa + b * pb, b * pa - a * pb);
        out[k] = im.atan2(re) * scale;
    }
    if count > 1 {
        out[0] = out[1];
    }
    out
}

/// Low-pass for the FM discriminator: Hann-windowed sinc, cut off midway to the next lane.
fn lowpass(cfg: &ModemConfig, sps: usize) -> Vec<f32> {
    let fc = (cfg.lane_spacing as f64 / 2.0) / cfg.sample_rate as f64;
    let half = sps as isize;
    let mut h: Vec<f64> = (-half..=half)
        .map(|j| {
            let x = j as f64;
            let sinc = if j == 0 { 2.0 * fc } else { (TAU * fc * x).sin() / (std::f64::consts::PI * x) };
            sinc * (0.5 + 0.5 * (std::f64::consts::PI * x / (half as f64 + 1.0)).cos())
        })
        .collect();
    let sum: f64 = h.iter().sum();
    h.iter_mut().for_each(|v| *v /= sum);
    h.into_iter().map(|v| v as f32).collect()
}

/// Demodulate the unit section. `start`: expected sample of the first unit's sync,
/// `scale`: measured symbol period / nominal (clock error), `off`: tuning offset (Hz).
pub fn demodulate_units(cfg: &ModemConfig, x: &[f32], off: f32, start: f64, scale: f64, tiles: usize) -> AnalogResult {
    let sps = cfg.samples_per_symbol();
    let fs = cfg.sample_rate as f64;
    let d = cfg.shift as f64;
    let lanes = cfg.lanes;
    let n_units = unit_count(tiles);
    let slots = n_units.div_ceil(lanes);
    let dec = (sps / 8).max(1);
    let h = lowpass(cfg, sps);
    let mut scale = scale;
    let mut pos = start;
    let mut units = Vec::new();
    let mut complete = true;
    let mut end = start.max(0.0) as usize;
    for slot in 0..slots {
        let sym = sps as f64 * scale;
        let len = UNIT_TOTAL as f64 * sym;
        if pos + len + 1.4 * sps as f64 > x.len() as f64 {
            complete = false;
            break;
        }
        // lane tracks over this slot (+/- 2 symbols of slack)
        let w0 = (pos - 2.0 * sps as f64).floor() as isize;
        let w1 = pos + len + 2.0 * sps as f64;
        let count = ((w1 - w0 as f64) / dec as f64) as usize + 2;
        let tracks: Vec<Vec<f32>> = (0..lanes)
            .map(|l| fm_track(x, fs, (cfg.center(l) + off) as f64, &h, w0, count, dec))
            .collect();
        // mean level (in units of D) over the middle of a pixel whose centre is at `tc`
        let at = |l: usize, tc: f64| -> f32 {
            let k = |t: f64| (((t - w0 as f64) / dec as f64) + 0.5).round() as isize;
            let (a, b) = (k(tc - 0.15 * sym), k(tc + 0.15 * sym));
            let (a, b) = (a.max(1), b.min(count as isize - 1));
            if a > b {
                return 0.0;
            }
            let s: f32 = (a..=b).map(|i| tracks[l][i as usize]).sum();
            s / (b - a + 1) as f32 / d as f32
        };
        // sync: least squares against sync+porch, near the predicted position
        let step = (dec / 2).max(1) as f64;
        let range = (1.5 * sym / step) as i32;
        let mut best = (f32::MAX, pos);
        for m in -range..=range {
            let c = pos + m as f64 * step;
            let mut e = 0f32;
            for j in 0..HEAD_PX {
                let want = if j < SYNC_PX { SYNC_LEVEL } else { BLACK_LEVEL };
                let tc = c + (j as f64 + 0.5) * sym;
                for l in 0..lanes {
                    let v = at(l, tc) - want;
                    e += v * v;
                }
            }
            if e < best.0 {
                best = (e, c);
            }
        }
        let rms = (best.0 / (HEAD_PX * lanes) as f32).sqrt();
        let c0 = if rms < 0.2 {
            scale += 0.3 * (best.1 - pos) / (UNIT_TOTAL as f64 * sps as f64);
            best.1
        } else {
            pos
        };
        if std::env::var("KAKERA_DEBUG").is_ok() {
            eprintln!("unit slot {slot} sync {c0:.0} (pred {pos:.0}) rms {rms:.3} scale {scale:.6}");
        }
        let sym = sps as f64 * scale;
        for l in 0..lanes {
            let u = slot * lanes + l;
            if u >= n_units {
                break;
            }
            let data: Vec<u8> = (0..UNIT_PIXELS)
                .map(|i| value_from_level(at(l, c0 + ((HEAD_PX + i) as f64 + 0.5) * sym)))
                .collect();
            units.push(UnitRx { slot: slot + 1, lane: l, unit: u, data });
        }
        pos = c0 + UNIT_TOTAL as f64 * sym;
        end = pos as usize;
    }
    AnalogResult { units, end: end.min(x.len()), complete }
}
