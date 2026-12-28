import { t, Button, Checkbox, Dialog, GridList, GridListItem, IconButton, isModalOpen, Kbd, EmptyState, Menu, MenuItem, MenuTrigger, Select, ToolButton, ToolGroup, SearchField, Spinner, locale, useToast } from "@pdfreader/ui";
import { clsx } from "clsx";
import { ArrowDown, ArrowUp, ChevronDown, ClipboardPaste, Columns2, Combine, Ellipsis, File, FileImage, FilePlus2, FileSpreadsheet, FileText, FolderOpen, FolderSearch, Globe, Image as ImageIcon, LayoutGrid, List, ListOrdered, ScanLine, Star, X } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { Tab, TabList, Tabs } from "react-aria-components";
import { BatesDialog } from "./BatesDialog";
import { BlankPdfDialog, ClipboardPdfDialog } from "./CreatePdfDialog";
import { ScannerDialog } from "./ScannerDialog";
import { WebPageDialog } from "./WebPageDialog";
import { type ClipboardContent, type EngineClient, type ImagePageOptions, isImagePath, isOfficePath, type RecentFile } from "./engine";

function when(ms: number): string {
  const d = new Date(ms);
  const today = new Date();
  const yesterday = new Date(Date.now() - 86_400_000);
  const time = d.toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" });
  if (d.toDateString() === today.toDateString()) return t("Aujourd'hui, {time}", { time });
  if (d.toDateString() === yesterday.toDateString()) return t("Hier, {time}", { time });
  return d.toLocaleDateString(locale(), { day: "numeric", month: "short", year: d.getFullYear() === today.getFullYear() ? undefined : "numeric" });
}

type View = "list" | "grid";
type Filter = "recent" | "starred";

/** Miniature d'un fichier récent ; une icône s'il a disparu ou s'il est protégé. */
function Thumb({ src, size }: { src: string | null; size: number }) {
  const [failed, setFailed] = useState<string | null>(null);
  if (!src || failed === src) return <FileText size={size} aria-hidden className="text-muted" />;
  return <img src={src} alt="" className="h-full w-full object-cover object-top" onError={() => setFailed(src)} />;
}

