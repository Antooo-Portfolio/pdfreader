/** Phase 2, « Liens » : cible d'un lien (page du document ou adresse web), à créer ou à modifier ;
 *  un lien existant peut aussi être supprimé. */
import { t, Button, Dialog, RadioGroup, TextField } from "@pdfreader/ui";
import { useState } from "react";
import type { LinkAction, LinkTarget } from "./engine";

export function LinkDialog({
  pageCount,
  current,
  existing,
  busy,
  error,
  onSubmit,
  onDelete,
  onClose,
}: {
  pageCount: number;
  /** Page du lien (index à partir de 0) : cible proposée pour un nouveau lien vers une page. */
  current: number;
  /** Action du lien modifié (absent : nouveau lien). */
  existing?: LinkAction;
  busy: boolean;
  /** Erreur à afficher sous l'adresse (adresse refusée). */
  error: string | null;
  onSubmit: (target: LinkTarget) => void;
  onDelete?: () => void;
  onClose: () => void;
}) {
  const [kind, setKind] = useState<"page" | "uri">(existing?.kind === "goto" ? "page" : existing?.kind === "uri" ? "uri" : "uri");
  const [page, setPage] = useState(String(existing?.kind === "goto" ? existing.page + 1 : Math.min(pageCount, current + 1)));
  const [uri, setUri] = useState(existing?.kind === "uri" ? existing.uri : "");
  const n = Number(page);
  const pageError = kind === "page" && page.trim() !== "" && !(Number.isInteger(n) && n >= 1 && n <= pageCount) ? t("Entre 1 et {count}", { count: pageCount }) : null;
  const valid = kind === "page" ? !pageError && page.trim() !== "" : uri.trim() !== "";
  const submit = () => {
    if (!valid || busy) return;
    onSubmit(kind === "page" ? { kind: "page", page: n - 1 } : { kind: "uri", uri: uri.trim() });
  };
  return (
    <Dialog
      title={existing ? t("Modifier le lien") : t("Nouveau lien")}
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => {
        if (!o && !busy) onClose();
      }}
      footer={(close) => (
        <>
          {onDelete && (
            <Button onPress={onDelete} isDisabled={busy} className="mr-auto">
              {t("Supprimer le lien")}
            </Button>
          )}
          <Button onPress={close} isDisabled={busy}>
            {t("Annuler")}
          </Button>
          <Button variant="primary" onPress={submit} isPending={busy} isDisabled={!valid}>
            {existing ? t("Enregistrer") : t("Créer le lien")}
          </Button>
        </>
      )}
    >
      <form
        className="flex flex-col gap-3 text-base"
        data-link-dialog
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <RadioGroup
          label={t("Le lien mène à")}
          value={kind}
          onChange={(v) => setKind(v as "page" | "uri")}
          isDisabled={busy}
          options={[
            { id: "uri", label: t("Une adresse web ou e-mail") },
            { id: "page", label: t("Une page de ce document") },
          ]}
        />
        {kind === "uri" ? (
          <TextField
            label={t("Adresse")}
            placeholder={t("par exemple www.exemple.fr")}
            value={uri}
            onChange={setUri}
            autoFocus
            isDisabled={busy}
            isInvalid={!!error}
            errorMessage={error ?? undefined}
          />
        ) : (
          <TextField label={t("Numéro de page")} inputMode="numeric" value={page} onChange={setPage} autoFocus isDisabled={busy} isInvalid={!!pageError} errorMessage={pageError ?? undefined} className="max-w-40" />
        )}
      </form>
    </Dialog>
  );
}
