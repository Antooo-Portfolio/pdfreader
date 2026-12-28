import { t, locale, Select, PageNavigator, Banner, Button, Checkbox, Dialog, FindBar, IconButton, isModalOpen, Menu, MenuItem, MenuSection, MenuSeparator, MenuTrigger, Toolbar, ToolbarSeparator, ToolButton, ToolGroup, useToast, ZoomControl, msg } from "@pdfreader/ui";
import { clsx } from "clsx";
import {
  ArrowLeft,
  ArrowRight,
  Circle,
  Cloud,
  Minus,
  MoveUpRight,
  Pentagon,
  Shapes,
  ShieldCheck,
  SlidersHorizontal,
  Spline,
  Square as SquareIcon,
  Stamp as StampIcon,
  BookOpenText,
  Check,
  Columns2,
  BookOpen,
  Bold,
  FileSpreadsheet,
  Presentation,
  FileType,
  FilePenLine,
  Undo2,
  ImageDown,
  Italic,
  TextCursorInput,
  Shrink,
  Droplets,
  ScanLine,
  ChevronsDown,
  Layers as LayersIcon,
  ScanText,
  SpellCheck,
  Link2,
  ImagePlus,
  Images,
  ListChecks,
  Trash2,
  FileText,
  BrushCleaning,
  EyeOff,
  LayoutGrid,
  Lock,
  FileSearch,
  Info,
  Maximize,
  Paperclip,
  Pause,
  Play,
  Square,
  Volume2,
  Bookmark as BookmarkIcon,
  Eraser,
  FolderOpen,
  GalleryVertical,
  Highlighter,
  Printer,
  MessageSquare,
  MessageSquareText,
  SquarePen,
  MousePointer2,
  PenLine,
  RotateCcw,
  RotateCw,
  Save,
  Search,
  Signature as SignatureIcon,
  StickyNote,
  Type,
  X as XIcon,
  Strikethrough,
  Underline,
  Pilcrow,
  Newspaper,
} from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { DEFAULT_STYLES, hitTest, isMarkupTool, isMultiPoint, KIND_LABELS, SHAPE_KINDS, STAMP_LABELS, STROKE_KINDS, type Tool, type ToolStyle, type ToolStyles, tint, toHex } from "./annot";
import { JoinedFile, PropertyBar, SIGN_SIZE } from "./AnnotTools";
import type { ShownBead } from "./AnnotTools";
import { barcodeMessage, FieldPropsDialog, FORM_KINDS, FormBar, useFormEditor } from "./FormEditor";
import { CommentsPanel } from "./CommentsPanel";
import { useUnread } from "./unread";
import { CertSignDialog, type SignPlace } from "./CertSignDialog";
import { CustomStampDialog, fillStamp } from "./CustomStampDialog";
import { SignatureDialog } from "./FillTools";
import type { Article, ArticleBead, CustomStamp, DocInfo, DocOp, SignatureReport, FormFieldKind, LinkTarget, PdfRect, FontFamily, ImageKey, ImageOp, PageImage, SaveResult, TextBlock, TextEditResult, TextLine, TextStyle, Reaction, ReviewStatus, ShapeKind, StampPreset, AttachmentSource, Annot, AnnotPatch, AnnotResult, Field, FieldInput, SavedSignature, SignatureKind, Bookmark, Box, EngineClient, Layout, LinkAction, MarkupKind, PageLink, PanelId, Rotation, TextWord, ViewState, Wanted, ZoomMode } from "./engine";
import { PT_TO_CSS } from "./engine";
import { clampZoom, computeLayout, type DocLayout, fitZoom, groupRows, isContinuous, isSpread, PAGE_GAP, rotateBox, rowAt, unrotatePoint } from "./layout";
import { CompressDialog } from "./CompressDialog";
import { CleanDialog } from "./CleanDialog";
import { SpellDialog, type SpellItem } from "./SpellDialog";
import { BatesDialog } from "./BatesDialog";
import { StampsDialog } from "./StampsDialog";
import { OcrDialog } from "./OcrDialog";
import { ScanDialog } from "./ScanDialog";
import { RedactConfirmDialog, RedactSearchDialog } from "./RedactTools";
import { LinkDialog } from "./LinkDialog";
import { ExportImageDialog } from "./ExportImageDialog";
import { ExportOfficeDialog } from "./ExportOfficeDialog";
import { OrganizeView } from "./OrganizeView";
import { ProtectDialog } from "./ProtectDialog";
import { PageView } from "./PageView";
import { ArticleBar, ArticlesPanel, useArticles } from "./ArticlesPanel";
import type { ArticleDraft } from "./ArticlesPanel";
import { LayersPanel, useLayers } from "./LayersPanel";
import { AttachmentsPanel, BookmarksPanel, ThumbnailsPanel } from "./Panels";
import type { OpenFile } from "./CompareDialog";
import { SearchPanel } from "./SearchPanel";
import { signaturesSummary, SignaturesPanel, useSignatures } from "./SignaturesPanel";
import { toItems } from "./bookmarks";
import { AutoScrollBar, useAutoScroll } from "./AutoScroll";
import { pageText, readingPassages, speak, speechAvailable } from "./speech";
import { type Direction, extendSelection as extendTextSelection, type Granularity } from "./kbselect";
import { selectionToPageRects } from "./selection";
import type { OpenDoc } from "./state";

interface Props {
  engine: EngineClient;
  doc: OpenDoc;
  isActive: boolean;
  tool: Tool;
  onToolChange: (t: Tool) => void;
  styles: ToolStyles;
  onStyleChange: (kind: keyof ToolStyles, patch: Partial<ToolStyle>) => void;
  author: string;
  onAuthorChange: (name: string) => void;
  /** Une page a été modifiée (document à enregistrer, tuiles à recharger). */
  onAnnotated: (page: number) => void;
  /** Toutes les pages sont à redessiner, sans que le document ait changé. */
  onRedraw: () => void;
  onSave: () => void;
  onOpen: () => void;
  onPrint: () => void;
  /** Actions exposées au scénario de bout en bout. */
  register?: (actions: DocActions | null) => void;
  /** Vue à l'ouverture (préférences), et faut-il reprendre la dernière vue du document. */
  defaults: { zoom: "fit-width" | "fit-page" | "actual"; layout: Layout; restoreView: boolean };
  /** Le fichier a été modifié par un autre programme. */
  externalChange: boolean;
  onReload: () => void;
  onSaveAs: () => void;
  /** Mode lecture (sans barres) ou plein écran (une page, fond noir) ; null : normal. */
  immersive: Immersive;
  onImmersive: (mode: Immersive) => void;
  onProperties: () => void;
  /** Préférence : les fichiers venus d'Internet s'ouvrent en vue protégée. */
  protectedView: boolean;
  /** Ouvre un fichier dans un nouvel onglet (pièce jointe PDF). */
  onOpenPath: (path: string) => void;
  /** Même recherche dans tous les PDF du dossier de ce document. */
  onSearchFolder: (query: string) => void;
  /** Tous les documents ouverts. */
  openFiles: OpenFile[];
  /** Comparer ce document avec une autre version. */
  onCompare: () => void;
  /** Outils retirés de la barre (préférence) et leur modification. */
  hiddenTools: string[];
  onHiddenToolsChange: (tools: string[]) => void;
  /** Préférence : calculs et vérifications des formulaires. */
  formScripts: boolean;
  /** Pages réorganisées (nouvelle génération du document, à enregistrer). */
  onPagesChanged: (info: DocInfo) => void;
  /** Document protégé (ou protection retirée) : enregistré et rouvert. */
  onProtected: (info: DocInfo, save: SaveResult) => void;
}

/** Outils de la barre, dans l'ordre (Sélectionner reste toujours visible). */
const TOOLBAR_TOOLS: [Exclude<Tool, "select">, string][] = [
  ["highlight", msg("Surligner")],
  ["underline", msg("Souligner")],
  ["strikeout", msg("Barrer")],
  ["note", msg("Note")],
  ["file", msg("Joindre un fichier")],
  ["ink", msg("Dessin")],
  ["eraser", msg("Gomme")],
  ["text", msg("Texte")],
  ["pagetext", msg("Texte dans la page")],
  ["edittext", msg("Modifier le texte")],
  ["textbox", msg("Zone de texte")],
  ["callout", msg("Légende")],
  ["shape", msg("Formes")],
  ["stamp", msg("Tampon")],
  ["check", msg("Coche")],
  ["sign", msg("Signer")],
];

export type Immersive = "reading" | "fullscreen" | null;

/** Position mémorisée pour « Vue précédente / suivante » : page (à partir de 1) et fraction de
 *  la page au haut de la vue. */
interface ViewPos {
  page: number;
  fy: number;
}
const MAX_HISTORY = 100;

export interface DocActions {
  /** Page courante, à partir de 1. */
  currentPage: () => number;
  markupSelection: (kind: MarkupKind) => Promise<number>;
  fields: (page: number) => Promise<Field[]>;
  setField: (page: number, index: number, input: FieldInput) => Promise<Field[] | null>;
  addText: (page: number, x: number, y: number, text: string) => Promise<string | null>;
  addMark: (page: number, x: number, y: number) => Promise<string | null>;
  addTextBox: (page: number, rect: Box, text: string, anchor: [number, number] | null) => Promise<string | null>;
  saveSignature: (kind: SignatureKind, data: string) => Promise<void>;
  placeSignature: (page: number, x: number, y: number, kind: SignatureKind) => Promise<string | null>;
  createNote: (page: number, x: number, y: number, text: string) => Promise<string | null>;
  /** Joint un fichier à la page ; sans `path`, l'utilisateur le choisit. */
  joinFile: (page: number, x: number, y: number, path?: string) => Promise<string | null>;
  createInk: (page: number, strokes: [number, number][][]) => Promise<string | null>;
  updateAnnot: (page: number, id: string, patch: AnnotPatch) => Promise<boolean>;
  deleteAnnot: (page: number, id: string) => Promise<boolean>;
  annots: (page: number) => Promise<Annot[]>;
  openPanel: (p: PanelId | null) => void;
  /** Aller à une page en l'inscrivant dans l'historique (comme un lien ou la saisie du numéro). */
  jumpTo: (page: number) => void;
  back: () => void;
  forward: () => void;
  /** Vue effective : page, mode, zoom, longueur de l'historique (arrière, avant). */
  view: () => { page: number; layout: Layout; zoomMode: ZoomMode; back: number; forward: number };
  /** Recherche avancée : ouvre le panneau avec cette requête. */
  advancedSearch: (query: string) => void;
  /** Résultat d'une recherche dans un dossier : la page, le mot surligné, les suivants par F3. */
  findHit: (wanted: Wanted, page: number, box: Box | null) => void;
  readAloud: (toEnd: boolean) => void;
  stopReading: () => void;
  /** Lecture à voix haute en cours (page lue), sinon null. */
  reading: () => number | null;
  /** Vue protégée active. */
  isProtected: () => boolean;
  /** Propriétés ou numéros de pages ; lève l'erreur du moteur. */
  editDocument: (op: DocOp) => Promise<void>;
  enableEditing: () => void;
  createShape: (page: number, kind: ShapeKind, points: [number, number][], fill: boolean) => Promise<string | null>;
  placeStamp: (page: number, x: number, y: number, preset: StampPreset, withDate: boolean) => Promise<string | null>;
  reply: (page: number, parent: string, text: string) => Promise<string | null>;
  setStatus: (page: number, id: string, status: ReviewStatus | "") => Promise<boolean>;
  setMarked: (page: number, id: string, marked: boolean) => Promise<boolean>;
  setShapeKind: (k: ShapeKind) => void;
  setTool: (t: Tool) => void;
  /** Clic sur la page avec l'outil actif, au point (x, y) en points depuis le haut. */
  place: (page: number, x: number, y: number) => void;
  /** Texte écrit dans la page : blocs d'une page (rechargés). */
  pageTexts: (page: number) => Promise<TextBlock[]>;
  /** Texte existant : lignes ou paragraphes d'une page (rechargés). */
  textLines: (page: number) => Promise<TextLine[]>;
  textParagraphs: (page: number) => Promise<TextLine[]>;
  /** Images de la page : ajouter des fichiers, remplacer l'image choisie (sans boîte de fichiers). */
  addImages: (paths: string[]) => Promise<void>;
  replaceImage: (path: string) => Promise<void>;
}

/** Point d'ancrage : garde la même portion du document sous les yeux quand le zoom, la rotation
 *  ou le mode d'affichage changent. */
interface Anchor {
  page: number;
  fy: number;
  vy: number;
  fx: number;
  vx: number;
}

interface SearchState {
  perPage: Map<number, Box[][]>;
  /** Tous les résultats dans l'ordre : [page, rang sur la page]. */
  flat: [number, number][];
  current: number;
  searching: boolean;
  pagesWithText: number;
}

const EMPTY_SEARCH: SearchState = { perPage: new Map(), flat: [], current: -1, searching: false, pagesWithText: -1 };
const SEARCH_BATCH = 10;

/** Message d'une saisie refusée par le formulaire (voir FormOutcome.rejected). */
function rejectionMessage(code: string): string {
  const [kind, a, b] = code.split(":");
  if (kind === "number") return t("Cette valeur doit être un nombre.");
  if (kind === "range") return t("Cette valeur doit être comprise entre {min} et {max}.", { min: a ?? "", max: b ?? "" });
  if (kind === "min") return t("Cette valeur doit être au moins {min}.", { min: a ?? "" });
  if (kind === "max") return t("Cette valeur doit être au plus {max}.", { max: a ?? "" });
  if (kind === "message") return t("Valeur refusée par le formulaire : {message}", { message: code.slice(8, 308) });
  return t("Cette valeur n'est pas acceptée par le formulaire.");
}
const LAYOUT_LABELS: Record<Layout, string> = {
  single: msg("Une page à la fois"),
  continuous: msg("Défilement continu"),
  double: msg("Deux pages à la fois"),
  "continuous-double": msg("Deux pages en continu"),
};

const TOOL_LABELS: Record<Exclude<Tool, "select" | "eraser">, string> = {
  highlight: msg("Surligner"),
  underline: msg("Souligner"),
  strikeout: msg("Barrer"),
  note: msg("Note"),
  file: msg("Joindre un fichier"),
  ink: msg("Dessin"),
  text: msg("Texte"),
  textbox: msg("Zone de texte"),
  callout: msg("Légende"),
  check: msg("Coche"),
  sign: msg("Signer"),
  certsign: msg("Signer avec un certificat"),
  shape: msg("Formes"),
  stamp: msg("Tampon"),
  pagetext: msg("Texte dans la page"),
  edittext: msg("Modifier le texte"),
  redact: msg("Caviarder"),
  article: msg("Articles"),
  link: msg("Liens"),
  image: msg("Images"),
  form: msg("Champs"),
};

/** Lecture d'un article : marge autour du cadre (px) et agrandissement le plus fort. */
const BEAD_MARGIN = 24;
const BEAD_ZOOM_MAX = 2.5;

/** Police d'écran pour corriger un texte : la même si elle est installée, sinon une proche. */
function screenFont(l: TextLine): string {
  const name = (l.font.split(/[-,]/)[0] ?? "").replace(/(PS)?(MT)?$/, "").replace(/([a-z])([A-Z])/g, "$1 $2").replace(/[^\p{L}\p{N} ]/gu, "");
  return name ? `"${name}", ${CSS_FAMILY[l.family]}` : CSS_FAMILY[l.family];
}

/** Polices d'écran proches des polices standard du PDF (aperçu pendant la saisie). */
const CSS_FAMILY: Record<FontFamily, string> = {
  sans: "Helvetica, Arial, sans-serif",
  serif: "'Times New Roman', Times, serif",
  mono: "'Courier New', Courier, monospace",
};

const SHAPE_ICONS: Record<ShapeKind, React.ReactNode> = {
  square: <SquareIcon size={16} />,
  circle: <Circle size={16} />,
  line: <Minus size={16} />,
  arrow: <MoveUpRight size={16} />,
  polygon: <Pentagon size={16} />,
  polyline: <Spline size={16} />,
  cloud: <Cloud size={16} />,
};
/** Préfixe des tampons personnalisés dans la liste des tampons. */
const MINE = "mine:";
const STAMP_KINDS = new Set(["text", "mark", "signature", "stamp", "textbox", "callout"]);
/** Commentaires dont le texte est dessiné sur la page. */
const TEXT_KINDS = new Set(["text", "textbox", "callout"]);
/** Commentaires sans texte à corriger, ou dont le texte dessiné par un autre logiciel ne suivrait pas. */
const UNSPELLED = new Set(["mark", "signature", "stamp", "freetext", "other"]);
/** Largeur d'une nouvelle zone de texte, en points. */
const TEXTBOX_WIDTH = 180;

