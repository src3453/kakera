//! Application state: settings, the transmit path (encode -> voice ID -> PTT -> play)
//! and the receive path (sound card -> resampler -> streaming demodulator -> picture).

use crate::audio::{self, InputHandle};
use crate::ptt::{Ptt, PttConfig};
use crate::tts;
use image::RgbImage;
use kakera_core::config::{ImageConfig, ModemConfig};
use kakera_core::frame::{Body, Nak};
use kakera_core::modem::RxEvent;
use kakera_core::stream::{StreamResampler, StreamRx};
use kakera_core::{Assembler, Prepared, codec, station_id};
use rustfft::{FftPlanner, num_complex::Complex};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub callsign: String,
    pub comment: String,
    /// "ssb" | "fm" | "cable" | "custom"
    pub preset: String,
    pub modem: ModemConfig,
    pub image: ImageConfig,
    /// Source images are scaled to fit this box before encoding.
    pub max_width: u32,
    pub max_height: u32,
    pub input_device: Option<String>,
    pub output_device: Option<String>,
    /// Output level 0..1 (keep ALC quiet on SSB).
    pub tx_gain: f32,
    pub ptt: PttConfig,
    pub voice_before: bool,
    pub voice_after: bool,
    /// Empty: "This is <call>. <phonetics>. Digital image."
    pub voice_text: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            callsign: String::new(),
            comment: String::new(),
            preset: "ssb".into(),
            modem: ModemConfig::preset_ssb(),
            image: ImageConfig::default(),
            max_width: 320,
            max_height: 240,
            input_device: None,
            output_device: None,
            tx_gain: 0.5,
            ptt: PttConfig::default(),
            voice_before: true,
            voice_after: true,
            voice_text: String::new(),
        }
    }
}

#[derive(Clone, Serialize)]
pub struct LogEntry {
    pub id: u64,
    /// seconds since the app started
    pub t: f32,
    pub kind: &'static str,
    pub text: String,
}

#[derive(Clone, Serialize)]
pub struct NakInfo {
    pub from: String,
    pub session: u16,
    pub tiles: Vec<u16>,
    pub ranges: String,
    pub bad_lanes: Vec<usize>,
}

#[derive(Default)]
pub struct TxState {
    pub source: Option<RgbImage>,
    pub source_name: String,
    pub source_rev: u64,
    pub prepared: Option<Prepared>,
    pub prepared_key: String,
    pub preview_png: Vec<u8>,
    pub preview_rev: u64,
    pub session: u16,
    pub phase: String,
    pub error: Option<String>,
    pub incoming_nak: Option<NakInfo>,
}

pub struct RxState {
    pub stream: StreamRx,
    pub asm: Assembler,
    pub input: Option<InputHandle>,
    pub resampler: Option<StreamResampler>,
    pub image_rev: u64,
    pub receiving: bool,
    pub snr_db: Option<f32>,
    pub offset_hz: Option<f32>,
}

pub struct Shared {
    pub settings: Mutex<Settings>,
    pub tx: Mutex<TxState>,
    pub rx: Mutex<RxState>,
    pending: Mutex<Vec<f32>>,
    pub spectrum: Mutex<Vec<u8>>,
    /// decision points (i8 pairs, +-127 = +-1) and eye traces (i8, EYE_N per trace), newest last
    pub constellation: Mutex<VecDeque<u8>>,
    pub eye: Mutex<VecDeque<u8>>,
    pub level_db: Mutex<f32>,
    log: Mutex<VecDeque<LogEntry>>,
    log_id: AtomicUsize,
    started: Instant,
    pub transmitting: AtomicBool,
    pub tx_stop: AtomicBool,
    pub tx_pos: AtomicUsize,
    pub tx_total: AtomicUsize,
    config_path: Mutex<Option<PathBuf>>,
}

pub struct Engine {
    pub shared: Arc<Shared>,
}

/// Bins of the waterfall line returned by `spectrum`.
pub const SPECTRUM_BINS: usize = 512;
const SPECTRUM_FFT: usize = 8192;
const MAX_POINTS: usize = 2000;
const MAX_TRACES: usize = 60;

pub fn fmt_ranges(ids: &[u16]) -> String {
    kakera_core::frame::to_ranges(ids.to_vec())
        .iter()
        .map(|(s, c)| if *c == 1 { s.to_string() } else { format!("{}-{}", s, s + c - 1) })
        .collect::<Vec<_>>()
        .join(",")
}
fn lanes_of(mask: u64) -> Vec<usize> {
    (0..64).filter(|i| mask >> i & 1 == 1).collect()
}

