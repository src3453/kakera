//! Station identification readable WITHOUT this software:
//! * the callsign burned into the picture (visible on any decoded image)
//! * a spoken ID (synthesised voice, ITU phonetic alphabet) sent in the clear
//!   before/after the data burst, so any listener on SSB/FM can identify the station.
//!
//! The voice itself is produced by the platform TTS (see the CLI / Tauri app);
//! this module builds the text and mixes the audio.

use image::{Rgb, RgbImage};

const FONT: &[(char, [u8; 7])] = &[
    ('0', [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E]),
    ('1', [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E]),
    ('2', [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F]),
    ('3', [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E]),
    ('4', [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02]),
    ('5', [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E]),
    ('6', [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E]),
    ('7', [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08]),
    ('8', [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E]),
    ('9', [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C]),
    ('A', [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11]),
    ('B', [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E]),
    ('C', [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E]),
    ('D', [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C]),
    ('E', [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F]),
    ('F', [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10]),
    ('G', [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F]),
    ('H', [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11]),
    ('I', [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E]),
    ('J', [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C]),
    ('K', [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11]),
    ('L', [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F]),
    ('M', [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11]),
    ('N', [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11]),
    ('O', [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E]),
    ('P', [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10]),
    ('Q', [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D]),
    ('R', [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11]),
    ('S', [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E]),
    ('T', [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04]),
    ('U', [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E]),
    ('V', [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04]),
    ('W', [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A]),
    ('X', [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11]),
    ('Y', [0x11, 0x11, 0x11, 0x0A, 0x04, 0x04, 0x04]),
    ('Z', [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F]),
    ('/', [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10]),
    ('-', [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00]),
    (' ', [0; 7]),
];

/// Burn `text` into the top-left corner (white on black box). Scale grows with image size.
pub fn overlay_text(img: &mut RgbImage, text: &str) {
    let scale = (img.width() / 160).max(1);
    let (cw, ch) = (6 * scale, 9 * scale);
    let text = text.to_ascii_uppercase();
    let w = (text.chars().count() as u32 * cw + 2 * scale).min(img.width());
    let h = ch.min(img.height());
    for y in 0..h {
        for x in 0..w {
            img.put_pixel(x, y, Rgb([0, 0, 0]));
        }
    }
    for (i, c) in text.chars().enumerate() {
        let Some((_, g)) = FONT.iter().find(|(k, _)| *k == c) else { continue };
        for (row, bits) in g.iter().enumerate() {
            for col in 0..5u32 {
                if bits >> (4 - col) & 1 == 1 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let x = scale + i as u32 * cw + col * scale + dx;
                            let y = scale + row as u32 * scale + dy;
                            if x < img.width() && y < img.height() {
                                img.put_pixel(x, y, Rgb([255, 255, 255]));
                            }
                        }
                    }
                }
            }
        }
    }
}

/// ITU phonetic spelling, e.g. "JA1ABC" -> "Juliett Alfa One Alfa Bravo Charlie".
pub fn phonetic(callsign: &str) -> String {
    callsign
        .to_ascii_uppercase()
        .chars()
        .filter_map(|c| {
            Some(match c {
                'A' => "Alfa", 'B' => "Bravo", 'C' => "Charlie", 'D' => "Delta", 'E' => "Echo",
                'F' => "Foxtrot", 'G' => "Golf", 'H' => "Hotel", 'I' => "India", 'J' => "Juliett",
                'K' => "Kilo", 'L' => "Lima", 'M' => "Mike", 'N' => "November", 'O' => "Oscar",
                'P' => "Papa", 'Q' => "Quebec", 'R' => "Romeo", 'S' => "Sierra", 'T' => "Tango",
                'U' => "Uniform", 'V' => "Victor", 'W' => "Whiskey", 'X' => "X-ray", 'Y' => "Yankee",
                'Z' => "Zulu", '0' => "Zero", '1' => "One", '2' => "Two", '3' => "Three",
                '4' => "Four", '5' => "Five", '6' => "Six", '7' => "Seven", '8' => "Eight",
                '9' => "Nine", '/' => "Stroke", '-' => "Dash",
                _ => return None,
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Default spoken ID text.
pub fn id_text(callsign: &str) -> String {
    format!("This is {}. {}. Digital image.", callsign.to_ascii_uppercase(), phonetic(callsign))
}

/// Band-limited resampling (windowed sinc, 32 taps). Used for TTS audio and for
/// sound cards that do not run at the modem rate (e.g. 44.1 kHz). Linear
/// interpolation is not good enough: it attenuates and aliases the upper lanes.
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() {
        return x.to_vec();
    }
    const HALF: isize = 16;
    let ratio = to as f64 / from as f64;
    let cutoff = ratio.min(1.0) * 0.97; // relative to input Nyquist
    let n = (x.len() as f64 * ratio) as usize;
    let pi = std::f64::consts::PI;
    (0..n)
        .map(|i| {
            let t = i as f64 / ratio;
            let c = t.floor() as isize;
            let mut acc = 0.0f64;
            for j in c - HALF + 1..=c + HALF {
                if j < 0 || j as usize >= x.len() {
                    continue;
                }
                let d = t - j as f64;
                let sinc = if d.abs() < 1e-9 { 1.0 } else { (pi * d * cutoff).sin() / (pi * d) };
                let w = 0.5 + 0.5 * (pi * d / HALF as f64).cos(); // Hann window
                acc += x[j as usize] as f64 * sinc * w;
            }
            acc as f32
        })
        .collect()
}

/// voice ID (normalised) + gap + data + gap + voice ID.
pub fn wrap_with_voice(data: &[f32], voice: &[f32], fs: u32, before: bool, after: bool) -> Vec<f32> {
    let peak = voice.iter().fold(0f32, |a, &x| a.max(x.abs())).max(1e-9);
    let v: Vec<f32> = voice.iter().map(|x| x * 0.8 / peak).collect();
    let gap = vec![0f32; (fs / 2) as usize];
    let mut out = Vec::new();
    if before {
        out.extend(&v);
        out.extend(&gap);
    }
    out.extend(data);
    if after {
        out.extend(&gap);
        out.extend(&v);
    }
    out
}
