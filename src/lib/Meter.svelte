<script lang="ts">
  // アナログ針メーター。value が null のときは針を左端に戻して薄く表示する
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

  const CX = 60;
  const CY = 58;
  const R = 44;
  const SWEEP = 120; // 左右 ±60°
  const frac = (v: number) => Math.min(1, Math.max(0, (v - min) / (max - min)));
  const angle = (v: number) => -SWEEP / 2 + SWEEP * frac(v); // 0° = 真上
  const pt = (v: number, r: number) => {
    const a = (angle(v) * Math.PI) / 180;
    return { x: CX + r * Math.sin(a), y: CY - r * Math.cos(a) };
  };
  const arc = (a: number, b: number, r: number) => {
    const p = pt(a, r);
    const q = pt(b, r);
    return `M${p.x.toFixed(2)} ${p.y.toFixed(2)} A${r} ${r} 0 0 1 ${q.x.toFixed(2)} ${q.y.toFixed(2)}`;
  };
  const rot = $derived(angle(value ?? min));
</script>

<div class="meter" class:idle={value == null}>
  <svg viewBox="0 0 120 74" role="img" aria-label="{label} {value == null ? '-' : value.toFixed(0)} {unit}">
    <path d={arc(min, max, R)} class="track" />
    {#each zones as z}
      <path d={arc(z.from, z.to, R)} class="zone" stroke={z.color} />
    {/each}
    {#each ticks as tk}
      {@const a = pt(tk, R + 3)}
      {@const b = pt(tk, R - 5)}
      {@const c = pt(tk, R + 10)}
      <line x1={a.x} y1={a.y} x2={b.x} y2={b.y} class="tick" />
      <text x={c.x} y={c.y} class="tl">{tk}</text>
    {/each}
    <g class="needle" style:transform="rotate({rot}deg)" style:transform-origin="{CX}px {CY}px">
      <line x1={CX} y1={CY + 4} x2={CX} y2={CY - R + 2} />
    </g>
    <circle cx={CX} cy={CY} r="3.5" class="hub" />
  </svg>
  <div class="cap"><span class="lbl">{label}</span> <span class="val num">{value == null ? "—" : value.toFixed(0)}</span> <span class="lbl">{unit}</span></div>
</div>

<style>
  .meter {
    width: 132px;
    flex: none;
  }
  .meter.idle svg {
    opacity: 0.5;
  }
  svg {
    display: block;
    width: 100%;
    height: auto;
    overflow: visible;
  }
  .track,
  .zone {
    fill: none;
    stroke-width: 4;
  }
  .track {
    stroke: var(--line);
  }
  .zone {
    opacity: 0.85;
  }
  .tick {
    stroke: var(--muted);
    stroke-width: 0.8;
  }
  .tl {
    fill: var(--muted);
    font-size: 6.5px;
    text-anchor: middle;
    dominant-baseline: middle;
  }
  .needle {
    transition: transform 0.18s ease-out;
  }
  .needle line {
    stroke: var(--text);
    stroke-width: 1.4;
    stroke-linecap: round;
  }
  .hub {
    fill: var(--text);
  }
  .cap {
    text-align: center;
    font-size: 12px;
    margin-top: -2px;
  }
  .lbl {
    color: var(--muted);
  }
  .val {
    font-weight: 600;
  }
</style>
