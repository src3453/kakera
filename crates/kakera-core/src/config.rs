//! Modem / protocol parameters. Everything here is public and documented:
//! amateur radio forbids encryption, so the whole format is open.

use serde::{Deserialize, Serialize};

/// How each lane carries its symbols.
///
/// * `Fsk2` / `Fsk4`: non-coherent FSK, 1 / 2 bits per symbol (tone spacing = `shift`).
/// * `Bpsk` / `Qpsk`: differential PSK on the lane centre frequency, 1 / 2 bits per
///   symbol. Differential, so no carrier phase recovery is needed.
/// * `Gmsk`: Gaussian-filtered MSK (BT = 0.5), 1 bit per symbol, constant envelope. The
///   lane carries centre +- baud/4; the receiver is a frequency discriminator.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Modulation {
    #[default]
    Fsk2,
    Fsk4,
    Bpsk,
    Qpsk,
    Gmsk,
}

impl Modulation {
    pub fn bits_per_symbol(self) -> usize {
        match self {
            Modulation::Fsk2 | Modulation::Bpsk | Modulation::Gmsk => 1,
            Modulation::Fsk4 | Modulation::Qpsk => 2,
        }
    }
    pub fn is_psk(self) -> bool {
        matches!(self, Modulation::Bpsk | Modulation::Qpsk)
    }
    /// Single-carrier (PSK / GMSK) modes: no separate FSK tones, the lane has one centre.
    pub fn is_carrier(self) -> bool {
        matches!(self, Modulation::Bpsk | Modulation::Qpsk | Modulation::Gmsk)
    }
    /// Number of FSK tones per lane (1 for PSK: just the carrier).
    pub fn tones(self) -> usize {
        match self {
            Modulation::Fsk2 => 2,
            Modulation::Fsk4 => 4,
            _ => 1,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Modulation::Fsk2 => "fsk2",
            Modulation::Fsk4 => "fsk4",
            Modulation::Bpsk => "bpsk",
            Modulation::Qpsk => "qpsk",
            Modulation::Gmsk => "gmsk",
        }
    }
    pub fn from_name(s: &str) -> Option<Self> {
        match s {
            "fsk2" | "fsk" | "2fsk" => Some(Modulation::Fsk2),
            "fsk4" | "4fsk" => Some(Modulation::Fsk4),
            "bpsk" => Some(Modulation::Bpsk),
            "qpsk" => Some(Modulation::Qpsk),
            "gmsk" => Some(Modulation::Gmsk),
            _ => None,
        }
    }
}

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
    /// FSK tone spacing, Hz (also the analogue-mode deviation). `baud` gives orthogonal
    /// non-coherent tones (MSK-like). Unused by the digital PSK modes.
    pub shift: f32,
    /// Reed-Solomon data bytes per frame (k). k + parity <= 255.
    pub frame_data: usize,
    /// Reed-Solomon parity bytes per frame (corrects parity/2 byte errors).
    pub frame_parity: usize,
    /// Preamble tone length in symbols.
    pub preamble_symbols: usize,
    /// Max tuning error the receiver searches (Hz, +/-).
    pub max_freq_offset: f32,
    /// Lane modulation. Old settings files without this field mean `Fsk2`.
    #[serde(default)]
    pub modulation: Modulation,
}

