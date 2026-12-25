import { t } from "../i18n";
import { clsx } from "clsx";
import { CaseSensitive, ChevronDown, ChevronUp, MessageSquare, Minus, Plus, Undo2, WholeWord, X } from "lucide-react";
import { type PointerEvent, type ReactNode, type Ref, useEffect, useRef, useState } from "react";
import { Group, Heading, Input, Button as RACButton, SearchField as RACSearchField, Tab, TabList, TabPanel, Tabs } from "react-aria-components";
import { Button, IconButton, ToolButton } from "./Button";
import { NumberField, TextField } from "./Fields";
import { Menu, MenuItem, MenuSeparator, MenuTrigger } from "./Overlays";

/* ---------------------------- Zoom ---------------------------- */

export type FitMode = "fit-page" | "fit-width";

export function ZoomControl({ value, onChange, onFit, fit }: { value: number; onChange: (v: number) => void; onFit?: (mode: FitMode) => void; fit?: FitMode | null }) {
  const steps = [10, 25, 33, 50, 67, 75, 100, 125, 150, 200, 300, 400, 600, 800, 1200, 1600, 3200, 6400];
  const next = (dir: 1 | -1) => {
    const list = dir === 1 ? steps : [...steps].reverse();
    onChange(list.find((s) => (dir === 1 ? s > value + 0.5 : s < value - 0.5)) ?? value);
  };
  return (
    <Group aria-label={t("Zoom")} className="flex items-center gap-0.5">
      <IconButton label={t("Zoom arrière")} shortcut="Ctrl+-" icon={<Minus size={18} />} onPress={() => next(-1)} isDisabled={value <= 8} />
      <NumberField
        aria-label={t("Niveau de zoom")}
        value={value}
        onChange={(v) => !Number.isNaN(v) && onChange(v)}
        minValue={8}
        maxValue={6400}
        hideStepper
        suffix="%"
        className="w-20"
      />
      <MenuTrigger>
        <IconButton label={t("Options de zoom")} icon={<ChevronDown size={16} />} size="sm" />
        <Menu
          onAction={(k) => {
            if (k === "fit-page" || k === "fit-width") onFit?.(k);
            else if (typeof k === "string" && /^\d+$/.test(k)) onChange(Number(k));
          }}
          selectionMode="single"
          selectedKeys={fit ? [fit] : []}
        >
          <MenuItem id="fit-page" shortcut="Ctrl+0">{t("Page entière")}</MenuItem>
          <MenuItem id="fit-width" shortcut="Ctrl+2">{t("Pleine largeur")}</MenuItem>
          <MenuItem id="100" shortcut="Ctrl+1">{t("Taille réelle (100 %)")}</MenuItem>
          <MenuSeparator />
          {[50, 75, 125, 150, 200, 400].map((s) => (
            <MenuItem key={s} id={String(s)}>{`${s} %`}</MenuItem>
          ))}
        </Menu>
      </MenuTrigger>
      <IconButton label={t("Zoom avant")} shortcut="Ctrl+=" icon={<Plus size={18} />} onPress={() => next(1)} isDisabled={value >= 6400} />
    </Group>
  );
}

/* ---------------------------- Navigation de pages ---------------------------- */

/** Page (à partir de 1) d'une saisie : numéro affiché d'abord (« iii », « A-2 »), sinon rang dans le document. */
export function pageOfLabel(text: string, labels: readonly string[]): number | null {
  const q = text.trim();
  if (!q) return null;
  const same = labels.indexOf(q);
  const i = same >= 0 ? same : labels.findIndex((l) => l.trim().toLowerCase() === q.toLowerCase());
  if (i >= 0) return i + 1;
  const n = /^\d+$/.test(q) ? Number(q) : 0;
  return n >= 1 && n <= labels.length ? n : null;
}

/** Champ des documents qui ont leurs propres numéros (i, ii, 1, 2…). */
function LabelField({ page, labels, onChange }: { page: number; labels: readonly string[]; onChange: (p: number) => void }) {
  const shown = labels[page - 1] ?? "";
  const [text, setText] = useState(shown);
  useEffect(() => setText(shown), [shown, page]);
  const commit = () => {
    if (text === shown) return;
    const to = pageOfLabel(text, labels);
    if (to !== null && to !== page) onChange(to);
    else setText(shown);
  };
  return (
    <TextField
      aria-label={t("Numéro de page affiché, page {page} sur {total}", { page, total: labels.length })}
      size="sm"
      value={text}
      onChange={setText}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === "Enter") commit();
        else if (e.key === "Escape") setText(shown);
      }}
      className="w-20"
    />
  );
}

