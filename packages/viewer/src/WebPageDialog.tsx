/** Créer un PDF depuis une page web : adresse, format, puis la page est chargée à part et mise en PDF. */
import { Button, Checkbox, Dialog, t, TextField } from "@pdfreader/ui";
import { useState } from "react";
import { Failure, PageFormat, useCreate, usePageFormat } from "./CreatePdfDialog";
import type { EngineClient } from "./engine";

/** Adresse complète, ou `null` si ce n'est pas celle d'une page web. « exemple.fr » devient « https://exemple.fr/ ». */
export function webAddress(typed: string): string | null {
  const s = typed.trim();
  if (!s || /\s/.test(s)) return null;
  // « exemple.fr:8080 » n'annonce pas un protocole.
  const scheme = /^([a-z][a-z0-9+.-]*):(?!\d+(\/|$))/i.exec(s)?.[1]?.toLowerCase();
  if (scheme && scheme !== "http" && scheme !== "https") return null;
  try {
    const u = new URL(scheme ? s : `https://${s}`);
    if (!u.hostname || (!scheme && !u.hostname.includes(".") && u.hostname !== "localhost")) return null;
    return u.href.length <= 4096 ? u.href : null;
  } catch {
    return null;
  }
}

export function webFailure(m: string): string | null {
  const status = /web_status : (\d+)/.exec(m)?.[1];
  if (status === "404" || status === "410") return t("Cette page n'existe pas (erreur {code}). Vérifiez l'adresse.", { code: status });
  if (status === "401" || status === "403") return t("Ce site refuse l'accès à cette page (erreur {code}) : elle demande peut-être de se connecter.", { code: status });
  if (status) return t("Ce site a répondu par une erreur ({code}). Réessayez plus tard.", { code: status });
  if (m.includes("web_address")) return t("Cette adresse n'est pas celle d'une page web.");
  if (m.includes("web_unreachable")) return t("Cette page n'a pas pu être chargée. Vérifiez l'adresse et votre connexion à Internet.");
  if (m.includes("web_is_pdf")) return t("Cette adresse est déjà un PDF : ouvrez-la dans votre navigateur pour le télécharger.");
  if (m.includes("web_file")) return t("Cette adresse donne un fichier à télécharger, pas une page.");
  if (m.includes("web_busy")) return t("Une page est déjà en cours de conversion.");
  if (m.includes("web_failed")) return t("Cette page n'a pas pu être mise en PDF.");
  return null;
}

export function WebPageDialog({ engine, onDone }: { engine: EngineClient; onDone: (path: string | null) => void }) {
  const [typed, setTyped] = useState("");
  const [backgrounds, setBackgrounds] = useState(true);
  const [header, setHeader] = useState(false);
  const [stopping, setStopping] = useState(false);
  const page = usePageFormat();
  const { busy, error, create } = useCreate(engine, onDone, webFailure);
  const url = webAddress(typed);
  const run = async () => {
    if (!url) return;
    setStopping(false);
    const name = new URL(url).hostname.replace(/^www\./, "").replace(/[\\/:*?"<>|]/g, " ");
    await create((path) => engine.createFromWeb({ url, width: page.width, height: page.height, backgrounds, header }, path), `${name}.pdf`);
  };
  return (
    <Dialog
      title={t("Créer un PDF depuis une page web")}
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => !o && !busy && onDone(null)}
      footer={(close) => (
        <>
          {busy ? (
            <Button
              isDisabled={stopping}
              onPress={() => {
                setStopping(true);
                void engine.cancelWeb();
              }}
            >
              {t("Arrêter")}
            </Button>
          ) : (
            <Button onPress={close}>{t("Annuler")}</Button>
          )}
          <Button variant="primary" isPending={busy} isDisabled={!url} onPress={() => void run()}>
            {t("Créer le PDF…")}
          </Button>
        </>
      )}
    >
      <div className="flex flex-col gap-4 text-base" data-create-pdf>
        <TextField
          label={t("Adresse de la page")}
          value={typed}
          onChange={setTyped}
          onKeyDown={(e) => e.key === "Enter" && !busy && void run()}
          maxLength={4096}
          isDisabled={busy}
          description={typed.trim() && !url ? t("Exemple : https://www.exemple.fr/article") : undefined}
          autoFocus
        />
        <div className="flex flex-wrap items-end gap-4">
          <PageFormat page={page} isDisabled={busy} />
        </div>
        <div className="flex flex-col gap-2">
          <Checkbox isSelected={backgrounds} onChange={setBackgrounds} isDisabled={busy}>
            {t("Garder les couleurs et les images de fond")}
          </Checkbox>
          <Checkbox isSelected={header} onChange={setHeader} isDisabled={busy}>
            {t("Ajouter le titre, l'adresse et la date sur chaque page")}
          </Checkbox>
        </div>
        <p className="text-sm text-muted" role="status">
          {busy
            ? stopping
              ? t("Arrêt demandé…")
              : t("Chargement de la page… Une longue page peut prendre une minute.")
            : t("PDFReader se connecte à ce site pour charger la page, comme un navigateur mais sans vos comptes ni vos cookies : une page qui demande de se connecter ne sera pas celle que vous voyez.")}
        </p>
        <Failure error={error} />
      </div>
    </Dialog>
  );
}
