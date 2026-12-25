/** Phase 2, « Rechercher dans un dossier » : le même mot dans tous les PDF d'un dossier, dans un
 *  onglet qui garde ses résultats pendant qu'on ouvre les fichiers trouvés. */
import { t, Button, Checkbox, EmptyState, isModalOpen, ProgressBar, SearchField } from "@pdfreader/ui";
import { ChevronDown, ChevronRight, FileText, FolderOpen, FolderSearch, Lock, Search } from "lucide-react";
import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { EngineClient, FoundFile, SnippetHit, Wanted } from "./engine";

/** Ce que l'on demande en ouvrant l'onglet ; chaque demande a son numéro. */
export interface FolderSeed {
  folder: string | null;
  query: string | null;
  signal: number;
}

interface FileResult {
  index: number;
  file: FoundFile;
  hits: SnippetHit[];
  /** Le fichier contient d'autres résultats, non comptés. */
  more: boolean;
}

type SkipKind = "protected" | "unreadable" | "noText";

interface Run {
  state: "listing" | "searching" | "done" | "stopped";
  wanted: Wanted;
  total: number;
  done: number;
  hits: number;
  /** Dans l'ordre des fichiers du dossier. */
  results: FileResult[];
  skipped: { index: number; file: FoundFile; kind: SkipKind }[];
  online: number;
  denied: number;
  listCut: boolean;
  /** Trop de résultats : la recherche s'est arrêtée. */
  capped: boolean;
}

/** Fichiers lus en même temps (autant de processus côté application). */
const WORKERS = 4;
/** Pages demandées d'un coup : assez peu pour que « Arrêter » réponde tout de suite. */
const PAGES = 20;
const MAX_PER_FILE = 200;
const MAX_HITS = 5000;
/** Résultats montrés d'abord pour chaque fichier. */
const FIRST = 5;
/** Fichiers montrés d'un coup. */
const FILES_STEP = 100;

const row = "focus-ring flex w-full cursor-default flex-col gap-0.5 rounded-md px-2 py-1.5 text-left hover:bg-surface-hover";