export function DocumentView({
  engine,
  doc,
  isActive,
  tool,
  onToolChange,
  styles,
  onStyleChange,
  author,
  onAuthorChange,
  onAnnotated,
  onRedraw,
  onSave,
  onOpen,
  onPrint,
  register,
  defaults,
  externalChange,
  onReload,
  onSaveAs,
  immersive,
  onImmersive,
  onProperties,
  protectedView,
  onOpenPath,
  onSearchFolder,
  openFiles,
  onCompare,
  hiddenTools,
  onHiddenToolsChange,
  formScripts,
  onPagesChanged,
  onProtected,
}: Props) {
  const toast = useToast();
  const { info } = doc;
  // Dernière vue du document, sauf si l'utilisateur préfère toujours la vue par défaut.
  const saved = defaults.restoreView ? info.viewState : null;
  const scroller = useRef<HTMLDivElement>(null);
  const findInput = useRef<HTMLInputElement>(null);
  const textCache = useRef(new Map<string, TextWord[][]>()).current;
  const linkCache = useRef(new Map<string, PageLink[]>()).current;
  const bookmarkCache = useRef<Bookmark[] | null>(null);

  // ------------------------------------------------------------ état de la vue
  const [zoomModePref, setZoomMode] = useState<ZoomMode>(saved?.zoomMode ?? (defaults.zoom === "actual" ? "custom" : defaults.zoom));
  const [customZoom, setCustomZoom] = useState(saved?.zoom ?? 1);
  const [layoutPref, setLayoutMode] = useState<Layout>(saved?.layout ?? defaults.layout);
  const [cover, setCover] = useState(saved?.cover ?? false);
  const [rotation, setRotation] = useState<Rotation>(saved?.rotation ?? 0);
  const [panel, setPanel] = useState<PanelId | null>(saved?.panel ?? null);
  const [page, setPage] = useState(() => Math.min(info.pageCount, Math.max(1, saved?.page ?? 1)));
  // Pages supprimées : la page courante reste dans le document.
  if (page > info.pageCount) setPage(info.pageCount);
  const [rows, setRows] = useState<[number, number]>([0, 0]);
  const [viewport, setViewport] = useState({ w: 0, h: 0 });
  const [dpr, setDpr] = useState(() => window.devicePixelRatio || 1);
  const [restrictionsDismissed, setRestrictionsDismissed] = useState(false);
  const [confirmUrl, setConfirmUrl] = useState<string | null>(null);
  const anchor = useRef<Anchor | null>(null);
  const pendingScroll = useRef<(() => void) | null>(null);
  // Plein écran : une page à la fois, ajustée à l'écran, sans toucher aux réglages du document.
  const fullscreen = immersive === "fullscreen";
  const zoomMode: ZoomMode = fullscreen ? "fit-page" : zoomModePref;
  const layoutMode: Layout = fullscreen ? "single" : layoutPref;
  // Entrée et sortie du plein écran : la page courante reste affichée. Décidé ici (et non dans
  // un effet) pour être prêt avant le recalage qui suit le changement de mise en page.
  const lastFullscreen = useRef(fullscreen);
  if (lastFullscreen.current !== fullscreen) {
    lastFullscreen.current = fullscreen;
    anchor.current = null;
    const continuousNow = isContinuous(layoutMode);
    pendingScroll.current = () => {
      const el = scroller.current;
      const b = LRef.current.boxes[pageRef.current - 1];
      if (el && b) el.scrollTop = continuousNow ? b.top - PAGE_GAP / 2 : 0;
    };
  }

  const zoom = useMemo(
    () => (zoomMode === "custom" || viewport.w === 0 ? clampZoom(customZoom) : fitZoom(zoomMode, info.pages, rotation, layoutMode, viewport.w, viewport.h)),
    [zoomMode, customZoom, info.pages, rotation, layoutMode, viewport.w, viewport.h],
  );
  const continuous = isContinuous(layoutMode);
  // Rangée de chaque page (indépendante du zoom).
  const spreadRows = useMemo(() => {
    const out: number[] = [];
    groupRows(info.pageCount, layoutMode, cover).forEach((g, r) => g.forEach((p) => (out[p] = r)));
    return out;
  }, [info.pageCount, layoutMode, cover]);
  const currentRow = spreadRows[page - 1] ?? 0;
  const L: DocLayout = useMemo(
    () => computeLayout(info.pages, zoom, rotation, layoutMode, cover, viewport.w, currentRow),
    [info.pages, zoom, rotation, layoutMode, cover, viewport.w, currentRow],
  );
  const LRef = useRef(L);
  LRef.current = L;
  const protectedRef = useRef(false);
  const layoutModeRef = useRef(layoutMode);
  layoutModeRef.current = layoutMode;
  const zoomModeRef = useRef(zoomMode);
  zoomModeRef.current = zoomMode;
  const pageRef = useRef(page);
  pageRef.current = page;
  const viewportRef = useRef(viewport);
  viewportRef.current = viewport;

  // ------------------------------------------------------------ mesures
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const ro = new ResizeObserver(() => {
      if (el.clientWidth === 0) return;
      const v = viewportRef.current;
      // Onglet réaffiché sans changement de taille : rien à recaler (une ancre prise ici
      // resterait en attente et ferait sauter la vue au prochain changement de page).
      if (v.w === el.clientWidth && v.h === el.clientHeight) return;
      // En mode ajusté, le zoom suit la taille de la fenêtre : on garde le même endroit en vue.
      if (v.w > 0) captureAnchorRef.current();
      setViewport({ w: el.clientWidth, h: el.clientHeight });
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    const m = window.matchMedia(`(resolution: ${dpr}dppx)`);
    const on = () => setDpr(window.devicePixelRatio || 1);
    m.addEventListener("change", on);
    return () => m.removeEventListener("change", on);
  }, [dpr]);

  /** Ancre au point (vx, vy) de la zone visible (par défaut : le haut, au centre). */
  const captureAnchor = useCallback((vx?: number, vy?: number) => {
    const el = scroller.current;
    const lay = LRef.current;
    if (!el || lay.rows.length === 0) return;
    const x = vx ?? el.clientWidth / 2;
    const y = vy ?? 0;
    const cy = el.scrollTop + y;
    const row = lay.rows[rowAt(lay.rows, cy)];
    const p = row?.pages[0] ?? 0;
    const b = lay.boxes[p];
    if (!b) return;
    anchor.current = { page: p, fy: (cy - b.top) / Math.max(1, b.height), vy: y, fx: (el.scrollLeft + x) / Math.max(1, lay.width), vx: x };
  }, []);
  const captureAnchorRef = useRef(() => captureAnchor());
  captureAnchorRef.current = () => {
    if (isContinuous(layoutMode)) captureAnchor();
  };

  // Après un changement de zoom, de rotation ou de mode : on remet l'ancre en place.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    if (pendingScroll.current) {
      const f = pendingScroll.current;
      pendingScroll.current = null;
      f();
      return;
    }
    const a = anchor.current;
    if (!a) return;
    anchor.current = null;
    const b = L.boxes[a.page];
    if (b) el.scrollTop = b.top + a.fy * b.height - a.vy;
    el.scrollLeft = a.fx * L.width - a.vx;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [L]);
  // Une ancre prise pour un changement qui n'a finalement pas modifié la mise en page (hauteur
  // seule, zoom identique) ne doit pas rester en attente : elle ferait sauter la vue plus tard.
  useEffect(() => {
    anchor.current = null;
  });

  // ------------------------------------------------------------ défilement
  const onScroll = useCallback(() => {
    const el = scroller.current;
    const lay = LRef.current;
    // Tant que la zone n'est pas mesurée, la mise en page est provisoire : ne rien en déduire.
    if (!el || lay.rows.length === 0 || viewportRef.current.w === 0) return;
    if (!isContinuous(layoutMode)) return;
    const top = el.scrollTop;
    const h = el.clientHeight;
    const cur = rowAt(lay.rows, top + h / 3);
    const first = rowAt(lay.rows, Math.max(0, top - h));
    const last = rowAt(lay.rows, top + h * 2);
    const p = (lay.rows[cur]?.pages[0] ?? 0) + 1;
    setPage((old) => (old === p ? old : p));
    setRows((old) => (old[0] === first && old[1] === last ? old : [first, last]));
  }, [layoutMode]);

  useEffect(() => {
    onScroll();
  }, [onScroll, L]);

  /** Fait défiler jusqu'à une page (à partir de 1), éventuellement à une ordonnée en points
   *  depuis le haut de la page non tournée. */
  const goTo = useCallback(
    (p: number, topPt?: number | null) => {
      const target = Math.min(info.pageCount, Math.max(1, Math.round(p)));
      const scrollThere = () => {
        const el = scroller.current;
        const lay = LRef.current;
        const b = lay.boxes[target - 1];
        if (!el || !b) return;
        let y = b.top - PAGE_GAP / 2;
        if (topPt != null) {
          const size = info.pages[target - 1] ?? [0, 0];
          const [, ry] = rotateBox([0, topPt, 0, 0], size[0], size[1], rotation);
          y = b.top + ry * PT_TO_CSS * zoom - PAGE_GAP / 2;
        }
        el.scrollTop = y;
      };
      const sameRow = spreadRows[target - 1] === spreadRows[pageRef.current - 1];
      setPage(target);
      if (isContinuous(layoutMode) || sameRow) scrollThere();
      else pendingScroll.current = scrollThere;
    },
    [info.pageCount, info.pages, layoutMode, rotation, zoom, spreadRows],
  );

  // Restaurer la dernière page vue, une fois la zone mesurée.
  const restored = useRef(false);
  useLayoutEffect(() => {
    if (restored.current || viewport.w === 0) return;
    restored.current = true;
    const p = saved?.page ?? 1;
    if (p > 1) goTo(p);
  }, [viewport.w, saved, goTo]);

  // ------------------------------------------------------------ vue précédente / suivante
  const history = useRef<{ back: ViewPos[]; fwd: ViewPos[] }>({ back: [], fwd: [] });
  const [historyLen, setHistoryLen] = useState<[number, number]>([0, 0]);
  const syncHistory = () => setHistoryLen([history.current.back.length, history.current.fwd.length]);
  const currentPos = useCallback((): ViewPos => {
    const el = scroller.current;
    const b = LRef.current.boxes[pageRef.current - 1];
    if (!el || !b) return { page: pageRef.current, fy: 0 };
    const fy = (el.scrollTop + PAGE_GAP / 2 - b.top) / Math.max(1, b.height);
    return { page: pageRef.current, fy: Math.min(1, Math.max(-1, fy)) };
  }, []);
  const showPos = useCallback(
    (pos: ViewPos) => {
      const target = Math.min(info.pageCount, Math.max(1, pos.page));
      const scrollThere = () => {
        const el = scroller.current;
        const b = LRef.current.boxes[target - 1];
        if (el && b) el.scrollTop = b.top + pos.fy * b.height - PAGE_GAP / 2;
      };
      const sameRow = spreadRows[target - 1] === spreadRows[pageRef.current - 1];
      setPage(target);
      if (isContinuous(layoutMode) || sameRow) scrollThere();
      else pendingScroll.current = scrollThere;
    },
    [info.pageCount, layoutMode, spreadRows],
  );
  /** Saut (lien, signet, numéro de page, vignette, commentaire) : la position quittée est inscrite
   *  dans l'historique. */
  const jump = useCallback(
    (p: number, topPt?: number | null) => {
      const h = history.current;
      const here = currentPos();
      const last = h.back[h.back.length - 1];
      if (!last || last.page !== here.page || Math.abs(last.fy - here.fy) > 0.01) h.back.push(here);
      if (h.back.length > MAX_HISTORY) h.back.shift();
      h.fwd = [];
      syncHistory();
      goTo(p, topPt);
    },
    [currentPos, goTo],
  );
  const goBack = useCallback(() => {
    const h = history.current;
    const pos = h.back.pop();
    if (!pos) return;
    h.fwd.push(currentPos());
    syncHistory();
    showPos(pos);
  }, [currentPos, showPos]);
  const goForward = useCallback(() => {
    const h = history.current;
    const pos = h.fwd.pop();
    if (!pos) return;
    h.back.push(currentPos());
    syncHistory();
    showPos(pos);
  }, [currentPos, showPos]);

  const stepRow = useCallback(
    (dir: 1 | -1, atEnd = false) => {
      const lay = LRef.current;
      const r = Math.min(lay.rows.length - 1, Math.max(0, (spreadRows[page - 1] ?? 0) + dir));
      const first = lay.rows[r]?.pages[0];
      if (first === undefined) return;
      if (isContinuous(layoutMode)) return goTo(first + 1);
      if (first + 1 === pageRef.current) return;
      setPage(first + 1);
      pendingScroll.current = () => {
        const el = scroller.current;
        if (el) el.scrollTop = atEnd ? el.scrollHeight : 0;
      };
    },
    [spreadRows, page, layoutMode, goTo],
  );

  // ------------------------------------------------------------ zoom, rotation, mode
  const zoomTo = useCallback(
    (z: number, at?: { x: number; y: number }) => {
      captureAnchor(at?.x, at?.y ?? (scroller.current ? scroller.current.clientHeight / 2 : 0));
      setCustomZoom(clampZoom(z));
      setZoomMode("custom");
    },
    [captureAnchor],
  );
  const fit = useCallback(
    (mode: "fit-page" | "fit-width") => {
      captureAnchor();
      setZoomMode(mode);
    },
    [captureAnchor],
  );
  const rotate = useCallback(
    (dir: 1 | -1) => {
      captureAnchor();
      setRotation((r) => (((r + dir * 90 + 360) % 360) as Rotation));
    },
    [captureAnchor],
  );
  const changeLayout = useCallback((l: Layout) => {
    anchor.current = null;
    setLayoutMode(l);
    // Après le changement : la page courante en haut de la vue.
    pendingScroll.current = () => {
      const el = scroller.current;
      const b = LRef.current.boxes[pageRef.current - 1];
      if (el && b) el.scrollTop = isContinuous(l) ? b.top - PAGE_GAP / 2 : 0;
    };
  }, []);

  // Barre flottante des modes lecture et plein écran : visible au mouvement de la souris.
  const [barVisible, setBarVisible] = useState(true);
  const barTimer = useRef(0);
  const wakeBar = useCallback(() => {
    setBarVisible(true);
    window.clearTimeout(barTimer.current);
    barTimer.current = window.setTimeout(() => setBarVisible(false), 2500);
  }, []);
  useEffect(() => {
    if (immersive) wakeBar();
    return () => window.clearTimeout(barTimer.current);
  }, [immersive, wakeBar]);

  // ------------------------------------------------------------ mémoriser la vue
  const viewState: ViewState = useMemo(
    () => ({ page, zoomMode: zoomModePref, zoom: zoomModePref === "custom" ? customZoom : null, layout: layoutPref, cover, rotation, panel }),
    [page, zoomModePref, customZoom, layoutPref, cover, rotation, panel],
  );
  const latestView = useRef({ fp: info.fingerprint, vs: viewState });
  latestView.current = { fp: info.fingerprint, vs: viewState };
  useEffect(() => {
    const timer = setTimeout(() => void engine.setViewState(info.fingerprint, viewState).catch(() => undefined), 600);
    return () => clearTimeout(timer);
  }, [engine, info.fingerprint, viewState]);
  useEffect(
    () => () => {
      const { fp, vs } = latestView.current;
      void engine.setViewState(fp, vs).catch(() => undefined);
    },
    [engine],
  );

  // ------------------------------------------------------------ recherche
  const [findOpen, setFindOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [matchCase, setMatchCase] = useState(false);
  const [wholeWord, setWholeWord] = useState(false);
  const [search, setSearch] = useState<SearchState>(EMPTY_SEARCH);
  /** Résultat à montrer d'abord, au lieu du premier de la page affichée. */
  const findTarget = useRef<{ page: number; box: Box | null } | null>(null);
  const [findSignal, setFindSignal] = useState(0);
  const searchRef = useRef(search);
  searchRef.current = search;

  const showHit = useCallback(
    (s: SearchState, i: number) => {
      const hit = s.flat[i];
      if (!hit) return;
      const [p, j] = hit;
      const boxes = s.perPage.get(p)?.[j];
      const first = boxes?.[0];
      if (!first) return;
      const scrollThere = () => {
        const el = scroller.current;
        const lay = LRef.current;
        const b = lay.boxes[p];
        if (!el || !b) return;
        const size = info.pages[p] ?? [0, 0];
        const k = PT_TO_CSS * zoom;
        const [x, y, w, h] = rotateBox(first, size[0], size[1], rotation);
        const top = b.top + y * k;
        const left = b.left + x * k;
        if (top < el.scrollTop + 40 || top + h * k > el.scrollTop + el.clientHeight - 40) el.scrollTop = top - el.clientHeight / 3;
        if (left < el.scrollLeft || left + w * k > el.scrollLeft + el.clientWidth) el.scrollLeft = left - el.clientWidth / 3;
      };
      if (isContinuous(layoutMode)) {
        scrollThere();
      } else {
        setPage(p + 1);
        pendingScroll.current = scrollThere;
      }
    },
    [info.pages, zoom, rotation, layoutMode],
  );
  // Un document qui vient de s'ouvrir prend son zoom après le lancement de la recherche.
  const showHitRef = useRef(showHit);
  showHitRef.current = showHit;

  useEffect(() => {
    const q = query.trim();
    // Pas de « Aucun résultat » avant d'avoir cherché.
    setSearch({ ...EMPTY_SEARCH, searching: findOpen && !!q });
    if (!findOpen || !q) return;
    let cancelled = false;
    const timer = setTimeout(async () => {
      const target = findTarget.current;
      findTarget.current = null;
      const startPage = target?.page ?? pageRef.current - 1;
      let perPage = new Map<number, Box[][]>();
      let flat: [number, number][] = [];
      let current = -1;
      let withText = 0;
      setSearch({ ...EMPTY_SEARCH, searching: true });
      try {
        for (let from = 0; from < info.pageCount; from += SEARCH_BATCH) {
          const r = await engine.search(info.id, from, SEARCH_BATCH, q, matchCase, wholeWord);
          if (cancelled) return;
          withText += r.pagesWithText;
          if (r.pages.length) {
            perPage = new Map(perPage);
            flat = [...flat];
            for (const pg of r.pages) {
              perPage.set(pg.page, pg.hits);
              pg.hits.forEach((_, j) => flat.push([pg.page, j]));
            }
          }
          let jump = false;
          if (current < 0) {
            const near = target?.box;
            const exact = near ? flat.findIndex(([p, j]) => {
              const b = p === startPage ? perPage.get(p)?.[j]?.[0] : undefined;
              return !!b && Math.abs(b[0] - near[0]) < 2 && Math.abs(b[1] - near[1]) < 2;
            }) : -1;
            const i = exact >= 0 ? exact : flat.findIndex(([p]) => p >= startPage);
            if (i >= 0) {
              current = i;
              jump = true;
            }
          }
          const s: SearchState = { perPage, flat, current, searching: from + SEARCH_BATCH < info.pageCount, pagesWithText: withText };
          if (current < 0 && !s.searching && flat.length) {
            s.current = current = 0;
            jump = true;
          }
          setSearch(s);
          if (jump) showHitRef.current(s, current);
        }
      } catch (e) {
        if (!cancelled) {
          setSearch((s) => ({ ...s, searching: false }));
          toast({ tone: "error", message: t("La recherche a échoué : {detail}", { detail: String(e) }) });
        }
      }
    }, 250);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [query, matchCase, wholeWord, findOpen, findSignal, engine, info.id, info.generation, info.pageCount]);

  const stepHit = useCallback(
    (dir: 1 | -1) => {
      const s = searchRef.current;
      if (s.flat.length === 0) return;
      const current = (s.current + dir + s.flat.length) % s.flat.length;
      const next = { ...s, current };
      searchRef.current = next;
      setSearch(next);
      showHit(next, current);
    },
    [showHit],
  );

  const openFind = useCallback(() => {
    setFindOpen(true);
    requestAnimationFrame(() => {
      findInput.current?.focus();
      findInput.current?.select();
    });
  }, []);
  const findHit = useCallback(
    (wanted: Wanted, p: number, box: Box | null) => {
      jump(p + 1, box ? Math.max(0, box[1] - 48) : null);
      findTarget.current = { page: p, box };
      setQuery(wanted.query);
      setMatchCase(wanted.matchCase);
      setWholeWord(wanted.wholeWord);
      setFindOpen(true);
      setFindSignal((n) => n + 1);
      requestAnimationFrame(() => scroller.current?.focus());
    },
    [jump],
  );
  const closeFind = useCallback(() => {
    setFindOpen(false);
    scroller.current?.focus();
  }, []);

  // ------------------------------------------------------------ liens
  const onLink = useCallback(
    (a: LinkAction) => {
      if (a.kind === "goto") jump(a.page + 1, a.top);
      else if (a.kind === "uri") setConfirmUrl(a.uri);
    },
    [jump],
  );

  // ------------------------------------------------------------ commentaires
  const perms = info.permissions;
  // Vue protégée : fichier venu d'Internet, lecture seule tant que l'utilisateur n'a pas choisi
  // de le modifier.
  const [protectedOn, setProtectedOn] = useState(() => info.fromInternet && protectedView);
  const canAnnotate = perms.annotate && !protectedOn;
  // Organiser les pages : vue en grille à la place de la lecture.
  const canOrganize = perms.assemble && !protectedOn;
  const [organizing, setOrganizing] = useState(false);
  const organizingRef = useRef(organizing);
  organizingRef.current = organizing;
  const [pageHistory, setPageHistory] = useState({ canUndo: false, canRedo: false });
  /** Boîte « Exporter en image » : pages choisies dans l'organisation, s'il y en a. */
  const [exportImage, setExportImage] = useState<{ chosen?: number[] } | null>(null);
  const [exportOffice, setExportOffice] = useState<{ format: "word" | "excel" | "powerpoint"; chosen?: number[] } | null>(null);
  const [protecting, setProtecting] = useState(false);
  const [compressing, setCompressing] = useState(false);
  const [cleaning, setCleaning] = useState(false);
  const [stamping, setStamping] = useState(false);
  const [bates, setBates] = useState(false);
  const [ocring, setOcring] = useState(false);
  const [scanning, setScanning] = useState(false);
  /** Document numérisé (aucun texte sur ses premières pages) : bandeau qui propose l'OCR. */
  const [scanned, setScanned] = useState(false);
  const [scannedClosed, setScannedClosed] = useState(false);
  useEffect(() => {
    let live = true;
    setScanned(false);
    const first = Array.from({ length: Math.min(3, info.pageCount) }, (_, i) => i);
    void Promise.all(first.map((p) => engine.textLayer(info.id, p).catch(() => [[{ t: "?" }]])))
      .then((ls) => live && first.length > 0 && setScanned(ls.every((l) => l.flat().length === 0)))
      .catch(() => undefined);
    return () => {
      live = false;
    };
    // Une seule fois par document ouvert (pas après chaque modification).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [engine, info.id]);
  const [annots, setAnnots] = useState<Map<number, Annot[]>>(() => new Map());
  const annotsRef = useRef(annots);
  annotsRef.current = annots;
  const loadingAnnots = useRef(new Map<number, Promise<Annot[]>>());
  const [selected, setSelected] = useState<{ page: number; id: string } | null>(null);
  const [editing, setEditing] = useState<{ page: number; id: string; isNew: boolean } | null>(null);
  const [pagesLoaded, setPagesLoaded] = useState(0);
  const stylesRef = useRef(styles);
  stylesRef.current = styles;

  // Après un enregistrement, le document est relu : les rangs « #n » peuvent changer.
  const firstGen = useRef(true);
  useEffect(() => {
    if (firstGen.current) {
      firstGen.current = false;
      return;
    }
    loadingAnnots.current.clear();
    setAnnots(new Map());
    setSelected(null);
    setEditing(null);
    setPagesLoaded(0);
  }, [info.generation]);

  const loadAnnots = useCallback(
    (p: number): Promise<Annot[]> => {
      const have = annotsRef.current.get(p);
      if (have) return Promise.resolve(have);
      const inflight = loadingAnnots.current.get(p);
      if (inflight) return inflight;
      const job = engine
        .annotations(info.id, p)
        .then((r) => r.annots)
        .catch(() => [] as Annot[])
        .then((list) => {
          loadingAnnots.current.delete(p);
          setAnnots((m) => (m.has(p) ? m : new Map(m).set(p, list)));
          return list;
        });
      loadingAnnots.current.set(p, job);
      return job;
    },
    [engine, info.id],
  );

  // Panneau Commentaires : lecture de toutes les pages, par lots, sans bloquer le rendu.
  useEffect(() => {
    if (panel !== "comments" && panel !== "attachments") return;
    let cancelled = false;
    (async () => {
      for (let p = 0; p < info.pageCount; p++) {
        if (cancelled) return;
        if (!annotsRef.current.has(p)) await loadAnnots(p);
        if (p % 20 === 19 || p === info.pageCount - 1) setPagesLoaded(p + 1);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [panel, info.pageCount, info.generation, loadAnnots]);

  const apply = useCallback(
    (p: number, r: AnnotResult) => {
      annotsRef.current = new Map(annotsRef.current).set(p, r.annots);
      setAnnots(annotsRef.current);
      onAnnotated(p);
    },
    [onAnnotated],
  );

  /** Écritures en cours dans le document (une saisie est validée en quittant le champ). */
  const writing = useRef<Promise<unknown>>(Promise.resolve());
  const attempt = useCallback(
    async <T,>(f: () => Promise<T>, what: string): Promise<T | null> => {
      try {
        const job = f();
        writing.current = Promise.allSettled([writing.current, job]);
        return await job;
      } catch (e) {
        toast({ tone: "error", message: `${what} (${String(e)})` });
        return null;
      }
    },
    [toast],
  );

  const markupSelection = useCallback(
    async (kind: MarkupKind): Promise<number> => {
      if (!canAnnotate || !scroller.current) return 0;
      const byPage = selectionToPageRects(scroller.current);
      if (byPage.size === 0) return 0;
      const st = stylesRef.current[kind];
      let n = 0;
      for (const [p, rects] of byPage) {
        const r = await attempt(() => engine.addMarkup(info.id, p, kind, rects, st.color, st.opacity), t("Le commentaire n'a pas pu être ajouté"));
        if (r) {
          apply(p, r);
          n++;
        }
      }
      window.getSelection()?.removeAllRanges();
      return n;
    },
    [canAnnotate, attempt, engine, info.id, apply],
  );

  const createNote = useCallback(
    async (p: number, x: number, y: number, text = ""): Promise<string | null> => {
      const r = await attempt(() => engine.addNote(info.id, p, x, y, text, stylesRef.current.note.color), t("La note n'a pas pu être ajoutée"));
      if (!r?.id) return null;
      apply(p, r);
      setSelected({ page: p, id: r.id });
      setEditing({ page: p, id: r.id, isNew: true });
      onToolChange("select");
      return r.id;
    },
    [attempt, engine, info.id, apply, onToolChange],
  );

  /** Fichier joint : choisi après le clic sur la page, comme dans les autres lecteurs. */
  const joinFile = useCallback(
    async (p: number, x: number, y: number, path?: string): Promise<string | null> => {
      const chosen = path ?? (await engine.pickFiles("any"))[0];
      if (!chosen) return null;
      const r = await engine.addFile(info.id, p, x, y, chosen, stylesRef.current.file.color).catch((e) => {
        const m = String(e);
        toast({
          tone: "error",
          message: m.includes("too_big")
            ? t("Ce fichier dépasse 100 Mo : il ne peut pas être joint.")
            : m.includes("not_file")
              ? t("Un dossier ne peut pas être joint.")
              : t("Le fichier n'a pas pu être joint ({detail}).", { detail: m }),
        });
        return null;
      });
      if (!r?.id) return null;
      apply(p, r);
      setSelected({ page: p, id: r.id });
      onToolChange("select");
      return r.id;
    },
    [engine, info.id, apply, onToolChange, toast],
  );

  const createInk = useCallback(
    async (p: number, strokes: [number, number][][]): Promise<string | null> => {
      const st = stylesRef.current.ink;
      const r = await attempt(() => engine.addInk(info.id, p, strokes, st.color, st.opacity, st.width), t("Le dessin n'a pas pu être ajouté"));
      if (!r) return null;
      apply(p, r);
      return r.id;
    },
    [attempt, engine, info.id, apply],
  );

  const updateAnnot = useCallback(
    async (p: number, id: string, patch: AnnotPatch): Promise<boolean> => {
      const r = await attempt(() => engine.updateAnnot(info.id, p, id, patch), t("La modification a échoué"));
      if (r) apply(p, r);
      return !!r;
    },
    [attempt, engine, info.id, apply],
  );

  const formEdRef = useRef<ReturnType<typeof useFormEditor> | null>(null);
  const deleteAnnot = useCallback(
    async (p: number, id: string): Promise<boolean> => {
      const r = await attempt(() => engine.deleteAnnot(info.id, p, id), t("La suppression a échoué"));
      if (!r) return false;
      apply(p, r);
      // Le rang des champs suit celui des commentaires : à relire.
      loadingFields.current.delete(p);
      setFields((m) => {
        if (!m.has(p)) return m;
        const next = new Map(m);
        next.delete(p);
        return next;
      });
      formEdRef.current?.reset();
      setSelected((s) => (s && s.page === p && s.id === id ? null : s));
      setEditing((s) => (s && s.page === p && s.id === id ? null : s));
      return true;
    },
    [attempt, engine, info.id, apply],
  );

  const saveNote = useCallback(
    async (p: number, id: string, text: string) => {
      if (await updateAnnot(p, id, { contents: text })) setEditing(null);
    },
    [updateAnnot],
  );

  // Réglages du commentaire sélectionné : appliqués après une courte pause (curseurs).
  const pendingPatch = useRef<{ page: number; id: string; patch: AnnotPatch; timer: number } | null>(null);
  const patchSelected = useCallback(
    (patch: Partial<ToolStyle>) => {
      if (!selected) return;
      const prev = pendingPatch.current && pendingPatch.current.id === selected.id ? pendingPatch.current : null;
      if (prev) window.clearTimeout(prev.timer);
      const merged: AnnotPatch = { ...(prev?.patch ?? {}), ...patch };
      const job = { page: selected.page, id: selected.id, patch: merged, timer: 0 };
      job.timer = window.setTimeout(() => {
        pendingPatch.current = null;
        void updateAnnot(job.page, job.id, job.patch);
      }, 220);
      pendingPatch.current = job;
      // Aperçu immédiat dans la barre de propriétés.
      setAnnots((m) => {
        const list = m.get(selected.page);
        if (!list) return m;
        return new Map(m).set(
          selected.page,
          list.map((a) => (a.id === selected.id ? { ...a, ...(patch.color ? { color: patch.color } : {}), ...(patch.opacity !== undefined ? { opacity: patch.opacity } : {}), ...(patch.width !== undefined ? { width: patch.width } : {}) } : a)),
        );
      });
    },
    [selected, updateAnnot],
  );

  /** Texte d'un commentaire ; celui d'un texte posé ou d'une zone de texte est redessiné sur place. */
  const saveComment = useCallback(
    async (a: Annot, text: string) => {
      // Le texte d'une zone de texte se voit sur la page : vidé, il n'en reste rien.
      if (TEXT_KINDS.has(a.kind) && !text.trim()) return void deleteAnnot(a.page, a.id);
      await updateAnnot(a.page, a.id, { contents: text });
    },
    [updateAnnot, deleteAnnot],
  );

  const selectAnnot = useCallback(
    (a: Annot) => {
      setSelected({ page: a.page, id: a.id });
      setEditing(null);
      jump(a.page + 1, Math.max(0, a.rect[1] - 48));
    },
    [jump],
  );

  // Choisir un outil de création désélectionne le commentaire courant ; un outil de marquage
  // s'applique tout de suite au texte déjà sélectionné.
  useEffect(() => {
    if (tool !== "select") {
      setSelected(null);
      setEditing(null);
    }
    if (!isActive || !(isMarkupTool(tool) || tool === "redact")) return;
    const sel = window.getSelection();
    if (tool === "redact") {
      if (sel && !sel.isCollapsed && sel.anchorNode && scroller.current?.contains(sel.anchorNode)) markSelection();
      return;
    }
    if (sel && !sel.isCollapsed && sel.anchorNode && scroller.current?.contains(sel.anchorNode)) void markupSelection(tool);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tool]);

  // ------------------------------------------------------------ formulaires et signature
  const canFill = perms.fillForms && !protectedOn;
  protectedRef.current = protectedOn;
  const [fields, setFields] = useState<Map<number, Field[]>>(() => new Map());
  const fieldsRef = useRef(fields);
  fieldsRef.current = fields;
  /** Au moins un champ lu est à remplir (un document signé n'a souvent que sa signature). */
  const hasFillable = useMemo(() => [...fields.values()].some((l) => l.some((f) => !f.readOnly)), [fields]);
  const loadingFields = useRef(new Map<number, Promise<Field[]>>());
  const [highlightFields, setHighlightFields] = useState(true);
  const [formBannerClosed, setFormBannerClosed] = useState(false);
  /** Texte en cours de saisie : texte libre, ou zone de texte (et point désigné d'une légende). */
  const [textDraft, setTextDraft] = useState<{ page: number; x: number; y: number; box?: boolean; anchor?: [number, number] } | null>(null);
  const [boxFilled, setBoxFilled] = useState(true);
  const [markCross, setMarkCross] = useState(false);
  const [sigKind, setSigKind] = useState<SignatureKind>("signature");
  const [sigs, setSigs] = useState<Partial<Record<SignatureKind, SavedSignature | null>>>({});
  const [sigDialog, setSigDialog] = useState<{ kind: SignatureKind; then?: (s: SavedSignature) => void } | null>(null);

  useEffect(() => {
    loadingFields.current.clear();
    setFields(new Map());
  }, [info.generation]);

  const loadFields = useCallback(
    (p: number): Promise<Field[]> => {
      if (!info.hasForm) return Promise.resolve([]);
      const have = fieldsRef.current.get(p);
      if (have) return Promise.resolve(have);
      const inflight = loadingFields.current.get(p);
      if (inflight) return inflight;
      const job = engine
        .fields(info.id, p)
        .catch(() => [] as Field[])
        .then((list) => {
          loadingFields.current.delete(p);
          setFields((m) => (m.has(p) ? m : new Map(m).set(p, list)));
          return list;
        });
      loadingFields.current.set(p, job);
      return job;
    },
    [engine, info.id, info.hasForm],
  );

  const formScriptsRef = useRef(formScripts);
  formScriptsRef.current = formScripts;
  /** Codes-barres illisibles déjà signalés : pas à chaque lettre tapée. */
  const unreadTold = useRef(new Set<string>());
  const setField = useCallback(
    async (p: number, index: number, input: FieldInput): Promise<Field[] | null> => {
      const r = await attempt(() => engine.setField(info.id, p, index, input, formScriptsRef.current), t("La saisie n'a pas pu être enregistrée"));
      if (!r) return null;
      // Champs recalculés sur d'autres pages : relus au prochain affichage.
      const next = new Map(fieldsRef.current).set(p, r.fields);
      for (const q of r.outcome.changedPages) {
        if (q !== p) {
          next.delete(q);
          loadingFields.current.delete(q);
          onAnnotated(q);
        }
      }
      fieldsRef.current = next;
      setFields(next);
      onAnnotated(p);
      const why = r.outcome.rejected;
      if (why) toast({ tone: "error", message: rejectionMessage(why) });
      const mute = r.outcome.unread.find((u) => !unreadTold.current.has(`${u.problem} ${u.name}`));
      if (mute) {
        unreadTold.current.add(`${mute.problem} ${mute.name}`);
        toast({ tone: "info", message: barcodeMessage(mute) });
      }
      if (!why && r.outcome.alerts[0]) toast({ tone: "info", message: t("Message du formulaire : {message}", { message: r.outcome.alerts[0].slice(0, 300) }) });
      return r.fields;
    },
    [attempt, engine, info.id, onAnnotated, toast],
  );

  const addText = useCallback(
    async (p: number, x: number, y: number, text: string): Promise<string | null> => {
      const st = stylesRef.current.text;
      const r = await attempt(() => engine.addText(info.id, p, x, y, text, st.width, st.color), t("Le texte n'a pas pu être ajouté"));
      if (!r) return null;
      apply(p, r);
      return r.id;
    },
    [attempt, engine, info.id, apply],
  );

  const boxFilledRef = useRef(boxFilled);
  boxFilledRef.current = boxFilled;
  const addTextBox = useCallback(
    async (p: number, rect: Box, text: string, anchor: [number, number] | null): Promise<string | null> => {
      const st = stylesRef.current.text;
      const r = await attempt(() => engine.addTextBox(info.id, p, rect, text, st.width, st.color, boxFilledRef.current, anchor), t("La zone de texte n'a pas pu être ajoutée"));
      if (!r) return null;
      apply(p, r);
      return r.id;
    },
    [attempt, engine, info.id, apply],
  );

  // ------------------------------------------------------------ formes, tampons, réponses, statuts
  const [shapeKind, setShapeKind] = useState<ShapeKind>("square");
  const [shapeFill, setShapeFill] = useState(false);
  const shapeFillRef = useRef(shapeFill);
  shapeFillRef.current = shapeFill;
  const shapeKindRef = useRef(shapeKind);
  shapeKindRef.current = shapeKind;
  const [stampPreset, setStampPreset] = useState<StampPreset>("approved");
  /** Tampons personnalisés de l'utilisateur ; `myStamp` : celui qui est choisi, à la place d'un prédéfini. */
  const [myStamps, setMyStamps] = useState<CustomStamp[]>([]);
  const [myStampId, setMyStampId] = useState<string | null>(null);
  const [stampDialog, setStampDialog] = useState<{ stamp?: CustomStamp } | null>(null);
  const myStamp = myStamps.find((s) => s.id === myStampId) ?? null;
  const myStampRef = useRef(myStamp);
  myStampRef.current = myStamp;
  const [stampDated, setStampDated] = useState(true);
  const stampRef = useRef({ preset: stampPreset, dated: stampDated });
  stampRef.current = { preset: stampPreset, dated: stampDated };
  const authorRef = useRef(author);
  authorRef.current = author;

  const createShape = useCallback(
    async (p: number, points: [number, number][], kind = shapeKindRef.current, fill = shapeFillRef.current): Promise<string | null> => {
      const st = stylesRef.current.shape;
      const filled = fill && (kind === "square" || kind === "circle") ? tint(st.color) : null;
      const r = await attempt(() => engine.addShape(info.id, p, kind, points, st.color, st.opacity, st.width, filled), t("La forme n'a pas pu être ajoutée"));
      if (!r) return null;
      apply(p, r);
      return r.id;
    },
    [attempt, engine, info.id, apply],
  );
  const placeStamp = useCallback(
    async (p: number, x: number, y: number, preset = stampRef.current.preset, dated = stampRef.current.dated): Promise<string | null> => {
      const when = new Date().toLocaleDateString(locale(), { day: "numeric", month: "long", year: "numeric" });
      const subtitle = dated ? `${authorRef.current} · ${when}` : null;
      const r = await attempt(() => engine.addStamp(info.id, p, x, y, preset, t(STAMP_LABELS[preset]), subtitle), t("Le tampon n'a pas pu être posé"));
      if (!r) return null;
      apply(p, r);
      return r.id;
    },
    [attempt, engine, info.id, apply],
  );
  /** Pose le tampon personnalisé choisi, ses champs (nom, date…) remplis. */
  const placeMyStamp = useCallback(
    async (p: number, x: number, y: number, s: CustomStamp): Promise<string | null> => {
      const now = new Date();
      const fill = (v: string) => fillStamp(v, authorRef.current, info.name, now);
      const r = await attempt(() => engine.addCustomStamp(info.id, p, x, y, s.id, fill(s.text), fill(s.details)), t("Le tampon n'a pas pu être posé"));
      if (!r) return null;
      apply(p, r);
      return r.id;
    },
    [attempt, engine, info.id, info.name, apply],
  );
  const loadMyStamps = useCallback(async () => {
    setMyStamps(await engine.customStamps().catch(() => []));
  }, [engine]);
  // Relus à chaque prise de l'outil : un autre onglet a pu les changer.
  useEffect(() => {
    if (isActive && tool === "stamp") void loadMyStamps();
  }, [isActive, tool, loadMyStamps]);
  const deleteMyStamp = async (s: CustomStamp) => {
    try {
      await engine.deleteCustomStamp(s.id);
      setMyStampId(null);
      await loadMyStamps();
      toast({
        tone: "info",
        message: t("Tampon « {name} » supprimé.", { name: fillStamp(s.text, author, info.name) }),
        action: { label: t("Annuler"), onAction: () => void engine.saveCustomStamp(s).then(loadMyStamps).then(() => setMyStampId(s.id)) },
      });
    } catch (e) {
      toast({ tone: "error", message: t("Le tampon n'a pas pu être supprimé ({detail}).", { detail: String(e) }) });
    }
  };
  const replyTo = useCallback(
    async (p: number, parent: string, text: string): Promise<string | null> => {
      const r = await attempt(() => engine.addReply(info.id, p, parent, text), t("La réponse n'a pas pu être ajoutée"));
      if (!r) return null;
      apply(p, r);
      return r.id;
    },
    [attempt, engine, info.id, apply],
  );
  const setStatus = useCallback(
    async (p: number, id: string, status: ReviewStatus | "" | null, marked: boolean | null): Promise<boolean> => {
      const r = await attempt(() => engine.setStatus(info.id, p, id, status, marked), t("Le statut n'a pas pu être modifié"));
      if (r) apply(p, r);
      return !!r;
    },
    [attempt, engine, info.id, apply],
  );

  const react = useCallback(
    async (p: number, parent: string, reaction: Reaction): Promise<boolean> => {
      const r = await attempt(() => engine.react(info.id, p, parent, reaction), t("La réaction n'a pas pu être enregistrée"));
      if (r) apply(p, r);
      return !!r;
    },
    [attempt, engine, info.id, apply],
  );

  const markCrossRef = useRef(markCross);
  markCrossRef.current = markCross;
  const addMark = useCallback(
    async (p: number, x: number, y: number): Promise<string | null> => {
      const st = stylesRef.current.check;
      // La coche est centrée sur le clic.
      const r = await attempt(() => engine.addMark(info.id, p, Math.max(0, x - st.width / 2), Math.max(0, y - st.width / 2), st.width, markCrossRef.current, st.color), t("La coche n'a pas pu être ajoutée"));
      if (!r) return null;
      apply(p, r);
      return r.id;
    },
    [attempt, engine, info.id, apply],
  );

  const getSignature = useCallback(
    async (kind: SignatureKind): Promise<SavedSignature | null> => {
      if (sigs[kind] !== undefined) return sigs[kind] ?? null;
      const s = await engine.signature(kind).catch(() => null);
      setSigs((m) => ({ ...m, [kind]: s }));
      return s;
    },
    [engine, sigs],
  );
  useEffect(() => {
    if (tool === "sign") {
      void getSignature("signature");
      void getSignature("initials");
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tool]);

  const saveSignature = useCallback(
    async (kind: SignatureKind, data: string, method: SavedSignature["method"] = "image", font: string | null = null) => {
      await engine.setSignature(kind, method, data, font);
      const s = await engine.signature(kind);
      setSigs((m) => ({ ...m, [kind]: s }));
    },
    [engine],
  );

  /** Taille de la signature posée : largeur fixe (signature 150 pt, initiales 60 pt), hauteur selon
   *  l'image ; ou ajustée à un champ de signature. */
  const signatureSize = async (s: SavedSignature, kind: SignatureKind, fit?: [number, number]): Promise<[number, number]> => {
    const img = new Image();
    img.src = s.data;
    await img.decode().catch(() => undefined);
    const ratio = img.naturalWidth > 0 ? img.naturalHeight / img.naturalWidth : 0.35;
    if (fit) {
      const [fw, fh] = fit;
      const w = Math.min(fw, fh / ratio);
      return [w, w * ratio];
    }
    const w = kind === "initials" ? 60 : 150;
    return [w, w * ratio];
  };

  const placeSignature = useCallback(
    async (p: number, x: number, y: number, kind: SignatureKind, fit?: Field): Promise<string | null> => {
      const s = await getSignature(kind);
      if (!s) return null;
      const [w, h] = await signatureSize(s, kind, fit ? [fit.rect[2], fit.rect[3]] : undefined);
      const [pw, ph] = info.pages[p] ?? [612, 792];
      const rect: Box = fit
        ? [fit.rect[0] + (fit.rect[2] - w) / 2, fit.rect[1] + (fit.rect[3] - h) / 2, w, h]
        : [Math.min(Math.max(0, x - w / 2), pw - w), Math.min(Math.max(0, y - h / 2), ph - h), w, h];
      const r = await attempt(() => engine.addSignature(info.id, p, rect, kind), t("La signature n'a pas pu être posée"));
      if (!r) return null;
      apply(p, r);
      return r.id;
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [getSignature, info.pages, attempt, engine, info.id, apply],
  );

  /** Signer avec un certificat : cadre choisi, en attente dans la boîte. */
  const [certPlace, setCertPlace] = useState<SignPlace | null>(null);
  const certSignAt = useCallback(
    (p: number, rect: Box, field?: Field) => {
      void getSignature("signature");
      setCertPlace({ page: p, rect, field: field && { index: field.index, label: field.label } });
    },
    [getSignature],
  );
  /** Sans la souris : premier champ de signature vide de la page, sinon en bas à droite. */
  const certSignPage = async (p: number) => {
    const free = (await loadFields(p)).find((f) => f.kind === "signature" && !f.readOnly);
    if (free) return certSignAt(p, free.rect, free);
    const [pw, ph] = info.pages[p] ?? [612, 792];
    const [w, h] = [Math.min(SIGN_SIZE[0], pw), Math.min(SIGN_SIZE[1], ph)];
    certSignAt(p, [Math.max(0, pw - w - 36), Math.max(0, ph - h - 36), w, h]);
  };

  /** Signer : avec la signature mémorisée, ou après l'avoir créée. */
  const signAt = useCallback(
    async (p: number, x: number, y: number, kind: SignatureKind, fit?: Field) => {
      const s = await getSignature(kind);
      if (s) return void placeSignature(p, x, y, kind, fit);
      setSigDialog({ kind, then: () => void placeSignature(p, x, y, kind, fit) });
    },
    [getSignature, placeSignature],
  );

  // ------------------------------------------------------------ orthographe
  const [spelling, setSpelling] = useState(false);
  const canSpell = canAnnotate || canFill;
  const openSpelling = useCallback(() => {
    // La saisie en cours est validée d'abord : elle fait partie des textes à vérifier.
    (document.activeElement as HTMLElement | null)?.blur();
    setSpelling(true);
  }, []);
  const unread = useUnread(engine, annots, author, info.generation);
  // Choisi, dans la liste ou sur la page, un commentaire est lu, avec ses réponses.
  const chosen = selected && `${selected.page}:${selected.id}`;
  useEffect(() => {
    if (!selected) return;
    const list = annotsRef.current.get(selected.page) ?? [];
    unread.mark(list.filter((a) => a.id === selected.id || a.replyTo === selected.id), true);
    // Seulement au moment du choix : on peut ensuite le remettre en « non lu ».
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chosen]);
  const anyUnread = useMemo(() => [...annots.values()].some((list) => list.some(unread.has)), [annots, unread]);
  /** Commentaires et champs que l'utilisateur peut corriger, page par page. */
  const spellItems = async (alive: () => boolean): Promise<SpellItem[]> => {
    await writing.current;
    await new Promise((r) => window.setTimeout(r));
    const items: SpellItem[] = [];
    const names = new Set<string>();
    for (let p = 0; p < info.pageCount && alive(); p++) {
      if (canAnnotate) {
        for (const a of await loadAnnots(p)) {
          if (a.locked || a.reaction || !a.contents.trim() || UNSPELLED.has(a.kind)) continue;
          const kind = a.replyTo ? t("Réponse") : t(KIND_LABELS[a.kind]);
          items.push({
            text: a.contents,
            place: t("{kind}, page {page}", { kind, page: p + 1 }),
            write: (text) => updateAnnot(p, a.id, { contents: text }),
          });
        }
      }
      if (canFill) {
        for (const f of await loadFields(p)) {
          // Un champ répété sur plusieurs pages n'a qu'une valeur.
          if (f.kind !== "text" || f.readOnly || f.password || f.comb || !f.value.trim() || names.has(f.name)) continue;
          if (f.name) names.add(f.name);
          items.push({
            text: f.value,
            place: t("Champ « {name} », page {page}", { name: f.label || f.name, page: p + 1 }),
            // Le formulaire peut refuser ou raccourcir le texte.
            write: async (text) => (await setField(p, f.index, { kind: "text", value: text }))?.find((x) => x.index === f.index)?.value === text,
          });
        }
      }
    }
    return items;
  };

  // ------------------------------------------------------------ texte écrit dans la page
  // Vrai texte dans le contenu (pas un commentaire) : poser, modifier, déplacer, supprimer.
  const canEditContent = perms.modify && !protectedOn;
  const [ptStyle, setPtStyle] = useState<TextStyle>({ family: "sans", bold: false, italic: false, size: 12, color: [0, 0, 0] });
  const [pageTexts, setPageTexts] = useState<Map<number, TextBlock[]>>(() => new Map());
  const [ptSelected, setPtSelected] = useState<{ page: number; id: string } | null>(null);
  const [ptDraft, setPtDraft] = useState<{ page: number; id: string | null; x: number; y: number; text: string } | null>(null);
  useEffect(() => {
    setPageTexts(new Map());
    setPtSelected(null);
    setPtDraft(null);
  }, [info.generation]);
  useEffect(() => {
    if (tool !== "pagetext") {
      setPtSelected(null);
      setPtDraft(null);
    }
  }, [tool]);
  const loadPageTexts = useCallback(
    async (p: number) => {
      const r = await engine.pageText(info.id, p, { kind: "list" }).catch(() => null);
      if (r) setPageTexts((m) => new Map(m).set(p, r.blocks));
    },
    [engine, info.id],
  );
  // État le plus récent (mis à jour tout de suite, avant la réponse du moteur) et écritures en
  // file : des actions rapprochées (flèche maintenue, gras puis déplacement) partent toujours du
  // dernier état voulu et ne s'écrasent pas.
  const pageTextsRef = useRef(pageTexts);
  pageTextsRef.current = pageTexts;
  const ptSelRef = useRef(ptSelected);
  ptSelRef.current = ptSelected;
  const ptQueue = useRef<Promise<void>>(Promise.resolve());
  const setTexts = (p: number, blocks: TextBlock[]) => {
    const m = new Map(pageTextsRef.current).set(p, blocks);
    pageTextsRef.current = m;
    setPageTexts(m);
  };
  const selectBlock = (sel: { page: number; id: string } | null) => {
    ptSelRef.current = sel;
    setPtSelected(sel);
  };
  const latest = (page: number, id: string) => pageTextsRef.current.get(page)?.find((b) => b.id === id);
  const writePageText = useCallback(
    (p: number, id: string | null, x: number, y: number, text: string, style: TextStyle) => {
      const [pw, ph] = info.pages[p] ?? [612, 792];
      const cx = Math.min(Math.max(0, x), pw - 4);
      const cy = Math.min(Math.max(0, y), ph - 4);
      if (id) {
        const list = pageTextsRef.current.get(p) ?? [];
        setTexts(p, list.map((b) => (b.id === id ? { ...b, x: cx, y: cy, text, style, rect: [b.rect[0] + (cx - b.x), b.rect[1] + (cy - b.y), b.rect[2], b.rect[3]] } : b)));
      }
      ptQueue.current = ptQueue.current.then(async () => {
        const r = await attempt(() => engine.pageText(info.id, p, { kind: "set", id, x: cx, y: cy, text, style }), t("Le texte n'a pas pu être écrit dans la page"));
        if (!r) return;
        setTexts(p, r.blocks);
        selectBlock(r.id ? { page: p, id: r.id } : null);
        onAnnotated(p);
      });
      return ptQueue.current;
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [attempt, engine, info.id, info.pages, onAnnotated],
  );
  const removePageText = useCallback(
    (p: number, id: string) => {
      selectBlock(null);
      ptQueue.current = ptQueue.current.then(async () => {
        const r = await attempt(() => engine.pageText(info.id, p, { kind: "delete", id }), t("Le texte n'a pas pu être supprimé"));
        if (!r) return;
        setTexts(p, r.blocks);
        onAnnotated(p);
      });
      return ptQueue.current;
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [attempt, engine, info.id, onAnnotated],
  );
  const ptBlock = ptSelected ? pageTexts.get(ptSelected.page)?.find((b) => b.id === ptSelected.id) : undefined;
  const pressBlock = (b: TextBlock) => {
    const cur = latest(b.page, b.id) ?? b;
    selectBlock({ page: cur.page, id: cur.id });
    setPtStyle(cur.style);
    setPtDraft(null);
  };
  const editBlock = (b: TextBlock) => {
    const cur = latest(b.page, b.id) ?? b;
    selectBlock({ page: cur.page, id: cur.id });
    setPtStyle(cur.style);
    setPtDraft({ page: cur.page, id: cur.id, x: cur.x, y: cur.y, text: cur.text });
  };
  const moveBlock = (b: TextBlock, dx: number, dy: number) => {
    const cur = latest(b.page, b.id) ?? b;
    void writePageText(cur.page, cur.id, cur.x + dx, cur.y + dy, cur.text, cur.style);
  };
  const changePtStyle = (patch: Partial<TextStyle>) => {
    const next = { ...ptStyle, ...patch };
    setPtStyle(next);
    // Bloc choisi (pas en cours de saisie) : le style s'applique tout de suite.
    const sel = ptSelRef.current;
    const cur = sel && latest(sel.page, sel.id);
    if (cur && !ptDraft) void writePageText(cur.page, cur.id, cur.x, cur.y, cur.text, next);
  };
  const selectedBlockNow = () => {
    const sel = ptSelRef.current;
    return sel ? latest(sel.page, sel.id) : undefined;
  };
  const ptKeys = useRef({ selectedBlockNow, ptDraft, editBlock, moveBlock, removePageText, selectBlock });
  ptKeys.current = { selectedBlockNow, ptDraft, editBlock, moveBlock, removePageText, selectBlock };

  // ------------------------------------------------------------ texte existant (modifier)
  const [editLines, setEditLines] = useState<Map<number, TextEditResult>>(() => new Map());
  const [lineDraft, setLineDraft] = useState<TextLine | null>(null);
  /** Texte déjà saisi, rendu à la zone de saisie quand la modification est refusée. */
  const [typed, setTyped] = useState<string | null>(null);
  /** Un clic prend tout le paragraphe (remis en page), ou une seule ligne. */
  const [wholeText, setWholeText] = useState(true);
  /** Le décalage de ce qui suit n'est signalé qu'une fois par document. */
  const pushTold = useRef(false);
  const canReflow = ![...editLines.values()].some((r) => !r.paragraphs);
  const [textUndo, setTextUndo] = useState(false);
  /** Annulations en cours : rien à cliquer avant la page à jour, la saisie commencée serait perdue. */
  const [undoing, setUndoing] = useState(0);
  // Avant l'affichage : aucun cadre de l'ancienne page ne reste cliquable.
  useLayoutEffect(() => {
    setEditLines(new Map());
    setLineDraft(null);
  }, [info.generation]);
  useEffect(() => {
    if (tool !== "edittext") setLineDraft(null);
  }, [tool]);
  /** Coin et largeur de la ligne ouverte, dans la page où son texte est droit. */
  const lineBox = lineDraft && rotateBox(lineDraft.rect, ...(info.pages[lineDraft.page] ?? ([612, 792] as [number, number])), ((lineDraft.turn ?? 0) * 90) as Rotation);
  const startLine = useCallback((l: TextLine) => {
    setTyped(null);
    setLineDraft(l);
  }, []);
  const loadEditLines = useCallback(
    async (p: number) => {
      const r = await engine.textEdit(info.id, p, { kind: "list" }).catch(() => null);
      if (r) setEditLines((m) => new Map(m).set(p, r));
    },
    [engine, info.id],
  );
  const commitLine = useCallback(
    async (l: TextLine, text: string) => {
      if (text === l.text) return;
      try {
        const r = await engine.textEdit(info.id, l.page, { kind: "edit", objects: l.objects, expected: l.text, text, whole: !!l.layout });
        setEditLines((m) => new Map(m).set(l.page, r));
        setTextUndo(r.canUndo);
        onAnnotated(l.page);
        if (!r.keptFont) toast({ tone: "info", message: t("La police d'origine ne contient pas certains de ces caractères : une police proche a été utilisée.") });
        if (r.pushed && !pushTold.current) {
          pushTold.current = true;
          toast({ tone: "info", message: t("Ce qui suit le paragraphe est descendu pour lui laisser la place.") });
        }
        if (r.covers) toast({ tone: "info", message: t("Le paragraphe est plus long qu'avant : il touche ce qui le suit. « Annuler » revient en arrière.") });
      } catch (e) {
        const m = String(e);
        if (m.includes("no_room")) {
          toast({ tone: "error", message: t("Rien n'a été modifié : le texte dépasserait le bas de la page. Raccourcissez-le.") });
          setTyped(text);
          setLineDraft(l);
          return;
        }
        toast({ tone: "error", message: m.includes("stale") ? t("La page a changé entre-temps : cliquez de nouveau sur le texte.") : m.includes("page_fragile") ? t("Rien n'a été modifié : dans un document très gros, changer ce texte abîmerait d'autres éléments de la page (dégradés, images).") : t("Le texte n'a pas pu être modifié ({detail}).", { detail: m }) });
        void loadEditLines(l.page);
      }
    },
    [engine, info.id, onAnnotated, toast, loadEditLines],
  );
  const undoTextEdit = useCallback(async () => {
    setUndoing((n) => n + 1);
    try {
      const r = await engine.pages(info.id, { kind: "undo" });
      onPagesChanged(r.info);
      setTextUndo(r.canUndo);
      setPageHistory({ canUndo: r.canUndo, canRedo: r.canRedo });
    } catch {
      setTextUndo(false);
    } finally {
      setUndoing((n) => n - 1);
    }
  }, [engine, info.id, onPagesChanged]);
  const undoTextRef = useRef(undoTextEdit);
  const editsRef = useRef(doc.edits);
  editsRef.current = doc.edits;
  /** Bouton « Annuler » d'une notification : elle peut rester affichée pendant d'autres modifications,
   *  il ne doit alors pas annuler la plus récente à la place de la sienne. */
  const undoAction = useCallback(
    (canUndo: boolean) => {
      if (!canUndo) return undefined;
      let at: number | null = null;
      // Le nombre de modifications tient compte de celle-ci une fois l'écran à jour.
      window.setTimeout(() => (at = editsRef.current), 250);
      return {
        label: t("Annuler"),
        onAction: () => {
          if (at === null || at === editsRef.current) void undoTextRef.current();
          else toast({ tone: "info", message: t("Le document a encore été modifié depuis. Pour revenir en arrière étape par étape, ouvrez Organiser les pages et utilisez Annuler.") });
        },
      };
    },
    [toast],
  );
  const editDocument = useCallback(
    async (op: DocOp) => {
      const r = await engine.editDocument(info.id, op);
      onPagesChanged(r.info);
      setPageHistory({ canUndo: r.canUndo, canRedo: r.canRedo });
      setTextUndo(r.canUndo);
      if (op.kind === "describe")
        toast({
          tone: "success",
          message: t("Propriétés modifiées. Enregistrez le document pour les garder."),
          action: undoAction(r.canUndo),
        });
    },
    [engine, info.id, onPagesChanged, toast, undoAction],
  );

  // ------------------------------------------------------------ images de la page
  const [pageImages, setPageImagesState] = useState<Map<number, PageImage[]>>(() => new Map());
  const [imgSel, setImgSelState] = useState<{ page: number; index: number } | null>(null);
  const [imgBusy, setImgBusy] = useState(0);
  // État le plus récent, tenu à jour sans attendre un rendu : les actions rapprochées partent
  // toujours du dernier cadre voulu, et le moteur les reçoit une par une.
  const imagesRef = useRef(pageImages);
  const imgSelRef = useRef(imgSel);
  /** Génération dont viennent la liste et la sélection (celle rendue par la dernière modification). */
  const imgGen = useRef(info.generation);
  const imgQueue = useRef<Promise<void>>(Promise.resolve());
  const nudge = useRef<{ timer: number; page: number; index: number } | null>(null);
  const setPageImages = (m: Map<number, PageImage[]>) => {
    imagesRef.current = m;
    setPageImagesState(m);
  };
  const setImgSel = (s: { page: number; index: number } | null) => {
    imgSelRef.current = s;
    setImgSelState(s);
  };
  // Le document a changé autrement (annuler, pages, texte…) : liste et sélection à relire.
  useEffect(() => {
    if (imgGen.current === info.generation) return;
    imgGen.current = info.generation;
    setPageImages(new Map());
    setImgSel(null);
  }, [info.generation]);
  const loadPageImages = useCallback(
    async (p: number) => {
      const gen = imgGen.current;
      const r = await engine.pageImages(info.id, p, null).catch(() => null);
      if (r && gen === imgGen.current && !imagesRef.current.has(p)) setPageImages(new Map(imagesRef.current).set(p, r.images));
    },
    [engine, info.id],
  );
  /** Met une modification en file ; `make` est appelée à son tour, avec l'état d'alors. */
  const runImage = useCallback(
    (make: () => { page: number; op: ImageOp } | null, message: string | null) => {
      setImgBusy((n) => n + 1);
      imgQueue.current = imgQueue.current.then(async () => {
        const job = make();
        try {
          if (!job) return;
          const r = await engine.pageImages(info.id, job.page, job.op);
          if (r.info) {
            imgGen.current = r.info.generation;
            onPagesChanged(r.info);
          }
          setPageImages(new Map([[job.page, r.images]]));
          setImgSel(r.selected === null ? null : { page: job.page, index: r.selected });
          setPageHistory({ canUndo: r.canUndo, canRedo: r.canRedo });
          setTextUndo(r.canUndo);
          if (message) toast({ tone: "success", message, action: undoAction(r.canUndo) });
        } catch (e) {
          const m = String(e);
          toast({
            tone: "error",
            message: m.includes("bad_image")
              ? t("Ce fichier n'est pas une image lisible (PNG, JPEG, WebP, BMP, GIF ou TIFF).")
              : m.includes("image_too_big")
                ? t("Cette image est trop grande (100 millions de pixels ou 256 Mo au plus).")
                : m.includes("encrypted")
                  ? t("Ce document est protégé par un mot de passe : retirez d'abord la protection (Protéger), modifiez les images, puis protégez-le de nouveau.")
                  : m.includes("modify_forbidden")
                    ? t("L'auteur de ce document interdit d'en modifier le contenu.")
                    : m.includes("stale") || m.includes("not_found")
                      ? t("Cette image n'a pas été retrouvée dans la page : choisissez-la de nouveau.")
                      : t("L'image n'a pas pu être modifiée : {detail}", { detail: m }),
          });
          // Le cadre affiché peut être en avance sur le document : relu.
          setPageImages(new Map());
          setImgSel(null);
        } finally {
          setImgBusy((n) => n - 1);
        }
      });
      return imgQueue.current;
    },
    [engine, info.id, onPagesChanged, toast, undoAction],
  );
  const imageAt = (page: number, index: number) => imagesRef.current.get(page)?.[index];
  const keyOf = ({ group, matrix, nth }: PageImage): ImageKey => ({ group, matrix, nth });
  /** Montre tout de suite le nouveau cadre, avant la réponse du moteur. */
  const showImageRect = (page: number, index: number, rect: Box) => {
    const list = imagesRef.current.get(page);
    if (list) setPageImages(new Map(imagesRef.current).set(page, list.map((im, i) => (i === index ? { ...im, rect } : im))));
  };
  const placeImage = (page: number, index: number, rect: Box) => {
    showImageRect(page, index, rect);
    const first = imageAt(page, index);
    setImgSel({ page, index });
    void runImage(() => {
      // Une modification passée avant celle-ci a pu changer la liste : l'image choisie fait foi.
      const sel = imgSelRef.current;
      const img = (sel && sel.page === page ? imageAt(page, sel.index) : undefined) ?? first;
      return img ? { page, op: { kind: "place", image: keyOf(img), rect } } : null;
    }, null);
  };
  /** Les flèches répétées ne font qu'une modification, une fois la touche relâchée. */
  const flushNudge = () => {
    const n = nudge.current;
    if (!n) return;
    nudge.current = null;
    window.clearTimeout(n.timer);
    const img = imageAt(n.page, n.index);
    if (img) placeImage(n.page, n.index, img.rect);
  };
  const nudgeImage = (dx: number, dy: number) => {
    const sel = imgSelRef.current;
    const img = sel && imageAt(sel.page, sel.index);
    if (!sel || !img) return;
    if (nudge.current) window.clearTimeout(nudge.current.timer);
    showImageRect(sel.page, sel.index, [img.rect[0] + dx, img.rect[1] + dy, img.rect[2], img.rect[3]]);
    nudge.current = { page: sel.page, index: sel.index, timer: window.setTimeout(() => flushRef.current(), 350) };
  };
  const flushRef = useRef(flushNudge);
  flushRef.current = flushNudge;
  const selectImage = (page: number, index: number | null) => {
    flushNudge();
    setImgSel(index === null ? null : { page, index });
  };
  /** Modification de l'image choisie. */
  const editImage = (op: (image: ImageKey) => ImageOp, message: string | null) => {
    flushNudge();
    return runImage(() => {
      const sel = imgSelRef.current;
      const img = sel && imageAt(sel.page, sel.index);
      return sel && img ? { page: sel.page, op: op(keyOf(img)) } : null;
    }, message);
  };
  const rotateImage = () => void editImage((image) => ({ kind: "rotate", image, quarters: 1 }), null);
  const deleteImage = () => void editImage((image) => ({ kind: "delete", image }), t("Image supprimée."));
  const replaceImage = (path: string) => editImage((image) => ({ kind: "replace", image, path }), t("Image remplacée."));
  /** Centre de ce qui est visible de la page, en points de la page non tournée. */
  const visibleCenter = (p: number): [number, number] => {
    const [pw, ph] = info.pages[p] ?? [612, 792];
    const el = scroller.current;
    const box = el?.querySelector(`[data-page-index="${p}"]`)?.getBoundingClientRect();
    let at: [number, number] = [pw / 2, ph / 2];
    if (el && box && box.width > 0) {
      const v = el.getBoundingClientRect();
      const mid = (a0: number, a1: number, b0: number, b1: number) => (Math.max(a0, b0) + Math.min(a1, b1)) / 2 - a0;
      const s = box.width / (rotation === 90 || rotation === 270 ? ph : pw);
      at = unrotatePoint(mid(box.left, box.right, v.left, v.right) / s, mid(box.top, box.bottom, v.top, v.bottom) / s, pw, ph, rotation);
    }
    return at;
  };
  /** Ajoute des images au centre de ce qui est visible de la page courante. */
  const addImages = async (paths: string[]) => {
    flushNudge();
    const p = pageRef.current - 1;
    const at = visibleCenter(p);
    // Les flèches doivent déplacer l'image, pas parcourir la barre d'outils.
    scroller.current?.focus({ preventScroll: true });
    for (const [i, path] of paths.entries()) await runImage(() => ({ page: p, op: { kind: "add", path, x: at[0] + i * 12, y: at[1] + i * 12 } }), i === paths.length - 1 ? (paths.length === 1 ? t("Image ajoutée. Glissez-la pour la déplacer, tirez un coin pour l'agrandir.") : t("{count} images ajoutées.", { count: paths.length })) : null);
  };
  /** Annule la dernière modification, y compris un déplacement au clavier pas encore écrit. */
  const undoImage = async () => {
    flushNudge();
    await imgQueue.current;
    await undoTextRef.current();
  };
  const pickAndAdd = async () => {
    const files = await engine.pickFiles("images");
    if (files.length) await addImages(files);
  };
  const pickAndReplace = async () => {
    const [file] = await engine.pickFiles("images");
    if (file) await replaceImage(file);
  };
  useEffect(() => {
    if (tool === "image") return;
    flushRef.current();
    setImgSel(null);
  }, [tool]);
  const selectedImage = imgSel ? pageImages.get(imgSel.page)?.[imgSel.index] : undefined;
  const imgActions = useRef({ addImages, replaceImage, nudgeImage, deleteImage, selectImage, undoImage });
  imgActions.current = { addImages, replaceImage, nudgeImage, deleteImage, selectImage, undoImage };

  // ------------------------------------------------------------ champs de formulaire
  const formEd = useFormEditor({
    engine,
    info,
    active: tool === "form",
    rotation,
    notify: (tone, message, undoable) => toast({ tone, message, action: undoAction(undoable) }),
    onChanged: onPagesChanged,
    onHistory: (canUndo, canRedo) => {
      setPageHistory({ canUndo, canRedo });
      setTextUndo(canUndo);
    },
    undo: () => undoTextRef.current(),
    goTo: (p) => goTo(p + 1),
  });
  formEdRef.current = formEd;
  const loadFormFields = formEd.load;
  const addFieldCentered = (kind: FormFieldKind) => {
    const p = pageRef.current - 1;
    const [x, y] = visibleCenter(p);
    const [w, h] = FORM_KINDS.find((f) => f.id === kind)!.size;
    scroller.current?.focus({ preventScroll: true });
    void formEd.create(p, kind, [x - w / 2, y - h / 2, w, h]);
  };

  // ------------------------------------------------------------ exporter en texte
  const exportText = useCallback(async () => {
    const path = await engine.pickTextPath(info.path.replace(/\.pdf$/i, "") + ".txt");
    if (!path) return;
    try {
      const r = await engine.exportText(info.id, [], path);
      const name = r.path.split(/[\\/]/).pop() ?? r.path;
      toast({ tone: r.chars > info.pageCount * 2 ? "success" : "info", message: r.chars > info.pageCount * 2 ? t("Texte exporté dans « {name} ».", { name }) : t("Texte exporté dans « {name} », mais le document n'en contient presque pas (numérisé ? essayez « Reconnaître le texte »).", { name }) });
    } catch (e) {
      const m = String(e);
      toast({
        tone: "error",
        message: m.includes("copy_forbidden") ? t("L'auteur de ce document a désactivé la copie du texte.") : m.includes("file_locked") ? t("Le fichier est ouvert dans un autre programme.") : t("Le texte n'a pas pu être exporté : {detail}", { detail: m }),
      });
    }
  }, [engine, info.id, info.path, info.pageCount, toast]);

  // ------------------------------------------------------------ liens
  /** Lien en cours de création (rectangle tracé) ou de modification (lien existant). */
  const [linkDraft, setLinkDraft] = useState<{ page: number; rect: Box; existing?: LinkAction } | null>(null);
  const [linkBusy, setLinkBusy] = useState(false);
  const [linkError, setLinkError] = useState<string | null>(null);
  const editLink = useCallback(
    async (target: LinkTarget | null) => {
      if (!linkDraft) return;
      const d = linkDraft;
      setLinkBusy(true);
      setLinkError(null);
      try {
        const op = target === null ? ({ kind: "delete", page: d.page, rect: d.rect } as const) : d.existing ? ({ kind: "update", page: d.page, rect: d.rect, target } as const) : ({ kind: "add", page: d.page, rect: d.rect, target } as const);
        const r = await engine.editLink(info.id, op);
        onPagesChanged(r.info);
        setPageHistory({ canUndo: r.canUndo, canRedo: r.canRedo });
        setTextUndo(r.canUndo);
        setLinkDraft(null);
        toast({
          tone: "success",
          message: target === null ? t("Lien supprimé.") : d.existing ? t("Lien modifié.") : t("Lien créé."),
          action: undoAction(r.canUndo),
        });
      } catch (e) {
        const m = String(e);
        if (m.includes("bad_uri")) {
          setLinkError(t("Adresse non valide : saisissez une adresse web (www.exemple.fr) ou e-mail."));
        } else {
          setLinkDraft(null);
          toast({
            tone: "error",
            message: m.includes("encrypted")
              ? t("Ce document est protégé par un mot de passe : retirez d'abord la protection (Protéger), modifiez les liens, puis protégez-le de nouveau.")
              : m.includes("modify_forbidden")
                ? t("L'auteur de ce document interdit d'en modifier le contenu.")
                : m.includes("link_not_found")
                  ? t("Ce lien n'a pas été retrouvé dans le document.")
                  : t("Le lien n'a pas pu être enregistré : {detail}", { detail: m }),
          });
        }
      } finally {
        setLinkBusy(false);
      }
    },
    [engine, info.id, linkDraft, onPagesChanged, toast, undoAction],
  );

  // ------------------------------------------------------------ caviarder
  /** Zones marquées par page (points PDF depuis le bas), pas encore appliquées. */
  const [redactMarks, setRedactMarks] = useState<Map<number, PdfRect[]>>(() => new Map());
  const [redactArea, setRedactArea] = useState(false);
  const [redactSearch, setRedactSearch] = useState(false);
  const [redactConfirm, setRedactConfirm] = useState(false);
  const [redactBusy, setRedactBusy] = useState(false);
  const markCount = useMemo(() => [...redactMarks.values()].reduce((n, l) => n + l.length, 0), [redactMarks]);
  // Pages déplacées, ajoutées ou retirées : les marques ne correspondent plus.
  useEffect(() => setRedactMarks(new Map()), [info.id, info.pageCount, organizing]);
  const addMarks = useCallback((m: Map<number, PdfRect[]>) => {
    setRedactMarks((prev) => {
      const next = new Map(prev);
      m.forEach((rs, p) => next.set(p, [...(next.get(p) ?? []), ...rs]));
      return next;
    });
  }, []);
  const markSelection = useCallback(() => {
    if (!canEditContent || !scroller.current) return;
    const byPage = selectionToPageRects(scroller.current);
    if (byPage.size === 0) return;
    addMarks(byPage);
    window.getSelection()?.removeAllRanges();
  }, [canEditContent, addMarks]);
  const applyRedaction = useCallback(async () => {
    setRedactBusy(true);
    const zones = markCount;
    try {
      const r = await engine.redact(info.id, [...redactMarks].map(([page, rects]) => ({ page, rects })), [0, 0, 0]);
      onPagesChanged(r.info);
      setPageHistory({ canUndo: r.canUndo, canRedo: r.canRedo });
      setTextUndo(r.canUndo);
      setRedactMarks(new Map());
      setRedactConfirm(false);
      toast({
        tone: "success",
        message: zones === 1 ? t("Caviardage appliqué. Enregistrez pour qu'il soit définitif.") : t("Caviardage appliqué à {zones} zones. Enregistrez pour qu'il soit définitif.", { zones }),
        action: undoAction(r.canUndo),
      });
    } catch (e) {
      const m = String(e);
      toast({
        tone: "error",
        message: m.includes("encrypted")
          ? t("Ce document est protégé par un mot de passe : retirez d'abord la protection (Protéger), caviardez, puis protégez-le de nouveau.")
          : m.includes("modify_forbidden")
            ? t("L'auteur de ce document interdit d'en modifier le contenu.")
            : t("Le caviardage a échoué : {detail}", { detail: m }),
      });
      setRedactConfirm(false);
    } finally {
      setRedactBusy(false);
    }
  }, [engine, info.id, redactMarks, markCount, onPagesChanged, toast, undoAction]);
  undoTextRef.current = undoTextEdit;

  const placeRef = useRef<(p: number, x: number, y: number) => void>(() => undefined);
  const onPlace = useCallback(
    (p: number, t: Tool, x: number, y: number) => {
      if (t === "pagetext") {
        const hit = pageTexts.get(p)?.find((b) => x >= b.rect[0] - 2 && x <= b.rect[0] + b.rect[2] + 2 && y >= b.rect[1] - 2 && y <= b.rect[1] + b.rect[3] + 2);
        if (hit) {
          ptSelRef.current = { page: hit.page, id: hit.id };
          setPtSelected({ page: hit.page, id: hit.id });
          setPtStyle(hit.style);
        } else {
          ptSelRef.current = null;
          setPtSelected(null);
          setPtDraft({ page: p, id: null, x, y, text: "" });
        }
        return;
      }
      if (t === "note") void createNote(p, Math.max(0, x - 10), Math.max(0, y - 10));
      else if (t === "file") void joinFile(p, Math.max(0, x - 10), Math.max(0, y - 10));
      else if (t === "text") setTextDraft({ page: p, x, y });
      else if (t === "textbox") setTextDraft({ page: p, x, y, box: true });
      else if (t === "callout") {
        // Le point cliqué est la pointe de la flèche ; la zone se place au-dessus à droite,
        // ou de l'autre côté si la page manque de place.
        const [pw] = info.pages[p] ?? [612, 792];
        const bx = x + 40 + TEXTBOX_WIDTH <= pw ? x + 40 : Math.max(0, x - 40 - TEXTBOX_WIDTH);
        const by = y - 80 >= 0 ? y - 80 : y + 40;
        setTextDraft({ page: p, x: bx, y: by, box: true, anchor: [x, y] });
      }
      else if (t === "check") void addMark(p, x, y);
      else if (t === "sign") void signAt(p, x, y, sigKind);
      else if (t === "stamp") void (myStampRef.current ? placeMyStamp(p, x, y, myStampRef.current) : placeStamp(p, x, y));
    },
    [createNote, joinFile, addMark, signAt, sigKind, info.pages, placeStamp, placeMyStamp, pageTexts],
  );
  placeRef.current = (p, x, y) => onPlace(p, tool, x, y);

  /** Clic sur la page avec l'outil de sélection : sélectionne le commentaire sous le pointeur. */
  const onDocClick = (e: React.MouseEvent) => {
    if (fullscreen) {
      const sel = window.getSelection();
      if ((e.target as Element).closest("a") || (sel && !sel.isCollapsed)) return;
      stepRow(1);
      return;
    }
    if (tool !== "select" && !isMarkupTool(tool)) return;
    const sel = window.getSelection();
    if (sel && !sel.isCollapsed) return;
    const pageEl = (e.target as Element).closest<HTMLElement>("[data-page-index]");
    if (!pageEl) {
      setSelected(null);
      setEditing(null);
      return;
    }
    const p = Number(pageEl.dataset.pageIndex);
    const [pw, ph] = info.pages[p] ?? [612, 792];
    const r = pageEl.getBoundingClientRect();
    const sideways = rotation === 90 || rotation === 270;
    const W = sideways ? r.height : r.width;
    const H = sideways ? r.width : r.height;
    const [u, v] = unrotatePoint(e.clientX - r.left, e.clientY - r.top, W, H, rotation);
    const hit = hitTest((annotsRef.current.get(p) ?? []).filter((a) => !a.replyTo), (u / W) * pw, (v / H) * ph, 3 / (PT_TO_CSS * zoom));
    if (hit) {
      setSelected({ page: p, id: hit.id });
      setEditing(hit.kind === "note" ? { page: p, id: hit.id, isNew: false } : null);
    } else {
      setSelected(null);
      setEditing(null);
    }
  };

  /** Outil affiché dans la barre ; l'outil actif reste toujours visible. */
  const shown = (id: Tool) => id === tool || !hiddenTools.includes(id);

  // ------------------------------------------------------------ signets (modification)
  // Après un enregistrement, les signets sont relus depuis le fichier.
  useEffect(() => {
    bookmarkCache.current = null;
  }, [info.generation]);
  /** Vue actuelle comme destination d'un signet (page à partir de 0, haut en points). */
  const currentDest = useCallback(() => {
    const pos = currentPos();
    const h = info.pages[pos.page - 1]?.[1] ?? 0;
    return { page: pos.page - 1, top: rotation === 0 ? Math.max(0, Math.round(pos.fy * h)) : null };
  }, [currentPos, info.pages, rotation]);
  const suggestedTitle = useCallback(() => {
    const sel = window.getSelection();
    const text = sel && scroller.current && sel.anchorNode && scroller.current.contains(sel.anchorNode) ? sel.toString().replace(/\s+/g, " ").trim() : "";
    return text.slice(0, 120);
  }, []);
  const changeBookmarks = useCallback(
    async (list: Bookmark[]) => {
      try {
        await engine.setBookmarks(info.id, toItems(list));
        onAnnotated(-1);
      } catch (e) {
        toast({ tone: "error", message: String(e).includes("encrypted") ? t("Document protégé : ses signets ne peuvent pas être modifiés.") : t("Les signets n'ont pas pu être modifiés ({detail}).", { detail: String(e) }) });
      }
    },
    [engine, info.id, onAnnotated, toast],
  );

  // ------------------------------------------------------------ recherche avancée et pièces jointes
  const [searchSeed, setSearchSeed] = useState({ query: "", signal: 0 });
  const openAdvanced = useCallback((q?: string) => {
    const sel = window.getSelection()?.toString().trim() ?? "";
    setSearchSeed((s) => ({ query: q ?? (sel && sel.length < 80 ? sel : s.query), signal: s.signal + 1 }));
    setPanel("search");
  }, []);
  const saveAttachment = useCallback(
    async (source: AttachmentSource, name: string) => {
      try {
        const n = await engine.saveAttachment(info.id, source, name);
        if (n !== null) toast({ tone: "success", message: t("« {name} » enregistré", { name }) });
      } catch (e) {
        toast({ tone: "error", message: t("La pièce jointe n'a pas pu être enregistrée ({detail}).", { detail: String(e) }) });
      }
    },
    [engine, info.id, toast],
  );
  const openAttachment = useCallback(
    async (source: AttachmentSource) => {
      try {
        onOpenPath(await engine.attachmentPdfPath(info.id, source));
      } catch (e) {
        toast({ tone: "error", message: t("La pièce jointe n'a pas pu être ouverte ({detail}).", { detail: String(e) }) });
      }
    },
    [engine, info.id, onOpenPath, toast],
  );

  const joinedFiles = useMemo(() => [...annots.values()].flat().filter((a) => a.file), [annots]);

  // ------------------------------------------------------------ signatures numériques
  const signatures = useSignatures(engine, info);
  const layers = useLayers(engine, info, isActive, panel === "layers" || panel === "articles", onRedraw);

  // ------------------------------------------------------------ articles (fils de lecture)
  const articles = useArticles(engine, info, panel === "articles", (next, canUndo, canRedo, message) => {
    onPagesChanged(next);
    setPageHistory({ canUndo, canRedo });
    setTextUndo(canUndo);
    toast({ tone: "success", message, action: undoAction(canUndo) });
  });
  const [articleDraft, setArticleDraft] = useState<ArticleDraft | null>(null);
  const draftArticle = useCallback(
    (d: ArticleDraft | null) => {
      setArticleDraft(d);
      if (!d) onToolChange("select");
    },
    [onToolChange],
  );
  const openDraft = useCallback(
    (d: ArticleDraft | null) => {
      const fresh = !!d && !articleDraft;
      if (fresh || !d) setReadingArticle(null);
      if (d) setArticleDraft(d);
      else draftArticle(null);
      if (fresh) onToolChange("article");
      if (fresh && d.beads[0]) goTo(d.beads[0].page + 1, d.beads[0].rect[1]);
    },
    [articleDraft, draftArticle, goTo, onToolChange],
  );
  // Pages déplacées ou supprimées, panneau fermé : les cadres en cours ne valent plus.
  useEffect(() => setArticleDraft(null), [info.id, info.pageCount, organizing]);
  useEffect(() => {
    if (articleDraft && panel !== "articles") draftArticle(null);
  }, [articleDraft, panel, draftArticle]);
  useEffect(() => {
    if (isActive && tool === "article" && !articleDraft) onToolChange("select");
  }, [isActive, tool, articleDraft, onToolChange]);

  /** Lecture en cours : l'article, le cadre, et la vue à retrouver à la fin. */
  const [readingArticle, setReadingArticle] = useState<{ article: Article; step: number; before: { page: number; fy: number; mode: ZoomMode; zoom: number } } | null>(null);
  /** Change de zoom et de page, puis fait défiler. La vue déjà à la bonne taille ne prévient pas : on s'en assure. */
  const arrange = useCallback((mode: ZoomMode, z: number, p: number, scroll: () => void) => {
    anchor.current = null;
    pendingScroll.current = scroll;
    setZoomMode(mode);
    setCustomZoom(clampZoom(z));
    setPage(p);
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        if (pendingScroll.current !== scroll) return;
        pendingScroll.current = null;
        scroll();
      }),
    );
  }, []);
  const beadBox = useCallback(
    (bead: ArticleBead) => {
      const size = info.pages[bead.page] ?? [612, 792];
      return rotateBox(bead.rect, size[0], size[1], rotation);
    },
    [info.pages, rotation],
  );
  const showBead = useCallback(
    (article: Article, step: number, before: { page: number; fy: number; mode: ZoomMode; zoom: number }, atEnd = false) => {
      const bead = article.beads[step];
      if (!bead) return;
      const [x, y, w, h] = beadBox(bead);
      const z = clampZoom(Math.min(BEAD_ZOOM_MAX, (viewport.w - 2 * BEAD_MARGIN) / Math.max(1, w * PT_TO_CSS)));
      setReadingArticle({ article, step, before });
      arrange("custom", z, bead.page + 1, () => {
        const el = scroller.current;
        const b = LRef.current.boxes[bead.page];
        if (!el || !b) return;
        const k = PT_TO_CSS * z;
        el.scrollLeft = b.left + (x + w / 2) * k - el.clientWidth / 2;
        const top = b.top + y * k - BEAD_MARGIN;
        el.scrollTop = atEnd ? Math.max(top, b.top + (y + h) * k + BEAD_MARGIN * 3 - el.clientHeight) : top;
      });
    },
    [arrange, beadBox, viewport.w],
  );
  const stopArticle = useCallback(() => {
    if (!readingArticle) return;
    const { page: p, fy, mode, zoom: z } = readingArticle.before;
    setReadingArticle(null);
    arrange(mode, z, p, () => {
      const el = scroller.current;
      const b = LRef.current.boxes[p - 1];
      if (el && b) el.scrollTop = b.top + fy * b.height - PAGE_GAP / 2;
    });
  }, [arrange, readingArticle]);
  const readArticle = useCallback(
    (index: number) => {
      const article = articles.list?.[index];
      if (!article?.beads.length) return;
      showBead(article, 0, readingArticle?.before ?? { ...currentPos(), mode: zoomModePref, zoom: customZoom });
      scroller.current?.closest<HTMLElement>('[role="document"]')?.focus({ preventScroll: true });
    },
    [articles.list, currentPos, customZoom, readingArticle, showBead, zoomModePref],
  );
  /** Suite de l'article : le reste d'un cadre plus haut que l'écran, puis le cadre suivant. */
  const stepArticle = useCallback(
    (dir: 1 | -1) => {
      const el = scroller.current;
      if (!readingArticle || !el) return;
      const { article, step, before } = readingArticle;
      const bead = article.beads[step]!;
      const b = LRef.current.boxes[bead.page];
      const [, y, , h] = beadBox(bead);
      if (b) {
        const k = PT_TO_CSS * zoom;
        const left = dir === 1 ? b.top + (y + h) * k - (el.scrollTop + el.clientHeight - BEAD_MARGIN * 2) : el.scrollTop - (b.top + y * k - BEAD_MARGIN);
        const room = dir === 1 ? el.scrollHeight - el.clientHeight - el.scrollTop : el.scrollTop;
        if (left > 12 && room > 2) {
          el.scrollTop += dir * Math.min(left, el.clientHeight - BEAD_MARGIN * 5);
          return;
        }
      }
      if (step + dir < 0) return;
      if (step + dir >= article.beads.length) {
        stopArticle();
        toast({ tone: "info", message: t("Fin de l'article.") });
        return;
      }
      showBead(article, step + dir, before, dir === -1);
    },
    [beadBox, readingArticle, showBead, stopArticle, toast, zoom],
  );
  // Document modifié ou réorganisé pendant la lecture : les cadres ont pu bouger.
  useEffect(() => setReadingArticle(null), [info.id, info.generation, organizing]);
  const articleKeys = useRef({ reading: false, step: stepArticle, stop: stopArticle });
  articleKeys.current = { reading: !!readingArticle, step: stepArticle, stop: stopArticle };
  const shownBeads = useMemo(() => {
    const out = new Map<number, ShownBead[]>();
    const list = articleDraft ? articleDraft.beads.map((b, n) => ({ ...b, n, reading: false })) : readingArticle ? [{ ...readingArticle.article.beads[readingArticle.step]!, n: readingArticle.step, reading: true }] : [];
    for (const { page: p, ...b } of list) out.set(p, [...(out.get(p) ?? []), b]);
    return out;
  }, [articleDraft, readingArticle]);
  const [signatureFocus, setSignatureFocus] = useState<{ field: string; signal: number } | null>(null);
  const [signatureBannerClosed, setSignatureBannerClosed] = useState<string | null>(null);
  const signatureSummary = signaturesSummary(signatures.state, signatures.trusted);
  const showSignature = useCallback((field: string) => {
    setSignatureFocus((s) => ({ field, signal: (s?.signal ?? 0) + 1 }));
    setPanel("signatures");
  }, []);
  const goToSignature = useCallback(
    async (r: SignatureReport) => {
      if (r.page === null) return;
      const f = (await loadFields(r.page)).find((f) => f.name === r.field);
      jump(r.page + 1, f ? Math.max(0, f.rect[1] - 40) : null);
    },
    [jump, loadFields],
  );
  const openSignedVersion = useCallback(
    async (r: SignatureReport) => {
      try {
        onOpenPath(await engine.signedVersionPath(info.id, r.end, t("{name} (version signée)", { name: info.name.replace(/\.pdf$/i, "") })));
      } catch (e) {
        toast({ tone: "error", message: String(e).includes("file_changed") ? t("Ce fichier a été modifié par un autre programme depuis son ouverture.") : t("La version signée n'a pas pu être ouverte ({detail}).", { detail: String(e) }) });
      }
    },
    [engine, info.id, info.name, onOpenPath, toast],
  );

  // ------------------------------------------------------------ lecture à voix haute
  const [speech, setSpeech] = useState<{ page: number; toEnd: boolean; paused: boolean } | null>(null);
  const speechRef = useRef(speech);
  speechRef.current = speech;
  const speechRun = useRef(0);
  const stopSpeech = useRef<() => void>(() => undefined);
  const stopReading = useCallback(() => {
    speechRun.current++;
    stopSpeech.current();
    stopSpeech.current = () => undefined;
    setSpeech(null);
  }, []);
  const readPage = useCallback(
    async (p: number, toEnd: boolean) => {
      if (!speechAvailable()) {
        toast({ tone: "error", message: t("La lecture à voix haute n'est pas disponible sur cet ordinateur.") });
        return;
      }
      const run = ++speechRun.current;
      stopSpeech.current();
      setSpeech({ page: p, toEnd, paused: false });
      // L'ordre des balises d'abord ; sinon les lignes, dans l'ordre du fichier.
      const reading = await engine.reading(info.id, p - 1).catch(() => null);
      const passages = reading ? readingPassages(reading) : [{ text: pageText(await engine.textLayer(info.id, p - 1).catch(() => [] as TextWord[][])) }];
      if (run !== speechRun.current) return;
      const next = () => {
        if (run !== speechRun.current) return;
        if (toEnd && p < info.pageCount) {
          goTo(p + 1);
          void readPage(p + 1, true);
        } else stopReading();
      };
      if (!passages.some((x) => x.text)) {
        if (!toEnd) toast({ tone: "info", message: t("Cette page ne contient pas de texte à lire.") });
        next();
        return;
      }
      stopSpeech.current = speak(passages, next);
    },
    [engine, info.id, info.pageCount, goTo, stopReading, toast],
  );
  const togglePause = useCallback(() => {
    const cur = speechRef.current;
    if (!cur) return;
    if (cur.paused) window.speechSynthesis.resume();
    else window.speechSynthesis.pause();
    setSpeech({ ...cur, paused: !cur.paused });
  }, []);
  // Onglet quitté ou fermé : la lecture s'arrête.
  useEffect(() => {
    if (!isActive && speechRef.current) stopReading();
  }, [isActive, stopReading]);
  useEffect(() => () => stopReading(), [stopReading]);

  useEffect(() => {
    register?.({
      currentPage: () => pageRef.current,
      fields: loadFields,
      setField,
      addText,
      addMark,
      addTextBox,
      saveSignature: (kind, data) => saveSignature(kind, data, "drawn"),
      placeSignature: (p, x, y, kind) => placeSignature(p, x, y, kind),
      markupSelection,
      createNote,
      joinFile,
      createInk,
      updateAnnot,
      deleteAnnot,
      annots: (p) => {
        const known = annotsRef.current.get(p);
        return known ? Promise.resolve(known) : loadAnnots(p);
      },
      openPanel: setPanel,
      jumpTo: (p) => jump(p),
      back: goBack,
      forward: goForward,
      view: () => ({ page: pageRef.current, layout: layoutModeRef.current, zoomMode: zoomModeRef.current, back: history.current.back.length, forward: history.current.fwd.length }),
      advancedSearch: (q) => openAdvanced(q),
      findHit,
      readAloud: (toEnd) => void readPage(pageRef.current, toEnd),
      stopReading,
      reading: () => speechRef.current?.page ?? null,
      isProtected: () => protectedRef.current,
      editDocument,
      enableEditing: () => setProtectedOn(false),
      createShape: (p, kind, points, fill) => createShape(p, points, kind, fill),
      placeStamp: (p, x, y, preset, dated) => placeStamp(p, x, y, preset, dated),
      reply: replyTo,
      setStatus: (p, id, status) => setStatus(p, id, status, null),
      setMarked: (p, id, marked) => setStatus(p, id, null, marked),
      setShapeKind,
      setTool: onToolChange,
      place: (p, x, y) => placeRef.current(p, x, y),
      pageTexts: async (p) => (await engine.pageText(info.id, p, { kind: "list" })).blocks,
      textLines: async (p) => (await engine.textEdit(info.id, p, { kind: "list" })).lines,
      textParagraphs: async (p) => (await engine.textEdit(info.id, p, { kind: "list" })).paragraphs ?? [],
      addImages: (paths) => imgActions.current.addImages(paths),
      replaceImage: (path) => imgActions.current.replaceImage(path),
    });
  }, [register, onToolChange, jump, goBack, goForward, openAdvanced, findHit, readPage, stopReading, createShape, placeStamp, replyTo, setStatus, markupSelection, createNote, joinFile, createInk, updateAnnot, deleteAnnot, loadAnnots, loadFields, setField, addText, addMark, addTextBox, saveSignature, placeSignature]);
  useEffect(() => () => register?.(null), [register]);

  // ------------------------------------------------------------ défilement automatique
  const auto = useAutoScroll(engine, scroller, isActive, {
    continuous,
    step: (dir) => {
      const next = currentRow + dir;
      if (next < 0 || next >= L.rows.length) return false;
      stepRow(dir, dir < 0);
      return true;
    },
    hidden: () => organizingRef.current || isModalOpen(),
  });
  // Plein écran : la barre se montre à chaque changement de vitesse ou de sens.
  useEffect(() => {
    if (auto.state) wakeBar();
  }, [auto.state, wakeBar]);

  // ------------------------------------------------------------ sélection du texte au clavier
  /** Étend la sélection (caractère, mot, ligne) ; sans sélection, elle commence au début du
   *  texte de la page courante. */
  const extendSelection = (dir: Direction, gran: Granularity): boolean => {
    const root = scroller.current;
    return !!root && extendTextSelection(root, pageRef.current - 1, dir, gran);
  };
  /** Ctrl+A dans le document : tout le texte de la page courante. */
  const selectPageText = (p: number) => {
    const layer = scroller.current?.querySelector(`[data-page-index="${p - 1}"] .pdf-text-layer`);
    const sel = window.getSelection();
    if (!layer || !sel) return;
    const range = document.createRange();
    range.selectNodeContents(layer);
    sel.removeAllRanges();
    sel.addRange(range);
  };

  // ------------------------------------------------------------ clavier
  const ctx = useRef({ zoom, zoomTo, fit, rotate, goTo, jump, goBack, goForward, stepRow, page, continuous, openFind, openSpelling, canSpell, findOpen, stepHit, closeFind, selected, deleteAnnot, tool, onToolChange, immersive, onImmersive, onProperties, openAdvanced, readPage, togglePause, stopReading, auto });
  ctx.current = { zoom, zoomTo, fit, rotate, goTo, jump, goBack, goForward, stepRow, page, continuous, openFind, openSpelling, canSpell, findOpen, stepHit, closeFind, selected, deleteAnnot, tool, onToolChange, immersive, onImmersive, onProperties, openAdvanced, readPage, togglePause, stopReading, auto };
  useEffect(() => {
    if (!isActive) return;
    const onKey = (e: KeyboardEvent) => {
      if (isModalOpen() || organizingRef.current) return;
      const c = ctx.current;
      const target = e.target instanceof HTMLElement ? e.target : null;
      const typing = !!target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable);
      const inDoc = !target || target === document.body || !!scroller.current?.contains(target);
      const key = e.key;
      // Pendant le défilement automatique : vitesse, sens, pause, arrêt (hors des listes et des champs).
      if (!typing && !e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey && !target?.closest('[role="menu"], [role="listbox"], [role="grid"], [role="treegrid"], [role="tablist"], select') && c.auto.onKey(key, inDoc)) {
        e.preventDefault();
        return;
      }
      // Échap quitte le mode lecture ou le plein écran ; F11 bascule le plein écran.
      if (key === "Escape" && c.immersive && !c.findOpen && !c.selected) {
        e.preventDefault();
        c.onImmersive(null);
        return;
      }
      if (key === "F11") {
        e.preventDefault();
        c.onImmersive(c.immersive === "fullscreen" ? null : "fullscreen");
        return;
      }
      // Ctrl+Alt+flèche : pivoter la vue (Ctrl+Maj+flèche sert à la sélection).
      if (e.ctrlKey && e.altKey && !e.shiftKey && (key === "ArrowRight" || key === "ArrowLeft")) {
        e.preventDefault();
        c.rotate(key === "ArrowRight" ? 1 : -1);
        return;
      }
      if (c.tool === "form" && !typing && formEdRef.current?.onKey(e, inDoc, c.page - 1)) {
        e.preventDefault();
        return;
      }
      if (e.ctrlKey && !e.shiftKey && !e.altKey && key.toLowerCase() === "z" && (c.tool === "edittext" || c.tool === "image") && !typing) {
        e.preventDefault();
        void (c.tool === "image" ? imgActions.current.undoImage() : undoTextRef.current());
        return;
      }
      if (e.ctrlKey) {
        const k = key.toLowerCase();
        let handled = true;
        if (e.altKey) return;
        if (e.shiftKey && inDoc && !typing && (key === "ArrowRight" || key === "ArrowLeft")) {
          // Ctrl+Maj+flèche : étendre la sélection d'un mot.
          if (extendSelection(key === "ArrowRight" ? "forward" : "backward", "word")) e.preventDefault();
          return;
        } else if (e.shiftKey && k === "f") c.openAdvanced();
        else if (e.shiftKey && k === "v") void c.readPage(c.page, false);
        else if (e.shiftKey && k === "b") void c.readPage(c.page, true);
        else if (e.shiftKey && k === "c") c.togglePause();
        else if (e.shiftKey && k === "e") c.stopReading();
        else if (k === "a" && inDoc && !typing) selectPageText(c.page);
        else if (key === "=" || key === "+") c.zoomTo(c.zoom * 1.25);
        else if (key === "-") c.zoomTo(c.zoom / 1.25);
        else if (key === "1") c.zoomTo(1);
        else if (key === "0") c.fit("fit-page");
        else if (key === "2") c.fit("fit-width");
        else if (e.shiftKey && k === "h") c.auto.toggle();
        else if (k === "f") c.openFind();
        else if (k === "h") c.onImmersive(c.immersive === "reading" ? null : "reading");
        else if (k === "l") c.onImmersive(c.immersive === "fullscreen" ? null : "fullscreen");
        else if (k === "d") c.onProperties();
        else if (key === "PageDown") c.goTo(c.page + 1);
        else if (key === "PageUp") c.goTo(c.page - 1);
        else if (key === "Home" && !typing) c.jump(1);
        else if (key === "End" && !typing) c.jump(Number.MAX_SAFE_INTEGER);
        else handled = false;
        if (handled) e.preventDefault();
        return;
      }
      if (key === "F7" && !e.shiftKey && !e.altKey) {
        e.preventDefault();
        if (c.canSpell) c.openSpelling();
        return;
      }
      if (key === "F3") {
        e.preventDefault();
        if (!c.findOpen) c.openFind();
        else c.stepHit(e.shiftKey ? -1 : 1);
        return;
      }
      if (key === "Escape" && c.findOpen && (typing || inDoc)) {
        c.closeFind();
        return;
      }
      // Lecture d'un article : cadre suivant ou précédent, arrêt.
      if (articleKeys.current.reading && !typing && !e.ctrlKey && !e.altKey && !e.metaKey) {
        const back = key === "PageUp" || ((key === "Enter" || key === " ") && e.shiftKey);
        if (key === "Escape") {
          e.preventDefault();
          articleKeys.current.stop();
          return;
        }
        if (inDoc && (back || key === "PageDown" || key === "Enter" || key === " ")) {
          e.preventDefault();
          articleKeys.current.step(back ? -1 : 1);
          return;
        }
      }
      // Alt+← / Alt+→ : vue précédente / suivante.
      if (e.altKey && !e.shiftKey && !typing && (key === "ArrowLeft" || key === "ArrowRight")) {
        e.preventDefault();
        if (key === "ArrowLeft") c.goBack();
        else c.goForward();
        return;
      }
      if (typing || e.altKey || e.metaKey) return;
      // Image choisie : Suppr l'efface, les flèches la déplacent, Échap la laisse.
      if (c.tool === "image" && imgSelRef.current) {
        const step = e.shiftKey ? 10 : 1;
        const moves: Record<string, [number, number]> = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] };
        const mv = moves[key];
        if (key === "Delete" || key === "Backspace") {
          e.preventDefault();
          imgActions.current.deleteImage();
          return;
        }
        if (key === "Escape") {
          imgActions.current.selectImage(imgSelRef.current.page, null);
          return;
        }
        if (mv && inDoc) {
          e.preventDefault();
          imgActions.current.nudgeImage(mv[0], mv[1]);
          return;
        }
      }
      // Texte écrit dans la page, choisi : Suppr l'efface, Entrée le modifie, flèches le déplacent.
      const pt = ptKeys.current;
      const ptb = pt.selectedBlockNow();
      if (ptb && !pt.ptDraft) {
        const b = ptb;
        const step = e.shiftKey ? 10 : 1;
        const moves: Record<string, [number, number]> = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] };
        if (key === "Delete" || key === "Backspace") {
          e.preventDefault();
          void pt.removePageText(b.page, b.id);
          return;
        }
        if (key === "Enter") {
          e.preventDefault();
          pt.editBlock(b);
          return;
        }
        if (key === "Escape") {
          pt.selectBlock(null);
          return;
        }
        const mv = moves[key];
        if (mv) {
          e.preventDefault();
          pt.moveBlock(b, mv[0], mv[1]);
          return;
        }
      }
      if ((key === "Delete" || key === "Backspace") && c.selected) {
        e.preventDefault();
        void c.deleteAnnot(c.selected.page, c.selected.id);
        return;
      }
      if (key === "Escape") {
        if (c.selected) setSelected(null);
        else if (c.tool !== "select") c.onToolChange("select");
        return;
      }
      if (!inDoc) return;
      // Sélection du texte au clavier : Maj+flèches, Maj+Début / Fin.
      if (e.shiftKey && (key === "ArrowRight" || key === "ArrowLeft" || key === "ArrowUp" || key === "ArrowDown" || key === "Home" || key === "End")) {
        const dir = key === "ArrowRight" || key === "ArrowDown" || key === "End" ? "forward" : "backward";
        const gran = key === "ArrowUp" || key === "ArrowDown" ? "line" : key === "Home" || key === "End" ? "lineboundary" : "character";
        if (extendSelection(dir, gran)) e.preventDefault();
        return;
      }
      const el = scroller.current;
      if (!el) return;
      const atBottom = el.scrollTop + el.clientHeight >= el.scrollHeight - 2;
      const atTop = el.scrollTop <= 1;
      const noHScroll = el.scrollWidth <= el.clientWidth + 1;
      if (key === "Home") {
        e.preventDefault();
        c.jump(1);
      } else if (key === "End") {
        e.preventDefault();
        c.jump(Number.MAX_SAFE_INTEGER);
      } else if (noHScroll && key === "ArrowRight") {
        e.preventDefault();
        c.stepRow(1);
      } else if (noHScroll && key === "ArrowLeft") {
        e.preventDefault();
        c.stepRow(-1);
      } else if (!c.continuous && (key === "PageDown" || key === " ") && atBottom && !e.shiftKey) {
        e.preventDefault();
        c.stepRow(1);
      } else if (!c.continuous && (key === "PageUp" || (key === " " && e.shiftKey)) && atTop) {
        e.preventDefault();
        c.stepRow(-1, true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [isActive]);

  const onWheel = (e: React.WheelEvent) => {
    const el = scroller.current;
    if (!el) return;
    if (e.ctrlKey) {
      e.preventDefault();
      const r = el.getBoundingClientRect();
      zoomTo(zoom * (e.deltaY < 0 ? 1.1 : 1 / 1.1), { x: e.clientX - r.left, y: e.clientY - r.top });
      return;
    }
    if (!continuous) {
      if (e.deltaY > 0 && el.scrollTop + el.clientHeight >= el.scrollHeight - 2) stepRow(1);
      else if (e.deltaY < 0 && el.scrollTop <= 1) stepRow(-1, true);
    }
  };

  // Ctrl+molette : le zoom du navigateur ne doit jamais s'appliquer (écouteur non passif).
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const block = (e: WheelEvent) => e.ctrlKey && e.preventDefault();
    el.addEventListener("wheel", block, { passive: false });
    return () => el.removeEventListener("wheel", block);
  }, []);

  // ------------------------------------------------------------ rendu
  const restricted = !perms.copy || !perms.annotate || !perms.print;
  const restrictions = [!perms.copy && t("copie du texte"), !perms.annotate && t("commentaires"), !perms.print && t("impression")].filter(Boolean).join(", ");
  const currentHit = search.flat[search.current];
  const shownRows = continuous ? rows : [currentRow, currentRow];
  const visiblePages: number[] = [];
  for (let r = shownRows[0] ?? 0; r <= (shownRows[1] ?? -1); r++) for (const p of L.rows[r]?.pages ?? []) visiblePages.push(p);
  const visibleKey = visiblePages.join(",");
  useEffect(() => {
    if (!isActive) return;
    for (const p of visibleKey.split(",")) if (p !== "") {
      void loadAnnots(Number(p));
      void loadFields(Number(p));
    }
  }, [visibleKey, isActive, loadAnnots, loadFields, annots, fields]);
  useEffect(() => {
    if (!isActive || tool !== "edittext") return;
    for (const p of visibleKey.split(",")) if (p !== "" && !editLines.has(Number(p))) void loadEditLines(Number(p));
  }, [visibleKey, isActive, tool, editLines, loadEditLines]);
  useEffect(() => {
    if (!isActive || tool !== "image") return;
    for (const p of visibleKey.split(",")) if (p !== "" && !pageImages.has(Number(p))) void loadPageImages(Number(p));
  }, [visibleKey, isActive, tool, pageImages, loadPageImages]);
  useEffect(() => {
    if (!isActive || tool !== "form") return;
    for (const p of visibleKey.split(",")) if (p !== "" && !formEd.pages.has(Number(p))) void loadFormFields(Number(p));
  }, [visibleKey, isActive, tool, formEd.pages, loadFormFields]);
  useEffect(() => {
    if (!isActive || tool !== "pagetext") return;
    for (const p of visibleKey.split(",")) if (p !== "" && !pageTexts.has(Number(p))) void loadPageTexts(Number(p));
  }, [visibleKey, isActive, tool, pageTexts, loadPageTexts]);
  const selectedAnnot = selected ? annots.get(selected.page)?.find((a) => a.id === selected.id) : undefined;
  // Les réponses n'existent que dans la liste des commentaires.
  const pageAnnots = useMemo(() => {
    const m = new Map<number, Annot[]>();
    annots.forEach((list, p) => m.set(p, list.some((a) => a.replyTo) ? list.filter((a) => !a.replyTo) : list));
    return m;
  }, [annots]);
  const styleTool = tool === "select" || tool === "article" || tool === "eraser" ? null : tool;
  const sig = sigs[sigKind];
  const notice = !search.searching && search.flat.length === 0 && search.pagesWithText === 0 ? t("Aucun texte dans ce document (numérisé ?)") : null;

  return (
    <div className="flex min-h-0 flex-1 flex-col" hidden={!isActive} onMouseMove={immersive ? wakeBar : undefined}>
      {organizing && (
        <OrganizeView
          engine={engine}
          doc={doc}
          dpr={dpr}
          history={pageHistory}
          openFiles={openFiles}
          onHistory={setPageHistory}
          onChanged={onPagesChanged}
          onOpenPath={onOpenPath}
          onExportImage={perms.copy ? (chosen) => setExportImage({ chosen }) : undefined}
          onExportOffice={perms.copy ? (format, chosen) => setExportOffice({ format, chosen }) : undefined}
          onClose={(p) => {
            setOrganizing(false);
            if (p) requestAnimationFrame(() => jump(p));
          }}
        />
      )}
      {/* La lecture reste montée (zoom, défilement) pendant l'organisation, simplement cachée. */}
      <div className={organizing ? "hidden" : "contents"}>
      {!immersive && (
      <Toolbar aria-label={t("Barre d'outils du document")} className="min-h-(--layout-toolbar) shrink-0 flex-wrap border-b border-border bg-bg px-2">
        {/* Fenêtre étroite : la barre passe sur deux lignes, aucun bouton n'est coupé. */}
        <IconButton label={t("Ouvrir un fichier")} shortcut="Ctrl+O" icon={<FolderOpen size={18} />} onPress={onOpen} />
        <IconButton label={t("Enregistrer")} shortcut="Ctrl+S" icon={<Save size={18} />} onPress={onSave} isDisabled={!doc.dirty} />
        <ToolbarSeparator />
        <ToolGroup
          aria-label={t("Outils")}
          selectionMode="single"
          disallowEmptySelection
          selectedKeys={new Set([canAnnotate ? (tool === "certsign" ? "sign" : tool) : "select"])}
          onSelectionChange={(keys) => {
            const k = [...keys][0];
            if (typeof k === "string") onToolChange(k as Tool);
          }}
        >
          <ToolButton id="select" label={t("Sélectionner (texte et commentaires)")} shortcut="V" icon={<MousePointer2 size={18} />} />
          {shown("highlight") && (
          <ToolButton
            id="highlight"
            label={canAnnotate ? t("Surligner du texte") : protectedOn ? t("Vue protégée : activez la modification pour commenter") : t("Commentaires désactivés par l'auteur")}
            shortcut="U"
            icon={<Highlighter size={18} />}
            isDisabled={!canAnnotate}
          />
          )}
          {shown("underline") && (
          <ToolButton
            id="underline" label={t("Souligner du texte")} icon={<Underline size={18} />} isDisabled={!canAnnotate} />
          )}
          {shown("strikeout") && (
          <ToolButton
            id="strikeout" label={t("Barrer du texte")} icon={<Strikethrough size={18} />} isDisabled={!canAnnotate} />
          )}
          {shown("note") && (
          <ToolButton
            id="note" label={t("Ajouter une note (cliquez sur la page)")} shortcut="N" icon={<StickyNote size={18} />} isDisabled={!canAnnotate} />
          )}
          {shown("file") && (
          <ToolButton
            id="file" label={t("Joindre un fichier (cliquez sur la page)")} icon={<Paperclip size={18} />} isDisabled={!canAnnotate} />
          )}
          {shown("ink") && (
          <ToolButton
            id="ink" label={t("Dessiner à main levée")} shortcut="D" icon={<PenLine size={18} />} isDisabled={!canAnnotate} />
          )}
          {shown("eraser") && (
          <ToolButton
            id="eraser" label={t("Gomme (efface les dessins)")} shortcut="E" icon={<Eraser size={18} />} isDisabled={!canAnnotate} />
          )}
          {shown("text") && (
          <ToolButton
            id="text" label={t("Ajouter du texte (cliquez sur la page)")} shortcut="T" icon={<Type size={18} />} isDisabled={!canAnnotate} />
          )}
          {shown("pagetext") && (
          <ToolButton
            id="pagetext"
            label={
              canEditContent
                ? t("Écrire dans la page (texte modifiable)")
                : protectedOn
                  ? t("Vue protégée : activez la modification pour écrire dans la page")
                  : t("Modification du contenu désactivée par l'auteur")
            }
            icon={<TextCursorInput size={18} />}
            isDisabled={!canEditContent}
          />
          )}
          {shown("edittext") && (
          <ToolButton
            id="edittext"
            label={
              canEditContent
                ? t("Modifier le texte existant")
                : protectedOn
                  ? t("Vue protégée : activez la modification pour modifier le texte")
                  : t("Modification du contenu désactivée par l'auteur")
            }
            icon={<FilePenLine size={18} />}
            isDisabled={!canEditContent}
          />
          )}
          {shown("textbox") && (
          <ToolButton
            id="textbox" label={t("Zone de texte encadrée")} icon={<SquarePen size={18} />} isDisabled={!canAnnotate} />
          )}
          {shown("callout") && (
          <ToolButton
            id="callout" label={t("Légende (cliquez sur le point à désigner)")} icon={<MessageSquareText size={18} />} isDisabled={!canAnnotate} />
          )}
          {shown("shape") && (
          <ToolButton
            id="shape" label={t("Formes (rectangle, ellipse, ligne, flèche, polygone, nuage)")} icon={<Shapes size={18} />} isDisabled={!canAnnotate} />
          )}
          {shown("stamp") && (
          <ToolButton
            id="stamp" label={t("Tampon (Approuvé, Brouillon, Confidentiel…)")} icon={<StampIcon size={18} />} isDisabled={!canAnnotate} />
          )}
          {shown("check") && (
          <ToolButton
            id="check" label={t("Ajouter une coche ou une croix")} icon={<Check size={18} />} isDisabled={!canAnnotate} />
          )}
          {shown("sign") && (
          <ToolButton
            id="sign" label={t("Signer (cliquez sur la page)")} shortcut="S" icon={<SignatureIcon size={18} />} isDisabled={!canAnnotate} />
          )}
        </ToolGroup>
        <MenuTrigger>
          <IconButton label={t("Personnaliser la barre d'outils")} icon={<SlidersHorizontal size={16} />} size="sm" />
          <Menu aria-label={t("Outils affichés")}>
            <MenuSection
              title={t("Outils affichés")}
              selectionMode="multiple"
              selectedKeys={TOOLBAR_TOOLS.map(([id]) => id).filter((id) => !hiddenTools.includes(id))}
              onSelectionChange={(keys) => {
                const on = keys === "all" ? new Set(TOOLBAR_TOOLS.map(([id]) => id as string)) : new Set([...keys].map(String));
                onHiddenToolsChange(TOOLBAR_TOOLS.map(([id]) => id as string).filter((id) => !on.has(id)));
              }}
            >
              {TOOLBAR_TOOLS.map(([id, label]) => (
                <MenuItem key={id} id={id}>
                  {t(label)}
                </MenuItem>
              ))}
            </MenuSection>
            <MenuSeparator />
            <MenuSection>
              <MenuItem id="show-all" onAction={() => onHiddenToolsChange([])}>
                {t("Tout afficher")}
              </MenuItem>
            </MenuSection>
          </Menu>
        </MenuTrigger>
        <div className="ml-auto flex flex-wrap items-center justify-end gap-1">
          <IconButton
            label={canOrganize ? t("Organiser les pages") : protectedOn ? t("Vue protégée : activez la modification pour organiser les pages") : t("Organisation des pages désactivée par l'auteur")}
            icon={<LayoutGrid size={18} />}
            onPress={() => setOrganizing(true)}
            isDisabled={!canOrganize}
          />
          <IconButton
            label={perms.copy ? t("Exporter vers Word") : t("Export vers Word désactivé par l'auteur")}
            icon={<FileType size={18} />}
            onPress={() => setExportOffice({ format: "word" })}
            isDisabled={!perms.copy}
          />
          <IconButton
            label={perms.copy ? t("Exporter vers Excel") : t("Export vers Excel désactivé par l'auteur")}
            icon={<FileSpreadsheet size={18} />}
            onPress={() => setExportOffice({ format: "excel" })}
            isDisabled={!perms.copy}
          />
          <IconButton
            label={perms.copy ? t("Exporter vers PowerPoint") : t("Export vers PowerPoint désactivé par l'auteur")}
            icon={<Presentation size={18} />}
            onPress={() => setExportOffice({ format: "powerpoint" })}
            isDisabled={!perms.copy}
          />
          <IconButton
            label={perms.copy ? t("Exporter en image") : t("Export en image désactivé par l'auteur")}
            icon={<ImageDown size={18} />}
            onPress={() => setExportImage({})}
            isDisabled={!perms.copy}
          />
          <IconButton
            label={perms.copy ? t("Exporter en texte") : t("Export du texte désactivé par l'auteur")}
            icon={<FileText size={18} />}
            onPress={() => void exportText()}
            isDisabled={!perms.copy}
          />
          <IconButton
            label={
              canEditContent
                ? t("Filigrane, fond, en-têtes et pieds de page")
                : protectedOn
                  ? t("Vue protégée : activez la modification pour ajouter un filigrane")
                  : t("Modification du contenu désactivée par l'auteur")
            }
            icon={<Droplets size={18} />}
            onPress={() => setStamping(true)}
            isDisabled={!canEditContent}
          />
          <IconButton
            label={canEditContent ? t("Images") : protectedOn ? t("Vue protégée : activez la modification pour modifier les images") : t("Modification du contenu désactivée par l'auteur")}
            icon={<Images size={18} />}
            variant={tool === "image" ? "secondary" : "ghost"}
            aria-pressed={tool === "image"}
            onPress={() => onToolChange(tool === "image" ? "select" : "image")}
            isDisabled={!canEditContent}
          />
          <IconButton
            label={canEditContent ? t("Champs de formulaire") : protectedOn ? t("Vue protégée : activez la modification pour modifier les champs") : t("Modification du contenu désactivée par l'auteur")}
            icon={<ListChecks size={18} />}
            variant={tool === "form" ? "secondary" : "ghost"}
            aria-pressed={tool === "form"}
            onPress={() => onToolChange(tool === "form" ? "select" : "form")}
            isDisabled={!canEditContent}
          />
          <IconButton
            label={canEditContent ? t("Liens") : protectedOn ? t("Vue protégée : activez la modification pour modifier les liens") : t("Modification du contenu désactivée par l'auteur")}
            icon={<Link2 size={18} />}
            variant={tool === "link" ? "secondary" : "ghost"}
            aria-pressed={tool === "link"}
            onPress={() => onToolChange(tool === "link" ? "select" : "link")}
            isDisabled={!canEditContent}
          />
          <IconButton
            label={t("Articles (fils de lecture)")}
            icon={<Newspaper size={18} />}
            variant={panel === "articles" ? "secondary" : "ghost"}
            aria-pressed={panel === "articles"}
            onPress={() => setPanel(panel === "articles" ? null : "articles")}
          />
          <IconButton
            label={
              canEditContent
                ? t("Caviarder")
                : protectedOn
                  ? t("Vue protégée : activez la modification pour caviarder")
                  : t("Modification du contenu désactivée par l'auteur")
            }
            icon={<EyeOff size={18} />}
            variant={tool === "redact" ? "secondary" : "ghost"}
            aria-pressed={tool === "redact"}
            onPress={() => onToolChange(tool === "redact" ? "select" : "redact")}
            isDisabled={!canEditContent}
          />
          <IconButton
            label={
              canEditContent
                ? t("Reconnaître le texte (OCR)")
                : protectedOn
                  ? t("Vue protégée : activez la modification pour reconnaître le texte")
                  : t("Modification du contenu désactivée par l'auteur")
            }
            icon={<ScanText size={18} />}
            onPress={() => setOcring(true)}
            isDisabled={!canEditContent}
          />
          <IconButton
            label={
              canEditContent
                ? t("Redresser et nettoyer un scan")
                : protectedOn
                  ? t("Vue protégée : activez la modification pour nettoyer un scan")
                  : t("Modification du contenu désactivée par l'auteur")
            }
            icon={<ScanLine size={18} />}
            onPress={() => setScanning(true)}
            isDisabled={!canEditContent}
          />
          <IconButton
            label={canSpell ? t("Vérifier l'orthographe") : protectedOn ? t("Vue protégée : activez la modification pour vérifier l'orthographe") : t("Commentaires et formulaires désactivés par l'auteur")}
            shortcut="F7"
            icon={<SpellCheck size={18} />}
            onPress={openSpelling}
            isDisabled={!canSpell}
          />
          <IconButton
            label={protectedOn ? t("Vue protégée : activez la modification pour compresser le document") : t("Réduire la taille du fichier")}
            icon={<Shrink size={18} />}
            onPress={() => setCompressing(true)}
            isDisabled={protectedOn}
          />
          <IconButton
            label={canEditContent ? t("Nettoyer le document") : protectedOn ? t("Vue protégée : activez la modification pour nettoyer le document") : t("Modification du contenu désactivée par l'auteur")}
            icon={<BrushCleaning size={18} />}
            onPress={() => setCleaning(true)}
            isDisabled={!canEditContent}
          />
          <IconButton
            label={protectedOn ? t("Vue protégée : activez la modification pour protéger le document") : t("Protéger par mot de passe")}
            icon={<Lock size={18} />}
            onPress={() => setProtecting(true)}
            isDisabled={protectedOn}
          />
          <IconButton label={t("Comparer avec un autre fichier")} icon={<Columns2 size={18} />} onPress={onCompare} />
          <IconButton label={t("Imprimer")} shortcut="Ctrl+P" icon={<Printer size={18} />} onPress={onPrint} />
          <IconButton label={t("Rechercher")} shortcut="Ctrl+F" icon={<Search size={18} />} onPress={openFind} />
          <IconButton label={t("Propriétés du document")} shortcut="Ctrl+D" icon={<Info size={18} />} onPress={onProperties} />
          <ToolbarSeparator />
          <IconButton label={t("Vue précédente")} shortcut="Alt+←" icon={<ArrowLeft size={18} />} onPress={goBack} isDisabled={historyLen[0] === 0} />
          <IconButton label={t("Vue suivante")} shortcut="Alt+→" icon={<ArrowRight size={18} />} onPress={goForward} isDisabled={historyLen[1] === 0} />
          <PageNavigator page={page} total={info.pageCount} labels={info.labels} onChange={(p) => jump(p)} />
          <ToolbarSeparator />
          <ZoomControl value={Math.round(zoom * 100)} onChange={(v) => zoomTo(v / 100)} onFit={fit} fit={zoomMode === "custom" ? null : zoomMode} />
          <MenuTrigger>
            <IconButton label={t("Affichage des pages")} icon={<BookOpen size={18} />} />
            <Menu aria-label={t("Affichage des pages")}>
              <MenuSection
                title={t("Mode d'affichage")}
                selectionMode="single"
                selectedKeys={[layoutMode]}
                onSelectionChange={(keys) => {
                  const k = [...(keys as Set<string>)][0] as Layout | undefined;
                  if (k) changeLayout(k);
                }}
              >
                {(Object.keys(LAYOUT_LABELS) as Layout[]).map((l) => (
                  <MenuItem key={l} id={l}>
                    {t(LAYOUT_LABELS[l])}
                  </MenuItem>
                ))}
              </MenuSection>
              <MenuSection
                selectionMode="multiple"
                selectedKeys={cover ? ["cover"] : []}
                onSelectionChange={(keys) => {
                  captureAnchor();
                  setCover((keys as Set<string>).has("cover"));
                }}
              >
                <MenuItem id="cover" isDisabled={!isSpread(layoutMode)}>
                  {t("Première page seule (couverture)")}
                </MenuItem>
              </MenuSection>
              <MenuSeparator />
              <MenuSection>
                <MenuItem id="rot-r" icon={<RotateCw size={16} />} shortcut="Ctrl+Alt+→" onAction={() => rotate(1)}>
                  {t("Pivoter à droite")}
                </MenuItem>
                <MenuItem id="rot-l" icon={<RotateCcw size={16} />} shortcut="Ctrl+Alt+←" onAction={() => rotate(-1)}>
                  {t("Pivoter à gauche")}
                </MenuItem>
              </MenuSection>
              <MenuSeparator />
              <MenuSection>
                <MenuItem id="reading" icon={<BookOpenText size={16} />} shortcut="Ctrl+H" onAction={() => onImmersive("reading")}>
                  {t("Mode lecture")}
                </MenuItem>
                <MenuItem id="fullscreen" icon={<Maximize size={16} />} shortcut="Ctrl+L" onAction={() => onImmersive("fullscreen")}>
                  {t("Plein écran")}
                </MenuItem>
                <MenuItem id="auto-scroll" icon={<ChevronsDown size={16} />} shortcut="Ctrl+Maj+H" onAction={auto.toggle}>
                  {auto.state ? t("Arrêter le défilement") : t("Défilement automatique")}
                </MenuItem>
              </MenuSection>
              <MenuSeparator />
              <MenuSection title={t("Lecture à voix haute")}>
                <MenuItem id="read-page" icon={<Volume2 size={16} />} shortcut="Ctrl+Maj+V" onAction={() => void readPage(page, false)}>
                  {t("Lire cette page")}
                </MenuItem>
                <MenuItem id="read-end" shortcut="Ctrl+Maj+B" onAction={() => void readPage(page, true)}>
                  {t("Lire jusqu'à la fin")}
                </MenuItem>
                <MenuItem id="read-stop" icon={<Square size={16} />} shortcut="Ctrl+Maj+E" isDisabled={!speech} onAction={stopReading}>
                  {t("Arrêter la lecture")}
                </MenuItem>
              </MenuSection>
            </Menu>
          </MenuTrigger>
        </div>
      </Toolbar>
      )}

      {immersive ? null : canAnnotate && selectedAnnot && !selectedAnnot.locked ? (
        <PropertyBar
          title={t("Sélection : {kind}", { kind: t(KIND_LABELS[selectedAnnot.kind]) })}
          style={{ color: selectedAnnot.color ?? DEFAULT_STYLES.highlight.color, opacity: selectedAnnot.opacity, width: selectedAnnot.width }}
          showColor={!STAMP_KINDS.has(selectedAnnot.kind)}
          showOpacity={!STAMP_KINDS.has(selectedAnnot.kind) && selectedAnnot.kind !== "note" && selectedAnnot.kind !== "file"}
          showWidth={STROKE_KINDS.includes(selectedAnnot.kind) || selectedAnnot.kind === "square" || selectedAnnot.kind === "circle"}
          onChange={patchSelected}
          onDelete={() => void deleteAnnot(selectedAnnot.page, selectedAnnot.id)}
          extra={selectedAnnot.file && <JoinedFile name={selectedAnnot.file} onOpen={() => void openAttachment(selectedAnnot)} onSave={() => void saveAttachment(selectedAnnot, selectedAnnot.file ?? "")} />}
        />
      ) : styleTool === "image" ? (
        canEditContent && (
          <PropertyBar
            title={t("Images")}
            style={styles.text}
            showColor={false}
            showOpacity={false}
            showWidth={false}
            onChange={() => undefined}
            extra={
              <div className="flex min-w-0 items-center gap-2" data-image-bar aria-busy={imgBusy > 0}>
                <Button size="sm" variant={selectedImage ? "ghost" : "primary"} icon={<ImagePlus size={16} />} onPress={() => void pickAndAdd()}>
                  {t("Ajouter une image…")}
                </Button>
                <Button size="sm" variant="ghost" onPress={() => void pickAndReplace()} isDisabled={!selectedImage}>
                  {t("Remplacer…")}
                </Button>
                <Button size="sm" variant="ghost" icon={<RotateCw size={16} />} onPress={rotateImage} isDisabled={!selectedImage}>
                  {t("Pivoter")}
                </Button>
                <Button size="sm" variant="ghost" icon={<Trash2 size={16} />} onPress={deleteImage} isDisabled={!selectedImage}>
                  {t("Supprimer")}
                </Button>
                <Button size="sm" variant="ghost" icon={<Undo2 size={16} />} onPress={() => void undoImage()} isDisabled={!textUndo || imgBusy > 0}>
                  {t("Annuler")}
                </Button>
                <span className="min-w-0 truncate text-sm text-muted" title={selectedImage ? t("Glisser ou flèches : déplacer. Coins : agrandir en gardant les proportions (Maj : librement). Suppr : effacer.") : undefined}>
                  {selectedImage ? t("Glissez l'image ou ses poignées ; Suppr l'efface.") : t("Cliquez sur une image de la page pour la modifier.")}
                </span>
              </div>
            }
          />
        )
      ) : styleTool === "form" ? (
        canEditContent && (
          <PropertyBar
            title={t("Champs")}
            style={styles.text}
            showColor={false}
            showOpacity={false}
            showWidth={false}
            onChange={() => undefined}
            extra={<FormBar ed={formEd} canUndo={textUndo} page={page - 1} pages={info.pageCount} onAddCentered={addFieldCentered} />}
          />
        )
      ) : styleTool === "link" ? (
        canEditContent && (
          <PropertyBar
            title={t("Liens")}
            style={styles.text}
            showColor={false}
            showOpacity={false}
            showWidth={false}
            onChange={() => undefined}
            extra={
              <span className="text-sm text-muted" data-link-bar>
                {t("Tracez un rectangle pour créer un lien ; cliquez sur un lien existant pour le modifier ou le supprimer.")}
              </span>
            }
          />
        )
      ) : styleTool === "redact" ? (
        canEditContent && (
          <PropertyBar
            title={t("Caviarder")}
            style={styles.text}
            showColor={false}
            showOpacity={false}
            showWidth={false}
            onChange={() => undefined}
            extra={
              <div className="flex min-w-0 flex-wrap items-center gap-2" data-redact-bar>
                <ToolGroup selectionMode="single" disallowEmptySelection selectedKeys={[redactArea ? "area" : "text"]} onSelectionChange={(k) => setRedactArea([...k][0] === "area")} aria-label={t("Marquer")}>
                  <ToolButton id="text" label={t("Marquer du texte (sélectionnez-le)")} icon={<Type size={16} />} size="sm" />
                  <ToolButton id="area" label={t("Marquer une zone (tracez un rectangle)")} icon={<Square size={16} />} size="sm" />
                </ToolGroup>
                <Button size="sm" variant="ghost" icon={<Search size={16} />} onPress={() => setRedactSearch(true)}>
                  {t("Rechercher et marquer…")}
                </Button>
                <span className="text-sm text-muted" data-redact-count>
                  {markCount === 0 ? t("Aucune zone marquée") : markCount === 1 ? t("1 zone marquée") : t("{count} zones marquées", { count: markCount })}
                </span>
                <Button size="sm" variant="ghost" onPress={() => setRedactMarks(new Map())} isDisabled={markCount === 0}>
                  {t("Effacer les marques")}
                </Button>
                <Button size="sm" variant="primary" onPress={() => setRedactConfirm(true)} isDisabled={markCount === 0}>
                  {t("Appliquer")}
                </Button>
              </div>
            }
          />
        )
      ) : (
        canAnnotate &&
        styleTool &&
        (styleTool === "stamp" ? (
          <PropertyBar
            title={t("Tampon")}
            style={styles.text}
            showColor={false}
            showOpacity={false}
            showWidth={false}
            onChange={() => undefined}
            extra={
              <div className="flex min-w-0 items-center gap-3" data-stamp-bar>
                <Select
                  aria-label={t("Tampon")}
                  size="sm"
                  options={[
                    ...myStamps.map((s) => ({ id: MINE + s.id, label: fillStamp(s.text, author, info.name) })),
                    ...(Object.keys(STAMP_LABELS) as StampPreset[]).map((id) => ({ id: id as string, label: t(STAMP_LABELS[id]) })),
                  ]}
                  selectedKey={myStamp ? MINE + myStamp.id : stampPreset}
                  onSelectionChange={(k) => {
                    const id = String(k);
                    if (id.startsWith(MINE)) return setMyStampId(id.slice(MINE.length));
                    setMyStampId(null);
                    setStampPreset(id as StampPreset);
                  }}
                  className="w-48 shrink-0"
                />
                {myStamp ? (
                  <>
                    <Button size="sm" onPress={() => setStampDialog({ stamp: myStamp })}>
                      {t("Modifier…")}
                    </Button>
                    <Button size="sm" variant="ghost" onPress={() => void deleteMyStamp(myStamp)}>
                      {t("Supprimer")}
                    </Button>
                  </>
                ) : (
                  <Checkbox isSelected={stampDated} onChange={setStampDated} className="shrink-0">
                    {t("Ajouter mon nom et la date")}
                  </Checkbox>
                )}
                <Button size="sm" onPress={() => setStampDialog({})}>
                  {t("Créer un tampon…")}
                </Button>
                <span className="min-w-0 truncate text-sm text-muted">{t("Cliquez sur la page pour le poser.")}</span>
              </div>
            }
          />
        ) : styleTool === "edittext" ? (
          <PropertyBar
            title={t("Modifier le texte")}
            style={styles.text}
            showColor={false}
            showOpacity={false}
            showWidth={false}
            onChange={() => undefined}
            extra={
              <div className="flex min-w-0 items-center gap-3" data-edittext-bar>
                <Button size="sm" variant="ghost" icon={<Undo2 size={16} />} onPress={() => void undoTextEdit()} isDisabled={!textUndo}>
                  {t("Annuler")}
                </Button>
                <ToolGroup aria-label={t("Modifier")} selectionMode="single" disallowEmptySelection isDisabled={!canReflow} selectedKeys={[wholeText && canReflow ? "paragraph" : "line"]} onSelectionChange={(k) => setWholeText([...k][0] === "paragraph")}>
                  <ToolButton id="paragraph" label={t("Tout le paragraphe (remis en page)")} icon={<Pilcrow size={16} />} size="sm" />
                  <ToolButton id="line" label={t("Une seule ligne")} icon={<Minus size={16} />} size="sm" />
                </ToolGroup>
                {wholeText && canReflow ? (
                  <span className="min-w-0 truncate text-sm text-muted" title={t("Le paragraphe est remis en page dans sa colonne ; ce qui le suit descend s'il prend plus de place.")}>
                    {t("Cliquez sur un paragraphe pour le modifier ; Entrée valide, Maj+Entrée va à la ligne, Échap annule.")}
                  </span>
                ) : (
                  <span className="min-w-0 truncate text-sm text-muted" title={t("Les lignes voisines ne sont pas remises en page : un texte plus long peut en chevaucher un autre.")}>
                    {t("Cliquez sur une ligne pour la modifier ; Entrée valide, Échap annule.")}
                  </span>
                )}
              </div>
            }
          />
        ) : styleTool === "pagetext" ? (
          <PropertyBar
            title={ptBlock ? t("Texte choisi") : t("Texte dans la page")}
            style={{ color: ptStyle.color, opacity: 1, width: ptStyle.size }}
            showOpacity={false}
            showWidth
            widthLabel={t("Taille")}
            widthRange={[6, 72, 1]}
            onChange={(patch) => changePtStyle({ ...(patch.color ? { color: patch.color } : {}), ...(patch.width !== undefined ? { size: patch.width } : {}) })}
            extra={
              <div className="flex min-w-0 items-center gap-3" data-pagetext-bar>
                <Select
                  aria-label={t("Police")}
                  size="sm"
                  options={[
                    { id: "sans", label: t("Sans empattement") },
                    { id: "serif", label: t("Avec empattements") },
                    { id: "mono", label: t("Chasse fixe") },
                  ]}
                  selectedKey={ptStyle.family}
                  onSelectionChange={(k) => changePtStyle({ family: k as FontFamily })}
                  className="w-44"
                />
                <ToolButton label={t("Gras")} icon={<Bold size={16} />} size="sm" isSelected={ptStyle.bold} onChange={(v) => changePtStyle({ bold: v })} />
                <ToolButton label={t("Italique")} icon={<Italic size={16} />} size="sm" isSelected={ptStyle.italic} onChange={(v) => changePtStyle({ italic: v })} />
                {ptBlock && (
                  <Button size="sm" variant="ghost" onPress={() => void removePageText(ptBlock.page, ptBlock.id)}>
                    {t("Supprimer")}
                  </Button>
                )}
                <span className="min-w-0 truncate text-sm text-muted" title={ptBlock ? t("Double-clic ou Entrée pour modifier, glisser ou flèches pour déplacer, Suppr pour effacer.") : undefined}>
                  {ptBlock ? t("Double-clic : modifier · Suppr : effacer") : t("Cliquez sur la page pour écrire.")}
                </span>
              </div>
            }
          />
        ) : styleTool === "certsign" ? (
          <PropertyBar
            title={t("Signer avec un certificat")}
            style={styles.text}
            showColor={false}
            showOpacity={false}
            showWidth={false}
            onChange={() => undefined}
            extra={
              <div className="flex flex-wrap items-center gap-3" data-certsign-bar>
                <span className="text-sm text-muted">{t("Tracez le cadre de la signature, ou cliquez sur la page ou sur un champ à signer.")}</span>
                <Button size="sm" onPress={() => void certSignPage(page - 1)}>
                  {t("Placer sur cette page")}
                </Button>
                <Button size="sm" variant="ghost" onPress={() => onToolChange("sign")}>
                  {t("Signature dessinée")}
                </Button>
              </div>
            }
          />
        ) : styleTool === "sign" ? (
          <PropertyBar
            title={t("Signer")}
            style={styles.text}
            showColor={false}
            showOpacity={false}
            showWidth={false}
            onChange={() => undefined}
            extra={
              <div className="flex items-center gap-3">
                <ToolGroup
                  aria-label={t("Que poser")}
                  selectionMode="single"
                  disallowEmptySelection
                  selectedKeys={new Set([sigKind])}
                  onSelectionChange={(k) => {
                    const v = [...k][0];
                    if (v === "signature" || v === "initials") setSigKind(v);
                  }}
                >
                  <ToolButton id="signature" label={t("Signature")} icon={<SignatureIcon size={16} />} size="sm" />
                  <ToolButton id="initials" label={t("Initiales")} icon={<Type size={16} />} size="sm" />
                </ToolGroup>
                {sig ? (
                  <img src={sig.data} alt={sigKind === "initials" ? t("Vos initiales") : t("Votre signature")} className="h-7 max-w-40 rounded-sm bg-page object-contain px-1" />
                ) : (
                  <span className="text-sm text-muted">{sigKind === "initials" ? t("Aucunes initiales enregistrées") : t("Aucune signature enregistrée")}</span>
                )}
                <Button size="sm" onPress={() => setSigDialog({ kind: sigKind })}>
                  {sig ? t("Modifier") : t("Créer")}
                </Button>
                {sig && (
                  <Button
                    size="sm"
                    variant="ghost"
                    onPress={async () => {
                      await engine.deleteSignature(sigKind).catch(() => undefined);
                      setSigs((m) => ({ ...m, [sigKind]: null }));
                    }}
                  >
                    {t("Oublier")}
                  </Button>
                )}
                <span className="text-sm text-muted">{t("Cliquez sur la page pour la poser.")}</span>
                <Button size="sm" variant="ghost" icon={<ShieldCheck size={16} />} onPress={() => onToolChange("certsign")}>
                  {t("Signer avec un certificat…")}
                </Button>
              </div>
            }
          />
        ) : (
          <PropertyBar
            title={t(TOOL_LABELS[styleTool])}
            style={styles[styleTool === "textbox" || styleTool === "callout" ? "text" : styleTool]}
            showOpacity={!["note", "file", "text", "check", "textbox", "callout"].includes(styleTool)}
            showWidth={["ink", "text", "check", "textbox", "callout", "shape"].includes(styleTool)}
            widthLabel={styleTool === "ink" || styleTool === "shape" ? t("Épaisseur") : t("Taille")}
            widthRange={styleTool === "ink" || styleTool === "shape" ? [0.5, 12, 0.5] : [6, 48, 1]}
            onChange={(patch) => onStyleChange(styleTool === "textbox" || styleTool === "callout" ? "text" : styleTool, patch)}
            extra={
              styleTool === "shape" ? (
                <div className="flex flex-wrap items-center gap-3">
                  <ToolGroup aria-label={t("Forme")} selectionMode="single" disallowEmptySelection selectedKeys={new Set([shapeKind])} onSelectionChange={(k) => setShapeKind([...k][0] as ShapeKind)}>
                    {SHAPE_KINDS.map((k) => (
                      <ToolButton key={k} id={k} label={t(KIND_LABELS[k])} icon={SHAPE_ICONS[k]} size="sm" />
                    ))}
                  </ToolGroup>
                  {(shapeKind === "square" || shapeKind === "circle") && (
                    <Checkbox isSelected={shapeFill} onChange={setShapeFill}>
                      {t("Remplir")}
                    </Checkbox>
                  )}
                  <span className="text-sm text-muted">
                    {isMultiPoint(shapeKind) ? t("Cliquez pour chaque sommet ; double-clic ou Entrée pour terminer.") : t("Faites glisser sur la page.")}
                  </span>
                </div>
              ) : styleTool === "textbox" || styleTool === "callout" ? (
                <Checkbox isSelected={boxFilled} onChange={setBoxFilled}>
                  {t("Fond blanc")}
                </Checkbox>
              ) : styleTool === "check" ? (
                <ToolGroup
                  aria-label={t("Forme")}
                  selectionMode="single"
                  disallowEmptySelection
                  selectedKeys={new Set([markCross ? "cross" : "check"])}
                  onSelectionChange={(k) => setMarkCross([...k][0] === "cross")}
                >
                  <ToolButton id="check" label={t("Coche")} icon={<Check size={16} />} size="sm" />
                  <ToolButton id="cross" label={t("Croix")} icon={<XIcon size={16} />} size="sm" />
                </ToolGroup>
              ) : undefined
            }
          />
        ))
      )}
      {externalChange && (
        <Banner
          tone="warning"
          actions={
            <>
              {doc.dirty && (
                <Button size="sm" onPress={onSaveAs}>
                  {t("Enregistrer mes modifications sous…")}
                </Button>
              )}
              <Button size="sm" variant={doc.dirty ? "ghost" : "primary"} onPress={onReload}>
                {doc.dirty ? t("Recharger (perdre mes modifications)") : t("Recharger")}
              </Button>
            </>
          }
        >
          {t("Ce fichier a été modifié par un autre programme depuis son ouverture.")}
        </Banner>
      )}
      {protectedOn && !immersive && (
        <Banner
          tone="warning"
          actions={
            <Button size="sm" onPress={() => setProtectedOn(false)}>
              {t("Activer la modification")}
            </Button>
          }
        >
          <span data-protected-view>{t("Vue protégée : ce fichier vient d'Internet. Il s'affiche en lecture seule ; activez la modification seulement si vous faites confiance à sa source.")}</span>
        </Banner>
      )}
      {signatureSummary && signatureBannerClosed !== `${signatureSummary.level} ${signatureSummary.text}` && !immersive && (
        <Banner
          tone={signatureSummary.level === "bad" ? "danger" : signatureSummary.level === "ok" ? "success" : "warning"}
          onDismiss={() => setSignatureBannerClosed(`${signatureSummary.level} ${signatureSummary.text}`)}
          actions={
            panel !== "signatures" ? (
              <Button size="sm" variant="ghost" onPress={() => setPanel("signatures")}>
                {t("Voir les signatures")}
              </Button>
            ) : undefined
          }
        >
          <span data-signature-banner={signatureSummary.level}>{signatureSummary.text}</span>
        </Banner>
      )}
      {info.isXfa && !immersive && (
        <Banner tone="warning">{t("Ce document utilise des formulaires XFA, qui ne sont pas pris en charge : certaines pages peuvent s'afficher incomplètes.")}</Banner>
      )}
      {info.hasForm && !(info.signatureCount > 0 && !hasFillable) && !info.isXfa && !formBannerClosed && !immersive && tool !== "form" && (
        <Banner
          tone="info"
          onDismiss={() => setFormBannerClosed(true)}
          actions={
            <Button size="sm" variant="ghost" onPress={() => setHighlightFields((h) => !h)}>
              {highlightFields ? t("Ne plus surligner les champs") : t("Surligner les champs")}
            </Button>
          }
        >
          {canFill ? t("Ce document contient un formulaire : cliquez dans les champs pour les remplir (Tab passe au suivant).") : t("Ce document contient un formulaire, mais son auteur en a interdit le remplissage.")}
        </Banner>
      )}
      {scanned && !scannedClosed && !immersive && (
        <Banner
          tone="info"
          onDismiss={() => setScannedClosed(true)}
          actions={
            canEditContent ? (
              <>
                <Button size="sm" variant="ghost" onPress={() => setScanning(true)}>
                  {t("Redresser et nettoyer")}
                </Button>
                <Button size="sm" variant="ghost" onPress={() => setOcring(true)}>
                  {t("Reconnaître le texte")}
                </Button>
              </>
            ) : undefined
          }
        >
          <span data-scanned-banner>{t("Ce document semble numérisé : son texte n'est ni cherchable ni sélectionnable.")}</span>
        </Banner>
      )}
      {restricted && !restrictionsDismissed && !immersive && (
        <Banner tone="info" onDismiss={() => setRestrictionsDismissed(true)}>
          {t("L'auteur de ce document a désactivé : {restrictions}.", { restrictions })}
        </Banner>
      )}

      <div className="flex min-h-0 flex-1">
        <div className="relative flex min-w-0 flex-1 flex-col">
          {speech && (
            <div
              role="status"
              data-speech
              className="absolute top-2 left-1/2 z-(--z-toolbar) flex -translate-x-1/2 items-center gap-1 rounded-lg border border-border bg-bg/95 py-1 pr-1 pl-3 shadow-lg"
            >
              <Volume2 size={16} aria-hidden className="text-accent-text" />
              <span className="mr-1 text-sm">{t("Lecture à voix haute · page {page}", { page: speech.page })}</span>
              <IconButton
                label={speech.paused ? t("Reprendre") : t("Pause")}
                shortcut="Ctrl+Maj+C"
                size="sm"
                icon={speech.paused ? <Play size={16} /> : <Pause size={16} />}
                onPress={togglePause}
              />
              <IconButton label={t("Arrêter la lecture")} shortcut="Ctrl+Maj+E" size="sm" icon={<Square size={16} />} onPress={stopReading} />
            </div>
          )}
          {(!fullscreen || barVisible) && <AutoScrollBar auto={auto} place={!immersive ? "bottom-4" : speech ? "top-14" : "top-2"} />}
          {findOpen && (
            <div className="absolute top-2 right-4 z-(--z-toolbar)">
              <FindBar
                inputRef={findInput}
                query={query}
                onQueryChange={setQuery}
                index={search.current + 1}
                total={search.flat.length}
                searching={search.searching}
                notice={notice}
                matchCase={matchCase}
                onMatchCaseChange={setMatchCase}
                wholeWord={wholeWord}
                onWholeWordChange={setWholeWord}
                onNext={() => stepHit(1)}
                onPrevious={() => stepHit(-1)}
                onClose={closeFind}
              />
            </div>
          )}
          <div
            ref={scroller}
            onScroll={onScroll}
            onWheel={onWheel}
            onCopy={(e) => {
              if (!perms.copy) {
                e.preventDefault();
                toast({ tone: "info", message: t("L'auteur de ce document a désactivé la copie du texte.") });
              }
            }}
            tabIndex={0}
            role="document"
            aria-label={t("{name}, page {page} sur {total}", { name: info.name, page, total: info.pageCount })}
            className={clsx(
              "focus-ring-inset min-h-0 flex-1 overflow-auto",
              fullscreen ? "bg-black [scrollbar-gutter:auto]" : "bg-canvas [scrollbar-gutter:stable]",
              fullscreen && !barVisible && "cursor-none",
              !fullscreen && ((isMarkupTool(tool) && canAnnotate) || (tool === "redact" && !redactArea && canEditContent)) && "cursor-text",
            )}
            onContextMenu={
              fullscreen
                ? (e) => {
                    e.preventDefault();
                    stepRow(-1);
                  }
                : undefined
            }
            onMouseUp={() => {
              if (isMarkupTool(tool) && canAnnotate) void markupSelection(tool);
              if (tool === "redact" && !redactArea) markSelection();
            }}
            onClick={onDocClick}
          >
            <div className="relative" style={{ width: L.width, height: L.height }}>
              {viewport.w > 0 &&
                visiblePages.map((i) => {
                  const box = L.boxes[i];
                  if (!box) return null;
                  return (
                    <PageView
                      key={i}
                      engine={engine}
                      docId={info.id}
                      generation={info.generation}
                      version={doc.pageVersions[i] ?? 0}
                      index={i}
                      size={info.pages[i] ?? [612, 792]}
                      box={box}
                      zoom={zoom}
                      dpr={dpr}
                      rotation={rotation}
                      active={isActive}
                      textCache={textCache}
                      linkCache={linkCache}
                      hits={search.perPage.get(i)}
                      currentHit={currentHit && currentHit[0] === i ? currentHit[1] : -1}
                      onLink={onLink}
                      annots={pageAnnots.get(i) ?? null}
                      selectedId={selected?.page === i ? selected.id : null}
                      editing={editing?.page === i ? editing : null}
                      tool={!immersive && (tool === "pagetext" || tool === "edittext" || tool === "redact" || tool === "article" || tool === "link" || tool === "image" || tool === "form" ? canEditContent : canAnnotate) ? tool : "select"}
                      images={pageImages.get(i) ?? null}
                      selectedImage={imgSel?.page === i ? imgSel.index : null}
                      onSelectImage={selectImage}
                      onPlaceImage={placeImage}
                      formEditor={tool === "form" ? formEd : undefined}
                      beads={shownBeads.get(i)}
                      onCreateBead={(pg, r) => setArticleDraft((d) => d && { ...d, beads: [...d.beads, { page: pg, rect: r }] })}
                      onRemoveBead={(n) => setArticleDraft((d) => d && { ...d, beads: d.beads.filter((_, j) => j !== n) })}
                      onCreateLink={(pg, r) => {
                        setLinkError(null);
                        setLinkDraft({ page: pg, rect: r });
                      }}
                      onPickLink={(pg, l) => {
                        setLinkError(null);
                        setLinkDraft({ page: pg, rect: [l.x, l.y, l.w, l.h], existing: l.action });
                      }}
                      redactMarks={redactMarks.get(i)}
                      redactArea={redactArea}
                      onCreateRedact={(pg, r) => addMarks(new Map([[pg, [r]]]))}
                      onRemoveRedact={(pg, idx) =>
                        setRedactMarks((prev) => {
                          const next = new Map(prev);
                          const list = (next.get(pg) ?? []).filter((_, j) => j !== idx);
                          if (list.length) next.set(pg, list);
                          else next.delete(pg);
                          return next;
                        })
                      }
                      toolStyle={styles.ink}
                      onPlace={onPlace}
                      fields={fields.get(i) ?? null}
                      canFill={canFill}
                      highlightFields={highlightFields}
                      onSetField={(pg, idx, input) => void setField(pg, idx, input)}
                      onSignField={(f) => (f.readOnly ? showSignature(f.name) : void signAt(f.page, 0, 0, "signature", f))}
                      onSignArea={certSignAt}
                      editLines={undoing > 0 ? null : (wholeText && editLines.get(i)?.paragraphs) || (editLines.get(i)?.lines ?? null)}
                      editingLine={lineDraft?.page === i ? lineDraft.objects.join(",") : null}
                      onEditLine={startLine}
                      pageTexts={pageTexts.get(i) ?? null}
                      selectedTextId={ptSelected?.page === i ? ptSelected.id : null}
                      onPressText={pressBlock}
                      onEditText={editBlock}
                      onMoveText={moveBlock}
                      textDraft={
                        lineDraft?.page === i
                          ? {
                              x: lineBox![0],
                              y: lineBox![1],
                              turn: lineDraft.turn,
                              size: lineDraft.size,
                              color: toHex(lineDraft.color),
                              initial: typed ?? lineDraft.text,
                              layout: lineDraft.layout,
                              font: { family: screenFont(lineDraft), bold: lineDraft.bold, italic: lineDraft.italic, cover: lineBox![2] + 4 },
                            }
                          : ptDraft?.page === i
                          ? {
                              x: ptDraft.x,
                              y: ptDraft.y,
                              size: ptStyle.size,
                              color: toHex(ptStyle.color),
                              initial: ptDraft.id ? ptDraft.text : undefined,
                              font: { family: CSS_FAMILY[ptStyle.family], bold: ptStyle.bold, italic: ptStyle.italic },
                            }
                          : textDraft?.page === i
                          ? { x: textDraft.x, y: textDraft.y, size: styles.text.width, color: toHex(styles.text.color), boxWidth: textDraft.box ? TEXTBOX_WIDTH : undefined }
                          : null
                      }
                      onCommitText={(pg, x, y, t) => {
                        if (lineDraft) {
                          const l = lineDraft;
                          setLineDraft(null);
                          void commitLine(l, t);
                          return;
                        }
                        if (ptDraft) {
                          const pd = ptDraft;
                          setPtDraft(null);
                          void writePageText(pg, pd.id, pd.x, pd.y, t, ptStyle);
                          return;
                        }
                        const d = textDraft;
                        setTextDraft(null);
                        if (d?.box) void addTextBox(pg, [x, y, TEXTBOX_WIDTH, 20], t, d.anchor ?? null);
                        else void addText(pg, x, y, t);
                      }}
                      onCancelText={() => {
                        setTextDraft(null);
                        setPtDraft(null);
                        setLineDraft(null);
                      }}
                      onCreateInk={createInk}
                      shapeKind={shapeKind}
                      shapeFill={shapeFill}
                      onCreateShape={(pg, pts) => void createShape(pg, pts)}
                      onDeleteAnnot={deleteAnnot}
                      onSaveNote={saveNote}
                      onCloseEditor={() => setEditing(null)}
                    />
                  );
                })}
            </div>
          </div>
          {readingArticle && <ArticleBar article={readingArticle.article} step={readingArticle.step} onStep={stepArticle} onStop={stopArticle} />}
          {immersive && !readingArticle && (
            <div
              data-immersive-bar
              className={clsx(
                "absolute bottom-4 left-1/2 z-(--z-toolbar) flex -translate-x-1/2 items-center gap-1 rounded-lg border border-border bg-bg/95 px-2 py-1 shadow-lg transition-opacity duration-(--motion-base) focus-within:opacity-100",
                barVisible ? "opacity-100" : "pointer-events-none opacity-0",
              )}
            >
              <IconButton label={t("Vue précédente")} shortcut="Alt+←" icon={<ArrowLeft size={18} />} onPress={goBack} isDisabled={historyLen[0] === 0} />
              <PageNavigator page={page} total={info.pageCount} labels={info.labels} onChange={(p) => jump(p)} />
              {!fullscreen && <ZoomControl value={Math.round(zoom * 100)} onChange={(v) => zoomTo(v / 100)} onFit={fit} fit={zoomMode === "custom" ? null : zoomMode} />}
              <ToolbarSeparator />
              <IconButton
                label={fullscreen ? t("Quitter le plein écran") : t("Quitter le mode lecture")}
                shortcut="Échap"
                icon={<XIcon size={18} />}
                onPress={() => onImmersive(null)}
              />
            </div>
          )}
        </div>

        {panel && !immersive && (
          <aside className="flex w-(--layout-sidepanel) shrink-0 flex-col border-l border-border bg-surface">
            {panel === "thumbnails" ? (
              <ThumbnailsPanel engine={engine} doc={doc} rotation={rotation} page={page} dpr={dpr} onGoTo={(p) => jump(p)} onClose={() => setPanel(null)} />
            ) : panel === "bookmarks" ? (
              <BookmarksPanel
                key={info.generation}
                engine={engine}
                docId={info.id}
                cache={bookmarkCache}
                editable={info.bookmarksEditable && canAnnotate}
                currentDest={currentDest}
                suggestedTitle={suggestedTitle}
                onChange={(list) => void changeBookmarks(list)}
                onLink={onLink}
                onClose={() => setPanel(null)}
              />
            ) : panel === "attachments" ? (
              <AttachmentsPanel engine={engine} docId={info.id} joined={joinedFiles} reading={annots.size < info.pageCount} onOpenJoined={(a) => void openAttachment(a)} onSaveJoined={(a) => void saveAttachment(a, a.file ?? "")} onGoTo={selectAnnot} onOpenPdf={(a) => void openAttachment(a.index)} onSave={(a) => void saveAttachment(a.index, a.name)} onClose={() => setPanel(null)} />
            ) : panel === "articles" ? (
              <ArticlesPanel
                state={articles}
                canEdit={canEditContent}
                draft={articleDraft}
                drawing={tool === "article"}
                onDraft={openDraft}
                onDraw={() => onToolChange("article")}
                onRead={readArticle}
                onClose={() => setPanel(null)}
              />
            ) : panel === "layers" ? (
              <LayersPanel layers={layers} onClose={() => setPanel(null)} />
            ) : panel === "signatures" ? (
              <SignaturesPanel
                state={signatures.state}
                trusted={signatures.trusted}
                focus={signatureFocus}
                dirty={doc.dirty}
                onTrust={signatures.trust}
                onGoTo={(r) => void goToSignature(r)}
                onOpenVersion={(r) => void openSignedVersion(r)}
                onClose={() => setPanel(null)}
              />
            ) : panel === "search" ? (
              <SearchPanel
                engine={engine}
                docId={info.id}
                generation={info.generation}
                pageCount={info.pageCount}
                initialQuery={searchSeed.query}
                focusSignal={searchSeed.signal}
                onJump={(p, top) => jump(p, top)}
                onLink={onLink}
                onSelectComment={selectAnnot}
                onSearchFolder={onSearchFolder}
                onClose={() => setPanel(null)}
              />
            ) : (
              <CommentsPanel
                annots={annots}
                pageCount={info.pageCount}
                pagesLoaded={pagesLoaded}
                selected={selected}
                author={author}
                canEdit={canAnnotate}
                onAuthorChange={onAuthorChange}
                onSelect={selectAnnot}
                onSave={(a, t) => void saveComment(a, t)}
                onDelete={(a) => void deleteAnnot(a.page, a.id)}
                onReply={(a, text) => void replyTo(a.page, a.id, text)}
                onStatus={(a, status) => void setStatus(a.page, a.id, status, null)}
                onMarked={(a, marked) => void setStatus(a.page, a.id, null, marked)}
                onReact={(a, reaction) => void react(a.page, a.id, reaction)}
                unread={unread}
                onOpenFile={(a) => void openAttachment(a)}
                onSaveFile={(a) => void saveAttachment(a, a.file ?? "")}
                onClose={() => setPanel(null)}
              />
            )}
          </aside>
        )}
        {!immersive && (
        <Toolbar aria-label={t("Panneaux")} orientation="vertical" className="flex w-(--layout-panel-rail) shrink-0 flex-col items-center gap-1 border-l border-border bg-bg py-2">
          <ToolButton
            label={t("Vignettes")}
            icon={<GalleryVertical size={18} />}
            isSelected={panel === "thumbnails"}
            onChange={(on) => setPanel(on ? "thumbnails" : null)}
          />
          <ToolButton label={t("Signets")} icon={<BookmarkIcon size={18} />} isSelected={panel === "bookmarks"} onChange={(on) => setPanel(on ? "bookmarks" : null)} />
          <ToolButton
            label={anyUnread ? t("Commentaires (il y en a de non lus)") : t("Commentaires")}
            icon={
              <span className="relative">
                <MessageSquare size={18} />
                {anyUnread && <span aria-hidden data-unread-dot className="absolute -top-1 -right-1 size-2 rounded-pill bg-accent ring-2 ring-bg" />}
              </span>
            }
            isSelected={panel === "comments"} onChange={(on) => setPanel(on ? "comments" : null)} />
          {(info.attachmentCount > 0 || panel === "attachments") && (
            <ToolButton label={t("Pièces jointes ({count})", { count: info.attachmentCount })} icon={<Paperclip size={18} />} isSelected={panel === "attachments"} onChange={(on) => setPanel(on ? "attachments" : null)} />
          )}
          {(!!layers.data?.rows.length || panel === "layers") && (
            <ToolButton label={t("Calques")} icon={<LayersIcon size={18} />} isSelected={panel === "layers"} onChange={(on) => setPanel(on ? "layers" : null)} />
          )}
          {(!!layers.data?.articles || panel === "articles") && (
            <ToolButton label={t("Articles")} icon={<Newspaper size={18} />} isSelected={panel === "articles"} onChange={(on) => setPanel(on ? "articles" : null)} />
          )}
          {(info.signatureCount > 0 || panel === "signatures") && (
            <ToolButton label={t("Signatures ({count})", { count: info.signatureCount })} icon={<ShieldCheck size={18} />} isSelected={panel === "signatures"} onChange={(on) => setPanel(on ? "signatures" : null)} />
          )}
          <ToolButton
            label={t("Recherche avancée")}
            shortcut="Ctrl+Maj+F"
            icon={<FileSearch size={18} />}
            isSelected={panel === "search"}
            onChange={(on) => (on ? openAdvanced() : setPanel(null))}
          />
        </Toolbar>
        )}
      </div>

      </div>

      {spelling && (
        <SpellDialog
          engine={engine}
          read={spellItems}
          onClose={(written, failed) => {
            setSpelling(false);
            if (failed) toast({ tone: "error", message: failed === 1 ? t("Un texte n'a pas pu être corrigé dans le document.") : t("{count} textes n'ont pas pu être corrigés dans le document.", { count: failed }) });
            else if (written) toast({ tone: "success", message: written === 1 ? t("Corrections écrites dans un texte du document.") : t("Corrections écrites dans {count} textes du document.", { count: written }) });
          }}
        />
      )}
      {cleaning && <CleanDialog engine={engine} info={info} onDone={onProtected} onClose={() => setCleaning(false)} />}
      {compressing && <CompressDialog engine={engine} info={info} onDone={onProtected} onClose={() => setCompressing(false)} />}
      {formEd.dialog && <FieldPropsDialog key={`${formEd.dialog.page}-${formEd.dialog.index}`} props={formEd.dialog.props} onSubmit={formEd.submitProps} onClose={formEd.closeDialog} />}
      {linkDraft && (
        <LinkDialog
          pageCount={info.pageCount}
          current={linkDraft.page}
          existing={linkDraft.existing}
          busy={linkBusy}
          error={linkError}
          onSubmit={(target) => void editLink(target)}
          onDelete={linkDraft.existing ? () => void editLink(null) : undefined}
          onClose={() => setLinkDraft(null)}
        />
      )}
      {redactSearch && (
        <RedactSearchDialog
          engine={engine}
          info={info}
          onMark={(areas, count, hidden) => {
            addMarks(areas);
            toast({ tone: "info", message: [count === 1 ? t("1 occurrence marquée.") : t("{count} occurrences marquées.", { count }), hidden > 0 && t("Dont {count} dans une partie masquée par un rognage : elles seront supprimées aussi.", { count: hidden })].filter(Boolean).join(" ") });
          }}
          onClose={() => setRedactSearch(false)}
        />
      )}
      {redactConfirm && <RedactConfirmDialog zones={markCount} pages={redactMarks.size} busy={redactBusy} onConfirm={() => void applyRedaction()} onClose={() => setRedactConfirm(false)} />}
      {ocring && (
        <OcrDialog
          engine={engine}
          info={info}
          currentPage={page}
          onDone={(r, message, words) => {
            if (r.info) onPagesChanged(r.info);
            setPageHistory({ canUndo: r.canUndo, canRedo: r.canRedo });
            setTextUndo(r.canUndo);
            if (words > 0) setScannedClosed(true);
            toast({ tone: words > 0 ? "success" : "info", message, action: undoAction(r.canUndo) });
          }}
          onClose={() => setOcring(false)}
        />
      )}
      {scanning && (
        <ScanDialog
          engine={engine}
          info={info}
          currentPage={page}
          onDone={(r, message) => {
            if (r.info) onPagesChanged(r.info);
            setPageHistory({ canUndo: r.canUndo, canRedo: r.canRedo });
            setTextUndo(r.canUndo);
            toast({ tone: r.info ? "success" : "info", message, action: undoAction(!!r.info && r.canUndo) });
          }}
          onClose={() => setScanning(false)}
        />
      )}
      {stamping && (
        <StampsDialog
          engine={engine}
          info={info}
          onApplied={(r, message) => {
            if (r.info) onPagesChanged(r.info);
            setPageHistory({ canUndo: r.canUndo, canRedo: r.canRedo });
            setTextUndo(r.canUndo);
            toast({ tone: "success", message, action: undoAction(r.canUndo) });
          }}
          onBates={() => {
            setStamping(false);
            setBates(true);
          }}
          onClose={() => setStamping(false)}
        />
      )}
      {bates && (
        <BatesDialog
          engine={engine}
          info={info}
          onApplied={(r, message) => {
            if (r.info) onPagesChanged(r.info);
            setPageHistory({ canUndo: r.canUndo, canRedo: r.canRedo });
            setTextUndo(r.canUndo);
            toast({ tone: "success", message, action: undoAction(r.canUndo) });
          }}
          onClose={() => setBates(false)}
        />
      )}
      {protecting && <ProtectDialog engine={engine} info={info} onDone={onProtected} onClose={() => setProtecting(false)} />}
      {exportImage && <ExportImageDialog engine={engine} info={info} currentPage={page} chosen={exportImage.chosen} onClose={() => setExportImage(null)} />}
      {exportOffice && <ExportOfficeDialog format={exportOffice.format} engine={engine} info={info} currentPage={page} chosen={exportOffice.chosen} onRecognize={canEditContent ? () => setOcring(true) : undefined} onClose={() => setExportOffice(null)} />}
      {certPlace && (
        <CertSignDialog
          engine={engine}
          info={info}
          place={certPlace}
          author={author}
          drawn={sigs.signature ?? null}
          onDone={(i, s) => {
            onProtected(i, s);
            onToolChange("select");
          }}
          onClose={() => setCertPlace(null)}
        />
      )}
      {stampDialog && (
        <CustomStampDialog
          stamp={stampDialog.stamp}
          author={author}
          file={info.name}
          onClose={() => setStampDialog(null)}
          onSave={async (s) => {
            const id = await engine.saveCustomStamp(s);
            await loadMyStamps();
            setMyStampId(id);
          }}
        />
      )}
      {sigDialog && (
        <SignatureDialog
          kind={sigDialog.kind}
          initialName={author}
          onClose={() => setSigDialog(null)}
          onSave={async (method, data, font) => {
            await saveSignature(sigDialog.kind, data, method, font);
            const s = await engine.signature(sigDialog.kind);
            if (s) sigDialog.then?.(s);
          }}
        />
      )}
      {confirmUrl && (
        <Dialog
          title={t("Ouvrir ce lien ?")}
          size="sm"
          isOpen
          onOpenChange={(o) => !o && setConfirmUrl(null)}
          footer={(close) => (
            <>
              <Button onPress={close}>{t("Annuler")}</Button>
              <Button
                variant="primary"
                autoFocus
                onPress={() => {
                  const url = confirmUrl;
                  close();
                  engine.openUrl(url).catch(() => toast({ tone: "error", message: t("Ce lien n'a pas pu être ouvert.") }));
                }}
              >
                {t("Ouvrir")}
              </Button>
            </>
          )}
        >
          <div className="flex flex-col gap-2">
            <p className="text-base">
              {confirmUrl.toLowerCase().startsWith("mailto:") ? t("Le document propose d'écrire un e-mail avec votre messagerie :") : t("Le document propose d'ouvrir cette adresse dans votre navigateur :")}
            </p>
            <p className="rounded-md bg-surface px-2 py-1.5 font-mono text-sm break-all">{confirmUrl}</p>
            {!/^(https?:|mailto:)/i.test(confirmUrl) && <p className="text-sm text-danger">{t("Ce type d'adresse n'est pas autorisé et ne sera pas ouvert.")}</p>}
          </div>
        </Dialog>
      )}
    </div>
  );
}
