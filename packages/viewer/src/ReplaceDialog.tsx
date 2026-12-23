/** Phase 2, « Remplacer des pages » : les pages choisies prennent le contenu de pages d'un autre PDF
 *  (ou d'une image). Leurs signets, liens et champs restent en place. Annulable. */
import { t, Button, Checkbox, Dialog, Menu, MenuItem, MenuSection, MenuSeparator, MenuTrigger, Spinner, TextField } from "@pdfreader/ui";
import { ArrowRight, FileText, FolderOpen } from "lucide-react";
import { useEffect, useState } from "react";
import type { OpenFile } from "./CompareDialog";
import { type DocInfo, type EngineClient, isImagePath, isOpenError, type PageOp } from "./engine";
import { rangesLabel } from "./OrganizeView";
import { parseRange } from "./prefs";

const nameOf = (p: string) => p.split(/[\\/]/).pop() ?? p;
/** Aperçus montrés : largeur et hauteur au plus (px CSS), nombre de paires. */
const THUMB = { w: 84, h: 112 };
const PAIRS = 3;

export function ReplaceDialog({
  engine,
  info,
  versions,
  dpr,
  chosen,
  openFiles,
  onReplace,
  onClose,
}: {
  engine: EngineClient;
  info: DocInfo;
  /** Version de l'image de chaque page (elle change avec les commentaires). */
  versions: Record<number, number>;
  dpr: number;
  /** Pages choisies dans la grille (index à partir de 0). */
  chosen: number[];
  /** Autres documents ouverts, proposés comme source. */
  openFiles: OpenFile[];
  /** Applique ; false : refusé (déjà signalé). */
  onReplace: (op: Extract<PageOp, { kind: "replace" }>) => Promise<boolean>;
  onClose: () => void;
}) {
  const [path, setPath] = useState<string | null>(null);
  const [src, setSrc] = useState<DocInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [oldText, setOldText] = useState(() => rangesLabel(chosen));
  /** Saisie de l'utilisateur ; null : autant de pages que celles à remplacer, depuis la première. */
  const [newText, setNewText] = useState<string | null>(null);
  const [keepComments, setKeepComments] = useState(true);
  const [busy, setBusy] = useState(false);
  const image = !!path && isImagePath(path);

  // Le fichier choisi est ouvert à part, pour compter ses pages et les montrer.
  useEffect(() => {
    setSrc(null);
    setError(null);
    setNewText(null);
    if (!path || isImagePath(path)) return;
    let alive = true;
    let id: number | null = null;
    engine.open(path).then(
      (d) => {
        if (!alive) return engine.close(d.id);
        id = d.id;
        setSrc(d);
      },
      (e) => {
        if (!alive) return;
        const kind = isOpenError(e) ? e.kind : null;
        setError(
          kind === "password_required"
            ? t("Ce fichier est protégé par un mot de passe : ses pages ne peuvent pas être utilisées ici.")
            : kind === "not_found"
              ? t("Ce fichier est introuvable : il a peut-être été déplacé ou supprimé.")
              : t("Ce fichier n'a pas pu être lu : il est peut-être endommagé."),
        );
      },
    );
    return () => {
      alive = false;
      if (id !== null) engine.close(id);
    };
  }, [engine, path]);

  const browse = async () => {
    const [first] = await engine.pickFiles("pdfAndImages");
    if (first) setPath(first);
  };

  const parsed = parseRange(oldText, info.pageCount);
  const old = typeof parsed === "string" ? null : [...parsed].sort((a, b) => a - b);
  const count = image ? 1 : (src?.pageCount ?? 0);
  const shownNew = newText ?? (count ? rangesLabel(Array.from({ length: Math.min(count, old?.length || 1) }, (_, i) => i)) : "");
  const wanted = count ? parseRange(shownNew, count) : null;
  const from = Array.isArray(wanted) ? wanted : null;
  const ready = !!path && !!old?.length && !!from?.length;
  const extra = ready ? from.length - old.length : 0;
  const unsaved = openFiles.find((f) => f.dirty && f.path === path);

  const run = async () => {
    if (!ready || busy) return;
    setBusy(true);
    const done = await onReplace({ kind: "replace", pages: old, path, from, keepComments });
    if (done) onClose();
    else setBusy(false);
  };

  const thumb = (d: DocInfo, page: number, version: number, label: string) => {
    const [w, h] = d.pages[page] ?? [595, 842];
    const k = Math.min(THUMB.w / w, THUMB.h / h);
    return (
      <span className="grid place-items-center" style={{ width: THUMB.w, height: THUMB.h }}>
        <img src={engine.tileUrl(d.id, d.generation, version, page, Math.round(k * dpr * 10000) / 10000, 0, 0)} alt={label} className="bg-page shadow-sm" style={{ width: w * k, height: h * k }} />
      </span>
    );
  };

  return (
    <Dialog
      title={t("Remplacer des pages")}
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => !o && !busy && onClose()}
      footer={(close) => (
        <>
          <Button onPress={close} isDisabled={busy}>
            {t("Annuler")}
          </Button>
          <Button variant="primary" onPress={() => void run()} isPending={busy} isDisabled={!ready}>
            {t("Remplacer")}
          </Button>
        </>
      )}
    >
      <form
        className="flex flex-col gap-3 text-base"
        data-replace-dialog
        onSubmit={(e) => {
          e.preventDefault();
          void run();
        }}
      >
        <TextField label={t("Pages à remplacer")} description={t("Exemple : 2-4, 7. Ce document a {total} pages.", { total: info.pageCount })} value={oldText} onChange={setOldText} isInvalid={typeof parsed === "string"} errorMessage={typeof parsed === "string" ? parsed : undefined} isDisabled={busy} />
        <div role="group" aria-label={t("Fichier des nouvelles pages")} className="flex items-center gap-3 rounded-lg border border-border bg-surface p-3">
          <FileText size={20} aria-hidden className="shrink-0 text-muted" />
          <div className="min-w-0 flex-1">
            <div className="text-xs text-muted">{t("Fichier des nouvelles pages")}</div>
            <div className="truncate" title={path ?? undefined}>
              {path ? nameOf(path) : <span className="text-muted">{t("Aucun fichier choisi")}</span>}
            </div>
          </div>
          {openFiles.length > 0 ? (
            <MenuTrigger>
              <Button isDisabled={busy}>{t("Choisir…")}</Button>
              <Menu
                aria-label={t("Fichier des nouvelles pages")}
                onAction={(k) => {
                  if (k === "browse") void browse();
                  else setPath(openFiles[Number(k)]?.path ?? null);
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
            <Button isDisabled={busy} onPress={() => void browse()}>
              {t("Choisir…")}
            </Button>
          )}
        </div>
        {error && (
          <p role="alert" className="text-sm text-danger">
            {error}
          </p>
        )}
        {path && !image && !src && !error && <Spinner label={t("Ouverture du fichier")} />}
        {src && (
          <TextField
            label={t("Nouvelles pages")}
            description={t("Pages de « {name} », qui en a {total}.", { name: src.name, total: src.pageCount })}
            value={shownNew}
            onChange={setNewText}
            isInvalid={typeof wanted === "string"}
            errorMessage={typeof wanted === "string" ? wanted : undefined}
            isDisabled={busy}
          />
        )}
        {ready && src && (
          <div className="flex flex-wrap items-center gap-x-6 gap-y-3 rounded-lg border border-border bg-canvas p-3" data-replace-pairs>
            {from.slice(0, Math.min(PAIRS, old.length)).map((p, i) => (
              <span key={i} className="flex items-center gap-2">
                {thumb(info, old[i] ?? 0, versions[old[i] ?? 0] ?? 0, t("Page {page} actuelle", { page: (old[i] ?? 0) + 1 }))}
                <ArrowRight size={16} aria-hidden className="text-muted" />
                {thumb(src, p, 0, t("Nouvelle page {page}", { page: p + 1 }))}
              </span>
            ))}
            {Math.min(old.length, from.length) > PAIRS && <span className="text-sm text-muted">{t("et {count} autres", { count: Math.min(old.length, from.length) - PAIRS })}</span>}
          </div>
        )}
        {extra > 0 && <p className="text-sm">{t("Pages ajoutées à la suite, car les nouvelles sont plus nombreuses : {count}.", { count: extra })}</p>}
        {extra < 0 && <p className="text-sm text-warning">{t("Pages supprimées, car les nouvelles sont moins nombreuses : {pages}.", { pages: rangesLabel((old ?? []).slice(from?.length ?? 0)) })}</p>}
        {unsaved && <p className="text-sm text-warning">{t("« {name} » a des modifications non enregistrées : ses pages seront prises telles qu'elles sont enregistrées.", { name: unsaved.name })}</p>}
        <Checkbox isSelected={keepComments} onChange={setKeepComments} isDisabled={busy}>
          {t("Garder les commentaires des pages remplacées")}
        </Checkbox>
        <p className="text-sm text-muted">{t("Les signets, les liens et les champs de formulaire des pages remplacées restent en place.")}</p>
        <button type="submit" hidden aria-hidden tabIndex={-1} />
      </form>
    </Dialog>
  );
}
