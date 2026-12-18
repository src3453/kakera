//! Link-layer frames (one per lane per time slot).
//!
//! ```text
//! on air (per lane): SYNC(16 bits) | whiten( RS(k+p) ( payload[k] ) )
//! payload[k]:  [ver<<4 | type] [session u16] body... [CRC32 of all previous bytes]
//! ```
//! Whitening is a fixed, published LFSR sequence used only to keep bit
//! transitions dense. It is NOT encryption: anyone with this spec can decode.

use crate::codec::Codec;

pub const VERSION: u8 = 1;
pub const SYNC_BITS: usize = 16;
pub const FRAME_SYNC: u16 = 0x1ACF;
/// Burst sync after the preamble (CCSDS attached sync marker).
pub const BURST_SYNC: u32 = 0x1ACF_FC1D;
pub const CALL_LEN: usize = 10;
const OVERHEAD: usize = 3 + 4;

#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub callsign: String,
    pub width: u16,
    pub height: u16,
    pub codec: Codec,
    pub tiles: u16,
    /// Frames per lane in this burst, including this header frame.
    pub burst_frames: u16,
    pub comment: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Nak {
    pub from: String,
    pub to: String,
    /// Lanes the receiver could not decode (bit i = lane i). The sender avoids them on re-send.
    pub bad_lanes: u64,
    /// (first tile, count)
    pub ranges: Vec<(u16, u16)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Header(Header),
    Tiles(Vec<(u16, Vec<u8>)>),
    Nak(Nak),
    Fill,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub session: u16,
    pub body: Body,
}

fn put_call(v: &mut Vec<u8>, c: &str) {
    let mut b = [b' '; CALL_LEN];
    for (i, ch) in c.to_ascii_uppercase().bytes().take(CALL_LEN).enumerate() {
        b[i] = ch;
    }
    v.extend_from_slice(&b);
}
fn get_call(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim().to_string()
}

pub fn tile_capacity(k: usize) -> usize {
    k - OVERHEAD - 3
}

impl Frame {
    pub fn to_payload(&self, k: usize) -> Vec<u8> {
        let mut v = Vec::with_capacity(k);
        let ty = match &self.body {
            Body::Header(_) => 0,
            Body::Tiles(_) => 1,
            Body::Nak(_) => 2,
            Body::Fill => 3,
        };
        v.push(VERSION << 4 | ty);
        v.extend_from_slice(&self.session.to_be_bytes());
        match &self.body {
            Body::Header(h) => {
                put_call(&mut v, &h.callsign);
                v.extend_from_slice(&h.width.to_be_bytes());
                v.extend_from_slice(&h.height.to_be_bytes());
                v.push(h.codec as u8);
                v.extend_from_slice(&h.tiles.to_be_bytes());
                v.extend_from_slice(&h.burst_frames.to_be_bytes());
                let room = k - 4 - v.len() - 1;
                let c: Vec<u8> = h.comment.bytes().take(room).collect();
                v.push(c.len() as u8);
                v.extend_from_slice(&c);
            }
            Body::Tiles(t) => {
                for (id, d) in t {
                    v.extend_from_slice(&id.to_be_bytes());
                    v.push(d.len() as u8);
                    v.extend_from_slice(d);
                }
                if v.len() + 2 <= k - 4 {
                    v.extend_from_slice(&0xFFFFu16.to_be_bytes());
                }
            }
            Body::Nak(n) => {
                put_call(&mut v, &n.from);
                put_call(&mut v, &n.to);
                v.extend_from_slice(&n.bad_lanes.to_be_bytes());
                let max = (k - 4 - v.len() - 1) / 4;
                let r = &n.ranges[..n.ranges.len().min(max)];
                v.push(r.len() as u8);
                for (s, c) in r {
                    v.extend_from_slice(&s.to_be_bytes());
                    v.extend_from_slice(&c.to_be_bytes());
                }
            }
            Body::Fill => {}
        }
        assert!(v.len() <= k - 4, "frame body overflow");
        v.resize(k - 4, 0);
        let crc = crc32fast::hash(&v);
        v.extend_from_slice(&crc.to_be_bytes());
        v
    }

    pub fn from_payload(p: &[u8]) -> Option<Frame> {
        let k = p.len();
        let crc = u32::from_be_bytes(p[k - 4..].try_into().ok()?);
        if crc32fast::hash(&p[..k - 4]) != crc || p[0] >> 4 != VERSION {
            return None;
        }
        let session = u16::from_be_bytes([p[1], p[2]]);
        let b = &p[3..k - 4];
        let body = match p[0] & 15 {
            0 => {
                let n = b.get(19).copied()? as usize;
                Body::Header(Header {
                    callsign: get_call(&b[..CALL_LEN]),
                    width: u16::from_be_bytes([b[10], b[11]]),
                    height: u16::from_be_bytes([b[12], b[13]]),
                    codec: Codec::from_u8(b[14])?,
                    tiles: u16::from_be_bytes([b[15], b[16]]),
                    burst_frames: u16::from_be_bytes([b[17], b[18]]),
                    comment: String::from_utf8_lossy(b.get(20..20 + n)?).to_string(),
                })
            }
            1 => {
                let mut t = Vec::new();
                let mut i = 0;
                while i + 3 <= b.len() {
                    let id = u16::from_be_bytes([b[i], b[i + 1]]);
                    if id == 0xFFFF {
                        break;
                    }
                    let len = b[i + 2] as usize;
                    t.push((id, b.get(i + 3..i + 3 + len)?.to_vec()));
                    i += 3 + len;
                }
                Body::Tiles(t)
            }
            2 => {
                let bad_lanes = u64::from_be_bytes(b[20..28].try_into().ok()?);
                let n = b[28] as usize;
                let ranges = (0..n)
                    .map(|j| {
                        let o = 29 + 4 * j;
                        (u16::from_be_bytes([b[o], b[o + 1]]), u16::from_be_bytes([b[o + 2], b[o + 3]]))
                    })
                    .collect();
                Body::Nak(Nak { from: get_call(&b[..10]), to: get_call(&b[10..20]), bad_lanes, ranges })
            }
            3 => Body::Fill,
            _ => return None,
        };
        Some(Frame { session, body })
    }
}

