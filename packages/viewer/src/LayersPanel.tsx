/** Panneau Calques : afficher ou masquer les calques d'un plan. L'affichage choisi vaut pour l'écran,
 *  l'impression et les exports ; le fichier n'est pas modifié. */
import { Button, Checkbox, EmptyState, IconButton, PanelHeader, SearchField, Spinner, t, useToast } from "@pdfreader/ui";
import { Eye, EyeOff, Layers as LayersIcon, Lock, RotateCcw, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import type { DocInfo, EngineClient, LayerOp, LayersResult } from "./engine";

/** Au-delà, un champ permet de retrouver un calque par son nom. */
const FILTER_FROM = 12;
/** La lecture des calques parcourt tout le fichier : elle laisse d'abord les pages s'afficher. */
const READ_DELAY = 700;

export interface LayersState {
  data: LayersResult | null;
  error: string | null;
  run: (op: LayerOp) => Promise<void>;
}

export function useLayers(engine: EngineClient, info: DocInfo, isActive: boolean, isOpen: boolean, onRedraw: () => void): LayersState {
  const toast = useToast();
  const [data, setData] = useState<LayersResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** Génération du document dont les calques sont lus (ou en cours de lecture). */
  const read = useRef<number | null>(null);
  /** Lecture ratée : pas d'autre essai de soi-même (un fichier qui ferait tomber le moteur le ferait
   *  tomber sans fin, puisqu'il rouvre les documents). */
  const failed = useRef(false);
  const redraw = useRef(onRedraw);
  redraw.current = onRedraw;
  const { id, generation } = info;
  useEffect(() => {
    if (!isActive || failed.current || read.current === generation) return;
    const timer = setTimeout(
      () => {
        read.current = generation;
        engine
          .layers(id, { kind: "list" })
          .then((r) => {
            if (r.redraw) redraw.current();
            if (read.current === generation) setData(r);
          })
          .catch((e) => {
            failed.current = true;
            setError(String(e));
          });
      },
      isOpen ? 0 : READ_DELAY,
    );
    return () => clearTimeout(timer);
  }, [engine, id, generation, isActive, isOpen]);

  const run = useCallback(
    async (op: LayerOp) => {
      // La case répond tout de suite ; la page suit (jusqu'à quelques secondes pour un très gros plan).
      if (op.kind === "show") setData((d) => d && { ...d, on: op.on ? [...d.on, op.index] : d.on.filter((i) => i !== op.index) });
      try {
        const r = await engine.layers(id, op);
        setData(r);
        if (r.redraw) redraw.current();
      } catch {
        toast({ tone: "error", message: t("Les calques n'ont pas pu être changés.") });
        const r = await engine.layers(id, { kind: "list" }).catch(() => null);
        if (r) setData(r);
      }
    },
    [engine, id, toast],
  );
  return { data, error, run };
}

export function LayersPanel({ layers, onClose }: { layers: LayersState; onClose: () => void }) {
  const { data, error, run } = layers;
  const [filter, setFilter] = useState("");
  const wanted = filter.trim().toLocaleLowerCase();
  const rows = data?.rows ?? [];
  const count = rows.filter((r) => r.index !== null).length;
  const shown = wanted ? rows.filter((r) => r.index !== null && r.name.toLocaleLowerCase().includes(wanted)) : rows;
  const on = new Set(data?.on);
  const free = rows.filter((r) => r.index !== null && !r.locked);
  return (
    <section aria-label={t("Calques")} className="flex min-h-0 flex-1 flex-col">
      <PanelHeader
        title={t("Calques")}
        actions={
          <>
            <IconButton label={t("Tout afficher")} size="sm" icon={<Eye size={16} />} isDisabled={free.every((r) => on.has(r.index!))} onPress={() => void run({ kind: "all", on: true })} />
            <IconButton label={t("Tout masquer")} size="sm" icon={<EyeOff size={16} />} isDisabled={!free.some((r) => on.has(r.index!))} onPress={() => void run({ kind: "all", on: false })} />
            <IconButton label={t("Fermer le panneau")} size="sm" icon={<X size={16} />} onPress={onClose} />
          </>
        }
      />
      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto p-3" data-layers>
        {error && !data ? (
          <p className="text-sm text-danger">{error === "file_too_big" ? t("Ce document est trop gros pour en changer les calques.") : t("Les calques n'ont pas pu être lus.")}</p>
        ) : !data ? (
          <div className="grid place-items-center p-6">
            <Spinner label={t("Lecture des calques")} />
          </div>
        ) : count === 0 ? (
          <EmptyState icon={<LayersIcon size={24} />} title={t("Aucun calque")}>
            {t("Les plans et les cartes ont souvent des calques, que l'on affiche ou masque séparément.")}
          </EmptyState>
        ) : (
          <>
            {count > FILTER_FROM && <SearchField label={t("Chercher un calque")} placeholder={t("Chercher un calque")} size="sm" value={filter} onChange={setFilter} className="mb-2" />}
            <ul aria-label={t("Calques du document")} className="flex flex-col">
              {shown.map((r, i) => (
                <li key={r.index ?? `titre-${i}`} style={{ paddingInlineStart: wanted ? 0 : r.level * 18 }}>
                  {r.index === null ? (
                    <p className="flex min-h-7 items-center text-sm font-medium text-muted">{r.name}</p>
                  ) : (
                    <Checkbox isSelected={on.has(r.index)} isDisabled={r.locked} onChange={(v) => void run({ kind: "show", index: r.index!, on: v })}>
                      <span className="min-w-0 break-words" title={r.name}>
                        {r.name || t("Calque sans nom")}
                      </span>
                      {r.locked && (
                        <>
                          <Lock size={14} aria-hidden className="shrink-0 text-muted" />
                          <span className="sr-only">{t("(verrouillé par l'auteur)")}</span>
                        </>
                      )}
                    </Checkbox>
                  )}
                </li>
              ))}
            </ul>
            {wanted && shown.length === 0 && <p className="text-sm text-muted">{t("Aucun calque de ce nom.")}</p>}
            {data.changed && (
              <Button size="sm" className="mt-3 self-start" icon={<RotateCcw size={14} />} onPress={() => void run({ kind: "reset" })}>
                {t("Revenir à l'affichage d'origine")}
              </Button>
            )}
            <p className="mt-3 text-xs text-muted">{t("L'affichage choisi vaut aussi pour l'impression et les exports en image, Word, Excel et PowerPoint. Le fichier n'est pas modifié.")}</p>
          </>
        )}
      </div>
    </section>
  );
}