export function PageNavigator({ page, total, labels, onChange }: { page: number; total: number; /** Numéros affichés, s'ils ne sont pas 1, 2, 3… */ labels?: readonly string[] | null; onChange: (p: number) => void }) {
  return (
    <Group aria-label={t("Navigation dans les pages")} className="flex items-center gap-1">
      <IconButton label={t("Page précédente")} shortcut="Ctrl+PageUp" icon={<ChevronUp size={18} />} isDisabled={page <= 1} onPress={() => onChange(page - 1)} />
      {labels ? (
        <LabelField page={page} labels={labels} onChange={onChange} />
      ) : (
        <NumberField
          aria-label={t("Numéro de page, sur {total}", { total })}
          value={page}
          onChange={(v) => !Number.isNaN(v) && onChange(Math.min(total, Math.max(1, v)))}
          minValue={1}
          maxValue={total}
          hideStepper
          className="w-14"
        />
      )}
      <span className="text-sm whitespace-nowrap text-muted tabular-nums" aria-hidden>
        {labels ? t("({page} sur {total})", { page, total }) : t("sur {total}", { total })}
      </span>
      <IconButton label={t("Page suivante")} shortcut="Ctrl+PageDown" icon={<ChevronDown size={18} />} isDisabled={page >= total} onPress={() => onChange(page + 1)} />
    </Group>
  );
}

/* ---------------------------- Recherche ---------------------------- */

export interface FindBarProps {
  query: string;
  onQueryChange: (q: string) => void;
  /** Résultat courant (à partir de 1) et nombre total trouvé jusqu'ici. */
  index: number;
  total: number;
  /** Recherche en cours : le total peut encore augmenter. */
  searching?: boolean;
  /** Message à la place du compteur (document sans texte, erreur…). */
  notice?: string | null;
  matchCase: boolean;
  onMatchCaseChange: (v: boolean) => void;
  wholeWord: boolean;
  onWholeWordChange: (v: boolean) => void;
  onNext: () => void;
  onPrevious: () => void;
  onClose?: () => void;
  autoFocus?: boolean;
  inputRef?: Ref<HTMLInputElement>;
}

export function FindBar(p: FindBarProps) {
  const empty = p.query.trim() === "";
  const none = !empty && !p.searching && p.total === 0;
  const status = empty
    ? ""
    : p.notice
      ? p.notice
      : none
        ? t("Aucun résultat")
        : p.total === 0
          ? t("Recherche…")
          : t("{index} sur {total}", { index: p.index || "–", total: `${p.total}${p.searching ? "+" : ""}` });
  return (
    <div role="search" aria-label={t("Rechercher dans le document")} className="flex items-center gap-1.5 rounded-lg border border-border bg-surface-raised p-1.5 shadow-raised">
      <RACSearchField
        aria-label={t("Texte à rechercher")}
        value={p.query}
        onChange={p.onQueryChange}
        autoFocus={p.autoFocus}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            if (e.shiftKey) p.onPrevious();
            else p.onNext();
          }
        }}
        onClear={() => p.onQueryChange("")}
        onSubmit={() => undefined}
        className="group relative flex items-center"
      >
        <Input
          ref={p.inputRef}
          placeholder={t("Rechercher")}
          className="focus-ring h-(--control-sm) w-56 rounded-md border border-border-input bg-bg pr-7 pl-2 text-base [&::-webkit-search-cancel-button]:hidden"
        />
        <RACButton aria-label={t("Effacer")} className="absolute right-1 grid size-5 place-items-center rounded-sm text-muted group-data-empty:hidden">
          <X size={14} aria-hidden />
        </RACButton>
      </RACSearchField>
      <span aria-live="polite" className={clsx("min-w-24 text-sm tabular-nums", none || p.notice ? "text-danger" : "text-muted")}>
        {status}
      </span>
      <IconButton label={t("Résultat précédent")} shortcut="Maj+Entrée" size="sm" icon={<ChevronUp size={16} />} isDisabled={p.total === 0} onPress={p.onPrevious} />
      <IconButton label={t("Résultat suivant")} shortcut="Entrée" size="sm" icon={<ChevronDown size={16} />} isDisabled={p.total === 0} onPress={p.onNext} />
      <ToolButton label={t("Respecter la casse")} size="sm" icon={<CaseSensitive size={16} />} isSelected={p.matchCase} onChange={p.onMatchCaseChange} />
      <ToolButton label={t("Mot entier")} size="sm" icon={<WholeWord size={16} />} isSelected={p.wholeWord} onChange={p.onWholeWordChange} />
      {p.onClose && <IconButton label={t("Fermer la recherche")} shortcut="Échap" size="sm" icon={<X size={16} />} onPress={p.onClose} />}
    </div>
  );
}

