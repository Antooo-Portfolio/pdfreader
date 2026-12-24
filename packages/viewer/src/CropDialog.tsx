/** Phase 2, « Rogner les pages » : cadre à tirer sur la page, ou marges en centimètres. Ce qui dépasse
 *  est masqué, pas supprimé : les pages entières peuvent être rétablies. Annulable. */
import { t, Button, Dialog, IconButton, locale, NumberField, TextField } from "@pdfreader/ui";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { useRef, useState } from "react";
import type { DocInfo, EngineClient, PageOp } from "./engine";
import { rangesLabel } from "./OrganizeView";
import { cursorOf, type Handle, HANDLES } from "./PageImagesLayer";
import { parseRange } from "./prefs";

/** Gauche, haut, droite, bas (points). */
type Margins = [number, number, number, number];
const NONE: Margins = [0, 0, 0, 0];
/** Place de l'aperçu (px CSS). */
const VIEW = { w: 300, h: 380 };
/** Plus petit côté gardé (points), comme dans le moteur. */
const MIN = 10;
/** Blanc laissé autour du contenu par « Retirer les marges blanches » (points). */
const AIR = 9;
const CM = 72 / 2.54;

/** Les marges se règlent au millimètre. */
const snap = (pt: number) => (Math.round((pt / CM) * 10) / 10) * CM;

const clamp = (v: number, min: number, max: number) => Math.min(Math.max(v, min), Math.max(min, max));

/** Marges après un glisser de (dx, dy) points ; `handle` null : le cadre entier se déplace. */
export function dragMargins([l, tp, r, b]: Margins, handle: Handle | null, dx: number, dy: number, w: number, h: number): Margins {
  dx = snap(dx);
  dy = snap(dy);
  if (!handle) {
    const x = clamp(dx, -l, r);
    const y = clamp(dy, -tp, b);
    return [l + x, tp + y, r - x, b - y];
  }
  const [hx, hy] = handle;
  return [
    hx < 0 ? clamp(l + dx, 0, w - r - MIN) : l,
    hy < 0 ? clamp(tp + dy, 0, h - b - MIN) : tp,
    hx > 0 ? clamp(r - dx, 0, w - l - MIN) : r,
    hy > 0 ? clamp(b - dy, 0, h - tp - MIN) : b,
  ];
}

