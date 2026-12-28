/** Phase 2, « Champs de formulaire » : créer (rectangle ou clic), déplacer, redimensionner, aligner,
 *  ordonner, régler et supprimer les champs à remplir. Les champs sont désignés par leur rang dans
 *  la page : tant qu'une action qui change les rangs est en cours, les autres attendent. */
import { Button, Checkbox, Dialog, IconButton, Menu, MenuItem, MenuSection, MenuTrigger, msg, NumberField, Select, t, TextField, ToolbarSeparator } from "@pdfreader/ui";
import { clsx } from "clsx";
import { AlignStartVertical, CircleDot, CopyPlus, List, QrCode, Signature, SlidersHorizontal, ScanSearch, SquareCheck, SquareChevronDown, TextCursorInput, Trash2, Undo2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import type { BarcodeSettings, Box, DocInfo, EngineClient, Field, FormFieldKind, FormFieldProps, FormOp, Rotation, UnreadBarcode } from "./engine";
import { rotateBox, rotationTransform, unrotatePoint } from "./layout";
import { cursorOf, dragRect, type Handle, HANDLES, unrotateDelta } from "./PageImagesLayer";

export const FORM_KINDS: { id: FormFieldKind; label: string; icon: React.ReactNode; size: [number, number] }[] = [
  { id: "text", label: msg("Champ de texte"), icon: <TextCursorInput size={16} />, size: [160, 20] },
  { id: "checkbox", label: msg("Case à cocher"), icon: <SquareCheck size={16} />, size: [14, 14] },
  { id: "radio", label: msg("Bouton radio"), icon: <CircleDot size={16} />, size: [14, 14] },
  { id: "combo", label: msg("Liste déroulante"), icon: <SquareChevronDown size={16} />, size: [160, 20] },
  { id: "list", label: msg("Liste à choix visibles"), icon: <List size={16} />, size: [160, 60] },
  { id: "signature", label: msg("Emplacement de signature"), icon: <Signature size={16} />, size: [180, 40] },
  { id: "barcode", label: msg("Code-barres"), icon: <QrCode size={16} />, size: [90, 90] },
];
/** Début du nom proposé pour un nouveau champ. */
const BASES: Record<FormFieldKind, string> = {
  text: msg("Texte"),
  checkbox: msg("Case"),
  radio: msg("Choix"),
  combo: msg("Liste"),
  list: msg("Liste"),
  signature: msg("Signature"),
  barcode: msg("Code-barres"),
};
const kindLabel = (f: Field) => t(FORM_KINDS.find((x) => x.id === f.kind)?.label ?? msg("Bouton"));

export type Arrange = "left" | "center" | "right" | "top" | "middle" | "bottom" | "width" | "height" | "spreadH" | "spreadV";

/** Cadres (page telle qu'affichée) rangés sur le premier. */
export function arrange(boxes: Box[], how: Arrange): Box[] {
  const ref = boxes[0];
  if (!ref) return boxes;
  const [X, Y, W, H] = ref;
  if (how === "spreadH" || how === "spreadV") {
    // Espaces égaux entre les deux champs extrêmes.
    const a = how === "spreadH" ? 0 : 1;
    const order = boxes.map((_, i) => i).sort((i, j) => boxes[i]![a]! - boxes[j]![a]!);
    const first = boxes[order[0]!]!;
    const last = boxes[order.at(-1)!]!;
    const used = boxes.reduce((s, b) => s + b[a + 2]!, 0);
    const gap = (last[a]! + last[a + 2]! - first[a]! - used) / Math.max(1, boxes.length - 1);
    const out = boxes.map((b) => [...b] as Box);
    let at = first[a]!;
    for (const i of order) {
      out[i]![a] = at;
      at += boxes[i]![a + 2]! + gap;
    }
    return out;
  }
  return boxes.map(([x, y, w, h]): Box => {
    switch (how) {
      case "left":
        return [X, y, w, h];
      case "center":
        return [X + (W - w) / 2, y, w, h];
      case "right":
        return [X + W - w, y, w, h];
      case "top":
        return [x, Y, w, h];
      case "middle":
        return [x, Y + (H - h) / 2, w, h];
      case "bottom":
        return [x, Y + H - h, w, h];
      case "width":
        return [x, y, W, h];
      case "height":
        return [x, y, w, H];
    }
  });
}

/** Ordre de lecture : par lignes, de haut en bas puis de gauche à droite. */
export function readingOrder(items: { index: number; box: Box }[]): number[] {
  const mid = (b: Box) => b[1] + b[3] / 2;
  const left = [...items].sort((a, b) => mid(a.box) - mid(b.box));
  const out: number[] = [];
  while (left.length) {
    const first = left[0]!;
    const n = left.findIndex((i) => mid(i.box) - mid(first.box) > Math.max(4, Math.min(first.box[3], i.box[3]) / 2));
    out.push(...left.splice(0, n < 0 ? left.length : n).sort((a, b) => a.box[0] - b.box[0]).map((i) => i.index));
  }
  return out;
}

const opposite = (r: Rotation) => ((360 - r) % 360) as Rotation;

/** Message d'une erreur du moteur. */
function reason(m: string): string {
  if (m.includes("name_taken")) return t("Un autre champ porte déjà ce nom.");
  if (m.includes("bad_name")) return t("Nom refusé : il ne peut être ni vide ni contenir de point. S'il en contient déjà un, seule la fin peut changer.");
  if (m.includes("export_taken")) return t("Un autre bouton du groupe a déjà cette valeur.");
  if (m.includes("bad_export")) return t("Valeur refusée : elle ne peut pas être vide, ni « Off », ni contenir de caractères non latins.");
  if (m.includes("signed_field")) return t("Ce champ contient une signature numérique : le modifier la rendrait non valide.");
  if (m.includes("unsupported_field")) return t("Les boutons d'action ne se règlent pas ici : ils peuvent seulement être déplacés ou supprimés.");
  if (m.includes("xfa")) return t("Ce formulaire est au format XFA : ses champs ne peuvent pas être modifiés ici.");
  if (m.includes("encrypted")) return t("Ce document est protégé par un mot de passe : retirez d'abord la protection (Protéger), modifiez les champs, puis protégez-le de nouveau.");
  if (m.includes("modify_forbidden")) return t("L'auteur de ce document interdit d'en modifier le contenu.");
  if (m.includes("field_not_found")) return t("Ce champ n'a pas été retrouvé dans la page : choisissez-le de nouveau.");
  return t("Le champ n'a pas pu être modifié : {detail}", { detail: m });
}

/** Pourquoi un code-barres ne se lira pas. */
export function barcodeMessage(u: UnreadBarcode): string {
  return u.problem === "small"
    ? t("Le code-barres « {name} » contient beaucoup de texte pour sa taille : une fois imprimé, il risque de ne pas se lire. Agrandissez-le, ou codez moins de champs.", { name: u.name })
    : t("Le code-barres « {name} » contient trop de texte : il n'est pas dessiné. Codez moins de champs, ou choisissez le code QR.", { name: u.name });
}

type Sel = { page: number; indexes: number[] };

export function useFormEditor(p: {
  engine: EngineClient;
  info: DocInfo;
  active: boolean;
  rotation: Rotation;
  notify: (tone: "success" | "error" | "info", message: string, undoable: boolean) => void;
  onChanged: (info: DocInfo) => void;
  onHistory: (canUndo: boolean, canRedo: boolean) => void;
  undo: () => Promise<void>;
  /** Montre une page (détection dans tout le document). */
  goTo: (page: number) => void;
}) {
  const latest = useRef(p);
  latest.current = p;
  const { engine, info } = p;
  const [pages, setPagesState] = useState<Map<number, Field[]>>(() => new Map());
  const [sel, setSelState] = useState<Sel | null>(null);
  const [draw, setDraw] = useState<FormFieldKind | null>(null);
  const [busy, setBusy] = useState(0);
  const [dialog, setDialog] = useState<{ page: number; index: number; props: FormFieldProps } | null>(null);
  // État le plus récent, sans attendre un rendu (actions rapprochées).
  const pagesRef = useRef(pages);
  const selRef = useRef(sel);
  const gen = useRef(info.generation);
  const queue = useRef<Promise<unknown>>(Promise.resolve());
  /** Actions en cours qui changent le rang des champs. */
  const reshaping = useRef(0);
  const nudged = useRef<{ page: number; timer: number; rects: Map<number, Box> } | null>(null);
  const setPages = (m: Map<number, Field[]>) => {
    pagesRef.current = m;
    setPagesState(m);
  };
  const setSel = (s: Sel | null) => {
    selRef.current = s && s.indexes.length ? s : null;
    setSelState(selRef.current);
  };
  const reset = useCallback(() => {
    if (nudged.current) window.clearTimeout(nudged.current.timer);
    nudged.current = null;
    setPages(new Map());
    setSel(null);
  }, []);
  // Le document a changé autrement (annuler, pages…) : tout est à relire.
  useEffect(() => {
    if (gen.current === info.generation) return;
    gen.current = info.generation;
    reset();
    setDialog(null);
  }, [info.generation, reset]);

  const load = useCallback(
    async (page: number) => {
      const g = gen.current;
      const r = await engine.formEdit(info.id, page, null, null).catch(() => null);
      if (r && g === gen.current && !pagesRef.current.has(page)) setPages(new Map(pagesRef.current).set(page, r.fields));
    },
    [engine, info.id],
  );

  /** Met une modification en file ; renvoie l'erreur du moteur, ou null. */
  const run = (page: number, op: FormOp, o: { message?: string; quiet?: boolean } = {}): Promise<string | null> => {
    const reshapes = op.kind !== "place" && op.kind !== "update";
    if (reshapes) reshaping.current++;
    setBusy((n) => n + 1);
    const job = queue.current.then(async () => {
      try {
        const r = await engine.formEdit(info.id, page, op, null);
        if (r.info) {
          gen.current = r.info.generation;
          latest.current.onChanged(r.info);
        }
        // Un déplacement au clavier pas encore écrit reste affiché.
        const n = nudged.current?.page === page ? nudged.current.rects : null;
        setPages(new Map([[page, n ? r.fields.map((f) => (n.has(f.index) ? { ...f, rect: n.get(f.index)! } : f)) : r.fields]]));
        if (reshapes) setSel({ page, indexes: r.selected });
        latest.current.onHistory(r.canUndo, r.canRedo);
        if (o.message) latest.current.notify("success", o.message, r.canUndo);
        if (r.unread[0]) latest.current.notify("info", barcodeMessage(r.unread[0]), false);
        return null;
      } catch (e) {
        const m = String(e);
        if (!o.quiet) {
          latest.current.notify("error", reason(m), false);
          // L'affichage peut être en avance sur le document : relu.
          reset();
        }
        return m;
      } finally {
        if (reshapes) reshaping.current--;
        setBusy((n) => n - 1);
      }
    });
    queue.current = job;
    return job;
  };

  const fieldsOf = (page: number) => pagesRef.current.get(page) ?? [];
  const chosen = () => {
    const s = selRef.current;
    if (!s) return [];
    // Dans l'ordre du choix : le premier sert de modèle aux alignements.
    return s.indexes.map((i) => fieldsOf(s.page).find((f) => f.index === i)).filter((f): f is Field => !!f);
  };
  const show = (page: number, rects: Map<number, Box>) =>
    setPages(new Map(pagesRef.current).set(page, fieldsOf(page).map((f) => (rects.has(f.index) ? { ...f, rect: rects.get(f.index)! } : f))));
  const place = (page: number, rects: Map<number, Box>) => {
    if (reshaping.current || !rects.size) return;
    show(page, rects);
    void run(page, { kind: "place", items: [...rects] });
  };
  /** Les flèches répétées ne font qu'une modification. */
  const flush = () => {
    const n = nudged.current;
    if (!n) return;
    nudged.current = null;
    window.clearTimeout(n.timer);
    place(n.page, n.rects);
  };
  const flushRef = useRef(flush);
  flushRef.current = flush;
  const nudge = (sx: number, sy: number) => {
    const s = selRef.current;
    if (!s || reshaping.current) return;
    const [dx, dy] = unrotateDelta(sx, sy, latest.current.rotation);
    if (nudged.current) window.clearTimeout(nudged.current.timer);
    const rects = new Map(chosen().map((f): [number, Box] => [f.index, [f.rect[0] + dx, f.rect[1] + dy, f.rect[2], f.rect[3]]]));
    show(s.page, rects);
    nudged.current = { page: s.page, rects, timer: window.setTimeout(() => flushRef.current(), 350) };
  };

  const select = (page: number, indexes: number[]) => {
    flush();
    setSel({ page, indexes });
  };
  const create = (page: number, kind: FormFieldKind, rect: Box) => {
    flush();
    if (reshaping.current) return Promise.resolve(null);
    setDraw(null);
    return run(page, { kind: "add", field: kind, rect, base: t(BASES[kind]), choice: t("Option") });
  };
  /** Repère les espaces à remplir de la page (`null` : tout le document) et en fait des champs. */
  const detect = (page: number | null): Promise<void> => {
    flush();
    if (reshaping.current) return Promise.resolve();
    setDraw(null);
    reshaping.current++;
    setBusy((n) => n + 1);
    const job = queue.current.then(async () => {
      const { notify, onChanged, onHistory, goTo } = latest.current;
      try {
        const bases = Object.fromEntries(Object.entries(BASES).map(([k, v]) => [k, t(v)])) as Record<FormFieldKind, string>;
        const r = await engine.formDetect(info.id, page, bases, t("Option"));
        if (!r.info) {
          notify(
            "info",
            r.scan
              ? t("Cette page est une image : ses lignes et ses cases ne peuvent pas être lues. Tracez les champs à la main.")
              : page === null
                ? t("Aucun nouvel espace à remplir repéré dans ce document.")
                : t("Aucun nouvel espace à remplir repéré dans cette page."),
            false,
          );
          return;
        }
        gen.current = r.info.generation;
        onChanged(r.info);
        setPages(new Map([[r.page, r.fields]]));
        setSel({ page: r.page, indexes: r.selected });
        onHistory(r.canUndo, r.canRedo);
        if (page === null) goTo(r.page);
        notify(
          "success",
          r.count === 1
            ? t("1 champ créé. Vérifiez-le avant d'enregistrer.")
            : r.pages > 1
              ? t("{count} champs créés dans {pages} pages. Vérifiez-les avant d'enregistrer.", { count: r.count, pages: r.pages })
              : t("{count} champs créés. Vérifiez-les avant d'enregistrer.", { count: r.count }),
          r.canUndo,
        );
      } catch (e) {
        notify("error", reason(String(e)), false);
        reset();
      } finally {
        reshaping.current--;
        setBusy((n) => n - 1);
      }
    });
    queue.current = job;
    return job;
  };
  const duplicate = () => {
    flush();
    const s = selRef.current;
    if (s?.indexes.length === 1 && !reshaping.current) void run(s.page, { kind: "duplicate", index: s.indexes[0]! });
  };
  const remove = () => {
    flush();
    const s = selRef.current;
    if (!s || reshaping.current) return;
    const n = s.indexes.length;
    void run(s.page, { kind: "delete", indexes: s.indexes }, { message: n === 1 ? t("Champ supprimé.") : t("{count} champs supprimés.", { count: n }) });
  };
  const align = (how: Arrange) => {
    flush();
    const s = selRef.current;
    const list = chosen();
    if (!s || list.length < 2) return;
    const [pw, ph] = info.pages[s.page] ?? [612, 792];
    const rot = latest.current.rotation;
    const turned = rot === 90 || rot === 270;
    const out = arrange(list.map((f) => rotateBox(f.rect, pw, ph, rot)), how);
    place(s.page, new Map(list.map((f, i): [number, Box] => [f.index, rotateBox(out[i]!, turned ? ph : pw, turned ? pw : ph, opposite(rot))])));
  };
  const order = (how: "first" | "earlier" | "later" | "last" | "reading") => {
    flush();
    const s = selRef.current;
    const page = s?.page;
    if (page === undefined || reshaping.current) return;
    const all = fieldsOf(page).map((f) => f.index);
    const picked = all.filter((i) => s!.indexes.includes(i));
    const rest = all.filter((i) => !s!.indexes.includes(i));
    let next: number[];
    if (how === "reading") {
      const [pw, ph] = info.pages[page] ?? [612, 792];
      next = readingOrder(fieldsOf(page).map((f) => ({ index: f.index, box: rotateBox(f.rect, pw, ph, latest.current.rotation) })));
    } else {
      const at = rest.filter((i) => i < picked[0]!).length;
      const to = how === "first" ? 0 : how === "last" ? rest.length : Math.min(rest.length, Math.max(0, at + (how === "earlier" ? -1 : 1)));
      next = [...rest.slice(0, to), ...picked, ...rest.slice(to)];
    }
    if (next.every((v, i) => v === all[i])) return;
    // Les rangs changent : le choix suit les champs.
    const keep = s!.indexes.map((i) => all[next.indexOf(i)]!);
    void run(page, { kind: "order", indexes: next }).then((err) => {
      if (!err) setSel({ page, indexes: keep });
    });
  };
  const openProps = async (page?: number, index?: number) => {
    flush();
    const s = selRef.current;
    const at = page !== undefined && index !== undefined ? { page, index } : s?.indexes.length === 1 ? { page: s.page, index: s.indexes[0]! } : null;
    if (!at) return;
    await queue.current;
    const r = await engine.formEdit(info.id, at.page, null, at.index).catch(() => null);
    if (r?.props) setDialog({ ...at, props: r.props });
    else latest.current.notify("error", reason("unsupported_field"), false);
  };
  const submitProps = async (props: FormFieldProps): Promise<string | null> => {
    if (!dialog) return null;
    const err = await run(dialog.page, { kind: "update", index: dialog.index, props }, { quiet: true });
    if (!err) setDialog(null);
    return err;
  };
  const undo = async () => {
    flush();
    await queue.current;
    await latest.current.undo();
  };

  useEffect(() => {
    if (p.active) {
      // Des commentaires ont pu changer les rangs depuis la dernière fois.
      setPages(new Map());
      return;
    }
    flushRef.current();
    setSel(null);
    setDraw(null);
  }, [p.active]);

  /** Touches de l'outil ; vrai si la touche a servi. */
  const onKey = (e: KeyboardEvent, inDoc: boolean, page: number): boolean => {
    const s = selRef.current;
    if (e.ctrlKey && !e.shiftKey && !e.altKey) {
      if (e.key.toLowerCase() === "z") void undo();
      else if (e.key.toLowerCase() === "a" && inDoc) select(s?.page ?? page, fieldsOf(s?.page ?? page).map((f) => f.index));
      else return false;
      return true;
    }
    if (e.ctrlKey || e.altKey || e.metaKey) return false;
    if (e.key === "Escape" && draw) {
      setDraw(null);
      return true;
    }
    if (!s) return false;
    const step = e.shiftKey ? 10 : 1;
    const moves: Record<string, [number, number]> = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] };
    const mv = moves[e.key];
    if (e.key === "Delete" || e.key === "Backspace") remove();
    else if (e.key === "Escape") select(s.page, []);
    else if (mv && inDoc) nudge(mv[0], mv[1]);
    else return false;
    return true;
  };

  return { pages, sel, draw, setDraw, busy, dialog, closeDialog: () => setDialog(null), submitProps, load, reset, select, create, detect, place, duplicate, remove, align, order, openProps, undo, onKey, selected: chosen() };
}

