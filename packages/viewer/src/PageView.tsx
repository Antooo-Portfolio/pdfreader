import { t } from "@pdfreader/ui";
import { clsx } from "clsx";
import { memo, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Tool, ToolStyle } from "./annot";
import { AnnotLayer, kindLabel, NoteEditor } from "./AnnotTools";
import type { ShownBead } from "./AnnotTools";
import { FormLayer, TextDraft } from "./FillTools";
import { type FormEditor, FormFieldsLayer } from "./FormEditor";
import { PageImagesLayer } from "./PageImagesLayer";
import { type Annot, type Box, type PdfRect, type ShapeKind, type Field, type FieldInput, type EngineClient, type LinkAction, type PageImage, type PageLink, PT_TO_CSS, type Reading, type Rotation, TILE, type TextBlock, type TextLayout, type TextLine, type TextWord, thumbScale } from "./engine";
import { type Extra, ReadingLayer } from "./ReadingLayer";
import { type PageBox, rotateBox, rotationTransform } from "./layout";

const measureCtx = typeof document !== "undefined" ? document.createElement("canvas").getContext("2d") : null;

interface Props {
  engine: EngineClient;
  docId: number;
  generation: number;
  version: number;
  index: number;
  /** Taille de la page en points, sans la rotation de la vue. */
  size: [number, number];
  /** Position et taille affichées (rotation comprise), en px CSS. */
  box: PageBox;
  zoom: number;
  dpr: number;
  rotation: Rotation;
  /** Rendue (tuiles, texte, liens) seulement quand la page est proche de la zone visible. */
  active: boolean;
  textCache: Map<string, TextWord[][]>;
  linkCache: Map<string, PageLink[]>;
  /** Résultats de recherche de la page et rang du résultat courant sur cette page (-1 : aucun). */
  hits?: Box[][];
  currentHit: number;
  onLink: (action: LinkAction) => void;
  /** Commentaires de la page (null : pas encore lus). */
  annots: Annot[] | null;
  selectedId: string | null;
  /** Note en cours d'édition sur cette page. */
  editing: { id: string; isNew: boolean } | null;
  tool: Tool;
  toolStyle: ToolStyle;
  onPlace: (page: number, tool: Tool, x: number, y: number) => void;
  /** Champs de formulaire de la page. */
  fields: Field[] | null;
  canFill: boolean;
  highlightFields: boolean;
  onSetField: (page: number, index: number, input: FieldInput) => void;
  onSignField: (f: Field) => void;
  onSignArea?: (page: number, rect: Box, field?: Field) => void;
  /** Texte libre en cours de saisie sur cette page. */
  textDraft: { x: number; y: number; size: number; color: string; boxWidth?: number; layout?: TextLayout; turn?: number; initial?: string; font?: { family: string; bold: boolean; italic: boolean; cover?: number } } | null;
  /** Texte écrit dans la page (outil « pagetext ») : blocs, bloc choisi, actions. */
  pageTexts?: TextBlock[] | null;
  selectedTextId?: string | null;
  onPressText?: (block: TextBlock) => void;
  onEditText?: (block: TextBlock) => void;
  onMoveText?: (block: TextBlock, dx: number, dy: number) => void;
  /** Texte existant (outil « edittext ») : lignes de la page, ligne en cours de modification. */
  editLines?: TextLine[] | null;
  editingLine?: string | null;
  onEditLine?: (line: TextLine) => void;
  /** Images de la page (outil « image ») : liste, rang de l'image choisie, actions. */
  images?: PageImage[] | null;
  selectedImage?: number | null;
  onSelectImage?: (page: number, index: number | null) => void;
  onPlaceImage?: (page: number, index: number, rect: Box) => void;
  /** Champs de formulaire (outil « form »). */
  formEditor?: FormEditor;
  onCommitText: (page: number, x: number, y: number, text: string) => void;
  onCancelText: () => void;
  onCreateInk: (page: number, strokes: [number, number][][]) => void;
  shapeKind: ShapeKind;
  shapeFill: boolean;
  onCreateShape: (page: number, points: [number, number][]) => void;
  /** Caviarder : zones marquées de la page, mode « zone », ajout et retrait d'une marque. */
  redactMarks?: PdfRect[];
  redactArea?: boolean;
  onCreateRedact?: (page: number, rect: PdfRect) => void;
  onRemoveRedact?: (page: number, index: number) => void;
  /** Articles : cadres de la page, ajout et retrait. */
  beads?: ShownBead[];
  onCreateBead?: (page: number, rect: Box) => void;
  onRemoveBead?: (n: number) => void;
  /** Outil Liens : création (rectangle) et choix d'un lien existant. */
  onCreateLink?: (page: number, rect: Box) => void;
  onPickLink?: (page: number, link: PageLink) => void;
  onDeleteAnnot: (page: number, id: string) => void;
  onSaveNote: (page: number, id: string, text: string) => void;
  onCloseEditor: () => void;
}

