/** Phase 2, « Comparer deux PDF » : les deux versions côte à côte, qui défilent ensemble, et la liste
 *  des différences (texte, mise en forme, images et dessins). Lecture seule. */
import {
  t,
  Banner,
  Button,
  Checkbox,
  type FitMode,
  GridList,
  GridListItem,
  IconButton,
  isModalOpen,
  msg,
  PanelHeader,
  ProgressBar,
  Switch,
  Toolbar,
  ToolbarSeparator,
  ZoomControl,
} from "@pdfreader/ui";
import { clsx } from "clsx";
import { ArrowDown, ArrowUp, FileMinus, FilePlus, Image as ImageIcon, Minus, MoveVertical, Plus, Replace, Type } from "lucide-react";
import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { byPosition, type Family, familyOf, follow, fromPx, pictureChanges, railsOf, toPx, unrelated } from "./compare";
import { type ChangeKind, type ComparePicture, type CompareTexts, type DocChange, type DocInfo, type EngineClient, PT_TO_CSS, thumbScale, TILE } from "./engine";
import { clampZoom, computeLayout, type DocLayout, fitZoom, type PageBox } from "./layout";

export interface Comparison {
  /** Identifiant de l'onglet. */
  key: string;
  old: DocInfo;
  new: DocInfo;
}

/** Différences montrées d'un coup dans la liste. */
const LIST_STEP = 300;

const KINDS: Record<ChangeKind, { label: string; icon: typeof Plus }> = {
  added: { label: msg("Ajouté"), icon: Plus },
  removed: { label: msg("Supprimé"), icon: Minus },
  replaced: { label: msg("Remplacé"), icon: Replace },
  moved: { label: msg("Déplacé"), icon: MoveVertical },
  pageAdded: { label: msg("Page ajoutée"), icon: FilePlus },
  pageRemoved: { label: msg("Page supprimée"), icon: FileMinus },
  format: { label: msg("Mise en forme"), icon: Type },
  look: { label: msg("Image ou dessin"), icon: ImageIcon },
};

/** Couleurs posées sur la page, toujours blanche. */
const MARKS: Record<ChangeKind, [fill: string, line: string]> = {
  added: ["#c9efd6", "#1b7340"],
  pageAdded: ["#c9efd6", "#1b7340"],
  removed: ["#fbd3d3", "#c4262e"],
  pageRemoved: ["#fbd3d3", "#c4262e"],
  replaced: ["#ffe9ad", "#835400"],
  moved: ["#d3dfff", "#2f5be0"],
  format: ["#e8dcfa", "#6b3fb5"],
  look: ["#e8dcfa", "#6b3fb5"],
};

const FAMILIES: [Family, string][] = [
  ["text", msg("Texte ({count})")],
  ["format", msg("Mise en forme ({count})")],
  ["look", msg("Images et dessins ({count})")],
];

interface Mark {
  /** Rang dans la liste affichée. */
  i: number;
  kind: ChangeKind;
  rects: [number, number, number, number][];
}

