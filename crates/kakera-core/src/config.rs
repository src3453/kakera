//! Modem / protocol parameters. Everything here is public and documented:
//! amateur radio forbids encryption, so the whole format is open.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ModemConfig {
    /// Audio sample rate (Hz).
    pub sample_rate: u32,
    /// Symbol rate of every lane (baud). Tone frequencies are placed on a grid of `baud` Hz.
    pub baud: u32,
    /// Lowest lane centre frequency (Hz).
    pub first_center: f32,
    /// Distance between lane centres (Hz).
    pub lane_spacing: f32,
    /// Number of parallel lanes (segments).
    pub lanes: usize,
    /// FSK shift (mark - space), Hz. `baud` gives orthogonal non-coherent tones (MSK-like).
    pub shift: f32,
    /// Reed-Solomon data bytes per frame (k). k + parity <= 255.
    pub frame_data: usize,
    /// Reed-Solomon parity bytes per frame (corrects parity/2 byte errors).
    pub frame_parity: usize,
    /// Preamble tone length in symbols.
    pub preamble_symbols: usize,
    /// Max tuning error the receiver searches (Hz, +/-).
    pub max_freq_offset: f32,
}

impl ModemConfig {
    pub fn samples_per_symbol(&self) -> usize {
        (self.sample_rate / self.baud) as usize
    }
    pub fn center(&self, lane: usize) -> f32 {
        self.first_center + lane as f32 * self.lane_spacing
    }
    pub fn mark(&self, lane: usize) -> f32 {
        self.center(lane) + self.shift / 2.0
    }
    pub fn space(&self, lane: usize) -> f32 {
        self.center(lane) - self.shift / 2.0
    }
    /// Occupied audio band (approx., Carson-ish: shift + 2*baud per lane).
    pub fn occupied_band(&self) -> (f32, f32) {
        let half = self.shift / 2.0 + self.baud as f32;
        (self.center(0) - half, self.center(self.lanes - 1) + half)
    }
    pub fn frame_symbols(&self) -> usize {
        crate::frame::SYNC_BITS + 8 * (self.frame_data + self.frame_parity)
    }
    /// Net payload bit rate (all lanes, after RS, before frame overhead headers).
    pub fn net_bps(&self) -> f32 {
        let raw = self.baud as f32 * self.lanes as f32;
        raw * (8 * self.frame_data) as f32 / self.frame_symbols() as f32
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.sample_rate % self.baud != 0 {
            return Err("sample_rate must be a multiple of baud".into());
        }
        if self.frame_data + self.frame_parity > 255 {
            return Err("frame_data + frame_parity must be <= 255".into());
        }
        if self.frame_data < 32 {
            return Err("frame_data must be >= 32".into());
        }
        if self.lanes == 0 || self.lanes > 64 {
            return Err("lanes must be 1..=64".into());
        }
        let (lo, hi) = self.occupied_band();
        if lo < 0.0 || hi > self.sample_rate as f32 / 2.0 {
            return Err(format!("band {lo:.0}..{hi:.0} Hz outside 0..Nyquist"));
        }
        if self.lane_spacing < self.shift + self.baud as f32 {
            return Err("lane_spacing too small for shift + baud".into());
        }
        Ok(())
    }

    /// SSB (HF): 2.1 kHz wide, robust.
    pub fn preset_ssb() -> Self {
        Self {
            sample_rate: 48000,
            baud: 100,
            first_center: 600.0,
            lane_spacing: 300.0,
            lanes: 7,
            shift: 100.0,
            frame_data: 128,
            frame_parity: 32,
            preamble_symbols: 48,
            max_freq_offset: 150.0,
        }
    }
    /// FM (V/UHF): uses up to ~3 kHz, faster symbols.
    pub fn preset_fm() -> Self {
        Self {
            sample_rate: 48000,
            baud: 200,
            first_center: 700.0,
            lane_spacing: 600.0,
            lanes: 4,
            shift: 200.0,
            frame_data: 160,
            frame_parity: 32,
            preamble_symbols: 64,
            max_freq_offset: 50.0,
        }
    }
    /// Direct audio cable: wide band, fast.
    pub fn preset_cable() -> Self {
        Self {
            sample_rate: 48000,
            baud: 400,
            first_center: 1200.0,
            lane_spacing: 1200.0,
            lanes: 14,
            shift: 400.0,
            frame_data: 200,
            frame_parity: 20,
            preamble_symbols: 64,
            max_freq_offset: 20.0,
        }
    }
    pub fn preset(name: &str) -> Option<Self> {
        match name {
            "ssb" => Some(Self::preset_ssb()),
            "fm" => Some(Self::preset_fm()),
            "cable" => Some(Self::preset_cable()),
            _ => None,
        }
    }
}

/// Image coding parameters chosen by the sender.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ImageConfig {
    pub codec: crate::codec::Codec,
    /// 1..=100, JPEG-like quality scale (DCT codec only).
    pub quality: u8,
    pub order: crate::order::Order,
    /// Burn the callsign into the image (visible station ID).
    pub overlay_callsign: bool,
}

impl Default for ImageConfig {
    fn default() -> Self {
        Self {
            codec: crate::codec::Codec::Dct16,
            quality: 50,
            order: crate::order::Order::Interleaved,
            overlay_callsign: true,
        }
    }
}