/** Lectures déjà faites, gardées aussi longtemps que la couche de mots de la page. */
const readings = new WeakMap<TextWord[][], Reading | null>();

/** Une page : aperçu basse résolution, tuiles WebP rendues par le moteur, résultats de
 *  recherche, couche de texte DOM (sélection, copier, lecteurs d'écran) et liens. La rotation de
 *  la vue tourne le tout d'un bloc. */
export const PageView = memo(function PageView(p: Props) {
  const { engine, docId, generation, version, index, size, box, zoom, dpr, rotation, active, textCache, linkCache } = p;
  const [pw, ph] = size;
  const cssW = pw * PT_TO_CSS * zoom;
  const cssH = ph * PT_TO_CSS * zoom;
  const scale = PT_TO_CSS * zoom * dpr;
  const devW = Math.ceil(pw * scale);
  const devH = Math.ceil(ph * scale);
  const cacheKey = `${docId}:${generation}:${index}`;
  // La couche de texte suit aussi la version de la page (texte écrit dans la page).
  const textKey = `${cacheKey}:${p.version}`;
  const [lines, setLines] = useState<TextWord[][] | null>(() => textCache.get(textKey) ?? null);
  const [links, setLinks] = useState<PageLink[] | null>(() => linkCache.get(cacheKey) ?? null);
  const [textError, setTextError] = useState(false);
  // Un champ masqué par un rognage recouvrirait la page voisine, et Tab s'y arrêterait.
  // Champs, liens et commentaires annoncés à leur place dans le texte par un lecteur d'écran.
  const uid = useId();
  const fieldId = (i: number) => `${uid}f${i}`;
  const linkId = (i: number) => `${uid}l${i}`;
  const shownFields = useMemo(() => (p.fields ?? []).filter(({ rect: [x, y, w, h] }) => x < pw && y < ph && x + w > 0 && y + h > 0), [p.fields, pw, ph]);
  const formShown = p.tool !== "form";
  const extras = useMemo<Extra[]>(
    () => [
      ...(formShown ? shownFields.filter((f) => f.kind !== "button").map((f) => ({ rect: f.rect, owns: `${uid}f${f.index}` })) : []),
      ...(links ?? []).map((l, i) => ({ rect: [l.x, l.y, l.w, l.h] as Box, owns: `${uid}l${i}` })),
      ...(p.annots ?? [])
        .filter((a) => !a.replyTo && a.contents.trim())
        .map((a) => ({ rect: a.rect, text: a.author ? t("{kind} de {author} : {text}", { kind: kindLabel(a), author: a.author, text: a.contents }) : t("{kind} : {text}", { kind: kindLabel(a), text: a.contents }) })),
    ],
    [formShown, shownFields, links, p.annots, uid],
  );

  useEffect(() => {
    setLines(textCache.get(textKey) ?? null);
    setLinks(linkCache.get(cacheKey) ?? null);
  }, [cacheKey, textKey, textCache, linkCache]);

  useEffect(() => {
    if (!active || lines) return;
    let alive = true;
    engine
      .textLayer(docId, index)
      .then((l) => {
        textCache.set(textKey, l);
        if (alive) setLines(l);
      })
      .catch(() => alive && setTextError(true));
    return () => {
      alive = false;
    };
  }, [active, lines, engine, docId, index, textKey, textCache]);

  // Lecture par les balises, pour les lecteurs d'écran : demandée après la couche de mots.
  const [reading, setReading] = useState<Reading | null | undefined>(() => (lines ? readings.get(lines) : undefined));
  useEffect(() => {
    if (!active || !lines) return;
    const known = readings.get(lines);
    setReading(known);
    if (known !== undefined) return;
    let alive = true;
    const keep = (r: Reading | null) => {
      readings.set(lines, r);
      if (alive) setReading(r);
    };
    engine.reading(docId, index).then(keep, () => keep(null));
    return () => {
      alive = false;
    };
  }, [active, lines, engine, docId, index]);

  useEffect(() => {
    if (!active || links) return;
    let alive = true;
    engine
      .links(docId, index)
      .then((l) => {
        linkCache.set(cacheKey, l);
        if (alive) setLinks(l);
      })
      .catch(() => alive && setLinks([]));
    return () => {
      alive = false;
    };
  }, [active, links, engine, docId, index, cacheKey, linkCache]);

  const tiles = useMemo(() => {
    if (!active) return [];
    const t: { x: number; y: number; w: number; h: number }[] = [];
    for (let y = 0; y < devH; y += TILE) for (let x = 0; x < devW; x += TILE) t.push({ x, y, w: Math.min(TILE, devW - x), h: Math.min(TILE, devH - y) });
    return t;
  }, [active, devW, devH]);

  // Après une modification (nouvelle version de la page), les anciennes tuiles restent affichées
  // jusqu'à ce que toutes les nouvelles soient chargées : pas de page floue qui clignote.
  // Version affichée, propre à la génération du document : après un enregistrement (nouvelle
  // génération, versions remises à zéro), une ancienne version ne doit jamais être demandée dans la
  // nouvelle génération (elle serait gardée en cache avec un contenu périmé).
  const [shown, setShown] = useState({ gen: generation, ver: version });
  const shownVersion = shown.gen === generation ? shown.ver : version;
  const setShownVersion = (ver: number) => setShown({ gen: generation, ver });
  // Tuiles de la nouvelle version déjà arrivées (chargées ou en erreur). Compter par tuile, et non
  // avec un compteur remis à zéro après l'affichage : une tuile très rapide pouvait arriver avant
  // la remise à zéro, et l'ancienne image restait affichée pour de bon.
  const arrived = useRef(new Set<string>());
  useLayoutEffect(() => {
    if (version === shownVersion) return;
    if (tiles.length === 0) setShownVersion(version);
  }, [version, shownVersion, tiles.length]);
  const onNewTile = (ver: number, key: string) => {
    if (ver !== version) return;
    arrived.current.add(`${ver}:${key}`);
    if (tiles.every((t) => arrived.current.has(`${ver}:${t.x}-${t.y}-${scale}`))) {
      arrived.current = new Set();
      setShownVersion(ver);
    }
  };
  const tileLayer = (ver: number, hidden: boolean) =>
    tiles.map((t) => (
      <img
        key={`${ver}-${t.x}-${t.y}-${scale}`}
        alt=""
        aria-hidden
        draggable={false}
        decoding="async"
        src={engine.tileUrl(docId, generation, ver, index, scale, t.x, t.y)}
        onLoad={hidden ? () => onNewTile(ver, `${t.x}-${t.y}-${scale}`) : undefined}
        onError={hidden ? () => onNewTile(ver, `${t.x}-${t.y}-${scale}`) : undefined}
        className="pointer-events-none absolute max-w-none"
        style={{ left: t.x / dpr, top: t.y / dpr, width: t.w / dpr, height: t.h / dpr, opacity: hidden ? 0 : 1 }}
      />
    ));

  const k = PT_TO_CSS * zoom;
  const preview = thumbScale(pw, ph, dpr);

  return (
    <div
      className="pdf-page absolute select-none"
      style={{ left: box.left, top: box.top, width: box.width, height: box.height }}
      data-page-index={index}
      data-pw={pw}
      data-ph={ph}
      data-rot={rotation}
      role="region"
      aria-label={t("Page {page}", { page: index + 1 })}
    >
      {!active && (
        <span aria-hidden className="absolute inset-0 grid place-items-center text-sm text-muted">
          {index + 1}
        </span>
      )}
      <div className="absolute top-0 left-0 origin-top-left" style={{ width: cssW, height: cssH, transform: rotationTransform(rotation, cssW, cssH) }}>
        {active && (
          // Aperçu flou affiché tout de suite (même image que la vignette), recouvert par les tuiles.
          <img
            alt=""
            aria-hidden
            draggable={false}
            src={engine.tileUrl(docId, generation, shownVersion, index, preview, 0, 0)}
            className="pointer-events-none absolute inset-0 size-full max-w-none"
          />
        )}
        {tileLayer(shownVersion, false)}
        {shownVersion !== version && tileLayer(version, true)}
        {p.hits && <Hits hits={p.hits} current={p.currentHit} k={k} />}
        {active && lines && reading !== undefined && <ReadingLayer lines={lines} reading={reading} k={k} extras={extras} />}
        {active && lines && <TextLayer lines={lines} k={k} />}
        {active && links && links.length > 0 && <Links links={links} lines={lines} k={k} idOf={linkId} onLink={p.onLink} />}
        {active && p.tool !== "form" && shownFields.length > 0 && (
          <FormLayer
            fields={shownFields}
            idOf={fieldId}
            k={k}
            canFill={p.canFill}
            highlight={p.highlightFields}
            onSet={(i, input) => p.onSetField(index, i, input)}
            onSign={p.onSignField}
          />
        )}
      </div>
      {active && textError && <span className="sr-only">{t("Le texte de cette page n'a pas pu être lu.")}</span>}
      {active && p.annots && (
        <AnnotLayer
          size={size}
          k={k}
          rotation={rotation}
          box={box}
          tool={p.tool}
          style={p.toolStyle}
          annots={p.annots}
          selectedId={p.selectedId}
          onPlace={(t, x, y) => p.onPlace(index, t, x, y)}
          onCreateInk={(s) => p.onCreateInk(index, s)}
          shapeKind={p.shapeKind}
          shapeFill={p.shapeFill}
          onCreateShape={(pts) => p.onCreateShape(index, pts)}
          redactMarks={p.redactMarks}
          redactArea={p.redactArea}
          onCreateRedact={(r) => p.onCreateRedact?.(index, r)}
          onRemoveRedact={(i) => p.onRemoveRedact?.(index, i)}
          beads={p.beads}
          onCreateBead={(r) => p.onCreateBead?.(index, r)}
          onRemoveBead={p.onRemoveBead}
          links={links}
          onCreateLink={(r) => p.onCreateLink?.(index, r)}
          onPickLink={(l) => p.onPickLink?.(index, l)}
          signFields={p.tool === "certsign" ? shownFields.filter((f) => f.kind === "signature" && !f.readOnly) : undefined}
          onSignArea={(r, f) => p.onSignArea?.(index, r, f)}
          onErase={(id) => p.onDeleteAnnot(index, id)}
        />
      )}
      {active && p.tool === "edittext" && p.editLines && (
        <EditLinesLayer lines={p.editLines} editing={p.editingLine ?? null} k={k} rotation={rotation} size={size} onEdit={(l) => p.onEditLine?.(l)} />
      )}
      {active && p.tool === "image" && p.images && (
        <PageImagesLayer
          images={p.images}
          selected={p.selectedImage ?? null}
          k={k}
          rotation={rotation}
          size={size}
          preview={engine.tileUrl(docId, generation, shownVersion, index, preview, 0, 0)}
          onSelect={(i) => p.onSelectImage?.(index, i)}
          onPlace={(i, r) => p.onPlaceImage?.(index, i, r)}
        />
      )}
      {active && p.tool === "form" && p.formEditor?.pages.has(index) && <FormFieldsLayer ed={p.formEditor} page={index} k={k} rotation={rotation} size={size} />}
      {active && p.tool === "pagetext" && p.pageTexts && (
        <PageTextLayer
          blocks={p.pageTexts}
          selectedId={p.selectedTextId ?? null}
          k={k}
          rotation={rotation}
          size={size}
          hiddenId={p.textDraft?.initial !== undefined ? (p.selectedTextId ?? null) : null}
          onPress={(b) => p.onPressText?.(b)}
          onEdit={(b) => p.onEditText?.(b)}
          onMove={(b, dx, dy) => p.onMoveText?.(b, dx, dy)}
        />
      )}
      {active && p.textDraft && (
        <TextDraft
          initial={p.textDraft.initial}
          font={p.textDraft.font}
          at={p.textDraft}
          size={p.textDraft.size}
          color={p.textDraft.color}
          boxWidth={p.textDraft.boxWidth}
          layout={p.textDraft.layout}
          turn={p.textDraft.turn}
          k={k}
          rotation={rotation}
          pageSize={size}
          onCommit={(t) => p.textDraft && p.onCommitText(index, p.textDraft.x, p.textDraft.y, t)}
          onCancel={p.onCancelText}
        />
      )}
      {active &&
        p.editing &&
        p.annots?.map((a) =>
          a.id === p.editing?.id ? (
            <NoteEditor
              key={a.id}
              annot={a}
              size={size}
              k={k}
              rotation={rotation}
              isNew={p.editing.isNew}
              onSave={(text) => p.onSaveNote(index, a.id, text)}
              onDelete={() => p.onDeleteAnnot(index, a.id)}
              onClose={p.onCloseEditor}
            />
          ) : null,
        )}
    </div>
  );
});

