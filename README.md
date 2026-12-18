# Kakera

アマチュア無線向けのデジタル SSTV です。画像を小さなタイル (欠片) に分け、
狭い FSK のレーンを何本も並べて同時に送ります。SSB・FM・オーディオケーブル直結の
どれでも使えるよう、帯域・速度・誤り訂正は設定で変えられます。

- 1 タイルは単独で復号できるので、欠けた所だけが穴になる
- 受信側は足りないタイルの番号を送り返して再送を頼める (受信できなかったレーンも伝え、送信側はそのレーンを避ける)
- 送る順番は送信側が選べる (粗い順・上から・中央から・ばらばら)
- **暗号化なし**。形式はすべて [docs/PROTOCOL.md](docs/PROTOCOL.md) に公開
- コールサインは **合成音声 (フォネティック)** と **画像への書き込み** で送出。このソフトを持っていない局でも識別できる

## 構成

rarvs と同じ構成です (Cargo ワークスペース + SvelteKit 3 / Svelte 5 + Tauri 2)。

| 場所 | 内容 |
|---|---|
| `crates/kakera-core` | 方式の本体 (画像符号化・フレーム・RS・変復調・ストリーミング受信)。CLI `kakera` 付き |
| `src-tauri` | アプリ本体。cpal で音声入出力、シリアル RTS/DTR で PTT、OS の音声合成で ID |
| `src` | Svelte の UI |
| `docs/PROTOCOL.md` | 伝送方式の仕様 |

## 開発

```powershell
npm install
npm run tauri dev
```

`npm run dev` だけを起動して普通のブラウザで http://localhost:1420 を開くと、
モック (`src/lib/devmock.ts`) のデータで UI を確認できます。

テスト:

```powershell
cargo test --workspace
```

## CLI (無線機なしで試す)

```powershell
cargo run --release -p kakera-core --bin kakera -- tx crates/kakera-core/test/card.png tx.wav --call JA1ZZZ --voice
cargo run --release -p kakera-core --bin kakera -- sim tx.wav ch.wav --snr 3 --offset 40 --ppm 300
cargo run --release -p kakera-core --bin kakera -- rx ch.wav rx.png
```

`sim` は回線シミュレータです (白色雑音・同調ずれ・サウンドカードのクロック誤差・妨害キャリア)。
`rx` が未受信タイルと受信できなかったレーンを表示するので、`nak` で再送要求を作り、
`tx --only … --avoid-lanes …` で再送できます。

## 性能 (SSB プリセット、シミュレーション)

320×240 の画像 (300 タイル、約 16 kB) で約 2 分 37 秒。

| 条件 (SNR は 3 kHz 帯域) | 結果 |
|---|---|
| SNR 3 dB、同調ずれ +40 Hz、クロック誤差 300 ppm | 300/300 |
| SNR 10 dB、レーン上に強い妨害キャリア | 239/300 → 不良レーンを避けた再送で 300/300 |
| SNR 2 dB 以下 | 大半を失う (硬判定 RS の限界) |

### 変調方式の比較 (SSB 配置、同調ずれ +40 Hz、300 ppm、シミュレーション)

`modulation` は 2FSK / 4FSK / 差動 BPSK / 差動 QPSK / GMSK から選べます (設定の「変調方式」、CLI は `--mod`)。
320×240 の画像を全部受信できた最低の SNR (試した 12 / 8 / 5 / 3 / 1 dB のうち):

| プリセット | 方式 | 所要時間 | 全タイル受信できた SNR |
|---|---|---|---|
| `ssb` | 2FSK ×7 レーン | 157 秒 | 3 dB |
| `ssb-fsk4` | 4FSK ×5 レーン | 104 秒 | 3 dB |
| `ssb-bpsk` | BPSK ×7 レーン | 157 秒 | 1 dB |
| `ssb-qpsk` | QPSK ×7 レーン | 79 秒 | 5 dB |
| `ssb-gmsk` | GMSK ×7 レーン | 157 秒 | 約 9 dB (64×48 の小画像で確認、上の表とは条件が違う) |
| `ssb-single` | QPSK ×1 レーン (1200 baud) | 40 秒 | 6 dB |
| `ssb-single-bpsk` | BPSK ×1 レーン (1200 baud) | 79 秒 | 3〜6 dB |

GMSK は包絡線が一定で送信機の非線形に強い代わりに、周波数弁別で復調するため低 SNR には弱くなります。
BPSK は同じ速度で最も強く、QPSK は倍速の代わりに SNR が要ります。
PSK は差動検波なので搬送波の再生は不要ですが、レーン周波数を baud の整数倍の格子に置いてください。

## これから

- 軟判定の誤り訂正 (畳み込み + ビタビ、LDPC など) で 2〜3 dB 改善
- 低速で頑健なプリセット (HF の弱い信号向け)
- 受信のたびに全体を復調し直している所を、続きから復調するように (長いバーストで CPU を食う)
- CAT 制御 (hamlib) による PTT・周波数の取得

## 運用上の注意

送信前に、使う周波数帯と電波型式でこの方式を運用できるかを各国の規則で確認してください。
日本では付属装置の追加や電波型式の届出が必要になる場合があります。