/// Public whitening sequence (x^9 + x^5 + 1 LFSR, seed 0x1FF).
pub fn whiten(data: &mut [u8]) {
    let mut s: u16 = 0x1FF;
    for b in data.iter_mut() {
        let mut m = 0u8;
        for _ in 0..8 {
            let bit = ((s >> 8) ^ (s >> 4)) & 1;
            s = ((s << 1) | bit) & 0x1FF;
            m = (m << 1) | bit as u8;
        }
        *b ^= m;
    }
}

pub fn rs_encode(payload: &[u8], parity: usize) -> Vec<u8> {
    if parity == 0 {
        // experimental no-FEC mode: the frame CRC-32 is the only protection
        let mut cw = payload.to_vec();
        whiten(&mut cw);
        return cw;
    }
    let mut cw = reed_solomon::Encoder::new(parity).encode(payload).to_vec();
    whiten(&mut cw);
    cw
}

/// Returns corrected payload, or None if uncorrectable.
pub fn rs_decode(codeword: &[u8], parity: usize) -> Option<Vec<u8>> {
    let mut cw = codeword.to_vec();
    whiten(&mut cw);
    if parity == 0 {
        return Some(cw);
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        reed_solomon::Decoder::new(parity).correct(&mut cw, None).ok().map(|b| b.data().to_vec())
    }))
    .ok()
    .flatten()
}

/// Soft-decision front end for RS: try a plain decode first, then declare the
/// least reliable bytes (smallest |soft| bit) as erasures. Erasures cost one
/// parity byte each instead of two, roughly doubling the correctable damage
/// when the demodulator knows which bytes are doubtful.
pub fn rs_decode_soft(soft: &[f32], parity: usize) -> Option<Vec<u8>> {
    let bits: Vec<u8> = soft.iter().map(|&v| (v > 0.0) as u8).collect();
    let mut cw = bits_to_bytes(&bits);
    whiten(&mut cw);
    if parity == 0 {
        return Some(cw);
    }
    let dec = reed_solomon::Decoder::new(parity);
    let try_dec = |er: Option<&[u8]>| {
        let mut c = cw.clone();
        // reed-solomon 0.2.1 can panic (division by zero) on heavily corrupted
        // input instead of returning Err; treat that as uncorrectable.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            dec.correct(&mut c, er).ok().map(|b| b.data().to_vec())
        }))
        .ok()
        .flatten()
    };
    if let Some(d) = try_dec(None) {
        return Some(d);
    }
    let mut rel: Vec<(f32, u8)> = soft
        .chunks(8)
        .enumerate()
        .map(|(i, c)| (c.iter().fold(f32::MAX, |a, v| a.min(v.abs())), i as u8))
        .collect();
    rel.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    for n in [parity / 4, parity / 2, 3 * parity / 4, parity] {
        let er: Vec<u8> = rel[..n].iter().map(|r| r.1).collect();
        if let Some(d) = try_dec(Some(&er)) {
            return Some(d);
        }
    }
    None
}

pub fn bytes_to_bits(b: &[u8]) -> Vec<u8> {
    b.iter().flat_map(|x| (0..8).rev().map(move |i| (x >> i) & 1)).collect()
}
pub fn bits_to_bytes(b: &[u8]) -> Vec<u8> {
    b.chunks(8).map(|c| c.iter().fold(0u8, |a, &x| (a << 1) | x)).collect()
}

/// Group encoded tiles (in transmission order) greedily into frame bodies.
pub fn pack_tiles(tiles: &[(u16, Vec<u8>)], k: usize) -> Vec<Vec<(u16, Vec<u8>)>> {
    let cap = k - OVERHEAD;
    let mut out = Vec::new();
    let mut cur: Vec<(u16, Vec<u8>)> = Vec::new();
    let mut used = 0;
    for (id, d) in tiles {
        let need = 3 + d.len();
        if used + need > cap && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
            used = 0;
        }
        cur.push((*id, d.clone()));
        used += need;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Compress a list of tile indices into (start, count) ranges.
pub fn to_ranges(mut ids: Vec<u16>) -> Vec<(u16, u16)> {
    ids.sort_unstable();
    ids.dedup();
    let mut r: Vec<(u16, u16)> = Vec::new();
    for id in ids {
        match r.last_mut() {
            Some((s, c)) if *s as u32 + *c as u32 == id as u32 => *c += 1,
            _ => r.push((id, 1)),
        }
    }
    r
}

/// How many (start, count) ranges fit in one NAK frame.
pub fn nak_capacity(k: usize) -> usize {
    (k - OVERHEAD - 2 * CALL_LEN - 8 - 1) / 4
}