function Hits({ hits, current, k }: { hits: Box[][]; current: number; k: number }) {
  return (
    <div aria-hidden className="pointer-events-none absolute inset-0">
      {hits.map((boxes, i) =>
        boxes.map(([x, y, w, h], j) => (
          <div
            key={`${i}-${j}`}
            data-current-hit={i === current ? "" : undefined}
            className={clsx(
              "absolute rounded-[1px] mix-blend-multiply forced-colors:mix-blend-normal forced-colors:outline-2 forced-colors:outline-[Highlight]",
              i === current ? "bg-search-hit-current outline-2 outline-offset-1 outline-search-hit-current" : "bg-search-hit opacity-70",
            )}
            style={{ left: x * k - 1, top: y * k - 1, width: w * k + 2, height: h * k + 2 }}
          />
        )),
      )}
    </div>
  );
}

/** Texte de la page sous un lien. */
function textUnder(l: PageLink, lines: TextWord[][] | null): string {
  const under = (w: TextWord) => w.x + w.w / 2 >= l.x && w.x + w.w / 2 <= l.x + l.w && w.y + w.h / 2 >= l.y && w.y + w.h / 2 <= l.y + l.h;
  return (lines ?? []).map((line) => line.filter(under).map((w) => w.t).join("").trim()).filter(Boolean).join(" ").slice(0, 200);
}