impl Engine {
    pub fn start() -> Engine {
        let s = Settings::default();
        let shared = Arc::new(Shared {
            rx: Mutex::new(RxState {
                stream: StreamRx::new(s.modem.clone()),
                asm: Assembler::default(),
                input: None,
                resampler: None,
                image_rev: 0,
                receiving: false,
                snr_db: None,
                offset_hz: None,
            }),
            settings: Mutex::new(s),
            tx: Mutex::new(TxState { session: session_seed(), ..Default::default() }),
            pending: Mutex::new(Vec::new()),
            spectrum: Mutex::new(vec![0; SPECTRUM_BINS]),
            constellation: Mutex::new(VecDeque::new()),
            eye: Mutex::new(VecDeque::new()),
            level_db: Mutex::new(-120.0),
            log: Mutex::new(VecDeque::new()),
            log_id: AtomicUsize::new(0),
            started: Instant::now(),
            transmitting: AtomicBool::new(false),
            tx_stop: AtomicBool::new(false),
            tx_pos: AtomicUsize::new(0),
            tx_total: AtomicUsize::new(0),
            config_path: Mutex::new(None),
        });
        let w = shared.clone();
        std::thread::spawn(move || rx_worker(w));
        Engine { shared }
    }
}

fn session_seed() -> u16 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    (t.as_millis() & 0xFFFF) as u16
}

