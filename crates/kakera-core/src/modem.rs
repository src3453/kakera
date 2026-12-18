//! Physical layer: N parallel lanes sharing one symbol clock. Each lane is 2FSK, 4FSK
//! (tone energy decision) differential BPSK / QPSK or GMSK (see `config::Modulation`).
//!
//! ```text
//! burst = PREAMBLE(mark tone / carrier, P symbols) | 0101.. (16 bits) | BURST_SYNC (32 bits) | slot 0 | slot 1 | ...
//! slot  = FRAME_SYNC (16 bits) | whitened RS codeword (8*(k+p) bits)       -- on every lane at once
//! ```
//! Bits are packed MSB first into symbols (1 or 2 bits each).
//! Receiver: FFT preamble detection -> fine AFC (tuning error, SSB) ->
//! symbol timing from the sync pattern -> per-slot timing re-sync
//! (sound-card clock drift) -> non-coherent decision (tone energy / phase
//! difference of successive symbols) -> RS -> CRC.

use crate::analog;
use crate::config::{Modulation, ModemConfig};
use crate::frame::{self, Frame, BURST_SYNC, FRAME_SYNC, SYNC_BITS};
use rustfft::{num_complex::Complex, FftPlanner};
use std::f32::consts::TAU;

const ALT_BITS: usize = 16;
/// Gray code: symbol value -> FSK4 tone index (0 = lowest).
const GRAY4: [u8; 4] = [0, 1, 3, 2];
/// Differential phase step (in 45 degree units) per symbol value.
/// BPSK: bit 1 = no change, bit 0 = 180 deg. QPSK: bit1 = sign of Re, bit0 = sign of Im
/// of the phase step, steps at +-45 and +-135 deg (Gray coded).
const QPSK_STEP: [u8; 4] = [5, 3, 7, 1];

/// GMSK Gaussian filter bandwidth-time product.
const GMSK_BT: f32 = 0.5;

/// Unit-sum Gaussian kernel (in samples) for the GMSK frequency pulse shaping.
fn gmsk_kernel(sps: usize) -> Vec<f32> {
    let sigma = sps as f32 * std::f32::consts::LN_2.sqrt() / (TAU * GMSK_BT);
    let r = (2 * sps) as isize;
    let mut k: Vec<f32> = (-r..=r).map(|i| (-0.5 * (i as f32 / sigma).powi(2)).exp()).collect();
    let sum: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= sum);
    k
}

/// Alternating 0/1 symbols (so 0101.. for 1 bit/symbol), then the burst sync.
fn preamble_tail_bits(bps: usize) -> Vec<u8> {
    let top = (1u8 << bps) - 1;
    let mut v: Vec<u8> = Vec::new();
    for i in 0..ALT_BITS / bps {
        let sym = if i % 2 == 1 { top } else { 0 };
        v.extend((0..bps).rev().map(|j| (sym >> j) & 1));
    }
    v.extend((0..32).rev().map(|i| ((BURST_SYNC >> i) & 1) as u8));
    v
}
fn frame_sync_bits() -> Vec<u8> {
    (0..SYNC_BITS).rev().map(|i| ((FRAME_SYNC >> i) & 1) as u8).collect()
}

/// Frame payloads per lane (all lanes must have the same number of slots).
pub fn modulate(cfg: &ModemConfig, lanes: &[Vec<Frame>]) -> Vec<f32> {
    modulate_ext(cfg, lanes, None)
}