function linkLabel(a: LinkAction): string {
  if (a.kind === "goto") return t("Lien vers la page {page}", { page: a.page + 1 });
  if (a.kind === "uri") return a.uri.toLowerCase().startsWith("mailto:") ? t("Lien e-mail : {address}", { address: a.uri.slice(7) }) : t("Lien vers {address}", { address: a.uri });
  return t("Lien");
}

function Links({ links, lines, k, idOf, onLink }: { links: PageLink[]; lines: TextWord[][] | null; k: number; idOf: (i: number) => string; onLink: (a: LinkAction) => void }) {
  return (
    <div className="absolute inset-0">
      {links.map((l, i) => (
        <a
          key={i}
          href="#"
          id={idOf(i)}
          aria-label={[textUnder(l, lines), linkLabel(l.action)].filter(Boolean).join(" — ")}
          title={l.action.kind === "uri" ? l.action.uri : linkLabel(l.action)}
          onClick={(e) => {
            e.preventDefault();
            onLink(l.action);
          }}
          className="focus-ring absolute cursor-pointer rounded-[2px] hover:bg-accent/10"
          style={{ left: l.x * k, top: l.y * k, width: Math.max(4, l.w * k), height: Math.max(4, l.h * k) }}
        />
      ))}
    </div>
  );
}

