import { Button, Checkbox, Dialog, t, Select } from "@pdfreader/ui";
import { FileSpreadsheet, FileText, Presentation, TriangleAlert } from "lucide-react";
import { useEffect, useState } from "react";
import { Failure, useCreate } from "./CreatePdfDialog";
import type { EngineClient, OfficeSource, OfficeTool } from "./engine";

const APPS = { word: "Microsoft Word", excel: "Microsoft Excel", powerpoint: "Microsoft PowerPoint" } as const;
const ICONS = { word: FileText, excel: FileSpreadsheet, powerpoint: Presentation } as const;

/** Créer un PDF depuis un document Word, Excel ou PowerPoint, avec le logiciel installé. */
export function OfficeDialog({ engine, file, onDone }: { engine: EngineClient; file: string; onDone: (path: string | null) => void }) {
  const [source, setSource] = useState<OfficeSource | null>(null);
  const [tool, setTool] = useState<OfficeTool>("office");
  const [wide, setWide] = useState(false);
  const [stopping, setStopping] = useState(false);
  const { busy, error, create } = useCreate(engine, onDone);
  const name = file.split(/[\\/]/).pop() ?? file;

  useEffect(() => {
    let left = false;
    engine
      .officeSource(file)
      .catch((): OfficeSource => ({ kind: "word", tools: [], fromInternet: false }))
      .then((s) => {
        if (left) return;
        setSource(s);
        setTool(s.tools[0] ?? "office");
      });
    return () => {
      left = true;
    };
  }, [engine, file]);

  const label = (x: OfficeTool) => (x === "libreoffice" ? "LibreOffice" : APPS[source?.kind ?? "word"]);
  const Icon = ICONS[source?.kind ?? "word"];
  const possible = !!source?.tools.length;
  const fits = source?.kind === "excel" && tool === "office";
  const run = () => {
    setStopping(false);
    void create((path) => engine.createFromOffice(file, path, { tool, onePageWide: fits && wide }), file.replace(/\.[^.\\/]*$/, ".pdf"));
  };
  return (
    <Dialog
      title={t("Convertir en PDF")}
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => !o && !busy && onDone(null)}
      footer={(close) => (
        <>
          <Button
            isDisabled={busy && stopping}
            onPress={() => {
              if (!busy) return close();
              setStopping(true);
              void engine.cancelOffice().catch(() => undefined);
            }}
          >
            {busy ? t("Arrêter") : possible || !source ? t("Annuler") : t("Fermer")}
          </Button>
          {(possible || !source) && (
            <Button variant="primary" isPending={busy} isDisabled={!source} onPress={run}>
              {t("Créer le PDF…")}
            </Button>
          )}
        </>
      )}
    >
      <div className="flex flex-col gap-4 text-base" data-create-pdf>
        <p className="flex items-center gap-2 font-medium">
          <Icon size={18} aria-hidden className="shrink-0 text-accent-text" />
          <span className="min-w-0 break-words">{name}</span>
        </p>
        {source && !possible && <p role="alert">{t("Il faut Microsoft Office ou LibreOffice sur cet ordinateur pour convertir ce fichier. LibreOffice est gratuit ; une fois installé, recommencez.")}</p>}
        {possible && (
          <>
            {source.fromInternet && (
              <p className="flex items-start gap-2 text-sm">
                <TriangleAlert size={16} aria-hidden className="mt-0.5 shrink-0 text-warning" />
                {t("Ce fichier vient d'Internet. Le convertir l'ouvre dans {name}, macros interdites : continuez seulement si vous savez d'où il vient.", { name: label(tool) })}
              </p>
            )}
            {source.tools.length > 1 ? (
              <Select label={t("Convertir avec")} options={source.tools.map((x) => ({ id: x, label: label(x) }))} selectedKey={tool} onSelectionChange={(k) => setTool(k === "libreoffice" ? "libreoffice" : "office")} isDisabled={busy} className="w-64" />
            ) : (
              <p className="text-sm text-muted">{t("Converti sur cet ordinateur avec {name}.", { name: label(tool) })}</p>
            )}
            {fits && (
              <Checkbox isSelected={wide} onChange={setWide} isDisabled={busy}>
                {t("Réduire chaque feuille à la largeur d'une page")}
              </Checkbox>
            )}
            <p className="text-sm text-muted" role="status">
              {!busy ? t("Le fichier d'origine n'est pas modifié. S'il est ouvert, enregistrez-le d'abord : seul ce qui est enregistré est converti.") : stopping ? t("Arrêt demandé…") : t("Conversion avec {name}… Un long document peut prendre une minute.", { name: label(tool) })}
            </p>
          </>
        )}
        <Failure error={error} />
      </div>
    </Dialog>
  );
}