export function CompareView({ engine, comparison, isActive }: { engine: EngineClient; comparison: Comparison; isActive: boolean }) {
  const { old, new: next } = comparison;
  const [texts, setTexts] = useState<CompareTexts | null>(null);
  const [looks, setLooks] = useState<DocChange[]>([]);
  const [done, setDone] = useState(0);
  /** Pages dont le texte a trop bougé pour comparer leurs dessins. */
  const [unchecked, setUnchecked] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [families, setFamilies] = useState<Record<Family, boolean>>({ text: true, format: true, look: true });
  const [current, setCurrent] = useState<DocChange | null>(null);
  const [limit, setLimit] = useState(LIST_STEP);
  const [synced, setSynced] = useState(true);
  const syncedRef = useRef(synced);
  syncedRef.current = synced;

  // ------------------------------------------------------------ comparaison
  useEffect(() => {
    let live = true;
    void (async () => {
      try {
        const r = await engine.compare(old.id, next.id);
        if (!live) return;
        setTexts(r);
        const found: DocChange[] = [];
        const pictures: [ComparePicture[], ComparePicture[]] = [[], []];
        let shown = performance.now();
        let skipped = 0;
        for (const [k, [p, q]] of r.pairs.entries()) {
          const l = await engine.compareLook(old.id, next.id, p, q);
          if (!live) return;
          found.push(...l.changes);
          if (!l.checked && p !== null && q !== null) skipped++;
          pictures[0].push(...l.oldPictures);
          pictures[1].push(...l.newPictures);
          // Par paquets : une longue comparaison ne redessine pas l'écran à chaque page.
          if (performance.now() - shown > 300) {
            shown = performance.now();
            setLooks([...found]);
            setDone(k + 1);
          }
        }
        setLooks([...found, ...pictureChanges(pictures[0], pictures[1], r.pairs)]);
        setUnchecked(skipped);
        setDone(r.pairs.length);
      } catch (e) {
        if (live) setError(String(e));
      }
    })();
    return () => {
      live = false;
    };
  }, [engine, old.id, next.id]);

  const all = useMemo(() => [...(texts?.changes ?? []), ...looks].sort(byPosition), [texts, looks]);
  const counts = useMemo(() => {
    const n: Record<Family, number> = { text: 0, format: 0, look: 0 };
    for (const c of all) n[familyOf(c)]++;
    return n;
  }, [all]);
  const list = useMemo(() => all.filter((c) => families[familyOf(c)]), [all, families]);
  const index = current ? list.indexOf(current) : -1;
  const finished = !!texts && done >= texts.pairs.length;

  // ------------------------------------------------------------ mise en page
  const panes = useRef<[HTMLDivElement | null, HTMLDivElement | null]>([null, null]);
  const [view, setView] = useState({ w: 0, h: 0 });
  const [dpr, setDpr] = useState(window.devicePixelRatio || 1);
  useEffect(() => {
    const el = panes.current[0];
    if (!el) return;
    const measure = () => {
      if (el.clientWidth) setView({ w: el.clientWidth, h: el.clientHeight });
      setDpr(window.devicePixelRatio || 1);
    };
    const o = new ResizeObserver(measure);
    o.observe(el);
    measure();
    return () => o.disconnect();
  }, []);
  const [fit, setFit] = useState<FitMode | null>("fit-width");
  const [custom, setCustom] = useState(1);
  const fitted = useMemo(() => fitZoom(fit ?? "fit-width", [...old.pages, ...next.pages], 0, "continuous", view.w, view.h), [fit, old.pages, next.pages, view]);
  const zoom = fit ? fitted : custom;
  const k = PT_TO_CSS * zoom;
  const layouts = useMemo<[DocLayout, DocLayout]>(
    () => [computeLayout(old.pages, zoom, 0, "continuous", false, view.w, 0), computeLayout(next.pages, zoom, 0, "continuous", false, view.w, 0)],
    [old.pages, next.pages, zoom, view.w],
  );
  const rails = useMemo(() => railsOf(texts?.anchors ?? [], layouts[0], layouts[1], k), [texts, layouts, k]);

  // ------------------------------------------------------------ défilement commun
  const [tops, setTops] = useState<[number, number]>([0, 0]);
  /** Position demandée par le programme : l'évènement qui suit ne vient pas de l'utilisateur. */
  const asked = useRef<[number, number]>([-1, -1]);
  /** Haut de chaque volet dans son document : gardé quand le zoom ou la fenêtre change. */
  const spots = useRef<[[number, number], [number, number]]>([[0, 0], [0, 0]]);
  const scrollTo = useCallback((side: 0 | 1, top: number) => {
    const el = panes.current[side];
    if (!el) return;
    el.scrollTop = top;
    asked.current[side] = el.scrollTop;
  }, []);
  const onScroll = (side: 0 | 1) => {
    const el = panes.current[side];
    if (!el || !el.clientHeight) return;
    const top = el.scrollTop;
    spots.current[side] = fromPx(layouts[side], top, k);
    setTops((cur) => (Math.abs(cur[side] - top) < 1 ? cur : side === 0 ? [top, cur[1]] : [cur[0], top]));
    if (Math.abs(asked.current[side] - top) < 2) return;
    asked.current[side] = -1;
    const other = side === 0 ? 1 : 0;
    const to = panes.current[other];
    if (!syncedRef.current || !to) return;
    // Repère qui glisse du haut au bas du volet : les débuts et les fins coïncident.
    const mine = el.scrollHeight > el.clientHeight ? (top * el.scrollHeight) / (el.scrollHeight - el.clientHeight) : 0;
    scrollTo(other, (follow(rails, mine, side) * (to.scrollHeight - to.clientHeight)) / to.scrollHeight);
  };
  const placed = useRef(layouts);
  useLayoutEffect(() => {
    if (placed.current === layouts) return;
    placed.current = layouts;
    for (const side of [0, 1] as const) scrollTo(side, toPx(layouts[side], spots.current[side], k));
  }, [layouts, k, scrollTo]);

  const go = useCallback(
    (c: DocChange) => {
      setCurrent(c);
      for (const side of [0, 1] as const) {
        const el = panes.current[side];
        if (!el) continue;
        const [places, at] = side === 0 ? [c.old, c.oldAt] : [c.new, c.newAt];
        scrollTo(side, toPx(layouts[side], at, k) - el.clientHeight * 0.3);
        const r = places[0]?.rects[0];
        const box = layouts[side].boxes[places[0]?.page ?? 0];
        // Page plus large que le volet : la différence est amenée au milieu.
        if (r && box && el.scrollWidth > el.clientWidth) el.scrollLeft = box.left + (r[0] + r[2] / 2) * k - el.clientWidth / 2;
      }
    },
    [layouts, k, scrollTo],
  );
  const step = useCallback(
    (d: 1 | -1) => {
      if (!list.length) return;
      const i = index < 0 ? (d === 1 ? 0 : list.length - 1) : (index + d + list.length) % list.length;
      setLimit((n) => Math.max(n, i + 1));
      go(list[i]!);
    },
    [list, index, go],
  );
  useEffect(() => {
    if (index < 0) return;
    document.querySelector(`[data-comparison="${comparison.key}"] [data-change="${index}"]`)?.scrollIntoView({ block: "nearest" });
  }, [index, comparison.key]);

  // ------------------------------------------------------------ zoom et raccourcis
  const zoomTo = useCallback((z: number) => {
    setFit(null);
    setCustom(clampZoom(z));
  }, []);
  const zoomRef = useRef(zoom);
  zoomRef.current = zoom;
  useEffect(() => {
    if (!isActive) return;
    const onKey = (e: KeyboardEvent) => {
      if (isModalOpen()) return;
      if (e.key === "F8") {
        e.preventDefault();
        step(e.shiftKey ? -1 : 1);
      } else if (e.ctrlKey && !e.altKey) {
        if (e.key === "=" || e.key === "+") zoomTo(zoomRef.current * 1.25);
        else if (e.key === "-") zoomTo(zoomRef.current / 1.25);
        else if (e.key === "0") setFit("fit-page");
        else if (e.key === "1") zoomTo(1);
        else if (e.key === "2") setFit("fit-width");
        else return;
        e.preventDefault();
      }
    };
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      if (panes.current.some((p) => p?.contains(e.target as Node))) zoomTo(zoomRef.current * Math.exp(-e.deltaY / 400));
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("wheel", onWheel, { passive: false });
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("wheel", onWheel);
    };
  }, [isActive, step, zoomTo]);

  // ------------------------------------------------------------ zones sur les pages
  const marks = useMemo(() => {
    const out: [Map<number, Mark[]>, Map<number, Mark[]>] = [new Map(), new Map()];
    list.forEach((c, i) => {
      for (const side of [0, 1] as const) {
        for (const p of side === 0 ? c.old : c.new) out[side].set(p.page, [...(out[side].get(p.page) ?? []), { i, kind: c.kind, rects: p.rects }]);
      }
    });
    return out;
  }, [list]);
  const choose = useCallback((i: number) => list[i] && go(list[i]), [list, go]);

  const pane = (side: 0 | 1, info: DocInfo, title: string) => {
    const l = layouts[side];
    const [from, to] = [tops[side] - view.h, tops[side] + view.h * 2];
    const here = current && index >= 0 && !(side === 0 ? current.old : current.new).length ? (side === 0 ? current.oldAt : current.newAt) : null;
    return (
      <section className="flex min-w-0 flex-1 flex-col" aria-label={`${title} : ${info.name}`} data-compare-pane={side === 0 ? "old" : "new"}>
        <div className="flex h-9 shrink-0 items-center gap-2 border-b border-border bg-bg px-3 text-sm">
          <span className="shrink-0 text-muted">{title}</span>
          <span className="truncate" title={info.path}>
            {info.name}
          </span>
        </div>
        <div
          ref={(el) => {
            panes.current[side] = el;
          }}
          tabIndex={0}
          role="group"
          aria-label={title}
          onScroll={() => onScroll(side)}
          className="focus-ring-inset min-h-0 flex-1 overflow-auto bg-canvas"
          style={{ overflowAnchor: "none" }}
        >
          <div className="relative" style={{ width: l.width, height: l.height }}>
            {l.boxes.map((b, p) =>
              b.top + b.height < from || b.top > to ? null : (
                <ComparePage key={p} engine={engine} info={info} page={p} box={b} zoom={zoom} dpr={dpr} marks={marks[side].get(p)} current={index} onChoose={choose} />
              ),
            )}
            {here && l.boxes[here[0]] && (
              // Rien de ce côté : un trait montre où se trouverait le passage.
              <div aria-hidden data-compare-here className="absolute h-4 w-1.5 rounded-pill bg-accent" style={{ left: (l.boxes[here[0]]?.left ?? 0) + 4, top: toPx(l, here, k) }} />
            )}
          </div>
        </div>
      </section>
    );
  };

  const noText = texts && (texts.oldWords === 0) !== (texts.newWords === 0);
  return (
    <main hidden={!isActive} aria-label={t("Comparaison")} data-comparison={comparison.key} data-compare-done={finished ? "" : undefined} className={clsx("min-h-0 flex-1 flex-col", isActive && "flex")}>
      <Toolbar aria-label={t("Barre d'outils de la comparaison")} className="min-h-(--layout-toolbar) shrink-0 flex-wrap border-b border-border bg-bg px-2">
        <IconButton label={t("Différence précédente")} shortcut="Maj+F8" icon={<ArrowUp size={18} />} onPress={() => step(-1)} isDisabled={!list.length} />
        <IconButton label={t("Différence suivante")} shortcut="F8" icon={<ArrowDown size={18} />} onPress={() => step(1)} isDisabled={!list.length} />
        <span role="status" className="px-2 text-sm text-muted tabular-nums" data-compare-count>
          {!texts ? "" : index >= 0 ? t("Différence {n} sur {count}", { n: index + 1, count: list.length }) : list.length === 1 ? t("1 différence") : t("{count} différences", { count: list.length })}
        </span>
        <div className="ml-auto flex flex-wrap items-center gap-2">
          <Switch isSelected={synced} onChange={setSynced}>
            {t("Défiler ensemble")}
          </Switch>
          <ToolbarSeparator />
          <ZoomControl value={Math.round(zoom * 100)} onChange={(v) => zoomTo(v / 100)} onFit={setFit} fit={fit} />
        </div>
      </Toolbar>
      {error && <Banner tone="danger">{t("La comparaison a échoué : {detail}", { detail: error })}</Banner>}
      {texts && unrelated(texts) && <Banner tone="warning">{t("Ces deux fichiers n'ont presque aucun texte en commun : ce ne sont peut-être pas deux versions du même document.")}</Banner>}
      {noText && <Banner tone="warning">{t("Un des deux fichiers n'a pas de texte (pages numérisées ?). Reconnaissez son texte (OCR), enregistrez-le, puis comparez à nouveau.")}</Banner>}
      {finished && !error && all.length === 0 && (
        <Banner tone="success">
          {unchecked ? t("Aucune différence dans le texte, la mise en forme et les images.") : t("Aucune différence : le texte, la mise en forme, les images et les dessins sont les mêmes.")}
        </Banner>
      )}
      <div className="flex min-h-0 flex-1">
        {pane(0, old, t("Ancienne version"))}
        <div aria-hidden className="w-px shrink-0 bg-border" />
        {pane(1, next, t("Nouvelle version"))}
        <aside aria-label={t("Différences")} className="flex w-72 shrink-0 flex-col border-l border-border bg-bg max-lg:w-60">
          <PanelHeader title={t("Différences")} />
          <div className="flex flex-col gap-1.5 border-b border-border px-3 py-2" role="group" aria-label={t("Différences affichées")}>
            {FAMILIES.map(([f, label]) => (
              <Checkbox key={f} isSelected={families[f]} onChange={(on) => setFamilies((cur) => ({ ...cur, [f]: on }))}>
                {t(label, { count: counts[f] })}
              </Checkbox>
            ))}
            {finished && unchecked > 0 && (
              <p className="text-xs text-muted" data-compare-unchecked>
                {unchecked === 1
                  ? t("Sur une page, la mise en page a changé : ses dessins (traits, cadres, couleurs) n'ont pas pu être comparés.")
                  : t("Sur {count} pages, la mise en page a changé : leurs dessins (traits, cadres, couleurs) n'ont pas pu être comparés.", { count: unchecked })}
              </p>
            )}
          </div>
          {!finished && !error && (
            <div className="border-b border-border px-3 py-2">
              <ProgressBar label={texts ? t("Aspect des pages : {done} sur {total}", { done, total: texts.pairs.length }) : t("Comparaison du texte…")} value={texts ? (done / Math.max(1, texts.pairs.length)) * 100 : undefined} />
            </div>
          )}
          <div className="min-h-0 flex-1 overflow-auto p-1">
            {finished && !error && list.length === 0 && <p className="p-3 text-sm text-muted">{all.length ? t("Aucune différence de ce type.") : t("Aucune différence.")}</p>}
            {list.length > 0 && (
              <GridList aria-label={t("Différences")} onAction={(key) => choose(Number(key))} className="flex flex-col gap-px">
                {list.slice(0, limit).map((c, i) => (
                  <GridListItem key={i} id={i} textValue={summary(c)} className={clsx("px-2 py-1.5", i === index && "bg-surface-selected forced-colors:outline-2 forced-colors:-outline-offset-2 forced-colors:outline-[Highlight]")}>
                    <ChangeRow c={c} i={i} current={i === index} />
                  </GridListItem>
                ))}
              </GridList>
            )}
            {list.length > limit && (
              <Button size="sm" variant="ghost" className="mt-1 w-full" onPress={() => setLimit((n) => n + LIST_STEP)}>
                {t("Afficher les suivantes ({count})", { count: list.length - limit })}
              </Button>
            )}
          </div>
        </aside>
      </div>
    </main>
  );
}