/** Mots placés au-dessus de l'image, texte transparent : la sélection et le copier sont natifs. */
function TextLayer({ lines, k }: { lines: TextWord[][]; k: number }) {
  const words = useMemo(() => {
    const out: { key: string; text: string; left: number; top: number; fontSize: number; sx: number; br: boolean; line: number }[] = [];
    lines.forEach((line, li) =>
      line.forEach((w, wi) => {
        const fontSize = w.h * k * 0.92;
        let sx = 1;
        if (measureCtx) {
          measureCtx.font = `${fontSize}px sans-serif`;
          const m = measureCtx.measureText(w.t.trimEnd()).width;
          if (m > 0) sx = (w.w * k) / m;
        }
        out.push({ key: `${li}-${wi}`, text: w.t, left: w.x * k, top: w.y * k, fontSize, sx, br: wi === line.length - 1, line: li });
      }),
    );
    return out;
  }, [lines, k]);
  return (
    <div aria-hidden className="pdf-text-layer absolute inset-0 select-text">
      {words.map((w) => (
        <span key={w.key}>
          <span
            data-w=""
            data-l={w.line}
            data-x={Math.round(w.left)}
            className="absolute origin-top-left whitespace-pre leading-none text-transparent"
            style={{ left: w.left, top: w.top, fontSize: w.fontSize, transform: `scaleX(${w.sx})`, fontFamily: "sans-serif" }}
          >
            {w.text}
          </span>
          {w.br && <br />}
        </span>
      ))}
    </div>
  );
}

/** Contours des blocs de texte écrits dans la page : clic pour choisir, double-clic pour modifier,
 *  glisser pour déplacer (vue non pivotée). */
