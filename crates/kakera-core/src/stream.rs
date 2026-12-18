//! Real-time helpers: a stateful resampler for sound-card audio and a
//! receiver that decodes incrementally while audio keeps arriving.

use crate::config::ModemConfig;
use crate::modem::{self, RxEvent};
use std::collections::HashSet;

/// Windowed-sinc resampler that keeps state across calls (no glitches at chunk edges).
pub struct StreamResampler {
    ratio: f64,
    buf: Vec<f32>,
    t: f64,
}

const HALF: isize = 16;

impl StreamResampler {
    pub fn new(from: u32, to: u32) -> Self {
        Self { ratio: to as f64 / from as f64, buf: vec![0.0; HALF as usize], t: HALF as f64 }
    }
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if (self.ratio - 1.0).abs() < 1e-12 {
            return input.to_vec();
        }
        self.buf.extend_from_slice(input);
        let cutoff = self.ratio.min(1.0) * 0.97;
        let pi = std::f64::consts::PI;
        let mut out = Vec::with_capacity((input.len() as f64 * self.ratio) as usize + 1);
        while (self.t.floor() as isize + HALF) < self.buf.len() as isize {
            let c = self.t.floor() as isize;
            let mut acc = 0.0f64;
            for j in c - HALF + 1..=c + HALF {
                let d = self.t - j as f64;
                let sinc = if d.abs() < 1e-9 { 1.0 } else { (pi * d * cutoff).sin() / (pi * d) };
                let w = 0.5 + 0.5 * (pi * d / HALF as f64).cos();
                acc += self.buf[j as usize] as f64 * sinc * w;
            }
            out.push(acc as f32);
            self.t += 1.0 / self.ratio;
        }
        // drop consumed input, keep the filter history
        let keep_from = (self.t.floor() as isize - HALF).max(0) as usize;
        self.buf.drain(..keep_from);
        self.t -= keep_from as f64;
        out
    }
}

/// Incremental receiver. Push audio at the modem rate, call `poll` now and then.
/// Each poll re-demodulates the current (trimmed) buffer, so a picture fills in
/// slot by slot during reception; already reported frames are not repeated.
pub struct StreamRx {
    pub cfg: ModemConfig,
    buf: Vec<f32>,
    /// absolute sample index of buf[0]
    origin: u64,
    seen: HashSet<(u64, usize, usize)>,
    seen_bursts: HashSet<u64>,
    seen_sym: HashSet<(u64, usize)>,
    /// a burst is being received: buffer length at the last full demodulation
    open_at: Option<usize>,
}

impl StreamRx {
    pub fn new(cfg: ModemConfig) -> Self {
        Self { cfg, buf: Vec::new(), origin: 0, seen: HashSet::new(), seen_bursts: HashSet::new(), seen_sym: HashSet::new(), open_at: None }
    }
    pub fn push(&mut self, x: &[f32]) {
        self.buf.extend_from_slice(x);
    }
    /// Latest `n` samples (for level meter / waterfall).
    pub fn tail(&self, n: usize) -> &[f32] {
        &self.buf[self.buf.len().saturating_sub(n)..]
    }
    pub fn buffered_seconds(&self) -> f32 {
        self.buf.len() as f32 / self.cfg.sample_rate as f32
    }

    /// Returns new events. Sample positions in events are absolute.
    pub fn poll(&mut self) -> Vec<RxEvent> {
        let sps = self.cfg.samples_per_symbol();
        // While a burst is open, re-demodulating is only useful once another
        // slot can have completed (cost grows with the burst length).
        if let Some(at) = self.open_at {
            if self.buf.len() < at + self.cfg.frame_symbols() * sps / 3 {
                return Vec::new();
            }
        }
        let ev = modem::demodulate(&self.cfg, &self.buf);
        let mut out = Vec::new();
        let mut burst_key = 0u64;
        let mut open_burst_start: Option<usize> = None;
        let mut last_complete_end: Option<usize> = None;
        for e in ev {
            match e {
                RxEvent::BurstStart { sample, freq_offset, snr_db } => {
                    // quantise so that re-runs over a longer buffer give the same key
                    burst_key = (self.origin + sample as u64) / (sps as u64 * 8);
                    open_burst_start = Some(sample);
                    if self.seen_bursts.insert(burst_key) {
                        out.push(RxEvent::BurstStart { sample: (self.origin + sample as u64) as usize, freq_offset, snr_db });
                    }
                }
                RxEvent::Frame { slot, lane, ref frame } => {
                    if self.seen.insert((burst_key, slot, lane)) {
                        out.push(RxEvent::Frame { slot, lane, frame: frame.clone() });
                    }
                }
                RxEvent::FrameLost { slot, lane } => {
                    if self.seen.insert((burst_key, slot, lane)) {
                        out.push(RxEvent::FrameLost { slot, lane });
                    }
                }
                RxEvent::Analog { slot, lane, unit, ref data } => {
                    if self.seen.insert((burst_key, slot, lane)) {
                        out.push(RxEvent::Analog { slot, lane, unit, data: data.clone() });
                    }
                }
                RxEvent::Symbols { slot, lane, ref points, ref eye } => {
                    if self.seen_sym.insert((burst_key, slot)) {
                        out.push(RxEvent::Symbols { slot, lane, points: points.clone(), eye: eye.clone() });
                    }
                }
                RxEvent::BurstEnd { sample, complete } => {
                    if complete {
                        open_burst_start = None;
                        last_complete_end = Some(sample);
                        out.push(RxEvent::BurstEnd { sample: (self.origin + sample as u64) as usize, complete });
                    }
                }
            }
        }
        self.open_at = open_burst_start.map(|_| self.buf.len());
        // Trim: keep an open burst from its start; otherwise only enough audio
        // to catch a preamble that is just beginning.
        let keep_from = match open_burst_start {
            Some(s) => s.saturating_sub(sps * 4),
            None => {
                let guard = (self.cfg.preamble_symbols + 64) * sps;
                let after_burst = last_complete_end.unwrap_or(0);
                after_burst.max(self.buf.len().saturating_sub(guard))
            }
        };
        // hard cap: 20 minutes
        let cap = self.cfg.sample_rate as usize * 1200;
        let keep_from = keep_from.max(self.buf.len().saturating_sub(cap));
        if keep_from > 0 {
            self.buf.drain(..keep_from);
            self.origin += keep_from as u64;
        }
        out
    }
    pub fn reset(&mut self) {
        self.buf.clear();
        self.seen.clear();
        self.seen_bursts.clear();
        self.seen_sym.clear();
        self.open_at = None;
    }
}
