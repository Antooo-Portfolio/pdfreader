/** Phase 2, « Redresser et nettoyer un scan » : les pages numérisées choisies sont étudiées une à une
 *  (penchées, couchées, jaunies, poussiéreuses, à bords noirs), puis réécrites d'un coup. Les autres
 *  pages restent telles quelles ; l'ensemble s'annule en une fois (notification). */
import { t, Button, Checkbox, Dialog, ProgressBar, RadioGroup, TextField, useToast } from "@pdfreader/ui";
import { useEffect, useRef, useState } from "react";
import type { DocInfo, EngineClient, ScanOptions, ScanReport, ScanResult } from "./engine";
import { parseRange } from "./prefs";

export function ScanDialog({
  engine,
  info,
  currentPage,
  onDone,
  onClose,
}: {
  engine: EngineClient;
  info: DocInfo;
  /** Page affichée (à partir de 1). */
  currentPage: number;
  /** Fin de série : document à jour (s'il a changé), message à afficher. */
  onDone: (r: ScanResult, message: string) => void;
  onClose: () => void;
}) {
  const toast = useToast();
  const [options, setOptions] = useState<ScanOptions>({ straighten: true, upright: true, whiten: true, clean: true });
  /** L'OCR de Windows sert à savoir dans quel sens une page se lit. */
  const [canRead, setCanRead] = useState(true);
  const [which, setWhich] = useState<"all" | "current" | "range">(info.pageCount > 1 ? "all" : "current");
  const [range, setRange] = useState("");
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [stopping, setStopping] = useState(false);
  const cancel = useRef(false);

  useEffect(() => {
    let live = true;
    void engine
      .ocr(info.id, { kind: "languages" })
      .then((r) => live && setCanRead(r.languages.length > 0))
      .catch(() => live && setCanRead(false));
    return () => {
      live = false;
    };
  }, [engine, info.id]);

  const pages: number[] | string = which === "all" ? info.pages.map((_, i) => i) : which === "current" ? [currentPage - 1] : parseRange(range, info.pageCount);
  const rangeError = typeof pages === "string" && which === "range" && range.trim() ? pages : null;
  const busy = progress !== null;
  const wanted: ScanOptions = { ...options, upright: options.upright && canRead };
  const nothing = !Object.values(wanted).some(Boolean);

  const run = async () => {
    if (typeof pages === "string" || !pages.length || nothing) return;
    cancel.current = false;
    setStopping(false);
    setProgress({ done: 0, total: pages.length });
    const reports: ScanReport[] = [];
    try {
      for (const [k, page] of pages.entries()) {
        if (cancel.current) break;
        const r = await engine.scan(info.id, { kind: "page", page, first: k === 0, options: wanted });
        if (r.report) reports.push(r.report);
        setProgress({ done: k + 1, total: pages.length });
      }
      const r = await engine.scan(info.id, { kind: "finish" });
      onDone(r, summary(reports, cancel.current));
      onClose();
    } catch (e) {
      await engine.scan(info.id, { kind: "cancel" }).catch(() => undefined);
      const failure = String(e);
      toast({
        tone: "error",
        message: failure.includes("modify_forbidden")
          ? t("L'auteur de ce document interdit d'en modifier le contenu.")
          : failure.includes("encrypted")
            ? t("Ce document est protégé par un mot de passe. Retirez la protection avant de nettoyer ses pages.")
            : t("Le nettoyage du scan a échoué, rien n'a changé : {detail}", { detail: failure }),
      });
      setProgress(null);
    }
  };

  const option = (key: keyof ScanOptions, label: string, hint: string, isDisabled = false) => (
    <div className="flex flex-col">
      <Checkbox isSelected={options[key] && !isDisabled} onChange={(on) => setOptions((o) => ({ ...o, [key]: on }))} isDisabled={busy || isDisabled}>
        {label}
      </Checkbox>
      <p className="ml-6 text-sm text-muted">{hint}</p>
    </div>
  );

  return (
    <Dialog
      title={t("Redresser et nettoyer un scan")}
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
          <Button variant="primary" onPress={() => void run()} isPending={busy} isDisabled={nothing || typeof pages === "string" || !pages.length}>
            {t("Améliorer")}
          </Button>
        </>
      )}
    >
      <div className="flex flex-col gap-4 text-base" data-scan>
        <div role="group" aria-label={t("Améliorations")} className="flex flex-col gap-2">
          {option("straighten", t("Redresser les pages penchées"), t("Jusqu'à 15 degrés."))}
          {option(
            "upright",
            t("Remettre à l'endroit les pages couchées ou à l'envers"),
            canRead ? t("Le sens de lecture est trouvé en lisant la page.") : t("Demande une langue de reconnaissance de texte dans les paramètres de Windows (Heure et langue)."),
            !canRead,
          )}
          {option("whiten", t("Blanchir le papier et renforcer l'encre"), t("Papier jauni, gris ou ombré. Les photos et les cases de couleur sont gardées."))}
          {option("clean", t("Effacer les poussières et les bords noirs"), t("Les points isolés seulement : la ponctuation reste."))}
        </div>
        <div className="flex flex-col gap-1">
          <RadioGroup
            label={t("Pages")}
            value={which}
            onChange={(v) => setWhich(v as typeof which)}
            isDisabled={busy}
            options={[
              { id: "all", label: t("Toutes les pages ({count})", { count: info.pageCount }) },
              { id: "current", label: t("Page affichée ({page})", { page: currentPage }) },
              { id: "range", label: t("Pages :") },
            ]}
          />
          {which === "range" && (
            <TextField aria-label={t("Pages à améliorer")} placeholder={t("par exemple 1-3, 5")} value={range} onChange={setRange} isDisabled={busy} errorMessage={rangeError ?? undefined} isInvalid={!!rangeError} className="ml-6 max-w-60" />
          )}
        </div>
        <p className="text-sm text-muted">{t("Seules les pages numérisées changent. Pour rendre leur texte cherchable, reconnaissez-le ensuite : la lecture est meilleure sur une page droite et propre.")}</p>
        {busy && progress && <ProgressBar label={t("Page {done} sur {total}", { done: progress.done, total: progress.total })} value={(progress.done / progress.total) * 100} />}
      </div>
    </Dialog>
  );
}

