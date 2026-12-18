<script lang="ts">
  // 受信音声のウォーターフォール。上が新しい。レーンのマーク/スペース周波数に目盛りを付ける
  import { invoke } from "@tauri-apps/api/core";
  import { onMount } from "svelte";
  import type { ModemConfig } from "./types.ts";

  let { modem, top, running, offset = 0 }: { modem: ModemConfig; top: number; running: boolean; offset?: number } = $props();

  const W = 512;
  const H = 140;
  let canvas: HTMLCanvasElement;
  let ctx: CanvasRenderingContext2D | null = null;

  // 暗い青 → 黄 → 白 のカラーマップ
  const lut = new Uint8ClampedArray(256 * 3);
  for (let i = 0; i < 256; i++) {
    const v = i / 255;
    lut[i * 3] = Math.min(255, Math.max(0, 600 * (v - 0.45)));
    lut[i * 3 + 1] = Math.min(255, Math.max(0, 420 * (v - 0.3)));
    lut[i * 3 + 2] = Math.min(255, 40 + 300 * v - Math.max(0, 500 * (v - 0.6)));
  }

  onMount(() => {
    ctx = canvas.getContext("2d");
    ctx!.fillStyle = "#05070a";
    ctx!.fillRect(0, 0, W, H);
    let busy = false;
    const id = setInterval(async () => {
      if (!running || busy || !ctx) return;
      busy = true;
      try {
        const buf = new Uint8Array(await invoke<ArrayBuffer>("get_spectrum"));
        if (buf.length === W) {
          ctx.drawImage(canvas, 0, 0, W, H - 1, 0, 1, W, H - 1);
          const line = ctx.createImageData(W, 1);
          for (let x = 0; x < W; x++) {
            const v = buf[x];
            line.data[x * 4] = lut[v * 3];
            line.data[x * 4 + 1] = lut[v * 3 + 1];
            line.data[x * 4 + 2] = lut[v * 3 + 2];
            line.data[x * 4 + 3] = 255;
          }
          ctx.putImageData(line, 0, 0);
        }
      } finally {
        busy = false;
      }
    }, 100);
    return () => clearInterval(id);
  });

  const ticks = $derived.by(() => {
    const out: { x: number; label: string }[] = [];
    const step = top > 6000 ? 2000 : 500;
    for (let f = step; f < top; f += step) out.push({ x: (f / top) * 100, label: f >= 1000 ? `${f / 1000}k` : `${f}` });
    return out;
  });
  const lanes = $derived(
    Array.from({ length: modem.lanes }, (_, i) => {
      const c = modem.first_center + i * modem.lane_spacing + offset;
      // FSK: トーン幅 + baud、PSK: ±baud の表示幅
      const psk = modem.modulation === "bpsk" || modem.modulation === "qpsk" || modem.modulation === "gmsk";
      const span = modem.shift * ((modem.modulation === "fsk4" ? 4 : 2) - 1);
      return { i, x: (c / top) * 100, w: ((psk ? 2 * modem.baud : span + modem.baud) / top) * 100 };
    }),
  );
</script>

<div class="wf">
  <div class="scale">
    {#each ticks as tk (tk.x)}
      <span style:left="{tk.x}%">{tk.label}</span>
    {/each}
    {#each lanes as l (l.i)}
      <i class="lane" style:left="{l.x - l.w / 2}%" style:width="{l.w}%" title="lane {l.i}"></i>
    {/each}
  </div>
  <canvas bind:this={canvas} width={W} height={H}></canvas>
</div>

<style>
  .wf {
    display: flex;
    flex-direction: column;
    border: 1px solid var(--line);
    border-radius: 4px;
    overflow: hidden;
    background: #05070a;
  }
  .scale {
    position: relative;
    height: 18px;
    background: var(--panel);
    border-bottom: 1px solid var(--line);
    font-size: 10px;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  .scale span {
    position: absolute;
    top: 2px;
    transform: translateX(-50%);
  }
  .lane {
    position: absolute;
    bottom: 0;
    height: 4px;
    background: var(--accent);
    opacity: 0.8;
  }
  canvas {
    width: 100%;
    height: 140px;
    image-rendering: pixelated;
  }
</style>