function labelOf(c: DocChange): string {
  if (c.kind === "look" && !c.old.length) return t("Image ajoutée");
  if (c.kind === "look" && !c.new.length) return t("Image supprimée");
  return t(KINDS[c.kind].label);
}

/** Phrase lue par un lecteur d'écran. */
function summary(c: DocChange): string {
  const text = c.kind === "replaced" ? t("« {before} » devient « {after} »", { before: c.oldText, after: c.newText }) : c.newText || c.oldText;
  return [labelOf(c), pagesOf(c), text].filter(Boolean).join(", ");
}

function pagesOf(c: DocChange): string {
  if (c.repeated) return t("en-tête ou pied de page");
  const [a, b] = [c.oldAt[0] + 1, c.newAt[0] + 1];
  if (!c.new.length) return t("p. {page} (ancienne)", { page: a });
  if (!c.old.length || a === b) return t("p. {page}", { page: b });
  return t("p. {from} → {to}", { from: a, to: b });
}

function ChangeRow({ c, i, current }: { c: DocChange; i: number; current: boolean }) {
  const Icon = KINDS[c.kind].icon;
  const [fill, line] = MARKS[c.kind];
  return (
    <div className="flex items-start gap-2 text-sm" data-change={i} data-kind={c.kind} aria-current={current || undefined}>
      <span aria-hidden className="mt-0.5 grid size-5 shrink-0 place-items-center rounded-sm" style={{ background: fill, color: line }}>
        <Icon size={13} />
      </span>
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline justify-between gap-2">
          <span className="font-semibold">{labelOf(c)}</span>
          <span className="shrink-0 text-xs text-muted">{pagesOf(c)}</span>
        </div>
        {c.kind === "replaced" ? (
          <>
            <del className="line-clamp-3 text-muted">{c.oldText}</del>
            <ins className="line-clamp-3 no-underline">{c.newText}</ins>
          </>
        ) : (
          (c.newText || c.oldText) && <p className="line-clamp-4">{c.newText || c.oldText}</p>
        )}
      </div>
    </div>
  );
}

