/** Phase 2, « Numéroter les pages » : numéros affichés par les lecteurs (i, ii, iii puis 1, 2, 3). Rien
 *  n'est imprimé sur les pages : c'est le rôle des en-têtes et pieds de page. Annulable. */
import { t, Button, Checkbox, Dialog, NumberField, Select, TextField } from "@pdfreader/ui";
import { useState } from "react";
import type { DocInfo, DocOp, LabelStyle } from "./engine";
import { rangesLabel } from "./OrganizeView";
import { parseRange } from "./prefs";

const MAX_FIRST = 99_999;
const MAX_PREFIX = 40;

const ROMAN: [number, string][] = [[1000, "m"], [900, "cm"], [500, "d"], [400, "cd"], [100, "c"], [90, "xc"], [50, "l"], [40, "xl"], [10, "x"], [9, "ix"], [5, "v"], [4, "iv"], [1, "i"]];

/** Numéro tel que l'affichent les lecteurs PDF ; après z : aa, bb, cc (règle du format). */
export function numberLabel(style: LabelStyle, prefix: string, n: number): string {
  if (style === "none") return prefix;
  if (style === "decimal") return prefix + n;
  let s = "";
  if (style === "romanLower" || style === "romanUpper") {
    for (const [v, r] of ROMAN) {
      s += r.repeat(Math.floor(n / v));
      n %= v;
    }
  } else {
    s = String.fromCharCode(97 + ((n - 1) % 26)).repeat(Math.floor((n - 1) / 26) + 1);
  }
  return prefix + (style === "romanUpper" || style === "lettersUpper" ? s.toUpperCase() : s);
}

export function NumberingDialog({
  info,
  chosen,
  onNumber,
  onClose,
}: {
  info: DocInfo;
  /** Pages choisies dans la grille (index à partir de 0). */
  chosen: number[];
  /** Applique ; false : refusé (déjà signalé). */
  onNumber: (op: Extract<DocOp, { kind: "number" }>) => Promise<boolean>;
  onClose: () => void;
}) {
  const [text, setText] = useState(() => rangesLabel(chosen.length ? chosen : info.pages.map((_, i) => i)));
  const [style, setStyle] = useState<LabelStyle>("romanLower");
  const [prefix, setPrefix] = useState("");
  const [first, setFirst] = useState(1);
  const [restart, setRestart] = useState(true);
  const [busy, setBusy] = useState(false);

  const parsed = parseRange(text, info.pageCount);
  const pages = typeof parsed === "string" ? null : [...new Set(parsed)].sort((a, b) => a - b);
  const last = pages?.at(-1) ?? 0;
  const follows = !!pages?.length && last < info.pageCount - 1;
  const ready = !!pages?.length && (style !== "none" || !!prefix.trim());
  const sample = (pages ?? []).slice(0, 4).map((_, i) => numberLabel(style, prefix, first + i));
  const styles: [LabelStyle, string][] = [
    ["decimal", "1, 2, 3"],
    ["romanLower", "i, ii, iii"],
    ["romanUpper", "I, II, III"],
    ["lettersLower", "a, b, c"],
    ["lettersUpper", "A, B, C"],
    ["none", t("Préfixe seul")],
  ];

  const run = async (reset: boolean) => {
    if (busy || (!reset && (!ready || !pages))) return;
    setBusy(true);
    const done = await onNumber({ kind: "number", numbering: reset || !pages ? null : { pages, style, prefix, first, restart: restart && follows } });
    if (done) onClose();
    else setBusy(false);
  };

  return (
    <Dialog
      title={t("Numéroter les pages")}
      size="sm"
      isOpen
      onOpenChange={(o) => !o && !busy && onClose()}
      footer={(close) => (
        <>
          {info.labels && (
            <Button className="mr-auto" onPress={() => void run(true)} isDisabled={busy}>
              {t("Revenir à 1, 2, 3…")}
            </Button>
          )}
          <Button onPress={close} isDisabled={busy}>
            {t("Annuler")}
          </Button>
          <Button variant="primary" onPress={() => void run(false)} isDisabled={!ready} isPending={busy}>
            {t("Numéroter")}
          </Button>
        </>
      )}
    >
      <form
        className="flex flex-col gap-4 text-base"
        data-numbering-dialog
        onSubmit={(e) => {
          e.preventDefault();
          void run(false);
        }}
      >
        <TextField
          label={t("Pages à numéroter")}
          description={t("Exemple : 2-4, 7. Ce document a {total} pages.", { total: info.pageCount })}
          value={text}
          onChange={setText}
          isInvalid={typeof parsed === "string"}
          errorMessage={typeof parsed === "string" ? parsed : undefined}
          isDisabled={busy}
          autoFocus
        />
        <div className="grid grid-cols-2 gap-3">
          <Select label={t("Style")} options={styles.map(([id, label]) => ({ id, label }))} value={style} onChange={(k) => k && setStyle(k as LabelStyle)} isDisabled={busy} />
          <NumberField label={t("Commencer à")} size="md" value={first} minValue={1} maxValue={MAX_FIRST} onChange={(v) => setFirst(Number.isFinite(v) ? v : 1)} isDisabled={busy || style === "none"} />
        </div>
        <TextField label={t("Préfixe (facultatif)")} placeholder={t("Exemple : A-")} value={prefix} onChange={setPrefix} maxLength={MAX_PREFIX} isDisabled={busy} />
        {follows && (
          <Checkbox isSelected={restart} onChange={setRestart} isDisabled={busy}>
            {t("Les pages suivantes repartent à 1")}
          </Checkbox>
        )}
        <div role="status" data-numbering-sample className="rounded-md border border-border bg-surface px-3 py-2">
          {ready ? t("Aperçu : {list}", { list: sample.join(", ") + ((pages?.length ?? 0) > sample.length ? "…" : "") }) : style === "none" && pages?.length ? t("Écrivez un préfixe.") : "—"}
        </div>
        <p className="text-sm text-muted">{t("Ces numéros s'affichent dans la barre d'outils et sur les vignettes. Pour les imprimer sur les pages, utilisez Filigrane et en-têtes.")}</p>
        <button type="submit" hidden aria-hidden tabIndex={-1} />
      </form>
    </Dialog>
  );
}