impl Shared {
    pub fn log(&self, kind: &'static str, text: impl Into<String>) {
        let id = self.log_id.fetch_add(1, Ordering::SeqCst) as u64 + 1;
        let mut l = self.log.lock().unwrap_or_else(|e| e.into_inner());
        l.push_back(LogEntry { id, t: self.started.elapsed().as_secs_f32(), kind, text: text.into() });
        while l.len() > 300 {
            l.pop_front();
        }
    }
    pub fn log_after(&self, after: u64) -> Vec<LogEntry> {
        self.log.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|e| e.id > after).cloned().collect()
    }

    // ------------------------------------------------------------ settings
    pub fn load_settings(&self, dir: PathBuf) {
        let path = dir.join("settings.json");
        if let Ok(s) = std::fs::read_to_string(&path) {
            if let Ok(v) = serde_json::from_str::<Settings>(&s) {
                self.apply_settings(v);
            }
        }
        *self.config_path.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
    }
    pub fn apply_settings(&self, mut s: Settings) {
        if let Some(p) = ModemConfig::preset(&s.preset) {
            s.modem = p;
        }
        s.callsign = s.callsign.trim().to_ascii_uppercase();
        let modem_changed = {
            let cur = self.settings.lock().unwrap_or_else(|e| e.into_inner());
            cur.modem != s.modem
        };
        *self.settings.lock().unwrap_or_else(|e| e.into_inner()) = s.clone();
        if modem_changed {
            let mut rx = self.rx.lock().unwrap_or_else(|e| e.into_inner());
            rx.stream = StreamRx::new(s.modem.clone());
            if let Some(inp) = &rx.input {
                let rate = inp.rate;
                rx.resampler = Some(StreamResampler::new(rate, s.modem.sample_rate));
            }
        }
        if let Some(p) = self.config_path.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(p, serde_json::to_string_pretty(&s).unwrap_or_default());
        }
    }

    // ------------------------------------------------------------ transmit side
    pub fn load_image(&self, path: &str) -> Result<(u32, u32), String> {
        let img = image::open(path).map_err(|e| e.to_string())?.to_rgb8();
        let name = PathBuf::from(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let mut tx = self.tx.lock().unwrap_or_else(|e| e.into_inner());
        let dims = img.dimensions();
        tx.source = Some(img);
        tx.source_name = name;
        tx.source_rev += 1;
        tx.session = tx.session.wrapping_add(1);
        tx.incoming_nak = None;
        Ok(dims)
    }

    /// Encode the current image with the current settings (cached).
    pub fn prepare(&self) -> Result<TxPreview, String> {
        let s = self.settings.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut tx = self.tx.lock().unwrap_or_else(|e| e.into_inner());
        let src = tx.source.as_ref().ok_or("画像が読み込まれていません")?;
        let key = format!(
            "{}|{}|{}|{}x{}|{}|{}",
            tx.source_rev,
            serde_json::to_string(&s.image).unwrap_or_default(),
            serde_json::to_string(&s.modem).unwrap_or_default(),
            s.max_width,
            s.max_height,
            s.callsign,
            s.comment
        );
        if tx.prepared_key != key || tx.prepared.is_none() {
            let img = fit(src, s.max_width, s.max_height);
            let call = if s.callsign.is_empty() { "NOCALL" } else { &s.callsign };
            let p = kakera_core::prepare_image(&img, call, &s.comment, &s.image, &s.modem)?;
            let mut png = Vec::new();
            p.preview
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            tx.preview_png = png;
            tx.preview_rev += 1;
            tx.prepared = Some(p);
            tx.prepared_key = key;
        }
        let p = tx.prepared.as_ref().unwrap();
        let bytes: usize = p.tiles.iter().map(|(_, d)| d.len()).sum();
        let band = s.modem.occupied_band();
        Ok(TxPreview {
            width: p.header.width as u32,
            height: p.header.height as u32,
            tiles: p.tiles.len(),
            bytes,
            seconds: kakera_core::estimate_seconds(p, &s.modem, 0),
            net_bps: s.modem.net_bps(),
            band_lo: band.0,
            band_hi: band.1,
            lanes: s.modem.lanes,
            preview_rev: tx.preview_rev,
            session: tx.session,
        })
    }

    /// Build the complete transmission (voice ID + data). `only`: re-send these tiles.
    pub fn build_image_audio(&self, only: Option<Vec<u16>>, avoid_lanes: u64) -> Result<Vec<f32>, String> {
        self.prepare()?;
        let s = self.settings.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if s.callsign.is_empty() {
            return Err("コールサインを設定してください".into());
        }
        let (audio, session) = {
            let tx = self.tx.lock().unwrap_or_else(|e| e.into_inner());
            let p = tx.prepared.as_ref().unwrap();
            let sub;
            let use_p = match &only {
                Some(ids) => {
                    sub = Prepared {
                        header: p.header.clone(),
                        tiles: p.tiles.iter().filter(|(id, _)| ids.contains(id)).cloned().collect(),
                        preview: RgbImage::new(1, 1),
                    };
                    &sub
                }
                None => p,
            };
            (kakera_core::modulate_prepared(use_p, tx.session, &s.modem, avoid_lanes).0, tx.session)
        };
        self.log(
            "tx",
            match &only {
                Some(ids) => format!("再送 {} タイル (セッション {session})", ids.len()),
                None => format!("送信 セッション {session}"),
            },
        );
        self.with_voice(&s, audio)
    }

    pub fn build_nak_audio(&self) -> Result<Vec<f32>, String> {
        let s = self.settings.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if s.callsign.is_empty() {
            return Err("コールサインを設定してください".into());
        }
        let (to, session, missing, bad) = {
            let rx = self.rx.lock().unwrap_or_else(|e| e.into_inner());
            let h = rx.asm.header.as_ref().ok_or("まだ画像ヘッダーを受信していません")?;
            if h.codec == codec::Codec::Analog {
                return Err("アナログ方式は誤り訂正も再送要求もありません".into());
            }
            (h.callsign.clone(), rx.asm.session.unwrap_or(0), rx.asm.missing(), rx.asm.bad_lanes())
        };
        self.log("tx", format!("再送要求 → {to}: {} タイル", missing.len()));
        let a = kakera_core::transmit_nak(&s.callsign, &to, session, missing, bad, &s.modem);
        self.with_voice(&s, a)
    }

    fn with_voice(&self, s: &Settings, data: Vec<f32>) -> Result<Vec<f32>, String> {
        if !(s.voice_before || s.voice_after) {
            return Ok(data);
        }
        let text = if s.voice_text.trim().is_empty() { station_id::id_text(&s.callsign) } else { s.voice_text.clone() };
        // Station ID is a legal requirement: refuse to transmit without it.
        let v = tts::speak(&text, s.modem.sample_rate).map_err(|e| format!("音声IDを生成できません: {e}"))?;
        Ok(station_id::wrap_with_voice(&data, &v, s.modem.sample_rate, s.voice_before, s.voice_after))
    }

    /// Key the rig and play. Blocks the calling thread.
    pub fn run_tx(&self, audio: Vec<f32>) -> Result<(), String> {
        let s = self.settings.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if self.transmitting.swap(true, Ordering::SeqCst) {
            return Err("送信中です".into());
        }
        self.tx_stop.store(false, Ordering::SeqCst);
        self.tx_pos.store(0, Ordering::SeqCst);
        self.tx_total.store(audio.len(), Ordering::SeqCst);
        let r = (|| {
            let _ptt = Ptt::key(&s.ptt)?;
            audio::play_blocking(
                s.output_device.clone(),
                &audio,
                s.modem.sample_rate,
                s.tx_gain.clamp(0.0, 1.0),
                &self.tx_stop,
                &self.tx_pos,
            )
        })();
        self.transmitting.store(false, Ordering::SeqCst);
        match &r {
            Ok(()) if self.tx_stop.load(Ordering::SeqCst) => self.log("tx", "送信を中止しました"),
            Ok(()) => self.log("tx", "送信完了"),
            Err(e) => self.log("error", e.clone()),
        }
        r
    }

    // ------------------------------------------------------------ receive side
    pub fn rx_start(self: &Arc<Self>) -> Result<String, String> {
        let dev = self.settings.lock().unwrap_or_else(|e| e.into_inner()).input_device.clone();
        self.rx.lock().unwrap_or_else(|e| e.into_inner()).input = None; // stop the previous stream first
        let me = self.clone();
        let h = audio::start_input(
            dev,
            Box::new(move |x: &[f32]| {
                let mut p = me.pending.lock().unwrap_or_else(|e| e.into_inner());
                if p.len() < 48000 * 30 {
                    p.extend_from_slice(x);
                }
            }),
        )?;
        let modem_rate = self.settings.lock().unwrap_or_else(|e| e.into_inner()).modem.sample_rate;
        let name = format!("{} ({} Hz)", h.name, h.rate);
        let mut rx = self.rx.lock().unwrap_or_else(|e| e.into_inner());
        rx.resampler = Some(StreamResampler::new(h.rate, modem_rate));
        rx.input = Some(h);
        drop(rx);
        self.log("info", format!("受信開始: {name}"));
        Ok(name)
    }
    pub fn rx_stop(&self) {
        let mut rx = self.rx.lock().unwrap_or_else(|e| e.into_inner());
        rx.input = None;
        rx.resampler = None;
        rx.receiving = false;
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
    pub fn rx_reset(&self) {
        let mut rx = self.rx.lock().unwrap_or_else(|e| e.into_inner());
        let cfg = self.settings.lock().unwrap_or_else(|e| e.into_inner()).modem.clone();
        rx.stream = StreamRx::new(cfg);
        rx.asm = Assembler::default();
        rx.image_rev += 1;
        rx.receiving = false;
        rx.snr_db = None;
        rx.offset_hz = None;
    }

    /// Decode a recording (WAV), e.g. made with another program.
    pub fn rx_decode_file(&self, path: &str) -> Result<(), String> {
        let mut r = hound::WavReader::open(path).map_err(|e| e.to_string())?;
        let spec = r.spec();
        let ch = spec.channels as usize;
        let s: Vec<f32> = match spec.sample_format {
            hound::SampleFormat::Float => r.samples::<f32>().filter_map(Result::ok).collect(),
            hound::SampleFormat::Int => {
                let m = (1u32 << (spec.bits_per_sample - 1)) as f32;
                r.samples::<i32>().filter_map(Result::ok).map(|x| x as f32 / m).collect()
            }
        };
        let mono: Vec<f32> = s.chunks(ch).map(|c| c[0]).collect();
        let cfg = self.settings.lock().unwrap_or_else(|e| e.into_inner()).modem.clone();
        let x = station_id::resample(&mono, spec.sample_rate, cfg.sample_rate);
        self.log("info", format!("ファイルを復号: {path}"));
        let ev = kakera_core::modem::demodulate(&cfg, &x);
        self.handle_events(ev);
        Ok(())
    }

    fn handle_events(&self, ev: Vec<RxEvent>) {
        let my_call = self.settings.lock().unwrap_or_else(|e| e.into_inner()).callsign.clone();
        let mut rx = self.rx.lock().unwrap_or_else(|e| e.into_inner());
        let mut naks: Vec<(u16, Nak)> = Vec::new();
        for e in &ev {
            let before_header = rx.asm.header.clone();
            let before_session = rx.asm.session;
            rx.asm.feed(e);
            match e {
                RxEvent::BurstStart { freq_offset, snr_db, .. } => {
                    rx.receiving = true;
                    self.constellation.lock().unwrap_or_else(|e| e.into_inner()).clear();
                    self.eye.lock().unwrap_or_else(|e| e.into_inner()).clear();
                    rx.snr_db = Some(*snr_db);
                    rx.offset_hz = Some(*freq_offset);
                    self.log("rx", format!("バースト検出 同調ずれ {freq_offset:+.0} Hz / SNR {snr_db:.0} dB"));
                }
                RxEvent::Frame { frame, .. } => match &frame.body {
                    Body::Header(h) => {
                        if before_header.as_ref().map(|b| (&b.callsign, b.width, b.height)) != Some((&h.callsign, h.width, h.height))
                            || before_session != Some(frame.session)
                        {
                            self.log(
                                "rx",
                                format!("画像 {} {}x{} ({} タイル) {}", h.callsign, h.width, h.height, h.tiles, h.comment),
                            );
                        }
                    }
                    Body::Tiles(_) => rx.image_rev += 1,
                    Body::Nak(n) => naks.push((frame.session, n.clone())),
                    Body::Fill => {}
                },
                RxEvent::FrameLost { .. } => {}
                RxEvent::Symbols { points, eye, .. } => {
                    let q = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8 as u8;
                    let mut c = self.constellation.lock().unwrap_or_else(|e| e.into_inner());
                    c.extend(points.iter().flat_map(|p| [q(p[0]), q(p[1])]));
                    let over = c.len().saturating_sub(MAX_POINTS * 2);
                    c.drain(..over);
                    let mut y = self.eye.lock().unwrap_or_else(|e| e.into_inner());
                    y.extend(eye.iter().map(|&v| q(v)));
                    let over = y.len().saturating_sub(MAX_TRACES * kakera_core::modem::EYE_N);
                    y.drain(..over);
                }
                RxEvent::Analog { .. } => rx.image_rev += 1,
                RxEvent::BurstEnd { .. } => {
                    rx.receiving = false;
                    let total = rx.asm.header.as_ref().map(|h| h.tiles).unwrap_or(0);
                    let bad = lanes_of(rx.asm.bad_lanes());
                    self.log(
                        "rx",
                        format!(
                            "バースト終了 {}/{} タイル{}",
                            rx.asm.received.len(),
                            total,
                            if bad.is_empty() { String::new() } else { format!(" / 不良レーン {bad:?}") }
                        ),
                    );
                }
            }
        }
        rx.image_rev += 1;
        drop(rx);
        // NAKs addressed to us: merge chunks of one request
        let mut tx = self.tx.lock().unwrap_or_else(|e| e.into_inner());
        for (session, n) in naks {
            if !my_call.is_empty() && !n.to.eq_ignore_ascii_case(&my_call) {
                continue;
            }
            let ids: Vec<u16> = n.ranges.iter().flat_map(|(s, c)| *s..s + c).collect();
            let entry = tx.incoming_nak.get_or_insert(NakInfo {
                from: n.from.clone(),
                session,
                tiles: vec![],
                ranges: String::new(),
                bad_lanes: vec![],
            });
            if entry.from != n.from || entry.session != session {
                *entry = NakInfo { from: n.from.clone(), session, tiles: vec![], ranges: String::new(), bad_lanes: vec![] };
            }
            let fresh = entry.tiles.is_empty();
            entry.tiles.extend(ids);
            entry.tiles.sort_unstable();
            entry.tiles.dedup();
            entry.ranges = fmt_ranges(&entry.tiles);
            let mut bl = entry.bad_lanes.iter().fold(0u64, |m, l| m | 1 << l);
            bl |= n.bad_lanes;
            entry.bad_lanes = lanes_of(bl);
            if fresh {
                self.log("rx", format!("{} から再送要求 (セッション {session})", n.from));
            }
        }
    }
}

#[derive(Serialize)]
pub struct TxPreview {
    pub width: u32,
    pub height: u32,
    pub tiles: usize,
    pub bytes: usize,
    pub seconds: f32,
    pub net_bps: f32,
    pub band_lo: f32,
    pub band_hi: f32,
    pub lanes: usize,
    pub preview_rev: u64,
    pub session: u16,
}

fn fit(img: &RgbImage, w: u32, h: u32) -> RgbImage {
    let (iw, ih) = img.dimensions();
    if iw <= w && ih <= h {
        return img.clone();
    }
    let k = (w as f32 / iw as f32).min(h as f32 / ih as f32);
    let (nw, nh) = (((iw as f32 * k).round() as u32).max(1), ((ih as f32 * k).round() as u32).max(1));
    image::imageops::resize(img, nw, nh, image::imageops::FilterType::Lanczos3)
}

fn rx_worker(sh: Arc<Shared>) {
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(SPECTRUM_FFT);
    let window: Vec<f32> =
        (0..SPECTRUM_FFT).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / SPECTRUM_FFT as f32).cos()).collect();
    let mut last_poll = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let chunk = std::mem::take(&mut *sh.pending.lock().unwrap_or_else(|e| e.into_inner()));
        if sh.transmitting.load(Ordering::SeqCst) {
            continue; // do not decode our own transmission
        }
        let mut rx = sh.rx.lock().unwrap_or_else(|e| e.into_inner());
        let Some(rs) = rx.resampler.as_mut() else { continue };
        let x = rs.process(&chunk);
        rx.stream.push(&x);
        // level + waterfall line
        let fs = rx.stream.cfg.sample_rate as f32;
        let tail = rx.stream.tail(SPECTRUM_FFT);
        if !x.is_empty() {
            let n = x.len() as f32;
            let rms = (x.iter().map(|v| v * v).sum::<f32>() / n).sqrt();
            *sh.level_db.lock().unwrap_or_else(|e| e.into_inner()) = 20.0 * rms.max(1e-6).log10();
        }
        if tail.len() == SPECTRUM_FFT {
            let mut buf: Vec<Complex<f32>> = tail.iter().zip(&window).map(|(v, w)| Complex::new(v * w, 0.0)).collect();
            fft.process(&mut buf);
            let hi = spectrum_top(&rx.stream.cfg);
            let bins_per = (hi / fs * SPECTRUM_FFT as f32) / SPECTRUM_BINS as f32;
            let line: Vec<u8> = (0..SPECTRUM_BINS)
                .map(|i| {
                    let a = (i as f32 * bins_per) as usize;
                    let b = (((i + 1) as f32 * bins_per) as usize).max(a + 1);
                    let p = buf[a..b].iter().map(|c| c.norm_sqr()).fold(0f32, f32::max);
                    let db = 10.0 * (p / SPECTRUM_FFT as f32).max(1e-12).log10();
                    // map -100..-10 dB to 0..255
                    (((db + 100.0) / 90.0).clamp(0.0, 1.0) * 255.0) as u8
                })
                .collect();
            *sh.spectrum.lock().unwrap_or_else(|e| e.into_inner()) = line;
        }
        if last_poll.elapsed() >= Duration::from_millis(200) {
            last_poll = Instant::now();
            let ev = rx.stream.poll();
            drop(rx);
            if !ev.is_empty() {
                sh.handle_events(ev);
            }
        }
    }
}

