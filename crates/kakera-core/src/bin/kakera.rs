//! CLI for testing: tx / rx / nak / sim.
use kakera_core::{config::*, modem, order::Order, station_id, Assembler};
use std::collections::HashMap;

fn usage() -> ! {
    eprintln!(
        "usage:
  kakera tx  <image> <out.wav> --call CALL [--preset ssb|fm|cable|ssb-fsk4|ssb-bpsk|ssb-qpsk|ssb-gmsk|ssb-single|ssb-single-bpsk|ssb-noecc] [--mod fsk2|fsk4|bpsk|qpsk|gmsk] [--quality 1-100]
             [--codec dct16|raw8|analog] [--order raster|interleaved|center|random] [--only 1,5-9]
             [--session N] [--comment TEXT] [--voice] [--no-overlay] [--avoid-lanes 3,5]
  kakera rx  <in.wav> <out.png> [--preset ..]        decode, list missing tiles
  kakera nak <out.wav> --call MYCALL --to THEIRCALL --session N --missing 3,10-20 [--bad-lanes 3] [--preset ..]
  kakera sim <in.wav> <out.wav> [--snr dB] [--offset Hz] [--ppm N] [--notch Hz]   channel simulator"
    );
    std::process::exit(2)
}

fn parse(args: &[String]) -> (Vec<String>, HashMap<String, String>) {
    let mut pos = Vec::new();
    let mut opt = HashMap::new();
    let mut i = 0;
    while i < args.len() {
        if let Some(k) = args[i].strip_prefix("--") {
            let flag = matches!(k, "voice" | "no-overlay");
            if flag {
                opt.insert(k.to_string(), "1".to_string());
            } else {
                opt.insert(k.to_string(), args.get(i + 1).cloned().unwrap_or_else(|| usage()));
                i += 1;
            }
        } else {
            pos.push(args[i].clone());
        }
        i += 1;
    }
    (pos, opt)
}

fn ranges(s: &str) -> Vec<u16> {
    s.split(',')
        .filter(|p| !p.is_empty())
        .flat_map(|p| match p.split_once('-') {
            Some((a, b)) => (a.parse::<u16>().unwrap()..=b.parse::<u16>().unwrap()).collect::<Vec<_>>(),
            None => vec![p.parse().unwrap()],
        })
        .collect()
}
fn fmt_ranges(ids: &[u16]) -> String {
    kakera_core::frame::to_ranges(ids.to_vec())
        .iter()
        .map(|(s, c)| if *c == 1 { s.to_string() } else { format!("{}-{}", s, s + c - 1) })
        .collect::<Vec<_>>()
        .join(",")
}

fn lane_mask(s: Option<&String>) -> u64 {
    s.map(|s| s.split(',').filter(|p| !p.is_empty()).fold(0u64, |m, p| m | 1 << p.parse::<u32>().unwrap())).unwrap_or(0)
}
fn fmt_lanes(m: u64) -> String {
    (0..64).filter(|i| m >> i & 1 == 1).map(|i| i.to_string()).collect::<Vec<_>>().join(",")
}