export type FormEditor = ReturnType<typeof useFormEditor>;

/** Commandes de l'outil, dans la barre de réglages. */
export function FormBar({ ed, canUndo, page, pages, onAddCentered }: { ed: FormEditor; canUndo: boolean; page: number; pages: number; onAddCentered: (kind: FormFieldKind) => void }) {
  const n = ed.selected.length;
  const one = n === 1 ? ed.selected[0]! : null;
  const hint = ed.draw
    ? t("Tracez un rectangle dans la page, ou cliquez pour une taille habituelle.")
    : one?.kind === "radio"
      ? t("« Ajouter un choix » crée un autre bouton du même groupe.")
      : n
        ? t("Glissez le champ ou ses poignées ; double-clic pour le régler.")
        : t("Choisissez un type de champ, ou laissez « Détecter » repérer les lignes et les cases à remplir.");
  return (
    <div className="flex min-w-0 items-center gap-1" data-form-bar aria-busy={ed.busy > 0}>
      {FORM_KINDS.map((k) => (
        <IconButton
          key={k.id}
          label={t(k.label)}
          icon={k.icon}
          size="sm"
          variant={ed.draw === k.id ? "secondary" : "ghost"}
          aria-pressed={ed.draw === k.id}
          onPress={(e) => {
            // Au clavier, pas de rectangle à tracer : le champ est posé au milieu de la vue.
            if (e.pointerType === "keyboard" || e.pointerType === "virtual") onAddCentered(k.id);
            else ed.setDraw(ed.draw === k.id ? null : k.id);
          }}
        />
      ))}
      <ToolbarSeparator />
      {pages > 1 ? (
        <MenuTrigger>
          <Button size="sm" variant="ghost" icon={<ScanSearch size={16} />} isDisabled={ed.busy > 0}>
            {t("Détecter")}
          </Button>
          <Menu aria-label={t("Détecter")}>
            <MenuItem id="page" onAction={() => void ed.detect(page)}>
              {t("Dans cette page")}
            </MenuItem>
            <MenuItem id="all" onAction={() => void ed.detect(null)}>
              {t("Dans tout le document")}
            </MenuItem>
          </Menu>
        </MenuTrigger>
      ) : (
        <Button size="sm" variant="ghost" icon={<ScanSearch size={16} />} onPress={() => void ed.detect(page)} isDisabled={ed.busy > 0}>
          {t("Détecter")}
        </Button>
      )}
      <Button size="sm" variant="ghost" icon={<SlidersHorizontal size={16} />} onPress={() => void ed.openProps()} isDisabled={!one}>
        {t("Régler…")}
      </Button>
      <MenuTrigger>
        <Button size="sm" variant="ghost" icon={<AlignStartVertical size={16} />} isDisabled={!n}>
          {t("Disposer")}
        </Button>
        <Menu aria-label={t("Disposer")} disabledKeys={[...(n < 2 ? ["left", "center", "right", "top", "middle", "bottom", "width", "height"] : []), ...(n < 3 ? ["spreadH", "spreadV"] : [])]}>
          <MenuSection title={t("Aligner sur le premier champ choisi")}>
            {(
              [
                ["left", t("À gauche")],
                ["center", t("Au centre")],
                ["right", t("À droite")],
                ["top", t("En haut")],
                ["middle", t("Au milieu")],
                ["bottom", t("En bas")],
                ["width", t("Même largeur")],
                ["height", t("Même hauteur")],
                ["spreadH", t("Espacer également en largeur")],
                ["spreadV", t("Espacer également en hauteur")],
              ] as [Arrange, string][]
            ).map(([id, label]) => (
              <MenuItem key={id} id={id} onAction={() => ed.align(id)}>
                {label}
              </MenuItem>
            ))}
          </MenuSection>
          <MenuSection title={t("Ordre de passage avec Tab")}>
            <MenuItem id="first" onAction={() => ed.order("first")}>
              {t("En premier")}
            </MenuItem>
            <MenuItem id="earlier" onAction={() => ed.order("earlier")}>
              {t("Plus tôt")}
            </MenuItem>
            <MenuItem id="later" onAction={() => ed.order("later")}>
              {t("Plus tard")}
            </MenuItem>
            <MenuItem id="last" onAction={() => ed.order("last")}>
              {t("En dernier")}
            </MenuItem>
            <MenuItem id="reading" onAction={() => ed.order("reading")}>
              {t("Tous les champs : de haut en bas")}
            </MenuItem>
          </MenuSection>
        </Menu>
      </MenuTrigger>
      <Button size="sm" variant="ghost" icon={<CopyPlus size={16} />} onPress={ed.duplicate} isDisabled={!one}>
        {one?.kind === "radio" ? t("Ajouter un choix") : t("Dupliquer")}
      </Button>
      <Button size="sm" variant="ghost" icon={<Trash2 size={16} />} onPress={ed.remove} isDisabled={!n}>
        {t("Supprimer")}
      </Button>
      <Button size="sm" variant="ghost" icon={<Undo2 size={16} />} onPress={() => void ed.undo()} isDisabled={!canUndo || ed.busy > 0}>
        {t("Annuler")}
      </Button>
      <span className="min-w-0 truncate text-sm text-muted" title={hint}>
        {hint}
      </span>
    </div>
  );
}

