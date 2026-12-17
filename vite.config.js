import { defineConfig } from "vite";
import { sveltekit } from "@sveltejs/kit/vite";
import adapter from "@sveltejs/adapter-static";
import { vitePreprocess } from "@sveltejs/vite-plugin-svelte";
// @ts-expect-error type error without @types/node package
import process from "node:process";
const host = process.env.TAURI_DEV_HOST;

export default defineConfig(() => ({
  plugins: [
    // SvelteKit 3 では svelte.config.js の代わりにここで設定する。
    // Tauri には SSR 用の Node サーバーがないので、adapter-static の fallback で SPA にする。
    sveltekit({
      preprocess: vitePreprocess(),
      adapter: adapter({ fallback: "index.html" }),
    }),
  ],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || "127.0.0.1",
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
    watch: {
      // Cargo の出力と Rust クレートは監視しない (ビルド中の .exe がロックされ EBUSY になる)
      ignored: ["**/src-tauri/**", "**/target/**", "**/crates/**"],
    },
  },
}));
