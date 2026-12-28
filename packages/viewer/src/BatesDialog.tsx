/** Phase 2, « Numérotation Bates » : un numéro continu sur chaque page (préfixe, chiffres, suffixe),
 *  dans le document ouvert (annulable) ou dans une série de fichiers, dont des copies numérotées sont
 *  écrites dans un dossier. Le numéro suivant est retenu d'une fois sur l'autre. */
import { t, Button, ColorSwatches, Dialog, IconButton, NumberField, ProgressBar, RadioGroup, Select, Spinner, TextField, useToast } from "@pdfreader/ui";
import { ArrowDown, ArrowUp, FileText, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { fromHex, toHex } from "./annot";
import type { Bates, Corner, DocInfo, EngineClient, NumberedFile, StampsResult } from "./engine";
import { rangesLabel } from "./OrganizeView";
import { parseRange } from "./prefs";

const MM = 72 / 25.4;
const PREF = "bates";
/** Plus grand numéro que la boîte laisse choisir. */
const MAX = 999_999_999_999;
const CORNERS: Corner[] = ["topLeft", "topCenter", "topRight", "bottomLeft", "bottomCenter", "bottomRight"];

const defaults = (): Bates => ({ prefix: "", suffix: "", digits: 6, start: 1, corner: "bottomRight", size: 10, color: [0, 0, 0], margin: 10 * MM, pages: [] });

/** Réglage de la dernière fois ; une valeur inattendue est ignorée. */
function remembered(raw: unknown): Bates {
  const d = defaults();
  if (!raw || typeof raw !== "object") return d;
  const o = raw as Partial<Record<keyof Bates, unknown>>;
  const num = (v: unknown, lo: number, hi: number, or: number) => (typeof v === "number" && v >= lo && v <= hi ? v : or);
  const str = (v: unknown) => (typeof v === "string" ? v.slice(0, 60) : "");
  const color = o.color;
  return {
    prefix: str(o.prefix),
    suffix: str(o.suffix),
    digits: Math.round(num(o.digits, 1, 15, d.digits)),
    start: Math.round(num(o.start, 0, MAX, d.start)),
    corner: CORNERS.find((c) => c === o.corner) ?? d.corner,
    size: num(o.size, 4, 72, d.size),
    color: Array.isArray(color) && color.length === 3 && color.every((c) => Number.isInteger(c) && c >= 0 && c <= 255) ? (color as Bates["color"]) : d.color,
    margin: num(o.margin, 0, 200, d.margin),
    pages: [],
  };
}

const label = (c: Bates, n: number) => c.prefix + String(n).padStart(c.digits, "0") + c.suffix;
const span = (c: Bates, first: number, count: number) => (count === 1 ? label(c, first) : `${label(c, first)} – ${label(c, first + count - 1)}`);
const name = (p: string) => p.split(/[\\/]/).pop() ?? p;

function reason(e: unknown): string {
  const m = String(e);
  if (m.includes("encrypted")) return t("protégé par un mot de passe");
  if (m.includes("_forbidden")) return t("modification interdite par l'auteur");
  return t("illisible");
}

type Props = { engine: EngineClient; onClose: () => void } & (
  | { info: DocInfo; files?: undefined; /** Document modifié, avec le message à afficher (annulable). */ onApplied: (r: StampsResult, message: string) => void }
  | { info?: undefined; files: string[]; onApplied?: undefined }
);

export function BatesDialog({ engine, info, files: initial, onApplied, onClose }: Props) {
  const toast = useToast();
  const [cfg, setCfg] = useState<Bates | null>(null);
  const [hasCurrent, setHasCurrent] = useState(false);
  const [ranged, setRanged] = useState(false);
  const [range, setRange] = useState("");
  const [busy, setBusy] = useState(false);
  const [files, setFiles] = useState(() => [...new Set(initial ?? [])]);
  const [read, setRead] = useState<Record<string, NumberedFile | { error: string }>>({});
  const [progress, setProgress] = useState<number | null>(null);
  const stop = useRef(false);
  const asked = useRef(new Set<string>());
  const docId = info?.id;

  useEffect(() => {
    let live = true;
    void (async () => {
      const prefs = await engine.preferences().catch(() => ({}) as Record<string, unknown>);
      const current = docId === undefined ? null : await engine.stamps(docId, { kind: "current" }).then((r) => r.bates, () => null);
      if (!live) return;
      setCfg(current ?? remembered(prefs[PREF]));
      if (current) {
        setHasCurrent(true);
        if (current.pages.length) {
          setRanged(true);
          setRange(rangesLabel(current.pages));
        }
      }
    })();
    return () => {
      live = false;
    };
  }, [engine, docId]);

  // Pages de chaque fichier, lues une fois.
  useEffect(() => {
    for (const f of files) {
      if (asked.current.has(f)) continue;
      asked.current.add(f);
      engine.numberFile(f, null).then(
        (r) => setRead((m) => ({ ...m, [f]: r })),
        (e) => setRead((m) => ({ ...m, [f]: { error: reason(e) } })),
      );
    }
  }, [engine, files]);

  if (!cfg) return null;
  const set = (p: Partial<Bates>) => setCfg((c) => c && { ...c, ...p });
  const pages = info && ranged ? parseRange(range, info.pageCount) : [];
  const rangeError = typeof pages === "string" && range.trim() ? pages : null;
  const count = info ? (ranged ? pages.length : info.pageCount) : files.reduce((n, f) => n + ((read[f] as NumberedFile | undefined)?.pages ?? 0), 0);
  const ready = files.every((f) => read[f] && !("error" in read[f]));
  const invalid = info ? typeof pages === "string" || !count : !files.length || !ready;
  const signed = files.some((f) => (read[f] as NumberedFile | undefined)?.signed);

  /** Retient le réglage ; la fois suivante, la numérotation continue. */
  const remember = (next: number) => void engine.setPreference(PREF, { ...cfg, start: Math.min(next, MAX), pages: [] }).catch(() => undefined);
  const fail = (e: unknown) => toast({ tone: "error", message: String(e).includes("modify_forbidden") ? t("L'auteur de ce document interdit d'en modifier le contenu.") : t("La numérotation a échoué : {detail}", { detail: String(e) }) });

  const applyToDoc = async (remove: boolean) => {
    if (!info || typeof pages === "string") return;
    setBusy(true);
    try {
      const r = await engine.stamps(info.id, remove ? { kind: "removeNumbers" } : { kind: "number", config: { ...cfg, pages } });
      if (!remove) remember(cfg.start + r.count);
      onApplied(r, remove ? t("Numéros retirés.") : t("Pages numérotées : {range}.", { range: span(cfg, cfg.start, r.count) }));
      onClose();
    } catch (e) {
      fail(e);
      setBusy(false);
    }
  };
  const applyToFiles = async () => {
    const folder = await engine.pickFolder();
    if (!folder) return;
    stop.current = false;
    setBusy(true);
    let next = cfg.start;
    let done = 0;
    try {
      for (const f of files) {
        if (stop.current) break;
        setProgress(done);
        try {
          next += (await engine.numberFile(f, { ...cfg, start: next, pages: [] }, folder)).pages;
        } catch (e) {
          toast({ tone: "error", message: t("La numérotation s'est arrêtée à « {name} » : {detail}. Copies déjà prêtes : {count}.", { name: name(f), detail: String(e).includes("folder_missing") ? t("dossier introuvable") : String(e), count: done }) });
          return;
        }
        done++;
      }
      toast({
        tone: stop.current ? "info" : "success",
        message: stop.current
          ? t("Numérotation arrêtée. Copies déjà prêtes : {count}.", { count: done })
          : t("Fichiers numérotés dans « {folder} » ({count}) : {range}.", { count: done, folder: name(folder), range: span(cfg, cfg.start, next - cfg.start) }),
      });
      onClose();
    } finally {
      if (done) remember(next);
      setProgress(null);
      setBusy(false);
    }
  };
  const move = (i: number, d: number) =>
    setFiles((l) => {
      const n = [...l];
      n.splice(i + d, 0, ...n.splice(i, 1));
      return n;
    });

  let next = cfg.start;
  return (
    <Dialog
      title={info ? t("Numérotation Bates") : t("Numéroter une série de fichiers (Bates)")}
      size="lg"
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => {
        if (!o && !busy) onClose();
      }}
      footer={(close) => (
        <>
          {hasCurrent && (
            <Button onPress={() => void applyToDoc(true)} isDisabled={busy} className="mr-auto">
              {t("Retirer les numéros")}
            </Button>
          )}
          {!info && (
            <Button
              className="mr-auto"
              onPress={async () => {
                const more = await engine.pickFiles("pdf");
                setFiles((l) => [...new Set([...l, ...more])]);
              }}
              isDisabled={busy}
            >
              {t("Ajouter des fichiers…")}
            </Button>
          )}
          <Button onPress={() => (progress === null ? close() : (stop.current = true))} isDisabled={busy && progress === null}>
            {progress === null ? t("Annuler") : t("Arrêter")}
          </Button>
          <Button variant="primary" onPress={() => void (info ? applyToDoc(false) : applyToFiles())} isPending={busy} isDisabled={invalid}>
            {info ? t("Numéroter") : t("Numéroter dans un dossier…")}
          </Button>
        </>
      )}
    >
      <div className="flex flex-col gap-4 text-base" data-bates>
        <p className="text-sm text-muted">
          {info
            ? t("Chaque page reçoit son propre numéro, écrit dans la page. La fois suivante, la numérotation reprend à la suite.")
            : t("Les pages sont numérotées d'un fichier à l'autre, dans cet ordre. Des copies sont écrites dans le dossier que vous choisissez ; les originaux ne changent pas.")}
        </p>
        <div className="flex flex-wrap items-end gap-3">
          <TextField size="sm" label={t("Préfixe")} placeholder="DOS-" value={cfg.prefix} onChange={(prefix) => set({ prefix })} maxLength={60} isDisabled={busy} className="w-40" />
          <NumberField label={t("Premier numéro")} value={cfg.start} minValue={0} maxValue={MAX} formatOptions={{ useGrouping: false, maximumFractionDigits: 0 }} onChange={(v) => Number.isFinite(v) && set({ start: v })} isDisabled={busy} className="w-40" />
          <NumberField label={t("Chiffres")} value={cfg.digits} minValue={1} maxValue={15} onChange={(v) => Number.isFinite(v) && set({ digits: v })} isDisabled={busy} className="w-28" />
          <TextField size="sm" label={t("Suffixe")} value={cfg.suffix} onChange={(suffix) => set({ suffix })} maxLength={60} isDisabled={busy} className="w-40" />
        </div>
        <div className="flex flex-wrap items-end gap-3">
          <Select
            label={t("Emplacement")}
            size="sm"
            options={[
              { id: "topLeft", label: t("En haut à gauche") },
              { id: "topCenter", label: t("En haut au centre") },
              { id: "topRight", label: t("En haut à droite") },
              { id: "bottomLeft", label: t("En bas à gauche") },
              { id: "bottomCenter", label: t("En bas au centre") },
              { id: "bottomRight", label: t("En bas à droite") },
            ]}
            selectedKey={cfg.corner}
            onSelectionChange={(k) => set({ corner: k as Corner })}
            isDisabled={busy}
            className="w-48"
          />
          <NumberField label={t("Marge")} value={Math.round(cfg.margin / MM)} minValue={0} maxValue={70} onChange={(v) => Number.isFinite(v) && set({ margin: v * MM })} isDisabled={busy} className="w-32" suffix="mm" />
          <NumberField label={t("Taille du texte")} value={cfg.size} minValue={4} maxValue={72} onChange={(v) => Number.isFinite(v) && set({ size: v })} isDisabled={busy} className="w-32" suffix="pt" />
        </div>
        <ColorSwatches
          aria-label={t("Couleur du texte")}
          value={toHex(cfg.color)}
          onChange={(c) => {
            const rgb = fromHex(c.toString("hex"));
            if (rgb) set({ color: rgb });
          }}
        />
        {info && (
          <div className="flex flex-col gap-1">
            <RadioGroup
              label={t("Pages")}
              options={[
                { id: "all", label: t("Toutes les pages ({count})", { count: info.pageCount }) },
                { id: "range", label: t("Pages :") },
              ]}
              value={ranged ? "range" : "all"}
              onChange={(v) => setRanged(v === "range")}
              isDisabled={busy}
            />
            {ranged && <TextField aria-label={t("Pages concernées")} placeholder={t("par exemple 2-10")} value={range} onChange={setRange} isDisabled={busy} errorMessage={rangeError ?? undefined} isInvalid={!!rangeError} className="ml-6 max-w-60" />}
          </div>
        )}
        {!info && (
          <ol className="flex max-h-60 flex-col gap-1 overflow-auto" aria-label={t("Fichiers à numéroter")}>
            {files.map((f, i) => {
              const r = read[f];
              const from = next;
              if (r && !("error" in r)) next += r.pages;
              return (
                <li key={f} className="flex items-center gap-2 rounded-md bg-surface px-2 py-1" data-bates-file={name(f)}>
                  <FileText size={16} aria-hidden className="shrink-0 text-muted" />
                  <span className="min-w-0 flex-1 truncate" title={f}>
                    {name(f)}
                  </span>
                  {!r ? (
                    <Spinner label={t("Lecture de « {name} »", { name: name(f) })} />
                  ) : "error" in r ? (
                    <span className="shrink-0 text-sm text-danger">{r.error}</span>
                  ) : (
                    <span className="max-w-1/2 truncate text-sm text-muted tabular-nums">{r.pages ? span(cfg, from, r.pages) : t("aucune page")}</span>
                  )}
                  <IconButton label={t("Monter « {name} »", { name: name(f) })} size="sm" icon={<ArrowUp size={15} />} onPress={() => move(i, -1)} isDisabled={i === 0 || busy} />
                  <IconButton label={t("Descendre « {name} »", { name: name(f) })} size="sm" icon={<ArrowDown size={15} />} onPress={() => move(i, 1)} isDisabled={i === files.length - 1 || busy} />
                  <IconButton label={t("Retirer « {name} »", { name: name(f) })} size="sm" icon={<X size={15} />} onPress={() => setFiles((l) => l.filter((x) => x !== f))} isDisabled={busy} />
                </li>
              );
            })}
          </ol>
        )}
        {!info && files.some((f) => read[f] && "error" in read[f]) && <p className="text-sm text-danger">{t("Retirez de la liste les fichiers qui ne peuvent pas être numérotés.")}</p>}
        {signed && <p className="text-sm text-muted">{t("Un fichier signé est dans la liste : la signature de sa copie numérotée ne sera plus valable. L'original garde la sienne.")}</p>}
        {progress !== null ? (
          <ProgressBar label={t("Fichier {n} sur {count}", { n: progress + 1, count: files.length })} value={(progress / files.length) * 100} />
        ) : (
          count > 0 && (
            <p data-bates-preview>
              {t("Numéros :")} <strong className="font-medium break-all tabular-nums">{span(cfg, cfg.start, count)}</strong>
            </p>
          )
        )}
      </div>
    </Dialog>
  );
}