export function CropDialog({
  engine,
  info,
  versions,
  dpr,
  chosen,
  onCrop,
  onClose,
}: {
  engine: EngineClient;
  info: DocInfo;
  /** Version de l'image de chaque page (elle change avec les commentaires). */
  versions: Record<number, number>;
  dpr: number;
  /** Pages choisies dans la grille (index à partir de 0). */
  chosen: number[];
  /** Applique ; false : refusé (déjà signalé). */
  onCrop: (op: Extract<PageOp, { kind: "crop" }>) => Promise<boolean>;
  onClose: () => void;
}) {
  const [text, setText] = useState(() => rangesLabel(chosen));
  const [margins, setMargins] = useState<Margins>(NONE);
  /** Page de l'aperçu : rang parmi les pages à rogner. */
  const [rank, setRank] = useState(0);
  const [busy, setBusy] = useState(false);
  const [looking, setLooking] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const drag = useRef<{ id: number; x: number; y: number; handle: Handle | null; from: Margins } | null>(null);
  const alive = useRef(true);

  const parsed = parseRange(text, info.pageCount);
  const pages = typeof parsed === "string" ? null : [...parsed].sort((a, b) => a - b);
  const at = clamp(rank, 0, (pages?.length ?? 1) - 1);
  const page = pages?.[at] ?? chosen[0] ?? 0;
  const [w, h] = info.pages[page] ?? [595, 842];
  const k = Math.min(VIEW.w / w, VIEW.h / h);
  const sizes = (pages ?? [page]).map((p): [number, number] => info.pages[p] ?? [595, 842]);
  /** Les marges valent pour toutes les pages : la plus petite fixe la limite. */
  const minW = Math.min(...sizes.map((s) => s[0]));
  const minH = Math.min(...sizes.map((s) => s[1]));
  const [ml, mt, mr, mb] = margins;
  const tooMuch = ml + mr > minW - MIN || mt + mb > minH - MIN;
  const ready = !!pages?.length && !tooMuch && margins.some((m) => m > 0.05);

  const set = (i: number, cm: number) => {
    if (!Number.isFinite(cm)) return;
    setNote(null);
    setMargins((m) => m.map((v, j) => (j === i ? Math.max(0, cm * CM) : v)) as Margins);
  };
  const run = async (m: Margins | null) => {
    if (busy || !pages?.length || (m && !ready)) return;
    setBusy(true);
    const done = await onCrop({ kind: "crop", pages, margins: m });
    if (done) onClose();
    else setBusy(false);
  };
  /** Marges blanches communes à toutes les pages : rien du contenu n'est masqué. */
  const trim = async () => {
    if (!pages?.length) return;
    setLooking(true);
    setNote(null);
    let common: Margins | null = null;
    try {
      for (const p of pages) {
        const e = await engine.pageEdges(info.id, p);
        if (!alive.current) return;
        if (e) common = common ? (common.map((v, i) => Math.min(v, e[i] ?? 0)) as Margins) : e;
      }
    } catch (e) {
      setNote(t("L'opération a échoué : {detail}", { detail: String(e) }));
      return;
    } finally {
      setLooking(false);
    }
    const found = common?.map((v) => Math.max(0, Math.floor(((v - AIR) / CM) * 10) / 10) * CM) as Margins | undefined;
    if (!found) setNote(t("Ces pages sont vides."));
    else if (found.every((v) => v < 1)) setNote(t("Il n'y a pas de marge blanche à retirer."));
    else setMargins(found);
  };

  const start = (e: React.PointerEvent, handle: Handle | null) => {
    if (e.button !== 0 || busy) return;
    e.preventDefault();
    e.stopPropagation();
    try {
      e.currentTarget.setPointerCapture(e.pointerId);
    } catch {
      // Pointeur déjà relâché : le glisser continue sans capture.
    }
    drag.current = { id: e.pointerId, x: e.clientX, y: e.clientY, handle, from: margins };
  };
  const move = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d || d.id !== e.pointerId) return;
    setNote(null);
    setMargins(dragMargins(d.from, d.handle, (e.clientX - d.x) / k, (e.clientY - d.y) / k, w, h));
  };
  const stop = () => {
    drag.current = null;
  };

  const cm = (pt: number) => (pt / CM).toLocaleString(locale(), { maximumFractionDigits: 1 });
  const fields: [number, string][] = [
    [1, t("Haut")],
    [3, t("Bas")],
    [0, t("Gauche")],
    [2, t("Droite")],
  ];

  return (
    <Dialog
      title={t("Rogner les pages")}
      size="lg"
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => {
        if (o || busy) return;
        alive.current = false;
        onClose();
      }}
      footer={(close) => (
        <>
          <Button className="mr-auto" onPress={() => void run(null)} isDisabled={busy || looking || !pages?.length}>
            {t("Rétablir les pages entières")}
          </Button>
          <Button onPress={close} isDisabled={busy}>
            {t("Annuler")}
          </Button>
          <Button variant="primary" onPress={() => void run(margins)} isPending={busy} isDisabled={!ready || looking}>
            {t("Rogner")}
          </Button>
        </>
      )}
    >
      <form
        className="flex flex-wrap gap-5 text-base"
        data-crop-dialog
        onSubmit={(e) => {
          e.preventDefault();
          void run(margins);
        }}
      >
        <div className="flex flex-col items-center gap-2">
          <div className="grid place-items-center rounded-lg border border-border bg-canvas" style={{ width: VIEW.w + 24, height: VIEW.h + 24 }}>
            <div className="relative" style={{ width: w * k, height: h * k }}>
              <div className="absolute inset-0 overflow-hidden bg-page">
                <img
                  src={engine.tileUrl(info.id, info.generation, versions[page] ?? 0, page, Math.round(k * dpr * 10000) / 10000, 0, 0)}
                  alt={t("Page {page}", { page: page + 1 })}
                  draggable={false}
                  className="size-full"
                />
                <div
                  data-crop-frame
                  className="absolute cursor-move touch-none border border-accent shadow-[0_0_0_9999px_rgb(0_0_0/0.45)] forced-colors:border-[Highlight]"
                  style={{ left: ml * k, top: mt * k, width: Math.max(0, w - ml - mr) * k, height: Math.max(0, h - mt - mb) * k }}
                  onPointerDown={(e) => start(e, null)}
                  onPointerMove={move}
                  onPointerUp={stop}
                  onPointerCancel={stop}
                />
              </div>
              {HANDLES.map((hd) => (
                <div
                  key={hd.join()}
                  aria-hidden
                  data-crop-handle={hd.join()}
                  className="absolute size-3 -translate-1/2 touch-none rounded-[2px] border border-accent bg-bg forced-colors:border-[Highlight]"
                  style={{ left: (ml + (Math.max(0, w - ml - mr) * (hd[0] + 1)) / 2) * k, top: (mt + (Math.max(0, h - mt - mb) * (hd[1] + 1)) / 2) * k, cursor: cursorOf(hd, 0) }}
                  onPointerDown={(e) => start(e, hd)}
                  onPointerMove={move}
                  onPointerUp={stop}
                  onPointerCancel={stop}
                />
              ))}
            </div>
          </div>
          <div className="flex items-center gap-1 text-sm text-muted">
            <IconButton size="sm" label={t("Page précédente")} icon={<ChevronLeft size={16} />} onPress={() => setRank(at - 1)} isDisabled={at <= 0} />
            <span className="tabular-nums" data-crop-page>
              {t("Page {page}", { page: page + 1 })}
            </span>
            <IconButton size="sm" label={t("Page suivante")} icon={<ChevronRight size={16} />} onPress={() => setRank(at + 1)} isDisabled={at >= (pages?.length ?? 1) - 1} />
          </div>
        </div>
        <div className="flex min-w-56 flex-1 flex-col gap-4">
          <TextField
            label={t("Pages à rogner")}
            description={t("Exemple : 2-4, 7. Ce document a {total} pages.", { total: info.pageCount })}
            value={text}
            onChange={setText}
            isInvalid={typeof parsed === "string"}
            errorMessage={typeof parsed === "string" ? parsed : undefined}
            isDisabled={busy}
          />
          <div role="group" aria-label={t("Marges à retirer")} className="grid grid-cols-2 gap-3">
            {fields.map(([i, label]) => (
              <NumberField key={i} label={label} suffix="cm" value={Math.round(((margins[i] ?? 0) / CM) * 10) / 10} minValue={0} step={0.1} formatOptions={{ maximumFractionDigits: 1 }} onChange={(v) => set(i, v)} isDisabled={busy} />
            ))}
          </div>
          <Button className="self-start" onPress={() => void trim()} isPending={looking} isDisabled={busy || !pages?.length}>
            {t("Retirer les marges blanches")}
          </Button>
          <div className="text-sm text-muted" role="status" data-crop-size>
            {note ?? (tooMuch ? <span className="text-danger">{t("Ces marges ne laissent presque rien de la page : réduisez-les.")}</span> : t("Partie visible de la page {page} : {w} × {h} cm", { page: page + 1, w: cm(w - ml - mr), h: cm(h - mt - mb) }))}
          </div>
          <p className="text-sm text-muted">{t("Ce qui dépasse du cadre est masqué, pas supprimé : on peut rétablir les pages entières plus tard. Pour faire disparaître une information, utilisez Caviarder.")}</p>
        </div>
        <button type="submit" hidden aria-hidden tabIndex={-1} />
      </form>
    </Dialog>
  );
}
