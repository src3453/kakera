<script lang="ts">
  // 横型メーター。value が null のときは空にして薄く表示する
  let {
    label,
    value,
    min,
    max,
    unit,
    ticks,
    zones = [],
  }: {
    label: string;
    value: number | null;
    min: number;
    max: number;
    unit: string;
    ticks: number[];
    zones?: { from: number; to: number; color: string }[];
  } = $props();

  const pct = (v: number) => Math.min(100, Math.max(0, ((v - min) / (max - min)) * 100));
</script>

<div class="meter" class:idle={value == null}>
  <span class="lbl name">{label}</span>
  <div class="scale">
    <div class="bar">
      {#each zones as z}
        <i class="zone" style:left="{pct(z.from)}%" style:width="{pct(z.to) - pct(z.from)}%" style:background={z.color}></i>
      {/each}
      <i class="fill" style:width="{value == null ? 0 : pct(value)}%"></i>
      {#if value != null}<i class="needle" style:left="{pct(value)}%"></i>{/if}
    </div>
    <div class="ticks">
      {#each ticks as tk}
        <span style:left="{pct(tk)}%">{tk}</span>
      {/each}
    </div>
  </div>
  <span class="val num"><b>{value == null ? "—" : value.toFixed(0)}</b> <span class="lbl">{unit}</span></span>
</div>

<style>
  .meter {
    display: grid;
    grid-template-columns: 3.2em minmax(120px, 260px) 6em;
    align-items: start;
    gap: 10px;
  }
  .meter.idle .scale {
    opacity: 0.5;
  }
  .name {
    line-height: 12px;
  }
  .bar {
    position: relative;
    height: 12px;
    background: var(--line);
    border-radius: 2px;
    overflow: hidden;
  }
  .zone {
    position: absolute;
    top: 0;
    bottom: 0;
    opacity: 0.35;
  }
  .fill {
    position: absolute;
    left: 0;
    top: 3px;
    bottom: 3px;
    background: var(--text);
    opacity: 0.35;
    transition: width 0.15s ease-out;
  }
  .needle {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    margin-left: -1px;
    background: var(--text);
    transition: left 0.15s ease-out;
  }
  .ticks {
    position: relative;
    height: 12px;
    margin-top: 2px;
    color: var(--muted);
    font-size: 10px;
  }
  .ticks span {
    position: absolute;
    transform: translateX(-50%);
  }
  .ticks span:first-child {
    transform: none;
  }
  .ticks span:last-child {
    transform: translateX(-100%);
  }
  .lbl {
    color: var(--muted);
  }
  .val {
    line-height: 12px;
    white-space: nowrap;
  }
</style>
