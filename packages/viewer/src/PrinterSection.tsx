/** Préférences : ajouter ou retirer l'imprimante « PDFReader », qui fait un PDF de ce qu'on imprime. */
import { t, Button, Spinner } from "@pdfreader/ui";
import { Printer, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import type { EngineClient, PrinterState } from "./engine";

function reason(m: string): string {
  if (m.includes("printer_refused")) return t("Rien n'a changé : l'autorisation n'a pas été donnée.");
  if (m.includes("printer_name")) return t("Une autre imprimante porte déjà ce nom, ou un autre compte de cet ordinateur l'a ajoutée.");
  if (m.includes("printer_driver")) return t("Il manque un élément de Windows : dans « Fonctionnalités de Windows », activez « Impression au format PDF de Microsoft », puis réessayez.");
  return t("Windows n'a pas pu modifier les imprimantes.");
}

export function PrinterSection({ engine }: { engine: EngineClient }) {
  const [state, setState] = useState<PrinterState | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let gone = false;
    void engine.printerState().then((s) => !gone && setState(s));
    return () => {
      gone = true;
    };
  }, [engine]);

  if (!state?.offered) return null;

  const change = async (on: boolean) => {
    setBusy(true);
    setError(null);
    try {
      await engine.printerSet(on);
    } catch (e) {
      setError(reason(String(e)));
    }
    setState(await engine.printerState());
    setBusy(false);
  };

  return (
    <section className="flex flex-col gap-2" data-printer={state.installed ? "on" : "off"}>
      <h3 className="text-base font-semibold">{t("Imprimer en PDF depuis un autre logiciel")}</h3>
      <p className="text-sm text-muted">
        {state.installed
          ? t("Dans n'importe quel logiciel, choisissez l'imprimante « {name} » : PDFReader demande où enregistrer le PDF, puis l'ouvre.", { name: state.name })
          : t("Ajoute à Windows une imprimante « {name} ». Ce que vous imprimez dessus devient un PDF, que PDFReader propose d'enregistrer. Un petit programme sans fenêtre démarre avec Windows pour recevoir ces impressions. L'imprimante ne sert qu'à votre compte.", { name: state.name })}
      </p>
      <div className="flex items-center gap-3">
        <Button size="sm" isDisabled={busy} icon={state.installed ? <Trash2 size={16} /> : <Printer size={16} />} onPress={() => void change(!state.installed)}>
          {state.installed ? t("Retirer l'imprimante") : t("Ajouter l'imprimante")}
        </Button>
        {busy && <Spinner label="" />}
        <span role="status" className="text-sm text-muted">
          {busy ? t("En attente de l'autorisation de Windows…") : t("Windows demande l'accord d'un administrateur.")}
        </span>
      </div>
      {error && (
        <p role="alert" className="text-sm text-danger">
          {error}
        </p>
      )}
    </section>
  );
}
