/** Phase 2, « Exporter vers Word » : pages choisies dans un fichier .docx modifiable. Le moteur lit les
 *  pages une à une ; l'export peut être arrêté entre deux pages (rien n'est alors écrit). */
import { t, Button, Dialog, ProgressBar, RadioGroup, TextField, useToast } from "@pdfreader/ui";
import { useEffect, useRef, useState } from "react";
import type { DocInfo, EngineClient } from "./engine";
import { rangesLabel } from "./OrganizeView";
import { parseRange } from "./prefs";

export function ExportWordDialog({
  engine,
  info,
  currentPage,
  chosen,
  onRecognize,
  onClose,
}: {
  engine: EngineClient;
  info: DocInfo;
  /** Page affichée (à partir de 1). */
  currentPage: number;
  /** Pages choisies dans « Organiser les pages » (index à partir de 0), s'il y en a. */
  chosen?: number[];
  /** Reconnaître le texte des pages numérisées, si le document peut être modifié. */
  onRecognize?: () => void;
  onClose: () => void;
}) {
  const toast = useToast();
  const [which, setWhich] = useState<"chosen" | "current" | "all" | "range">(chosen?.length ? "chosen" : "all");
  const [range, setRange] = useState("");
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [stopping, setStopping] = useState(false);
  const cancel = useRef(false);
  // Document fermé pendant l'export : la boucle s'arrête à la page suivante.
  useEffect(() => {
    cancel.current = false;
    return () => {
      cancel.current = true;
    };
  }, []);

  const pages: number[] | string =
    which === "chosen" ? (chosen ?? []) : which === "current" ? [currentPage - 1] : which === "all" ? info.pages.map((_, i) => i) : parseRange(range, info.pageCount);
  const error = typeof pages === "string" && which === "range" && range.trim() ? pages : null;
  const busy = progress !== null;

  const run = async () => {
    if (typeof pages === "string" || !pages.length || busy) return;
    const target = await engine.pickWordPath(info.path.replace(/\.pdf$/i, "") + ".docx");
    if (!target) return;
    cancel.current = false;
    setStopping(false);
    setProgress({ done: 0, total: pages.length });
    try {
      await engine.exportWord(info.id, { kind: "start", target });
      let done = 0;
      for (const page of pages) {
        if (cancel.current) break;
        await engine.exportWord(info.id, { kind: "page", page });
        setProgress({ done: ++done, total: pages.length });
      }
      if (cancel.current) {
        await engine.exportWord(info.id, { kind: "cancel" });
        toast({ tone: "info", message: t("Export arrêté : aucun fichier n'a été écrit.") });
        onClose();
        return;
      }
      const r = await engine.exportWord(info.id, { kind: "finish" });
      const name = target.split(/[\\/]/).pop() ?? target;
      const open = {
        label: t("Ouvrir"),
        onAction: () => void engine.openWord(target).catch(() => toast({ tone: "error", message: t("Aucun programme n'a pu ouvrir ce fichier Word.") })),
      };
      const scanned = r?.scanned ?? 0;
      if (scanned) {
        toast({
          tone: "info",
          message:
            scanned === pages.length
              ? t("« {name} » est enregistré, mais ses pages sont des images : reconnaissez d'abord le texte du PDF pour pouvoir le modifier dans Word.", { name })
              : t("« {name} » est enregistré. Pages numérisées, restées en image : {count}. Reconnaissez d'abord leur texte pour pouvoir le modifier dans Word.", { name, count: scanned }),
          action: onRecognize ? { label: t("Reconnaître le texte"), onAction: onRecognize } : open,
        });
      } else {
        toast({ tone: "success", message: t("Document Word enregistré : « {name} ».", { name }), action: open });
      }
      onClose();
    } catch (e) {
      const m = String(e);
      void engine.exportWord(info.id, { kind: "cancel" }).catch(() => {});
      toast({
        tone: "error",
        message: m.includes("copy_forbidden")
          ? t("L'auteur de ce document interdit la copie de son contenu, et donc son export vers Word.")
          : m.includes("file_locked")
            ? t("Ce fichier est ouvert dans un autre programme. Fermez-le, puis recommencez.")
            : m.includes("file_too_big")
              ? t("Ce fichier est trop gros pour être exporté vers Word (512 Mo au plus). Extrayez d'abord les pages voulues dans un nouveau fichier.")
              : m.includes("export_lost")
                ? t("L'export a été interrompu. Recommencez.")
                : t("L'export a échoué : {detail}", { detail: m }),
      });
      setProgress(null);
    }
  };

  const options = [
    ...(chosen?.length ? [{ id: "chosen", label: t("Pages choisies ({pages})", { pages: rangesLabel(chosen) }) }] : []),
    { id: "all", label: t("Toutes les pages ({count})", { count: info.pageCount }) },
    { id: "current", label: t("Page affichée ({page})", { page: currentPage }) },
    { id: "range", label: t("Pages :") },
  ];

  return (
    <Dialog
      title={t("Exporter vers Word")}
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => {
        if (!o && !busy) onClose();
      }}
      footer={(close) => (
        <>
          {busy ? (
            <Button
              isDisabled={stopping}
              onPress={() => {
                cancel.current = true;
                setStopping(true);
              }}
            >
              {t("Arrêter")}
            </Button>
          ) : (
            <Button onPress={close}>{t("Annuler")}</Button>
          )}
          <Button variant="primary" onPress={() => void run()} isPending={busy} isDisabled={typeof pages === "string" || !pages.length}>
            {t("Exporter…")}
          </Button>
        </>
      )}
    >
      <div className="flex flex-col gap-4 text-base" data-export-word>
        <p className="text-muted">{t("Le texte, les tableaux et les images deviennent modifiables dans Word. Les commentaires ne sont pas repris, et la mise en page peut légèrement changer.")}</p>
        <div className="flex flex-col gap-1">
          <RadioGroup label={t("Pages")} options={options} value={which} onChange={(v) => setWhich(v as typeof which)} isDisabled={busy} />
          {which === "range" && (
            <TextField aria-label={t("Pages à exporter")} placeholder={t("par exemple 1-3, 5")} value={range} onChange={setRange} isDisabled={busy} errorMessage={error ?? undefined} isInvalid={!!error} className="ml-6 max-w-60" autoFocus />
          )}
        </div>
        {busy && progress && <ProgressBar label={t("Page {done} sur {total}", { done: progress.done, total: progress.total })} value={(progress.done / progress.total) * 100} />}
      </div>
    </Dialog>
  );
}
