use kakera_core::{config::*, modem, stream::*, Assembler};

fn card() -> image::RgbImage {
    image::RgbImage::from_fn(96, 64, |x, y| image::Rgb([(x * 2) as u8, (y * 3) as u8, ((x + y) % 256) as u8]))
}

fn noise(x: &mut [f32], sd: f32) {
    let mut s: u64 = 12345;
    for v in x.iter_mut() {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        let u1 = ((s >> 11) as f32 / (1u64 << 53) as f32).max(1e-9);
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        let u2 = (s >> 11) as f32 / (1u64 << 53) as f32;
        *v += sd * (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos();
    }
}

#[test]
fn offline_loopback_all_presets() {
    for name in ["ssb", "fm", "cable"] {
        let cfg = ModemConfig::preset(name).unwrap();
        let (mut a, _) =
            kakera_core::transmit_image(&card(), "JA1ZZZ", "t", 7, &ImageConfig::default(), &cfg, 0).unwrap();
        noise(&mut a, 0.02);
        let mut asm = Assembler::default();
        for e in modem::demodulate(&cfg, &a) {
            asm.feed(&e);
        }
        assert_eq!(asm.missing(), Vec::<u16>::new(), "preset {name}");
        assert_eq!(asm.header.unwrap().callsign, "JA1ZZZ");
    }
}

#[test]
fn streaming_matches_offline_and_resamples() {
    let cfg = ModemConfig::preset_fm();
    let (a, _) = kakera_core::transmit_image(&card(), "JA1ZZZ", "", 1, &ImageConfig::default(), &cfg, 0).unwrap();
    // pretend the sound card runs at 44.1 kHz, with silence around the burst
    let mut sig = vec![0f32; 30000];
    sig.extend(&a);
    sig.extend(vec![0f32; 30000]);
    let at44 = kakera_core::station_id::resample(&sig, 48000, 44100);
    let mut rs = StreamResampler::new(44100, 48000);
    let mut rx = StreamRx::new(cfg);
    let mut asm = Assembler::default();
    let mut ends = 0;
    for chunk in at44.chunks(4410) {
        rx.push(&rs.process(chunk));
        for e in rx.poll() {
            if matches!(e, modem::RxEvent::BurstEnd { .. }) {
                ends += 1;
            }
            asm.feed(&e);
        }
    }
    assert_eq!(asm.missing(), Vec::<u16>::new());
    assert_eq!(ends, 1);
    assert!(rx.buffered_seconds() < 10.0);
}

#[test]
fn nak_roundtrip() {
    let cfg = ModemConfig::preset_ssb();
    let missing: Vec<u16> = (0..400).step_by(3).collect(); // 134 ranges: needs several frames
    let a = kakera_core::transmit_nak("JA2YYY", "JA1ZZZ", 3, missing.clone(), 0b1000, &cfg);
    let mut asm = Assembler::default();
    for e in modem::demodulate(&cfg, &a) {
        asm.feed(&e);
    }
    let mut got: Vec<u16> = asm.naks.iter().flat_map(|n| n.ranges.iter().flat_map(|(s, c)| *s..s + c)).collect();
    got.sort();
    got.dedup();
    assert_eq!(got, missing);
    assert!(asm.naks.iter().all(|n| n.bad_lanes == 0b1000 && n.from == "JA2YYY"));
}

fn analog_cfg() -> ImageConfig {
    ImageConfig { codec: kakera_core::TileCodec::Analog, ..ImageConfig::default() }
}

/// Mean absolute error between what a perfect receiver shows and what was decoded.
fn mae(a: &image::RgbImage, b: &image::RgbImage) -> f32 {
    let s: u64 = a.as_raw().iter().zip(b.as_raw()).map(|(x, y)| (*x as i32 - *y as i32).unsigned_abs() as u64).sum();
    s as f32 / a.as_raw().len() as f32
}

#[test]
fn analog_loopback_all_presets() {
    let img = image::open(concat!(env!("CARGO_MANIFEST_DIR"), "/test/card.png")).map(|i| i.to_rgb8()).unwrap_or_else(|_| card());
    for name in ["ssb", "fm", "cable"] {
        let cfg = ModemConfig::preset(name).unwrap();
        let p = kakera_core::prepare_image(&img, "JA1ZZZ", "t", &analog_cfg(), &cfg).unwrap();
        let (mut a, _) = kakera_core::modulate_prepared(&p, 7, &cfg, 0);
        noise(&mut a, 0.14 / cfg.lanes as f32);
        let mut asm = Assembler::default();
        for e in modem::demodulate(&cfg, &a) {
            asm.feed(&e);
        }
        assert_eq!(asm.missing(), Vec::<u16>::new(), "preset {name}");
        let err = mae(&p.preview, asm.image.as_ref().unwrap());
        eprintln!("{name}: mae {err:.2}");
        assert!(err < 6.0, "preset {name}: mae {err}");
    }
}

#[test]
fn analog_streaming_with_clock_error() {
    let cfg = ModemConfig::preset_fm();
    let p = kakera_core::prepare_image(&card(), "JA1ZZZ", "", &analog_cfg(), &cfg).unwrap();
    let (a, _) = kakera_core::modulate_prepared(&p, 1, &cfg, 0);
    let mut sig = vec![0f32; 30000];
    sig.extend(&a);
    sig.extend(vec![0f32; 48000 * 6]); // the receiver re-polls every few seconds of new audio
    // sound card at 44.1 kHz that is 300 ppm fast
    let at = kakera_core::station_id::resample(&sig, 48000, 44100);
    let mut rs = StreamResampler::new(44113, 48000);
    let mut rx = StreamRx::new(cfg);
    let mut asm = Assembler::default();
    for chunk in at.chunks(4410) {
        rx.push(&rs.process(chunk));
        let ev = rx.poll();
        if std::env::var("KAKERA_DEBUG").is_ok() {
            eprintln!("POLL buffered {:.1}s events {}", rx.buffered_seconds(), ev.len());
        }
        for e in ev {
            asm.feed(&e);
        }
    }
    assert_eq!(asm.missing(), Vec::<u16>::new());
    let err = mae(&p.preview, asm.image.as_ref().unwrap());
    eprintln!("stream mae {err:.2}");
    assert!(err < 8.0, "mae {err}");
}

fn run_rx(cfg: &ModemConfig, a: &[f32]) -> Assembler {
    let mut asm = Assembler::default();
    for e in modem::demodulate(cfg, a) {
        asm.feed(&e);
    }
    asm
}

#[test]
fn new_modulations_loopback() {
    for name in ["ssb-fsk4", "ssb-bpsk", "ssb-qpsk", "ssb-gmsk", "ssb-single", "ssb-single-bpsk"] {
        let cfg = ModemConfig::preset(name).unwrap();
        cfg.validate().unwrap();
        let (mut a, _) =
            kakera_core::transmit_image(&card(), "JA1ZZZ", "t", 7, &ImageConfig::default(), &cfg, 0).unwrap();
        noise(&mut a, 0.02);
        let asm = run_rx(&cfg, &a);
        assert_eq!(asm.missing(), Vec::<u16>::new(), "preset {name}");
        assert_eq!(asm.header.unwrap().callsign, "JA1ZZZ");
    }
}

/// Tuning offset + sound-card clock error + noise, through the streaming receiver.
#[test]
fn new_modulations_offset_and_clock_error() {
    let mut bad = Vec::new();
    for name in ["ssb-fsk4", "ssb-bpsk", "ssb-qpsk", "ssb-gmsk", "ssb-single", "ssb-single-bpsk"] {
        let cfg = ModemConfig::preset(name).unwrap();
        let (a, _) = kakera_core::transmit_image(&card(), "JA1ZZZ", "", 1, &ImageConfig::default(), &cfg, 0).unwrap();
        // +37 Hz tuning error (analytic-signal frequency shift)
        let shifted = shift_hz(&a, 37.0, 48000.0);
        let mut sig = vec![0f32; 20000];
        sig.extend(&shifted);
        // the streaming receiver re-polls only after a few seconds of new audio
        sig.extend(vec![0f32; 48000 * 6]);
        noise(&mut sig, 0.03);
        let at = kakera_core::station_id::resample(&sig, 48000, 44100);
        let mut rs = StreamResampler::new(44113, 48000); // sound card 300 ppm fast
        let mut rx = StreamRx::new(cfg.clone());
        let mut asm = Assembler::default();
        for chunk in at.chunks(4410) {
            rx.push(&rs.process(chunk));
            for e in rx.poll() {
                asm.feed(&e);
            }
        }
        eprintln!("{name}: missing {:?}", asm.missing());
        if !asm.missing().is_empty() {
            bad.push(name);
        }
    }
    assert!(bad.is_empty(), "failed: {bad:?}");
}

/// Frequency-shift a real signal by `hz` (Hilbert via FFT).
fn shift_hz(x: &[f32], hz: f32, fs: f32) -> Vec<f32> {
    use rustfft::{num_complex::Complex, FftPlanner};
    let n = x.len().next_power_of_two();
    let mut b: Vec<Complex<f32>> = x.iter().map(|&v| Complex::new(v, 0.0)).collect();
    b.resize(n, Complex::new(0.0, 0.0));
    let mut p = FftPlanner::<f32>::new();
    p.plan_fft_forward(n).process(&mut b);
    for (i, v) in b.iter_mut().enumerate() {
        if i == 0 || i == n / 2 {
            continue;
        }
        *v = if i < n / 2 { *v * 2.0 } else { Complex::new(0.0, 0.0) };
    }
    p.plan_fft_inverse(n).process(&mut b);
    (0..x.len())
        .map(|i| {
            let z = b[i] / n as f32;
            let ph = std::f32::consts::TAU * hz * i as f32 / fs;
            z.re * ph.cos() - z.im * ph.sin()
        })
        .collect()
}

#[test]
fn noecc_preset_roundtrip() {
    let cfg = ModemConfig::preset("ssb-noecc").unwrap();
    assert_eq!(cfg.frame_parity, 0);
    let payload: Vec<u8> = (0..cfg.frame_data as u8).collect();
    let cw = kakera_core::frame::rs_encode(&payload, 0);
    assert_eq!(cw.len(), payload.len());
    assert_eq!(kakera_core::frame::rs_decode(&cw, 0).unwrap(), payload);
}

#[test]
fn noecc_modem_clean() {
    let cfg = ModemConfig::preset("ssb-noecc").unwrap();
    let run = |sd: f32| {
        let (mut a, _) =
            kakera_core::transmit_image(&card(), "JA1ZZZ", "t", 7, &ImageConfig::default(), &cfg, 0).unwrap();
        noise(&mut a, sd);
        let mut asm = Assembler::default();
        for e in modem::demodulate(&cfg, &a) {
            asm.feed(&e);
        }
        asm
    };
    assert_eq!(run(0.0).missing(), Vec::<u16>::new());
}