function PageTextLayer({
  blocks,
  selectedId,
  hiddenId,
  k,
  rotation,
  size,
  onPress,
  onEdit,
  onMove,
}: {
  blocks: TextBlock[];
  selectedId: string | null;
  hiddenId: string | null;
  k: number;
  rotation: Rotation;
  size: [number, number];
  onPress: (b: TextBlock) => void;
  onEdit: (b: TextBlock) => void;
  onMove: (b: TextBlock, dx: number, dy: number) => void;
}) {
  type Drag = { id: string; x0: number; y0: number; dx: number; dy: number; moved: boolean };
  // Référence immédiate (un appui et un relâchement très rapprochés ne passent pas par un rendu),
  // et état pour l'affichage pendant le glisser.
  const dragRef = useRef<Drag | null>(null);
  const [drag, setDragState] = useState<Drag | null>(null);
  const setDrag = (v: Drag | null) => {
    dragRef.current = v;
    setDragState(v);
  };
  return (
    <>
      {blocks.map((b) => {
        if (b.id === hiddenId) return null;
        const pad = 2;
        const [x, y, w, h] = rotateBox([b.rect[0] - pad, b.rect[1] - pad, b.rect[2] + pad * 2, b.rect[3] + pad * 2], size[0], size[1], rotation);
        const d = drag?.id === b.id ? drag : null;
        const selected = b.id === selectedId;
        return (
          <div
            key={b.id}
            role="button"
            tabIndex={-1}
            data-page-text={b.id}
            aria-label={t("Texte écrit dans la page : {text}", { text: b.text.slice(0, 80) })}
            aria-pressed={selected}
            className={clsx(
              "absolute z-(--z-annotation) rounded-[2px] outline-offset-0",
              selected ? "cursor-move outline-2 outline-accent" : "cursor-pointer outline-1 outline-accent/60 outline-dashed hover:outline-accent",
            )}
            style={{ left: x * k + (d?.dx ?? 0), top: y * k + (d?.dy ?? 0), width: w * k, height: h * k }}
            onPointerDown={(e) => {
              if (e.button !== 0) return;
              e.stopPropagation();
              try {
                (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
              } catch {
                // Pointeur déjà relâché (clic très bref) : le glisser se fera sans capture.
              }
              setDrag({ id: b.id, x0: e.clientX, y0: e.clientY, dx: 0, dy: 0, moved: false });
            }}
            onPointerMove={(e) => {
              const d = dragRef.current;
              if (!d || d.id !== b.id) return;
              const dx = e.clientX - d.x0;
              const dy = e.clientY - d.y0;
              if (d.moved || Math.hypot(dx, dy) > 4) setDrag({ ...d, dx: rotation ? 0 : dx, dy: rotation ? 0 : dy, moved: true });
            }}
            onPointerUp={(e) => {
              e.stopPropagation();
              const cur = dragRef.current;
              setDrag(null);
              if (!cur || cur.id !== b.id) return;
              if (cur.moved && !rotation && (cur.dx || cur.dy)) onMove(b, cur.dx / k, cur.dy / k);
              else onPress(b);
            }}
            onDoubleClick={(e) => {
              e.stopPropagation();
              onEdit(b);
            }}
            onClick={(e) => e.stopPropagation()}
          />
        );
      })}
    </>
  );
}

/** Lignes de texte existant : contour au survol, clic pour modifier. */
function EditLinesLayer({
  lines,
  editing,
  k,
  rotation,
  size,
  onEdit,
}: {
  lines: TextLine[];
  editing: string | null;
  k: number;
  rotation: Rotation;
  size: [number, number];
  onEdit: (l: TextLine) => void;
}) {
  return (
    <>
      {lines.map((l) => {
        const key = l.objects.join(",");
        if (key === editing) return null;
        const pad = 1;
        const [x, y, w, h] = rotateBox([l.rect[0] - pad, l.rect[1] - pad, l.rect[2] + pad * 2, l.rect[3] + pad * 2], size[0], size[1], rotation);
        return (
          <div
            key={key}
            role="button"
            tabIndex={-1}
            data-edit-line={key}
            aria-label={l.layout ? t("Modifier le paragraphe : {text}", { text: l.text.slice(0, 80) }) : t("Modifier la ligne : {text}", { text: l.text.slice(0, 80) })}
            className="absolute z-(--z-annotation) cursor-text rounded-[2px] outline-1 outline-transparent hover:outline-accent hover:outline-dashed"
            style={{ left: x * k, top: y * k, width: w * k, height: h * k }}
            onPointerDown={(e) => e.stopPropagation()}
            onPointerUp={(e) => e.stopPropagation()}
            onClick={(e) => {
              e.stopPropagation();
              onEdit(l);
            }}
          />
        );
      })}
    </>
  );
}