/** S01 Accueil : fichiers récents et favoris, recherche, liste ou vignettes. */
export function HomeView({ engine, isActive, refreshKey, onOpenPath, onPick, onCompare, onOffice, onSearchFolder }: { engine: EngineClient; isActive: boolean; refreshKey: number; onOpenPath: (path: string) => void; onPick: () => void; onCompare: () => void; onOffice: (path: string) => void; onSearchFolder: () => void }) {
  const [recents, setRecents] = useState<RecentFile[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState<Filter>("recent");
  const [view, setView] = useState<View>("list");
  const [query, setQuery] = useState("");
  const [combining, setCombining] = useState<{ files: string[]; images: boolean } | null>(null);
  const [numbering, setNumbering] = useState<string[] | null>(null);
  const [creating, setCreating] = useState<"blank" | "scan" | "web" | ClipboardContent | null>(null);
  const toast = useToast();

  const fromImages = async () => {
    const files = await engine.pickFiles("images");
    if (files.length) setCombining({ files, images: true });
  };
  /** Fichiers copiés : combinés (ou convertis) ; texte ou image : boîte de création. */
  const fromClipboard = useCallback(async () => {
    try {
      const c = await engine.readClipboard();
      const files = c.files.filter((f) => isImagePath(f) || f.toLowerCase().endsWith(".pdf"));
      const office = c.files.find(isOfficePath);
      if (files.length) setCombining({ files, images: files.every(isImagePath) });
      else if (office) onOffice(office);
      else if (c.files.length) toast({ tone: "info", message: t("Parmi les fichiers copiés, aucun n'est un PDF, une image ou un document Word, Excel ou PowerPoint.") });
      else if (c.text !== null || c.image) setCreating(c);
      else toast({ tone: "info", message: t("Le presse-papiers ne contient ni texte, ni image, ni fichier : copiez d'abord ce que vous voulez mettre en PDF.") });
    } catch (e) {
      toast({ tone: "error", message: String(e).includes("clipboard_busy") ? t("Le presse-papiers est occupé par un autre programme. Réessayez.") : t("Le presse-papiers n'a pas pu être lu : {detail}", { detail: String(e) }) });
    }
  }, [engine, toast, onOffice]);

  // Ctrl+V sur l'accueil (hors d'un champ de saisie).
  useEffect(() => {
    if (!isActive) return;
    const onKey = (e: KeyboardEvent) => {
      const el = e.target as HTMLElement | null;
      if (!e.ctrlKey || e.shiftKey || e.altKey || e.repeat || e.key.toLowerCase() !== "v" || isModalOpen() || el?.closest("input, textarea, [contenteditable]")) return;
      e.preventDefault();
      void fromClipboard();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [isActive, fromClipboard]);

  const load = () =>
    engine
      .recents()
      .then((r) => {
        setRecents(r);
        setError(null);
      })
      .catch((e) => setError(String(e)));

  useEffect(() => {
    if (isActive) load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isActive, refreshKey]);

  useEffect(() => {
    engine
      .preferences()
      .then((p) => {
        if (p.homeView === "grid" || p.homeView === "list") setView(p.homeView);
      })
      .catch(() => undefined);
  }, [engine]);

  const chooseView = (v: View) => {
    setView(v);
    void engine.setPreference("homeView", v).catch(() => undefined);
  };

  const toggleStar = (f: RecentFile) => {
    setRecents((list) => list?.map((r) => (r.id === f.id ? { ...r, starred: !f.starred } : r)) ?? null);
    engine.starRecent(f.id, !f.starred).catch(() => load());
  };

  const shown = useMemo(() => {
    const q = query.trim().toLocaleLowerCase(locale());
    return (recents ?? []).filter((r) => (filter === "recent" || r.starred) && (!q || r.name.toLocaleLowerCase(locale()).includes(q) || r.folder.toLocaleLowerCase(locale()).includes(q)));
  }, [recents, filter, query]);
  const starredCount = recents?.filter((r) => r.starred).length ?? 0;

  const open = (key: React.Key) => {
    const f = recents?.find((r) => r.id === key);
    if (f?.exists) onOpenPath(f.path);
  };

  return (
    <main hidden={!isActive} aria-labelledby="home-title" className="min-h-0 flex-1 overflow-auto bg-surface">
      <div className="mx-auto flex max-w-(--layout-home-max) flex-col gap-5 px-8 py-8 max-sm:px-4">
        <header className="flex flex-wrap items-center justify-between gap-4">
          <h1 id="home-title" className="text-xl">
            {t("Accueil")}
          </h1>
          <div className="flex flex-wrap gap-2">
            <MenuTrigger>
              <Button icon={<FilePlus2 size={16} />}>
                <span className="flex items-center gap-1.5">
                  {t("Créer un PDF")}
                  <ChevronDown size={14} aria-hidden className="text-muted" />
                </span>
              </Button>
              <Menu aria-label={t("Créer un PDF")}>
                <MenuItem icon={<File size={16} />} onAction={() => setCreating("blank")}>
                  {t("Pages blanches…")}
                </MenuItem>
                <MenuItem icon={<ClipboardPaste size={16} />} shortcut="Ctrl+V" onAction={() => void fromClipboard()}>
                  {t("Depuis le presse-papiers…")}
                </MenuItem>
                <MenuItem icon={<FileImage size={16} />} onAction={() => void fromImages()}>
                  {t("Depuis des images…")}
                </MenuItem>
                <MenuItem
                  icon={<FileSpreadsheet size={16} />}
                  onAction={async () => {
                    const [file] = await engine.pickFiles("office");
                    if (file) onOffice(file);
                  }}
                >
                  {t("Depuis Word, Excel ou PowerPoint…")}
                </MenuItem>
                <MenuItem icon={<Globe size={16} />} onAction={() => setCreating("web")}>
                  {t("Depuis une page web…")}
                </MenuItem>
                <MenuItem icon={<ScanLine size={16} />} onAction={() => setCreating("scan")}>
                  {t("Depuis un scanner…")}
                </MenuItem>
              </Menu>
            </MenuTrigger>
            <Button
              icon={<Combine size={16} />}
              onPress={async () => {
                const files = await engine.pickFiles("pdfAndImages");
                if (files.length) setCombining({ files, images: false });
              }}
            >
              {t("Combiner des fichiers…")}
            </Button>
            <Button icon={<Columns2 size={16} />} onPress={onCompare}>
              {t("Comparer deux fichiers…")}
            </Button>
            <Button icon={<FolderSearch size={16} />} onPress={onSearchFolder}>
              {t("Rechercher dans un dossier")}
            </Button>
            <MenuTrigger>
              <IconButton label={t("Autres outils")} icon={<Ellipsis size={18} />} />
              <Menu aria-label={t("Autres outils")}>
                <MenuItem
                  icon={<ListOrdered size={16} />}
                  onAction={async () => {
                    const files = await engine.pickFiles("pdf");
                    if (files.length) setNumbering(files);
                  }}
                >
                  {t("Numéroter une série de fichiers (Bates)…")}
                </MenuItem>
              </Menu>
            </MenuTrigger>
            <Button variant="primary" icon={<FolderOpen size={16} />} onPress={onPick}>
              {t("Ouvrir un fichier")}
            </Button>
          </div>
        </header>
        {creating === "blank" && <BlankPdfDialog engine={engine} onDone={(path) => (setCreating(null), path && onOpenPath(path))} />}
        {creating === "scan" && <ScannerDialog engine={engine} onDone={(path) => (setCreating(null), path && onOpenPath(path))} />}
        {creating === "web" && <WebPageDialog engine={engine} onDone={(path) => (setCreating(null), path && onOpenPath(path))} />}
        {creating && typeof creating !== "string" && (
          <ClipboardPdfDialog
            engine={engine}
            content={creating}
            onDone={(path) => {
              setCreating(null);
              // L'image n'est gardée que tant que la boîte est ouverte.
              void engine.releaseClipboard().catch(() => undefined);
              if (path) onOpenPath(path);
            }}
          />
        )}
        {numbering && <BatesDialog engine={engine} files={numbering} onClose={() => setNumbering(null)} />}
        {combining && <CombineDialog engine={engine} initial={combining.files} fromImages={combining.images} onDone={(path) => (setCombining(null), path && onOpenPath(path))} />}

        <div className="flex flex-wrap items-end justify-between gap-3">
          <Tabs selectedKey={filter} onSelectionChange={(k) => setFilter(k as Filter)}>
            <TabList aria-label={t("Fichiers")} className="flex gap-1 border-b border-border">
              {(
                [
                  ["recent", t("Récents")],
                  ["starred", starredCount ? t("Favoris ({count})", { count: starredCount }) : t("Favoris")],
                ] as const
              ).map(([id, label]) => (
                <Tab
                  key={id}
                  id={id}
                  className="focus-ring-inset -mb-px cursor-default border-b-2 border-transparent px-3 py-2 text-base text-muted data-hovered:text-fg data-selected:border-accent data-selected:text-fg"
                >
                  {label}
                </Tab>
              ))}
            </TabList>
          </Tabs>
          <div className="flex items-center gap-2">
            <SearchField label={t("Rechercher un fichier")} size="sm" placeholder={t("Rechercher un fichier")} value={query} onChange={setQuery} className="w-60" />
            <ToolGroup
              aria-label={t("Présentation")}
              selectionMode="single"
              disallowEmptySelection
              selectedKeys={new Set([view])}
              onSelectionChange={(keys) => {
                const k = [...keys][0];
                if (k === "list" || k === "grid") chooseView(k);
              }}
            >
              <ToolButton id="list" label={t("Liste")} icon={<List size={18} />} />
              <ToolButton id="grid" label={t("Vignettes")} icon={<LayoutGrid size={18} />} />
            </ToolGroup>
          </div>
        </div>

        {error && <p className="text-danger">La liste des fichiers n'a pas pu être chargée : {error}</p>}

        {recents === null && !error && (
          <p className="flex items-center gap-2 text-sm text-muted">
            <Spinner label="" /> {t("Chargement…")}
          </p>
        )}

        {recents?.length === 0 && (
          <div className="rounded-lg border border-dashed border-border-strong bg-bg">
            <EmptyState icon={<FileText size={32} />} title={t("Aucun fichier récent")} action={<Button variant="primary" icon={<FolderOpen size={16} />} onPress={onPick}>{t("Ouvrir un PDF")}</Button>}>
              {t("Ouvrez un PDF ou faites-le glisser sur cette fenêtre. Raccourci :")} <Kbd>Ctrl+O</Kbd>
            </EmptyState>
          </div>
        )}

        {recents && recents.length > 0 && shown.length === 0 && (
          <div className="rounded-lg border border-dashed border-border-strong bg-bg">
            {query.trim() ? (
              <EmptyState icon={<FileText size={32} />} title={t("Aucun fichier ne correspond")} action={<Button onPress={() => setQuery("")}>{t("Effacer la recherche")}</Button>}>
                {t("Aucun nom ni dossier ne contient « {query} ».", { query: query.trim() })}
              </EmptyState>
            ) : (
              <EmptyState icon={<Star size={32} />} title={t("Aucun favori")}>
                {t("Cliquez sur l'étoile d'un fichier pour le retrouver ici.")}
              </EmptyState>
            )}
          </div>
        )}

        {shown.length > 0 && view === "list" && (
          <GridList aria-label={filter === "recent" ? t("Fichiers récents") : t("Favoris")} items={shown} onAction={open} className="flex flex-col gap-px rounded-lg border border-border bg-bg p-1">
            {(f) => (
              <GridListItem id={f.id} textValue={f.name} className="flex h-16 items-center gap-3 px-3">
                <div className="grid h-12 w-9 shrink-0 place-items-center overflow-hidden rounded-[2px] bg-page shadow-raised">
                  <Thumb src={f.exists ? engine.thumbUrl(f.id, f.lastOpenedAt) : null} size={18} />
                </div>
                <div className="min-w-0 flex-1">
                  <div className={clsx("truncate text-base", !f.exists && "text-muted")}>{f.name}</div>
                  <div className="truncate text-xs text-muted">
                    {f.exists ? f.folder : t("Fichier introuvable (déplacé ou supprimé)")} · {when(f.lastOpenedAt)}
                    {f.pageCount ? ` · ${t("{count} p.", { count: f.pageCount })}` : ""}
                  </div>
                </div>
                <StarButton f={f} onToggle={toggleStar} />
                <IconButton label={t("Retirer « {name} » des récents", { name: f.name })} size="sm" icon={<X size={14} />} onPress={() => engine.removeRecent(f.id).then(load)} />
              </GridListItem>
            )}
          </GridList>
        )}

        {shown.length > 0 && view === "grid" && (
          <GridList
            aria-label={filter === "recent" ? t("Fichiers récents") : t("Favoris")}
            items={shown}
            onAction={open}
            layout="grid"
            className="grid grid-cols-[repeat(auto-fill,minmax(9.5rem,1fr))] gap-3"
          >
            {(f) => (
              <GridListItem id={f.id} textValue={f.name} className="group flex flex-col gap-2 p-2">
                <div className="relative grid aspect-[3/4] w-full place-items-center overflow-hidden rounded-[2px] bg-page shadow-raised">
                  <Thumb src={f.exists ? engine.thumbUrl(f.id, f.lastOpenedAt) : null} size={28} />
                  <div className="absolute top-1 right-1 rounded-pill bg-bg/90">
                    <StarButton f={f} onToggle={toggleStar} />
                  </div>
                </div>
                <div className="min-w-0">
                  <div className={clsx("truncate text-sm", !f.exists && "text-muted")} title={f.name}>
                    {f.name}
                  </div>
                  <div className="truncate text-xs text-muted">{f.exists ? when(f.lastOpenedAt) : t("Introuvable")}</div>
                </div>
              </GridListItem>
            )}
          </GridList>
        )}
      </div>
    </main>
  );
}

function StarButton({ f, onToggle }: { f: RecentFile; onToggle: (f: RecentFile) => void }) {
  return (
    <IconButton
      label={f.starred ? t("Retirer « {name} » des favoris", { name: f.name }) : t("Ajouter « {name} » aux favoris", { name: f.name })}
      size="sm"
      icon={<Star size={15} className={f.starred ? "fill-current text-warning" : undefined} />}
      onPress={() => onToggle(f)}
    />
  );
}

type PageSizeKind = "a4" | "letter" | "image";

/** Combiner des fichiers (PDF et images) ou créer un PDF depuis des images : ordre réglable, taille
 *  des pages des images, puis un nouveau fichier ouvert dans un onglet. */
function CombineDialog({ engine, initial, fromImages, onDone }: { engine: EngineClient; initial: string[]; fromImages: boolean; onDone: (path: string | null) => void }) {
  const toast = useToast();
  const [files, setFiles] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [size, setSize] = useState<PageSizeKind>(() => (navigator.language === "en-US" || navigator.language === "en-CA" ? "letter" : "a4"));
  const [margins, setMargins] = useState(false);
  const hasImages = files.some(isImagePath);
  const enough = hasImages ? files.length >= 1 : files.length >= 2;
  const name = (p: string) => p.split(/[\\/]/).pop() ?? p;
  const move = (i: number, d: number) =>
    setFiles((f) => {
      const n = [...f];
      const [x] = n.splice(i, 1);
      if (x !== undefined) n.splice(i + d, 0, x);
      return n;
    });
  const run = async () => {
    const first = files[0] ?? "";
    // Un seul fichier : même nom en .pdf ; plusieurs : un nom générique.
    const suggested = files.length === 1 ? name(first).replace(/\.[^.]+$/, "") + ".pdf" : t("Documents combinés.pdf");
    const target = await engine.pickSavePath(first.replace(/[^\\/]+$/, "") + suggested);
    if (!target) return;
    setBusy(true);
    try {
      const imagePage: ImagePageOptions = { size: { kind: size }, margin: margins && size !== "image" ? 28.35 : 0 };
      const pages = await engine.combine(files, target, imagePage);
      toast({ tone: "success", message: t("« {name} » créé ({count} pages).", { name: name(target), count: pages }) });
      onDone(target);
    } catch (e) {
      const m = String(e);
      toast({
        tone: "error",
        message: m.includes("encrypted")
          ? t("Un des fichiers est protégé par un mot de passe ou des restrictions : il ne peut pas être combiné ({detail}).", { detail: m.split(": ").pop() ?? "" })
          : m.includes("image_unreadable")
            ? t("Une image n'a pas pu être lue (format non pris en charge, fichier endommagé ou image démesurée) : {detail}", { detail: m.replace(/^.*image_unreadable: /, "") })
            : t("La combinaison a échoué : {detail}", { detail: m }),
      });
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog
      title={fromImages ? t("Créer un PDF depuis des images") : t("Combiner des fichiers")}
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => !o && !busy && onDone(null)}
      footer={(close) => (
        <>
          <Button onPress={close} isDisabled={busy}>
            {t("Annuler")}
          </Button>
          <Button
            onPress={async () => {
              const more = await engine.pickFiles(fromImages ? "images" : "pdfAndImages");
              setFiles((f) => [...f, ...more]);
            }}
            isDisabled={busy}
          >
            {fromImages ? t("Ajouter des images…") : t("Ajouter des fichiers…")}
          </Button>
          <Button variant="primary" onPress={() => void run()} isPending={busy} isDisabled={!enough}>
            {fromImages ? t("Créer le PDF…") : t("Combiner…")}
          </Button>
        </>
      )}
    >
      <div className="flex flex-col gap-3 text-base">
        <p className="text-sm text-muted">
          {fromImages
            ? t("Une page par image, dans cet ordre. Les photos JPEG sont intégrées sans perte de qualité et redressées si elles ont été prises téléphone tourné.")
            : t("Les fichiers sont mis bout à bout dans cet ordre, tels qu'ils sont enregistrés ; chaque image devient une page. Un nouveau fichier est créé ; les originaux ne changent pas.")}
        </p>
        <ol className="flex max-h-80 flex-col gap-1 overflow-auto" aria-label={t("Fichiers à combiner")}>
          {files.map((f, i) => (
            <li key={`${f}-${i}`} className="flex items-center gap-2 rounded-md bg-surface px-2 py-1">
              <span className="w-6 text-right text-sm text-muted tabular-nums">{i + 1}</span>
              {isImagePath(f) ? <ImageIcon size={16} aria-hidden className="shrink-0 text-muted" /> : <FileText size={16} aria-hidden className="shrink-0 text-muted" />}
              <span className="min-w-0 flex-1 truncate" title={f}>
                {name(f)}
              </span>
              <IconButton label={t("Monter « {name} »", { name: name(f) })} size="sm" icon={<ArrowUp size={15} />} onPress={() => move(i, -1)} isDisabled={i === 0 || busy} />
              <IconButton label={t("Descendre « {name} »", { name: name(f) })} size="sm" icon={<ArrowDown size={15} />} onPress={() => move(i, 1)} isDisabled={i === files.length - 1 || busy} />
              <IconButton label={t("Retirer « {name} »", { name: name(f) })} size="sm" icon={<X size={15} />} onPress={() => setFiles((l) => l.filter((_, j) => j !== i))} isDisabled={busy} />
            </li>
          ))}
        </ol>
        {hasImages && (
          <div className="flex flex-wrap items-end gap-4" data-image-page>
            <Select
              label={t("Pages des images")}
              options={[
                { id: "a4", label: t("A4 (dans le sens de l'image)") },
                { id: "letter", label: t("Lettre US (dans le sens de l'image)") },
                { id: "image", label: t("Taille de l'image") },
              ]}
              selectedKey={size}
              onSelectionChange={(k) => setSize(k as PageSizeKind)}
              isDisabled={busy}
              className="w-72"
            />
            <Checkbox isSelected={margins && size !== "image"} onChange={setMargins} isDisabled={busy || size === "image"}>
              {t("Marges de 1 cm")}
            </Checkbox>
          </div>
        )}
        {!enough && <p className="text-sm text-muted">{hasImages ? t("Choisissez au moins une image.") : t("Choisissez au moins deux fichiers.")}</p>}
      </div>
    </Dialog>
  );
}
