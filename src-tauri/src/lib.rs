mod audio;
mod engine;
mod ptt;
mod tts;

use engine::{Engine, NakInfo, RxStatus, Settings, TxPreview};
use kakera_core::config::ModemConfig;
use serde::Serialize;
use std::sync::atomic::Ordering;
use tauri::ipc::Response;
use tauri::{Manager, State};

#[tauri::command]
fn get_settings(engine: State<'_, Engine>) -> Settings {
    engine.shared.settings.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[tauri::command]
fn set_settings(engine: State<'_, Engine>, settings: Settings) -> Result<Settings, String> {
    if settings.preset == "custom" {
        settings.modem.validate()?;
    }
    engine.shared.apply_settings(settings);
    Ok(engine.shared.settings.lock().unwrap_or_else(|e| e.into_inner()).clone())
}

#[derive(Serialize)]
struct PresetInfo {
    id: &'static str,
    modem: ModemConfig,
    net_bps: f32,
    band: (f32, f32),
}

#[tauri::command]
fn presets() -> Vec<PresetInfo> {
    ["ssb", "ssb-fsk4", "ssb-bpsk", "ssb-qpsk", "ssb-gmsk", "ssb-single", "ssb-single-bpsk", "ssb-noecc", "fm", "cable"]
        .into_iter()
        .map(|id| {
            let m = ModemConfig::preset(id).unwrap();
            PresetInfo { id, net_bps: m.net_bps(), band: m.occupied_band(), modem: m }
        })
        .collect()
}

#[tauri::command]
fn validate_modem(modem: ModemConfig) -> Result<(f32, (f32, f32)), String> {
    modem.validate()?;
    Ok((modem.net_bps(), modem.occupied_band()))
}

#[tauri::command]
async fn list_devices() -> audio::DeviceList {
    audio::list()
}

#[tauri::command]
fn list_serial_ports() -> Vec<String> {
    ptt::list_ports()
}

#[tauri::command]
fn voice_id_text(engine: State<'_, Engine>) -> String {
    let s = engine.shared.settings.lock().unwrap_or_else(|e| e.into_inner());
    if s.voice_text.trim().is_empty() { kakera_core::station_id::id_text(&s.callsign) } else { s.voice_text.clone() }
}

// ---------------------------------------------------------------- transmit

#[tauri::command]
async fn load_image(engine: State<'_, Engine>, path: String) -> Result<(u32, u32), String> {
    engine.shared.load_image(&path)
}

#[tauri::command]
async fn tx_prepare(engine: State<'_, Engine>) -> Result<TxPreview, String> {
    let sh = engine.shared.clone();
    tauri::async_runtime::spawn_blocking(move || sh.prepare()).await.map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_tx_preview(engine: State<'_, Engine>) -> Response {
    Response::new(engine.shared.tx.lock().unwrap_or_else(|e| e.into_inner()).preview_png.clone())
}

/// Start transmitting in the background. `only` = re-send these tiles, `avoid_lanes` = lanes to skip.
#[tauri::command]
fn transmit(engine: State<'_, Engine>, only: Option<Vec<u16>>, avoid_lanes: Option<Vec<usize>>) -> Result<(), String> {
    if engine.shared.transmitting.load(Ordering::SeqCst) {
        return Err("送信中です".into());
    }
    let mask = avoid_lanes.unwrap_or_default().iter().fold(0u64, |m, l| m | 1 << l);
    let sh = engine.shared.clone();
    std::thread::spawn(move || {
        sh.tx.lock().unwrap_or_else(|e| e.into_inner()).phase = "準備中".into();
        let r = sh.build_image_audio(only.clone(), mask).and_then(|a| {
            sh.tx.lock().unwrap_or_else(|e| e.into_inner()).phase = "送信中".into();
            sh.run_tx(a)
        });
        let mut tx = sh.tx.lock().unwrap_or_else(|e| e.into_inner());
        tx.phase.clear();
        tx.error = r.err();
        if only.is_some() && tx.error.is_none() {
            tx.incoming_nak = None;
        }
    });
    Ok(())
}

#[tauri::command]
fn send_nak(engine: State<'_, Engine>) -> Result<(), String> {
    if engine.shared.transmitting.load(Ordering::SeqCst) {
        return Err("送信中です".into());
    }
    let sh = engine.shared.clone();
    std::thread::spawn(move || {
        sh.tx.lock().unwrap_or_else(|e| e.into_inner()).phase = "再送要求".into();
        let r = sh.build_nak_audio().and_then(|a| sh.run_tx(a));
        let mut tx = sh.tx.lock().unwrap_or_else(|e| e.into_inner());
        tx.phase.clear();
        tx.error = r.err();
    });
    Ok(())
}

#[tauri::command]
fn stop_tx(engine: State<'_, Engine>) {
    engine.shared.tx_stop.store(true, Ordering::SeqCst);
}

#[tauri::command]
async fn save_tx_wav(engine: State<'_, Engine>, path: String) -> Result<f32, String> {
    let sh = engine.shared.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let a = sh.build_image_audio(None, 0)?;
        let fs = sh.settings.lock().unwrap_or_else(|e| e.into_inner()).modem.sample_rate;
        write_wav(&path, &a, fs)?;
        sh.log("info", format!("WAV に保存: {path}"));
        Ok(a.len() as f32 / fs as f32)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn write_wav(path: &str, x: &[f32], fs: u32) -> Result<(), String> {
    let spec = hound::WavSpec { channels: 1, sample_rate: fs, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?;
    for &v in x {
        w.write_sample((v.clamp(-1.0, 1.0) * 32767.0) as i16).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())
}

#[derive(Serialize)]
struct TxStatus {
    transmitting: bool,
    phase: String,
    progress: f32,
    seconds_total: f32,
    session: u16,
    error: Option<String>,
    incoming_nak: Option<NakInfo>,
    source_name: String,
}

#[tauri::command]
fn get_tx_status(engine: State<'_, Engine>) -> TxStatus {
    let sh = &engine.shared;
    let fs = sh.settings.lock().unwrap_or_else(|e| e.into_inner()).modem.sample_rate as f32;
    let total = sh.tx_total.load(Ordering::Relaxed);
    let pos = sh.tx_pos.load(Ordering::Relaxed);
    let tx = sh.tx.lock().unwrap_or_else(|e| e.into_inner());
    TxStatus {
        transmitting: sh.transmitting.load(Ordering::SeqCst),
        phase: tx.phase.clone(),
        progress: if total > 0 { (pos as f32 / total as f32).min(1.0) } else { 0.0 },
        seconds_total: total as f32 / fs,
        session: tx.session,
        error: tx.error.clone(),
        incoming_nak: tx.incoming_nak.clone(),
        source_name: tx.source_name.clone(),
    }
}

#[tauri::command]
fn dismiss_nak(engine: State<'_, Engine>) {
    engine.shared.tx.lock().unwrap_or_else(|e| e.into_inner()).incoming_nak = None;
}

// ---------------------------------------------------------------- receive

#[tauri::command]
async fn rx_start(engine: State<'_, Engine>) -> Result<String, String> {
    engine.shared.rx_start()
}

#[tauri::command]
fn rx_stop(engine: State<'_, Engine>) {
    engine.shared.rx_stop();
}

#[tauri::command]
fn rx_reset(engine: State<'_, Engine>) {
    engine.shared.rx_reset();
}

#[tauri::command]
async fn rx_decode_file(engine: State<'_, Engine>, path: String) -> Result<(), String> {
    let sh = engine.shared.clone();
    tauri::async_runtime::spawn_blocking(move || sh.rx_decode_file(&path)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_rx_status(engine: State<'_, Engine>, log_after: u64) -> RxStatus {
    engine.shared.rx_status(log_after)
}

#[tauri::command]
fn get_rx_image(engine: State<'_, Engine>) -> Response {
    Response::new(engine.shared.rx_png())
}

#[tauri::command]
fn rx_tiles_x(engine: State<'_, Engine>) -> u32 {
    engine.shared.tiles_x()
}

#[tauri::command]
fn save_rx_image(engine: State<'_, Engine>, path: String) -> Result<(), String> {
    let png = engine.shared.rx_png();
    if png.is_empty() {
        return Err("受信画像がありません".into());
    }
    let img = image::load_from_memory(&png).map_err(|e| e.to_string())?;
    img.save(&path).map_err(|e| e.to_string())
}

/// One waterfall line (u8 per bin).
#[tauri::command]
fn get_spectrum(engine: State<'_, Engine>) -> Response {
    Response::new(engine.shared.spectrum.lock().unwrap_or_else(|e| e.into_inner()).clone())
}

/// Recent decision points as i8 (x, y) pairs.
#[tauri::command]
fn get_constellation(engine: State<'_, Engine>) -> Response {
    Response::new(engine.shared.constellation.lock().unwrap_or_else(|e| e.into_inner()).iter().copied().collect::<Vec<u8>>())
}

/// Recent eye traces as i8, `EYE_N` samples each.
#[tauri::command]
fn get_eye(engine: State<'_, Engine>) -> Response {
    Response::new(engine.shared.eye.lock().unwrap_or_else(|e| e.into_inner()).iter().copied().collect::<Vec<u8>>())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Engine::start())
        .setup(|app| {
            if let Ok(dir) = app.path().app_config_dir() {
                app.state::<Engine>().shared.load_settings(dir);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            set_settings,
            presets,
            validate_modem,
            list_devices,
            list_serial_ports,
            voice_id_text,
            load_image,
            tx_prepare,
            get_tx_preview,
            transmit,
            send_nak,
            stop_tx,
            save_tx_wav,
            get_tx_status,
            dismiss_nak,
            rx_start,
            rx_stop,
            rx_reset,
            rx_decode_file,
            get_rx_status,
            get_rx_image,
            rx_tiles_x,
            save_rx_image,
            get_spectrum,
            get_constellation,
            get_eye,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
