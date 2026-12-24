/** Phase 2, « Caviarder » : rechercher un texte pour en marquer toutes les occurrences, et
 *  confirmer l'application (le contenu sous les zones est supprimé du document). */
import { t, Button, Checkbox, Dialog, TextField } from "@pdfreader/ui";
import { useState } from "react";
import type { DocInfo, EngineClient, PdfRect } from "./engine";

/** Recherche dans tout le document ; chaque occurrence devient une zone à caviarder. */
export function RedactSearchDialog({
  engine,
  info,
  onMark,
  onClose,
}: {
  engine: EngineClient;
  info: DocInfo;
  /** Zones trouvées par page (points PDF depuis le bas), nombre d'occurrences, et parmi elles celles
   *  des parties masquées par un rognage : invisibles, mais toujours dans le fichier. */
  onMark: (areas: Map<number, PdfRect[]>, count: number, hidden: number) => void;
  onClose: () => void;
}) {
  const [query, setQuery] = useState("");
  const [matchCase, setMatchCase] = useState(false);
  const [wholeWord, setWholeWord] = useState(false);
  const [busy, setBusy] = useState(false);
  const [none, setNone] = useState(false);

  const run = async () => {
    const q = query.trim();
    if (!q) return;
    setBusy(true);
    setNone(false);
    const areas = new Map<number, PdfRect[]>();
    let count = 0;
    let masked = 0;
    try {
      for (let from = 0; from < info.pageCount; from += 50) {
        const r = await engine.search(info.id, from, 50, q, matchCase, wholeWord);
        for (const { page, hits, hidden } of r.pages) {
          masked += hidden.length;
          const ph = info.pages[page]?.[1] ?? 792;
          const list = areas.get(page) ?? [];
          for (const boxes of [...hits, ...hidden]) {
            count++;
            // Légère marge : les jambages et accents restent dans la zone.
            for (const [x, y, w, h] of boxes) list.push([x - 0.5, ph - (y + h) - 0.5, x + w + 0.5, ph - y + 0.5]);
          }
          if (list.length) areas.set(page, list);
        }
      }
    } finally {
      setBusy(false);
    }
    if (count === 0) {
      setNone(true);
      return;
    }
    onMark(areas, count, masked);
    onClose();
  };

  return (
    <Dialog
      title={t("Rechercher et marquer")}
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
          <Button variant="primary" onPress={() => void run()} isPending={busy} isDisabled={!query.trim()}>
            {t("Marquer")}
          </Button>
        </>
      )}
    >
      <form
        className="flex flex-col gap-4 text-base"
        data-redact-search
        onSubmit={(e) => {
          e.preventDefault();
          void run();
        }}
      >
        <TextField label={t("Texte à caviarder")} value={query} onChange={(v) => (setQuery(v), setNone(false))} autoFocus isDisabled={busy} />
        <div className="flex flex-wrap gap-4">
          <Checkbox isSelected={matchCase} onChange={setMatchCase} isDisabled={busy}>
            {t("Respecter la casse")}
          </Checkbox>
          <Checkbox isSelected={wholeWord} onChange={setWholeWord} isDisabled={busy}>
            {t("Mot entier")}
          </Checkbox>
        </div>
        {none && (
          <p className="text-sm text-danger" role="status">
            {t("Aucune occurrence trouvée.")}
          </p>
        )}
        <p className="text-sm text-muted">{t("Chaque occurrence est marquée ; vous pourrez vérifier les marques avant d'appliquer le caviardage.")}</p>
      </form>
    </Dialog>
  );
}

/** Confirmation : ce qui va disparaître, et jusqu'à quand on peut revenir en arrière. */
export function RedactConfirmDialog({ zones, pages, busy, onConfirm, onClose }: { zones: number; pages: number; busy: boolean; onConfirm: () => void; onClose: () => void }) {
  return (
    <Dialog
      title={t("Appliquer le caviardage")}
      role="alertdialog"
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
          <Button variant="primary" onPress={onConfirm} isPending={busy}>
            {t("Caviarder")}
          </Button>
        </>
      )}
    >
      <div className="flex flex-col gap-3 text-base" data-redact-confirm>
        <p>
          {zones === 1
            ? t("Le texte, les images, les commentaires et les champs sous la zone marquée seront supprimés du document et recouverts de noir.")
            : pages === 1
              ? t("Le texte, les images, les commentaires et les champs sous les {zones} zones marquées seront supprimés du document et recouverts de noir.", { zones })
              : t("Le texte, les images, les commentaires et les champs sous les {zones} zones marquées, sur {pages} pages, seront supprimés du document et recouverts de noir.", { zones, pages })}
        </p>
        <p className="text-sm text-muted">{t("Vous pouvez annuler tant que le document est ouvert. Une fois enregistré, le contenu supprimé ne peut plus être retrouvé dans le fichier.")}</p>
      </div>
    </Dialog>
  );
}