/* ---------------------------- Vignette ---------------------------- */

export function PageThumbnail({ page, current, children }: { page: number; current?: boolean; children?: ReactNode }) {
  return (
    <div className="flex flex-col items-center gap-1 p-2">
      <div
        className={clsx(
          "pdf-page aspect-[1/1.414] w-full overflow-hidden rounded-[2px]",
          current && "outline-2 outline-offset-2 outline-accent forced-colors:outline-[Highlight]",
        )}
      >
        {children}
      </div>
      <span className={clsx("text-xs tabular-nums", current ? "font-semibold text-fg" : "text-muted")}>{page}</span>
    </div>
  );
}

/* ---------------------------- Commentaire ---------------------------- */

export interface CommentData {
  author: string;
  when: string;
  whenFull: string;
  text: string;
  color: string;
  kind: string;
  page: number;
  replies?: { author: string; when: string; text: string }[];
  resolved?: boolean;
}

export function CommentCard({ c, selected }: { c: CommentData; selected?: boolean }) {
  return (
    <article
      aria-label={t("{kind} de {author}, page {page}", { kind: c.kind, author: c.author, page: c.page })}
      className={clsx(
        "flex flex-col gap-2 rounded-lg border bg-bg p-3 transition-control",
        selected ? "border-accent shadow-raised" : "border-border",
        c.resolved && "opacity-80",
      )}
    >
      <header className="flex items-center gap-2">
        <span aria-hidden className="size-3 shrink-0 rounded-pill shadow-[inset_0_0_0_1px_rgba(0,0,0,.2)]" style={{ background: c.color }} />
        <span className="text-sm font-semibold">{c.author}</span>
        <span className="text-xs text-muted" title={c.whenFull}>
          {c.when} · p. {c.page}
        </span>
        <span className="ml-auto text-xs text-muted">{c.kind}</span>
      </header>
      <p className={clsx("text-base", c.resolved && "text-muted line-through decoration-1")}>{c.text}</p>
      {c.replies?.map((r, i) => (
        <div key={i} className="ml-3 border-l-2 border-border pl-3">
          <p className="text-sm">
            <span className="font-semibold">{r.author}</span> <span className="text-xs text-muted">{r.when}</span>
          </p>
          <p className="text-sm">{r.text}</p>
        </div>
      ))}
      <footer className="flex gap-1">
        <Button size="sm" variant="ghost" icon={<MessageSquare size={14} />}>
          {t("Répondre")}
        </Button>
        <Button size="sm" variant="ghost">
          {c.resolved ? t("Rouvrir") : t("Marquer comme résolu")}
        </Button>
      </footer>
    </article>
  );
}

/* ---------------------------- Signature ---------------------------- */

