import { t, Button, Checkbox, Dialog, EmptyState, IconButton, msg, Select, Spinner } from "@pdfreader/ui";
import { ArrowLeft, ArrowRight, RefreshCw, RotateCw, ScanLine, Trash2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { american, Failure, useCreate } from "./CreatePdfDialog";
import type { EngineClient, ScanJob, ScannedPage, Scanner, ScannerSource, ScanPaper, ScanTint } from "./engine";

const TINTS: Record<ScanTint, string> = { color: msg("Couleur"), gray: msg("Niveaux de gris"), mono: msg("Noir et blanc") };
const PAPERS: Record<ScanPaper, string> = {
  a4: msg("A4 (21 × 29,7 cm)"),
  a5: msg("A5 (14,8 × 21 cm)"),
  letter: msg("Lettre US (21,6 × 27,9 cm)"),
  legal: msg("Légal US (21,6 × 35,6 cm)"),
  full: msg("Toute la vitre"),
  auto: msg("Reconnu par le scanner"),
};

/** Réglages choisis, repris la fois suivante. Un scanner qui ne les connaît pas prend les plus proches. */
type Wishes = Omit<ScanJob, "scanner" | "source"> & { scanner: string | null; source: ScannerSource["kind"] | null };

function fit(w: Wishes, scanner: string, s: ScannerSource): ScanJob {
  const near = (wanted: number) => s.resolutions.reduce((a, b) => (Math.abs(b - wanted) < Math.abs(a - wanted) ? b : a), s.resolutions[0] ?? wanted);
  return {
    scanner,
    source: s.kind,
    duplex: s.duplex && w.duplex,
    tint: s.tints.includes(w.tint) ? w.tint : (s.tints[0] ?? "color"),
    resolution: near(w.resolution),
    paper: s.papers.includes(w.paper) ? w.paper : (s.papers.find((p) => p === (american() ? "letter" : "a4")) ?? s.papers[0] ?? "a4"),
  };
}

function explain(e: unknown): string {
  const m = String(e);
  const known: [string, string][] = [
    ["paper_jam", msg("Le papier est coincé, ou deux feuilles sont passées ensemble. Retirez-les, puis numérisez la suite.")],
    ["no_paper", msg("Le chargeur est vide : placez-y les feuilles, ou choisissez la vitre.")],
    ["paper_problem", msg("Le scanner n'arrive pas à prendre le papier. Remettez les feuilles en place, puis réessayez.")],
    ["scanner_offline", msg("Le scanner ne répond pas. Vérifiez qu'il est allumé et branché, ou sur le même réseau que l'ordinateur.")],
    ["scanner_busy", msg("Le scanner est occupé, ou il chauffe. Réessayez dans un instant.")],
    ["needs_attention", msg("Le scanner attend quelque chose : regardez son écran ou ses voyants.")],
    ["cover_open", msg("Le capot du scanner est ouvert.")],
    ["page_too_big", msg("Cette page est trop grande à cette résolution. Choisissez une résolution plus basse.")],
    ["cancelled", msg("Numérisation arrêtée.")],
  ];
  const found = known.find(([code]) => m.includes(code));
  return found ? t(found[1]) : t("La numérisation a échoué : {detail}", { detail: m.replace(/^.*scan_failed: /, "") });
}

type Leaf = ScannedPage & { turns: number };

/** Numériser des feuilles et en faire un PDF. */
export function ScannerDialog({ engine, onDone }: { engine: EngineClient; onDone: (path: string | null) => void }) {
  const [scanners, setScanners] = useState<Scanner[] | null>(null);
  const [chosen, setChosen] = useState<string | null>(null);
  const [sources, setSources] = useState<ScannerSource[] | null>(null);
  const [wishes, setWishes] = useState<Wishes>({ scanner: null, source: null, duplex: false, tint: "color", resolution: 300, paper: american() ? "letter" : "a4" });
  const [problem, setProblem] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  /** Pages prises pendant la numérisation en cours ; nul : le scanner ne travaille pas. */
  const [taken, setTaken] = useState<number | null>(null);
  const [stopping, setStopping] = useState(false);
  const [pages, setPages] = useState<Leaf[]>([]);
  const [leaving, setLeaving] = useState(false);
  const list = useRef<HTMLOListElement>(null);
  const remembered = useRef<string | null>(null);

  const finish = (path: string | null) => {
    void engine.releaseScan().catch(() => undefined);
    onDone(path);
  };
  const { busy, error, create } = useCreate(engine, finish);

  const search = useCallback(async () => {
    setScanners(null);
    setSources(null);
    setProblem(null);
    setNotice(null);
    try {
      const found = await engine.scanners();
      setScanners(found);
      setChosen((c) => [c, remembered.current].find((id) => found.some((s) => s.id === id)) ?? found[0]?.id ?? null);
    } catch (e) {
      setScanners([]);
      setProblem(explain(e));
    }
  }, [engine]);

  // Derniers réglages, puis recherche des scanners.
  useEffect(() => {
    let live = true;
    engine
      .preferences()
      .then((p) => {
        const w = p.scanner as Partial<Wishes> | undefined;
        if (!live || !w || typeof w !== "object") return;
        remembered.current = typeof w.scanner === "string" ? w.scanner : null;
        setWishes((d) => ({
          ...d,
          source: w.source === "flatbed" || w.source === "feeder" ? w.source : null,
          duplex: w.duplex === true,
          tint: w.tint && w.tint in TINTS ? w.tint : d.tint,
          resolution: typeof w.resolution === "number" ? w.resolution : d.resolution,
          paper: w.paper && w.paper in PAPERS ? w.paper : d.paper,
        }));
      })
      .catch(() => undefined)
      .finally(() => live && void search());
    return () => {
      live = false;
    };
  }, [engine, search]);

  // Ce que sait faire le scanner choisi. `scanners` : une nouvelle recherche repose la question.
  useEffect(() => {
    if (!chosen || !scanners?.length) return;
    let live = true;
    setSources(null);
    setProblem(null);
    setNotice(null);
    engine.scannerSources(chosen).then(
      (s) => live && setSources(s),
      (e) => live && setProblem(explain(e)),
    );
    return () => {
      live = false;
    };
  }, [engine, chosen, scanners]);

  const source = sources?.find((s) => s.kind === wishes.source) ?? sources?.[0];
  const job = chosen && source ? fit(wishes, chosen, source) : null;
  const scanning = taken !== null;
  const locked = scanning || busy;
  const change = (w: Partial<Wishes>) => {
    setNotice(null);
    setWishes((d) => ({ ...d, ...w }));
  };

  const run = async () => {
    if (!job) return;
    setNotice(null);
    setStopping(false);
    setTaken(0);
    void engine.setPreference("scanner", job).catch(() => undefined);
    const off = await engine.onScanProgress((n) => setTaken((v) => (v === null ? v : n))).catch(() => () => undefined);
    try {
      const r = await engine.digitize(job);
      setPages((p) => [...p, ...r.pages.map((x) => ({ ...x, turns: 0 }))]);
      if (r.error) setNotice(`${explain(r.error)} ${r.pages.length === 1 ? t("La page déjà prise est gardée.") : t("Les {count} pages déjà prises sont gardées.", { count: r.pages.length })}`);
      requestAnimationFrame(() => list.current?.lastElementChild?.scrollIntoView({ block: "nearest" }));
    } catch (e) {
      setNotice(explain(e));
    } finally {
      off();
      setTaken(null);
    }
  };
  const move = (i: number, d: number) =>
    setPages((p) => {
      const n = [...p];
      const [x] = n.splice(i, 1);
      if (x) n.splice(i + d, 0, x);
      return n;
    });

  const close = () => (pages.length ? setLeaving(true) : finish(null));

  return (
    <>
      <Dialog
        title={t("Numériser un papier")}
        size="lg"
        isOpen
        isDismissable={!locked && !pages.length}
        onOpenChange={(o) => !o && !locked && close()}
        footer={() => (
          <>
            <Button onPress={close} isDisabled={locked}>
              {t("Annuler")}
            </Button>
            <Button
              variant="primary"
              isPending={busy}
              isDisabled={!pages.length || scanning}
              onPress={() =>
                void create(
                  (path) =>
                    engine.createFromScan(
                      pages.map((p) => ({ id: p.id, turns: p.turns })),
                      path,
                    ),
                  t("Numérisation.pdf"),
                )
              }
            >
              {t("Créer le PDF…")}
            </Button>
          </>
        )}
      >
        <div className="flex flex-col gap-4 text-base" data-scanner>
          {scanners === null ? (
            <p className="flex items-center gap-2 text-sm text-muted" role="status">
              <Spinner label="" /> {t("Recherche des scanners…")}
            </p>
          ) : scanners.length === 0 ? (
            <EmptyState
              icon={<ScanLine size={32} />}
              title={t("Aucun scanner trouvé")}
              action={
                <div className="flex flex-wrap justify-center gap-2">
                  <Button variant="primary" icon={<RefreshCw size={16} />} onPress={() => void search()}>
                    {t("Rechercher à nouveau")}
                  </Button>
                  <Button onPress={() => void engine.openSettings("printers").catch(() => undefined)}>{t("Ouvrir les paramètres de Windows")}</Button>
                </div>
              }
            >
              {t("Allumez-le et vérifiez qu'il est branché, ou sur le même réseau que l'ordinateur. Un scanner jamais utilisé s'ajoute dans les paramètres de Windows, « Imprimantes et scanners ».")}
            </EmptyState>
          ) : (
            <>
              <div className="flex flex-wrap items-end gap-2">
                <Select label={t("Scanner")} options={scanners.map((s) => ({ id: s.id, label: s.name }))} selectedKey={chosen} onSelectionChange={(k) => typeof k === "string" && setChosen(k)} isDisabled={locked} className="w-80" />
                <IconButton label={t("Rechercher à nouveau")} icon={<RefreshCw size={16} />} onPress={() => void search()} isDisabled={locked} />
              </div>
              {!sources && !problem && (
                <p className="flex items-center gap-2 text-sm text-muted" role="status">
                  <Spinner label="" /> {t("Connexion au scanner…")}
                </p>
              )}
              {job && source && sources && (
                <div className="flex flex-wrap items-end gap-3">
                  <Select
                    label={t("Papier posé")}
                    options={sources.map((s) => ({ id: s.kind, label: s.kind === "flatbed" ? t("Sur la vitre") : t("Dans le chargeur") }))}
                    selectedKey={job.source}
                    onSelectionChange={(k) => (k === "flatbed" || k === "feeder") && change({ source: k })}
                    isDisabled={locked}
                    className="w-40"
                  />
                  <Select label={t("Couleurs")} options={source.tints.map((c) => ({ id: c, label: t(TINTS[c]) }))} selectedKey={job.tint} onSelectionChange={(k) => change({ tint: k as ScanTint })} isDisabled={locked} className="w-40" />
                  <Select label={t("Résolution")} options={source.resolutions.map((r) => ({ id: String(r), label: t("{count} ppp", { count: r }) }))} selectedKey={String(job.resolution)} onSelectionChange={(k) => change({ resolution: Number(k) })} isDisabled={locked} className="w-28" />
                  <Select label={t("Format du papier")} options={source.papers.map((p) => ({ id: p, label: t(PAPERS[p]) }))} selectedKey={job.paper} onSelectionChange={(k) => change({ paper: k as ScanPaper })} isDisabled={locked} className="w-60" />
                  {source.duplex && (
                    <Checkbox isSelected={job.duplex} onChange={(duplex) => change({ duplex })} isDisabled={locked} className="mb-1">
                      {t("Recto verso")}
                    </Checkbox>
                  )}
                </div>
              )}
            </>
          )}
          {problem && (
            <p className="text-sm text-danger" role="alert">
              {problem}
            </p>
          )}
          {job && (
            <div className="flex flex-wrap items-center gap-3">
              <Button variant={pages.length ? "secondary" : "primary"} icon={<ScanLine size={16} />} isPending={scanning} isDisabled={busy} onPress={() => void run()}>
                {pages.length ? t("Numériser la suite") : t("Numériser")}
              </Button>
              {scanning && (
                <Button
                  isDisabled={stopping}
                  onPress={() => {
                    setStopping(true);
                    void engine.cancelScan().catch(() => undefined);
                  }}
                >
                  {t("Arrêter")}
                </Button>
              )}
              <p className="text-sm text-muted" role="status">
                {!scanning ? "" : stopping ? t("Arrêt demandé…") : taken === 0 ? t("Numérisation en cours…") : taken === 1 ? t("1 page prise…") : t("{count} pages prises…", { count: taken })}
              </p>
            </div>
          )}
          {notice && (
            <p className="text-sm text-danger" role="alert">
              {notice}
            </p>
          )}
          {pages.length > 0 && (
            <ol ref={list} aria-label={t("Pages numérisées")} className="flex max-h-[38vh] min-h-48 flex-wrap gap-3 overflow-auto rounded-md border border-border bg-page p-3">
              {pages.map((p, i) => (
                <li key={p.id} className="flex h-fit w-36 flex-col items-center gap-1 rounded-md bg-surface-raised p-2 shadow-raised">
                  <div className="grid size-32 place-items-center overflow-hidden">
                    <img src={p.preview} alt={t("Page {page}", { page: i + 1 })} className="max-h-32 max-w-32 object-contain" style={{ transform: `rotate(${p.turns * 90}deg)` }} />
                  </div>
                  <span className="text-sm text-muted tabular-nums" aria-hidden>
                    {i + 1}
                  </span>
                  <div className="flex">
                    <IconButton label={t("Avancer la page {page}", { page: i + 1 })} size="sm" icon={<ArrowLeft size={15} />} onPress={() => move(i, -1)} isDisabled={i === 0 || locked} />
                    <IconButton label={t("Reculer la page {page}", { page: i + 1 })} size="sm" icon={<ArrowRight size={15} />} onPress={() => move(i, 1)} isDisabled={i === pages.length - 1 || locked} />
                    <IconButton label={t("Tourner la page {page}", { page: i + 1 })} size="sm" icon={<RotateCw size={15} />} onPress={() => setPages((l) => l.map((x) => (x.id === p.id ? { ...x, turns: (x.turns + 1) % 4 } : x)))} isDisabled={locked} />
                    <IconButton label={t("Retirer la page {page}", { page: i + 1 })} size="sm" icon={<Trash2 size={15} />} onPress={() => setPages((l) => l.filter((x) => x.id !== p.id))} isDisabled={locked} />
                  </div>
                </li>
              ))}
            </ol>
          )}
          <Failure error={error} />
        </div>
      </Dialog>
      {leaving && (
        <Dialog
          role="alertdialog"
          size="sm"
          title={t("Abandonner les pages numérisées ?")}
          isOpen
          isDismissable={false}
          onOpenChange={(o) => !o && setLeaving(false)}
          footer={(stay) => (
            <>
              <Button onPress={stay}>{t("Continuer la numérisation")}</Button>
              <Button variant="danger" onPress={() => finish(null)}>
                {t("Abandonner")}
              </Button>
            </>
          )}
        >
          <p className="text-base">{t("Aucun PDF n'a été créé : il faudrait numériser les feuilles à nouveau.")}</p>
        </Dialog>
      )}
    </>
  );
}
