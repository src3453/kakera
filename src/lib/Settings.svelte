<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { onMount } from "svelte";
  import { i18n, t, type LocalePreference } from "./i18n.svelte.ts";
  import type { DeviceList, ModemConfig, PresetInfo, Settings } from "./types.ts";

  let {
    settings,
    presets,
    onsave,
    onclose,
  }: { settings: Settings; presets: PresetInfo[]; onsave: (s: Settings) => Promise<void>; onclose: () => void } = $props();

  let devices = $state<DeviceList>({ inputs: [], outputs: [] });
  let ports = $state<string[]>([]);
  let voicePreview = $state("");
  let modemCheck = $state<{ ok: boolean; text: string }>({ ok: true, text: "" });

  onMount(async () => {
    devices = await invoke<DeviceList>("list_devices");
    ports = await invoke<string[]>("list_serial_ports");
    voicePreview = await invoke<string>("voice_id_text");
  });

  async function save() {
    await onsave(settings);
    voicePreview = await invoke<string>("voice_id_text");
  }

  const modemFields: { key: keyof ModemConfig; label: [string, string]; step?: number }[] = [
    { key: "sample_rate", label: ["set.sampleRate", "サンプリング周波数 (Hz)"] },
    { key: "baud", label: ["set.baud", "シンボルレート (baud)"] },
    { key: "first_center", label: ["set.firstCenter", "最初のレーン中心 (Hz)"] },
    { key: "lane_spacing", label: ["set.spacing", "レーン間隔 (Hz)"] },
    { key: "lanes", label: ["set.lanes", "レーン数"] },
    { key: "shift", label: ["set.shift", "FSK トーン間隔 (Hz)"] },
    { key: "frame_data", label: ["set.frameData", "RS データ長 (バイト)"] },
    { key: "frame_parity", label: ["set.frameParity", "RS パリティ (バイト)"] },
    { key: "preamble_symbols", label: ["set.preamble", "プリアンブル (シンボル)"] },
    { key: "max_freq_offset", label: ["set.maxOffset", "AFC 範囲 (± Hz)"] },
  ];

  async function editModem(key: keyof ModemConfig, value: number | string) {
    settings.modem = { ...settings.modem, [key]: value };
    settings.preset = "custom";
    try {
      const [bps, band] = await invoke<[number, [number, number]]>("validate_modem", { modem: settings.modem });
      modemCheck = {
        ok: true,
        text: t("set.result", "正味 {bps} bit/s、{lo}–{hi} Hz", { bps: Math.round(bps), lo: Math.round(band[0]), hi: Math.round(band[1]) }),
      };
      await save();
    } catch (e) {
      modemCheck = { ok: false, text: String(e) };
    }
  }

  function applyPreset(id: string) {
    const p = presets.find((x) => x.id === id);
    settings.preset = id;
    if (p) settings.modem = { ...p.modem };
    save();
  }
</script>