/// Upper frequency of the waterfall (Hz).
pub fn spectrum_top(cfg: &ModemConfig) -> f32 {
    let (_, hi) = cfg.occupied_band();
    ((hi * 1.2 / 500.0).ceil() * 500.0).min(cfg.sample_rate as f32 / 2.0)
}

#[derive(Serialize)]
pub struct RxStatus {
    pub running: bool,
    pub device: Option<String>,
    pub receiving: bool,
    pub level_db: f32,
    pub snr_db: Option<f32>,
    pub offset_hz: Option<f32>,
    pub callsign: Option<String>,
    pub comment: Option<String>,
    pub width: u32,
    pub height: u32,
    pub session: Option<u16>,
    pub tiles: u32,
    pub tile_size: u32,
    /// analogue picture (no re-send requests possible)
    pub analog: bool,
    pub received: usize,
    pub missing: Vec<u16>,
    pub missing_ranges: String,
    pub bad_lanes: Vec<usize>,
    pub frames_ok: usize,
    pub frames_lost: usize,
    pub image_rev: u64,
    pub spectrum_top: f32,
    pub band_lo: f32,
    pub band_hi: f32,
    pub log: Vec<LogEntry>,
}

impl Shared {
    pub fn rx_status(&self, log_after: u64) -> RxStatus {
        let rx = self.rx.lock().unwrap_or_else(|e| e.into_inner());
        let h = rx.asm.header.as_ref();
        let missing = rx.asm.missing();
        let band = rx.stream.cfg.occupied_band();
        RxStatus {
            running: rx.input.is_some(),
            device: rx.input.as_ref().map(|i| format!("{} ({} Hz)", i.name, i.rate)),
            receiving: rx.receiving,
            level_db: *self.level_db.lock().unwrap_or_else(|e| e.into_inner()),
            snr_db: rx.snr_db,
            offset_hz: rx.offset_hz,
            callsign: h.map(|h| h.callsign.clone()),
            comment: h.map(|h| h.comment.clone()),
            width: h.map(|h| h.width as u32).unwrap_or(0),
            height: h.map(|h| h.height as u32).unwrap_or(0),
            session: rx.asm.session,
            tiles: h.map(|h| h.tiles as u32).unwrap_or(0),
            tile_size: h.map(|h| h.codec.tile_size()).unwrap_or(16),
            analog: h.is_some_and(|h| h.codec == codec::Codec::Analog),
            received: rx.asm.received.len(),
            missing_ranges: fmt_ranges(&missing),
            missing,
            bad_lanes: lanes_of(rx.asm.bad_lanes()),
            frames_ok: rx.asm.frames_ok,
            frames_lost: rx.asm.frames_lost,
            image_rev: rx.image_rev,
            spectrum_top: spectrum_top(&rx.stream.cfg),
            band_lo: band.0,
            band_hi: band.1,
            log: self.log_after(log_after),
        }
    }