/** Bilan en une ou deux phrases. */
function summary(reports: ScanReport[], stopped: boolean): string {
  const count = (f: (r: ScanReport) => boolean) => reports.filter(f).length;
  const [straight, turned, white, clean] = [count((r) => r.angle !== 0), count((r) => r.quarters !== 0), count((r) => r.whitened), count((r) => r.specks + r.edges > 0)];
  const changed = count((r) => r.angle !== 0 || r.quarters !== 0 || r.whitened || r.specks + r.edges > 0);
  const others = count((r) => !r.scanned);
  const details = [
    straight > 0 && t("redressées : {count}", { count: straight }),
    turned > 0 && t("remises à l'endroit : {count}", { count: turned }),
    white > 0 && t("blanchies : {count}", { count: white }),
    clean > 0 && t("nettoyées : {count}", { count: clean }),
  ].filter(Boolean);
  return [
    changed > 0
      ? `${changed === 1 ? t("1 page améliorée") : t("{count} pages améliorées", { count: changed })} (${details.join(", ")}).`
      : reports.length > others
        ? t("Rien à corriger : le scan est déjà droit et net.")
        : t("Aucune page numérisée ici : rien n'a changé."),
    changed > 0 && others > 0 && (others === 1 ? t("Une page non numérisée est restée telle quelle.") : t("{count} pages non numérisées sont restées telles quelles.", { count: others })),
    stopped && t("Traitement arrêté avant la fin."),
  ]
    .filter(Boolean)
    .join(" ");
}