<div class="backdrop" role="presentation" onclick={onclose}></div>
<div class="dialog" role="dialog" aria-modal="true" aria-label={t("set.title", "設定")}>
  <header>
    <h2>{t("set.title", "設定")}</h2>
    <button onclick={onclose}>{t("set.close", "閉じる")}</button>
  </header>

  <div class="body">
    <section>
      <h3>{t("set.station", "局")}</h3>
      <label class="row">
        <span>{t("app.callsign", "コールサイン")}</span>
        <input type="text" bind:value={settings.callsign} onchange={save} spellcheck="false" />
      </label>
      <label class="row">
        <span>{t("app.language", "表示言語")}</span>
        <select value={i18n.preference} onchange={(e) => i18n.setPreference(e.currentTarget.value as LocalePreference)}>
          <option value="auto">{t("lang.auto", "自動")}</option>
          <option value="ja">日本語</option>
          <option value="en">English</option>
        </select>
      </label>
    </section>

    <section>
      <h3>{t("set.voice", "音声 ID")}</h3>
      <p class="note">
        {t("set.voice.note", "ソフトを持っていない局でも識別できるよう、OS の音声合成でコールサインを読み上げます。生成できないときは送信しません。")}
      </p>
      <label class="check"><input type="checkbox" bind:checked={settings.voice_before} onchange={save} />{t("set.voice.before", "画像の前")}</label>
      <label class="check"><input type="checkbox" bind:checked={settings.voice_after} onchange={save} />{t("set.voice.after", "画像の後")}</label>
      <label class="col">
        <span>{t("set.voice.text", "読み上げる文 (空欄で既定)")}</span>
        <input type="text" bind:value={settings.voice_text} onchange={save} placeholder={voicePreview} />
      </label>
    </section>

    <section>
      <h3>{t("set.audio", "音声")}</h3>
      <label class="row">
        <span>{t("set.input", "入力 (受信機から)")}</span>
        <select bind:value={settings.input_device} onchange={save}>
          <option value={null}>{t("set.default", "既定のデバイス")}</option>
          {#each devices.inputs as d (d.id)}<option value={d.id}>{d.name}</option>{/each}
        </select>
      </label>
      <label class="row">
        <span>{t("set.output", "出力 (送信機へ)")}</span>
        <select bind:value={settings.output_device} onchange={save}>
          <option value={null}>{t("set.default", "既定のデバイス")}</option>
          {#each devices.outputs as d (d.id)}<option value={d.id}>{d.name}</option>{/each}
        </select>
      </label>
      <label class="row">
        <span>{t("set.gain", "出力レベル")}</span>
        <span class="range">
          <input type="range" min="0" max="1" step="0.01" bind:value={settings.tx_gain} onchange={save} />
          <output>{Math.round(settings.tx_gain * 100)}%</output>
        </span>
      </label>
    </section>

    <section>
      <h3>{t("set.ptt", "PTT")}</h3>
      <label class="row">
        <span>{t("set.ptt", "PTT")}</span>
        <select bind:value={settings.ptt.mode} onchange={save}>
          <option value="vox">{t("set.ptt.vox", "VOX (無線機側で音声に反応)")}</option>
          <option value="rts">{t("set.ptt.rts", "シリアル RTS")}</option>
          <option value="dtr">{t("set.ptt.dtr", "シリアル DTR")}</option>
        </select>
      </label>
      {#if settings.ptt.mode !== "vox"}
        <label class="row">
          <span>{t("set.ptt.port", "ポート")}</span>
          <select bind:value={settings.ptt.port} onchange={save}>
            {#each ports as p (p)}<option value={p}>{p}</option>{/each}
          </select>
        </label>
        <label class="row">
          <span>{t("set.ptt.lead", "送信開始の待ち (ms)")}</span>
          <input type="number" min="0" max="2000" step="10" bind:value={settings.ptt.lead_ms} onchange={save} />
        </label>
      {/if}
    </section>

    <section>
      <h3>{t("set.image", "画像")}</h3>
      <label class="row">
        <span>{t("set.maxSize", "最大サイズ")}</span>
        <select
          value={`${settings.max_width}x${settings.max_height}`}
          onchange={(e) => {
            const [w, h] = e.currentTarget.value.split("x").map(Number);
            settings.max_width = w;
            settings.max_height = h;
            save();
          }}
        >
          {#each ["160x120", "320x240", "320x256", "480x360", "640x480", "800x600"] as s (s)}<option value={s}>{s}</option>{/each}
        </select>
      </label>
    </section>

    <section>
      <h3>{t("set.modem", "モデム")}</h3>
      <p class="note">{t("set.modem.note", "送受信の両局で同じ値にしてください。暗号化は使わず、形式は公開しています。")}</p>
      <label class="row">
        <span>{t("app.preset", "モード")}</span>
        <select value={settings.preset} onchange={(e) => applyPreset(e.currentTarget.value)}>
          {#each presets as p (p.id)}<option value={p.id}>{t(`preset.${p.id}`, p.id)}</option>{/each}
          <option value="custom">{t("preset.custom", "カスタム")}</option>
        </select>
      </label>
      <label class="row">
        <span>{t("set.modulation", "変調方式")}</span>
        <select value={settings.modem.modulation ?? "fsk2"} onchange={(e) => editModem("modulation", e.currentTarget.value)}>
          <option value="fsk2">2FSK</option>
          <option value="fsk4">4FSK</option>
          <option value="bpsk">BPSK (差動)</option>
          <option value="qpsk">QPSK (差動)</option>
          <option value="gmsk">GMSK</option>
        </select>
      </label>
      <div class="grid">
        {#each modemFields as f (f.key)}
          <label>
            <span>{t(f.label[0], f.label[1])}</span>
            <input type="number" value={settings.modem[f.key]} onchange={(e) => editModem(f.key, Number(e.currentTarget.value))} />
          </label>
        {/each}
      </div>
      {#if modemCheck.text}<p class:err={!modemCheck.ok} class="note">{modemCheck.text}</p>{/if}
    </section>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.5);
    z-index: 10;
  }
  .dialog {
    position: fixed;
    z-index: 11;
    top: 40px;
    bottom: 40px;
    left: 50%;
    transform: translateX(-50%);
    width: min(620px, calc(100vw - 40px));
    display: flex;
    flex-direction: column;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 10px 14px;
    border-bottom: 1px solid var(--line);
  }
  h2 {
    margin: 0;
    font-size: 15px;
  }
  h3 {
    margin: 0 0 8px;
    font-size: 12px;
    color: var(--muted);
    font-weight: 600;
  }
  .body {
    overflow-y: auto;
    padding: 4px 14px 14px;
  }
  section {
    padding: 12px 0;
    border-bottom: 1px solid var(--line);
  }
  section:last-child {
    border-bottom: none;
  }
  .row {
    display: grid;
    grid-template-columns: 170px 1fr;
    align-items: center;
    gap: 8px;
    margin: 6px 0;
  }
  .col {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 6px 0;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 4px 0;
  }
  .range {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .range output {
    width: 3em;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px 12px;
  }
  .grid label {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .grid span {
    color: var(--muted);
    font-size: 12px;
  }
  .note {
    color: var(--muted);
    margin: 0 0 8px;
    line-height: 1.5;
  }
  .note.err {
    color: var(--danger);
  }
  input[type="range"] {
    flex: 1;
  }
</style>