export function FolderSearchView({
  engine,
  isActive,
  seed,
  onOpen,
}: {
  engine: EngineClient;
  isActive: boolean;
  seed: FolderSeed;
  /** Ouvre un fichier, au résultat choisi s'il y en a un. */
  onOpen: (path: string, hit: SnippetHit | null, wanted: Wanted) => void;
}) {
  const [folder, setFolder] = useState<string | null>(seed.folder);
  const [query, setQuery] = useState(seed.query ?? "");
  const [deep, setDeep] = useState(true);
  const [matchCase, setMatchCase] = useState(false);
  const [wholeWord, setWholeWord] = useState(false);
  const [run, setRun] = useState<Run | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [filesShown, setFilesShown] = useState(FILES_STEP);
  const [skippedOpen, setSkippedOpen] = useState(false);
  const root = useRef<HTMLElement>(null);
  /** Numéro de la recherche en cours : une recherche remplacée n'affiche plus rien. */
  const current = useRef(0);
  /** Son numéro côté application, une fois les fichiers listés. */
  const searchId = useRef<number | null>(null);

  /** Rend les processus de recherche, et les fichiers qu'ils tiennent ouverts. */
  const release = useCallback(() => {
    const id = searchId.current;
    searchId.current = null;
    if (id !== null) void engine.folderSearchStop(id).catch(() => undefined);
  }, [engine]);

  const stop = useCallback(() => {
    current.current++;
    setRun((r) => (r && (r.state === "searching" || r.state === "listing") ? { ...r, state: "stopped" } : r));
    release();
  }, [release]);

  const start = useCallback(
    async (dir: string, wanted: Wanted, subfolders: boolean) => {
      const me = ++current.current;
      const alive = () => current.current === me;
      setError(null);
      setFilesShown(FILES_STEP);
      setSkippedOpen(false);
      const cur: Run = { state: "listing", wanted, total: 0, done: 0, hits: 0, results: [], skipped: [], online: 0, denied: 0, listCut: false, capped: false };
      setRun({ ...cur });
      void engine.setPreference("searchFolder", { folder: dir, deep: subfolders }).catch(() => undefined);
      // L'affichage suit à un rythme lisible, quel que soit le nombre de fichiers.
      let timer: ReturnType<typeof setTimeout> | undefined;
      const publish = () => {
        timer = undefined;
        if (alive()) setRun({ ...cur, results: [...cur.results].sort((a, b) => a.index - b.index), skipped: [...cur.skipped].sort((a, b) => a.index - b.index) });
      };
      const later = () => (timer ??= setTimeout(publish, 120));
      try {
        const { search, list } = await engine.folderSearchStart(dir, subfolders);
        if (!alive()) return;
        searchId.current = search;
        Object.assign(cur, { state: "searching", total: list.files.length, online: list.online, denied: list.denied, listCut: list.truncated });
        publish();
        let next = 0;
        const readFile = async (worker: number, index: number, file: FoundFile) => {
          let hasText = false;
          let result: FileResult | null = null;
          for (let from = 0, pages = 1; from < pages; from += PAGES) {
            const r = await engine.folderSearchFile(search, worker, file.path, from, PAGES, wanted);
            if (!alive()) return;
            pages = r.pages;
            hasText ||= r.hasText;
            if (r.hits.length) {
              const hits: SnippetHit[] = [...(result?.hits ?? []), ...r.hits];
              const kept = hits.slice(0, MAX_PER_FILE);
              cur.hits += kept.length - (result?.hits.length ?? 0);
              const grown: FileResult = { index, file, hits: kept, more: r.truncated || hits.length > kept.length };
              cur.results = result ? cur.results.map((x) => (x.index === index ? grown : x)) : [...cur.results, grown];
              result = grown;
              later();
              if (grown.more || cur.hits >= MAX_HITS) break;
            }
          }
          if (!hasText) cur.skipped.push({ index, file, kind: "noText" });
        };
        const work = async (worker: number) => {
          while (alive() && next < list.files.length && cur.hits < MAX_HITS) {
            const index = next++;
            const file = list.files[index];
            if (!file) return;
            try {
              await readFile(worker, index, file);
            } catch (e) {
              const m = String(e);
              if (!alive() || m.includes("stopped")) return;
              if (m.includes("engine_unavailable")) throw e;
              // Un fichier déjà trouvé en partie garde ses résultats.
              if (!cur.results.some((x) => x.index === index)) cur.skipped.push({ index, file, kind: m.includes("encrypted") ? "protected" : "unreadable" });
            }
            cur.done++;
            later();
          }
        };
        await Promise.all(Array.from({ length: Math.min(WORKERS, list.files.length) }, (_, i) => work(i)));
        if (!alive()) return;
        cur.capped = cur.hits >= MAX_HITS;
        cur.state = "done";
        clearTimeout(timer);
        publish();
        release();
      } catch (e) {
        clearTimeout(timer);
        if (!alive()) return;
        current.current++;
        setRun(null);
        setError(String(e).includes("folder_unreadable") ? t("Ce dossier n'a pas pu être lu : il a peut-être été déplacé, ou Windows en refuse l'accès.") : t("La recherche a échoué : {detail}", { detail: String(e) }));
        release();
      }
    },
    [engine, release],
  );

  const launch = () => {
    const q = query.trim();
    if (q && folder) void start(folder, { query: q, matchCase, wholeWord }, deep);
  };
  const pick = async () => {
    const dir = await engine.pickFolder();
    if (dir) setFolder(dir);
  };

  // Ouverture de l'onglet, ou nouvelle demande : dossier et mot proposés, recherche lancée s'il y a
  // les deux ; sans dossier proposé, le dernier utilisé.
  useEffect(() => {
    if (seed.query !== null) setQuery(seed.query);
    if (seed.folder) {
      setFolder(seed.folder);
      if (seed.query?.trim()) void start(seed.folder, { query: seed.query.trim(), matchCase, wholeWord }, deep);
    } else {
      engine
        .preferences()
        .then((p) => {
          const last = p.searchFolder as { folder?: unknown; deep?: unknown } | undefined;
          if (typeof last?.folder === "string") setFolder((f) => f ?? (last.folder as string));
          if (typeof last?.deep === "boolean") setDeep(last.deep);
        })
        .catch(() => undefined);
    }
    // Une fois par demande, avec les options du moment.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [seed.signal]);
  useEffect(() => {
    if (!isActive || isModalOpen()) return;
    const id = requestAnimationFrame(() => root.current?.querySelector<HTMLInputElement>("input[type=search]")?.select());
    return () => cancelAnimationFrame(id);
    // Au premier affichage et à chaque demande : pas au retour d'un document, où l'on garde sa place.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [seed.signal]);
  // Onglet fermé : la recherche s'arrête.
  useEffect(
    () => () => {
      current.current++;
      release();
    },
    [release],
  );

  const busy = run?.state === "listing" || run?.state === "searching";
  const wanted = run?.wanted;
  const open = useCallback((path: string, hit: SnippetHit | null) => wanted && onOpen(path, hit, wanted), [wanted, onOpen]);
  const status = useMemo(() => {
    if (!run) return "";
    if (run.state === "listing") return t("Liste des fichiers du dossier…");
    const files = run.results.length;
    const found = run.hits === 0 ? t("Aucun résultat") : run.hits === 1 ? t("1 résultat") : t("{count} résultats", { count: run.hits });
    const where = files === 0 ? "" : files === 1 ? t("dans 1 fichier") : t("dans {count} fichiers", { count: files });
    const read = run.done === 1 ? t("1 fichier parcouru") : t("{count} fichiers parcourus", { count: run.done });
    if (run.state === "searching") return run.hits ? `${found} ${where}` : "";
    return `${run.state === "stopped" ? `${t("Recherche arrêtée")} · ` : ""}${found}${where ? ` ${where}` : ""}${run.done ? ` · ${read}` : ""}`;
  }, [run]);

  return (
    <main ref={root} hidden={!isActive} aria-labelledby="folder-search-title" className="min-h-0 flex-1 overflow-auto bg-surface" data-folder-search>
      <div className="mx-auto flex max-w-(--layout-home-max) flex-col gap-4 px-8 py-8 max-sm:px-4">
        <h1 id="folder-search-title" className="text-xl">
          {t("Rechercher dans un dossier")}
        </h1>
        <form
          className="flex flex-col gap-3 rounded-lg border border-border bg-bg p-4"
          onSubmit={(e) => {
            e.preventDefault();
            launch();
          }}
        >
          <div className="flex items-center gap-3">
            <FolderOpen size={18} aria-hidden className="shrink-0 text-muted" />
            <span className={folder ? "min-w-0 flex-1 truncate text-base" : "min-w-0 flex-1 truncate text-base text-muted"} title={folder ?? undefined} data-folder>
              {folder ?? t("Aucun dossier choisi")}
            </span>
            <Button onPress={() => void pick()} isDisabled={busy}>
              {folder ? t("Changer de dossier…") : t("Choisir un dossier…")}
            </Button>
          </div>
          <div className="flex items-center gap-3">
            <SearchField label={t("Mot ou phrase à chercher")} placeholder={t("Mot ou phrase à chercher")} value={query} onChange={setQuery} onSubmit={launch} className="min-w-0 flex-1" />
            {busy ? (
              <Button onPress={stop}>{t("Arrêter")}</Button>
            ) : (
              <Button variant="primary" icon={<Search size={16} />} onPress={launch} isDisabled={!folder || !query.trim()}>
                {t("Rechercher")}
              </Button>
            )}
          </div>
          <div className="flex flex-wrap gap-x-6 gap-y-1">
            <Checkbox isSelected={deep} onChange={setDeep}>
              {t("Chercher aussi dans les sous-dossiers")}
            </Checkbox>
            <Checkbox isSelected={matchCase} onChange={setMatchCase}>
              {t("Respecter la casse")}
            </Checkbox>
            <Checkbox isSelected={wholeWord} onChange={setWholeWord}>
              {t("Mots entiers")}
            </Checkbox>
          </div>
        </form>

        {error && (
          <p role="alert" className="text-base text-danger">
            {error}
          </p>
        )}
        {run && busy && (
          <ProgressBar
            label={run.state === "listing" ? t("Liste des fichiers du dossier…") : t("Recherche… {done} fichiers sur {total}", { done: run.done, total: run.total })}
            value={run.state === "listing" || !run.total ? undefined : (100 * run.done) / run.total}
          />
        )}
        <p role="status" aria-live="polite" className="text-sm text-muted empty:hidden" data-folder-status>
          {run?.state === "listing" ? "" : status}
        </p>

        {!run && !error && (
          <EmptyState icon={<FolderSearch size={32} />} title={t("Chercher dans plusieurs PDF à la fois")}>
            {t("Choisissez un dossier et un mot : chaque résultat s'ouvre à la bonne page. Tout reste sur cet ordinateur.")}
          </EmptyState>
        )}
        {run?.state === "done" && run.total === 0 && (
          <EmptyState icon={<FolderSearch size={32} />} title={t("Aucun PDF dans ce dossier")}>
            {run.online ? null : t("Choisissez un autre dossier, ou cherchez aussi dans les sous-dossiers.")}
          </EmptyState>
        )}

        {run && run.results.length > 0 && (
          <ul className="flex flex-col gap-3" aria-label={t("Fichiers trouvés")}>
            {run.results.slice(0, filesShown).map((r) => (
              <FileGroup key={r.index} result={r} onOpen={open} />
            ))}
          </ul>
        )}
        {run && run.results.length > filesShown && (
          <Button className="self-center" onPress={() => setFilesShown((n) => n + FILES_STEP)}>
            {t("Afficher plus de fichiers ({count})", { count: run.results.length - filesShown })}
          </Button>
        )}

        {run && (run.state === "done" || run.state === "stopped") && (
          <div className="flex flex-col gap-2 text-sm text-muted">
            {run.capped && <p>{t("Trop de résultats : la recherche s'est arrêtée aux premiers. Précisez le mot cherché.")}</p>}
            {run.listCut && <p>{t("Ce dossier contient trop de fichiers : seuls les premiers ont été pris en compte. Choisissez un dossier plus précis.")}</p>}
            {run.online > 0 && (
              <p>
                {run.online === 1
                  ? t("1 PDF de ce dossier n'est pas sur cet ordinateur (OneDrive ou autre) : il n'a pas été téléchargé, ni lu.")
                  : t("{count} PDF de ce dossier ne sont pas sur cet ordinateur (OneDrive ou autre) : ils n'ont pas été téléchargés, ni lus.", { count: run.online })}
              </p>
            )}
            {run.denied > 0 && <p>{run.denied === 1 ? t("Windows a refusé l'accès à 1 sous-dossier.") : t("Windows a refusé l'accès à {count} sous-dossiers.", { count: run.denied })}</p>}
            {run.skipped.length > 0 && (
              <div>
                <button type="button" className="focus-ring flex cursor-default items-center gap-1 rounded-md px-1 py-1 text-fg hover:bg-surface-hover" aria-expanded={skippedOpen} onClick={() => setSkippedOpen((o) => !o)} data-skipped-toggle>
                  {skippedOpen ? <ChevronDown size={16} aria-hidden /> : <ChevronRight size={16} aria-hidden />}
                  {run.skipped.length === 1 ? t("1 fichier où rien n'a pu être cherché") : t("{count} fichiers où rien n'a pu être cherché", { count: run.skipped.length })}
                </button>
                {skippedOpen && (
                  <ul className="mt-1 flex flex-col">
                    {run.skipped.map((s) => (
                      <li key={s.index} data-skipped={s.kind}>
                        <button type="button" className={row} onClick={() => open(s.file.path, null)} title={s.file.path}>
                          <span className="flex items-center gap-2">
                            {s.kind === "protected" ? <Lock size={14} aria-hidden className="shrink-0" /> : <FileText size={14} aria-hidden className="shrink-0" />}
                            <span className="truncate text-fg">{s.file.folder ? `${s.file.folder}\\${s.file.name}` : s.file.name}</span>
                            <span className="ml-auto shrink-0">
                              {s.kind === "protected" ? t("Protégé par un mot de passe") : s.kind === "noText" ? t("Sans texte (pages numérisées ?)") : t("Endommagé ou illisible")}
                            </span>
                          </span>
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            )}
          </div>
        )}
      </div>
    </main>
  );
}

/** Un fichier et ses résultats : les premiers, puis tous à la demande. */
const FileGroup = memo(function FileGroup({ result, onOpen }: { result: FileResult; onOpen: (path: string, hit: SnippetHit | null) => void }) {
  const [all, setAll] = useState(false);
  const { file, hits, more } = result;
  const rest = hits.length - FIRST;
  const count = more ? t("plus de {count} résultats", { count: hits.length }) : hits.length === 1 ? t("1 résultat") : t("{count} résultats", { count: hits.length });
  return (
    <li className="rounded-lg border border-border bg-bg p-2 [contain-intrinsic-size:auto_12rem] [content-visibility:auto]" data-found-file={file.name}>
      <button type="button" className={row} onClick={() => onOpen(file.path, null)} title={file.path}>
        <span className="flex items-center gap-2">
          <FileText size={16} aria-hidden className="shrink-0 text-muted" />
          <span className="truncate text-base font-semibold">{file.name}</span>
          {file.folder && <span className="min-w-0 truncate text-sm text-muted">{file.folder}</span>}
          <span className="ml-auto shrink-0 text-sm text-muted">{count}</span>
        </span>
      </button>
      <ul className="flex flex-col pl-6">
        {(all ? hits : hits.slice(0, FIRST)).map((h, i) => (
          <li key={i}>
            <button type="button" className={row} onClick={() => onOpen(file.path, h)} data-hit="folder">
              <span className="text-xs text-muted">{t("Page {page}", { page: h.page + 1 })}</span>
              <span className="text-sm">
                {h.before && <span className="text-muted">…{h.before} </span>}
                <mark className="rounded-xs bg-search-hit px-0.5 text-fg">{h.matched}</mark>
                {h.after && <span className="text-muted"> {h.after}…</span>}
              </span>
            </button>
          </li>
        ))}
      </ul>
      {rest > 0 && !all && (
        <button type="button" className="focus-ring ml-6 cursor-default rounded-md px-2 py-1 text-sm text-accent-text hover:underline" onClick={() => setAll(true)} data-show-all>
          {rest === 1 ? t("Afficher 1 autre résultat") : t("Afficher les {count} autres résultats", { count: rest })}
        </button>
      )}
    </li>
  );
});
