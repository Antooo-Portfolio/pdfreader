/** Disposition des pages sur le papier : plusieurs par feuille, livret, affiche. Le moteur imprime les
 *  cases dans l'ordre donné ici ; l'aperçu s'appuie sur les mêmes calculs. */
import type { PrintGrid } from "./engine";

export type PrintLayout = "single" | "several" | "booklet" | "poster";
/** Pages par feuille, ou feuilles par affiche. */
export const CELL_COUNTS = [2, 4, 6, 9, 16] as const;
export type BookletSides = "both" | "front" | "back";

/** Blanc entre les pages d'une feuille et recouvrement d'une affiche (points), comme dans le moteur. */
export const GUTTER = 12;
export const OVERLAP = 28.35;

type Size = [number, number];

const SHAPES: Record<number, Size> = { 2: [2, 1], 4: [2, 2], 6: [3, 2], 9: [3, 3], 16: [4, 4] };

/** Côtés d'une case (ou de l'affiche entière), en points, sur une feuille de cette taille. */
export function cellSize(grid: PrintGrid, [w, h]: Size): Size {
  const { cols, rows, kind } = grid;
  if (kind === "poster") return [cols * w - (cols - 1) * OVERLAP, rows * h - (rows - 1) * OVERLAP];
  const gap = kind === "booklet" ? 0 : GUTTER;
  return [(w - (cols - 1) * gap) / cols, (h - (rows - 1) * gap) / rows];
}

/** Grille et sens de la feuille qui montrent ces pages le plus en grand ; `sheet` : feuille en portrait. */
export function bestGrid(kind: "pages" | "poster", count: number, page: Size, sheet: Size, orientation: "auto" | "portrait" | "landscape", lines: boolean): { grid: PrintGrid; landscape: boolean } {
  const [a, b] = SHAPES[count] ?? [1, 1];
  let best: { grid: PrintGrid; landscape: boolean; k: number } | null = null;
  for (const landscape of [false, true]) {
    if (orientation !== "auto" && landscape !== (orientation === "landscape")) continue;
    for (const [cols, rows] of a === b ? [[a, b] as Size] : ([[a, b], [b, a]] as Size[])) {
      const grid: PrintGrid = { kind, cols, rows, lines };
      const [w, h] = cellSize(grid, landscape ? [sheet[1], sheet[0]] : sheet);
      const k = Math.min(w / page[0], h / page[1]);
      if (!best || k > best.k + 1e-6) best = { grid, landscape, k };
    }
  }
  return best!;
}

/** Ordre des pages d'un livret : deux par face, -1 pour une page blanche ; recto puis verso de chaque
 *  feuille. Reliure à droite : pour les langues lues de droite à gauche. */
export function bookletPages(pages: number[], sides: BookletSides, rightBinding: boolean): number[] {
  const total = Math.ceil(pages.length / 4) * 4;
  const at = (i: number) => pages[i] ?? -1;
  const out: number[] = [];
  for (let s = 0; s < total / 4; s++) {
    const front = [at(total - 1 - 2 * s), at(2 * s)];
    const back = [at(2 * s + 1), at(total - 2 - 2 * s)];
    for (const face of [sides !== "back" && front, sides !== "front" && back]) {
      if (face) out.push(...(rightBinding ? face.reverse() : face));
    }
  }
  return out;
}