/// Like `modulate`, optionally followed by analogue unit slots (see `analog.rs`).
pub fn modulate_ext(cfg: &ModemConfig, lanes: &[Vec<Frame>], analog: Option<&[analog::Unit]>) -> Vec<f32> {
    assert_eq!(lanes.len(), cfg.lanes);
    let sps = cfg.samples_per_symbol();
    let fs = cfg.sample_rate as f32;
    let md = cfg.modulation;
    let bps = md.bits_per_symbol();
    let psk = md.is_psk();
    let gmsk = md == Modulation::Gmsk;
    let tail = preamble_tail_bits(bps);
    // Per symbol a "code": FSK = tone index, PSK = phase step in 45 degree units.
    let encode = |sym: u8| -> u8 {
        match md {
            Modulation::Fsk2 => sym,
            Modulation::Fsk4 => GRAY4[sym as usize],
            Modulation::Bpsk => if sym == 1 { 0 } else { 4 },
            Modulation::Qpsk => QPSK_STEP[sym as usize],
            Modulation::Gmsk => sym,
        }
    };
    let preamble_code = if psk { 0 } else if gmsk { 1 } else { (md.tones() - 1) as u8 };
    let lane_bits: Vec<Vec<u8>> = lanes
        .iter()
        .map(|frames| {
            let mut bits = tail.clone();
            for f in frames {
                bits.extend(frame_sync_bits());
                let cw = frame::rs_encode(&f.to_payload(cfg.frame_data), cfg.frame_parity);
                bits.extend(frame::bytes_to_bits(&cw));
            }
            let mut b = vec![preamble_code; cfg.preamble_symbols];
            b.extend(bits.chunks(bps).map(|c| encode(c.iter().fold(0u8, |a, &x| (a << 1) | x))));
            if analog.is_none() {
                // Tail padding: the 5 ms output ramp must not fall on the last data symbols
                // (without FEC a single damaged bit loses the whole frame).
                b.extend([preamble_code; 2]);
            }
            b
        })
        .collect();
    let nsym = lane_bits[0].len();
    let nd = nsym * sps;
    let na = analog.map_or(0, |u| (u.len().div_ceil(cfg.lanes) * analog::UNIT_TOTAL + analog::TAIL_PX) * sps);
    let mut out = vec![0f32; nd + na];
    for (lane, bits) in lane_bits.iter().enumerate() {
        // Spread start phases to lower the crest factor of the summed lanes.
        let mut ph = (lane * lane) as f32 * 0.7;
        let mut th_end = 0f32; // PSK phase after the last digital symbol
        // `a`: amplitude, `th`: extra phase (PSK symbol phase)
        let mut put = |f: f32, i: usize, a: f32, th: f32| {
            out[i] += a * (ph + th).sin();
            ph += TAU * f / fs;
            if ph > TAU {
                ph -= TAU;
            }
        };
        if psk {
            // The phase only changes where the amplitude passes through zero: a raised-cosine
            // dip over `edge` samples on both sides of every phase step keeps the spectrum
            // inside the lane. No dip (pure carrier) when the phase does not change.
            let edge = (sps / 8).max(1);
            let fc = cfg.center(lane);
            let mut units = 0u32;
            for (s, &code) in bits.iter().enumerate() {
                units = (units + code as u32) % 8;
                let th = units as f32 * std::f32::consts::FRAC_PI_4;
                let rise = code != 0;
                let fall = bits.get(s + 1).is_some_and(|&c| c != 0);
                for n in 0..sps {
                    let mut a = 1.0;
                    if rise && n < edge {
                        a *= 0.5 - 0.5 * (std::f32::consts::PI * n as f32 / edge as f32).cos();
                    }
                    if fall && n >= sps - edge {
                        a *= 0.5 - 0.5 * (std::f32::consts::PI * (sps - n) as f32 / edge as f32).cos();
                    }
                    put(fc, s * sps + n, a, th);
                }
            }
            // keep the final symbol phase so the analogue part continues without a jump
            th_end = units as f32 * std::f32::consts::FRAC_PI_4;
        } else if gmsk {
            // Gaussian-filtered NRZ -> instantaneous frequency centre +- baud/4 (h = 0.5).
            // Edges are held constant (preamble / tail padding are all ones).
            let k = gmsk_kernel(sps);
            let r = (k.len() / 2) as isize;
            let n = (bits.len() * sps) as isize;
            let nrz = |i: isize| if bits[(i.clamp(0, n - 1) as usize) / sps] == 1 { 1.0f32 } else { -1.0 };
            let dev = cfg.baud as f32 / 4.0;
            for i in 0..n {
                let m: f32 = k.iter().enumerate().map(|(j, &w)| w * nrz(i + j as isize - r)).sum();
                put(cfg.center(lane) + dev * m, i as usize, 1.0, 0.0);
            }
        } else {
            for (s, &idx) in bits.iter().enumerate() {
                let f = cfg.tone(lane, idx as usize);
                for n in 0..sps {
                    put(f, s * sps + n, 1.0, 0.0);
                }
            }
        }
        if let Some(units) = analog {
            // pixel staircase, lightly smoothed so the FM spectrum stays inside the lane
            let px = analog::lane_pixel_freqs(cfg, lane, units);
            let stair: Vec<f32> = px.iter().flat_map(|&f| std::iter::repeat(f).take(sps)).collect();
            let m = (sps / 4).max(1);
            let mut padded = vec![stair[0]; m];
            padded.extend(&stair);
            padded.extend(std::iter::repeat(*stair.last().unwrap()).take(m));
            let mut csum = vec![0f64; padded.len() + 1];
            for (i, v) in padded.iter().enumerate() {
                csum[i + 1] = csum[i] + *v as f64;
            }
            for i in 0..stair.len() {
                // window of m samples centred on i (padded index = i + m)
                let lo = i + m - m / 2;
                let f = ((csum[lo + m] - csum[lo]) / m as f64) as f32;
                put(f, nd + i, 1.0, th_end);
            }
        }
    }
    // 5 ms ramps, normalise peak to 0.9
    let ramp = (fs * 0.005) as usize;
    let len = out.len();
    for i in 0..ramp.min(len / 2) {
        let g = i as f32 / ramp as f32;
        out[i] *= g;
        out[len - 1 - i] *= g;
    }
    let peak = out.iter().fold(0f32, |a, &x| a.max(x.abs())).max(1e-9);
    out.iter_mut().for_each(|x| *x *= 0.9 / peak);
    out
}

