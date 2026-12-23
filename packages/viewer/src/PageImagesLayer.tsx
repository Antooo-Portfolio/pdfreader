/** Phase 2, « Images de la page » : cadres des images existantes ; clic ou Entrée pour choisir,
 *  glisser pour déplacer, poignées pour redimensionner (coins : proportions gardées, Maj pour les
 *  libérer ; côtés : étirer). */
import { t } from "@pdfreader/ui";
import { clsx } from "clsx";
import { useEffect, useRef, useState } from "react";
import type { Box, PageImage, Rotation } from "./engine";
import { rotationTransform } from "./layout";

/** Côté minimal (points) d'une image redimensionnée. */
const MIN = 8;

export type Handle = [-1 | 0 | 1, -1 | 0 | 1];
const CORNERS: Handle[] = [
  [-1, -1],
  [1, -1],
  [1, 1],
  [-1, 1],
];
const SIDES: Handle[] = [
  [0, -1],
  [1, 0],
  [0, 1],
  [-1, 0],
];
export const HANDLES: Handle[] = [...CORNERS, ...SIDES];

/** Déplacement à l'écran → déplacement sur la page non tournée. */
export function unrotateDelta(dx: number, dy: number, rotation: Rotation): [number, number] {
  if (rotation === 90) return [dy, -dx];
  if (rotation === 180) return [-dx, -dy];
  if (rotation === 270) return [-dy, dx];
  return [dx, dy];
}

/** Cadre après un glisser de (dx, dy) points ; `handle` null : déplacement. */
export function dragRect([x, y, w, h]: Box, handle: Handle | null, dx: number, dy: number, free: boolean): Box {
  if (!handle) return [x + dx, y + dy, w, h];
  const [hx, hy] = handle;
  let nw = Math.max(MIN, w + hx * dx);
  let nh = Math.max(MIN, h + hy * dy);
  if (hx && hy && !free) {
    const s = Math.max(nw / w, nh / h, MIN / Math.min(w, h));
    nw = w * s;
    nh = h * s;
  }
  return [hx < 0 ? x + w - nw : x, hy < 0 ? y + h - nh : y, nw, nh];
}

export function cursorOf([hx, hy]: Handle, rotation: Rotation): string {
  const turned = rotation === 90 || rotation === 270;
  if (hx && hy) return (hx === hy) !== turned ? "nwse-resize" : "nesw-resize";
  return (hy === 0) !== turned ? "ew-resize" : "ns-resize";
}

