/** Phase 2, « Nettoyer le document » : retire les informations cachées avant de partager un PDF
 *  (métadonnées, pièces jointes, scripts, commentaires, signets, texte invisible, calques masqués), dans
 *  une copie ou à la place du fichier, toujours réécrit en entier. */
import { t, Banner, Button, Checkbox, Dialog, useToast } from "@pdfreader/ui";
import { useState } from "react";
import type { CleanOptions, CleanReport, DocInfo, EngineClient, SaveResult } from "./engine";

/** Ce qui a été retiré, en une phrase. */
export function cleanSummary(r: CleanReport): string {
  const parts: string[] = [];
  if (r.metadata) parts.push(t("les métadonnées"));
  if (r.attachments) parts.push(r.attachments === 1 ? t("1 pièce jointe") : t("{count} pièces jointes", { count: r.attachments }));
  if (r.scripts) parts.push(r.scripts === 1 ? t("1 script ou action") : t("{count} scripts ou actions", { count: r.scripts }));
  if (r.comments) parts.push(r.comments === 1 ? t("1 commentaire") : t("{count} commentaires", { count: r.comments }));
  if (r.bookmarks) parts.push(t("les signets"));
  if (r.hiddenText) parts.push(t("le texte invisible"));
  if (r.hiddenLayers) parts.push(r.hiddenLayers === 1 ? t("1 calque masqué") : t("{count} calques masqués", { count: r.hiddenLayers }));
  return parts.length ? t("Retiré : {list}.", { list: parts.join(", ") }) : t("Aucune information cachée trouvée ; le fichier a été réécrit sans ses anciennes versions.");
}

export function CleanDialog({
  engine,
  info,
  onDone,
  onClose,
}: {
  engine: EngineClient;
  info: DocInfo;
  /** Fichier nettoyé enregistré et rouvert dans cet onglet. */
  onDone: (info: DocInfo, save: SaveResult) => void;
  onClose: () => void;
}) {
  const toast = useToast();
  const [o, setO] = useState<CleanOptions>({ metadata: true, attachments: true, scripts: true, comments: false, bookmarks: false, hiddenText: false, hiddenLayers: true });
  const [busy, setBusy] = useState(false);
  const set = (k: keyof CleanOptions) => (v: boolean) => setO((p) => ({ ...p, [k]: v }));
  const any = Object.values(o).some(Boolean);

  const run = async (copy: boolean) => {
    let path: string | null = null;
    if (copy) {
      path = await engine.pickSavePath(info.path.replace(/\.pdf$/i, "") + t(" (nettoyé).pdf"));
      if (!path) return;
    }
    setBusy(true);
    try {
      const r = await engine.clean(info.id, o, path);
      onDone(r.info, r.save);
      toast({ tone: "success", message: t("« {name} » nettoyé. {summary}", { name: r.info.name, summary: cleanSummary(r.report) }) });
      onClose();
    } catch (e) {
      const m = String(e);
      toast({
        tone: "error",
        message: m.includes("encrypted")
          ? t("Ce document est protégé par mot de passe : retirez d'abord la protection, nettoyez, puis protégez-le de nouveau.")
          : m.includes("modify_forbidden")
            ? t("L'auteur de ce document interdit d'en modifier le contenu.")
            : m.includes("file_changed")
              ? t("Le fichier a été modifié par un autre programme. Utilisez « Copie nettoyée… » pour ne rien perdre.")
              : m.includes("file_locked")
                ? t("Le fichier est ouvert dans un autre programme.")
                : t("Le nettoyage a échoué : {detail}", { detail: m }),
      });
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      title={t("Nettoyer le document")}
      isOpen
      isDismissable={!busy}
      onOpenChange={(v) => {
        if (!v && !busy) onClose();
      }}
      footer={(close) => (
        <>
          <Button onPress={close} isDisabled={busy}>
            {t("Annuler")}
          </Button>
          <Button onPress={() => void run(false)} isDisabled={busy || !any}>
            {t("Nettoyer et remplacer")}
          </Button>
          <Button variant="primary" onPress={() => void run(true)} isPending={busy} isDisabled={!any}>
            {t("Copie nettoyée…")}
          </Button>
        </>
      )}
    >
      <div className="flex flex-col gap-3 text-base" data-clean>
        {info.signatureCount > 0 && <Banner tone="warning">{t("Ce document est signé : le fichier sera réécrit et sa signature numérique ne sera plus valide. Gardez l'original.")}</Banner>}
        <p className="text-sm text-muted">{t("Retirez ce qui ne se voit pas avant de partager le document. Les modifications en cours sont incluses.")}</p>
        <Checkbox isSelected={o.metadata} onChange={set("metadata")} isDisabled={busy}>
          {t("Métadonnées (auteur, logiciel, dates, vignettes)")}
        </Checkbox>
        <Checkbox isSelected={o.attachments} onChange={set("attachments")} isDisabled={busy}>
          {t("Pièces jointes")}
        </Checkbox>
        <Checkbox isSelected={o.scripts} onChange={set("scripts")} isDisabled={busy}>
          {t("Scripts et actions automatiques (dont les calculs des formulaires)")}
        </Checkbox>
        <Checkbox isSelected={o.hiddenLayers} onChange={set("hiddenLayers")} isDisabled={busy}>
          {t("Calques masqués (ce que le document contient sans l'afficher)")}
        </Checkbox>
        <Checkbox isSelected={o.comments} onChange={set("comments")} isDisabled={busy}>
          {t("Commentaires et annotations (les champs et les liens restent)")}
        </Checkbox>
        <Checkbox isSelected={o.bookmarks} onChange={set("bookmarks")} isDisabled={busy}>
          {t("Signets")}
        </Checkbox>
        <Checkbox isSelected={o.hiddenText} onChange={set("hiddenText")} isDisabled={busy}>
          {t("Texte invisible (y compris celui ajouté par la reconnaissance du texte)")}
        </Checkbox>
        <p className="text-sm text-muted">{t("Le fichier est réécrit en entier : les anciennes versions gardées à l'intérieur disparaissent aussi.")}</p>
      </div>
    </Dialog>
  );
}
