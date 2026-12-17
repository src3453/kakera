// 表示言語の切り替え (rarvs と同じ方式)。
// - 初回は OS の言語に合わせ、選んだ設定は localStorage に残す
// - 日本語の原文は呼び出し側に置き、英語の対訳だけを en.ts に持つ (gettext 風)
import { en } from "./i18n/en.ts";

export type Locale = "ja" | "en";
export type LocalePreference = "auto" | Locale;
export type Vars = Record<string, string | number>;

const STORAGE_KEY = "kakera-locale";

function osLocale(): Locale {
  if (typeof navigator === "undefined") return "ja";
  const l = (navigator.languages?.[0] ?? navigator.language ?? "").toLowerCase();
  return l.startsWith("ja") || !l ? "ja" : "en";
}
function readPreference(): LocalePreference {
  try {
    const v = localStorage.getItem(STORAGE_KEY);
    if (v === "ja" || v === "en" || v === "auto") return v;
  } catch {}
  return "auto";
}

const initial = readPreference();
let preferenceState = $state<LocalePreference>(initial);
let localeState = $state<Locale>(initial === "auto" ? osLocale() : initial);

export const i18n = {
  get locale(): Locale {
    return localeState;
  },
  get preference(): LocalePreference {
    return preferenceState;
  },
  setPreference(p: LocalePreference) {
    preferenceState = p;
    localeState = p === "auto" ? osLocale() : p;
    try {
      localStorage.setItem(STORAGE_KEY, p);
    } catch {}
    if (typeof document !== "undefined") document.documentElement.lang = localeState;
  },
};

function fill(text: string, vars?: Vars): string {
  if (!vars) return text;
  return text.replace(/\{(\w+)\}/g, (m, k: string) => (k in vars ? String(vars[k]) : m));
}

/** UI の文言。英語がなければ日本語のまま */
export function t(key: string, ja: string, vars?: Vars): string {
  return fill(localeState === "en" ? (en[key] ?? ja) : ja, vars);
}

/** エンジンが返す日本語のメッセージ (ログ・エラー) の対訳。前方一致で置き換える */
export function engineText(raw: string): string {
  if (localeState !== "en" || !raw) return raw;
  for (const [ja, e] of ENGINE_PREFIXES) {
    if (raw.startsWith(ja)) return e + raw.slice(ja.length);
  }
  return raw;
}
const ENGINE_PREFIXES: [string, string][] = [
  ["バースト検出 同調ずれ", "Burst detected, tuning offset"],
  ["バースト終了", "Burst end"],
  ["画像 ", "Image "],
  ["送信 セッション", "Transmit session"],
  ["再送要求 → ", "Re-send request → "],
  ["再送 ", "Re-send "],
  ["送信完了", "Transmission complete"],
  ["送信を中止しました", "Transmission stopped"],
  ["受信開始: ", "Listening: "],
  ["ファイルを復号: ", "Decoding file: "],
  ["WAV に保存: ", "Saved WAV: "],
  ["音声IDを生成できません: ", "Cannot synthesise voice ID: "],
  ["コールサインを設定してください", "Set your callsign"],
  ["画像が読み込まれていません", "No image loaded"],
  ["まだ画像ヘッダーを受信していません", "No image header received yet"],
  ["受信画像がありません", "Nothing received yet"],
  ["送信中です", "Already transmitting"],
];
