import { memo, useMemo } from "react";
import type { CSSProperties, ReactNode } from "react";
import type { Box, ReadNode, Reading, TextWord } from "./engine";

/** Sans balises : une ligne de la page = un paragraphe, dans l'ordre du fichier. */
export function plainReading(lines: TextWord[][]): ReadNode[] {
  return lines.flatMap((l) => {
    const text = l.map((w) => w.t).join("").trim();
    if (!text) return [];
    const x = Math.min(...l.map((w) => w.x));
    const y = Math.min(...l.map((w) => w.y));
    const rect: Box = [x, y, Math.max(...l.map((w) => w.x + w.w)) - x, Math.max(...l.map((w) => w.y + w.h)) - y];
    return [{ role: "p" as const, text, rect }];
  });
}

const ROLES: Partial<Record<ReadNode["role"], string>> = {
  p: "paragraph",
  h: "heading",
  list: "list",
  item: "listitem",
  table: "table",
  row: "row",
  cell: "cell",
  figure: "img",
};

function place(rect: Box, k: number, length: number): CSSProperties {
  const [x, y, w, h] = rect;
  // Taille pour que le texte tienne dans son cadre : ce qui dépasserait serait annoncé hors écran.
  const fontSize = Math.max(1, Math.min(16, Math.sqrt((w * h * k * k) / (Math.max(1, length) * 0.8))));
  return { position: "absolute", left: x * k, top: y * k, width: Math.max(1, w * k), height: Math.max(1, h * k), overflow: "hidden", fontSize, lineHeight: 1.1 };
}

const lengthOf = (n: ReadNode): number => (n.text?.length ?? 0) + (n.kids ?? []).reduce((s, c) => s + lengthOf(c), 0);

/** Cadre d'un élément et de tout ce qu'il contient. */
function boundsOf(n: ReadNode): Box | undefined {
  return [n.rect, ...(n.kids ?? []).map(boundsOf)].reduce<Box | undefined>((a, b) => {
    if (!a || !b) return a ?? b;
    const [x, y] = [Math.min(a[0], b[0]), Math.min(a[1], b[1])];
    return [x, y, Math.max(a[0] + a[2], b[0] + b[2]) - x, Math.max(a[1] + a[3], b[1] + b[3]) - y];
  }, undefined);
}

/** Ce qui se trouve dans la page en plus de son texte : champ ou lien (`owns` : son élément, ailleurs dans le document) ou
 *  commentaire (`text`). */
export interface Extra {
  rect: Box;
  owns?: string;
  text?: string;
}

/** Où annoncer chaque extra : dans la ligne ou le paragraphe qui le contient, sinon celui juste à sa gauche, sinon le plus
 *  proche au-dessus. Sans rien de tel (`null`), en tête de page. */
export function placeExtras(nodes: ReadNode[], extras: Extra[]): Map<ReadNode | null, Extra[]> {
  const spots: { node: ReadNode; rect: Box }[] = [];
  const walk = (list: ReadNode[]) =>
    list.forEach((n) => {
      // Le contenu d'une image n'est pas lu, seulement sa description.
      if (n.role === "figure") return;
      // Jamais directement dans un tableau ou une liste : dans une case, un point.
      if (n.rect && n.role !== "table" && n.role !== "row" && n.role !== "list") spots.push({ node: n, rect: n.rect });
      if (n.kids) walk(n.kids);
    });
  walk(nodes);
  const out = new Map<ReadNode | null, Extra[]>();
  const sorted = [...extras].sort((a, b) => a.rect[1] - b.rect[1] || a.rect[0] - b.rect[0]);
  for (const e of sorted) {
    const [x, y, w, h] = e.rect;
    const [cx, cy] = [x + w / 2, y + h / 2];
    let best: ReadNode | null = null;
    let least = Infinity;
    for (const { node, rect: [nx, ny, nw, nh] } of spots) {
      const inside = cx >= nx && cx <= nx + nw && cy >= ny - 1 && cy <= ny + nh + 1;
      const level = Math.min(ny + nh, y + h) - Math.max(ny, y) > Math.min(nh, h) * 0.4;
      const above = ny + nh <= cy;
      if (!inside && !(level && nx <= cx) && !above) continue;
      const aside = Math.max(0, nx - cx, x - (nx + nw));
      // Même ligne d'abord ; au-dessus, la distance verticale compte plus que le décalage.
      const far = inside ? nw * nh * 1e-7 : level ? 1 + aside : 1e4 + (cy - ny - nh) * 10 + aside;
      if (far < least) [best, least] = [node, far];
    }
    out.set(best, [...(out.get(best) ?? []), e]);
  }
  return out;
}

const Extras = ({ list }: { list?: Extra[] }) =>
  list?.map((e, i) =>
    e.owns ? (
      <span key={`x${i}`} aria-owns={e.owns} />
    ) : (
      <span key={`x${i}`} role="note">
        {e.text}
      </span>
    ),
  );

/** `placed` : un parent a déjà sa place dans la page, le texte y coule ; `from` : son coin. */
function render(nodes: ReadNode[], k: number, placed: boolean, extras: Map<ReadNode | null, Extra[]>, from: [number, number] = [0, 0]): ReactNode {
  return nodes.map((n, i) => {
    const here = !placed && n.rect !== undefined;
    // Un tableau sans cadre à lui serait annoncé sans position.
    const frame = !placed && n.role === "table" ? boundsOf(n) : undefined;
    const box = frame ?? (here ? n.rect : undefined);
    return (
      <div
        key={i}
        role={n.role === "header" ? (n.of_row ? "rowheader" : "columnheader") : ROLES[n.role]}
        aria-level={n.role === "h" ? n.level : undefined}
        aria-label={n.alt || undefined}
        aria-colspan={n.cols}
        aria-rowspan={n.rows}
        lang={n.lang || undefined}
        style={{
          ...(box ? place([box[0] - from[0], box[1] - from[1], box[2], box[3]], k, lengthOf(n)) : null),
          ...(placed ? { display: "inline" } : null),
        }}
      >
        {n.text}
        {n.kids && render(n.kids, k, placed || here, extras, frame ? [frame[0], frame[1]] : from)}
        <Extras list={extras.get(n)} />
      </div>
    );
  });
}

/** Ce que lit un lecteur d'écran : des phrases entières, dans l'ordre de lecture, avec titres,
 *  listes, tableaux et images décrites, champs, liens et commentaires à leur place. Invisible, hors de la sélection et de la souris. La couche
 *  de mots (un cadre par mot, pour la sélection) lui est cachée : il la lirait mot à mot. */
export const ReadingLayer = memo(function ReadingLayer({ lines, reading, k, extras }: { lines: TextWord[][]; reading: Reading | null; k: number; extras: Extra[] }) {
  const nodes = useMemo(() => reading?.nodes ?? plainReading(lines), [reading, lines]);
  const placed = useMemo(() => placeExtras(nodes, extras), [nodes, extras]);
  return (
    <div data-reading={reading ? "tags" : "lines"} lang={reading?.lang || undefined} className="pointer-events-none absolute inset-0 text-transparent select-none">
      <Extras list={placed.get(null)} />
      {render(nodes, k, false, placed)}
    </div>
  );
});