type Drag =
  | { kind: "move"; index: number; handle: Handle | null; x0: number; y0: number; from: Map<number, Box>; rects: Map<number, Box>; moved: boolean; toggle: boolean }
  | { kind: "area"; a: [number, number]; b: [number, number]; x0: number; y0: number; moved: boolean; add: boolean };

/** Cadres des champs de la page : choisir (Maj : plusieurs), déplacer, redimensionner, tracer. */
export function FormFieldsLayer({ ed, page, k, rotation, size }: { ed: FormEditor; page: number; k: number; rotation: Rotation; size: [number, number] }) {
  const fields = ed.pages.get(page) ?? [];
  const selected = ed.sel?.page === page ? ed.sel.indexes : [];
  const layer = useRef<HTMLDivElement>(null);
  const dragRef = useRef<Drag | null>(null);
  const [drag, setDragState] = useState<Drag | null>(null);
  const setDrag = (v: Drag | null) => {
    dragRef.current = v;
    setDragState(v);
  };
  // Échap pendant un glisser : rien ne change.
  const dragging = !!drag;
  useEffect(() => {
    if (!dragging) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopImmediatePropagation();
      setDrag(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [dragging]);

  const W = size[0] * k;
  const H = size[1] * k;
  const capture = (e: React.PointerEvent) => {
    try {
      (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    } catch {
      // Pointeur déjà relâché (clic très bref).
    }
  };
  /** Point de l'écran → page non tournée, en points. */
  const at = (e: React.PointerEvent): [number, number] => {
    const b = layer.current!.getBoundingClientRect();
    const [x, y] = unrotatePoint(e.clientX - b.left, e.clientY - b.top, W, H, rotation);
    return [Math.min(size[0], Math.max(0, x / k)), Math.min(size[1], Math.max(0, y / k))];
  };
  const startMove = (e: React.PointerEvent, index: number, handle: Handle | null) => {
    if (e.button !== 0 || ed.draw) return;
    e.stopPropagation();
    capture(e);
    // Un champ hors du choix se déplace seul ; sinon tous les champs choisis suivent.
    const group = handle || !selected.includes(index) ? [index] : selected;
    const from = new Map(fields.filter((f) => group.includes(f.index)).map((f): [number, Box] => [f.index, f.rect]));
    setDrag({ kind: "move", index, handle, x0: e.clientX, y0: e.clientY, from, rects: from, moved: false, toggle: e.shiftKey || e.ctrlKey });
  };
  const startArea = (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    capture(e);
    const a = at(e);
    setDrag({ kind: "area", a, b: a, x0: e.clientX, y0: e.clientY, moved: false, add: e.shiftKey || e.ctrlKey });
  };
  const move = (e: React.PointerEvent) => {
    const d = dragRef.current;
    if (!d) return;
    e.stopPropagation();
    const sx = e.clientX - d.x0;
    const sy = e.clientY - d.y0;
    if (!d.moved && Math.hypot(sx, sy) <= 3) return;
    if (d.kind === "area") return setDrag({ ...d, moved: true, b: at(e) });
    const [dx, dy] = unrotateDelta(sx, sy, rotation);
    // Cases et boutons radio : carrés, sauf avec Maj.
    const square = d.handle && ["checkbox", "radio"].includes(fields.find((f) => f.index === d.index)?.kind ?? "") && !e.shiftKey;
    setDrag({ ...d, moved: true, rects: new Map([...d.from].map(([i, r]): [number, Box] => [i, dragRect(r, d.handle, dx / k, dy / k, !square)])) });
  };
  const end = (e: React.PointerEvent) => {
    const d = dragRef.current;
    setDrag(null);
    if (!d) return;
    e.stopPropagation();
    if (d.kind === "move") {
      if (d.moved) {
        if (!selected.includes(d.index)) ed.select(page, [d.index]);
        ed.place(page, d.rects);
      } else if (d.toggle) ed.select(page, selected.includes(d.index) ? selected.filter((i) => i !== d.index) : [...selected, d.index]);
      else ed.select(page, [d.index]);
      return;
    }
    const box: Box = [Math.min(d.a[0], d.b[0]), Math.min(d.a[1], d.b[1]), Math.abs(d.a[0] - d.b[0]), Math.abs(d.a[1] - d.b[1])];
    if (ed.draw) {
      const [w, h] = FORM_KINDS.find((x) => x.id === ed.draw)!.size;
      const drawn = d.moved && box[2] >= 6 && box[3] >= 6;
      void ed.create(page, ed.draw, drawn ? box : [d.a[0], d.a[1] - h / 2, w, h]);
      return;
    }
    // Rectangle dans le vide : tous les champs qu'il touche.
    const hit = d.moved ? fields.filter((f) => f.rect[0] < box[0] + box[2] && f.rect[0] + f.rect[2] > box[0] && f.rect[1] < box[1] + box[3] && f.rect[1] + f.rect[3] > box[1]).map((f) => f.index) : [];
    ed.select(page, d.add ? [...selected, ...hit.filter((i) => !selected.includes(i))] : hit);
  };
  const cancel = () => setDrag(null);

  const shown = (f: Field): Box => (drag?.kind === "move" ? (drag.rects.get(f.index) ?? f.rect) : f.rect);
  const only = selected.length === 1 ? fields.find((f) => f.index === selected[0]) : undefined;
  const area = drag?.kind === "area" && drag.moved ? drag : null;
  return (
    <div
      ref={layer}
      data-form-layer
      className={clsx("absolute top-0 left-0 z-(--z-annotation) origin-top-left touch-none", ed.draw && "cursor-crosshair")}
      style={{ width: W, height: H, transform: rotationTransform(rotation, W, H) }}
      onPointerDown={startArea}
      onPointerMove={move}
      onPointerUp={end}
      onPointerCancel={cancel}
      onClick={(e) => e.stopPropagation()}
    >
      {fields.map((f, i) => {
        const [x, y, w, h] = shown(f);
        const on = selected.includes(f.index);
        return (
          <div
            key={f.index}
            role="button"
            tabIndex={0}
            data-form-field={f.index}
            aria-label={t("{kind} « {name} », champ {n} sur {count}", { kind: kindLabel(f), name: f.kind === "radio" ? `${f.name} : ${f.exportValue}` : f.name, n: i + 1, count: fields.length })}
            aria-pressed={on}
            title={f.name}
            className={clsx(
              "focus-ring absolute rounded-[2px]",
              on ? "bg-accent/15 outline-2 outline-accent" : "bg-accent/10 outline-1 outline-accent/60 outline-dashed hover:outline-accent",
              ed.draw ? "pointer-events-none" : on ? "cursor-move" : "cursor-pointer",
            )}
            style={{ left: x * k, top: y * k, width: w * k, height: h * k }}
            onPointerDown={(e) => startMove(e, f.index, null)}
            onDoubleClick={() => void ed.openProps(page, f.index)}
            onKeyDown={(e) => {
              if (e.key !== "Enter" && e.key !== " ") return;
              e.preventDefault();
              e.stopPropagation();
              if (e.key === "Enter" && on && selected.length === 1) void ed.openProps(page, f.index);
              else if (e.shiftKey) ed.select(page, on ? selected.filter((j) => j !== f.index) : [...selected, f.index]);
              else ed.select(page, [f.index]);
            }}
          >
            {fields.length > 1 && (
              <span aria-hidden className="pointer-events-none absolute -top-2 -left-2 min-w-4 rounded-full bg-accent px-1 text-center text-[10px] leading-4 text-on-accent">
                {i + 1}
              </span>
            )}
          </div>
        );
      })}
      {area && (
        <div
          aria-hidden
          className="pointer-events-none absolute border border-accent bg-accent/15"
          style={{ left: Math.min(area.a[0], area.b[0]) * k, top: Math.min(area.a[1], area.b[1]) * k, width: Math.abs(area.a[0] - area.b[0]) * k, height: Math.abs(area.a[1] - area.b[1]) * k }}
        />
      )}
      {only &&
        !ed.draw &&
        HANDLES.map((hd) => {
          const r = shown(only);
          return (
            <div
              key={hd.join()}
              aria-hidden
              data-form-handle={hd.join()}
              className="absolute size-2.5 -translate-1/2 rounded-[2px] border border-accent bg-bg forced-colors:border-[Highlight]"
              style={{ left: (r[0] + (r[2] * (hd[0] + 1)) / 2) * k, top: (r[1] + (r[3] * (hd[1] + 1)) / 2) * k, cursor: cursorOf(hd, rotation) }}
              onPointerDown={(e) => startMove(e, only.index, hd)}
            />
          );
        })}
    </div>
  );
}

/** Réglages d'un champ. */
export function FieldPropsDialog({ props, onSubmit, onClose }: { props: FormFieldProps; onSubmit: (p: FormFieldProps) => Promise<string | null>; onClose: () => void }) {
  const [p, setP] = useState(props);
  const [options, setOptions] = useState(props.options.join("\n"));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const set = (patch: Partial<FormFieldProps>) => {
    setError(null);
    setP((o) => ({ ...o, ...patch }));
  };
  const text = p.field === "text";
  const choices = p.field === "combo" || p.field === "list";
  const button = p.field === "checkbox" || p.field === "radio";
  const list = options.split("\n").map((o) => o.trim()).filter(Boolean);
  const combOk = p.maxLen > 0 && !p.multiline && !p.password;
  const code = p.barcode;
  const setCode = (patch: Partial<BarcodeSettings>) => code && set({ barcode: { ...code, ...patch } });
  const codeOk = !code || code.foreign || (code.fixed === null ? code.fields.length > 0 : code.fixed.trim() !== "");
  const valid = codeOk && p.name.trim() !== "" && (!button || p.export.trim() !== "") && (!choices || list.length > 0);
  const nameError = error && /name_taken|bad_name/.test(error);
  const exportError = error && /export/.test(error);
  const submit = async () => {
    if (!valid || busy) return;
    setBusy(true);
    const err = await onSubmit({ ...p, options: list, comb: p.comb && combOk });
    // Réussi : la fenêtre est déjà fermée.
    if (err) {
      setError(err);
      setBusy(false);
    }
  };
  return (
    <Dialog
      title={t("Réglages du champ")}
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => {
        if (!o && !busy) onClose();
      }}
      footer={(close) => (
        <>
          <Button onPress={close} isDisabled={busy}>
            {t("Annuler")}
          </Button>
          <Button variant="primary" onPress={() => void submit()} isPending={busy} isDisabled={!valid}>
            {t("Appliquer")}
          </Button>
        </>
      )}
    >
      <form
        className="flex flex-col gap-3 text-base"
        data-field-dialog
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <TextField
          label={p.field === "radio" ? t("Nom du groupe") : t("Nom")}
          value={p.name}
          onChange={(name) => set({ name })}
          autoFocus
          isDisabled={busy}
          isInvalid={!!nameError}
          errorMessage={nameError ? reason(error) : undefined}
        />
        <TextField label={t("Description")} description={t("Affichée au survol et lue par les lecteurs d'écran.")} value={p.label} onChange={(label) => set({ label })} isDisabled={busy} />
        {button && (
          <TextField
            label={p.field === "radio" ? t("Valeur de ce choix") : t("Valeur quand la case est cochée")}
            value={p.export}
            onChange={(v) => set({ export: v })}
            isDisabled={busy}
            isInvalid={!!exportError}
            errorMessage={exportError ? reason(error) : undefined}
          />
        )}
        {code && (
          <Select
            label={t("Sorte de code")}
            selectedKey={code.symbology}
            onSelectionChange={(v) => setCode({ symbology: v as BarcodeSettings["symbology"] })}
            isDisabled={busy}
            options={[
              { id: "qr", label: t("Code QR (lu par les téléphones)") },
              { id: "pdf417", label: t("PDF417 (plus large que haut)") },
              { id: "dataMatrix", label: t("Data Matrix (le plus petit)") },
            ]}
          />
        )}
        {code?.foreign && <p className="text-sm text-muted">{t("Le contenu de ce code-barres a été réglé dans un autre logiciel : il est gardé tel quel.")}</p>}
        {code && !code.foreign && (
          <Select
            label={t("Contenu")}
            selectedKey={code.fixed === null ? "fields" : "fixed"}
            onSelectionChange={(v) => setCode({ fixed: v === "fields" ? null : (props.barcode?.fixed ?? "") })}
            isDisabled={busy}
            options={[
              { id: "fields", label: t("Ce qui est écrit dans les champs") },
              { id: "fixed", label: t("Un texte toujours le même (une adresse web…)") },
            ]}
          />
        )}
        {code && !code.foreign && code.fixed !== null && (
          <TextField label={t("Texte à coder")} value={code.fixed} onChange={(fixed) => setCode({ fixed })} isDisabled={busy} />
        )}
        {code && !code.foreign && code.fixed === null && (
          <>
            <fieldset className="flex min-w-0 flex-col gap-1">
              <legend className="mb-1 text-sm font-medium text-fg">{t("Champs codés")}</legend>
              {code.available.length ? (
                <div className="flex max-h-44 flex-col overflow-y-auto rounded-md border border-border-input px-2 py-1">
                  {code.available.map((name) => (
                    <Checkbox key={name} isSelected={code.fields.includes(name)} onChange={(on) => setCode({ fields: code.available.filter((n) => (n === name ? on : code.fields.includes(n))) })} isDisabled={busy}>
                      <span className="break-words">{name}</span>
                    </Checkbox>
                  ))}
                </div>
              ) : (
                <p className="text-sm text-muted">{t("Le document n'a pas encore d'autre champ. Ajoutez-en, ou codez un texte fixe.")}</p>
              )}
              {code.available.length > 1 && (
                <div className="flex gap-2">
                  <Button size="sm" variant="ghost" onPress={() => setCode({ fields: code.available })} isDisabled={busy || code.fields.length === code.available.length}>
                    {t("Tout cocher")}
                  </Button>
                  <Button size="sm" variant="ghost" onPress={() => setCode({ fields: [] })} isDisabled={busy || !code.fields.length}>
                    {t("Tout décocher")}
                  </Button>
                </div>
              )}
            </fieldset>
            <Checkbox isSelected={code.names} onChange={(names) => setCode({ names })} isDisabled={busy}>
              {t("Commencer par une ligne avec les noms des champs")}
            </Checkbox>
          </>
        )}
        {choices && (
          <label className="flex flex-col gap-1">
            <span className="text-sm font-medium text-fg">{t("Choix proposés (un par ligne)")}</span>
            <textarea
              rows={5}
              value={options}
              disabled={busy}
              onChange={(e) => {
                setError(null);
                setOptions(e.target.value);
              }}
              className="focus-ring resize-y rounded-md border border-border-input bg-bg p-2 text-base"
            />
          </label>
        )}
        {(text || choices) && (
          <div className="grid grid-cols-2 gap-3">
            <NumberField label={t("Taille du texte (0 : automatique)")} size="md" value={p.fontSize} minValue={0} maxValue={144} onChange={(v) => set({ fontSize: Number.isFinite(v) ? v : 0 })} isDisabled={busy} />
            <Select
              label={t("Alignement")}
              selectedKey={String(p.align)}
              onSelectionChange={(v) => set({ align: Number(v) })}
              isDisabled={busy}
              options={[
                { id: "0", label: t("À gauche") },
                { id: "1", label: t("Au centre") },
                { id: "2", label: t("À droite") },
              ]}
            />
          </div>
        )}
        {text && (
          <NumberField label={t("Nombre maximal de caractères (0 : sans limite)")} size="md" value={p.maxLen} minValue={0} maxValue={32000} onChange={(v) => set({ maxLen: Number.isFinite(v) ? Math.round(v) : 0 })} isDisabled={busy} />
        )}
        <div className="flex flex-col">
          {text && (
            <>
              <Checkbox isSelected={p.multiline} onChange={(multiline) => set({ multiline })} isDisabled={busy}>
                {t("Plusieurs lignes")}
              </Checkbox>
              <Checkbox isSelected={p.password} onChange={(password) => set({ password })} isDisabled={busy}>
                {t("Masquer ce qui est tapé (mot de passe)")}
              </Checkbox>
              <Checkbox isSelected={p.comb && combOk} onChange={(comb) => set({ comb })} isDisabled={busy || !combOk}>
                {t("Une case par caractère (demande un nombre maximal)")}
              </Checkbox>
            </>
          )}
          {p.field === "combo" && (
            <Checkbox isSelected={p.editable} onChange={(editable) => set({ editable })} isDisabled={busy}>
              {t("Permettre de taper un autre texte")}
            </Checkbox>
          )}
          {!code && (
            <>
              <Checkbox isSelected={p.required} onChange={(required) => set({ required })} isDisabled={busy}>
                {t("Obligatoire")}
              </Checkbox>
              <Checkbox isSelected={p.readOnly} onChange={(readOnly) => set({ readOnly })} isDisabled={busy}>
                {t("Lecture seule")}
              </Checkbox>
            </>
          )}
          <Checkbox isSelected={p.border} onChange={(border) => set({ border })} isDisabled={busy}>
            {t("Contour visible")}
          </Checkbox>
        </div>
        {error && !nameError && !exportError && (
          <p role="alert" className="text-sm text-danger">
            {reason(error)}
          </p>
        )}
        <button type="submit" hidden />
      </form>
    </Dialog>
  );
}
