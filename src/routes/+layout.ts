// Tauri には SSR 用の Node サーバーがないので SPA として動かす
export const ssr = false;

// 普通のブラウザで開いたとき (開発中の見た目確認) だけモックを入れる
if (import.meta.env.DEV && typeof window !== "undefined" && !("__TAURI_INTERNALS__" in window)) {
  const { installDevMock } = await import("#lib/devmock.ts");
  installDevMock();
}