/** Création de signature (S12) : Taper (voie 100 % clavier), Dessiner, Image. */
export function SignaturePad() {
  const [name, setName] = useState("Camille Durand");
  return (
    <Tabs className="flex flex-col gap-3">
      <TabList aria-label={t("Méthode de signature")} className="flex gap-1 border-b border-border">
        {[
          ["type", "Taper"],
          ["draw", "Dessiner"],
          ["image", "Image"],
        ].map(([id, label]) => (
          <Tab
            key={id}
            id={id}
            className="focus-ring-inset -mb-px cursor-default border-b-2 border-transparent px-3 py-2 text-base text-muted data-hovered:text-fg data-selected:border-accent data-selected:text-fg"
          >
            {label}
          </Tab>
        ))}
      </TabList>
      <TabPanel id="type" className="flex flex-col gap-3 outline-none">
        <label className="flex flex-col gap-1 text-sm font-medium">
          {t("Votre nom")}
          <input
            value={name}
            onChange={(e) => setName(e.target.value)}
            className="focus-ring h-(--control-md) rounded-md border border-border-input bg-bg px-2.5 text-base font-normal"
          />
        </label>
        <div aria-label={t("Aperçu de la signature")} role="img" className="grid h-32 place-items-center rounded-md border border-border bg-page">
          <span className="font-signature text-[2.75rem] leading-none text-annot-black">{name || " "}</span>
        </div>
      </TabPanel>
      <TabPanel id="draw" className="outline-none">
        <DrawPad />
      </TabPanel>
      <TabPanel id="image" className="outline-none">
        <div className="grid h-32 place-items-center rounded-md border border-dashed border-border-strong bg-surface text-sm text-muted">
          <div className="flex flex-col items-center gap-2">
            {t("Déposez une image (PNG, JPEG ou SVG)")}
            <Button size="sm">{t("Choisir un fichier")}</Button>
          </div>
        </div>
      </TabPanel>
    </Tabs>
  );
}

function DrawPad() {
  const ref = useRef<HTMLCanvasElement>(null);
  const drawing = useRef(false);
  const [empty, setEmpty] = useState(true);
  useEffect(() => {
    const c = ref.current;
    if (!c) return;
    const dpr = window.devicePixelRatio || 1;
    c.width = c.offsetWidth * dpr;
    c.height = c.offsetHeight * dpr;
    const ctx = c.getContext("2d");
    ctx?.scale(dpr, dpr);
  }, []);
  const pos = (e: PointerEvent<HTMLCanvasElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    return [e.clientX - r.left, e.clientY - r.top] as const;
  };
  const ink = () => getComputedStyle(document.documentElement).getPropertyValue("--annot-black") || "#16181c";
  return (
    <div className="flex flex-col gap-2">
      <div className="relative h-32 rounded-md border border-border bg-page">
        <canvas
          ref={ref}
          aria-label={t("Zone de dessin de la signature. Pour signer au clavier, utilisez l'onglet Taper.")}
          className="absolute inset-0 size-full touch-none"
          onPointerDown={(e) => {
            drawing.current = true;
            e.currentTarget.setPointerCapture(e.pointerId);
            const ctx = e.currentTarget.getContext("2d");
            if (!ctx) return;
            const [x, y] = pos(e);
            ctx.strokeStyle = ink();
            ctx.lineWidth = 2.2;
            ctx.lineCap = "round";
            ctx.lineJoin = "round";
            ctx.beginPath();
            ctx.moveTo(x, y);
          }}
          onPointerMove={(e) => {
            if (!drawing.current) return;
            const ctx = e.currentTarget.getContext("2d");
            const [x, y] = pos(e);
            ctx?.lineTo(x, y);
            ctx?.stroke();
            setEmpty(false);
          }}
          onPointerUp={() => (drawing.current = false)}
        />
        <div aria-hidden className="pointer-events-none absolute inset-x-6 bottom-8 border-b border-border-strong" />
        {empty && <span className="pointer-events-none absolute inset-x-0 top-3 text-center text-sm text-muted">{t("Dessinez votre signature")}</span>}
      </div>
      <div className="flex justify-end">
        <Button
          size="sm"
          variant="ghost"
          icon={<Undo2 size={14} />}
          isDisabled={empty}
          onPress={() => {
            const c = ref.current;
            c?.getContext("2d")?.clearRect(0, 0, c.width, c.height);
            setEmpty(true);
          }}
        >
          {t("Effacer")}
        </Button>
      </div>
    </div>
  );
}

/* ---------------------------- En-tête de panneau ---------------------------- */

export function PanelHeader({ title, actions }: { title: string; actions?: ReactNode }) {
  return (
    <div className="flex h-11 shrink-0 items-center justify-between gap-2 border-b border-border px-3">
      <Heading level={2} className="text-base font-semibold">
        {title}
      </Heading>
      <div className="flex items-center gap-0.5">{actions}</div>
    </div>
  );
}
