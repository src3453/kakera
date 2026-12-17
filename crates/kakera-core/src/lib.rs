//! kakera — open digital SSTV: tile fragments sent over parallel narrow FSK lanes.
//! No encryption anywhere; the format is fully specified in docs/PROTOCOL.md.

pub mod analog;
pub mod codec;
pub mod config;
pub mod frame;
pub mod modem;
pub mod order;
pub mod station_id;
pub mod stream;

use codec::Codec;
use config::{ImageConfig, ModemConfig};
use frame::{Body, Frame, Header, Nak};
use image::RgbImage;
use std::collections::BTreeSet;

#[derive(Debug, Clone, serde::Serialize)]
pub struct TxInfo {
    pub tiles: usize,
    pub slots: usize,
    pub seconds: f32,
    pub net_bps: f32,
    pub band_hz: (f32, f32),
}

fn header_frame(session: u16, h: &Header) -> Frame {
    Frame { session, body: Body::Header(h.clone()) }
}

/// Spread frames round-robin over the usable lanes; slot 0 is the header on every lane.
/// Lanes in `avoid` (bit mask, e.g. reported bad by the receiver) only carry fill frames.
fn layout(cfg: &ModemConfig, session: u16, mut header: Header, frames: Vec<Frame>, avoid: u64) -> Vec<Vec<Frame>> {
    let mut usable: Vec<usize> = (0..cfg.lanes).filter(|l| avoid >> l & 1 == 0).collect();
    if usable.is_empty() {
        usable = (0..cfg.lanes).collect();
    }
    let slots = 1 + frames.len().div_ceil(usable.len());
    header.burst_frames = slots as u16;
    let mut lanes: Vec<Vec<Frame>> = (0..cfg.lanes).map(|_| vec![header_frame(session, &header)]).collect();
    let mut it = frames.into_iter();
    for _ in 1..slots {
        for (l, lane) in lanes.iter_mut().enumerate() {
            let f = if usable.contains(&l) { it.next() } else { None };
            lane.push(f.unwrap_or(Frame { session, body: Body::Fill }));
        }
    }
    lanes
}

/// Tiles encoded for transmission plus what the receiver will reconstruct from them.
pub struct Prepared {
    pub header: Header,
    pub tiles: Vec<(u16, Vec<u8>)>,
    /// What a receiver shows when every fragment arrives (lossy codec preview).
    pub preview: RgbImage,
}

/// Encode an image into tile fragments (no audio yet).
pub fn prepare_image(src: &RgbImage, callsign: &str, comment: &str, icfg: &ImageConfig, mcfg: &ModemConfig) -> Result<Prepared, String> {
    mcfg.validate()?;
    let mut img = src.clone();
    if icfg.overlay_callsign {
        station_id::overlay_text(&mut img, callsign);
    }
    let c = icfg.codec;
    let (tx, ty) = (codec::tiles_x(img.width(), c), codec::tiles_y(img.height(), c));
    if img.width() > 0xFFFF || img.height() > 0xFFFF || tx * ty > 0xFFFE {
        return Err("image too large".into());
    }
    let analog = c == Codec::Analog;
    // analogue scans are always sent in raster order (the receiver derives positions from the sequence)
    let order = if analog { (0..tx * ty).collect() } else { order::tile_order(&icfg.order, tx, ty) };
    let cap = frame::tile_capacity(mcfg.frame_data).min(255);
    let tiles: Vec<(u16, Vec<u8>)> =
        order.iter().map(|&i| (i as u16, codec::encode_tile(&img, c, i, icfg.quality, cap))).collect();
    let mut preview = RgbImage::from_pixel(img.width(), img.height(), image::Rgb([64, 64, 64]));
    if analog {
        let data: Vec<Vec<u8>> = tiles.iter().map(|(_, d)| d.clone()).collect();
        preview = analog::preview(&img, &data);
    } else {
        for (id, d) in &tiles {
            codec::decode_tile(d, c, *id as u32, &mut preview);
        }
    }
    let header = Header {
        callsign: callsign.into(),
        width: img.width() as u16,
        height: img.height() as u16,
        codec: c,
        tiles: (tx * ty) as u16,
        burst_frames: 0,
        comment: comment.into(),
    };
    Ok(Prepared { header, tiles, preview })
}

