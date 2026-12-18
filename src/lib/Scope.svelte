<script lang="ts">
  // 受信シンボルの診断表示。コンスタレーションとアイパターンを切り替える
  import { invoke } from "@tauri-apps/api/core";
  import { onMount } from "svelte";
  import type { Modulation } from "./types.ts";

  let { modulation, running }: { modulation: Modulation; running: boolean } = $props();

  const EYE_N = 24;
  const S = 180;
  let mode = $state<"const" | "eye">("const");
  let canvas: HTMLCanvasElement;

  // 理想点: PSK は位相差ベクトル、FSK は軟判定値
  const ideal = $derived.by((): [number, number][] => {
    const r = Math.SQRT1_2;
    switch (modulation) {
      case "bpsk": return [[1, 0], [-1, 0]];
      case "qpsk": return [[r, r], [-r, r], [-r, -r], [r, -r]];
      case "fsk4": return [[-1, -1], [-1, 1], [1, 1], [1, -1]];
      default: return [[-1, 0], [1, 0]];
    }
  });

  function css(name: string, fb: string) {
    return getComputedStyle(canvas).getPropertyValue(name).trim() || fb;
  }

  function drawConst(ctx: CanvasRenderingContext2D, d: Int8Array) {
    const m = 1.25;
    const px = (v: number) => S / 2 + (v / m) * (S / 2);
    const py = (v: number) => S / 2 - (v / m) * (S / 2);
    ctx.strokeStyle = css("--line", "#333");
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(S / 2, 0); ctx.lineTo(S / 2, S);
    ctx.moveTo(0, S / 2); ctx.lineTo(S, S / 2);
    ctx.stroke();
    ctx.fillStyle = css("--accent", "#6cf");
    ctx.globalAlpha = 0.35;
    for (let i = 0; i + 1 < d.length; i += 2) {
      ctx.fillRect(px(d[i] / 127) - 1, py(d[i + 1] / 127) - 1, 2.5, 2.5);
    }
    ctx.globalAlpha = 1;
    ctx.strokeStyle = css("--muted", "#888");
    for (const [x, y] of ideal) {
      ctx.beginPath();
      ctx.arc(px(x), py(y), 5, 0, Math.PI * 2);
      ctx.stroke();
    }
  }

  function drawEye(ctx: CanvasRenderingContext2D, d: Int8Array) {
    const px = (j: number) => 4 + (j / (EYE_N - 1)) * (S - 8);
    const py = (v: number) => S / 2 - (v / 127) * (S / 2 - 8);
    ctx.strokeStyle = css("--line", "#333");
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(0, S / 2); ctx.lineTo(S, S / 2);
    // 窓が記号に揃う位置(判定点)
    for (const j of [EYE_N / 4, (3 * EYE_N) / 4]) {
      const x = px(j);
      ctx.moveTo(x, 0); ctx.lineTo(x, S);
    }
    ctx.stroke();
    ctx.strokeStyle = css("--accent", "#6cf");
    ctx.globalAlpha = 0.25;
    for (let t = 0; t + EYE_N <= d.length; t += EYE_N) {
      ctx.beginPath();
      for (let j = 0; j < EYE_N; j++) {
        const x = px(j), y = py(d[t + j]);
        if (j === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y);
      }
      ctx.stroke();
    }
    ctx.globalAlpha = 1;
  }

  onMount(() => {
    const ctx = canvas.getContext("2d")!;
    let busy = false;
    const id = setInterval(async () => {
      if (!running || busy) return;
      busy = true;
      try {
        const cmd = mode === "const" ? "get_constellation" : "get_eye";
        const d = new Int8Array(await invoke<ArrayBuffer>(cmd));
        ctx.fillStyle = "#05070a";
        ctx.fillRect(0, 0, S, S);
        if (mode === "const") drawConst(ctx, d); else drawEye(ctx, d);
      } finally {
        busy = false;
      }
    }, 250);
    return () => clearInterval(id);
  });
</script>

<div class="scope">
  <div class="tabs" role="tablist">
    <button role="tab" aria-selected={mode === "const"} class:on={mode === "const"} onclick={() => (mode = "const")} title="コンスタレーション">コンスタ</button>
    <button role="tab" aria-selected={mode === "eye"} class:on={mode === "eye"} onclick={() => (mode = "eye")} title="アイパターン">アイ</button>
  </div>
  <canvas bind:this={canvas} width={S} height={S}></canvas>
</div>

<style>
  .scope {
    display: flex;
    flex-direction: column;
    gap: 6px;
    width: 150px;
    flex: none;
  }
  .tabs {
    display: flex;
    gap: 4px;
  }
  .tabs button {
    font-size: 11px;
    padding: 2px 8px;
    opacity: 0.6;
  }
  .tabs button.on {
    opacity: 1;
  }
  canvas {
    width: 150px;
    height: 150px;
    border: 1px solid var(--line);
    border-radius: 4px;
    background: #05070a;
  }
</style>
