/** Lecture à voix haute par la synthèse vocale de Windows (Web Speech API de WebView2) : aucune
 *  donnée ne quitte l'ordinateur avec les voix installées localement. */
import { getLanguage, t } from "@pdfreader/ui";
import type { ReadNode, Reading, TextWord } from "./engine";

export const speechAvailable = () => typeof window !== "undefined" && "speechSynthesis" in window && typeof SpeechSynthesisUtterance !== "undefined";

/** Texte lisible d'une page, à partir de sa couche de texte. */
export function pageText(lines: TextWord[][]): string {
  return lines
    .map((l) => l.map((w) => w.t).join("").trim())
    .filter(Boolean)
    .join("\n");
}

/** Un passage à lire, dans sa langue si le document la donne. */
export interface Passage {
  text: string;
  lang?: string;
}

/** Passages d'une page balisée : un par titre, paragraphe, point de liste ou ligne de tableau. */
export function readingPassages(r: Reading): Passage[] {
  const out: Passage[] = [];
  const words = (n: ReadNode): string => (n.alt ? t("Image : {description}", { description: n.alt }) : [n.text ?? "", ...(n.kids ?? []).map(words)].filter(Boolean).join(" "));
  const walk = (n: ReadNode, lang: string) => {
    const l = n.lang || lang;
    const push = (text: string) => text.trim() && out.push({ text: text.trim(), lang: l || undefined });
    if (n.role === "row") push((n.kids ?? []).map(words).filter(Boolean).join(", "));
    else {
      if (n.text || n.alt) push(words({ ...n, kids: undefined }));
      for (const c of n.kids ?? []) walk(c, l);
    }
  };
  for (const n of r.nodes) walk(n, r.lang);
  return out;
}

/** Découpe en morceaux de taille raisonnable, aux fins de phrase si possible : les voix de
 *  Windows coupent parfois les textes trop longs. */
export function chunks(text: string, max = 240): string[] {
  const out: string[] = [];
  const sentences = text.replace(/\s+/g, " ").match(/[^.!?;:…]+[.!?;:…]*\s*/g) ?? [];
  let cur = "";
  for (const s of sentences) {
    if ((cur + s).length > max && cur) {
      out.push(cur.trim());
      cur = "";
    }
    if (s.length > max) {
      for (let i = 0; i < s.length; i += max) out.push(s.slice(i, i + max).trim());
    } else cur += s;
  }
  if (cur.trim()) out.push(cur.trim());
  return out.filter(Boolean);
}

/** Voix installée sur l'ordinateur pour la langue d'un passage : jamais une voix en ligne. */
function localVoice(lang: string): SpeechSynthesisVoice | undefined {
  const voices = window.speechSynthesis.getVoices().filter((v) => v.localService);
  const same = (v: SpeechSynthesisVoice) => v.lang.toLowerCase().replace("_", "-");
  const l = lang.toLowerCase();
  return voices.find((v) => same(v) === l) ?? voices.find((v) => same(v).split("-")[0] === l.split("-")[0]);
}

function voiceFor(lang: string): SpeechSynthesisVoice | undefined {
  const voices = window.speechSynthesis.getVoices();
  const base = lang.slice(0, 2);
  return voices.find((v) => v.lang === lang && v.localService) ?? voices.find((v) => v.lang.startsWith(base) && v.localService) ?? voices.find((v) => v.lang.startsWith(base));
}

/** Lit des passages ; `done` est appelé à la fin (pas en cas d'arrêt). Renvoie une fonction d'arrêt. */
export function speak(passages: Passage[], done: () => void): () => void {
  const synth = window.speechSynthesis;
  const lang = getLanguage() === "en" ? "en-US" : "fr-FR";
  const voice = voiceFor(lang);
  const parts = passages.flatMap((p) => {
    const own = p.lang ? localVoice(p.lang) : undefined;
    return chunks(p.text).map((text) => ({ text, voice: own ?? voice, lang: own?.lang ?? voice?.lang ?? lang }));
  });
  let stopped = false;
  synth.cancel();
  if (parts.length === 0) {
    queueMicrotask(done);
    return () => undefined;
  }
  parts.forEach((p, i) => {
    const u = new SpeechSynthesisUtterance(p.text);
    u.lang = p.lang;
    if (p.voice) u.voice = p.voice;
    if (i === parts.length - 1)
      u.onend = () => {
        if (!stopped) done();
      };
    synth.speak(u);
  });
  return () => {
    stopped = true;
    synth.cancel();
  };
}
