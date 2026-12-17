//! Spoken station ID via the OS speech synthesiser, so listeners without this
//! software can identify the station.
//! Windows: System.Speech (built in) / macOS: `say` / Linux: `espeak-ng`.

pub fn speak(text: &str, rate: u32) -> Result<Vec<f32>, String> {
    let tmp = std::env::temp_dir().join(format!("kakera_id_{}.wav", std::process::id()));
    let path = tmp.to_string_lossy().to_string();
    let status = if cfg!(windows) {
        let ps = format!(
            "Add-Type -AssemblyName System.Speech; $s=New-Object System.Speech.Synthesis.SpeechSynthesizer; \
             $s.Rate=-1; $s.SetOutputToWaveFile('{}'); $s.Speak('{}'); $s.Dispose()",
            path.replace('\'', "''"),
            text.replace('\'', "''")
        );
        let mut c = std::process::Command::new("powershell");
        c.args(["-NoProfile", "-NonInteractive", "-Command", &ps]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        c.status()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("say").args(["--data-format=LEI16@22050", "-o", &path, text]).status()
    } else {
        std::process::Command::new("espeak-ng").args(["-w", &path, text]).status()
    };
    match status {
        Ok(s) if s.success() => {}
        Ok(s) => return Err(format!("speech synthesiser failed ({s})")),
        Err(e) => return Err(format!("speech synthesiser not available: {e}")),
    }
    let mut r = hound::WavReader::open(&tmp).map_err(|e| e.to_string())?;
    let spec = r.spec();
    let ch = spec.channels as usize;
    let s: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().filter_map(Result::ok).collect(),
        hound::SampleFormat::Int => {
            let m = (1u32 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().filter_map(Result::ok).map(|x| x as f32 / m).collect()
        }
    };
    drop(r);
    let _ = std::fs::remove_file(&tmp);
    let mono: Vec<f32> = s.chunks(ch).map(|c| c[0]).collect();
    Ok(kakera_core::station_id::resample(&mono, spec.sample_rate, rate))
}