/// Modulate prepared tiles. `avoid_lanes`: bit mask of lanes to leave empty.
pub fn modulate_prepared(p: &Prepared, session: u16, mcfg: &ModemConfig, avoid_lanes: u64) -> (Vec<f32>, TxInfo) {
    if p.header.codec == Codec::Analog {
        // header slot (digital, every lane) followed by the analogue unit slots
        let mut header = p.header.clone();
        header.burst_frames = 1;
        let lanes = layout(mcfg, session, header, vec![], 0);
        let data: Vec<Vec<u8>> = p.tiles.iter().map(|(_, d)| d.clone()).collect();
        let units = analog::build_units(&data);
        let audio = modem::modulate_ext(mcfg, &lanes, Some(&units));
        let info = TxInfo {
            tiles: p.tiles.len(),
            slots: 1 + analog::slot_count(p.tiles.len(), mcfg.lanes),
            seconds: audio.len() as f32 / mcfg.sample_rate as f32,
            net_bps: analog_bps(mcfg),
            band_hz: mcfg.occupied_band(),
        };
        return (audio, info);
    }
    let frames: Vec<Frame> = frame::pack_tiles(&p.tiles, mcfg.frame_data)
        .into_iter()
        .map(|t| Frame { session, body: Body::Tiles(t) })
        .collect();
    let lanes = layout(mcfg, session, p.header.clone(), frames, avoid_lanes);
    let audio = modem::modulate(mcfg, &lanes);
    let info = TxInfo {
        tiles: p.tiles.len(),
        slots: lanes[0].len(),
        seconds: audio.len() as f32 / mcfg.sample_rate as f32,
        net_bps: mcfg.net_bps(),
        band_hz: mcfg.occupied_band(),
    };
    (audio, info)
}

/// Analogue payload rate: pixels (8 bit scan samples) per second over all lanes.
pub fn analog_bps(mcfg: &ModemConfig) -> f32 {
    8.0 * mcfg.baud as f32 * mcfg.lanes as f32 * analog::UNIT_PIXELS as f32 / analog::UNIT_TOTAL as f32
}

/// Airtime estimate without synthesising audio.
pub fn estimate_seconds(p: &Prepared, mcfg: &ModemConfig, avoid_lanes: u64) -> f32 {
    if p.header.codec == Codec::Analog {
        let syms = mcfg.preamble_symbols + mcfg.tail_symbols() + mcfg.frame_symbols() + analog::symbols(p.tiles.len(), mcfg.lanes);
        return syms as f32 / mcfg.baud as f32;
    }
    let frames = frame::pack_tiles(&p.tiles, mcfg.frame_data).len();
    let usable = (0..mcfg.lanes).filter(|l| avoid_lanes >> l & 1 == 0).count().max(1);
    let slots = 1 + frames.div_ceil(usable);
    let syms = mcfg.preamble_symbols + mcfg.tail_symbols() + slots * mcfg.frame_symbols();
    syms as f32 / mcfg.baud as f32
}

/// Build the audio for one image burst.
pub fn transmit_image(
    src: &RgbImage,
    callsign: &str,
    comment: &str,
    session: u16,
    icfg: &ImageConfig,
    mcfg: &ModemConfig,
    avoid_lanes: u64,
) -> Result<(Vec<f32>, TxInfo), String> {
    let p = prepare_image(src, callsign, comment, icfg, mcfg)?;
    Ok(modulate_prepared(&p, session, mcfg, avoid_lanes))
}

/// Build a re-send request burst (receiver -> sender). Long lists are split over
/// several frames; with spare lanes every chunk is repeated (frequency diversity).
pub fn transmit_nak(from: &str, to: &str, session: u16, missing: Vec<u16>, bad_lanes: u64, mcfg: &ModemConfig) -> Vec<f32> {
    let ranges = frame::to_ranges(missing);
    let cap = frame::nak_capacity(mcfg.frame_data);
    let mut chunks: Vec<Vec<(u16, u16)>> = ranges.chunks(cap).map(|c| c.to_vec()).collect();
    if chunks.is_empty() {
        chunks.push(vec![]); // "nothing missing" = acknowledgement
    }
    let nak = |r: &Vec<(u16, u16)>| Frame {
        session,
        body: Body::Nak(Nak { from: from.into(), to: to.into(), bad_lanes, ranges: r.clone() }),
    };
    let slots = chunks.len().div_ceil(mcfg.lanes);
    let lanes: Vec<Vec<Frame>> = (0..mcfg.lanes)
        .map(|l| (0..slots).map(|s| nak(&chunks[(s * mcfg.lanes + l) % chunks.len()])).collect())
        .collect();
    modem::modulate(mcfg, &lanes)
}

