// ブラウザ (Tauri の外) で UI を確認するための開発用モック。`npm run dev` で
// http://localhost:1420 を普通のブラウザで開いたときだけ使われる
import type { RxStatus, Settings, TxStatus } from "./types.ts";

function testPng(w: number, h: number, hole = false): Promise<ArrayBuffer> {
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  const g = c.getContext("2d")!;
  const bars = ["#fff", "#ff0", "#0ff", "#0f0", "#f0f", "#f00", "#00f", "#000"];
  bars.forEach((b, i) => {
    g.fillStyle = b;
    g.fillRect((i * w) / 8, 0, w / 8, h / 2);
  });
  const grad = g.createLinearGradient(0, 0, w, 0);
  grad.addColorStop(0, "#2a9d8f");
  grad.addColorStop(1, "#e76f51");
  g.fillStyle = grad;
  g.fillRect(0, h / 2, w, h / 2);
  g.fillStyle = "#000";
  g.fillRect(0, 0, 80, 12);
  g.fillStyle = "#fff";
  g.font = "10px monospace";
  g.fillText("JA1ZZZ", 3, 10);
  if (hole) {
    g.fillStyle = "#404040";
    g.fillRect(48, 64, 64, 16);
  }
  return new Promise((r) => c.toBlob((b) => b!.arrayBuffer().then(r), "image/png"));
}

export function installDevMock() {
  const modem = { sample_rate: 48000, baud: 100, first_center: 600, lane_spacing: 300, lanes: 7, shift: 100, frame_data: 128, frame_parity: 32, preamble_symbols: 48, max_freq_offset: 150, modulation: "fsk2" as const };
  let settings: Settings = {
    callsign: "JA1ZZZ",
    comment: "test",
    preset: "ssb",
    modem,
    image: { codec: "Dct16", quality: 50, order: "Interleaved", overlay_callsign: true },
    max_width: 320,
    max_height: 240,
    input_device: null,
    output_device: null,
    tx_gain: 0.5,
    ptt: { mode: "vox", port: "", lead_ms: 150 },
    voice_before: true,
    voice_after: true,
    voice_text: "",
  };
  const missing = [83, 84, 85, 86, 103, 104, 105, 106];
  let t0 = performance.now();
  const handlers: Record<string, (a: any) => unknown> = {
    get_settings: () => settings,
    set_settings: (a) => (settings = a.settings),
    presets: () => [
      { id: "ssb", modem, net_bps: 553, band: [450, 2550] },
      { id: "fm", modem: { ...modem, baud: 200, lanes: 4, first_center: 700, lane_spacing: 600, shift: 200 }, net_bps: 660, band: [400, 2800] },
      { id: "cable", modem: { ...modem, baud: 400, lanes: 14, first_center: 1200, lane_spacing: 1200, shift: 400 }, net_bps: 5045, band: [600, 17400] },
    ],
    list_devices: () => ({ inputs: [{ id: "in1", name: "USB Audio CODEC", default: true }], outputs: [{ id: "out1", name: "USB Audio CODEC", default: true }] }),
    list_serial_ports: () => ["COM3", "COM4"],
    voice_id_text: () => "This is JA1ZZZ. Juliett Alfa One Zulu Zulu Zulu. Digital image.",
    tx_prepare: () => ({ width: 320, height: 240, tiles: 300, bytes: 16100, seconds: 157, net_bps: 553, band_lo: 450, band_hi: 2550, lanes: 7, preview_rev: 1, session: 4242 }),
    get_tx_preview: () => testPng(320, 240),
    get_tx_status: (): TxStatus => ({
      transmitting: false,
      phase: "",
      progress: 0,
      seconds_total: 0,
      session: 4242,
      error: null,
      incoming_nak: { from: "JA2YYY", session: 4242, tiles: [5, 7, 9, 80, 81, 82], ranges: "5,7,9,80-82", bad_lanes: [3] },
      source_name: "card.png",
    }),
    get_rx_status: (): RxStatus => ({
      running: true,
      device: "USB Audio CODEC (48000 Hz)",
      receiving: true,
      level_db: -24,
      snr_db: 21,
      offset_hz: 30,
      callsign: "JA3XXX",
      comment: "73 from Osaka",
      width: 320,
      height: 240,
      session: 77,
      tiles: 300,
      tile_size: 16,
      analog: false,
      received: 292,
      missing,
      missing_ranges: "83-86,103-106",
      bad_lanes: [3],
      frames_ok: 72,
      frames_lost: 12,
      image_rev: 1,
      spectrum_top: 3000,
      band_lo: 450,
      band_hi: 2550,
      log: [
        { id: 1, t: 1, kind: "info", text: "受信開始: USB Audio CODEC (48000 Hz)" },
        { id: 2, t: 12, kind: "rx", text: "バースト検出 同調ずれ +30 Hz / SNR 21 dB" },
        { id: 3, t: 12, kind: "rx", text: "画像 JA3XXX 320x240 (300 タイル) 73 from Osaka" },
        { id: 4, t: 170, kind: "rx", text: "バースト終了 292/300 タイル / 不良レーン [3]" },
      ],
    }),
    get_rx_image: () => testPng(320, 240, true),
    get_constellation: () => {
      const b = new Int8Array(800);
      for (let i = 0; i < 400; i++) {
        const k = Math.floor(Math.random() * 4);
        const a = Math.PI / 4 + (k * Math.PI) / 2 + (Math.random() - 0.5) * 0.4;
        b[i * 2] = Math.cos(a) * 120; b[i * 2 + 1] = Math.sin(a) * 120;
      }
      return b.buffer;
    },
    get_eye: () => {
      const b = new Int8Array(24 * 40);
      for (let t = 0; t < 40; t++) {
        const a = Math.random() < 0.5 ? -1 : 1, c = Math.random() < 0.5 ? -1 : 1;
        for (let j = 0; j < 24; j++) {
          const u = Math.min(1, Math.max(0, (j - 12) / 6));
          b[t * 24 + j] = (a + (c - a) * u) * 110 + (Math.random() - 0.5) * 12;
        }
      }
      return b.buffer;
    },
    get_spectrum: () => {
      const b = new Uint8Array(512);
      const tt = (performance.now() - t0) / 100;
      for (let i = 0; i < 512; i++) b[i] = 40 + Math.random() * 40;
      for (let l = 0; l < 7; l++) {
        const f = 600 + l * 300 + ((Math.floor(tt + l * 3) % 2 ? 50 : -50)) + 30;
        const x = Math.round((f / 3000) * 512);
        if (l !== 3) for (let d = -1; d <= 1; d++) b[x + d] = 230;
      }
      b[Math.round((1500 / 3000) * 512)] = 255;
      return b.buffer;
    },
  };
  (window as any).__TAURI_INTERNALS__ = {
    invoke: async (cmd: string, args: any) => {
      const h = handlers[cmd];
      if (!h) return null;
      return h(args);
    },
    transformCallback: () => 0,
  };
}