export function PageImagesLayer({
  images,
  selected,
  k,
  rotation,
  size,
  preview,
  onSelect,
  onPlace,
}: {
  images: PageImage[];
  /** Rang de l'image choisie (null : aucune). */
  selected: number | null;
  k: number;
  rotation: Rotation;
  size: [number, number];
  /** Image de la page entière : montre l'image pendant qu'elle bouge. */
  preview: string;
  onSelect: (index: number | null) => void;
  onPlace: (index: number, rect: Box) => void;
}) {
  type Drag = { index: number; handle: Handle | null; x0: number; y0: number; from: Box; rect: Box; moved: boolean };
  // Référence immédiate : un appui et un relâchement très rapprochés ne passent pas par un rendu.
  const dragRef = useRef<Drag | null>(null);
  const [drag, setDragState] = useState<Drag | null>(null);
  const setDrag = (v: Drag | null) => {
    dragRef.current = v;
    setDragState(v);
  };
  // Échap pendant un glisser : l'image reste où elle était.
  useEffect(() => {
    if (!drag) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopImmediatePropagation();
      setDrag(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [drag]);

  const W = size[0] * k;
  const H = size[1] * k;
  const start = (e: React.PointerEvent, index: number, handle: Handle | null) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    try {
      (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    } catch {
      // Pointeur déjà relâché (clic très bref) : le glisser se fera sans capture.
    }
    const from = images[index]!.rect;
    setDrag({ index, handle, x0: e.clientX, y0: e.clientY, from, rect: from, moved: false });
  };
  const move = (e: React.PointerEvent) => {
    const d = dragRef.current;
    if (!d) return;
    const sx = e.clientX - d.x0;
    const sy = e.clientY - d.y0;
    if (!d.moved && Math.hypot(sx, sy) <= 3) return;
    const [dx, dy] = unrotateDelta(sx, sy, rotation);
    setDrag({ ...d, moved: true, rect: dragRect(d.from, d.handle, dx / k, dy / k, e.shiftKey && !images[d.index]?.angled) });
  };
  const end = (e: React.PointerEvent) => {
    e.stopPropagation();
    const d = dragRef.current;
    setDrag(null);
    if (!d) return;
    if (d.moved) onPlace(d.index, d.rect);
    else onSelect(d.index);
  };

  const sel = selected !== null ? images[selected] : undefined;
  const shown = (i: number): Box => (drag?.index === i && drag.moved ? drag.rect : images[i]!.rect);
  const selRect = selected !== null && sel ? shown(selected) : null;
  const ghost = drag?.moved ? drag : null;
  return (
    <div
      data-page-images
      className="absolute top-0 left-0 z-(--z-annotation) origin-top-left touch-none"
      style={{ width: W, height: H, transform: rotationTransform(rotation, W, H) }}
      onPointerDown={() => onSelect(null)}
      onClick={(e) => e.stopPropagation()}
    >
      {ghost && (
        <div
          aria-hidden
          className="pointer-events-none absolute opacity-70"
          style={{
            left: ghost.rect[0] * k,
            top: ghost.rect[1] * k,
            width: ghost.rect[2] * k,
            height: ghost.rect[3] * k,
            backgroundImage: `url("${preview}")`,
            backgroundSize: `${(W * ghost.rect[2]) / ghost.from[2]}px ${(H * ghost.rect[3]) / ghost.from[3]}px`,
            backgroundPosition: `${(-ghost.from[0] * k * ghost.rect[2]) / ghost.from[2]}px ${(-ghost.from[1] * k * ghost.rect[3]) / ghost.from[3]}px`,
          }}
        />
      )}
      {images.map((img, i) => {
        const [x, y, w, h] = shown(i);
        const on = i === selected;
        return (
          <div
            key={i}
            role="button"
            tabIndex={0}
            data-page-image={i}
            aria-label={t("Image {n} de la page, {width} × {height} pixels", { n: i + 1, width: img.pixels[0], height: img.pixels[1] })}
            aria-pressed={on}
            className={clsx("focus-ring absolute rounded-[2px]", on ? "cursor-move outline-2 outline-accent" : "cursor-pointer outline-1 outline-accent/60 outline-dashed hover:outline-accent hover:bg-accent/10")}
            style={{ left: x * k, top: y * k, width: w * k, height: h * k }}
            onPointerDown={(e) => start(e, i, null)}
            onPointerMove={move}
            onPointerUp={end}
            onPointerCancel={() => setDrag(null)}
            onKeyDown={(e) => {
              if (e.key !== "Enter" && e.key !== " ") return;
              e.preventDefault();
              e.stopPropagation();
              onSelect(i);
            }}
          />
        );
      })}
      {selected !== null &&
        sel &&
        selRect &&
        [...CORNERS, ...(sel.angled ? [] : SIDES)].map((hd) => (
          <div
            key={hd.join()}
            aria-hidden
            data-image-handle={hd.join()}
            className="absolute size-2.5 -translate-1/2 rounded-[2px] border border-accent bg-bg forced-colors:border-[Highlight]"
            style={{ left: (selRect[0] + (selRect[2] * (hd[0] + 1)) / 2) * k, top: (selRect[1] + (selRect[3] * (hd[1] + 1)) / 2) * k, cursor: cursorOf(hd, rotation) }}
            onPointerDown={(e) => start(e, selected, hd)}
            onPointerMove={move}
            onPointerUp={end}
            onPointerCancel={() => setDrag(null)}
          />
        ))}
    </div>
  );
}
