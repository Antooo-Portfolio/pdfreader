import { t, Button, Dialog, DocumentTabs, IconButton, isModalOpen, Menu, MenuItem, MenuSection, MenuTrigger, Spinner, useToast, TextField, msg, getLanguage, type Language, setLanguage, systemLanguage } from "@pdfreader/ui";
import { Columns2, FolderSearch, Home, Info, Palette, Settings } from "lucide-react";
import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from "react";
import { AboutDialog, UpdateConsentDialog, UpdateDialog, type UpdateInfo } from "./AboutDialog";
import { CompareDialog } from "./CompareDialog";
import { type Comparison, CompareView } from "./CompareView";
import { DEFAULT_STYLES, type Tool, type ToolStyle, type ToolStyles } from "./annot";
import { type DocActions, DocumentView, type Immersive } from "./DocumentView";
import { runE2E, runStage } from "./e2e";
import { type CertSource, type DocInfo, type EngineClient, isOfficePath, isOpenError, type RecoveryItem, type SnippetHit, type Theme, type Wanted } from "./engine";
import { type FolderSeed, FolderSearchView } from "./FolderSearchView";
import { HomeView } from "./HomeView";
import { OfficeDialog } from "./OfficeDialog";
import { DEFAULT_PREFS, DEFAULT_PRINT, parsePrefs, parsePrintSettings, type Prefs, type PrintSettings } from "./prefs";
import { PreferencesDialog } from "./PreferencesDialog";
import { PrintDialog } from "./PrintDialog";
import { PropertiesDialog } from "./PropertiesDialog";
import { RecoveryDialog } from "./RecoveryDialog";
import { CertificatePrompt } from "./SealSection";
import { reducer } from "./state";


const THEMES: { id: Theme; label: string }[] = [
  { id: "system", label: msg("Comme Windows") },
  { id: "light", label: msg("Clair") },
  { id: "dark", label: msg("Sombre") },
  { id: "contrast", label: msg("Contraste élevé") },
];

/** Taille de l'interface : la taille de police racine (tout est en rem). */
function applyScale(percent: number) {
  document.documentElement.style.fontSize = `${percent}%`;
}

/** Applique le thème : jetons CSS (attribut data-theme) et barre de titre de la fenêtre. */
function applyTheme(engine: EngineClient, theme: Theme) {
  const root = document.documentElement;
  if (theme === "system") delete root.dataset.theme;
  else root.dataset.theme = theme;
  const dark = theme === "dark" || (theme !== "light" && window.matchMedia("(prefers-color-scheme: dark)").matches);
  void engine.setWindowTheme(theme === "system" ? null : dark ? "dark" : "light").catch(() => undefined);
}

/** Identifiant de l'onglet « Rechercher dans un dossier ». */
const FOLDER_TAB = "folder-search";

/** Dossier d'un fichier ; à la racine d'un disque, la barre reste (« C: » seul est autre chose). */
const folderOf = (path: string) => path.replace(/[\\/][^\\/]*$/, "").replace(/^[a-z]:$/i, "$&\\");

const compareTitle = (c: Comparison) => t("{old} et {new}", { old: c.old.name, new: c.new.name });

export interface AppActions {
  openPath(path: string, password?: string): Promise<DocInfo | null>;
  highlightSelection(): Promise<number>;
  /** Actions du document actif (commentaires). */
  doc(): DocActions | null;
  setAuthor(name: string): Promise<void>;
  setPref<K extends keyof Prefs>(key: K, value: Prefs[K]): void;
  prefs(): Prefs;
  openPrint(): void;
  openPreferences(): void;
  /** Copie de récupération immédiate des documents modifiés. */
  snapshotNow(): Promise<number>;
  /** Vérifie tout de suite si un fichier ouvert a été modifié ailleurs. */
  checkExternal(): Promise<void>;
  reload(id: number): Promise<boolean>;
  save(id: number, asPath?: string): Promise<boolean>;
  closeDoc(id: number): Promise<void>;
  activeId(): number | null;
  openDocs(): { id: number; dirty: boolean; generation: number; path: string; title: string | null; pages: [number, number][]; labels: string[] | null }[];
  setImmersive(mode: Immersive): void;
  immersive(): Immersive;
  /** Boîte Propriétés du document actif : ouverte ou fermée. */
  setPropertiesOpen(open: boolean): void;
  /** Enregistre les impressions reçues ; `pick` remplace la boîte d'enregistrement de Windows. */
  receivePrinted(pick: (name: string) => Promise<string | null>): Promise<void>;
  /** Recharge les préférences enregistrées (après un import). */
  reloadPreferences(): Promise<void>;
}

