/** Phase 2, « Comparer deux PDF » : choix de l'ancienne et de la nouvelle version. Les deux fichiers
 *  sont ouverts à part, tels qu'ils sont enregistrés ; aucun n'est modifié. */
import { t, Button, Dialog, Menu, MenuItem, MenuSection, MenuSeparator, MenuTrigger, TextField } from "@pdfreader/ui";
import { ArrowDownUp, FileText, FolderOpen } from "lucide-react";
import { useState } from "react";
import { type DocInfo, type EngineClient, isOpenError } from "./engine";

export interface OpenFile {
  path: string;
  name: string;
  dirty: boolean;
}

interface Slot {
  path: string;
  password: string;
  /** Mot de passe demandé (ou refusé). */
  locked: boolean;
  error: string | null;
}

const slot = (path: string): Slot => ({ path, password: "", locked: false, error: null });
const nameOf = (p: string) => p.split(/[\\/]/).pop() ?? p;
const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

export function CompareDialog({
  engine,
  openFiles,
  current,
  onReady,
  onClose,
}: {
  engine: EngineClient;
  openFiles: OpenFile[];
  /** Document affiché : proposé comme nouvelle version. */
  current: string | null;
  onReady: (old: DocInfo, next: DocInfo) => void;
  onClose: () => void;
}) {
  const [slots, setSlots] = useState<[Slot | null, Slot | null]>([null, current ? slot(current) : null]);
  const [busy, setBusy] = useState(false);
  const set = (i: number, s: Slot | null) => setSlots((cur) => (i === 0 ? [s, cur[1]] : [cur[0], s]));
  const [old, next] = slots;
  const twin = !!old && !!next && same(old.path, next.path);
  const unsaved = openFiles.filter((f) => f.dirty && slots.some((s) => s && same(s.path, f.path)));

  const browse = async (i: number) => {
    const files = await engine.pickFiles();
    const first = files[0];
    if (!first) return;
    // Deux fichiers choisis d'un coup : les deux versions.
    if (files[1] && !slots[1 - i]) setSlots([slot(first), slot(files[1])]);
    else set(i, slot(first));
  };

  const run = async () => {
    if (!old || !next || twin || busy) return;
    setBusy(true);
    const opened: DocInfo[] = [];
    for (const [i, s] of [old, next].entries()) {
      try {
        opened.push(await engine.open(s.path, s.password || undefined));
        set(i, { ...s, error: null });
      } catch (e) {
        const kind = isOpenError(e) ? e.kind : null;
        const locked = kind === "password_required" || kind === "wrong_password";
        set(i, {
          ...s,
          locked: locked || s.locked,
          error:
            kind === "password_required"
              ? null
              : kind === "wrong_password"
                ? t("Mot de passe incorrect. Réessayez.")
                : kind === "not_found"
                  ? t("Ce fichier est introuvable : il a peut-être été déplacé ou supprimé.")
                  : kind === "corrupted"
                    ? t("Ce fichier est endommagé ou n'est pas un PDF valide.")
                    : t("Impossible d'ouvrir ce fichier ({detail}).", { detail: isOpenError(e) ? (e.detail ?? e.kind) : String(e) }),
        });
        for (const d of opened) engine.close(d.id);
        setBusy(false);
        return;
      }
    }
    onReady(opened[0]!, opened[1]!);
  };

  const field = (i: number, label: string) => {
    const s = slots[i];
    return (
      <div role="group" aria-label={label} data-compare-slot={i === 0 ? "old" : "new"} className="flex flex-col gap-2 rounded-lg border border-border bg-surface p-3">
        <div className="flex items-center gap-3">
          <FileText size={20} aria-hidden className="shrink-0 text-muted" />
          <div className="min-w-0 flex-1">
            <div className="text-xs text-muted">{label}</div>
            <div className="truncate" title={s?.path}>
              {s ? nameOf(s.path) : <span className="text-muted">{t("Aucun fichier choisi")}</span>}
            </div>
            {s && <div className="truncate text-xs text-muted">{s.path.slice(0, -nameOf(s.path).length - 1)}</div>}
          </div>
          {openFiles.length > 0 ? (
            <MenuTrigger>
              <Button isDisabled={busy} aria-label={`${t("Choisir…")} ${label}`}>
                {t("Choisir…")}
              </Button>
              <Menu
                aria-label={label}
                onAction={(k) => {
                  if (k === "browse") void browse(i);
                  else {
                    const f = openFiles[Number(k)];
                    if (f) set(i, slot(f.path));
                  }
                }}
              >
                <MenuSection title={t("Documents ouverts")}>
                  {openFiles.map((f, n) => (
                    <MenuItem key={f.path} id={String(n)}>
                      {f.name}
                    </MenuItem>
                  ))}
                </MenuSection>
                <MenuSeparator />
                <MenuSection>
                  <MenuItem id="browse" icon={<FolderOpen size={16} />}>
                    {t("Parcourir…")}
                  </MenuItem>
                </MenuSection>
              </Menu>
            </MenuTrigger>
          ) : (
            <Button isDisabled={busy} onPress={() => void browse(i)} aria-label={`${t("Choisir…")} ${label}`}>
              {t("Choisir…")}
            </Button>
          )}
        </div>
        {s?.locked && (
          <TextField
            label={t("Mot de passe de « {name} »", { name: nameOf(s.path) })}
            type="password"
            autoFocus
            value={s.password}
            onChange={(password) => set(i, { ...s, password })}
            isInvalid={!!s.error}
            errorMessage={s.error ?? undefined}
            isDisabled={busy}
          />
        )}
        {s?.error && !s.locked && (
          <p role="alert" className="text-sm text-danger">
            {s.error}
          </p>
        )}
      </div>
    );
  };

  return (
    <Dialog
      title={t("Comparer deux fichiers")}
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => !o && !busy && onClose()}
      footer={(close) => (
        <>
          <Button onPress={close} isDisabled={busy}>
            {t("Annuler")}
          </Button>
          <Button variant="primary" onPress={() => void run()} isPending={busy} isDisabled={!old || !next || twin}>
            {t("Comparer")}
          </Button>
        </>
      )}
    >
      <form
        className="flex flex-col gap-3 text-base"
        data-compare-dialog
        onSubmit={(e) => {
          e.preventDefault();
          void run();
        }}
      >
        {field(0, t("Ancienne version"))}
        <Button size="sm" variant="ghost" className="self-center" icon={<ArrowDownUp size={15} />} isDisabled={busy || (!old && !next)} onPress={() => setSlots([next, old])}>
          {t("Inverser")}
        </Button>
        {field(1, t("Nouvelle version"))}
        {twin && <p className="text-sm text-danger">{t("Choisissez deux fichiers différents.")}</p>}
        {unsaved.map((f) => (
          <p key={f.path} className="text-sm text-warning">
            {t("« {name} » a des modifications non enregistrées : elles ne seront pas comparées. Enregistrez-le d'abord pour en tenir compte.", { name: f.name })}
          </p>
        ))}
        <p className="text-sm text-muted">{t("Le texte, la mise en forme, les images et les dessins sont comparés ; les commentaires sont ignorés. Vos fichiers ne sont pas modifiés.")}</p>
        {/* Entrée dans le champ du mot de passe valide la boîte. */}
        <button type="submit" hidden aria-hidden tabIndex={-1} />
      </form>
    </Dialog>
  );
}
