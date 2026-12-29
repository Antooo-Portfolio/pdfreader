import { t } from "../i18n";
import { clsx } from "clsx";
import { CaseSensitive, ChevronDown, ChevronUp, Minus, Plus, WholeWord, X } from "lucide-react";
import { type ReactNode, type Ref, useEffect, useState } from "react";
import { Group, Heading, Input, Button as RACButton, SearchField as RACSearchField } from "react-aria-components";
import { IconButton, ToolButton } from "./Button";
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