export function App({ engine }: { engine: EngineClient }) {
  const toast = useToast();
  const [docs, dispatch] = useReducer(reducer, []);
  const [active, setActive] = useState<string>("home");
  const [tool, setTool] = useState<Tool>("select");
  const [styles, setStyles] = useState<ToolStyles>(DEFAULT_STYLES);
  const [author, setAuthor] = useState("");
  const openFiles = useMemo(() => docs.map((d) => ({ path: d.info.path, name: d.info.name, dirty: d.dirty })), [docs]);
  const docActions = useRef(new Map<number, DocActions>());
  const [opening, setOpening] = useState<string | null>(null);
  /** Document protégé par certificat à ouvrir ; `failure` : ce qui n'a pas marché avec l'identité essayée. */
  const [sealed, setSealed] = useState<{ path: string; failure: string | null } | null>(null);
  const [password, setPassword] = useState<{ path: string; wrong: boolean; value: string } | null>(null);
  /** Enregistrement qui rendrait une signature numérique non valide, en attente d'accord. */
  const [confirmBreak, setConfirmBreak] = useState<{ id: number; asPath?: string; certified: boolean } | null>(null);
  const [confirmClose, setConfirmClose] = useState<{ ids: number[]; quit: boolean } | null>(null);
  const [homeRefresh, setHomeRefresh] = useState(0);
  const [prefs, setPrefs] = useState<Prefs>(DEFAULT_PREFS);
  const prefsRef = useRef(prefs);
  prefsRef.current = prefs;
  const theme = prefs.theme;
  // Langue de l'interface, appliquée avant le rendu des enfants (t() la lit à chaque rendu).
  // Les tests de bout en bout cherchent des textes français : ils forcent le français.
  const [e2eMode, setE2eMode] = useState(false);
  const lang: Language = e2eMode ? "fr" : prefs.language === "system" ? systemLanguage() : prefs.language;
  if (getLanguage() !== lang) setLanguage(lang);
  const [printSettings, setPrintSettings] = useState<PrintSettings>(DEFAULT_PRINT);
  const [printFor, setPrintFor] = useState<number | null>(null);
  const [prefsOpen, setPrefsOpen] = useState(false);
  const [recovery, setRecovery] = useState<RecoveryItem[] | null>(null);
  const [external, setExternal] = useState<Set<number>>(() => new Set());
  const [aboutOpen, setAboutOpen] = useState(false);
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [prefsLoaded, setPrefsLoaded] = useState(false);
  /** Mises à jour faites par PDFReader lui-même ; inconnu (`null`) tant qu'on ignore d'où vient l'application. */
  const [selfUpdate, setSelfUpdate] = useState<boolean | null>(null);
  useEffect(() => {
    engine.appInfo().then((i) => setSelfUpdate(!i.store)).catch(() => undefined);
  }, [engine]);
  const [immersive, setImmersiveState] = useState<Immersive>(null);
  const immersiveRef = useRef(immersive);
  immersiveRef.current = immersive;
  const [propertiesFor, setPropertiesFor] = useState<number | null>(null);
  const docsRef = useRef(docs);
  docsRef.current = docs;
  /** Comparaisons ouvertes, chacune dans son onglet avec ses deux documents à elle. */
  const [comparisons, setComparisons] = useState<Comparison[]>([]);
  const comparisonsRef = useRef(comparisons);
  comparisonsRef.current = comparisons;
  /** Onglet « Rechercher dans un dossier », et ce qui y est demandé. */
  const [folderSearch, setFolderSearch] = useState<FolderSeed | null>(null);
  const folderSearchRef = useRef(folderSearch);
  folderSearchRef.current = folderSearch;
  const openFolderSearch = useCallback((folder: string | null = null, query: string | null = null) => {
    setFolderSearch((s) => ({ folder, query, signal: (s?.signal ?? 0) + 1 }));
    setActive(FOLDER_TAB);
  }, []);
  /** Boîte « Comparer » ouverte ; chemin du document affiché, s'il y en a un. */
  /** Document Word, Excel ou PowerPoint à mettre en PDF. */
  const [officeFile, setOfficeFile] = useState<string | null>(null);
  const [comparing, setComparing] = useState<{ current: string | null } | null>(null);
  const activeRef = useRef(active);
  activeRef.current = active;

  const activeDoc = docs.find((d) => String(d.info.id) === active) ?? null;
  const activeComparison = comparisons.find((c) => c.key === active) ?? null;

  useEffect(() => {
    engine.setTitle(activeDoc ? `${activeDoc.dirty ? "• " : ""}${activeDoc.info.name} — PDFReader` : activeComparison ? `${compareTitle(activeComparison)} — PDFReader` : active === FOLDER_TAB ? `${t("Rechercher dans un dossier")} — PDFReader` : "PDFReader");
  }, [engine, activeDoc, activeComparison, active]);

  // ------------------------------------------------------------ thème
  const loadPreferences = useCallback(
    () =>
      engine.preferences().then((p) => {
        setPrefs(parsePrefs(p));
        setPrefsLoaded(true);
        setPrintSettings(parsePrintSettings(p.print));
        // Styles des outils mémorisés : on ne garde que les entrées valides.
        const saved = p.toolStyles as Partial<Record<keyof ToolStyles, Partial<ToolStyle>>> | undefined;
        if (saved && typeof saved === "object") {
          setStyles((cur) => {
            const next = { ...cur };
            for (const k of Object.keys(cur) as (keyof ToolStyles)[]) {
              const v = saved[k];
              if (!v) continue;
              const color = Array.isArray(v.color) && v.color.length === 3 && v.color.every((c) => Number.isInteger(c) && c >= 0 && c <= 255) ? v.color : cur[k].color;
              const opacity = typeof v.opacity === "number" && v.opacity >= 0.1 && v.opacity <= 1 ? v.opacity : cur[k].opacity;
              const width = typeof v.width === "number" && v.width >= 0.25 && v.width <= 48 ? v.width : cur[k].width;
              next[k] = { color, opacity, width };
            }
            return next;
          });
        }
      }),
    [engine],
  );
  useEffect(() => {
    loadPreferences().catch(() => undefined);
  }, [loadPreferences]);
  const importPreferences = useCallback(async () => {
    try {
      const n = await engine.importPreferences();
      if (n === null) return;
      await loadPreferences();
      setAuthor(await engine.author().catch(() => ""));
      toast({ tone: "success", message: t("{count} réglages importés.", { count: n }) });
    } catch (e) {
      toast({ tone: "error", message: String(e).includes("invalid_file") ? t("Ce fichier ne contient pas de préférences PDFReader.") : t("L'import a échoué : {detail}", { detail: String(e) }) });
    }
  }, [engine, loadPreferences, toast]);
  const exportPreferences = useCallback(async () => {
    try {
      const n = await engine.exportPreferences();
      if (n !== null) toast({ tone: "success", message: t("Préférences exportées ({count} réglages).", { count: n }) });
    } catch (e) {
      toast({ tone: "error", message: t("L'export a échoué : {detail}", { detail: String(e) }) });
    }
  }, [engine, toast]);
  useEffect(() => applyTheme(engine, theme), [engine, theme]);
  useEffect(() => applyScale(prefs.uiScale), [prefs.uiScale]);
  const setPref = useCallback(
    <K extends keyof Prefs>(key: K, value: Prefs[K]) => {
      setPrefs((cur) => ({ ...cur, [key]: value }));
      void engine.setPreference(key, value).catch(() => undefined);
    },
    [engine],
  );
  const resetPrefs = useCallback(async () => {
    await engine.resetPreferences().catch(() => undefined);
    setPrefs(DEFAULT_PREFS);
    setStyles(DEFAULT_STYLES);
    setPrintSettings(DEFAULT_PRINT);
    setAuthor(await engine.author().catch(() => ""));
    toast({ tone: "success", message: t("Réglages par défaut rétablis.") });
  }, [engine, toast]);
  const changePrintSettings = useCallback(
    (ps: PrintSettings) => {
      setPrintSettings(ps);
      void engine.setPreference("print", ps).catch(() => undefined);
    },
    [engine],
  );
  useEffect(() => {
    engine
      .author()
      .then(setAuthor)
      .catch(() => undefined);
  }, [engine]);
  const changeStyle = useCallback(
    (kind: keyof ToolStyles, patch: Partial<ToolStyle>) => {
      setStyles((cur) => {
        const next = { ...cur, [kind]: { ...cur[kind], ...patch } };
        void engine.setPreference("toolStyles", next).catch(() => undefined);
        return next;
      });
    },
    [engine],
  );
  const changeAuthor = useCallback(
    async (name: string) => {
      setAuthor(name);
      await engine.setPreference("author", name).catch(() => undefined);
    },
    [engine],
  );
  const chooseTheme = (t: Theme) => setPref("theme", t);

  // ------------------------------------------------------------ ouverture
  const openPath = useCallback(
    async (path: string, pw?: string, identity?: CertSource): Promise<DocInfo | null> => {
      const already = docsRef.current.find((d) => d.info.path.toLowerCase() === path.toLowerCase());
      if (already) {
        setActive(String(already.info.id));
        return already.info;
      }
      setOpening(path.split(/[\\/]/).pop() ?? path);
      try {
        const info = await engine.open(path, pw, identity);
        dispatch({ type: "opened", info });
        setActive(String(info.id));
        setPassword(null);
        setSealed(null);
        setHomeRefresh((n) => n + 1);
        return info;
      } catch (e) {
        if (isOpenError(e) && (e.kind === "password_required" || e.kind === "wrong_password")) {
          setPassword({ path, wrong: e.kind === "wrong_password", value: "" });
        } else if (isOpenError(e) && e.kind === "certificate_required") {
          setSealed({ path, failure: identity ? "other" : null });
        } else if (isOpenError(e) && e.kind === "identity") {
          setSealed({ path, failure: e.detail ?? "" });
        } else if (isOpenError(e) && e.kind === "not_found") {
          toast({ tone: "error", message: t("Ce fichier est introuvable : il a peut-être été déplacé ou supprimé.") });
        } else if (isOpenError(e) && e.detail === "engine_restarted") {
          toast({ tone: "error", message: t("Ce fichier a fait s'arrêter le moteur PDF : il est probablement endommagé. Le moteur a été relancé.") });
        } else if (isOpenError(e) && e.kind === "corrupted") {
          toast({ tone: "error", message: t("Ce fichier est endommagé ou n'est pas un PDF valide.") });
        } else {
          toast({ tone: "error", message: t("Impossible d'ouvrir ce fichier ({detail}).", { detail: isOpenError(e) ? (e.detail ?? e.kind) : String(e) }) });
        }
        return null;
      } finally {
        setOpening(null);
      }
    },
    [engine, toast],
  );

  /** Impressions reçues par l'imprimante « PDFReader » : pour chacune, demander où l'enregistrer, puis l'ouvrir.
   *  Boîte annulée : l'impression est abandonnée. Une seule boîte à la fois. */
  const receiving = useRef<Promise<void>>(Promise.resolve());
  const receivePrinted = useCallback(
    (pick: (name: string) => Promise<string | null>) => {
      const next = receiving.current.then(async () => {
        const seen = new Set<string>();
        for (;;) {
          const one = (await engine.printedList()).find((p) => !seen.has(p.id));
          if (!one) return;
          seen.add(one.id);
          for (;;) {
            const target = await pick(`${one.name || t("Impression")}.pdf`);
            if (!target) {
              await engine.printedDrop(one.id).catch(() => {});
              break;
            }
            const failure = await engine.printedSave(one.id, target).then(
              () => null,
              (e: unknown) => String(e),
            );
            if (failure === null) {
              await openPath(target);
              break;
            }
            // Rien n'est perdu : la question est posée de nouveau.
            toast({
              tone: "error",
              message: failure.includes("file_locked")
                ? t("Le fichier est ouvert dans un autre programme.")
                : t("L'enregistrement a échoué : {detail}", { detail: failure }),
            });
          }
        }
      });
      receiving.current = next.catch(() => {});
      return next;
    },
    [engine, openPath, toast],
  );

  /** Fichier trouvé dans un dossier : ouvert, au résultat choisi. */
  const openFound = useCallback(
    async (path: string, hit: SnippetHit | null, wanted: Wanted) => {
      const info = await openPath(path);
      if (!info || !hit) return;
      // Le document s'inscrit après son premier affichage.
      for (let i = 0; i < 100 && !docActions.current.has(info.id); i++) await new Promise((r) => setTimeout(r, 20));
      docActions.current.get(info.id)?.findHit(wanted, Math.min(hit.page, info.pageCount - 1), hit.rects[0] ?? null);
    },
    [openPath],
  );

  const pick = useCallback(async () => {
    for (const p of await engine.pickFiles()) await openPath(p);
  }, [engine, openPath]);

  // ------------------------------------------------------------ commentaires
  const highlightSelection = useCallback(async (): Promise<number> => {
    const a = docActions.current.get(Number(activeRef.current));
    if (!a) return 0;
    const n = await a.markupSelection("highlight");
    if (n === 0) toast({ tone: "info", message: t("Sélectionnez d'abord du texte à surligner.") });
    return engine.countHighlights(Number(activeRef.current), 0);
  }, [engine, toast]);

  const onAnnotated = useCallback((page: number) => {
    const id = Number(activeRef.current);
    if (id) dispatch({ type: "annotated", id, page });
  }, []);
  // Une fonction d'enregistrement stable par document.
  const registrars = useRef(new Map<number, (a: DocActions | null) => void>());
  const registerFor = (id: number) => {
    let f = registrars.current.get(id);
    if (!f) {
      f = (a) => {
        if (a) docActions.current.set(id, a);
        else docActions.current.delete(id);
      };
      registrars.current.set(id, f);
    }
    return f;
  };

  // ------------------------------------------------------------ enregistrement
  const save = useCallback(
    async (id: number, asPath?: string, force = false): Promise<boolean> => {
      const d = docsRef.current.find((x) => x.info.id === id);
      if (!d) return false;
      try {
        const r = await engine.save(id, asPath, force);
        dispatch({ type: "saved", id, generation: r.generation, path: r.path, fingerprint: r.fingerprint });
        // Enregistré : les copies de récupération (sous l'ancien et le nouveau chemin) ne servent plus.
        await engine.recoveryClear(d.info.path).catch(() => undefined);
        if (r.path !== d.info.path) await engine.recoveryClear(r.path).catch(() => undefined);
        snapshotEdits.current.delete(id);
        toast({ tone: "success", message: t("« {name} » enregistré", { name: r.path.split(/[\\/]/).pop() ?? "" }) });
        setHomeRefresh((n) => n + 1);
        return true;
      } catch (e) {
        const msg = String(e);
        if (msg.includes("breaks_signature") || msg.includes("breaks_certification")) {
          setConfirmBreak({ id, asPath, certified: msg.includes("breaks_certification") });
        } else if (msg.includes("file_changed")) {
          toast({ tone: "error", message: t("Le fichier a été modifié par un autre programme. Utilisez « Enregistrer sous » pour ne rien perdre."), action: { label: t("Enregistrer sous"), onAction: () => void saveAs(id) } });
        } else if (msg.includes("file_locked")) {
          toast({ tone: "error", message: t("Le fichier est ouvert dans un autre programme."), action: { label: t("Enregistrer sous"), onAction: () => void saveAs(id) } });
        } else {
          toast({ tone: "error", message: t("L'enregistrement a échoué : {detail}", { detail: msg }) });
        }
        return false;
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [engine, toast],
  );

  const saveAs = useCallback(
    async (id: number) => {
      const d = docsRef.current.find((x) => x.info.id === id);
      if (!d) return false;
      const target = await engine.pickSavePath(d.info.path);
      return target ? save(id, target) : false;
    },
    [engine, save],
  );

  // ------------------------------------------------------------ fermeture
  const reallyClose = useCallback(
    (id: number) => {
      // Fermeture voulue (y compris « Ne pas enregistrer ») : plus rien à récupérer.
      const d = docsRef.current.find((x) => x.info.id === id);
      if (d) void engine.recoveryClear(d.info.path).catch(() => undefined);
      snapshotEdits.current.delete(id);
      setExternal((s) => {
        if (!s.has(id)) return s;
        const n = new Set(s);
        n.delete(id);
        return n;
      });
      engine.close(id);
      docActions.current.delete(id);
      dispatch({ type: "closed", id });
      setActive((a) => (a === String(id) ? "home" : a));
    },
    [engine],
  );

  const closeDoc = useCallback(
    async (id: number) => {
      const d = docsRef.current.find((x) => x.info.id === id);
      if (d?.dirty) setConfirmClose({ ids: [id], quit: false });
      else reallyClose(id);
    },
    [reallyClose],
  );

  const closeComparison = useCallback(
    (key: string) => {
      if (key === FOLDER_TAB) {
        setFolderSearch(null);
        setActive((a) => (a === key ? "home" : a));
        return;
      }
      const c = comparisonsRef.current.find((x) => x.key === key);
      if (!c) return;
      engine.close(c.old.id);
      engine.close(c.new.id);
      setComparisons((l) => l.filter((x) => x.key !== key));
      setActive((a) => (a === key ? "home" : a));
    },
    [engine],
  );

  useEffect(() => {
    let off: (() => void) | undefined;
    engine
      .onCloseRequested(async () => {
        const dirty = docsRef.current.filter((d) => d.dirty).map((d) => d.info.id);
        if (dirty.length === 0) return true;
        setConfirmClose({ ids: dirty, quit: true });
        return false;
      })
      .then((u) => (off = u));
    return () => off?.();
  }, [engine]);

  // ------------------------------------------------------------ copies de récupération
  /** Nombre de modifications au moment de la dernière copie, par document. */
  const snapshotEdits = useRef(new Map<number, number>());
  const snapshotNow = useCallback(async (): Promise<number> => {
    let n = 0;
    for (const d of docsRef.current) {
      if (!d.dirty || snapshotEdits.current.get(d.info.id) === d.edits) continue;
      try {
        await engine.recoverySnapshot(d.info.id, d.info.path, d.info.fingerprint);
        snapshotEdits.current.set(d.info.id, d.edits);
        n++;
      } catch {
        // Disque plein ou document fermé entre-temps : on réessaiera au prochain tour.
      }
    }
    return n;
  }, [engine]);
  useEffect(() => {
    if (!prefs.recovery) return;
    const timer = window.setInterval(() => void snapshotNow(), prefs.recoveryMinutes * 60_000);
    return () => window.clearInterval(timer);
  }, [prefs.recovery, prefs.recoveryMinutes, snapshotNow]);

  // ------------------------------------------------------------ fichier modifié ailleurs
  const checkExternal = useCallback(async () => {
    for (const d of docsRef.current) {
      const changed = await engine.changedOnDisk(d.info.id).catch(() => false);
      setExternal((s) => {
        if (changed === s.has(d.info.id)) return s;
        const n = new Set(s);
        if (changed) n.add(d.info.id);
        else n.delete(d.info.id);
        return n;
      });
    }
  }, [engine]);
  useEffect(() => {
    const onFocus = () => void checkExternal();
    window.addEventListener("focus", onFocus);
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void checkExternal();
    }, 5000);
    return () => {
      window.removeEventListener("focus", onFocus);
      window.clearInterval(timer);
    };
  }, [checkExternal]);
  const reload = useCallback(
    async (id: number): Promise<boolean> => {
      try {
        const info = await engine.reload(id);
        dispatch({ type: "reloaded", info });
        snapshotEdits.current.delete(id);
        void engine.recoveryClear(info.path).catch(() => undefined);
        setExternal((s) => {
          const n = new Set(s);
          n.delete(id);
          return n;
        });
        return true;
      } catch (e) {
        toast({ tone: "error", message: t("Le fichier n'a pas pu être relu : il a peut-être été supprimé ou déplacé ({detail}).", { detail: String(e) }) });
        return false;
      }
    },
    [engine, toast],
  );

  // ------------------------------------------------------------ moteur PDF relancé
  // Le moteur tourne dans un processus à part : s'il plante sur un PDF (ou ne répond plus), il est
  // relancé et les documents rouverts sous le même numéro. On met à jour les onglets et on dit
  // clairement ce qui a pu être perdu.
  useEffect(() => {
    let off: (() => void) | undefined;
    let cancelled = false;
    void engine
      .onEngineRestarted((e) => {
        const before = docsRef.current;
        const nameOf = (id: number) => before.find((d) => d.info.id === id)?.info.name;
        const lost: string[] = [];
        const fromSnapshot: string[] = [];
        for (const r of e.docs) {
          const d = before.find((x) => x.info.id === r.id);
          if (!d) continue;
          if (r.from === "snapshot") fromSnapshot.push(r.info.name);
          else if (d.dirty) lost.push(r.info.name);
          dispatch({ type: "restarted", info: r.info, dirty: r.from === "snapshot" });
          snapshotEdits.current.delete(r.id);
        }
        const closed = e.closed.map(nameOf).filter((n): n is string => !!n);
        for (const id of e.closed) {
          // Les copies de récupération sont gardées : elles seront proposées au prochain démarrage.
          if (!before.some((d) => d.info.id === id)) continue;
          docActions.current.delete(id);
          dispatch({ type: "closed", id });
          setActive((a) => (a === String(id) ? "home" : a));
        }
        // Comparaison dont un des fichiers n'a pas pu être rouvert : l'onglet se ferme.
        for (const c of comparisonsRef.current.filter((c) => e.closed.includes(c.old.id) || e.closed.includes(c.new.id))) {
          closed.push(compareTitle(c));
          closeComparison(c.key);
        }
        const culprit = e.culprit !== null ? nameOf(e.culprit) : undefined;
        const parts: string[] = [];
        if (e.reason === "unavailable") {
          parts.push(t("Le moteur PDF ne redémarre plus : fermez puis relancez PDFReader. Vos copies de récupération seront proposées au démarrage."));
        } else if (e.reason === "hang") {
          parts.push(culprit ? t("Le moteur PDF ne répondait plus (« {name} ») : il a été relancé.", { name: culprit }) : t("Le moteur PDF ne répondait plus : il a été relancé."));
        } else {
          parts.push(culprit ? t("Le moteur PDF s'est arrêté sur « {name} » : il a été relancé.", { name: culprit }) : t("Le moteur PDF s'est arrêté : il a été relancé."));
        }
        if (fromSnapshot.length) parts.push(t("Rouvert depuis la dernière copie de récupération (les toutes dernières modifications peuvent manquer) : {names}.", { names: fromSnapshot.join(", ") }));
        if (lost.length) parts.push(t("Modifications non enregistrées perdues : {names}.", { names: lost.join(", ") }));
        if (closed.length) parts.push(t("Fermé, car il fait s'arrêter le moteur PDF : {names}.", { names: closed.join(", ") }));
        // Rien d'ouvert n'est touché (le moteur est tombé en ouvrant un fichier) : l'ouverture le dit déjà.
        if (e.reason !== "unavailable" && !e.docs.length && !closed.length) return;
        toast({ tone: lost.length || closed.length || e.reason === "unavailable" ? "error" : "info", message: parts.join(" ") });
      })
      .then((u) => {
        if (cancelled) u();
        else off = u;
      });
    return () => {
      cancelled = true;
      off?.();
    };
  }, [engine, toast, closeComparison]);

  // ------------------------------------------------------------ mises à jour (sur consentement)
  // Vérification automatique : seulement si l'utilisateur l'a acceptée, au plus une fois par jour,
  // jamais pendant les tests de bout en bout.
  useEffect(() => {
    if (!prefsLoaded || !selfUpdate || e2eMode || prefs.updates !== "auto") return;
    if (Date.now() - prefs.updatesLastCheck < 24 * 3600_000) return;
    setPref("updatesLastCheck", Date.now());
    engine
      .updateCheck()
      .then((u) => u && setUpdate(u))
      .catch(() => undefined); // hors ligne : on réessaiera demain
  }, [prefsLoaded, selfUpdate, e2eMode, prefs.updates, prefs.updatesLastCheck, engine, setPref]);

  const setImmersive = useCallback(
    (mode: Immersive) => {
      setImmersiveState((cur) => {
        if ((cur === "fullscreen") !== (mode === "fullscreen")) void engine.setFullscreen(mode === "fullscreen").catch(() => undefined);
        return mode;
      });
    },
    [engine],
  );
  // Changer d'onglet ou fermer le document quitte ces modes.
  useEffect(() => {
    if (immersiveRef.current && !docs.some((d) => String(d.info.id) === active)) setImmersive(null);
  }, [active, docs, setImmersive]);
  const lastActive = useRef(active);
  useEffect(() => {
    if (lastActive.current !== active && immersiveRef.current) setImmersive(null);
    lastActive.current = active;
  }, [active, setImmersive]);

  const openPrint = useCallback(() => {
    const id = Number(activeRef.current);
    if (id) setPrintFor(id);
  }, []);

  // ------------------------------------------------------------ fichiers reçus de l'extérieur
  useEffect(() => {
    let off: (() => void) | undefined;
    let cancelled = false;
    (async () => {
      off = await engine.onExternalFiles((paths) => {
        paths.filter((p) => !isOfficePath(p)).forEach((p) => void openPath(p));
        const [office, ...others] = paths.filter(isOfficePath);
        if (!office || isModalOpen()) return;
        setOfficeFile(office);
        if (others.length) toast({ tone: "info", message: t("Les documents Word, Excel et PowerPoint sont convertis un par un : seul le premier est repris.") });
      });
      const e2e = await engine.e2eEnabled();
      const offPrinted = e2e ? null : await engine.onPrinted(() => void receivePrinted(engine.pickSavePath));
      const offFiles = off;
      off = () => {
        offFiles();
        offPrinted?.();
      };
      if (cancelled) return off();
      const launch = await engine.launchFiles();
      if (e2e) setE2eMode(true);
      // Copies laissées par une fermeture inattendue.
      const left = await engine.recoveryList().catch(() => [] as RecoveryItem[]);
      if (left.length && !cancelled) setRecovery(left);
      let first: DocInfo | null = null;
      for (const p of launch) {
        const info = await openPath(p);
        first ??= info;
      }
      // PDFReader ouvert par une impression, ou fermé avant qu'elle ait été enregistrée.
      if (!e2e && !cancelled) void receivePrinted(engine.pickSavePath);
      if (e2e && !cancelled) {
        const actions: AppActions = {
          openPath,
          highlightSelection,
          doc: () => docActions.current.get(Number(activeRef.current)) ?? null,
          setAuthor: changeAuthor,
          setPref,
          prefs: () => prefsRef.current,
          openPrint,
          openPreferences: () => setPrefsOpen(true),
          snapshotNow,
          checkExternal,
          reload,
          save,
          closeDoc: async (id) => reallyClose(id),
          activeId: () => Number(activeRef.current) || null,
          openDocs: () => docsRef.current.map((d) => ({ id: d.info.id, dirty: d.dirty, generation: d.info.generation, path: d.info.path, title: d.info.title ?? null, pages: d.info.pages, labels: d.info.labels })),
          setImmersive,
          immersive: () => immersiveRef.current,
          setPropertiesOpen: (open) => setPropertiesFor(open ? Number(activeRef.current) || null : null),
          receivePrinted,
          reloadPreferences: () => loadPreferences(),
        };
        const stage = await engine.e2eStage();
        const report = stage ? await runStage(stage, engine, actions, first) : await runE2E(engine, actions, first, launch[0] ?? null);
        await engine.e2eReport(report);
      }
    })();
    return () => {
      cancelled = true;
      off?.();
    };
    // Une seule fois au démarrage.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // ------------------------------------------------------------ raccourcis
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Boîte modale ouverte : elle seule réagit au clavier.
      if (isModalOpen()) return;
      const target = e.target as HTMLElement | null;
      const typing = target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable);
      const id = Number(activeRef.current);
      if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === "p") {
        // Remplace l'impression du navigateur intégré.
        e.preventDefault();
        openPrint();
      } else if (e.ctrlKey && e.shiftKey && !id && e.key.toLowerCase() === "f") {
        // Dans un document, le même raccourci ouvre la recherche avancée.
        e.preventDefault();
        openFolderSearch();
      } else if (e.ctrlKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPrefsOpen(true);
      } else if (e.ctrlKey && e.key.toLowerCase() === "o") {
        e.preventDefault();
        void pick();
      } else if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === "s") {
        e.preventDefault();
        if (id) void saveAs(id);
      } else if (e.ctrlKey && e.key.toLowerCase() === "s") {
        e.preventDefault();
        if (id) void save(id);
      } else if (e.ctrlKey && (e.key.toLowerCase() === "w" || e.key === "F4")) {
        e.preventDefault();
        if (id) void closeDoc(id);
        else closeComparison(activeRef.current);
      } else if (e.ctrlKey && e.key === "Tab") {
        e.preventDefault();
        const order = ["home", ...docsRef.current.map((d) => String(d.info.id)), ...comparisonsRef.current.map((c) => c.key), ...(folderSearchRef.current ? [FOLDER_TAB] : [])];
        const i = order.indexOf(activeRef.current);
        setActive(order[(i + (e.shiftKey ? -1 : 1) + order.length) % order.length] ?? "home");
      } else if (!typing && !e.ctrlKey && !e.altKey && !e.metaKey && prefsRef.current.singleKeys) {
        // Raccourcis à une touche (désactivables dans les Préférences, catégorie Accessibilité).
        const k = e.key.toLowerCase();
        const byKey: Record<string, Tool> = { v: "select", u: "highlight", n: "note", d: "ink", e: "eraser", t: "text", s: "sign" };
        if (byKey[k]) setTool(byKey[k]);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [pick, save, saveAs, closeDoc, closeComparison, openPrint, openFolderSearch]);

  return (
    <div className="flex h-screen flex-col bg-bg text-fg">
      <div className="flex items-end gap-2 bg-surface px-2" hidden={!!immersive}>
        <DocumentTabs
          selectedKey={active}
          onSelectionChange={(k) => setActive(String(k))}
          onClose={(id) => (Number(id) ? void closeDoc(Number(id)) : closeComparison(id))}
          tabs={[
            { id: "home", title: t("Accueil"), icon: <Home size={14} aria-hidden /> },
            ...docs.map((d) => ({ id: String(d.info.id), title: d.info.name, modified: d.dirty })),
            ...comparisons.map((c) => ({ id: c.key, title: compareTitle(c), icon: <Columns2 size={14} aria-hidden className="shrink-0" /> })),
            ...(folderSearch ? [{ id: FOLDER_TAB, title: t("Rechercher dans un dossier"), icon: <FolderSearch size={14} aria-hidden className="shrink-0" /> }] : []),
          ]}
        />
        {opening && (
          <span className="mb-2 flex shrink-0 items-center gap-2 text-sm text-muted" role="status">
            <Spinner label="" /> {t("Ouverture de {name}…", { name: opening })}
          </span>
        )}
        <div className="mb-1 ml-auto flex shrink-0 items-center gap-0.5">
          <IconButton label={t("À propos de PDFReader")} icon={<Info size={18} />} onPress={() => setAboutOpen(true)} />
          <IconButton label={t("Préférences")} shortcut="Ctrl+K" icon={<Settings size={18} />} onPress={() => setPrefsOpen(true)} />
          <MenuTrigger>
            <IconButton label={t("Apparence")} icon={<Palette size={18} />} />
            <Menu aria-label={t("Apparence")}>
              <MenuSection
                title={t("Thème")}
                selectionMode="single"
                selectedKeys={[theme]}
                onSelectionChange={(keys) => {
                  const k = [...(keys as Set<string>)][0] as Theme | undefined;
                  if (k) chooseTheme(k);
                }}
              >
                {THEMES.map((th) => (
                  <MenuItem key={th.id} id={th.id}>
                    {t(th.label)}
                  </MenuItem>
                ))}
              </MenuSection>
            </Menu>
          </MenuTrigger>
        </div>
      </div>

      <HomeView engine={engine} isActive={active === "home"} refreshKey={homeRefresh} onOpenPath={(p) => void openPath(p)} onPick={() => void pick()} onCompare={() => setComparing({ current: null })} onOffice={setOfficeFile} onSearchFolder={() => openFolderSearch()} />
      {folderSearch && <FolderSearchView engine={engine} isActive={active === FOLDER_TAB} seed={folderSearch} onOpen={openFound} />}

      {docs.map((d) => (
        <DocumentView
          key={d.info.id}
          engine={engine}
          doc={d}
          isActive={active === String(d.info.id)}
          tool={tool}
          onToolChange={setTool}
          styles={styles}
          onStyleChange={changeStyle}
          author={author}
          onAuthorChange={(n) => void changeAuthor(n)}
          onAnnotated={onAnnotated}
          onRedraw={() => dispatch({ type: "redrawn", id: d.info.id })}
          onPagesChanged={(info) => dispatch({ type: "restructured", info })}
          onProtected={(info, r) => {
            // Enregistré et rouvert : plus de modification en attente, copies de récupération inutiles.
            const before = docsRef.current.find((x) => x.info.id === info.id);
            dispatch({ type: "reloaded", info: { ...info, viewState: before?.info.viewState ?? null } });
            snapshotEdits.current.delete(info.id);
            if (before) void engine.recoveryClear(before.info.path).catch(() => undefined);
            if (r.path !== before?.info.path) void engine.recoveryClear(r.path).catch(() => undefined);
            setHomeRefresh((n) => n + 1);
          }}
          onSave={() => void save(d.info.id)}
          onOpen={() => void pick()}
          onPrint={() => setPrintFor(d.info.id)}
          register={registerFor(d.info.id)}
          defaults={{ zoom: prefs.defaultZoom, layout: prefs.defaultLayout, restoreView: prefs.restoreView }}
          externalChange={external.has(d.info.id)}
          onReload={() => void reload(d.info.id)}
          onSaveAs={() => void saveAs(d.info.id)}
          immersive={active === String(d.info.id) ? immersive : null}
          onImmersive={setImmersive}
          onProperties={() => setPropertiesFor(d.info.id)}
          protectedView={prefs.protectedView}
          onOpenPath={(p) => void openPath(p)}
          onSearchFolder={(q) => openFolderSearch(folderOf(d.info.path), q)}
          openFiles={openFiles}
          onCompare={() => setComparing({ current: d.info.path })}
          hiddenTools={prefs.hiddenTools}
          onHiddenToolsChange={(tools) => setPref("hiddenTools", tools)}
          formScripts={prefs.formScripts}
        />
      ))}

      {comparisons.map((c) => (
        <CompareView key={c.key} engine={engine} comparison={c} isActive={active === c.key} />
      ))}
      {officeFile && <OfficeDialog engine={engine} file={officeFile} onDone={(path) => (setOfficeFile(null), path && void openPath(path))} />}
      {comparing && (
        <CompareDialog
          engine={engine}
          openFiles={openFiles}
          current={comparing.current}
          onClose={() => setComparing(null)}
          onReady={(old, next) => {
            const key = `cmp-${old.id}-${next.id}`;
            setComparisons((l) => [...l, { key, old, new: next }]);
            setActive(key);
            setComparing(null);
            setHomeRefresh((n) => n + 1);
          }}
        />
      )}

      {printFor !== null &&
        (() => {
          const d = docs.find((x) => x.info.id === printFor);
          if (!d) return null;
          return (
            <PrintDialog
              engine={engine}
              info={d.info}
              versions={d.pageVersions}
              currentPage={docActions.current.get(d.info.id)?.currentPage() ?? 1}
              settings={printSettings}
              onSettings={changePrintSettings}
              onClose={() => setPrintFor(null)}
            />
          );
        })()}
      {propertiesFor !== null &&
        (() => {
          const d = docs.find((x) => x.info.id === propertiesFor);
          return d ? <PropertiesDialog engine={engine} info={d.info} actions={docActions.current.get(d.info.id) ?? null} onClose={() => setPropertiesFor(null)} /> : null;
        })()}
      {prefsOpen && (
        <PreferencesDialog
          engine={engine}
          selfUpdate={selfUpdate !== false}
          prefs={prefs}
          author={author}
          onChange={setPref}
          onAuthorChange={(n) => void changeAuthor(n)}
          onReset={resetPrefs}
          onExport={() => void exportPreferences()}
          onImport={() => void importPreferences()}
          onClose={() => setPrefsOpen(false)}
        />
      )}
      {aboutOpen && (
        <AboutDialog
          engine={engine}
          onUpdateFound={(u) => {
            setAboutOpen(false);
            setUpdate(u);
          }}
          onClose={() => setAboutOpen(false)}
        />
      )}
      {update && !aboutOpen && <UpdateDialog engine={engine} update={update} onClose={() => setUpdate(null)} />}
      {prefsLoaded && selfUpdate && !e2eMode && prefs.updates === "ask" && !recovery?.length && !prefsOpen && !aboutOpen && (
        <UpdateConsentDialog onAnswer={(auto) => setPref("updates", auto ? "auto" : "off")} />
      )}
      {recovery && recovery.length > 0 && (
        <RecoveryDialog
          engine={engine}
          items={recovery}
          onRestored={(info) => {
            dispatch({ type: "opened", info, dirty: true });
            setActive(String(info.id));
          }}
          onDone={() => setRecovery(null)}
        />
      )}
      {sealed && (
        <CertificatePrompt
          key={sealed.path}
          engine={engine}
          name={sealed.path.split(/[\\/]/).pop() ?? ""}
          failure={sealed.failure}
          onOpen={(identity) => openPath(sealed.path, undefined, identity)}
          onClose={() => setSealed(null)}
        />
      )}
      {password && (
        <Dialog
          title={t("Document protégé")}
          size="sm"
          isOpen
          onOpenChange={(open) => !open && setPassword(null)}
          footer={(close) => (
            <>
              <Button onPress={close}>{t("Annuler")}</Button>
              <Button variant="primary" onPress={() => void openPath(password.path, password.value)}>
                {t("Ouvrir")}
              </Button>
            </>
          )}
        >
          <form
            className="flex flex-col gap-3"
            onSubmit={(e) => {
              e.preventDefault();
              void openPath(password.path, password.value);
            }}
          >
            <p className="text-base">{t("« {name} » est protégé par un mot de passe.", { name: password.path.split(/[\\/]/).pop() ?? "" })}</p>
            <TextField
              label={t("Mot de passe")}
              type="password"
              autoFocus
              value={password.value}
              onChange={(value) => setPassword({ ...password, value })}
              isInvalid={password.wrong}
              errorMessage={t("Mot de passe incorrect. Réessayez.")}
            />
          </form>
        </Dialog>
      )}

      {confirmBreak && (
        <Dialog
          title={confirmBreak.certified ? t("La certification ne sera plus valide") : t("La signature ne sera plus valide")}
          role="alertdialog"
          isDismissable={false}
          isOpen
          footer={() => (
            <>
              <Button autoFocus onPress={() => setConfirmBreak(null)}>
                {t("Annuler")}
              </Button>
              <Button
                onPress={async () => {
                  const { id } = confirmBreak;
                  const target = await engine.pickSavePath(docsRef.current.find((x) => x.info.id === id)?.info.path ?? "");
                  if (!target) return;
                  setConfirmBreak(null);
                  void save(id, target, true);
                }}
              >
                {t("Enregistrer sous…")}
              </Button>
              <Button
                variant="danger"
                onPress={() => {
                  const { id, asPath } = confirmBreak;
                  setConfirmBreak(null);
                  void save(id, asPath, true);
                }}
              >
                {t("Enregistrer quand même")}
              </Button>
            </>
          )}
        >
          <p className="text-base">
            {confirmBreak.certified
              ? t("L'auteur de « {name} » l'a certifié et ne permet pas ces modifications : une fois enregistrées, sa certification sera signalée comme non valide. Enregistrez sous un autre nom pour garder l'original certifié.", {
                  name: docs.find((d) => d.info.id === confirmBreak.id)?.info.name ?? "",
                })
              : t("« {name} » porte une signature numérique. Vos modifications changent ses pages : une fois enregistrées, la signature sera signalée comme non valide. Enregistrez sous un autre nom pour garder l'original signé.", {
                  name: docs.find((d) => d.info.id === confirmBreak.id)?.info.name ?? "",
                })}
          </p>
        </Dialog>
      )}

      {confirmClose && (
        <Dialog
          title={t("Enregistrer les modifications ?")}
          size="sm"
          role="alertdialog"
          isDismissable={false}
          isOpen
          footer={() => (
            <>
              <Button
                variant="danger"
                onPress={() => {
                  const { ids, quit } = confirmClose;
                  setConfirmClose(null);
                  if (quit) void engine.closeWindow();
                  else ids.forEach(reallyClose);
                }}
              >
                {t("Ne pas enregistrer")}
              </Button>
              <Button onPress={() => setConfirmClose(null)}>{t("Annuler")}</Button>
              <Button
                variant="primary"
                onPress={async () => {
                  const { ids, quit } = confirmClose;
                  setConfirmClose(null);
                  let ok = true;
                  for (const id of ids) ok = (await save(id)) && ok;
                  if (!ok) return;
                  if (quit) void engine.closeWindow();
                  else ids.forEach(reallyClose);
                }}
              >
                {t("Enregistrer")}
              </Button>
            </>
          )}
        >
          <p className="text-base">
            {confirmClose.ids.length === 1
              ? t("Les modifications de « {name} » seront perdues si vous ne les enregistrez pas.", { name: docs.find((d) => d.info.id === confirmClose.ids[0])?.info.name ?? "" })
              : t("{count} documents ont des modifications non enregistrées.", { count: confirmClose.ids.length })}
          </p>
        </Dialog>
      )}
    </div>
  );
}
