/** Vérification orthographique de plusieurs textes : les fautes une à une, et les corrections faites. */
import { getLanguage, locale } from "@pdfreader/ui";
import type { Mistake } from "./engine";

/** Variantes montrées ; les autres emploient le même dictionnaire que l'une d'elles. */
const REGIONS = ["FR", "BE", "CA", "CH", "US", "GB", "AU", "DE", "AT", "ES", "MX", "PT", "BR", "IT", "NL"];

/** Langues à proposer, de la plus probable à la moins probable. */
export function usefulLanguages(tags: string[]): string[] {
  const base = (l: string) => l.split("-")[0] ?? l;
  const shown = tags.filter((l) => {
    const region = l.split("-").pop() ?? "";
    const known = (x: string) => REGIONS.includes(x.split("-").pop() ?? "");
    const same = tags.filter((x) => base(x) === base(l));
    return known(l) || region === l || (!same.some(known) && same[0] === l);
  });
  const own = [navigator.language, `${getLanguage()}-${getLanguage() === "fr" ? "FR" : "US"}`];
  const rank = (l: string) => (base(l) !== getLanguage() ? 100 : 0) + (own.includes(l) ? own.indexOf(l) : 10 + (REGIONS.indexOf(l.split("-").pop() ?? "") + 1 || 99));
  return shown.sort((a, b) => rank(a) - rank(b) || a.localeCompare(b));
}

export function languageName(tag: string): string {
  try {
    const name = new Intl.DisplayNames([locale()], { type: "language", languageDisplay: "standard" }).of(tag) ?? tag;
    return name.charAt(0).toLocaleUpperCase(locale()) + name.slice(1);
  } catch {
    return tag;
  }
}

export interface Pass {
  /** Textes, corrections comprises. */
  texts: string[];
  /** Fautes qui restent à voir, dans l'ordre. */
  left: Mistake[];
  fixed: number;
}

export const wordOf = (p: Pass, m: Mistake) => (p.texts[m.text] ?? "").slice(m.start, m.start + m.length);

/** Corrige une faute : les suivantes du même texte se décalent. Un mot répété part avec le blanc qui le précède. */
export function correct(p: Pass, m: Mistake, by: string): Pass {
  const text = p.texts[m.text] ?? "";
  let start = m.start;
  if (!by) while (start > 0 && /\s/.test(text[start - 1] ?? "")) start--;
  const end = m.start + m.length;
  const shift = by.length - (end - start);
  return {
    texts: p.texts.map((x, i) => (i === m.text ? text.slice(0, start) + by + text.slice(end) : x)),
    left: p.left.filter((x) => x !== m).map((x) => (x.text === m.text && x.start >= end ? { ...x, start: x.start + shift } : x)),
    fixed: p.fixed + 1,
  };
}

/** La même faute partout où elle reste à voir. */
export function correctAll(p: Pass, m: Mistake, by: string): Pass {
  const word = wordOf(p, m);
  let next = p;
  for (;;) {
    const same = next.left.find((x) => !x.repeated && wordOf(next, x) === word);
    if (!same) return next;
    next = correct(next, same, by);
  }
}

/** Mot laissé tel quel : cette fois, ou partout. */
export function skip(p: Pass, m: Mistake, everywhere: boolean): Pass {
  const word = wordOf(p, m);
  return { ...p, left: p.left.filter((x) => x !== m && !(everywhere && !x.repeated && !m.repeated && wordOf(p, x) === word)) };
}

/** Le passage autour de la faute : avant, faute, après, coupés à un mot entier. */
export function around(p: Pass, m: Mistake, room = 90): [string, string, string] {
  const text = p.texts[m.text] ?? "";
  let from = Math.max(0, m.start - room);
  let to = Math.min(text.length, m.start + m.length + room);
  if (from > 0) from = Math.min(m.start, from + Math.max(0, text.slice(from, m.start).search(/\s/) + 1));
  if (to < text.length) to = Math.max(m.start + m.length, text.lastIndexOf(" ", to));
  return [(from > 0 ? "… " : "") + text.slice(from, m.start), wordOf(p, m), text.slice(m.start + m.length, to) + (to < text.length ? " …" : "")];
}
