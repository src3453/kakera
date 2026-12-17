<script lang="ts">
  // フラグメント(タイル)の受信状況。画像上の並びのまま 1 タイル = 1 マスで色分けする
  let {
    tiles,
    width,
    tileSize,
    missing,
  }: { tiles: number; width: number; tileSize: number; missing: number[] } = $props();

  const cols = $derived(Math.max(1, Math.ceil(width / tileSize)));
  const rows = $derived(Math.max(1, Math.ceil(tiles / cols)));
  const CELL = 8; // 1 タイルの表示サイズ (px)
  let canvas = $state<HTMLCanvasElement>();

  $effect(() => {
    if (!canvas) return;
    const c = canvas.getContext("2d");
    if (!c) return;
    const css = getComputedStyle(canvas);
    const ok = css.getPropertyValue("--ok").trim() || "#5ad08a";
    const bad = css.getPropertyValue("--danger").trim() || "#ff5a5a";
    canvas.width = cols;
    canvas.height = rows;
    c.clearRect(0, 0, cols, rows);
    c.fillStyle = ok;
    c.fillRect(0, 0, cols, rows);
    // 画像外の余り
    const tail = cols * rows - tiles;
    if (tail > 0) c.clearRect(cols - tail, rows - 1, tail, 1);
    c.fillStyle = bad;
    for (const i of missing) c.fillRect(i % cols, Math.floor(i / cols), 1, 1);
  });
</script>

<div class="wrap">
  <canvas
    bind:this={canvas}
    style:width="min(100%, {cols * CELL}px)"
    style:aspect-ratio="{cols} / {rows}"
    role="img"
    aria-label="{tiles - missing.length}/{tiles}"
  ></canvas>
</div>

<style>
  .wrap {
    display: flex;
    justify-content: flex-end;
  }
  canvas {
    display: block;
    height: auto;
    image-rendering: pixelated;
    background: var(--line);
    border: 1px solid var(--line);
    border-radius: 2px;
  }
</style>
