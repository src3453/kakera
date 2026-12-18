<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { open, save as saveDialog } from "@tauri-apps/plugin-dialog";
  import { onMount } from "svelte";
  import { engineText, t } from "#lib/i18n.svelte.ts";
  import Settings from "#lib/Settings.svelte";
  import TileImage from "#lib/TileImage.svelte";
  import Waterfall from "#lib/Waterfall.svelte";
  import Meter from "#lib/Meter.svelte";
  import MiniMap from "#lib/MiniMap.svelte";
  import Scope from "#lib/Scope.svelte";
  import { fmtTime, type LogEntry, type Order, type PresetInfo, type RxStatus, type Settings as SettingsT, type TxPreview, type TxStatus } from "#lib/types.ts";

  let settings = $state<SettingsT | null>(null);
  let presets = $state<PresetInfo[]>([]);
  let showSettings = $state(false);

  let txPreview = $state<TxPreview | null>(null);
  let txPng = $state<Uint8Array | null>(null);
  let txStatus = $state<TxStatus | null>(null);
  let txError = $state<string | null>(null);

  let rx = $state<RxStatus | null>(null);
  let drawer = $state(false);
  let rxPng = $state<Uint8Array | null>(null);
  let log = $state<LogEntry[]>([]);
  let lastLog = 0;
  let lastRxRev = -1;
  let lastPreviewRev = -1;

  const ORDERS: { id: string; value: Order; ja: string }[] = [
    { id: "Interleaved", value: "Interleaved", ja: "粗い順 (全体が先に出る)" },
    { id: "Raster", value: "Raster", ja: "上から順" },
    { id: "CenterOut", value: "CenterOut", ja: "中央から" },
    { id: "Random", value: { Random: { seed: 1 } }, ja: "ばらばら" },
  ];
  const orderId = (o: Order) => (typeof o === "string" ? o : "Random" in o ? "Random" : "List");

  async function saveSettings(s: SettingsT) {
    settings = await invoke<SettingsT>("set_settings", { settings: s });
    refreshPreview();
  }
  const save = () => settings && saveSettings($state.snapshot(settings) as SettingsT);

  let previewTimer: ReturnType<typeof setTimeout> | undefined;
  function refreshPreview() {
    clearTimeout(previewTimer);
    previewTimer = setTimeout(async () => {
      if (!txStatus?.source_name) return;
      try {
        txPreview = await invoke<TxPreview>("tx_prepare");
        txError = null;
        if (txPreview.preview_rev !== lastPreviewRev) {
          lastPreviewRev = txPreview.preview_rev;
          txPng = new Uint8Array(await invoke<ArrayBuffer>("get_tx_preview"));
        }
      } catch (e) {
        txError = String(e);
      }
    }, 150);
  }

  async function openImage() {
    const path = await open({ multiple: false, filters: [{ name: "Image", extensions: ["png", "jpg", "jpeg", "bmp", "webp"] }] });
    if (typeof path !== "string") return;
    try {
      await invoke("load_image", { path });
      txStatus = await invoke<TxStatus>("get_tx_status");
      refreshPreview();
    } catch (e) {
      txError = String(e);
    }
  }

  async function run(cmd: string, args: Record<string, unknown> = {}) {
    try {
      txError = null;
      await invoke(cmd, args);
    } catch (e) {
      txError = String(e);
    }
  }

  async function saveWav() {
    const path = await saveDialog({ defaultPath: "kakera.wav", filters: [{ name: "WAV", extensions: ["wav"] }] });
    if (path) await run("save_tx_wav", { path });
  }
  async function decodeWav() {
    const path = await open({ multiple: false, filters: [{ name: "WAV", extensions: ["wav"] }] });
    if (typeof path === "string") await run("rx_decode_file", { path });
  }
  async function saveRx() {
    const name = rx?.callsign ? `${rx.callsign}_${rx.session ?? 0}.png` : "kakera_rx.png";
    const path = await saveDialog({ defaultPath: name, filters: [{ name: "PNG", extensions: ["png"] }] });
    if (path) await run("save_rx_image", { path });
  }

  onMount(() => {
    (async () => {
      presets = await invoke<PresetInfo[]>("presets");
      settings = await invoke<SettingsT>("get_settings");
      if (!settings.callsign) showSettings = true;
      txStatus = await invoke<TxStatus>("get_tx_status");
      refreshPreview();
    })();
    let busy = false;
    const id = setInterval(async () => {
      if (busy) return;
      busy = true;
      try {
        txStatus = await invoke<TxStatus>("get_tx_status");
        const s = await invoke<RxStatus>("get_rx_status", { logAfter: lastLog });
        const fresh = s.log.filter((e) => e.id > lastLog);
        if (fresh.length) {
          lastLog = fresh[fresh.length - 1].id;
          log = [...log, ...fresh].slice(-300);
        }
        rx = s;
        if (s.image_rev !== lastRxRev) {
          lastRxRev = s.image_rev;
          rxPng = new Uint8Array(await invoke<ArrayBuffer>("get_rx_image"));
        }
      } finally {
        busy = false;
      }
    }, 100);
    return () => clearInterval(id);
  });

  let logEl = $state<HTMLElement>();
  $effect(() => {
    log.length;
    if (logEl) logEl.scrollTop = logEl.scrollHeight;
  });

  const busyTx = $derived(!!txStatus?.transmitting || !!txStatus?.phase);
  const noCall = $derived(!settings?.callsign);
