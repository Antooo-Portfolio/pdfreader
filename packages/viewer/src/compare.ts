/** Comparaison de deux versions : tri des différences, images, défilement commun. Fonctions pures. */
import type { ChangePlace, ComparePicture, CompareTexts, DocChange } from "./engine";
import { type DocLayout, rowAt } from "./layout";

export type Family = "text" | "format" | "look";

export function familyOf(c: DocChange): Family {
  return c.kind === "format" ? "format" : c.kind === "look" ? "look" : "text";
}

const place = (p: ComparePicture): ChangePlace => ({ page: p.page, rects: [p.rect] });

/** Images des pages dont le texte a glissé : celles qui ne sont que d'un côté. Une image répétée des
 *  deux côtés (logo sur chaque page) ne compte pas, même si le nombre de pages a changé. */
export function pictureChanges(old: ComparePicture[], next: ComparePicture[], pairs: CompareTexts["pairs"]): DocChange[] {
  const byId = (list: ComparePicture[]) => {
    const m = new Map<string, ComparePicture[]>();
    for (const p of list) m.set(p.id, [...(m.get(p.id) ?? []), p]);
    return m;
  };
  const [a, b] = [byId(old), byId(next)];
  const only = (mine: Map<string, ComparePicture[]>, theirs: Map<string, ComparePicture[]>) =>
    [...mine].flatMap(([id, list]) => {
      const n = theirs.get(id)?.length ?? 0;
      return n === 0 ? list : n < 3 && list.length < 3 ? list.slice(n) : [];
    });
  // Endroit correspondant dans l'autre version : la page de la paire, à la même hauteur.
  const beside = (page: number, side: 0 | 1): number => {
    let best = 0;
    let from = -1;
    for (const pair of pairs) {
      const [mine, other] = [pair[side], pair[1 - side]];
      if (mine != null && other != null && mine <= page && mine > from) [from, best] = [mine, other];
    }
    return best;
  };
  const change = (p: ComparePicture, side: 0 | 1): DocChange => {
    const here: [number, number] = [p.page, p.rect[1]];
    const there: [number, number] = [beside(p.page, side), p.rect[1]];
    return {
      kind: "look",
      old: side === 0 ? [place(p)] : [],
      new: side === 1 ? [place(p)] : [],
      oldText: "",
      newText: "",
      oldAt: side === 0 ? here : there,
      newAt: side === 1 ? here : there,
      repeated: false,
    };
  };
  return [...only(a, b).map((p) => change(p, 0)), ...only(b, a).map((p) => change(p, 1))];
}

export const byPosition = (x: DocChange, y: DocChange) => x.newAt[0] - y.newAt[0] || x.newAt[1] - y.newAt[1] || x.oldAt[0] - y.oldAt[0] || x.oldAt[1] - y.oldAt[1];

/** Moins d'un mot sur dix en commun : sans doute pas deux versions du même document. */
export const unrelated = (c: CompareTexts) => Math.max(c.oldWords, c.newWords) >= 20 && c.sameWords * 10 < Math.max(c.oldWords, c.newWords);

/** Endroit d'un document (page, hauteur en points) vers le contenu défilant, et inversement. */
export const toPx = (l: DocLayout, [page, y]: [number, number], k: number) => (l.boxes[page]?.top ?? 0) + y * k;
export function fromPx(l: DocLayout, px: number, k: number): [number, number] {
  const page = rowAt(l.rows, px);
  return [page, (px - (l.boxes[page]?.top ?? 0)) / k];
}

/** Repères communs aux deux contenus défilants, en px, bornés par le haut et le bas. */
export function railsOf(anchors: CompareTexts["anchors"], a: DocLayout, b: DocLayout, k: number): [number, number][] {
  const out: [number, number][] = [[0, 0]];
  for (const [p, y, q, z] of anchors) {
    const at: [number, number] = [toPx(a, [p, y], k), toPx(b, [q, z], k)];
    const last = out[out.length - 1]!;
    if (at[0] > last[0] && at[1] > last[1] && at[0] < a.height && at[1] < b.height) out.push(at);
  }
  out.push([a.height, b.height]);
  return out;
}

/** Hauteur correspondante de l'autre côté. `from` : côté de `v`. */
export function follow(rails: [number, number][], v: number, from: 0 | 1): number {
  const to = from === 0 ? 1 : 0;
  let lo = 0;
  let hi = rails.length - 1;
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (rails[mid]![from] <= v) lo = mid;
    else hi = mid;
  }
  const [a, b] = [rails[lo]!, rails[hi]!];
  const span = b[from] - a[from];
  return a[to] + (span > 0 ? (Math.min(Math.max(v, a[from]), b[from]) - a[from]) / span : 0) * (b[to] - a[to]);
}
