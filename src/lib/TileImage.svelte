<script lang="ts">
  // 画像と、未受信タイルの網掛け。画像は PNG のバイト列で受け取る
  let {
    png,
    width,
    height,
    tileSize = 16,
    missing = [],
    placeholder = "",
  }: { png: Uint8Array | null; width: number; height: number; tileSize?: number; missing?: number[]; placeholder?: string } =
    $props();

  let url = $state<string | null>(null);
  $effect(() => {
    if (!png || png.length === 0) {
      url = null;
      return;
    }
    const u = URL.createObjectURL(new Blob([png as BlobPart], { type: "image/png" }));
    url = u;
    return () => URL.revokeObjectURL(u);
  });

  const tilesX = $derived(Math.ceil(width / tileSize));
  const holes = $derived(
    missing.map((i) => ({ i, x: (i % tilesX) * tileSize, y: Math.floor(i / tilesX) * tileSize })),
  );
</script>

<div class="frame">
  {#if url}
    <div class="pic" style:aspect-ratio="{width} / {height}" style:width="min(100cqw, calc(100cqh * {width / height}))">
      <img src={url} alt="" />
      {#if holes.length > 0}
        <svg viewBox="0 0 {width} {height}" preserveAspectRatio="none">
          <defs>
            <pattern id="hatch" width="4" height="4" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
              <rect width="2" height="4" fill="rgba(255,90,90,0.55)" />
            </pattern>
          </defs>
          {#each holes as h (h.i)}
            <rect x={h.x} y={h.y} width={tileSize} height={tileSize} fill="url(#hatch)" />
          {/each}
        </svg>
      {/if}
    </div>
  {:else}
    <p class="empty">{placeholder}</p>
  {/if}
</div>

<style>
  .frame {
    flex: 1;
    min-height: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    background: #000;
    border: 1px solid var(--line);
    border-radius: 4px;
    padding: 8px;
    container-type: size;
  }
  .pic {
    position: relative;
  }
  .pic img,
  .pic svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    image-rendering: pixelated;
  }
  .empty {
    color: var(--muted);
    max-width: 32em;
    text-align: center;
    line-height: 1.6;
  }
</style>
