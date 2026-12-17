//! Sound-card I/O (cpal). Streams live on their own threads because cpal
//! streams are not `Send` on every platform.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, StreamConfig};
use serde::Serialize;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

/// Rate the modem prefers; used when the device supports it.
pub const PREFERRED_RATE: u32 = 48_000;

#[derive(Serialize, Clone)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub default: bool,
}

#[derive(Serialize, Clone)]
pub struct DeviceList {
    pub inputs: Vec<DeviceInfo>,
    pub outputs: Vec<DeviceInfo>,
}

fn info(d: &cpal::Device, default_id: &Option<String>) -> Option<DeviceInfo> {
    let id = d.id().ok()?.to_string();
    let name = d.description().map(|x| x.name().to_string()).unwrap_or_else(|_| id.clone());
    Some(DeviceInfo { default: default_id.as_deref() == Some(id.as_str()), id, name })
}

pub fn list() -> DeviceList {
    let host = cpal::default_host();
    let din = host.default_input_device().and_then(|d| d.id().ok()).map(|i| i.to_string());
    let dout = host.default_output_device().and_then(|d| d.id().ok()).map(|i| i.to_string());
    DeviceList {
        inputs: host.input_devices().map(|it| it.filter_map(|d| info(&d, &din)).collect()).unwrap_or_default(),
        outputs: host.output_devices().map(|it| it.filter_map(|d| info(&d, &dout)).collect()).unwrap_or_default(),
    }
}

fn find(id: Option<&str>, input: bool) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    if let Some(id) = id.filter(|s| !s.is_empty()) {
        if let Ok(did) = cpal::DeviceId::from_str(id) {
            if let Some(d) = host.device_by_id(&did) {
                return Ok(d);
            }
        }
        return Err(format!("audio device not found: {id}"));
    }
    let d = if input { host.default_input_device() } else { host.default_output_device() };
    d.ok_or_else(|| "no default audio device".to_string())
}

/// Prefer 48 kHz in the device's native format; fall back to its default.
fn pick_config(dev: &cpal::Device, input: bool) -> Result<(StreamConfig, SampleFormat), String> {
    let def = if input { dev.default_input_config() } else { dev.default_output_config() }.map_err(|e| e.to_string())?;
    let ranges: Vec<cpal::SupportedStreamConfigRange> = if input {
        dev.supported_input_configs().map(|i| i.collect()).unwrap_or_default()
    } else {
        dev.supported_output_configs().map(|i| i.collect()).unwrap_or_default()
    };
    let fmt = def.sample_format();
    for r in ranges {
        if r.sample_format() == fmt && r.min_sample_rate() <= PREFERRED_RATE && r.max_sample_rate() >= PREFERRED_RATE {
            let c = r.with_sample_rate(PREFERRED_RATE);
            return Ok((c.config(), fmt));
        }
    }
    Ok((def.config(), fmt))
}

pub struct InputHandle {
    stop: Arc<AtomicBool>,
    pub rate: u32,
    pub name: String,
}
impl Drop for InputHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn build_in<T>(dev: &cpal::Device, cfg: StreamConfig, mut sink: Box<dyn FnMut(&[f32]) + Send>) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let ch = cfg.channels as usize;
    let mut mono = Vec::new();
    dev.build_input_stream::<T, _, _>(
        cfg,
        move |data: &[T], _| {
            mono.clear();
            // first channel only (rigs feed mono audio)
            mono.extend(data.chunks(ch).map(|c| f32::from_sample(c[0])));
            sink(&mono);
        },
        |e| eprintln!("input stream error: {e}"),
        None,
    )
    .map_err(|e| e.to_string())
}

/// Start capturing; `sink` receives mono samples at `InputHandle::rate`.
pub fn start_input(id: Option<String>, sink: Box<dyn FnMut(&[f32]) + Send>) -> Result<InputHandle, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let (tx, rx) = mpsc::channel::<Result<(u32, String), String>>();
    std::thread::spawn(move || {
        let r = (|| {
            let dev = find(id.as_deref(), true)?;
            let name = dev.description().map(|d| d.name().to_string()).unwrap_or_default();
            let (cfg, fmt) = pick_config(&dev, true)?;
            let rate = cfg.sample_rate;
            let stream = match fmt {
                SampleFormat::F32 => build_in::<f32>(&dev, cfg, sink)?,
                SampleFormat::I16 => build_in::<i16>(&dev, cfg, sink)?,
                SampleFormat::I32 => build_in::<i32>(&dev, cfg, sink)?,
                SampleFormat::U16 => build_in::<u16>(&dev, cfg, sink)?,
                f => return Err(format!("unsupported sample format {f:?}")),
            };
            stream.play().map_err(|e| e.to_string())?;
            Ok((stream, rate, name))
        })();
        match r {
            Ok((stream, rate, name)) => {
                let _ = tx.send(Ok((rate, name)));
                while !stop2.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                drop(stream);
            }
            Err(e) => {
                let _ = tx.send(Err(e));
            }
        }
    });
    let (rate, name) = rx.recv().map_err(|e| e.to_string())??;
    Ok(InputHandle { stop, rate, name })
}

fn build_out<T>(
    dev: &cpal::Device,
    cfg: StreamConfig,
    samples: Arc<Vec<f32>>,
    pos: Arc<AtomicUsize>,
    gain: f32,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let ch = cfg.channels as usize;
    dev.build_output_stream::<T, _, _>(
        cfg,
        move |out: &mut [T], _| {
            let mut p = pos.load(Ordering::Relaxed);
            for frame in out.chunks_mut(ch) {
                let v = samples.get(p).copied().unwrap_or(0.0) * gain;
                for s in frame.iter_mut() {
                    *s = T::from_sample(v);
                }
                p += 1;
            }
            pos.store(p, Ordering::Relaxed);
        },
        |e| eprintln!("output stream error: {e}"),
        None,
    )
    .map_err(|e| e.to_string())
}

/// Play `samples` (at `rate`) and block until done or `stop` is set.
/// `progress` receives the played position in units of the original samples.
pub fn play_blocking(
    id: Option<String>,
    samples: &[f32],
    rate: u32,
    gain: f32,
    stop: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<(), String> {
    let dev = find(id.as_deref(), false)?;
    let (cfg, fmt) = pick_config(&dev, false)?;
    let dev_rate = cfg.sample_rate;
    let data = Arc::new(kakera_core::station_id::resample(samples, rate, dev_rate));
    let pos = Arc::new(AtomicUsize::new(0));
    let stream = match fmt {
        SampleFormat::F32 => build_out::<f32>(&dev, cfg, data.clone(), pos.clone(), gain)?,
        SampleFormat::I16 => build_out::<i16>(&dev, cfg, data.clone(), pos.clone(), gain)?,
        SampleFormat::I32 => build_out::<i32>(&dev, cfg, data.clone(), pos.clone(), gain)?,
        SampleFormat::U16 => build_out::<u16>(&dev, cfg, data.clone(), pos.clone(), gain)?,
        f => return Err(format!("unsupported sample format {f:?}")),
    };
    stream.play().map_err(|e| e.to_string())?;
    let total = data.len();
    loop {
        let p = pos.load(Ordering::Relaxed).min(total);
        progress.store((p as u64 * rate as u64 / dev_rate as u64) as usize, Ordering::Relaxed);
        if p >= total || stop.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // let the device buffer drain before PTT is released
    if !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(250));
    }
    drop(stream);
    Ok(())
}