/** Page en lecture seule : image et zones colorées. */
const ComparePage = memo(function ComparePage({
  engine,
  info,
  page,
  box,
  zoom,
  dpr,
  marks,
  current,
  onChoose,
}: {
  engine: EngineClient;
  info: DocInfo;
  page: number;
  box: PageBox;
  zoom: number;
  dpr: number;
  marks: Mark[] | undefined;
  current: number;
  onChoose: (i: number) => void;
}) {
  const [pw, ph] = info.pages[page] ?? [0, 0];
  const k = PT_TO_CSS * zoom;
  const scale = k * dpr;
  const [w, h] = [Math.ceil(pw * scale), Math.ceil(ph * scale)];
  const tiles: [number, number][] = [];
  for (let y = 0; y < h; y += TILE) for (let x = 0; x < w; x += TILE) tiles.push([x, y]);
  const url = (s: number, x: number, y: number) => engine.tileUrl(info.id, info.generation, 0, page, s, x, y);
  return (
    <div className="pdf-page absolute overflow-hidden select-none" style={{ left: box.left, top: box.top, width: box.width, height: box.height }} data-compare-page={page}>
      <img alt="" aria-hidden draggable={false} src={url(thumbScale(pw, ph, dpr), 0, 0)} className="pointer-events-none absolute inset-0 size-full max-w-none" />
      {tiles.map(([x, y]) => (
        <img
          key={`${scale}-${x}-${y}`}
          alt=""
          aria-hidden
          draggable={false}
          decoding="async"
          src={url(scale, x, y)}
          className="pointer-events-none absolute max-w-none"
          style={{ left: x / dpr, top: y / dpr, width: Math.min(TILE, w - x) / dpr, height: Math.min(TILE, h - y) / dpr }}
        />
      ))}
      <div aria-hidden className="absolute inset-0 mix-blend-multiply forced-colors:mix-blend-normal">
        {marks?.map((m) =>
          m.rects.map(([x, y, rw, rh], j) => {
            const [fill, line] = MARKS[m.kind];
            const large = rw * rh > pw * ph * 0.2;
            return (
              <div
                key={`${m.i}-${j}`}
                data-mark={m.i}
                data-current={m.i === current ? "" : undefined}
                onClick={() => onChoose(m.i)}
                className="absolute rounded-[2px]"
                style={{
                  left: Math.max(0, x * k - 1),
                  top: Math.max(0, y * k - 1),
                  width: Math.min(rw * k + 2, box.width),
                  height: Math.min(rh * k + 2, box.height),
                  // Grande zone : son contour suffit, le contenu reste lisible.
                  background: large ? undefined : fill,
                  boxShadow: `inset 0 0 0 ${m.i === current ? 2 : large ? 2 : 1}px ${line}`,
                  outline: m.i === current ? `2px solid ${line}` : undefined,
                  outlineOffset: large ? -4 : 1,
                }}
              />
            );
          }),
        )}
      </div>
    </div>
  );
});