/// Complex correlation of `x` (starting at absolute sample `p`) with exp(-j*2*pi*f*t),
/// t = absolute sample index, so values from different windows share one phase reference.
fn tone_iq(x: &[f32], f: f32, fs: f32, p: usize) -> (f32, f32) {
    let w = TAU as f64 * f as f64 / fs as f64;
    let c = (2.0 * w.cos()) as f32;
    let (mut s1, mut s2) = (0f32, 0f32);
    for &v in x {
        let s = v + c * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    // Goertzel end state -> sum x[n] e^{+jw(N-n)}; rotate to sum x[n] e^{-jw(p+n)}
    let (yr, yi) = ((w.cos() as f32) * s1 - s2, (w.sin() as f32) * s1);
    let ph = -(w * (x.len() + p) as f64) % std::f64::consts::TAU;
    let (cr, ci) = (ph.cos() as f32, ph.sin() as f32);
    (yr * cr - yi * ci, yr * ci + yi * cr)
}

/// Single-bin DFT energy (Goertzel) of `x` at frequency `f`.
fn tone_energy(x: &[f32], f: f32, fs: f32) -> f32 {
    let w = TAU * f / fs;
    let c = 2.0 * w.cos();
    let (mut s1, mut s2) = (0f32, 0f32);
    for &v in x {
        let s = v + c * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    s1 * s1 + s2 * s2 - c * s1 * s2
}

/// Eye diagram: samples per trace (two symbol periods) and traces per slot.
pub const EYE_N: usize = 24;
pub const EYE_TRACES: usize = 24;

#[derive(Clone, Debug)]
pub enum RxEvent {
    BurstStart { sample: usize, freq_offset: f32, snr_db: f32 },
    Frame { slot: usize, lane: usize, frame: Frame },
    FrameLost { slot: usize, lane: usize },
    /// One scanned analogue unit (no error correction). `slot` counts from 1 (slot 0 is the header).
    Analog { slot: usize, lane: usize, unit: usize, data: Vec<u8> },
    /// Diagnostics of one slot: `points` = per symbol decision point of every lane
    /// (PSK: unit phase-step vector, FSK: soft decision), `eye` = EYE_TRACES traces of
    /// EYE_N samples (first soft decision of lane 0 over a two-symbol window).
    Symbols { slot: usize, lane: usize, points: Vec<[f32; 2]>, eye: Vec<f32> },
    /// `complete`: the burst really ended (all slots or carrier gone), not just the end of the buffer.
    BurstEnd { sample: usize, complete: bool },
}

pub struct Demod<'a> {
    cfg: &'a ModemConfig,
    x: &'a [f32],
    off: f32,
    sps: usize,
    fs: f32,
    bps: usize,
}

impl<'a> Demod<'a> {
    /// Soft bits in [-1, 1] (+ = 1) of the symbol of `lane` starting at sample `p`, MSB first.
    /// `prev`: start of the preceding symbol (PSK decides on the phase step between the two;
    /// negative = not available). Only the first `bps` entries are meaningful.
    fn soft(&self, lane: usize, p: usize, prev: isize) -> [f32; 2] {
        self.soft_of(self.point(lane, p, prev))
    }
    /// Decision point: FSK = soft decision, PSK = unit vector of the phase step.
    fn point(&self, lane: usize, p: usize, prev: isize) -> [f32; 2] {
        let cfg = self.cfg;
        let Some(w) = self.x.get(p..p + self.sps) else { return [0.0; 2] };
        match cfg.modulation {
            Modulation::Fsk2 | Modulation::Fsk4 => {
                let n = cfg.modulation.tones();
                let mut e = [0f32; 4];
                for (i, v) in e.iter_mut().enumerate().take(n) {
                    *v = tone_energy(w, cfg.tone(lane, i) + self.off, self.fs);
                }
                let tot = e.iter().sum::<f32>() + 1e-12;
                if n == 2 {
                    [(e[1] - e[0]) / tot, 0.0]
                } else {
                    // Gray: bit1 = tone in {2,3}, bit0 = tone in {1,2}
                    [(e[2] + e[3] - e[0] - e[1]) / tot, (e[1] + e[2] - e[0] - e[3]) / tot]
                }
            }
            Modulation::Gmsk => [self.discriminate(w, cfg.center(lane) + self.off), 0.0],
            _ => {
                if prev < 0 {
                    return [0.0; 2];
                }
                let Some(wp) = self.x.get(prev as usize..prev as usize + self.sps) else { return [0.0; 2] };
                let f = cfg.center(lane) + self.off;
                let (ar, ai) = tone_iq(w, f, self.fs, p);
                let (br, bi) = tone_iq(wp, f, self.fs, prev as usize);
                // phase step = z_k * conj(z_prev)
                let (re, im) = (ar * br + ai * bi, ai * br - ar * bi);
                let mag = (re * re + im * im).sqrt() + 1e-12;
                [re / mag, im / mag]
            }
        }
    }
    /// Frequency discriminator for GMSK: mean frequency of the window `w` relative to `fc`,
    /// in units of the nominal deviation baud/4 (+1 = bit 1).
    /// Hann-windowed correlation Z0 at `fc` and the same with the window's derivative Z1:
    /// d(phase)/dn = -Im(Z1 / Z0). The Hann window keeps the neighbouring lanes (and noise)
    /// out, and weights the middle of the symbol, where there is least ISI.
    fn discriminate(&self, w: &[f32], fc: f32) -> f32 {
        let n = w.len();
        let om = TAU as f64 * fc as f64 / self.fs as f64;
        let (mc, ms) = (om.cos() as f32, -om.sin() as f32);
        let wn = TAU as f64 / n as f64;
        let (wc, ws) = (wn.cos() as f32, wn.sin() as f32);
        let (mut er, mut ei) = (1f32, 0f32); // mixer e^{-j om n}
        let (mut c, mut s) = (1f32, 0f32); // cos / sin(2 pi n / N)
        let (mut z0r, mut z0i, mut z1r, mut z1i) = (0f32, 0f32, 0f32, 0f32);
        let dw = std::f32::consts::PI / n as f32;
        for &v in w {
            let (yr, yi) = (v * er, v * ei);
            let (h, dh) = (0.5 - 0.5 * c, dw * s);
            z0r += h * yr;
            z0i += h * yi;
            z1r += dh * yr;
            z1i += dh * yi;
            let t = er * mc - ei * ms;
            ei = er * ms + ei * mc;
            er = t;
            let t = c * wc - s * ws;
            s = s * wc + c * ws;
            c = t;
        }
        // Z1 * conj(Z0) / |Z0|^2 = -j * delta
        let delta = -(z1i * z0r - z1r * z0i) / (z0r * z0r + z0i * z0i + 1e-12);
        delta * self.fs / TAU / (self.cfg.baud as f32 / 4.0)
    }
    /// Soft bits in [-1, 1] (+ = 1) from a decision point.
    fn soft_of(&self, pt: [f32; 2]) -> [f32; 2] {
        match self.cfg.modulation {
            Modulation::Fsk2 | Modulation::Fsk4 => pt,
            Modulation::Bpsk => [pt[0].clamp(-1.0, 1.0), 0.0],
            Modulation::Gmsk => [pt[0].clamp(-1.0, 1.0), 0.0],
            Modulation::Qpsk => {
                let k = std::f32::consts::SQRT_2;
                [(k * pt[0]).clamp(-1.0, 1.0), (k * pt[1]).clamp(-1.0, 1.0)]
            }
        }
    }
    /// How cleanly a window starting at `p` holds a single symbol (peaks when aligned):
    /// FSK: tone contrast; PSK: share of the window energy that is coherent at the carrier.
    fn clarity(&self, lane: usize, p: usize) -> f32 {
        let cfg = self.cfg;
        if !cfg.modulation.is_psk() {
            let s = self.soft(lane, p, -1);
            return s[..self.bps].iter().map(|v| v.abs()).sum::<f32>() / self.bps as f32;
        }
        let Some(w) = self.x.get(p..p + self.sps) else { return 0.0 };
        let (zr, zi) = tone_iq(w, cfg.center(lane) + self.off, self.fs, p);
        let e: f32 = w.iter().map(|v| v * v).sum();
        (zr * zr + zi * zi) / (0.5 * self.sps as f32 * e + 1e-12)
    }
    fn corr(&self, bits: &[u8], p: usize) -> f32 {
        let mut acc = 0.0;
        for lane in 0..self.cfg.lanes {
            for (i, sym) in bits.chunks(self.bps).enumerate() {
                let q = p + i * self.sps;
                let v = self.soft(lane, q, q as isize - self.sps as isize);
                for (j, &b) in sym.iter().enumerate() {
                    acc += if b == 1 { v[j] } else { -v[j] };
                }
            }
        }
        acc / (bits.len() * self.cfg.lanes) as f32
    }
    /// Timing correction (samples) for symbols `range` of a grid starting at `base`.
    fn fine_timing(&self, base: f64, sym: f64, range: std::ops::Range<usize>) -> f64 {
        let step = (self.sps / 16).max(1) as isize;
        let r = (self.sps / 4) as isize;
        let deltas: Vec<isize> = (-r..=r).step_by(step as usize).collect();
        let m: Vec<f32> = deltas
            .iter()
            .map(|&dl| {
                let mut acc = 0.0;
                for i in range.clone().step_by(2) {
                    let pos = base + i as f64 * sym + dl as f64;
                    if pos < 0.0 {
                        continue;
                    }
                    for lane in 0..self.cfg.lanes {
                        acc += self.clarity(lane, pos.round() as usize);
                    }
                }
                acc
            })
            .collect();
        let k = (0..m.len()).max_by(|&a, &b| m[a].partial_cmp(&m[b]).unwrap()).unwrap();
        // parabolic interpolation around the peak
        let frac = if k > 0 && k + 1 < m.len() {
            let (a, b, c) = (m[k - 1], m[k], m[k + 1]);
            let den = a - 2.0 * b + c;
            if den.abs() > 1e-9 { (0.5 * (a - c) / den).clamp(-0.5, 0.5) } else { 0.0 }
        } else {
            0.0
        };
        deltas[k] as f64 + frac as f64 * step as f64
    }

    fn best(&self, bits: &[u8], from: isize, to: isize, step: usize) -> (usize, f32) {
        let mut best = (0usize, f32::MIN);
        let mut p = from.max(0);
        while p <= to {
            let c = self.corr(bits, p as usize);
            if c > best.1 {
                best = (p as usize, c);
            }
            p += step as isize;
        }
        best
    }
}

/// Find the next preamble at or after `start`.
/// Returns (first sample surely inside the tone, last sample surely inside it, coarse offset Hz).
fn detect_preamble(cfg: &ModemConfig, x: &[f32], start: usize) -> Option<(usize, usize, f32)> {
    let sps = cfg.samples_per_symbol();
    let n = 4 * sps;
    let fs = cfg.sample_rate as f32;
    let bin_hz = fs / n as f32;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
    let max_k = (cfg.max_freq_offset / bin_hz).ceil() as isize;
    let (lo, hi) = cfg.occupied_band();
    let lo_bin = ((lo - cfg.max_freq_offset).max(0.0) / bin_hz) as usize;
    let hi_bin = (((hi + cfg.max_freq_offset) / bin_hz) as usize).min(n / 2);
    // average AVG power spectra (non-coherent integration) before deciding
    const AVG: usize = 8;
    let need = (cfg.preamble_symbols * 6 / 10).saturating_sub(AVG).max(4);
    let mut hist: std::collections::VecDeque<Vec<f32>> = Default::default();
    let mut run = 0usize;
    let mut run_off: Vec<isize> = Vec::new();
    let mut buf = vec![Complex::new(0f32, 0f32); n];
    let mut t = start;
    while t + n <= x.len() {
        for i in 0..n {
            let win = 0.5 - 0.5 * (TAU * i as f32 / n as f32).cos();
            buf[i] = Complex::new(x[t + i] * win, 0.0);
        }
        fft.process(&mut buf);
        hist.push_back(buf[..=n / 2].iter().map(|c| c.norm_sqr()).collect());
        if hist.len() > AVG {
            hist.pop_front();
        }
        let mut p = vec![0f32; n / 2 + 1];
        for h in &hist {
            for (a, b) in p.iter_mut().zip(h) {
                *a += b;
            }
        }
        // noise floor: median bin power in the band (robust to tones and carriers)
        let mut band: Vec<f32> = p[lo_bin..hi_bin].to_vec();
        band.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let floor = 3.0 * band[band.len() / 2] + 1e-12;
        let g = |b: isize| -> f32 {
            // include neighbours: the tone may sit between bins
            (b - 1..=b + 1).filter(|&j| j >= 0 && (j as usize) < p.len()).map(|j| p[j as usize]).sum()
        };
        // score = fraction of lanes that clearly show "mark only" (a carrier or
        // fade on a few lanes does not prevent detection)
        let mut best = (0isize, f32::MIN);
        for k in -max_k..=max_k {
            let mut good = 0;
            for lane in 0..cfg.lanes {
                let m = g((cfg.mark(lane) / bin_hz).round() as isize + k);
                let s = g((cfg.space(lane) / bin_hz).round() as isize + k);
                if m > 3.0 * s && m > 4.0 * floor {
                    good += 1;
                }
            }
            let sc = good as f32 / cfg.lanes as f32;
            if sc > best.1 || (sc == best.1 && k.abs() < best.0.abs()) {
                best = (k, sc);
            }
        }
        if hist.len() == AVG && best.1 >= 0.6 {
            run += 1;
            run_off.push(best.0);
            if run >= need {
                run_off.sort_unstable();
                let k = run_off[run_off.len() / 2];
                let first = t + sps - run * sps; // first hop whose (averaged) window ended in tone
                return Some((first, t + n, k as f32 * bin_hz));
            }
        } else {
            run = 0;
            run_off.clear();
        }
        t += sps;
    }
    None
}

/// Demodulate every burst found in `x`.
pub fn demodulate(cfg: &ModemConfig, x: &[f32]) -> Vec<RxEvent> {
    let sps = cfg.samples_per_symbol();
    let fs = cfg.sample_rate as f32;
    let mut ev = Vec::new();
    let mut pos = 0;
    while let Some((first, last, coarse)) = detect_preamble(cfg, x, pos) {
        // ---- fine AFC over a stretch that is certainly tone
        let a = first + 4 * sps;
        let b = last.max(a + 8 * sps).min(x.len());
        let w = &x[a..b];
        let bin_hz = fs / (4 * sps) as f32;
        let steps = (5.0 * bin_hz) as i32; // +/- 2.5 bins, 0.5 Hz steps
        let offs: Vec<f32> = (-steps..=steps).map(|i| coarse + i as f32 * 0.5).collect();
        let mut score = vec![0f32; offs.len()];
        let mut tone_e = 0f32;
        for l in 0..cfg.lanes {
            let e: Vec<f32> = offs.iter().map(|o| tone_energy(w, cfg.mark(l) + o, fs)).collect();
            let tot: f32 = e.iter().sum::<f32>() + 1e-12;
            for (sc, v) in score.iter_mut().zip(&e) {
                *sc += v / tot;
            }
        }
        let bi = (0..offs.len()).max_by(|&i, &j| score[i].partial_cmp(&score[j]).unwrap()).unwrap();
        let best = (offs[bi], {
            for l in 0..cfg.lanes {
                tone_e += tone_energy(w, cfg.mark(l) + offs[bi], fs);
            }
            tone_e
        });
        let off = best.0;
        if std::env::var("KAKERA_DEBUG").is_ok() { eprintln!("coarse {coarse} fine {off} win {a}..{b}"); }
        // crude SNR: tone energy vs. energy at the (idle) space tones
        let noise: f32 = (0..cfg.lanes).map(|l| tone_energy(w, cfg.space(l) + off, fs)).sum::<f32>().max(1e-12);
        let snr_db = 10.0 * (best.1 / noise).log10();
        let bps = cfg.bits_per_symbol();
        let d = Demod { cfg, x, off, sps, fs, bps };
        // ---- symbol timing: the 0101+ASM tail starts somewhere after the detected tone
        let tail = preamble_tail_bits(bps);
        let tail_syms = tail.len() / bps;
        let lo_s = last as isize - 4 * sps as isize;
        let hi_s = (first + (cfg.preamble_symbols + 12) * sps) as isize;
        let (c0, _) = d.best(&tail, lo_s, hi_s, sps / 4);
        let (t0, tc) = d.best(&tail, c0 as isize - (sps / 4) as isize, c0 as isize + (sps / 4) as isize, (sps / 32).max(1));
        if std::env::var("KAKERA_DEBUG").is_ok() {
            eprintln!("tone {first}..{last} off {off} t0 {t0} tc {tc}");
        }
        if tc < 0.25 {
            pos = last;
            continue;
        }
        let pstart = t0.saturating_sub(cfg.preamble_symbols * sps);
        ev.push(RxEvent::BurstStart { sample: pstart, freq_offset: off, snr_db });

        // Sound-card clocks differ (tens to hundreds of ppm): track the symbol
        // period from successive slot syncs and stretch the sampling grid.
        let nominal_slot = cfg.frame_symbols() as f64 * sps as f64;
        let fsync = frame_sync_bits();
        let mut scale = 1.0f64;
        let mut prev = t0 as f64;
        let mut prev_syms = tail_syms as f64;
        let mut slots_total: Option<usize> = None;
        let mut slot = 0;
        let mut slot_pos = t0 + tail_syms * sps;
        let mut complete = false;
        let mut analog_tiles: Option<usize> = None;
        loop {
            let predicted = prev + prev_syms * sps as f64 * scale;
            if analog_tiles.is_some() {
                break;
            }
            if slots_total.is_some_and(|n| slot >= n) {
                complete = true;
                break;
            }
            if predicted as usize + (nominal_slot * scale) as usize > x.len() + sps / 2 {
                break;
            }
            let r = (sps / 4) as isize;
            let pc = predicted.round() as isize;
            let (p1, _) = d.best(&fsync, pc - r, pc + r, (sps / 16).max(1));
            let f = (sps / 16) as isize;
            let (p, c) = d.best(&fsync, p1 as isize - f, p1 as isize + f, (sps / 64).max(1));
            if std::env::var("KAKERA_DEBUG").is_ok() {
                eprintln!("slot {slot} sync {p} (pred {predicted:.0}) c {c:.2} scale {scale:.6}");
            }
            if c < 0.15 && slots_total.is_none() {
                complete = true;
                break; // carrier gone
            }
            let nbits = 8 * (cfg.frame_data + cfg.frame_parity);
            let nsym = nbits / bps;
            let sync_syms = (SYNC_BITS / bps) as f64;
            // Fine timing from the data itself: in each half of the slot find the
            // offset that maximises the tone contrast at symbol transitions. Two
            // estimates give both phase and slope (clock error) across the slot.
            let sym0 = sps as f64 * scale;
            // The 16-bit sync is too short to place the slot precisely at low SNR:
            // start from the prediction and let the data-aided estimate correct it.
            let p = if c > 0.6 { p } else { predicted.round() as usize };
            let base = p as f64 + sync_syms * sym0;
            let half = nsym / 2;
            let (c1, c2) = (half as f64 / 2.0, half as f64 * 1.5);
            let d1 = d.fine_timing(base, sym0, 0..half);
            let d2 = d.fine_timing(base, sym0, half..nsym);
            let slope = (d2 - d1) / (c2 - c1);
            let sym = sym0 + slope;
            let data0 = base + d1 - c1 * slope;
            scale = 0.5 * scale + 0.5 * (sym / sps as f64);
            let at = |k: isize| (data0 + k as f64 * sym).round() as isize;
            let mut points: Vec<[f32; 2]> = Vec::with_capacity(nsym * cfg.lanes);
            let mut eye: Vec<f32> = Vec::new();
            for lane in 0..cfg.lanes {
                let mut soft: Vec<f32> = Vec::with_capacity(nbits);
                for i in 0..nsym {
                    let pt = d.point(lane, at(i as isize).max(0) as usize, at(i as isize - 1));
                    soft.extend_from_slice(&d.soft_of(pt)[..bps]);
                    points.push(pt);
                }
                if lane == 0 {
                    // eye: slide the decision window over [-sps/2, 3*sps/2) around every n-th symbol start
                    let every = (nsym / EYE_TRACES).max(1);
                    for i in (1..nsym).step_by(every).take(EYE_TRACES) {
                        for j in 0..EYE_N {
                            let off = (j as f64 / EYE_N as f64 * 2.0 - 0.5) * sps as f64;
                            let q = at(i as isize) as f64 + off;
                            let prev = q - sps as f64;
                            eye.push(if q < 0.0 || prev < 0.0 {
                                0.0
                            } else {
                                d.soft_of(d.point(0, q.round() as usize, prev.round() as isize))[0]
                            });
                        }
                    }
                }
                match frame::rs_decode_soft(&soft, cfg.frame_parity).and_then(|pl| Frame::from_payload(&pl)) {
                    Some(f) => {
                        if let frame::Body::Header(h) = &f.body {
                            slots_total = Some(h.burst_frames as usize);
                            if h.codec == crate::codec::Codec::Analog {
                                analog_tiles = Some(h.tiles as usize);
                            }
                        }
                        ev.push(RxEvent::Frame { slot, lane, frame: f });
                    }
                    None => ev.push(RxEvent::FrameLost { slot, lane }),
                }
            }
            ev.push(RxEvent::Symbols { slot, lane: 0, points, eye });
            prev = data0 - sync_syms * sym;
            prev_syms = cfg.frame_symbols() as f64;
            slot_pos = (p as f64 + nominal_slot * scale) as usize;
            slot += 1;
        }
        if let Some(tiles) = analog_tiles {
            let r = analog::demodulate_units(cfg, x, off, slot_pos as f64, scale, tiles);
            for u in r.units {
                ev.push(RxEvent::Analog { slot: u.slot, lane: u.lane, unit: u.unit, data: u.data });
            }
            slot_pos = r.end;
            complete = r.complete;
        }
        ev.push(RxEvent::BurstEnd { sample: slot_pos.min(x.len()), complete });
        pos = slot_pos.max(last);
    }
    ev
}