impl ModemConfig {
    pub fn bits_per_symbol(&self) -> usize {
        self.modulation.bits_per_symbol()
    }
    /// Frequency of FSK tone `idx` (0 = lowest) of `lane`.
    pub fn tone(&self, lane: usize, idx: usize) -> f32 {
        let n = self.modulation.tones() as f32;
        self.center(lane) + (idx as f32 - (n - 1.0) / 2.0) * self.shift
    }
    pub fn samples_per_symbol(&self) -> usize {
        (self.sample_rate / self.baud) as usize
    }
    pub fn center(&self, lane: usize) -> f32 {
        self.first_center + lane as f32 * self.lane_spacing
    }
    /// The tone used for the preamble: the top FSK tone, or the PSK carrier.
    pub fn mark(&self, lane: usize) -> f32 {
        match self.modulation {
            Modulation::Bpsk | Modulation::Qpsk => self.center(lane),
            Modulation::Gmsk => self.center(lane) + self.baud as f32 / 4.0,
            m => self.tone(lane, m.tones() - 1),
        }
    }
    /// A frequency that is idle during the preamble (noise reference): the bottom FSK
    /// tone, or for PSK the point half-way to the next lane.
    pub fn space(&self, lane: usize) -> f32 {
        match self.modulation {
            Modulation::Bpsk | Modulation::Qpsk | Modulation::Gmsk => self.center(lane) + self.lane_spacing / 2.0,
            _ => self.tone(lane, 0),
        }
    }
    /// Occupied audio band (approx., Carson-ish: tone span + 2*baud per lane; PSK: +-baud).
    pub fn occupied_band(&self) -> (f32, f32) {
        let half = match self.modulation {
            Modulation::Bpsk | Modulation::Qpsk | Modulation::Gmsk => self.baud as f32,
            m => self.shift * (m.tones() - 1) as f32 / 2.0 + self.baud as f32,
        };
        (self.center(0) - half, self.center(self.lanes - 1) + half)
    }
    /// Symbols of the 0101.. + burst-sync tail (48 bits) after the preamble.
    pub fn tail_symbols(&self) -> usize {
        48 / self.bits_per_symbol()
    }
    pub fn frame_symbols(&self) -> usize {
        (crate::frame::SYNC_BITS + 8 * (self.frame_data + self.frame_parity)) / self.bits_per_symbol()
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
        match self.modulation {
            Modulation::Bpsk | Modulation::Qpsk | Modulation::Gmsk => {
                if self.lane_spacing < 2.0 * self.baud as f32 {
                    return Err("lane_spacing must be >= 2 * baud for PSK / GMSK".into());
                }
            }
            m => {
                let span = self.shift * (m.tones() - 1) as f32;
                if self.lane_spacing < span + self.baud as f32 {
                    return Err("lane_spacing too small for tone span + baud".into());
                }
            }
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
            modulation: Modulation::Fsk2,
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
            modulation: Modulation::Fsk2,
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
            modulation: Modulation::Fsk2,
        }
    }
    /// SSB with 4FSK: 2 bits/symbol, tones `shift` apart, so fewer (wider) lanes.
    pub fn preset_ssb_fsk4() -> Self {
        Self { lane_spacing: 400.0, lanes: 5, modulation: Modulation::Fsk4, ..Self::preset_ssb() }
    }
    /// SSB with differential BPSK: carriers 3 baud apart.
    pub fn preset_ssb_bpsk() -> Self {
        Self { modulation: Modulation::Bpsk, ..Self::preset_ssb() }
    }
    /// SSB with differential QPSK: carriers 3 baud apart.
    pub fn preset_ssb_qpsk() -> Self {
        Self { modulation: Modulation::Qpsk, ..Self::preset_ssb() }
    }
    /// SSB with GMSK: constant envelope (no amplitude dips), 1 bit/symbol like BPSK.
    pub fn preset_ssb_gmsk() -> Self {
        Self { modulation: Modulation::Gmsk, ..Self::preset_ssb() }
    }
    /// Conventional single-carrier modem for comparison: one lane, 1200 baud differential
    /// QPSK centred at 1.5 kHz (about 2.4 kHz wide). Fast (2400 bit/s raw), but a narrow
    /// interferer or fade hits the only carrier, where the multi-lane presets lose one lane.
    pub fn preset_ssb_single() -> Self {
        Self {
            sample_rate: 48000,
            baud: 1200,
            first_center: 1500.0,
            lane_spacing: 2400.0,
            lanes: 1,
            shift: 100.0,
            frame_data: 128,
            frame_parity: 32,
            preamble_symbols: 480,
            max_freq_offset: 150.0,
            modulation: Modulation::Qpsk,
        }
    }
    /// As `ssb-single` but differential BPSK (half the rate, ~3 dB more noise margin).
    pub fn preset_ssb_single_bpsk() -> Self {
        Self { modulation: Modulation::Bpsk, ..Self::preset_ssb_single() }
    }
    /// Experimental: like `ssb` but without Reed-Solomon. Frames are protected by the
    /// CRC-32 only, so one bit error loses the whole frame (the UI shows which tiles).
    pub fn preset_ssb_noecc() -> Self {
        Self { frame_data: 160, frame_parity: 0, ..Self::preset_ssb() }
    }
    pub fn preset(name: &str) -> Option<Self> {
        match name {
            "ssb-fsk4" => Some(Self::preset_ssb_fsk4()),
            "ssb-bpsk" => Some(Self::preset_ssb_bpsk()),
            "ssb-qpsk" => Some(Self::preset_ssb_qpsk()),
            "ssb-gmsk" => Some(Self::preset_ssb_gmsk()),
            "ssb-single" => Some(Self::preset_ssb_single()),
            "ssb-single-bpsk" => Some(Self::preset_ssb_single_bpsk()),
            "ssb-noecc" => Some(Self::preset_ssb_noecc()),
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
