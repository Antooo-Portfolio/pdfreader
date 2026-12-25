/** S13 : imprimer. Imprimante, pages (toutes, courante, plage, paires ou impaires), copies,
 *  échelle, plusieurs pages par feuille, livret, affiche, orientation, recto verso, commentaires, aperçu de la feuille ; impression page par page
 *  avec progression et annulation. */
import { t, Banner, Button, Checkbox, Dialog, IconButton, NumberField, RadioGroup, ProgressBar, Select, TextField } from "@pdfreader/ui";
import { clsx } from "clsx";
import { ChevronLeft, ChevronRight, Settings2 } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { type DocInfo, type EngineClient, type PrinterInfo, type PrintGrid, type PrintOptions, thumbScale } from "./engine";
import { bestGrid, type BookletSides, bookletPages, CELL_COUNTS, cellSize, GUTTER, OVERLAP, type PrintLayout } from "./printLayout";
import { type PageSubset, parseRange, type PrintSettings, subset } from "./prefs";

type Which = "all" | "current" | "range";

const PREVIEW_H = 260;

export function PrintDialog({
  engine,
  info,
  versions,
  currentPage,
  settings,
  onSettings,
  onClose,
}: {
  engine: EngineClient;
  info: DocInfo;
  versions: Record<number, number>;
  /** Page courante, à partir de 1. */
  currentPage: number;
  settings: PrintSettings;
  onSettings: (s: PrintSettings) => void;
  onClose: () => void;
}) {
  const [printers, setPrinters] = useState<PrinterInfo[] | null>(null);
  const [s, setS] = useState(settings);
  const [which, setWhich] = useState<Which>("all");
  const [range, setRange] = useState(`1-${info.pageCount}`);
  const [sub, setSub] = useState<PageSubset>("all");
  /** Jamais mémorisée : une feuille par page, sauf demande. */
  const [layout, setLayout] = useState<PrintLayout>("single");
  const [count, setCount] = useState(2);
  const [lines, setLines] = useState(true);
  const [sides, setSides] = useState<BookletSides>("both");
  const [binding, setBinding] = useState<"left" | "right">("left");
  const [sheet, setSheet] = useState<[number, number]>([595, 842]);
  const [preview, setPreview] = useState(0);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const forbidden = !info.permissions.print;

  useEffect(() => {
    let alive = true;
    engine
      .printers()
      .then((list) => {
        if (!alive) return;
        setPrinters(list);
        setS((cur) => (list.some((p) => p.name === cur.printer) ? cur : { ...cur, printer: list[0]?.name ?? "" }));
      })
      .catch(() => alive && setPrinters([]));
    return () => {
      alive = false;
    };
  }, [engine]);

  useEffect(() => {
    if (!s.printer) return;
    let alive = true;
    engine
      .printerSheet(s.printer)
      .then((size) => alive && size && setSheet(size))
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [engine, s.printer]);

  const printer = printers?.find((p) => p.name === s.printer);
  const pages = useMemo((): number[] | string => {
    const base = which === "all" ? [...Array(info.pageCount).keys()] : which === "current" ? [currentPage - 1] : parseRange(range, info.pageCount);
    if (typeof base === "string") return base;
    const out = subset(base, sub);
    return out.length ? out : t("Aucune page ne correspond (pages paires ou impaires).");
  }, [which, range, sub, info.pageCount, currentPage]);
  const list = typeof pages === "string" ? [] : pages;
  useEffect(() => setPreview(0), [pages, layout, count, sides, binding]);

  // Disposition : une feuille par page, ou une grille ; `order` : pages dans l'ordre d'impression.
  const first = info.pages[list[0] ?? 0] ?? [595, 842];
  const plan: { grid: PrintGrid | null; landscape: boolean | null; order: number[] } =
    layout === "single"
      ? { grid: null, landscape: null, order: list }
      : layout === "booklet"
        ? { grid: { kind: "booklet", cols: 2, rows: 1, lines: false }, landscape: true, order: bookletPages(list, sides, binding === "right") }
        : { ...bestGrid(layout === "poster" ? "poster" : "pages", count, first, sheet, s.orientation, lines), order: list };
  const cells = plan.grid ? plan.grid.cols * plan.grid.rows : 1;
  const faces = layout === "poster" ? plan.order.length * cells : Math.ceil(plan.order.length / cells);
  const duplex = !printer?.duplex || layout === "poster" ? "none" : layout === "booklet" ? (sides === "both" ? "short" : "none") : s.duplex;
  const papers = duplex === "none" ? faces : Math.ceil(faces / 2);

  const start = async () => {
    if (!printer || typeof pages === "string") return;
    setError(null);
    onSettings(s);
    const opts: PrintOptions = {
      ...s,
      duplex,
      pages: plan.order,
      grid: plan.grid,
      orientation: plan.landscape === null ? s.orientation : plan.landscape ? "landscape" : "portrait",
      title: info.name,
    };
    setProgress({ done: 0, total: faces });
    const off = await engine.onPrintProgress((done, total) => setProgress({ done, total }));
    try {
      await engine.print(info.id, opts);
      onClose();
    } catch (e) {
      const msg = String(e);
      if (msg.includes("print_cancelled")) setError(t("Impression annulée."));
      else if (msg.includes("print_forbidden")) setError(t("L'auteur de ce document en a interdit l'impression."));
      else if (msg.includes("print_busy")) setError(t("Une autre impression est en cours : attendez qu'elle se termine."));
      else setError(t("L'impression a échoué ({detail}).", { detail: msg }));
    } finally {
      off();
      setProgress(null);
    }
  };

  // Aperçu : la feuille (selon l'orientation) et la page placée selon l'échelle choisie.
  // Une affiche se montre d'un seul tenant, feuilles assemblées.
  const views = layout === "poster" ? list.length : faces;
  const view = Math.min(preview, Math.max(0, views - 1));
  const pageIndex = list[view] ?? 0;
  const [pw, ph] = info.pages[pageIndex] ?? [595, 842];
  const landscape = plan.landscape ?? (s.orientation === "landscape" || (s.orientation === "auto" && pw > ph));
  const [sw, sh] = landscape ? [sheet[1], sheet[0]] : sheet;
  const [cw, ch] = plan.grid ? cellSize(plan.grid, [sw, sh]) : [sw, sh];
  /** Surface montrée : la feuille, ou toute l'affiche. */
  const [vw, vh] = layout === "poster" ? [cw, ch] : [sw, sh];
  const k = PREVIEW_H / Math.max(vw, vh);
  const fit = Math.min(sw / pw, sh / ph);
  const factor = s.scale === "fit" ? fit : s.scale === "actual" ? 1 : s.scale === "shrink" ? Math.min(1, fit) : s.customScale / 100;
  const dpr = window.devicePixelRatio || 1;
  /** Pages placées sur la surface montrée. */
  const placed = (
    layout === "several" || layout === "booklet"
      ? plan.order.slice(view * cells, (view + 1) * cells).map((p, i) => {
          const gap = layout === "booklet" ? 0 : GUTTER;
          const cols = plan.grid?.cols ?? 1;
          return { p, x: (i % cols) * (cw + gap), y: Math.floor(i / cols) * (ch + gap), w: cw, h: ch, factor: null as number | null };
        })
      : list.length
        ? [{ p: pageIndex, x: 0, y: 0, w: vw, h: vh, factor: layout === "poster" ? null : factor }]
        : []
  )
    .filter((c) => c.p >= 0)
    .map((c) => {
      const [w, h] = info.pages[c.p] ?? [595, 842];
      const f = c.factor ?? Math.min(c.w / w, c.h / h);
      return { key: `${c.p}-${c.x}-${c.y}`, p: c.p, scale: thumbScale(w, h, dpr), left: c.x + (c.w - w * f) / 2, top: c.y + (c.h - h * f) / 2, width: w * f, height: h * f };
    });
  /** Bords des feuilles d'une affiche (une feuille recouvre la précédente). */
  const seams = layout === "poster" && plan.grid ? { x: Array.from({ length: plan.grid.cols - 1 }, (_, i) => (i + 1) * (sw - OVERLAP)), y: Array.from({ length: plan.grid.rows - 1 }, (_, i) => (i + 1) * (sh - OVERLAP)) } : { x: [], y: [] };
  const busy = progress !== null;

  return (
    <Dialog
      title={t("Imprimer")}
      size="lg"
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => !o && !busy && onClose()}
      footer={(close) =>
        busy ? (
          <Button onPress={() => void engine.cancelPrint()}>{t("Annuler l'impression")}</Button>
        ) : (
          <>
            <Button onPress={close}>{t("Annuler")}</Button>
            <Button variant="primary" isDisabled={forbidden || !printer || typeof pages === "string" || s.copies < 1} onPress={() => void start()}>
              {t("Imprimer")}
            </Button>
          </>
        )
      }
    >
      <div className="flex gap-6 max-md:flex-col">
        <div className="flex min-w-0 flex-1 flex-col gap-4">
          {forbidden && <Banner tone="warning">{t("L'auteur de ce document en a interdit l'impression.")}</Banner>}
          {!forbidden && !info.permissions.printHighQuality && <Banner tone="info">{t("L'auteur n'autorise que l'impression en qualité réduite : les pages seront imprimées comme des images.")}</Banner>}
          {printers === null ? (
            <ProgressBar label={t("Recherche des imprimantes…")} />
          ) : printers.length === 0 ? (
            <div className="flex flex-col gap-2">
              <p className="text-base">{t("Aucune imprimante n'est installée sur cet ordinateur.")}</p>
              <Button size="sm" icon={<Settings2 size={16} />} onPress={() => void engine.openSettings("printers")} className="self-start">
                {t("Ouvrir les réglages des imprimantes")}
              </Button>
            </div>
          ) : (
            <Select
              label={t("Imprimante")}
              options={printers.map((p) => ({ id: p.name, label: p.isDefault ? t("{name} (par défaut)", { name: p.name }) : p.name }))}
              selectedKey={s.printer}
              onSelectionChange={(k) => setS({ ...s, printer: String(k) })}
            />
          )}
          <div className="grid grid-cols-2 gap-4 max-sm:grid-cols-1">
            <div className="flex flex-col gap-2">
              <RadioGroup
                label={t("Pages")}
                value={which}
                onChange={(v) => setWhich(v as Which)}
                options={[
                  { id: "all", label: t("Toutes ({count})", { count: info.pageCount }) },
                  { id: "current", label: t("Page courante ({page})", { page: currentPage }) },
                  { id: "range", label: t("Pages choisies") },
                ]}
              />
              {which === "range" && (
                <TextField
                  label={t("Pages à imprimer")}
                  description={t("Exemple : 1-3, 5, 8-")}
                  value={range}
                  onChange={setRange}
                  isInvalid={typeof pages === "string"}
                  errorMessage={typeof pages === "string" ? pages : undefined}
                  autoFocus
                />
              )}
              <Select
                label={t("Sous-ensemble")}
                size="sm"
                options={[
                  { id: "all", label: t("Toutes") },
                  { id: "odd", label: t("Pages impaires seulement") },
                  { id: "even", label: t("Pages paires seulement") },
                ]}
                selectedKey={sub}
                onSelectionChange={(k) => setSub(k as PageSubset)}
              />
              {which !== "range" && typeof pages === "string" && <p className="text-sm text-danger">{pages}</p>}
              <NumberField label={t("Copies")} value={s.copies} minValue={1} maxValue={999} onChange={(v) => !Number.isNaN(v) && setS({ ...s, copies: v })} className="w-28" />
            </div>
            <div className="flex flex-col gap-2">
              <Select
                label={t("Disposition")}
                size="sm"
                options={[
                  { id: "single", label: t("Une page par feuille") },
                  { id: "several", label: t("Plusieurs pages par feuille") },
                  { id: "booklet", label: t("Livret à plier") },
                  { id: "poster", label: t("Affiche à assembler") },
                ]}
                selectedKey={layout}
                onSelectionChange={(k) => k && setLayout(k as PrintLayout)}
              />
              {layout === "single" && (
                <RadioGroup
                  label={t("Taille")}
                  value={s.scale}
                  onChange={(v) => setS({ ...s, scale: v as PrintSettings["scale"] })}
                  options={[
                    { id: "fit", label: t("Ajuster à la feuille") },
                    { id: "actual", label: t("Taille réelle") },
                    { id: "shrink", label: t("Réduire si la page dépasse") },
                    { id: "custom", label: t("Échelle personnalisée") },
                  ]}
                />
              )}
              {layout === "single" && s.scale === "custom" && (
                <NumberField label={t("Échelle")} suffix="%" value={s.customScale} minValue={10} maxValue={400} onChange={(v) => !Number.isNaN(v) && setS({ ...s, customScale: v })} className="w-28" />
              )}
              {(layout === "several" || layout === "poster") && (
                <>
                  <Select
                    label={layout === "poster" ? t("Feuilles par affiche") : t("Pages par feuille")}
                    size="sm"
                    options={CELL_COUNTS.map((n) => ({ id: String(n), label: String(n) }))}
                    selectedKey={String(count)}
                    onSelectionChange={(k) => k && setCount(Number(k))}
                  />
                  <Checkbox isSelected={lines} onChange={setLines}>
                    {layout === "poster" ? t("Repères de collage") : t("Cadre autour des pages")}
                  </Checkbox>
                </>
              )}
              {layout === "booklet" && (
                <>
                  <Select
                    label={t("Faces à imprimer")}
                    size="sm"
                    options={[
                      { id: "both", label: t("Recto et verso") },
                      { id: "front", label: t("Rectos seulement") },
                      { id: "back", label: t("Versos seulement") },
                    ]}
                    selectedKey={sides}
                    onSelectionChange={(k) => k && setSides(k as BookletSides)}
                  />
                  <Select
                    label={t("Reliure")}
                    size="sm"
                    options={[
                      { id: "left", label: t("À gauche") },
                      { id: "right", label: t("À droite (arabe, hébreu, japonais)") },
                    ]}
                    selectedKey={binding}
                    onSelectionChange={(k) => k && setBinding(k as "left" | "right")}
                  />
                </>
              )}
              {layout !== "booklet" && <Select
                label={t("Orientation")}
                size="sm"
                options={[
                  { id: "auto", label: layout === "single" ? t("Selon chaque page") : t("Automatique") },
                  { id: "portrait", label: t("Portrait") },
                  { id: "landscape", label: t("Paysage") },
                ]}
                selectedKey={s.orientation}
                onSelectionChange={(k) => setS({ ...s, orientation: k as PrintSettings["orientation"] })}
              />}
              {(layout === "single" || layout === "several") && <Select
                label={t("Recto verso")}
                size="sm"
                isDisabled={!printer?.duplex}
                options={[
                  { id: "none", label: printer && !printer.duplex ? t("Non disponible") : t("Recto seulement") },
                  { id: "long", label: t("Retourner sur le bord long") },
                  { id: "short", label: t("Retourner sur le bord court") },
                ]}
                selectedKey={printer?.duplex ? s.duplex : "none"}
                onSelectionChange={(k) => setS({ ...s, duplex: k as PrintSettings["duplex"] })}
              />}
              {layout !== "single" && (
                <p className="text-xs text-muted" data-print-help>
                  {layout === "several"
                    ? t("Les pages se suivent de gauche à droite, puis de haut en bas.")
                    : layout === "poster"
                      ? t("Chaque page est agrandie sur {count} feuilles qui se recouvrent d'un centimètre, pour les coller.", { count })
                      : printer?.duplex
                        ? t("Pliez la pile en deux, puis agrafez le pli.")
                        : t("Cette imprimante n'imprime que d'un côté : imprimez les rectos, remettez les feuilles dans le bac, imprimez les versos, puis pliez la pile en deux.")}
                </p>
              )}
              <Checkbox isSelected={s.comments} onChange={(v) => setS({ ...s, comments: v })}>
                {t("Imprimer les commentaires")}
              </Checkbox>
              <p className="text-xs text-muted">{t("Les champs remplis et ce qui a été posé avec « Remplir et signer » sont toujours imprimés.")}</p>
            </div>
          </div>
          {progress && <ProgressBar label={layout === "single" ? t("Impression : page {done} sur {total}", { done: progress.done, total: progress.total }) : t("Impression : face {done} sur {total}", { done: progress.done, total: progress.total })} value={(progress.done / Math.max(1, progress.total)) * 100} />}
          {error && (
            <p role="alert" className="text-sm text-danger">
              {error}
            </p>
          )}
        </div>
        <figure className="flex shrink-0 flex-col items-center gap-2">
          <div aria-hidden className="grid place-items-center rounded-md bg-canvas p-3" style={{ width: PREVIEW_H + 24, height: PREVIEW_H + 24 }}>
            <div className="pdf-page relative overflow-hidden" style={{ width: vw * k, height: vh * k }} data-print-preview>
              {placed.map((c) => (
                <img
                  key={c.key}
                  alt=""
                  data-page={c.p + 1}
                  src={engine.tileUrl(info.id, info.generation, versions[c.p] ?? 0, c.p, c.scale, 0, 0)}
                  className={clsx("absolute max-w-none", layout === "several" && lines && "outline-1 -outline-offset-1 outline-[gray]")}
                  style={{ width: c.width * k, height: c.height * k, left: c.left * k, top: c.top * k }}
                />
              ))}
              {layout === "booklet" && <div className="absolute inset-y-0 left-1/2 border-l border-dashed border-[gray]" />}
              {seams.x.map((x) => (
                <div key={`x${x}`} className="absolute inset-y-0 border-l border-dashed border-accent" style={{ left: x * k }} />
              ))}
              {seams.y.map((y) => (
                <div key={`y${y}`} className="absolute inset-x-0 border-t border-dashed border-accent" style={{ top: y * k }} />
              ))}
            </div>
          </div>
          <figcaption className="flex items-center gap-1 text-sm text-muted">
            <IconButton label={t("Page précédente de l'aperçu")} size="sm" icon={<ChevronLeft size={16} />} isDisabled={preview <= 0} onPress={() => setPreview((p) => p - 1)} />
            <span aria-live="polite" className="tabular-nums">
              {!list.length
                ? t("Aucune page")
                : layout === "several" || layout === "booklet"
                  ? t("Aperçu : face {index} sur {total}", { index: view + 1, total: faces })
                  : t("Aperçu : page {page} ({index} sur {total})", { page: pageIndex + 1, index: view + 1, total: list.length })}
            </span>
            <IconButton label={t("Page suivante de l'aperçu")} size="sm" icon={<ChevronRight size={16} />} isDisabled={preview >= views - 1} onPress={() => setPreview((p) => p + 1)} />
          </figcaption>
          {layout !== "single" && list.length > 0 && (
            <p className="text-sm text-muted" data-print-papers>
              {papers === 1 ? t("1 feuille de papier") : t("{count} feuilles de papier", { count: papers })}
            </p>
          )}
        </figure>
      </div>
    </Dialog>
  );
}