    pub fn rx_png(&self) -> Vec<u8> {
        let rx = self.rx.lock().unwrap_or_else(|e| e.into_inner());
        let Some(img) = rx.asm.image.as_ref() else { return Vec::new() };
        let mut png = Vec::new();
        let _ = img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png);
        png
    }

    pub fn tiles_x(&self) -> u32 {
        let rx = self.rx.lock().unwrap_or_else(|e| e.into_inner());
        rx.asm.header.as_ref().map(|h| codec::tiles_x(h.width as u32, h.codec)).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// load -> prepare -> audio -> WAV -> decode, through the same paths the UI uses.
    #[test]
    fn engine_roundtrip_through_wav() {
        let dir = std::env::temp_dir().join(format!("kakera_engine_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("in.png");
        image::RgbImage::from_fn(200, 120, |x, y| image::Rgb([x as u8, y as u8 * 2, 128])).save(&src).unwrap();

        let e = Engine::start();
        let sh = e.shared.clone();
        let mut s = Settings::default();
        s.callsign = "ja1zzz".into();
        s.voice_before = false;
        s.voice_after = false;
        s.preset = "fm".into();
        sh.apply_settings(s);
        assert_eq!(sh.settings.lock().unwrap_or_else(|e| e.into_inner()).callsign, "JA1ZZZ");
        assert_eq!(sh.settings.lock().unwrap_or_else(|e| e.into_inner()).modem, ModemConfig::preset_fm());

        sh.load_image(src.to_str().unwrap()).unwrap();
        let p = sh.prepare().unwrap();
        assert_eq!((p.width, p.height), (200, 120));
        let audio = sh.build_image_audio(None, 0).unwrap();
        let wav = dir.join("tx.wav");
        let spec = hound::WavSpec { channels: 1, sample_rate: 48000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(&wav, spec).unwrap();
        for v in &audio {
            w.write_sample((v * 32767.0) as i16).unwrap();
        }
        w.finalize().unwrap();

        sh.rx_decode_file(wav.to_str().unwrap()).unwrap();
        let st = sh.rx_status(0);
        assert_eq!(st.callsign.as_deref(), Some("JA1ZZZ"));
        assert_eq!(st.tiles as usize, p.tiles);
        assert!(st.missing.is_empty(), "missing {}", st.missing_ranges);
        assert!(!sh.rx_png().is_empty());
        assert!(st.log.iter().any(|l| l.text.starts_with("バースト終了")));

        // a NAK addressed to us shows up as an incoming request
        let nak = kakera_core::transmit_nak("JA2YYY", "JA1ZZZ", p.session, vec![1, 2, 3, 40], 0b10, &ModemConfig::preset_fm());
        sh.handle_events(kakera_core::modem::demodulate(&ModemConfig::preset_fm(), &nak));
        let n = sh.tx.lock().unwrap_or_else(|e| e.into_inner()).incoming_nak.clone().unwrap();
        assert_eq!(n.from, "JA2YYY");
        assert_eq!(n.tiles, vec![1, 2, 3, 40]);
        assert_eq!(n.bad_lanes, vec![1]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
