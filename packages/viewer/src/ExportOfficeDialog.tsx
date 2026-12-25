/** Phase 2, « Exporter vers Word », « Excel » et « PowerPoint » : pages choisies dans un fichier .docx,
 *  .xlsx ou .pptx modifiable. Le moteur lit les pages une à une ; l'export peut être arrêté entre deux pages
 *  (rien n'est alors écrit). */
import { t, Button, Dialog, getLanguage, ProgressBar, RadioGroup, Select, TextField, useToast } from "@pdfreader/ui";
import { useEffect, useRef, useState } from "react";
import type { DocInfo, EngineClient, SheetOptions } from "./engine";
import { rangesLabel } from "./OrganizeView";
import { parseRange } from "./prefs";

export function ExportOfficeDialog({
  format,
  engine,
  info,
  currentPage,
  chosen,
  onRecognize,
  onClose,
}: {
  format: "word" | "excel" | "powerpoint";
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
  const excel = format === "excel";
  const slides = format === "powerpoint";
  const [which, setWhich] = useState<"chosen" | "current" | "all" | "range">(chosen?.length ? "chosen" : "all");
  const [range, setRange] = useState("");
  const [layout, setLayout] = useState<SheetOptions["layout"]>("table");
  const [numbers, setNumbers] = useState<SheetOptions["numbers"]>("auto");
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
    const base = info.path.replace(/\.pdf$/i, "");
    const target = await (excel ? engine.pickExcelPath(base + ".xlsx") : slides ? engine.pickPowerPointPath(base + ".pptx") : engine.pickWordPath(base + ".docx"));
    if (!target) return;
    cancel.current = false;
    setStopping(false);
    setProgress({ done: 0, total: pages.length });
    try {
      await engine.exportOffice(info.id, {
        kind: "start",
        target,
        sheets: excel ? { layout, numbers, dayFirst: getLanguage() === "fr", tableName: t("Tableau"), pageName: t("Page") } : undefined,
        slides: slides ? { titleName: t("Titre seul"), bodyName: t("Titre et contenu"), blankName: t("Vide") } : undefined,
      });
      let done = 0;
      for (const page of pages) {
        if (cancel.current) break;
        await engine.exportOffice(info.id, { kind: "page", page });
        setProgress({ done: ++done, total: pages.length });
      }
      if (cancel.current) {
        await engine.exportOffice(info.id, { kind: "cancel" });
        toast({ tone: "info", message: t("Export arrêté : aucun fichier n'a été écrit.") });
        onClose();
        return;
      }
      const r = await engine.exportOffice(info.id, { kind: "finish" });
      const name = target.split(/[\\/]/).pop() ?? target;
      const open = {
        label: t("Ouvrir"),
        onAction: () => void engine.openExported(target).catch(() => toast({ tone: "error", message: excel ? t("Aucun programme n'a pu ouvrir ce classeur Excel.") : slides ? t("Aucun programme n'a pu ouvrir cette présentation PowerPoint.") : t("Aucun programme n'a pu ouvrir ce fichier Word.") })),
      };
      const scanned = r?.scanned ?? 0;
      if (scanned) {
        toast({
          tone: "info",
          message: excel
            ? t("« {name} » est enregistré, sans les pages numérisées ({count}). Reconnaissez d'abord leur texte pour les retrouver dans Excel.", { name, count: scanned })
            : slides
              ? t("« {name} » est enregistré. Pages numérisées, restées en image : {count}. Reconnaissez d'abord leur texte pour pouvoir le modifier dans PowerPoint.", { name, count: scanned })
              : scanned === pages.length
                ? t("« {name} » est enregistré, mais ses pages sont des images : reconnaissez d'abord le texte du PDF pour pouvoir le modifier dans Word.", { name })
                : t("« {name} » est enregistré. Pages numérisées, restées en image : {count}. Reconnaissez d'abord leur texte pour pouvoir le modifier dans Word.", { name, count: scanned }),
          action: onRecognize ? { label: t("Reconnaître le texte"), onAction: onRecognize } : open,
        });
      } else if (excel && layout === "table" && !r?.byTable) {
        toast({ tone: "info", message: t("Aucun tableau trouvé : « {name} » contient le texte, une feuille par page.", { name }), action: open });
      } else if (excel) {
        toast({ tone: "success", message: t("Classeur Excel enregistré : « {name} » (tableaux : {tables}, feuilles : {sheets}).", { name, tables: r?.tables ?? 0, sheets: r?.sheets ?? 0 }), action: open });
      } else if (slides) {
        toast({ tone: "success", message: t("Présentation PowerPoint enregistrée : « {name} » (diapositives : {count}).", { name, count: r?.pages ?? 0 }), action: open });
      } else {
        toast({ tone: "success", message: t("Document Word enregistré : « {name} ».", { name }), action: open });
      }
      onClose();
    } catch (e) {
      const m = String(e);
      void engine.exportOffice(info.id, { kind: "cancel" }).catch(() => {});
      if (m.includes("no_text")) {
        toast({
          tone: "info",
          message: t("Aucun texte à exporter : le classeur n'a pas été écrit. Si ces pages sont numérisées, reconnaissez d'abord leur texte."),
          action: onRecognize ? { label: t("Reconnaître le texte"), onAction: onRecognize } : undefined,
        });
        onClose();
        return;
      }
      toast({
        tone: "error",
        message: m.includes("copy_forbidden")
          ? excel
            ? t("L'auteur de ce document interdit la copie de son contenu, et donc son export vers Excel.")
            : slides
              ? t("L'auteur de ce document interdit la copie de son contenu, et donc son export vers PowerPoint.")
              : t("L'auteur de ce document interdit la copie de son contenu, et donc son export vers Word.")
          : m.includes("file_locked")
            ? t("Ce fichier est ouvert dans un autre programme. Fermez-le, puis recommencez.")
            : m.includes("file_too_big")
              ? excel
                ? t("Ce fichier est trop gros pour être exporté vers Excel (512 Mo au plus). Extrayez d'abord les pages voulues dans un nouveau fichier.")
                : slides
                  ? t("Ce fichier est trop gros pour être exporté vers PowerPoint (512 Mo au plus). Extrayez d'abord les pages voulues dans un nouveau fichier.")
                  : t("Ce fichier est trop gros pour être exporté vers Word (512 Mo au plus). Extrayez d'abord les pages voulues dans un nouveau fichier.")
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
      title={excel ? t("Exporter vers Excel") : slides ? t("Exporter vers PowerPoint") : t("Exporter vers Word")}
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
      <div className="flex flex-col gap-4 text-base" data-export-office={format}>
        <p className="text-muted">
          {excel
            ? t("Les tableaux du PDF deviennent des cellules Excel, avec de vrais nombres et de vraies dates pour calculer. Les images et les formules de calcul ne sont pas reprises.")
            : slides
              ? t("Chaque page devient une diapositive, avec des textes, des tableaux et des formes modifiables dans PowerPoint. Les commentaires et les animations ne sont pas repris.")
              : t("Le texte, les tableaux et les images deviennent modifiables dans Word. Les commentaires ne sont pas repris, et la mise en page peut légèrement changer.")}
        </p>
        <div className="flex flex-col gap-1">
          <RadioGroup label={t("Pages")} options={options} value={which} onChange={(v) => setWhich(v as typeof which)} isDisabled={busy} />
          {which === "range" && (
            <TextField aria-label={t("Pages à exporter")} placeholder={t("par exemple 1-3, 5")} value={range} onChange={setRange} isDisabled={busy} errorMessage={error ?? undefined} isInvalid={!!error} className="ml-6 max-w-60" autoFocus />
          )}
        </div>
        {excel && (
          <>
            <div className="flex flex-col gap-1">
              <RadioGroup
                label={t("Feuilles du classeur")}
                options={[
                  { id: "table", label: t("Une par tableau, sans le texte autour") },
                  { id: "page", label: t("Une par page, texte compris") },
                  { id: "whole", label: t("Une seule pour tout, texte compris") },
                ]}
                value={layout}
                onChange={(v) => setLayout(v as typeof layout)}
                isDisabled={busy}
              />
            </div>
            <Select
              label={t("Nombres et dates")}
              className="max-w-80"
              options={[
                { id: "auto", label: t("Reconnus d'après le document") },
                { id: "comma", label: t("Virgule décimale : 1 234,56") },
                { id: "point", label: t("Point décimal : 1,234.56") },
                { id: "text", label: t("Laissés en texte") },
              ]}
              selectedKey={numbers}
              onSelectionChange={(k) => setNumbers(k as typeof numbers)}
              isDisabled={busy}
            />
          </>
        )}
        {busy && progress && <ProgressBar label={t("Page {done} sur {total}", { done: progress.done, total: progress.total })} value={(progress.done / progress.total) * 100} />}
      </div>
    </Dialog>
  );
}
