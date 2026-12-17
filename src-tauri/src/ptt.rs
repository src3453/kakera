//! Push-to-talk. VOX needs nothing; otherwise key the rig with the RTS or DTR
//! line of a serial port (USB interface cables, most rigs' "data" PTT).

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PttMode {
    /// Rig VOX keys on the audio.
    #[default]
    Vox,
    Rts,
    Dtr,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PttConfig {
    pub mode: PttMode,
    pub port: String,
    /// Delay between keying and audio (relay / PA settling), ms.
    #[serde(default = "default_lead")]
    pub lead_ms: u64,
}
fn default_lead() -> u64 {
    150
}

pub struct Ptt {
    port: Option<Box<dyn serialport::SerialPort>>,
    mode: PttMode,
}

impl Ptt {
    pub fn key(cfg: &PttConfig) -> Result<Ptt, String> {
        if cfg.mode == PttMode::Vox {
            return Ok(Ptt { port: None, mode: cfg.mode });
        }
        let mut p = serialport::new(&cfg.port, 9600).open().map_err(|e| format!("PTT {}: {e}", cfg.port))?;
        match cfg.mode {
            PttMode::Rts => p.write_request_to_send(true),
            PttMode::Dtr => p.write_data_terminal_ready(true),
            PttMode::Vox => Ok(()),
        }
        .map_err(|e| e.to_string())?;
        std::thread::sleep(std::time::Duration::from_millis(cfg.lead_ms));
        Ok(Ptt { port: Some(p), mode: cfg.mode })
    }
}

impl Drop for Ptt {
    fn drop(&mut self) {
        if let Some(p) = self.port.as_mut() {
            let _ = match self.mode {
                PttMode::Rts => p.write_request_to_send(false),
                PttMode::Dtr => p.write_data_terminal_ready(false),
                PttMode::Vox => Ok(()),
            };
        }
    }
}

pub fn list_ports() -> Vec<String> {
    serialport::available_ports().map(|v| v.into_iter().map(|p| p.port_name).collect()).unwrap_or_default()
}