</script>

{#if settings}
  <main>
    <header class="toolbar">
      <strong class="brand">Kakera</strong>
      <label class="field">
        <span>{t("app.callsign", "コールサイン")}</span>
        <input class="call" type="text" bind:value={settings.callsign} onchange={save} spellcheck="false" placeholder="JA1XXX" />
      </label>
      <label class="field">
        <span>{t("app.preset", "モード")}</span>
        <select
          value={settings.preset}
          onchange={(e) => {
            const p = presets.find((x) => x.id === e.currentTarget.value);
            settings!.preset = e.currentTarget.value;
            if (p) settings!.modem = { ...p.modem };
            save();
          }}
        >
          {#each presets as p (p.id)}<option value={p.id}>{t(`preset.${p.id}`, { ssb: "SSB (HF, 2.1 kHz)", "ssb-fsk4": "SSB 4FSK (HF, 2.5 kHz)", "ssb-bpsk": "SSB BPSK (HF, 2.1 kHz)", "ssb-qpsk": "SSB QPSK (HF, 2.1 kHz)", "ssb-gmsk": "SSB GMSK (HF, 2.1 kHz)", "ssb-single": "SSB 単一搬送波 QPSK (2.4 kHz)", "ssb-single-bpsk": "SSB 単一搬送波 BPSK (2.4 kHz)", "ssb-noecc": "SSB 誤り訂正なし (実験, 2.1 kHz)", fm: "FM (V/UHF, 2.4 kHz)", cable: "オーディオケーブル (17 kHz)" }[p.id] ?? p.id)}</option>{/each}
          {#if settings.preset === "custom"}<option value="custom">{t("preset.custom", "カスタム")}</option>{/if}
        </select>
      </label>
      <span class="spacer"></span>
      <button onclick={() => (showSettings = true)}>{t("app.settings", "設定")}</button>
    </header>

    <!-- 送信 -->
    <section class="panel tx">
      <div class="head">
        <h2>{t("tx.title", "送信")}</h2>
        <button onclick={openImage} disabled={busyTx}>{t("tx.open", "画像を開く…")}</button>
        {#if txStatus?.source_name}<span class="muted ellipsis">{txStatus.source_name}</span>{/if}
      </div>

      <TileImage
        png={txPng}
        width={txPreview?.width ?? 1}
        height={txPreview?.height ?? 1}
        placeholder={t("tx.drop", "送る画像を開いてください。{w}x{h} に縮小し、コールサインを画像に書き込みます。", { w: settings.max_width, h: settings.max_height })}
      />

      {#if txPreview}
        <p class="summary">
          {t("tx.summary", "{w}x{h}、{tiles} タイル、{kb} kB · 約 {time} · {lanes} レーン {lo}–{hi} Hz · {bps} bit/s", {
            w: txPreview.width,
            h: txPreview.height,
            tiles: txPreview.tiles,
            kb: (txPreview.bytes / 1024).toFixed(1),
            time: fmtTime(txPreview.seconds),
            lanes: txPreview.lanes,
            lo: Math.round(txPreview.band_lo),
            hi: Math.round(txPreview.band_hi),
            bps: Math.round(txPreview.net_bps),
          })}
        </p>
      {/if}

      <div class="controls">
        <label class="field grow">
          <span>{t("tx.quality", "画質")}</span>
          <span class="range">
            <input type="range" min="5" max="95" step="5" bind:value={settings.image.quality} onchange={save} disabled={settings.image.codec !== "Dct16"} />
            <output>{settings.image.quality}</output>
          </span>
        </label>
        <label class="field">
          <span>{t("tx.codec", "符号化")}</span>
          <select bind:value={settings.image.codec} onchange={save}>
            <option value="Dct16">{t("tx.codec.dct16", "DCT 16x16 (圧縮)")}</option>
            <option value="Raw8">{t("tx.codec.raw8", "無圧縮 8x8 RGB332")}</option>
            <option value="Analog">{t("tx.codec.analog", "アナログ FM (Y/C 走査・誤り訂正なし)")}</option>
          </select>
        </label>
        <label class="field">
          <span>{t("tx.order", "送る順番")}</span>
          <select
            disabled={settings.image.codec === "Analog"}
            value={orderId(settings.image.order)}
            onchange={(e) => {
              settings!.image.order = ORDERS.find((o) => o.id === e.currentTarget.value)!.value;
              save();
            }}
          >
            {#each ORDERS as o (o.id)}<option value={o.id}>{t(`tx.order.${o.id}`, o.ja)}</option>{/each}
          </select>
        </label>
        <label class="field grow">
          <span>{t("tx.comment", "コメント")}</span>
          <input type="text" bind:value={settings.comment} onchange={save} maxlength="80" />
        </label>
      </div>

      {#if txStatus?.incoming_nak}
        {@const nak = txStatus.incoming_nak}
        <div class="notice">
          <div>
            <strong>{t("tx.nak.title", "{from} から {n} タイルの再送要求", { from: nak.from, n: nak.tiles.length })}</strong>
            <div class="muted mono">{nak.ranges}</div>
            {#if nak.bad_lanes.length}
              <div class="muted">{t("tx.nak.lanes", "受信できなかったレーン {lanes} を避けて送ります", { lanes: nak.bad_lanes.join(", ") })}</div>
            {/if}
          </div>
          <div class="buttons">
            <button class="primary" disabled={busyTx || noCall} onclick={() => run("transmit", { only: nak.tiles, avoidLanes: nak.bad_lanes })}>
              {t("tx.nak.resend", "再送する")}
            </button>
            <button onclick={() => run("dismiss_nak")}>{t("tx.nak.dismiss", "無視")}</button>
          </div>
        </div>
      {/if}

      {#if noCall}<p class="warn">{t("tx.noCall", "送信する前にコールサインを設定してください。音声で読み上げ、画像にも書き込みます。")}</p>{/if}

      <div class="actions">
        {#if txStatus?.transmitting}
          <button class="danger" onclick={() => run("stop_tx")}>{t("tx.stop", "中止")}</button>
          <div class="progress"><div style:width="{(txStatus.progress * 100).toFixed(1)}%"></div></div>
          <span class="muted num">{fmtTime(txStatus.progress * txStatus.seconds_total)} / {fmtTime(txStatus.seconds_total)}</span>
        {:else}
          <button class="primary" disabled={!txPreview || busyTx || noCall} onclick={() => run("transmit", {})}>{t("tx.send", "送信")}</button>
          <button disabled={!txPreview || busyTx || noCall} onclick={saveWav}>{t("tx.wav", "WAV に保存…")}</button>
          {#if txStatus?.phase}<span class="muted">{t("tx.preparing", "準備中")}</span>{/if}
        {/if}
      </div>
      {#if txError}<p class="error">{engineText(txError)}</p>{/if}
    </section>

    <!-- 受信 -->
    <section class="panel rx">
      <div class="head">
        <h2>{t("rx.title", "受信")}</h2>
        {#if rx?.running}
          <button onclick={() => run("rx_stop")}>{t("rx.stop", "受信を止める")}</button>
        {:else}
          <button class="primary" onclick={() => run("rx_start")}>{t("rx.start", "受信")}</button>
        {/if}
        <button onclick={decodeWav}>{t("rx.file", "WAV を復号…")}</button>
        <span class="spacer"></span>
        <span class="state" class:on={rx?.receiving}>
          {rx?.receiving ? t("rx.receiving", "受信中") : rx?.running ? t("rx.waiting", "信号待ち") : t("rx.idle", "停止中")}
        </span>
      </div>

      <Waterfall modem={settings.modem} top={rx?.spectrum_top ?? 3000} running={!!rx?.running} offset={rx?.receiving ? (rx?.offset_hz ?? 0) : 0} />

      <div class="stage">
        <TileImage
          png={rxPng}
          width={rx?.width || 1}
          height={rx?.height || 1}
          tileSize={rx?.tile_size ?? 16}
          missing={rx?.missing ?? []}
          placeholder={t("rx.none", "まだ何も受信していません")}
        />


        <button class="handle" class:open={drawer} onclick={() => (drawer = !drawer)} aria-expanded={drawer}>
          {#if rx?.callsign}<strong>{rx.callsign}</strong> <span class="num">{rx.received}/{rx.tiles}</span>{/if}
          {#if rx?.snr_db != null}<span class="num">SNR {rx.snr_db.toFixed(0)} dB</span>{/if}
          <span>{t("rx.info", "情報")} {drawer ? "▼" : "▲"}</span>
        </button>
        <div class="drawer" class:open={drawer} inert={!drawer}>
          <button class="close" onclick={() => (drawer = false)}>{t("rx.info", "情報")} ▼</button>
      <div class="diag">
      <div class="info">
      <div class="meters">
        <Meter
          label={t("rx.levelLabel", "入力")}
          value={rx?.running ? rx.level_db : null}
          min={-60}
          max={0}
          unit="dBFS"
          ticks={[-60, -40, -20, 0]}
          zones={[{ from: -6, to: 0, color: "var(--danger)" }]}
        />
        <Meter
          label="SNR"
          value={rx?.snr_db ?? null}
          min={0}
          max={40}
          unit="dB"
          ticks={[0, 10, 20, 30, 40]}
          zones={[
            { from: 0, to: 8, color: "var(--danger)" },
            { from: 20, to: 40, color: "var(--ok)" },
          ]}
        />
        <div class="meter-text muted num">
          {#if rx?.offset_hz != null}<span>{t("rx.offset", "同調ずれ {off} Hz", { off: (rx.offset_hz >= 0 ? "+" : "") + rx.offset_hz.toFixed(0) })}</span>{/if}
          {#if rx && rx.frames_ok + rx.frames_lost > 0}<span>{t("rx.frames", "フレーム 正常 {ok} / 欠落 {lost}", { ok: rx.frames_ok, lost: rx.frames_lost })}</span>{/if}
        </div>
      </div>

      {#if rx?.callsign}
        <div class="rxinfo">
          <span><span class="muted">{t("rx.from", "送信局")}</span> <strong>{rx.callsign}</strong></span>
          {#if rx.comment}<span class="ellipsis">{rx.comment}</span>{/if}
          <span class="num">{t("rx.tiles", "{got}/{all} タイル", { got: rx.received, all: rx.tiles })}</span>
        </div>
        {#if settings.modem.frame_parity === 0 && rx.tiles > 0 && !rx.analog}
          <MiniMap tiles={rx.tiles} width={rx.width} tileSize={rx.tile_size} missing={rx.missing} />
        {/if}
        {#if rx.missing.length && rx.bad_lanes.length}
          <div class="muted small">{t("rx.badLanes", "受信できなかったレーン")}: {rx.bad_lanes.join(", ")}</div>
        {/if}
      {/if}
      </div>
      <Scope modulation={settings.modem.modulation} running={!!rx?.running} />
      </div>

        </div>
      </div>

      <div class="actions">
        <button class="primary" disabled={!rx?.callsign || rx.analog || !rx.missing.length || busyTx || noCall} onclick={() => run("send_nak")}>
          {t("rx.nak", "未受信タイルの再送を要求")}
        </button>
        <button disabled={!rx?.callsign} onclick={saveRx}>{t("rx.save", "画像を保存…")}</button>
        <button onclick={() => run("rx_reset")}>{t("rx.reset", "クリア")}</button>
      </div>
    </section>

    <footer class="log" bind:this={logEl}>
      {#each log as e (e.id)}
        <div class="line {e.kind}"><span class="num muted">{fmtTime(e.t)}</span> {engineText(e.text)}</div>
      {/each}
    </footer>
  </main>

  {#if showSettings}
    <Settings {settings} {presets} onsave={saveSettings} onclose={() => (showSettings = false)} />
  {/if}
{/if}

<style>
  :global(:root) {
    --bg: #15161a;
    --panel: #1d1f25;
    --line: #2c2f38;
    --text: #d9dbe1;
    --muted: #8a8f9c;
    --accent: #5aa9ff;
    --danger: #ff5a5a;
    --ok: #5ad08a;
    color-scheme: dark;
  }
  :global(html, body) {
    margin: 0;
    height: 100%;
    background: var(--bg);
    color: var(--text);
    font-family: "Segoe UI", "Yu Gothic UI", "Hiragino Sans", sans-serif;
    font-size: 13px;
  }
  /* フォームコントロールのテーマ (rarvs と同じ)。:where で詳細度を 0 にする */
  :global(:where(button, select, input[type="number"], input[type="text"])) {
    background: #2a2d36;
    color: var(--text);
    border: 1px solid #3a3e4a;
    border-radius: 4px;
    padding: 4px 8px;
    font: inherit;
  }
  :global(:where(button:hover:not(:disabled))) {
    border-color: var(--accent);
  }
  :global(:where(button, select, input):disabled) {
    opacity: 0.45;
  }
  :global(button.primary) {
    background: var(--accent);
    border-color: var(--accent);
    color: #0b0d12;
    font-weight: 600;
  }
  :global(button.danger) {
    background: var(--danger);
    border-color: var(--danger);
    color: #0b0d12;
    font-weight: 600;
  }
  main {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    grid-template-rows: auto minmax(0, 1fr) 120px;
    grid-template-areas: "bar bar" "tx rx" "log log";
    height: 100vh;
    overflow: hidden;
  }
  .toolbar {
    grid-area: bar;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 12px;
    border-bottom: 1px solid var(--line);
    background: var(--panel);
  }
  .brand {
    font-size: 14px;
    letter-spacing: 0.02em;
  }
  .field {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .field > span:first-child {
    color: var(--muted);
  }
  .call {
    width: 9em;
    text-transform: uppercase;
    font-family: ui-monospace, Consolas, monospace;
  }
  .spacer {
    flex: 1;
  }
  .panel {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px 12px;
    min-height: 0;
    min-width: 0;
  }
  .tx {
    grid-area: tx;
    border-right: 1px solid var(--line);
  }
  .rx {
    grid-area: rx;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  h2 {
    margin: 0 6px 0 0;
    font-size: 14px;
  }
  .summary,
  .warn,
  .error {
    margin: 0;
    line-height: 1.5;
  }
  .summary {
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  .warn {
    color: #e9c46a;
  }
  .error {
    color: var(--danger);
  }
  .controls {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 14px;
    align-items: center;
  }
  .grow {
    flex: 1 1 200px;
  }
  .grow input[type="text"] {
    flex: 1;
    min-width: 0;
  }
  .range {
    display: flex;
    flex: 1;
    align-items: center;
    gap: 6px;
  }
  .range input {
    flex: 1;
  }
  .range output {
    width: 2em;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .progress {
    flex: 1;
    height: 8px;
    border-radius: 4px;
    background: #30333c;
    overflow: hidden;
  }
  .progress div {
    height: 100%;
    background: var(--danger);
  }
  .notice {
    display: flex;
    gap: 12px;
    align-items: flex-start;
    justify-content: space-between;
    padding: 8px 10px;
    border: 1px solid var(--accent);
    border-radius: 4px;
  }
  .notice .buttons {
    display: flex;
    gap: 6px;
    flex: none;
  }
  .state {
    color: var(--muted);
  }
  .state.on {
    color: var(--ok);
    font-weight: 600;
  }
  .stage {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .handle {
    position: absolute;
    right: 10px;
    bottom: 10px;
    z-index: 2;
    display: flex;
    gap: 10px;
    align-items: baseline;
    padding: 3px 10px;
    font-size: 12px;
    background: rgba(29, 31, 37, 0.85);
    backdrop-filter: blur(4px);
  }
  .drawer {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    z-index: 3;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px 14px;
    background: var(--panel);
    border-top: 1px solid var(--line);
    box-shadow: 0 -6px 18px rgba(0, 0, 0, 0.45);
    transform: translateY(100%);
    visibility: hidden;
    transition: transform 0.18s ease-out, visibility 0.18s;
  }
  .drawer.open {
    transform: none;
    visibility: visible;
  }
  .close {
    align-self: flex-end;
    padding: 2px 10px;
    font-size: 12px;
  }
  .handle.open {
    visibility: hidden;
  }
  .diag {
    display: flex;
    gap: 16px;
    align-items: flex-start;
  }
  .info {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
    flex: 1;
  }
  .meters {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .meter-text {
    display: flex;
    gap: 14px;
  }
  .rxinfo {
    display: flex;
    gap: 14px;
    align-items: baseline;
    min-width: 0;
  }
  .muted {
    color: var(--muted);
  }
  .num {
    font-variant-numeric: tabular-nums;
  }
  .mono {
    font-family: ui-monospace, Consolas, monospace;
    word-break: break-all;
  }
  .small {
    font-size: 12px;
    line-height: 1.5;
    max-height: 4.5em;
    overflow-y: auto;
  }
  .ellipsis {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    min-width: 0;
  }
  .log {
    grid-area: log;
    overflow-y: auto;
    border-top: 1px solid var(--line);
    background: var(--panel);
    padding: 6px 12px;
    font-size: 12px;
    line-height: 1.6;
  }
  .line.error {
    color: var(--danger);
  }
  .line.tx {
    color: #f4a261;
  }
  .line.rx {
    color: var(--text);
  }
</style>