/// Collects decoded frames (possibly over several bursts) into a picture.
#[derive(Default)]
pub struct Assembler {
    pub header: Option<Header>,
    pub session: Option<u16>,
    pub image: Option<RgbImage>,
    pub received: BTreeSet<u16>,
    pub naks: Vec<Nak>,
    pub frames_ok: usize,
    pub frames_lost: usize,
    /// (ok, lost) per lane for the most recent burst
    pub lane_stats: Vec<(u32, u32)>,
    planes: Option<analog::Planes>,
}

impl Assembler {
    fn lane(&mut self, lane: usize) -> &mut (u32, u32) {
        if self.lane_stats.len() <= lane {
            self.lane_stats.resize(lane + 1, (0, 0));
        }
        &mut self.lane_stats[lane]
    }
    pub fn feed(&mut self, ev: &modem::RxEvent) {
        match ev {
            modem::RxEvent::BurstStart { .. } => self.lane_stats.clear(),
            modem::RxEvent::Frame { frame, lane, .. } => {
                self.frames_ok += 1;
                if !matches!(frame.body, Body::Fill) {
                    self.lane(*lane).0 += 1;
                }
                match &frame.body {
                    Body::Header(h) => {
                        if self.session != Some(frame.session) || self.header.as_ref() != Some(h) {
                            let same_image = self.session == Some(frame.session)
                                && self.header.as_ref().is_some_and(|o| o.width == h.width && o.height == h.height);
                            if !same_image {
                                self.image = Some(RgbImage::from_pixel(h.width as u32, h.height as u32, image::Rgb([64, 64, 64])));
                                self.received.clear();
                                self.planes = (h.codec == Codec::Analog).then(|| analog::Planes::new(h.width as u32, h.height as u32));
                            }
                            self.session = Some(frame.session);
                            self.header = Some(h.clone());
                        }
                    }
                    Body::Tiles(t) => {
                        let (Some(h), Some(img)) = (&self.header, &mut self.image) else { return };
                        if self.session != Some(frame.session) {
                            return;
                        }
                        for (id, d) in t {
                            if *id < h.tiles && codec::decode_tile(d, h.codec, *id as u32, img) {
                                self.received.insert(*id);
                            }
                        }
                    }
                    Body::Nak(n) => self.naks.push(n.clone()),
                    Body::Fill => {}
                }
            }
            modem::RxEvent::Analog { lane, unit, data, .. } => {
                self.lane(*lane).0 += 1;
                if let (Some(p), Some(img)) = (&mut self.planes, &mut self.image) {
                    if let Some(t) = p.put_unit(*unit, data, img) {
                        self.received.insert(t as u16);
                    }
                }
            }
            modem::RxEvent::FrameLost { lane, .. } => {
                self.frames_lost += 1;
                self.lane(*lane).1 += 1;
            }
            _ => {}
        }
    }
    /// Lanes that lost more than half their frames in the last burst.
    pub fn bad_lanes(&self) -> u64 {
        self.lane_stats
            .iter()
            .enumerate()
            .filter(|(_, (ok, lost))| *lost > 0 && *lost * 2 > *ok + *lost)
            .fold(0u64, |m, (i, _)| m | 1 << i)
    }
    pub fn missing(&self) -> Vec<u16> {
        let Some(h) = &self.header else { return vec![] };
        (0..h.tiles).filter(|i| !self.received.contains(i)).collect()
    }
}

pub use codec::Codec as TileCodec;
pub fn codec_from_name(s: &str) -> Option<Codec> {
    match s {
        "dct16" => Some(Codec::Dct16),
        "raw8" => Some(Codec::Raw8),
        "analog" => Some(Codec::Analog),
        _ => None,
    }
}