fn read_wav(p: &str) -> (Vec<f32>, u32) {
    let mut r = hound::WavReader::open(p).expect("open wav");
    let spec = r.spec();
    let ch = spec.channels as usize;
    let s: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().map(|x| x.unwrap()).collect(),
        hound::SampleFormat::Int => {
            let m = (1u32 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|x| x.unwrap() as f32 / m).collect()
        }
    };
    (s.chunks(ch).map(|c| c[0]).collect(), spec.sample_rate)
}
fn write_wav(p: &str, x: &[f32], fs: u32) {
    let spec = hound::WavSpec { channels: 1, sample_rate: fs, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(p, spec).unwrap();
    for &v in x {
        w.write_sample((v.clamp(-1.0, 1.0) * 32767.0) as i16).unwrap();
    }
    w.finalize().unwrap();
}

/// Platform TTS. Windows: System.Speech (built in). Others: espeak-ng if installed.
fn tts(text: &str, fs: u32) -> Option<Vec<f32>> {
    let tmp = std::env::temp_dir().join(format!("kakera_id_{}.wav", std::process::id()));
    let path = tmp.to_string_lossy().replace('\'', "''");
    let ok = if cfg!(windows) {
        let ps = format!(
            "Add-Type -AssemblyName System.Speech; $s=New-Object System.Speech.Synthesis.SpeechSynthesizer; \
             $s.Rate=-1; $s.SetOutputToWaveFile('{path}'); $s.Speak('{}'); $s.Dispose()",
            text.replace('\'', "''")
        );
        std::process::Command::new("powershell").args(["-NoProfile", "-Command", &ps]).status().ok()?.success()
    } else {
        std::process::Command::new("espeak-ng").args(["-w", &tmp.to_string_lossy(), text]).status().ok()?.success()
    };
    if !ok {
        return None;
    }
    let (v, vfs) = read_wav(&tmp.to_string_lossy());
    let _ = std::fs::remove_file(&tmp);
    Some(station_id::resample(&v, vfs, fs))
}

fn modem_cfg(opt: &HashMap<String, String>) -> ModemConfig {
    let name = opt.get("preset").map(|s| s.as_str()).unwrap_or("ssb");
    let mut cfg = match ModemConfig::preset(name) {
        Some(c) => c,
        None => {
            // or a JSON file with a full ModemConfig
            let s = std::fs::read_to_string(name).unwrap_or_else(|_| usage());
            serde_json::from_str(&s).expect("bad modem config json")
        }
    };
    // --mod keeps the preset's lane layout; the layout must still fit the new modulation
    if let Some(m) = opt.get("mod") {
        cfg.modulation = kakera_core::config::Modulation::from_name(m).unwrap_or_else(|| usage());
        if let Err(e) = cfg.validate() {
            eprintln!("--mod {m} does not fit this layout: {e}");
            std::process::exit(2);
        }
    }
    cfg
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else { usage() };
    let (pos, opt) = parse(&args[1..]);
    let mcfg = modem_cfg(&opt);
    match cmd.as_str() {
        "tx" => {
            if pos.len() != 2 {
                usage()
            }
            let call = opt.get("call").unwrap_or_else(|| usage());
            let img = image::open(&pos[0]).expect("open image").to_rgb8();
            let mut icfg = ImageConfig::default();
            if let Some(q) = opt.get("quality") {
                icfg.quality = q.parse().unwrap();
            }
            if let Some(c) = opt.get("codec") {
                icfg.codec = kakera_core::codec_from_name(c).unwrap_or_else(|| usage());
            }
            icfg.order = match opt.get("order").map(|s| s.as_str()).unwrap_or("interleaved") {
                "raster" => Order::Raster,
                "interleaved" => Order::Interleaved,
                "center" => Order::CenterOut,
                "random" => Order::Random { seed: 1 },
                _ => usage(),
            };
            if let Some(l) = opt.get("only") {
                icfg.order = Order::List(ranges(l).into_iter().map(u32::from).collect());
            }
            icfg.overlay_callsign = !opt.contains_key("no-overlay");
            let session: u16 = opt.get("session").map(|s| s.parse().unwrap()).unwrap_or(1);
            let comment = opt.get("comment").cloned().unwrap_or_default();
            let (mut audio, info) =
                kakera_core::transmit_image(&img, call, &comment, session, &icfg, &mcfg, lane_mask(opt.get("avoid-lanes"))).unwrap_or_else(|e| {
                    eprintln!("{e}");
                    std::process::exit(1)
                });
            if opt.contains_key("voice") {
                let text = station_id::id_text(call);
                match tts(&text, mcfg.sample_rate) {
                    Some(v) => audio = station_id::wrap_with_voice(&audio, &v, mcfg.sample_rate, true, true),
                    None => eprintln!("warning: TTS unavailable, voice ID not added"),
                }
            }
            write_wav(&pos[1], &audio, mcfg.sample_rate);
            println!(
                "{} tiles, {} slots x {} lanes, data {:.1} s (total {:.1} s), net {:.0} bps, band {:.0}-{:.0} Hz",
                info.tiles,
                info.slots,
                mcfg.lanes,
                info.seconds,
                audio.len() as f32 / mcfg.sample_rate as f32,
                info.net_bps,
                info.band_hz.0,
                info.band_hz.1
            );
        }
        "rx" => {
            if pos.len() != 2 {
                usage()
            }
            let (x, fs) = read_wav(&pos[0]);
            let x = station_id::resample(&x, fs, mcfg.sample_rate);
            let ev = modem::demodulate(&mcfg, &x);
            let mut asm = Assembler::default();
            for e in &ev {
                match e {
                    modem::RxEvent::BurstStart { sample, freq_offset, snr_db } => println!(
                        "burst at {:.2} s, tuning offset {:+.1} Hz, preamble SNR {:.1} dB",
                        *sample as f32 / mcfg.sample_rate as f32,
                        freq_offset,
                        snr_db
                    ),
                    modem::RxEvent::BurstEnd { .. } => println!("burst end"),
                    _ => {}
                }
                asm.feed(e);
            }
            println!("frames ok {} / lost {}", asm.frames_ok, asm.frames_lost);
            let ls: Vec<String> = asm.lane_stats.iter().map(|(o, l)| format!("{o}/{}", o + l)).collect();
            println!("last burst per lane (ok/total): {}", ls.join(" "));
            if !asm.naks.is_empty() {
                // NAK chunks arrive on several lanes, possibly repeated: merge them
                let ids: Vec<u16> = asm.naks.iter().flat_map(|n| n.ranges.iter().flat_map(|(s, c)| *s..s + c)).collect();
                let bad = asm.naks.iter().fold(0u64, |m, n| m | n.bad_lanes);
                let n = &asm.naks[0];
                println!("NAK from {} to {}: re-send {} (bad lanes: {})", n.from, n.to, fmt_ranges(&ids), fmt_lanes(bad));
            }
            if let (Some(h), Some(img)) = (&asm.header, &asm.image) {
                println!(
                    "image {}x{} from {} (session {}) \"{}\": {}/{} tiles",
                    h.width,
                    h.height,
                    h.callsign,
                    asm.session.unwrap(),
                    h.comment,
                    asm.received.len(),
                    h.tiles
                );
                let m = asm.missing();
                if !m.is_empty() {
                    println!("missing: {}", fmt_ranges(&m));
                }
                if asm.bad_lanes() != 0 {
                    println!("bad lanes: {}", fmt_lanes(asm.bad_lanes()));
                }
                img.save(&pos[1]).unwrap();
            } else {
                println!("no image header decoded");
            }
        }
        "nak" => {
            if pos.len() != 1 {
                usage()
            }
            let g = |k: &str| opt.get(k).cloned().unwrap_or_else(|| usage());
            let a = kakera_core::transmit_nak(
                &g("call"),
                &g("to"),
                g("session").parse().unwrap(),
                ranges(opt.get("missing").map(|s| s.as_str()).unwrap_or("")),
                lane_mask(opt.get("bad-lanes")),
                &mcfg,
            );
            write_wav(&pos[0], &a, mcfg.sample_rate);
            println!("NAK burst {:.1} s", a.len() as f32 / mcfg.sample_rate as f32);
        }
        "sim" => {
            if pos.len() != 2 {
                usage()
            }
            let (x, fs) = read_wav(&pos[0]);
            let snr: f32 = opt.get("snr").map(|s| s.parse().unwrap()).unwrap_or(99.0);
            let off: f32 = opt.get("offset").map(|s| s.parse().unwrap()).unwrap_or(0.0);
            let ppm: f64 = opt.get("ppm").map(|s| s.parse().unwrap()).unwrap_or(0.0);
            let notch: Option<f32> = opt.get("notch").map(|s| s.parse().unwrap());
            let y = simulate(&x, fs, snr, off, ppm, notch);
            write_wav(&pos[1], &y, fs);
        }
        _ => usage(),
    }
}

/// Channel: frequency shift (SSB mistuning, via Hilbert-free single-sideband mixing
/// approximation using an analytic FFT), clock error, narrow interferer, AWGN
/// (SNR measured in the signal's occupied bandwidth -> reported against 3 kHz like SSB modes).
fn simulate(x: &[f32], fs: u32, snr_db: f32, off: f32, ppm: f64, notch: Option<f32>) -> Vec<f32> {
    use rustfft::{num_complex::Complex, FftPlanner};
    // frequency shift with analytic signal
    let n = x.len().next_power_of_two();
    let mut p = FftPlanner::<f32>::new();
    let mut b: Vec<Complex<f32>> = x.iter().map(|&v| Complex::new(v, 0.0)).chain(std::iter::repeat(Complex::new(0.0, 0.0))).take(n).collect();
    p.plan_fft_forward(n).process(&mut b);
    for (i, c) in b.iter_mut().enumerate() {
        if i == 0 || i == n / 2 {
        } else if i < n / 2 {
            *c *= 2.0;
        } else {
            *c = Complex::new(0.0, 0.0);
        }
    }
    p.plan_fft_inverse(n).process(&mut b);
    let mut y: Vec<f32> = (0..x.len())
        .map(|i| {
            let ph = std::f32::consts::TAU * off * (i as f32 / fs as f32);
            (b[i] * Complex::from_polar(1.0 / n as f32, ph)).re
        })
        .collect();
    // clock error: resample by (1 + ppm)
    if ppm != 0.0 {
        let to = (fs as f64 * (1.0 + ppm * 1e-6)).round() as u32;
        y = station_id::resample(&y, fs, to);
    }
    // interferer: continuous carrier as strong as the whole signal
    let sig_pow = y.iter().map(|v| v * v).sum::<f32>() / y.len() as f32;
    if let Some(f) = notch {
        let a = (2.0 * sig_pow).sqrt();
        for (i, v) in y.iter_mut().enumerate() {
            *v += a * (std::f32::consts::TAU * f * i as f32 / fs as f32).sin();
        }
    }
    // AWGN, SNR in 3 kHz bandwidth
    let noise_pow = sig_pow / 10f32.powf(snr_db / 10.0) * (fs as f32 / 2.0) / 3000.0;
    let sd = noise_pow.sqrt();
    let mut s: u64 = 0x2545F4914F6CDD1D;
    let mut rnd = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 11) as f32 / (1u64 << 53) as f32
    };
    for v in y.iter_mut() {
        let (u1, u2) = (rnd().max(1e-12), rnd());
        *v += sd * (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos();
    }
    let peak = y.iter().fold(0f32, |a, &v| a.max(v.abs()));
    if peak > 1.0 {
        y.iter_mut().for_each(|v| *v /= peak);
    }
    y
}
