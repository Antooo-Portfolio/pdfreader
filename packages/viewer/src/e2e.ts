import { watchAccessibility } from "./a11yAudit";
import type { AppActions } from "./App";
import { type Annot, type DocInfo, type EngineClient, type EngineRestart, isOpenError, type PageOp, type OfficeReport, type SpaceAudit } from "./engine";
import { parseRange, subset } from "./prefs";
import { bestGrid, bookletPages } from "./printLayout";
import { matcher } from "./SearchPanel";
import { selectionToPageRects } from "./selection";
import { readingPassages } from "./speech";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

async function waitFor<T>(fn: () => T | null | undefined, timeout = 10000): Promise<T> {
  const t0 = performance.now();
  for (;;) {
    const v = fn();
    if (v) return v;
    if (performance.now() - t0 > timeout) throw new Error("délai dépassé");
    await sleep(50);
  }
}

/** Scénario de bout en bout de la tranche M1, piloté dans la vraie WebView (variable
 *  PDFREADER_E2E). Mêmes fonctions que les boutons : seul le geste de souris est simulé. */
export async function runE2E(engine: EngineClient, actions: AppActions, first: DocInfo | null, path: string | null) {
  const steps: Record<string, unknown> = { focus: watchFocus() };
  const accessibility = watchAccessibility();
  const t0 = performance.now();
  try {
    if (!first || !path) throw new Error("aucun fichier passé en argument");
    steps.opened = { name: first.name, pages: first.pageCount, ms: Math.round(performance.now() - t0) };

    // 1. La première page s'affiche (tuiles chargées) et sa couche de texte existe.
    const page = await waitFor(() => document.querySelector<HTMLElement>(`[data-page-index="0"]`));
    const img = await waitFor(() => {
      const i = page.querySelector("img");
      return i && i.complete && i.naturalWidth > 0 ? i : null;
    });
    steps.firstTileMs = Math.round(performance.now() - t0);
    steps.tileSize = [img.naturalWidth, img.naturalHeight];
    const layer = await waitFor(() => page.querySelector<HTMLElement>(".pdf-text-layer"));
    steps.textLayer = { words: layer.querySelectorAll("span > span").length, sample: layer.textContent?.slice(0, 80) };
    const docRegion = document.querySelector('[role="document"]');
    steps.a11y = { documentRole: !!docRegion, label: docRegion?.getAttribute("aria-label") };

    // 2. Sélection d'un mot comme le ferait la souris, puis surlignage.
    const words = Array.from(layer.querySelectorAll<HTMLElement>("span > span"));
    const target = words.find((w) => /contrat/i.test(w.textContent ?? "")) ?? words[0];
    if (!target?.firstChild) throw new Error("aucun mot sélectionnable");
    const range = document.createRange();
    range.setStart(target.firstChild, 0);
    range.setEnd(target.firstChild, (target.textContent ?? "").trimEnd().length);
    const sel = window.getSelection()!;
    sel.removeAllRanges();
    sel.addRange(range);
    steps.selected = sel.toString();
    const count = await actions.highlightSelection();
    steps.highlightsAfterAdd = count;
    await sleep(300);

    // 3. Ctrl+S, fermeture, réouverture : le surlignage est toujours là.
    const id = first.id;
    steps.saved = await actions.save(id);
    await actions.closeDoc(id);
    await sleep(200);
    const reopened = await actions.openPath(path);
    if (!reopened) throw new Error("réouverture impossible");
    steps.highlightsAfterReopen = await engine.countHighlights(reopened.id, 0);
    const m1 = steps.highlightsAfterReopen === count && count > 0 && steps.saved === true;
    steps.m1 = m1;
    const annot = await runAnnotations(actions, reopened, path, await engine.e2ePause());
    steps.annotations = annot.report;
    steps.m2 = await runM2(engine, actions, annot.doc ?? reopened, path);
    steps.fill = await runFill(actions, path.replace(/[^\\/]+$/, "08-formulaire-acroform.pdf"), await engine.e2ePause());
    steps.settings = await runSettings(engine, actions, path, await engine.e2ePause());
    steps.m3reading = await runM3Reading(engine, actions, path);
    steps.m3navigation = await runM3Navigation(engine, actions, path);
    steps.m3comments = await runM3Comments(actions, path);
    steps.m3bookmarks = await runM3Bookmarks(engine, actions, path);
    steps.m3forms = await runM3FormCalc(actions, path);
    steps.m3engine = await runM3Engine(engine, actions, path);
    steps.phase2pages = await runPhase2Pages(engine, actions, path);
    steps.phase2image = await runPhase2Image(engine, actions, path);
    steps.phase2images = await runPhase2Images(engine, actions, path);
    steps.phase2password = await runPhase2Password(engine, actions, path);
    steps.phase2compress = await runPhase2Compress(engine, actions, path);
    steps.phase2pagetext = await runPhase2PageText(engine, actions, path);
    steps.phase2textedit = await runPhase2TextEdit(engine, actions, path);
    steps.phase2stamps = await runPhase2Stamps(engine, actions, path, await engine.e2ePause());
    steps.phase2ocr = await runPhase2Ocr(engine, actions, path);
    steps.phase2scan = await runPhase2Scan(engine, actions, path);
    steps.phase2layers = await runPhase2Layers(engine, actions, path);
    steps.phase2redact = await runPhase2Redact(engine, actions, path);
    steps.phase2clean = await runPhase2Clean(engine, actions, path);
    steps.phase2paragraph = await runPhase2Paragraph(engine, actions, path);
    steps.phase2reading = await runPhase2Reading(engine, actions, path);
    steps.phase2word = await runPhase2Word(engine, actions, path);
    steps.phase2excel = await runPhase2Excel(engine, actions, path);
    steps.phase2powerpoint = await runPhase2PowerPoint(engine, actions, path);
    steps.phase2links = await runPhase2Links(engine, actions, path);
    steps.phase2pageimages = await runPhase2PageImages(engine, actions, path);
    steps.phase2forms = await runPhase2Forms(engine, actions, path);
    steps.phase2articles = await runPhase2Articles(engine, actions, path);
    steps.phase2detect = await runPhase2Detect(engine, actions, path);
    steps.phase2compare = await runPhase2Compare(actions, path);
    steps.phase2sign = await runPhase2Sign(engine, actions, path);
    steps.phase2certify = await runPhase2Certify(engine, actions, path);
    steps.phase2verify = await runPhase2Verify(engine, actions, path);
    // Après « signer », qui commence sans aucune identité.
    steps.phase2seal = await runPhase2Seal(engine, actions, path);
    steps.phase2replace = await runPhase2Replace(engine, actions, path);
    steps.phase2crop = await runPhase2Crop(engine, actions, path);
    steps.phase2labels = await runPhase2Labels(engine, actions, path);
    steps.phase2print = await runPhase2Print(engine, actions, path);
    steps.phase2customstamps = await runPhase2CustomStamps(engine, actions, path);
    steps.phase2create = await runPhase2Create(engine, actions, path);
    steps.phase2autoscroll = await runPhase2AutoScroll(engine, actions, path);
    steps.phase2office = await runPhase2Office(engine, actions, path);
    steps.phase2web = await runPhase2Web(engine, actions, path);
    steps.phase2printer = await runPhase2Printer(engine, actions, path);
    steps.phase2spelling = await runPhase2Spelling(engine, actions, path);
    steps.phase2joined = await runPhase2Joined(engine, actions, path);
    steps.phase2bates = await runPhase2Bates(engine, actions, path);
    steps.phase2reactions = await runPhase2Reactions(engine, actions, path);
    steps.phase2optimise = await runPhase2Optimise(engine, actions, path);
    steps.phase2scanner = await runPhase2Scanner(engine, actions, path);
    steps.phase2folder = await runPhase2Folder(engine, actions, path);
    // Relevé fait pendant tout le scénario.
    const read = accessibility();
    steps.accessibility = { ...read, ok: read.screens > 100 && read.issues.length === 0 };
    steps.ok =
      m1 &&
      (steps.accessibility as { ok: boolean }).ok &&
      (steps.m2 as { ok: boolean }).ok &&
      (annot.report.ok as boolean) &&
      (steps.fill as { ok: boolean }).ok &&
      (steps.settings as { ok: boolean }).ok &&
      (steps.m3reading as { ok: boolean }).ok &&
      (steps.m3navigation as { ok: boolean }).ok &&
      (steps.m3comments as { ok: boolean }).ok &&
      (steps.m3bookmarks as { ok: boolean }).ok &&
      (steps.m3forms as { ok: boolean }).ok &&
      (steps.m3engine as { ok: boolean }).ok &&
      (steps.phase2pages as { ok: boolean }).ok &&
      (steps.phase2image as { ok: boolean }).ok &&
      (steps.phase2images as { ok: boolean }).ok &&
      (steps.phase2password as { ok: boolean }).ok &&
      (steps.phase2compress as { ok: boolean }).ok &&
      (steps.phase2pagetext as { ok: boolean }).ok &&
      (steps.phase2textedit as { ok: boolean }).ok &&
      (steps.phase2stamps as { ok: boolean }).ok &&
      (steps.phase2ocr as { ok: boolean }).ok &&
      (steps.phase2scan as { ok: boolean }).ok &&
      (steps.phase2layers as { ok: boolean }).ok &&
      (steps.phase2redact as { ok: boolean }).ok &&
      (steps.phase2clean as { ok: boolean }).ok &&
      (steps.phase2reading as { ok: boolean }).ok &&
      (steps.phase2links as { ok: boolean }).ok &&
      (steps.phase2pageimages as { ok: boolean }).ok &&
      (steps.phase2forms as { ok: boolean }).ok &&
      (steps.phase2articles as { ok: boolean }).ok &&
      (steps.phase2seal as { ok: boolean }).ok &&
      (steps.phase2detect as { ok: boolean }).ok &&
      (steps.phase2compare as { ok: boolean }).ok &&
      (steps.phase2sign as { ok: boolean }).ok &&
      (steps.phase2certify as { ok: boolean }).ok &&
      (steps.phase2verify as { ok: boolean }).ok &&
      (steps.phase2replace as { ok: boolean }).ok &&
      (steps.phase2paragraph as { ok: boolean }).ok &&
      (steps.phase2word as { ok: boolean }).ok &&
      (steps.phase2excel as { ok: boolean }).ok &&
      (steps.phase2powerpoint as { ok: boolean }).ok &&
      (steps.phase2crop as { ok: boolean }).ok &&
      (steps.phase2labels as { ok: boolean }).ok &&
      (steps.phase2print as { ok: boolean }).ok &&
      (steps.phase2customstamps as { ok: boolean }).ok &&
      (steps.phase2create as { ok: boolean }).ok &&
      (steps.phase2autoscroll as { ok: boolean }).ok &&
      (steps.phase2office as { ok: boolean }).ok &&
      (steps.phase2web as { ok: boolean }).ok &&
      (steps.phase2printer as { ok: boolean }).ok &&
      (steps.phase2spelling as { ok: boolean }).ok &&
      (steps.phase2joined as { ok: boolean }).ok &&
      (steps.phase2bates as { ok: boolean }).ok &&
      (steps.phase2reactions as { ok: boolean }).ok &&
      (steps.phase2optimise as { ok: boolean }).ok &&
      (steps.phase2scanner as { ok: boolean }).ok &&
      (steps.phase2folder as { ok: boolean }).ok;
  } catch (e) {
    steps.error = String(e);
    steps.ok = false;
  }
  steps.totalMs = Math.round(performance.now() - t0);
  steps.recents = (await engine.recents().catch(() => [])).map((r) => r.name);
  return steps;
}

function key(k: string, opts: KeyboardEventInit = {}) {
  window.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...opts }));
}

function selectWord(page: HTMLElement, re: RegExp): boolean {
  const words = Array.from(page.querySelectorAll<HTMLElement>(".pdf-text-layer span > span"));
  const w = words.find((x) => re.test(x.textContent ?? ""));
  if (!w?.firstChild) return false;
  const range = document.createRange();
  range.setStart(w.firstChild, 0);
  range.setEnd(w.firstChild, (w.textContent ?? "").trimEnd().length);
  const sel = window.getSelection()!;
  sel.removeAllRanges();
  sel.addRange(range);
  return true;
}

/** M2, lot « lecture » : signets, recherche (moteur et interface), rotation, mot de passe et droits. */
async function runM2(engine: EngineClient, actions: AppActions, doc: DocInfo, path: string) {
  const r: Record<string, unknown> = {};
  const checks: boolean[] = [];
  try {
    // Signets et liens.
    const bm = await engine.bookmarks(doc.id);
    r.bookmarks = bm.map((b) => `${b.title} → ${b.action.kind === "goto" ? b.action.page + 1 : "?"}`);
    checks.push(bm.length > 0);
    r.linksPage1 = (await engine.links(doc.id, 0)).length;

    // Recherche dans le moteur.
    const t0 = performance.now();
    const batch = await engine.search(doc.id, 0, doc.pageCount, "contrat", false, false);
    r.searchEngine = { pages: batch.pages.length, hits: batch.pages.reduce((n, p) => n + p.hits.length, 0), withText: batch.pagesWithText, ms: Math.round(performance.now() - t0) };
    checks.push(batch.pages.length > 0);

    // Recherche dans l'interface : Ctrl+F, saisie, le résultat courant est surligné.
    key("f", { ctrlKey: true });
    const input = await waitFor(() => document.querySelector<HTMLInputElement>('[role="search"] input'));
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
    setter.call(input, "contrat");
    input.dispatchEvent(new Event("input", { bubbles: true }));
    await waitFor(() => document.querySelector("[data-current-hit]"), 8000);
    r.searchUi = document.querySelector('[role="search"] [aria-live]')?.textContent;
    checks.push(true);
    key("Escape");
    await sleep(100);

    // Rotation : la sélection d'un mot donne les mêmes coordonnées PDF avant et après.
    const root = await waitFor(() => document.querySelector<HTMLElement>('[role="document"]'));
    const page0 = () => root.querySelector<HTMLElement>('[data-page-index="0"]');
    await waitFor(() => page0()?.querySelector(".pdf-text-layer"));
    if (!selectWord(page0()!, /\w{5,}/)) throw new Error("aucun mot");
    const before = selectionToPageRects(root).get(0)?.[0];
    key("ArrowRight", { ctrlKey: true, altKey: true });
    await waitFor(() => (page0()?.dataset.rot === "90" ? page0() : null));
    await waitFor(() => page0()?.querySelector(".pdf-text-layer"));
    const box = page0()!.getBoundingClientRect();
    selectWord(page0()!, /\w{5,}/);
    const after = selectionToPageRects(root).get(0)?.[0];
    const diff = before && after ? Math.max(...before.map((v, i) => Math.abs(v - (after[i] ?? 0)))) : 99;
    r.rotation = { landscape: box.width > box.height, before, after, maxDiffPt: Math.round(diff * 10) / 10 };
    checks.push(box.width > box.height && diff < 2);
    window.getSelection()?.removeAllRanges();
    key("ArrowLeft", { ctrlKey: true, altKey: true });
    await sleep(100);

    // Fichier chiffré AES-256 à côté du fichier de test : mot de passe demandé, puis droits lus.
    const encrypted = path.replace(/[^\\/]+$/,"09-chiffre-aes256.pdf");
    let kind = "aucune erreur";
    try {
      const d = await engine.open(encrypted);
      engine.close(d.id);
    } catch (e) {
      kind = isOpenError(e) ? e.kind : String(e);
    }
    let wrong = "aucune erreur";
    try {
      const d = await engine.open(encrypted, "mauvais");
      engine.close(d.id);
    } catch (e) {
      wrong = isOpenError(e) ? e.kind : String(e);
    }
    const enc = await actions.openPath(encrypted, "test1234");
    r.encrypted = { withoutPassword: kind, wrongPassword: wrong, opened: !!enc, permissions: enc?.permissions };
    checks.push(kind === "password_required" && wrong === "wrong_password" && !!enc && enc.permissions.copy === false && enc.permissions.print === true);
    r.banner = document.querySelector('[role="document"]')?.closest(".flex-col")?.parentElement?.textContent?.includes("désactivé") ?? false;
  } catch (e) {
    r.error = String(e);
    checks.push(false);
  }
  r.ok = checks.every(Boolean);
  r.checks = checks;
  return r;
}

/** M2, lot « annotations » : nom d'auteur, souligné, note, dessin, changement de couleur, gomme,
 *  panneau Commentaires, puis enregistrement et relecture. */
async function runAnnotations(actions: AppActions, doc: DocInfo, path: string, pauseMs = 0): Promise<{ report: Record<string, unknown>; doc: DocInfo | null }> {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  let reopened: DocInfo | null = null;
  try {
    await actions.setAuthor("Testeur E2E");
    const a = await waitFor(() => actions.doc());
    const before = (await a.annots(0)).length;
    r.before = before;

    // Souligné d'un mot sélectionné.
    const root = await waitFor(() => document.querySelector<HTMLElement>('[role="document"]'));
    const page0 = await waitFor(() => root.querySelector<HTMLElement>('[data-page-index="0"]'));
    await waitFor(() => page0.querySelector(".pdf-text-layer"));
    if (!selectWord(page0, /\w{6,}/)) throw new Error("aucun mot à souligner");
    checks.underline = (await a.markupSelection("underline")) === 1;
    let list = await a.annots(0);
    const ul = list.find((x) => x.kind === "underline");
    checks.author = ul?.author === "Testeur E2E";

    // Note et dessin.
    const noteId = await a.createNote(0, 420, 120, "Note du scénario");
    const inkId = await a.createInk(0, [[[100, 520], [180, 560], [260, 520], [340, 560]]]);
    list = await a.annots(0);
    checks.note = !!list.find((x) => x.id === noteId && x.kind === "note" && x.contents === "Note du scénario");
    checks.ink = !!list.find((x) => x.id === inkId && x.kind === "ink" && x.strokes[0]?.length === 4);
    // L'éditeur de la note s'ouvre à sa création.
    checks.noteEditor = !!(await waitFor(() => document.querySelector('[role="dialog"][aria-label^="Note de"]'), 3000).catch(() => null));
    // Pause facultative pour une capture d'écran (variable PDFREADER_E2E_PAUSE côté outil).
    if (pauseMs) await sleep(pauseMs);
    (document.activeElement as HTMLElement | null)?.blur();

    // Changement de couleur du souligné, puis gomme sur le dessin.
    if (ul) checks.recolor = (await a.updateAnnot(0, ul.id, { color: [0, 120, 255] })) && (await a.annots(0)).find((x) => x.id === ul.id)?.color?.[2] === 255;
    if (inkId) checks.erase = (await a.deleteAnnot(0, inkId)) && !(await a.annots(0)).some((x) => x.id === inkId);

    // Gestes à la souris (événements synthétiques) : dessin, clic de sélection, Suppr.
    const gestures: Record<string, unknown> = {};
    key("d");
    const layer = await waitFor(() => page0.querySelector<HTMLElement>(".touch-none"));
    gestures.toolBar = !!document.querySelector('[role="toolbar"][aria-label="Dessin"]');
    const lr = layer.getBoundingClientRect();
    const at = (fx: number, fy: number) => ({ clientX: lr.left + lr.width * fx, clientY: lr.top + lr.height * fy, pointerId: 7, button: 0, bubbles: true, cancelable: true });
    const n0 = (await a.annots(0)).length;
    layer.dispatchEvent(new PointerEvent("pointerdown", at(0.2, 0.85)));
    for (let i = 1; i <= 10; i++) layer.dispatchEvent(new PointerEvent("pointermove", at(0.2 + i * 0.03, 0.85)));
    layer.dispatchEvent(new PointerEvent("pointerup", at(0.5, 0.85)));
    await waitFor(() => (actions.doc() && document.querySelectorAll("[data-page-index='0']").length ? true : null));
    let drawn: Annot | undefined;
    for (let i = 0; i < 40 && !drawn; i++) {
      await sleep(100);
      drawn = (await a.annots(0)).find((x) => x.kind === "ink" && x.id !== inkId);
    }
    gestures.drawn = !!drawn && (await a.annots(0)).length === n0 + 1;
    key("v");
    // La couche de texte, absente pendant le dessin, revient un peu après l'outil de sélection : le
    // clic simulé lui est destiné (un vrai clic tomberait sur la page).
    await waitFor(() => (page0.querySelector(".touch-none") ? null : page0.querySelector(".pdf-text-layer")));
    const press = () => {
      const pr = page0.getBoundingClientRect();
      const target = page0.querySelector(".pdf-text-layer");
      target?.dispatchEvent(new MouseEvent("click", { clientX: pr.left + pr.width * 0.35, clientY: pr.top + pr.height * 0.85, bubbles: true }));
      const s = window.getSelection();
      return { layer: !!target, attached: page0.isConnected, same: page0 === document.querySelector('[data-page-index="0"]'), hidden: !!page0.closest("[hidden]"), selection: s && !s.isCollapsed ? s.toString().slice(0, 40) : "", pressed: document.querySelector('[role="toolbar"] [aria-pressed="true"], [role="toolbar"] [aria-checked="true"]')?.getAttribute("aria-label"), at: [pr.left, pr.top, pr.width, pr.height].map(Math.round), layerAtDraw: [lr.left, lr.top, lr.width, lr.height].map(Math.round), stroke: [drawn?.strokes[0]?.[0], drawn?.strokes[0]?.at(-1)], size: doc.pages[0] };
    };
    const how = press();
    gestures.selected = !!(await waitFor(() => document.querySelector("[data-selected-annot]"), 3000).catch(() => null));
    // Échec : de quoi en comprendre la cause, et si un second clic aurait réussi.
    if (!gestures.selected) {
      r.click = { first: how, second: press() };
      (r.click as Record<string, unknown>).secondWorks = !!(await waitFor(() => document.querySelector("[data-selected-annot]"), 1500).catch(() => null));
    }
    gestures.selectedBar = !!document.querySelector('[role="toolbar"][aria-label="Sélection : Dessin"]');
    if (pauseMs) await sleep(pauseMs);
    key("Delete");
    let gone = false;
    for (let i = 0; i < 30 && !gone; i++) {
      await sleep(100);
      gone = (await a.annots(0)).length === n0;
    }
    gestures.deletedWithKey = gone;
    r.gestures = gestures;
    checks.gestures = Object.values(gestures).every(Boolean);

    // Panneau Commentaires : les commentaires de la page y figurent.
    a.openPanel("comments");
    await waitFor(() => (document.querySelectorAll("[data-comment]").length >= before + 2 ? true : null), 8000);
    r.panelItems = document.querySelectorAll("[data-comment]").length;
    checks.panel = true;
    a.openPanel(null);

    // Enregistrement, fermeture, réouverture.
    const id = doc.id;
    checks.saved = await actions.save(id);
    await actions.closeDoc(id);
    await sleep(200);
    reopened = await actions.openPath(path);
    if (!reopened) throw new Error("réouverture impossible");
    const b = await waitFor(() => (actions.activeId() === reopened?.id ? actions.doc() : null));
    const after = await b.annots(0);
    r.after = after.map((x) => `${x.kind}:${x.author}:${x.contents}`);
    checks.persisted =
      after.length === before + 2 &&
      after.some((x) => x.kind === "note" && x.contents === "Note du scénario" && x.author === "Testeur E2E") &&
      after.some((x) => x.kind === "underline" && x.color?.[2] === 255);
  } catch (e) {
    r.error = String(e);
    checks.error = false;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 10;
  return { report: r, doc: reopened };
}

/** Focus de la fenêtre pendant le scénario (rapport) : quand une autre fenêtre le prend, les champs ne
 *  reçoivent plus leurs événements de focus. */
function watchFocus(): string[] {
  const log = [document.hasFocus() ? "présent" : "absent"];
  const t0 = performance.now();
  const note = (what: string) => () => void (log.length < 60 && log.push(`${what} à ${Math.round((performance.now() - t0) / 1000)} s`));
  window.addEventListener("blur", note("perdu"));
  window.addEventListener("focus", note("repris"));
  return log;
}

/** Quitte un champ, qui valide alors sa valeur. Si une autre fenêtre a pris le focus pendant le
 *  scénario, le navigateur n'envoie pas l'événement : il est envoyé ici. */
function leave(el: HTMLElement) {
  const told = document.hasFocus() && document.activeElement === el;
  el.blur();
  if (!told) el.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
}

function setNativeValue(el: HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement, value: string) {
  const proto = el instanceof HTMLSelectElement ? HTMLSelectElement.prototype : el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
  Object.getOwnPropertyDescriptor(proto, "value")!.set!.call(el, value);
  el.dispatchEvent(new Event(el instanceof HTMLSelectElement ? "change" : "input", { bubbles: true }));
}

async function until<T>(f: () => Promise<T | null | undefined | false>, ms = 6000): Promise<T | null> {
  const t0 = performance.now();
  while (performance.now() - t0 < ms) {
    const v = await f();
    if (v) return v;
    await sleep(100);
  }
  return null;
}

/** M2, lot « formulaires et signature » : champs AcroForm remplis par les vrais contrôles de la
 *  page, texte libre, coche, signature mémorisée puis posée ; enregistrement et relecture. */
async function runFill(actions: AppActions, formPath: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  try {
    const doc = await actions.openPath(formPath);
    if (!doc) throw new Error("formulaire introuvable : " + formPath);
    const a = await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    checks.banner = !!(await waitFor(() => (document.body.textContent?.includes("contient un formulaire") ? true : null), 4000).catch(() => null));
    const fields = await a.fields(0);
    r.fields = fields.map((f) => `${f.name}:${f.kind}`);
    checks.fieldsRead = fields.length >= 6;

    // Saisie par les contrôles HTML, comme au clavier et à la souris.
    const nom = await waitFor(() => document.querySelector<HTMLInputElement>('input[aria-label="Nom"]'));
    nom.focus();
    setNativeValue(nom, "Élodie Martin");
    // Entrée valide le champ (la perte du focus aussi, mais elle n'arrive pas si la fenêtre de
    // test n'a pas le focus de Windows).
    nom.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    leave(nom);
    const accept = await waitFor(() => document.querySelector<HTMLInputElement>('input[type="checkbox"][aria-label="J\'accepte"]'));
    // Chaque saisie est attendue avant la suivante, comme le ferait un utilisateur.
    const fieldIs = (test: (f: Awaited<ReturnType<typeof a.fields>>) => boolean) => until(async () => test(await a.fields(0)) || null, 3000);
    accept.click();
    await fieldIs((f) => !!f.find((x) => x.name === "accepte")?.checked);
    const radio = await waitFor(() => document.querySelector<HTMLInputElement>('input[type="radio"][aria-label="Formule : annuelle"]'));
    radio.click();
    await fieldIs((f) => !!f.filter((x) => x.name === "formule")[1]?.checked);
    const pays = await waitFor(() => document.querySelector<HTMLSelectElement>('select[aria-label="Pays"]'));
    setNativeValue(pays, "2");
    const filled = await until(async () => {
      const f = await a.fields(0);
      const by = (n: string) => f.filter((x) => x.name === n);
      const ok = by("nom")[0]?.value === "Élodie Martin" && by("accepte")[0]?.checked && by("formule")[1]?.checked && by("pays")[0]?.value === "Suisse";
      return ok ? f : null;
    });
    checks.formFilled = !!filled;
    if (!filled) r.fieldsNow = (await a.fields(0)).map((f) => `${f.name}=${f.value}/${f.checked}`);

    // Formulaire plat : texte, coche, signature mémorisée puis posée.
    const textId = await a.addText(0, 300, 560, "Fait à Lyon, le 9 novembre");
    const markId = await a.addMark(0, 300, 600);
    const c = document.createElement("canvas");
    c.width = 300;
    c.height = 90;
    const ctx = c.getContext("2d")!;
    ctx.lineWidth = 6;
    ctx.strokeStyle = "#16181c";
    ctx.beginPath();
    ctx.moveTo(20, 60);
    ctx.bezierCurveTo(80, 0, 140, 90, 280, 30);
    ctx.stroke();
    await a.saveSignature("signature", c.toDataURL("image/png"));
    const sigId = await a.placeSignature(0, 420, 650, "signature");
    const annots = await a.annots(0);
    r.stamps = annots.map((x) => `${x.kind}:${x.contents}`);
    checks.stamps = !!textId && !!markId && !!sigId && annots.some((x) => x.kind === "text") && annots.some((x) => x.kind === "mark") && annots.some((x) => x.kind === "signature");

    // Enregistrement, réouverture.
    checks.saved = await actions.save(doc.id);
    await actions.closeDoc(doc.id);
    await sleep(200);
    const again = await actions.openPath(formPath);
    if (!again) throw new Error("réouverture impossible");
    const b = await waitFor(() => (actions.activeId() === again.id ? actions.doc() : null));
    const f2 = await b.fields(0);
    const by = (n: string) => f2.filter((x) => x.name === n);
    const a2 = await b.annots(0);
    checks.persisted =
      by("nom")[0]?.value === "Élodie Martin" && !!by("accepte")[0]?.checked && !!by("formule")[1]?.checked && by("pays")[0]?.value === "Suisse" && a2.filter((x) => ["text", "mark", "signature"].includes(x.kind)).length === 3;
    r.after = { fields: f2.map((x) => `${x.name}=${x.value}/${x.checked}`), stamps: a2.map((x) => x.kind) };
    if (pauseMs) {
      // Captures : formulaire rempli, puis outil Signer et boîte de création de la signature.
      await sleep(pauseMs);
      key("s");
      await sleep(pauseMs);
      const edit = await waitFor(() => Array.from(document.querySelectorAll("button")).find((x) => x.textContent === "Modifier"), 3000).catch(() => null);
      edit?.click();
      await sleep(pauseMs);
      const sigDlg = await waitFor(() => Array.from(document.querySelectorAll('[role="dialog"]')).find((d) => d.textContent?.includes("Créer votre signature")), 3000).catch(() => null);
      Array.from(sigDlg?.querySelectorAll("button") ?? []).find((x) => x.textContent === "Annuler")?.click();
      await sleep(200);
      key("v");
    }
  } catch (e) {
    r.error = String(e);
    checks.error = false;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 6;
  return r;
}

const dirOf = (path: string) => path.replace(/[^\\/]+$/, "");

/** M2, lots « impression », « préférences » et « fichier » : plages de pages, boîte Imprimer,
 *  impression réelle vers « Microsoft Print to PDF », taille de l'interface, raccourcis à une
 *  touche, fichier modifié par un autre programme, copies de récupération. */
async function runSettings(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  try {
    // Plages de pages.
    const eq = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
    checks.ranges =
      eq(parseRange("1-3, 5, 8-", 10), [0, 1, 2, 4, 7, 8, 9]) &&
      eq(parseRange("3-1", 10), [2, 1, 0]) &&
      eq(parseRange(" 2 ; 2 ; -2", 10), [1, 0]) &&
      typeof parseRange("0", 10) === "string" &&
      typeof parseRange("12", 10) === "string" &&
      typeof parseRange("a", 10) === "string" &&
      typeof parseRange("", 10) === "string" &&
      eq(subset([0, 1, 2, 3, 4], "odd"), [0, 2, 4]) &&
      eq(subset([0, 1, 2, 3, 4], "even"), [1, 3]);

    // Boîte Imprimer (Ctrl+P) : imprimantes listées, aperçu, fermeture par Échap.
    const doc = await actions.openPath(dir + "01-texte-10p.pdf");
    if (!doc) throw new Error("document de test introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    key("p", { ctrlKey: true });
    const dlg = await waitFor(() => Array.from(document.querySelectorAll('[role="dialog"]')).find((d) => d.textContent?.includes("Imprimante")), 6000);
    await waitFor(() => (dlg.textContent?.includes("Aperçu : page 1") ? true : null), 6000);
    const printers = await engine.printers();
    r.printers = printers.map((x) => x.name);
    checks.printDialog = printers.length > 0 && !!dlg.textContent?.includes(printers[0]?.name ?? "§");
    if (pauseMs) await sleep(pauseMs);
    // Ctrl+K ne doit rien ouvrir par-dessus une boîte déjà ouverte.
    key("k", { ctrlKey: true });
    await sleep(200);
    checks.noStackedDialogs = !Array.from(document.querySelectorAll('[role="dialog"]')).some((d) => d.textContent?.includes("Affichage des pages"));
    Array.from(dlg.querySelectorAll("button")).find((x) => x.textContent === "Annuler")?.click();
    await sleep(300);
    checks.printDialogClosed = !Array.from(document.querySelectorAll('[role="dialog"]')).some((d) => d.textContent?.includes("Imprimante"));

    // Impression réelle (pages 1 et 3), relue pour compter les pages.
    const pdfPrinter = printers.find((x) => x.name === "Microsoft Print to PDF");
    if (pdfPrinter) {
      const out = dir + "impression-e2e.pdf";
      let events = 0;
      const off = await engine.onPrintProgress(() => events++);
      const sent = await engine.print(doc.id, {
        printer: pdfPrinter.name,
        pages: [0, 2],
        scale: "fit",
        customScale: 100,
        orientation: "auto",
        duplex: "none",
        copies: 1,
        comments: true,
        outputFile: out,
      });
      off();
      let printedPages = 0;
      const t0 = performance.now();
      while (performance.now() - t0 < 20000 && !printedPages) {
        await sleep(400);
        try {
          const d = await engine.open(out);
          printedPages = d.pageCount;
          engine.close(d.id);
        } catch {
          // le spouleur n'a pas encore fini d'écrire le fichier
        }
      }
      r.print = { sent, events, printedPages };
      checks.print = sent === 2 && events === 2 && printedPages === 2;
    } else {
      r.print = "imprimante « Microsoft Print to PDF » absente : vérification sautée";
    }

    // Zone de texte et légende (page 2).
    {
      const cur = await waitFor(() => actions.doc());
      const tb = await cur.addTextBox(1, [300, 60, 150, 20], "Merci de relire ce paragraphe avant vendredi.", null);
      const co = await cur.addTextBox(1, [380, 700, 140, 20], "Signature ici", [200, 780]);
      const list = await cur.annots(1);
      r.textBoxes = list.filter((x) => x.kind === "textbox" || x.kind === "callout").map((x) => `${x.kind}:${x.contents}`);
      checks.textBoxes = !!tb && !!co && list.some((x) => x.id === tb && x.kind === "textbox") && list.some((x) => x.id === co && x.kind === "callout" && x.anchor?.[0] === 200);
    }

    // Sélection du texte au clavier puis surlignage avec la touche U.
    {
      const cur = await waitFor(() => actions.doc());
      cur.openPanel(null);
      window.getSelection()?.removeAllRanges();
      const root = document.querySelector<HTMLElement>('[role="document"]');
      root?.scrollTo({ top: 0 });
      await waitFor(() => root?.querySelector('[data-page-index="0"] .pdf-text-layer'), 5000);
      root?.focus();
      for (let i = 0; i < 5; i++) key("ArrowRight", { shiftKey: true });
      const chars = window.getSelection()?.toString().length ?? 0;
      key("ArrowRight", { ctrlKey: true, shiftKey: true });
      const words = window.getSelection()?.toString().length ?? 0;
      key("a", { ctrlKey: true });
      const all = window.getSelection()?.toString().length ?? 0;
      // Retour à quelques mots, puis U : l'outil Surligner s'applique au texte sélectionné.
      window.getSelection()?.removeAllRanges();
      const steps3: string[] = [];
      for (let i = 0; i < 3; i++) {
        key("ArrowRight", { ctrlKey: true, shiftKey: true });
        steps3.push(window.getSelection()?.toString() ?? "");
      }
      r.wordSteps = steps3;
      const before = (await cur.annots(0)).filter((x) => x.kind === "highlight").length;
      const selBeforeU = window.getSelection()?.toString() ?? "";
      key("u");
      await sleep(100);
      const toolBarAfterU = !!document.querySelector('[role="toolbar"][aria-label="Surligner"]');
      const after = await until(async () => {
        const n = (await cur.annots(0)).filter((x) => x.kind === "highlight").length;
        return n > before ? n : null;
      }, 4000);
      key("v");
      r.keyboardSelection = { chars, words, all, selBeforeU, toolBarAfterU, highlightsBefore: before, highlightsAfter: after };
      const ws = r.wordSteps as string[];
      checks.keyboardSelection = chars === 5 && words > chars && all > 300 && !!after && ws.length === 3 && (ws[0] ?? "") !== "" && (ws[1] ?? "").length > (ws[0] ?? "").length && (ws[2] ?? "").length > (ws[1] ?? "").length;
    }

    // À propos : version, composants tiers.
    {
      const btn = document.querySelector<HTMLElement>('button[aria-label="À propos de PDFReader"]');
      btn?.click();
      const dlg = await waitFor(() => Array.from(document.querySelectorAll('[role="dialog"]')).find((d) => d.textContent?.includes("moteur PDFium")), 5000);
      const tab = Array.from(dlg.querySelectorAll('[role="tab"]')).find((x) => x.textContent === "Composants tiers") as HTMLElement | undefined;
      tab?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, pointerType: "mouse", button: 0 }));
      tab?.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, pointerType: "mouse", button: 0 }));
      tab?.click();
      const rows = await until(async () => {
        const n = dlg.querySelectorAll("tbody tr").length;
        return n > 100 ? n : null;
      }, 5000);
      r.about = { version: dlg.textContent?.match(/Version ([\d.]+)/)?.[1], thirdParty: rows };
      checks.about = !!rows && !!dlg.textContent?.includes("PDFium");
      if (pauseMs) await sleep(pauseMs);
      Array.from(dlg.querySelectorAll("button")).find((x) => x.textContent === "Fermer")?.click();
      await sleep(200);
    }

    // Préférences (Ctrl+K) : catégories, taille de l'interface, raccourcis à une touche.
    key("k", { ctrlKey: true });
    const pd = await waitFor(() => Array.from(document.querySelectorAll('[role="dialog"]')).find((d) => d.textContent?.includes("Affichage des pages")), 4000);
    const tab = Array.from(pd.querySelectorAll('[role="tab"]')).find((t) => t.textContent === "Accessibilité") as HTMLElement | undefined;
    tab?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, pointerType: "mouse", button: 0 }));
    tab?.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, pointerType: "mouse", button: 0 }));
    tab?.click();
    checks.prefsDialog = !!(await waitFor(() => (pd.textContent?.includes("Taille de l'interface") ? true : null), 3000).catch(() => null));
    if (pauseMs) await sleep(pauseMs);
    Array.from(pd.querySelectorAll("button")).find((x) => x.textContent === "Fermer")?.click();
    await sleep(200);
    actions.setPref("uiScale", 125);
    await sleep(100);
    const scaled = document.documentElement.style.fontSize;
    actions.setPref("uiScale", 100);
    checks.uiScale = scaled === "125%";
    actions.setPref("singleKeys", false);
    await sleep(50);
    key("d");
    await sleep(150);
    const inkBarOff = !!document.querySelector('[role="toolbar"][aria-label="Dessin"]');
    actions.setPref("singleKeys", true);
    await sleep(50);
    key("d");
    await sleep(150);
    const inkBarOn = !!document.querySelector('[role="toolbar"][aria-label="Dessin"]');
    key("v");
    r.singleKeys = { whenOff: inkBarOff, whenOn: inkBarOn };
    checks.singleKeys = !inkBarOff && inkBarOn;

    // Fichier modifié par un autre programme : A est remplacé sur le disque par une copie de B.
    const aPath = dir + "ext-a.pdf";
    const a = await actions.openPath(aPath);
    const b = await actions.openPath(dir + "ext-b.pdf");
    if (!a || !b) throw new Error("fichiers ext-a / ext-b absents");
    await sleep(300);
    const replaced = await actions.save(b.id, aPath);
    await actions.closeDoc(b.id);
    await actions.openPath(aPath);
    await actions.checkExternal();
    const banner = await waitFor(() => (document.body.textContent?.includes("modifié par un autre programme") ? true : null), 6000).catch(() => null);
    const reloaded = await actions.reload(a.id);
    // Le document relu (le formulaire de B) remplace l'affichage : on attend ses champs.
    const fields = (await until(async () => {
      const f = await actions.doc()?.fields(0);
      return f && f.length ? f : null;
    })) ?? [];
    await sleep(300);
    const bannerGone = !document.body.textContent?.includes("modifié par un autre programme");
    r.external = { replaced, banner: !!banner, reloaded, fieldsAfterReload: fields.length, bannerGone };
    checks.external = replaced && !!banner && reloaded && fields.length >= 6 && bannerGone;

    // Copie de récupération d'un document modifié, effacée à l'enregistrement.
    await actions.openPath(aPath);
    const cur = await waitFor(() => actions.doc());
    await cur.addMark(0, 300, 300);
    // L'état « modifié » arrive au rendu suivant.
    // D'autres documents modifiés peuvent passer avant : on attend la copie de celui-ci.
    let made = 0;
    const listed = !!(await until(async () => {
      made += await actions.snapshotNow();
      return (await engine.recoveryList()).some((x) => x.name === "ext-a.pdf") || null;
    }));
    await actions.save(a.id);
    const cleared = !(await engine.recoveryList()).some((x) => x.name === "ext-a.pdf");
    r.recovery = { made, listed, cleared };
    checks.recovery = made >= 1 && listed && cleared;
  } catch (e) {
    r.error = String(e);
    checks.error = false;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 13;
  return r;
}

/** M3, lot « lecture » : vue précédente / suivante, mode lecture, plein écran, propriétés du
 *  document, export et import des préférences. */
async function runM3Reading(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  try {
    const doc = await actions.openPath(dir + "01-texte-10p.pdf");
    if (!doc) throw new Error("document de test introuvable");
    const a = await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const pageIs = (n: number) => waitFor(() => (a.view().page === n ? true : null), 4000).catch(() => false);
    // Barre d'outils du document actif (les onglets cachés gardent la leur).
    const toolbarShown = () => Array.from(document.querySelectorAll(`[aria-label="Barre d'outils du document"]`)).some((el) => !el.closest("[hidden]"));
    await waitFor(() => document.querySelector(`[data-page-index="0"] img`), 6000).catch(() => null);
    await sleep(300);

    // Vue précédente / suivante : sauts inscrits, Alt+← et Alt+→.
    const trace: string[] = [];
    const note = (what: string) => trace.push(`${what}:${a.view().page}/${a.view().back}/${a.view().forward}`);
    note("début");
    a.jumpTo(1);
    await pageIs(1);
    note("j1");
    a.jumpTo(5);
    const at5 = await pageIs(5);
    note("j5");
    a.jumpTo(8);
    const at8 = await pageIs(8);
    note("j8");
    a.back();
    const back5 = await pageIs(5);
    note("b");
    key("ArrowLeft", { altKey: true });
    const back1 = await pageIs(1);
    note("b");
    key("ArrowRight", { altKey: true });
    const fwd5 = await pageIs(5);
    note("f");
    const v = a.view();
    r.history = { at5, at8, back5, back1, fwd5, back: v.back, forward: v.forward, trace };
    checks.history = at5 && at8 && back5 && back1 && fwd5 && v.forward === 1;

    // Mode lecture (Ctrl+H) : barres et onglets masqués, barre flottante ; Échap en sort.
    key("h", { ctrlKey: true });
    await waitFor(() => (actions.immersive() === "reading" ? true : null), 3000);
    await sleep(150);
    const toolbarHidden = !toolbarShown();
    const tabsHidden = !!document.querySelector('[role="tablist"]')?.closest("[hidden]");
    const bar = !!document.querySelector("[data-immersive-bar]");
    key("Escape");
    await sleep(150);
    const readingOff = actions.immersive() === null && toolbarShown();
    r.reading = { toolbarHidden, tabsHidden, bar, readingOff };
    checks.reading = toolbarHidden && tabsHidden && bar && readingOff;

    // Plein écran (Ctrl+L) : une page, ajustée ; un clic avance ; Échap rétablit le mode du document.
    const before = a.view();
    key("l", { ctrlKey: true });
    await waitFor(() => (a.view().layout === "single" ? true : null), 3000);
    const fsView = a.view();
    await sleep(300);
    document.querySelector<HTMLElement>('[role="document"]')?.click();
    const advanced = await pageIs(fsView.page + 1);
    key("Escape");
    await waitFor(() => (actions.immersive() === null ? true : null), 3000);
    await sleep(200);
    const after = a.view();
    r.fullscreen = { before, fsView, advanced, after };
    checks.fullscreen = fsView.zoomMode === "fit-page" && advanced && after.layout === before.layout && after.zoomMode === before.zoomMode && after.page === fsView.page + 1;

    // Propriétés du document (Ctrl+D).
    key("d", { ctrlKey: true });
    const props = await waitFor(() => document.querySelector("[data-properties]"), 6000);
    // Titre, auteur… sont dans des champs modifiables.
    const written = () => (props.textContent ?? "") + Array.from(props.querySelectorAll("input")).map((x) => ` ${x.value}`).join("");
    const desc = await waitFor(() => (written().includes("Corpus PDFReader") ? written() : null), 4000).catch(written);
    const fontsTab = Array.from(props.querySelectorAll('[role="tab"]')).find((x) => x.textContent === "Polices") as HTMLElement | undefined;
    fontsTab?.click();
    const fonts = await waitFor(() => props.querySelector('[aria-label="Polices"]')?.querySelectorAll("li").length || null, 3000).catch(() => 0);
    const p = await engine.properties(doc.id);
    r.properties = { author: p.author, producer: p.producer, version: p.version, fonts, pages: p.pageCount, descOk: desc.includes("Corpus PDFReader") && desc.includes("01-texte-10p.pdf") };
    checks.properties = desc.includes("Corpus PDFReader") && desc.includes("01-texte-10p.pdf") && fonts > 0 && p.pageCount === 10;
    const dlg = props.closest('[role="dialog"]');
    Array.from(dlg?.querySelectorAll("button") ?? []).find((x) => x.textContent === "Fermer")?.click();
    await sleep(200);
    checks.propertiesClosed = !document.querySelector("[data-properties]");

    // Préférences : export, changement, import (retour à la valeur exportée) ; fichier refusé.
    const file = (await engine.appInfo()).dataDir.replace(/[\\/]$/, "") + "\\prefs-export.json";
    actions.setPref("uiScale", 125);
    await sleep(100);
    const exported = await engine.exportPreferences(file);
    actions.setPref("uiScale", 150);
    await sleep(100);
    const imported = await engine.importPreferences(file);
    await actions.reloadPreferences();
    await sleep(100);
    const restored = actions.prefs().uiScale;
    let refused = "";
    try {
      await engine.importPreferences(path);
    } catch (e) {
      refused = String(e);
    }
    actions.setPref("uiScale", 100);
    r.prefs = { exported, imported, restored, refused };
    checks.prefs = (exported ?? 0) > 0 && (imported ?? 0) > 0 && restored === 125 && refused.includes("invalid_file");
  } catch (e) {
    r.error = String(e);
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 6;
  return r;
}

/** M3, lot « navigation » : pièces jointes, recherche avancée, lecture à voix haute, vue protégée. */
async function runM3Navigation(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const dataDir = (await engine.appInfo()).dataDir.replace(/[\\/]$/, "");
  try {
    // Pièces jointes : liste (nom piégé nettoyé), enregistrement, ouverture d'un PDF joint, refus des autres.
    const doc = await actions.openPath(dir + "12-pieces-jointes.pdf");
    if (!doc) throw new Error("12-pieces-jointes.pdf introuvable");
    const a = await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const railButton = await waitFor(() => Array.from(document.querySelectorAll("[aria-label]")).find((el) => el.getAttribute("aria-label")?.startsWith("Pièces jointes (3)") && !el.closest("[hidden]")), 4000).catch(() => null);
    a.openPanel("attachments");
    const items = await waitFor(() => {
      const ul = Array.from(document.querySelectorAll("[data-attachments]")).find((el) => !el.closest("[hidden]"));
      return ul && ul.querySelectorAll("li").length === 3 ? Array.from(ul.querySelectorAll("li")).map((li) => li.textContent ?? "") : null;
    }, 6000);
    const list = await engine.attachments(doc.id);
    const notes = list.find((x) => x.name === "notes.txt");
    const annexe = list.find((x) => x.name === "annexe.pdf");
    const danger = list.find((x) => x.name === "danger.exe");
    const saved = notes ? await engine.saveAttachment(doc.id, notes.index, notes.name, dataDir + "\\notes-copie.txt") : null;
    let refused = "";
    try {
      if (danger) await engine.attachmentPdfPath(doc.id, danger.index);
    } catch (e) {
      refused = String(e);
    }
    const pdfPath = annexe ? await engine.attachmentPdfPath(doc.id, annexe.index) : "";
    const opened = pdfPath ? await actions.openPath(pdfPath) : null;
    r.attachments = { items, rail: !!railButton, saved, refused, pdfPath: pdfPath.split(/[\\/]/).pop(), openedPages: opened?.pageCount };
    checks.attachments =
      !!railButton && items.some((x) => x.includes("danger.exe")) && saved === notes?.size && refused.includes("not_pdf") && !!opened && (opened?.pageCount ?? 0) > 0;
    if (opened) await actions.closeDoc(opened.id);

    // Recherche avancée : résultats avec extraits, saut à une page, commentaires, signets.
    const textDoc = await actions.openPath(dir + "01-texte-10p.pdf");
    if (!textDoc) throw new Error("01-texte-10p.pdf introuvable");
    const b = await waitFor(() => (actions.activeId() === textDoc.id ? actions.doc() : null));
    const panelOf = () => Array.from(document.querySelectorAll("[data-search-panel]")).find((el) => !el.closest("[hidden]")) ?? null;
    b.advancedSearch("contrat");
    const textHits = await waitFor(() => {
      const p = panelOf();
      const n = p?.querySelectorAll('[data-hit="text"]').length ?? 0;
      return n > 3 && !p?.textContent?.includes("Recherche…") ? n : null;
    }, 10000);
    const later = Array.from(panelOf()?.querySelectorAll<HTMLElement>('[data-hit="text"]') ?? []).find((el) => el.textContent?.startsWith("Page 4"));
    later?.click();
    const jumped = await waitFor(() => (b.view().page === 4 ? true : null), 4000).catch(() => false);
    const snippet = later?.querySelector("mark")?.textContent ?? "";
    const noteId = await b.createNote(1, 120, 120, "Remarque sur le zèbre bleu");
    await sleep(200);
    key("Escape");
    b.advancedSearch("zèbre");
    const commentHits = await waitFor(() => {
      const p = panelOf();
      const n = p?.querySelectorAll('[data-hit="comment"]').length ?? 0;
      return n >= 1 && !p?.textContent?.includes("Recherche…") ? n : null;
    }, 10000).catch(() => 0);
    const commentText = panelOf()?.querySelectorAll('[data-hit="text"]').length ?? -1;
    if (noteId) await b.deleteAnnot(1, noteId);
    // Mêmes règles hors du texte des pages (signets, commentaires).
    const m = matcher("partie", false, true);
    const mc = matcher("Partie", true, false);
    const matching = m("Partie A") && !m("Parties") && !mc("partie b") && mc("Partie B") && matcher("é", false, false)("É");
    r.search = { textHits, jumped, snippet, commentHits, commentText, matching };
    checks.search = textHits > 3 && jumped && snippet.toLowerCase() === "contrat" && commentHits >= 1 && commentText === 0 && matching;

    // Lecture à voix haute : démarrage, barre d'état, arrêt par Ctrl+Maj+E.
    b.readAloud(false);
    const bar = await waitFor(() => Array.from(document.querySelectorAll("[data-speech]")).find((el) => !el.closest("[hidden]")), 4000).catch(() => null);
    const speaking = await waitFor(() => (window.speechSynthesis.speaking ? true : null), 5000).catch(() => false);
    const voices = window.speechSynthesis.getVoices().length;
    key("e", { ctrlKey: true, shiftKey: true });
    await sleep(300);
    const stopped = b.reading() === null && !document.querySelector("[data-speech]") && !window.speechSynthesis.speaking;
    r.speech = { bar: !!bar, speaking, voices, stopped };
    checks.speech = !!bar && stopped && (speaking || voices === 0);

    // Vue protégée : fichier marqué « venu d'Internet ».
    const web = await actions.openPath(dir + "13-internet.pdf");
    if (!web) throw new Error("13-internet.pdf introuvable");
    const c = await waitFor(() => (actions.activeId() === web.id ? actions.doc() : null));
    const banner = await waitFor(() => Array.from(document.querySelectorAll("[data-protected-view]")).find((el) => !el.closest("[hidden]")), 4000).catch(() => null);
    const wasProtected = c.isProtected() && web.fromInternet;
    const toolsLocked = Array.from(document.querySelectorAll("[aria-label]")).some((el) => el.getAttribute("aria-label")?.startsWith("Vue protégée : activez") && !el.closest("[hidden]"));
    const enable = banner?.closest('[role="status"], [role="alert"], div')?.parentElement?.querySelector("button");
    const btn = Array.from(document.querySelectorAll("button")).find((x) => x.textContent === "Activer la modification" && !x.closest("[hidden]"));
    (btn ?? enable)?.click();
    await sleep(200);
    const unlocked = !c.isProtected() && !Array.from(document.querySelectorAll("[data-protected-view]")).some((el) => !el.closest("[hidden]"));
    r.protectedView = { banner: !!banner, wasProtected, toolsLocked, unlocked };
    checks.protectedView = !!banner && wasProtected && toolsLocked && unlocked;
    await actions.closeDoc(web.id);
  } catch (e) {
    r.error = String(e);
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 4;
  return r;
}

/** M3, lot « commentaires » : formes (à la souris et par les actions), tampon prédéfini,
 *  réponse et statut depuis le panneau Commentaires, persistance après enregistrement. */
async function runM3Comments(actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  try {
    const doc = await actions.openPath(dir + "03-courier-non-embarquee.pdf");
    if (!doc) throw new Error("03-courier-non-embarquee.pdf introuvable");
    let a = await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const page0 = await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>('[data-page-index="0"]')).find((el) => !el.closest("[hidden]") && el.querySelector("img")), 8000);
    const kinds = async () => (await a.annots(0)).map((x) => x.kind);
    const waitKind = (k: string, n: number) => until(async () => (await kinds()).filter((x) => x === k).length >= n || null, 5000);

    // Rectangle tracé à la souris (aperçu pendant le glisser), polygone par clics puis Entrée.
    a.setTool("shape");
    a.setShapeKind("square");
    const layer = await waitFor(() => page0.querySelector<HTMLElement>("[data-draw-layer]"), 4000);
    const lr = layer.getBoundingClientRect();
    const at = (fx: number, fy: number) => ({ clientX: lr.left + lr.width * fx, clientY: lr.top + lr.height * fy, pointerId: 9, button: 0, bubbles: true, cancelable: true });
    layer.dispatchEvent(new PointerEvent("pointerdown", at(0.15, 0.6)));
    for (let i = 1; i <= 6; i++) layer.dispatchEvent(new PointerEvent("pointermove", at(0.15 + i * 0.03, 0.6 + i * 0.02)));
    await sleep(50);
    const preview = !!page0.querySelector("[data-shape-preview] rect");
    layer.dispatchEvent(new PointerEvent("pointerup", at(0.33, 0.72)));
    const squareDrawn = !!(await waitKind("square", 1));
    a.setShapeKind("polygon");
    await sleep(100);
    const layer2 = await waitFor(() => page0.querySelector<HTMLElement>("[data-draw-layer]"), 4000);
    for (const [fx, fy] of [
      [0.5, 0.6],
      [0.7, 0.62],
      [0.62, 0.75],
    ] as const) {
      layer2.dispatchEvent(new PointerEvent("pointerdown", at(fx, fy)));
      layer2.dispatchEvent(new PointerEvent("pointerup", at(fx, fy)));
    }
    await sleep(50);
    key("Enter");
    const polygonDrawn = !!(await waitKind("polygon", 1));
    a.setTool("select");

    // Autres formes et tampon par les actions.
    await a.createShape(0, "circle", [[350, 100], [450, 160]], true);
    await a.createShape(0, "line", [[100, 200], [250, 200]], false);
    await a.createShape(0, "arrow", [[100, 240], [250, 260]], false);
    await a.createShape(0, "cloud", [[300, 200], [450, 200], [450, 280], [300, 280]], false);
    const stampId = await a.placeStamp(0, 300, 360, "draft", true);
    const list = await a.annots(0);
    const circle = list.find((x) => x.kind === "circle");
    const stamp = list.find((x) => x.id === stampId);
    r.shapes = { preview, squareDrawn, polygonDrawn, kinds: list.map((x) => x.kind), circleFill: circle?.fill, stamp: stamp?.contents };
    checks.shapes = preview && squareDrawn && polygonDrawn && ["circle", "line", "arrow", "cloud"].every((k) => list.some((x) => x.kind === k)) && !!circle?.fill;
    checks.stamp = !!stamp && stamp.kind === "stamp" && stamp.contents.startsWith("BROUILLON");

    // Réponse depuis le panneau, statut, coche.
    const noteId = await a.createNote(0, 520, 60, "Faut-il garder ce paragraphe ?");
    key("Escape");
    if (!noteId) throw new Error("note non créée");
    a.openPanel("comments");
    const item = await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>(`[data-comment="${noteId}"]`)).find((el) => !el.closest("[hidden]")), 6000);
    item.querySelector<HTMLElement>("button[aria-current], button")?.click();
    const replyBtn = await waitFor(() => Array.from(item.querySelectorAll("button")).find((b) => b.textContent === "Répondre"), 3000);
    replyBtn.click();
    const box = await waitFor(() => item.querySelector<HTMLTextAreaElement>('textarea[aria-label="Votre réponse"]'), 3000);
    setNativeValue(box, "Oui, on le garde.");
    await sleep(50);
    Array.from(item.querySelectorAll("button")).find((b) => b.textContent === "Enregistrer")?.click();
    const replyShown = !!(await waitFor(() => item.querySelector("[data-reply]"), 4000).catch(() => null));
    if (!replyShown) {
      r.replyDebug = {
        textareaLeft: !!item.querySelector("textarea"),
        value: item.querySelector("textarea")?.value,
        buttons: Array.from(item.querySelectorAll("button")).map((b) => b.textContent),
        toasts: Array.from(document.querySelectorAll('[role="alert"], [role="status"], [role="log"]')).map((x) => x.textContent).join(" | ").slice(0, 400),
        direct: await a.reply(0, noteId, "réponse directe"),
      };
    }
    await a.setStatus(0, noteId, "accepted");
    const statusShown = !!(await waitFor(() => item.querySelector('[data-status="accepted"]'), 3000).catch(() => null));
    item.querySelector<HTMLInputElement>('input[type="checkbox"]')?.click();
    const marked = !!(await until(async () => (await a.annots(0)).find((x) => x.id === noteId)?.marked || null, 3000));
    // La réponse ne se dessine pas et ne se sélectionne pas sur la page.
    r.thread = { replyShown, statusShown, marked };
    checks.thread = replyShown && statusShown && marked;

    // Enregistrement : tout est relu à l'identique.
    const saved = await actions.save(doc.id);
    a = await waitFor(() => actions.doc());
    const after = await until(async () => {
      const l = await a.annots(0);
      return l.length ? l : null;
    }, 5000);
    const note = after?.find((x) => x.id === noteId);
    const reply = after?.find((x) => x.replyTo === noteId);
    r.saved = { saved, status: note?.status, marked: note?.marked, reply: reply?.contents, count: after?.length };
    checks.persisted = saved && note?.status === "accepted" && !!note?.marked && reply?.contents === "Oui, on le garde.";

    // Supprimer le commentaire emporte sa réponse.
    await a.deleteAnnot(0, noteId);
    const left = await a.annots(0);
    checks.cascade = !left.some((x) => x.id === noteId || x.replyTo === noteId);
    await actions.save(doc.id);
  } catch (e) {
    r.error = String(e);
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 5;
  return r;
}

/** M3, lot « signets » : créer, renommer, réordonner, imbriquer, supprimer des signets, les
 *  enregistrer dans le fichier ; document chiffré non modifiable ; barre d'outils personnalisée. */
async function runM3Bookmarks(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  try {
    const doc = await actions.openPath(dir + "07-tailles-mixtes-rotation.pdf");
    if (!doc) throw new Error("07-tailles-mixtes-rotation.pdf introuvable");
    const a = await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    await waitFor(() => Array.from(document.querySelectorAll('[data-page-index="0"] img')).find((el) => !el.closest("[hidden]")), 8000);
    a.openPanel("bookmarks");
    const panel = await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>("[data-bookmarks-panel]")).find((el) => !el.closest("[hidden]")), 6000);
    const addBtn = () => Array.from(panel.querySelectorAll<HTMLElement>('button[aria-label="Ajouter un signet ici"], button')).find((b) => b.getAttribute("aria-label") === "Ajouter un signet ici" || b.textContent === "Ajouter un signet ici");
    const titles = () => Array.from(panel.querySelectorAll('[role="row"]')).map((x) => x.textContent?.replace(/\d+$/, "").trim());
    /** Ajoute un signet à la page `p` (vue actuelle) et le nomme. */
    const addNamed = async (p: number, name: string) => {
      a.jumpTo(p);
      await waitFor(() => (a.view().page === p ? true : null), 4000);
      await sleep(150);
      (await waitFor(addBtn, 3000)).click();
      const input = await waitFor(() => panel.querySelector<HTMLInputElement>('input[type="text"], form input'), 3000);
      setNativeValue(input, name);
      await sleep(50);
      input.closest("form")?.requestSubmit();
      await waitFor(() => (titles().includes(name) ? true : null), 3000);
    };
    await addNamed(3, "Chapitre trois");
    await addNamed(1, "Début");
    // « Début » a été ajouté après « Chapitre trois » (sélectionné) : on le remonte.
    const order1 = titles();
    Array.from(panel.querySelectorAll<HTMLElement>("button")).find((b) => b.getAttribute("aria-label") === "Monter")?.click();
    await sleep(150);
    const order2 = titles();
    // « Annexe » après « Chapitre trois », puis imbriquée sous lui.
    Array.from(panel.querySelectorAll<HTMLElement>('[role="row"]')).find((x) => x.textContent?.startsWith("Chapitre trois"))?.click();
    await sleep(150);
    await addNamed(5, "Annexe");
    Array.from(panel.querySelectorAll<HTMLElement>("button")).find((b) => b.getAttribute("aria-label") === "Mettre sous le signet précédent")?.click();
    await sleep(200);
    const pending = await engine.bookmarks(doc.id);
    r.editing = { order1, order2, pending: pending.map((b) => `${b.title}[${b.children.map((c) => c.title).join(",")}]`) };
    checks.editing =
      order1.join("|") === "Chapitre trois|Début" &&
      order2.join("|") === "Début|Chapitre trois" &&
      pending.length === 2 &&
      pending[1]?.title === "Chapitre trois" &&
      pending[1]?.children[0]?.title === "Annexe";

    // Enregistrement : relu depuis le fichier, pages justes.
    const saved = await actions.save(doc.id);
    const fromFile = await engine.bookmarks(doc.id);
    const pageOf = (b: { action: { kind: string; page?: number } } | undefined) => (b && b.action.kind === "goto" ? (b.action as { page: number }).page : -1);
    r.saved = { saved, titles: fromFile.map((b) => b.title), pages: [pageOf(fromFile[0]), pageOf(fromFile[1]), pageOf(fromFile[1]?.children[0])] };
    checks.saved = saved && fromFile.map((b) => b.title).join("|") === "Début|Chapitre trois" && pageOf(fromFile[0]) === 0 && pageOf(fromFile[1]) === 2 && pageOf(fromFile[1]?.children[0]) === 4;

    // Après relecture : clic sur un signet = navigation ; Suppr retire le signet sélectionné.
    a.openPanel("bookmarks");
    const panel2 = await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>("[data-bookmarks-panel]")).find((el) => !el.closest("[hidden]") && el.querySelector('[role="row"]')), 6000);
    const row = Array.from(panel2.querySelectorAll<HTMLElement>('[role="row"]')).find((x) => x.textContent?.startsWith("Chapitre trois"));
    a.jumpTo(1);
    await sleep(150);
    row?.click();
    const navigated = await waitFor(() => (a.view().page === 3 ? true : null), 4000).catch(() => false);
    const first = Array.from(panel2.querySelectorAll<HTMLElement>('[role="row"]')).find((x) => x.textContent?.startsWith("Début"));
    first?.click();
    await sleep(150);
    first?.dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true, cancelable: true }));
    await sleep(200);
    const afterDelete = (await engine.bookmarks(doc.id)).map((b) => b.title);
    r.navigation = { navigated, afterDelete };
    checks.navigation = navigated && afterDelete.join("|") === "Chapitre trois";
    await actions.save(doc.id);

    // Document chiffré : signets non modifiables.
    const enc = await actions.openPath(dir + "09-chiffre-aes256.pdf", "test1234");
    checks.encrypted = !!enc && enc.bookmarksEditable === false && doc.bookmarksEditable === true;
    if (enc) await actions.closeDoc(enc.id);

    // Barre d'outils : outils masqués puis réaffichés ; menu de personnalisation présent.
    await actions.openPath(dir + "07-tailles-mixtes-rotation.pdf");
    await waitFor(() => (actions.activeId() === doc.id ? true : null), 3000).catch(() => null);
    const toolShown = (label: string) => Array.from(document.querySelectorAll("[aria-label]")).some((el) => el.getAttribute("aria-label") === label && !el.closest("[hidden]"));
    actions.setPref("hiddenTools", ["strikeout", "callout"]);
    await sleep(200);
    const hidden = !toolShown("Barrer du texte") && !toolShown("Légende (cliquez sur le point à désigner)") && toolShown("Souligner du texte");
    actions.setPref("hiddenTools", []);
    await sleep(200);
    const back = toolShown("Barrer du texte");
    const menu = toolShown("Personnaliser la barre d'outils");
    r.toolbar = { hidden, back, menu };
    checks.toolbar = hidden && back && menu;
  } catch (e) {
    r.error = String(e);
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 5;
  return r;
}

/** M3, lot « formulaires » : calculs en chaîne déclenchés par la saisie dans l'interface,
 *  refus d'une valeur hors plage (message, valeur rétablie), champs calculés en lecture seule,
 *  préférence qui coupe les calculs. */
async function runM3FormCalc(actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  try {
    const doc = await actions.openPath(dir + "13-formulaire-calculs.pdf");
    if (!doc) throw new Error("13-formulaire-calculs.pdf introuvable");
    const a = await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const input = (label: string) => waitFor(() => Array.from(document.querySelectorAll<HTMLInputElement>(`input[aria-label="${label}"]`)).find((el) => !el.closest("[hidden]")), 6000);
    const value = async (name: string) => (await a.fields(0)).find((f) => f.name === name)?.value ?? null;
    const typeIn = async (label: string, v: string) => {
      const el = await input(label);
      el.focus();
      setNativeValue(el, v);
      el.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
      leave(el);
    };
    const waitValue = (name: string, v: string) => until(async () => ((await value(name)) === v ? true : null), 6000);

    await typeIn("Quantité", "3");
    await waitValue("qte", "3");
    await typeIn("Prix unitaire", "12,5");
    const chained = !!(await waitValue("ttc", "45"));
    const totals = { total: await value("total"), net: await value("net"), tva: await value("tva"), ttc: await value("ttc") };
    const totalInput = await input("Total");
    const readOnly = totalInput.readOnly || totalInput.disabled;
    // Le total affiché dans l'interface suit (champs relus).
    const shown = await waitFor(() => (Array.from(document.querySelectorAll<HTMLInputElement>('input[aria-label="Total TTC"]')).some((el) => el.value === "45") ? true : null), 4000).catch(() => false);
    r.chain = { chained, totals, readOnly, shown };
    checks.chain = chained && totals.total === "37.5" && totals.tva === "7.5" && readOnly && shown;

    // Hors plage : message et valeur rétablie.
    await typeIn("Quantité", "150");
    const toast = await waitFor(() => (document.body.textContent?.includes("comprise entre 0 et 100") ? true : null), 4000).catch(() => false);
    const restored = !!(await waitValue("qte", "3"));
    r.rejected = { toast, restored };
    checks.rejected = toast && restored;

    // Préférence coupée : plus de calcul ; rétablie : le calcul reprend.
    actions.setPref("formScripts", false);
    await sleep(100);
    await typeIn("Remise", "5");
    await waitValue("remise", "5");
    await sleep(300);
    const netOff = await value("net");
    actions.setPref("formScripts", true);
    await sleep(100);
    await typeIn("Remise", "6");
    const recalculated = !!(await waitValue("net", "31.5"));
    r.pref = { netOff, recalculated };
    checks.pref = netOff === "37.5" && recalculated;
    await actions.save(doc.id);
  } catch (e) {
    r.error = String(e);
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 3;
  return r;
}

/** Scénarios en deux lancements : « crash » modifie un document, fait sa copie de récupération et
 *  quitte sans rien nettoyer ; « recover » vérifie qu'au lancement suivant la copie est proposée,
 *  rouverte avec la modification, puis effacée à l'enregistrement. */
/** M3, lot « moteur séparé » : le moteur PDF tourne dans un processus à part. Plantage provoqué
 *  pendant une demande sur un document : moteur relancé, documents rouverts sous le même numéro
 *  (celui qui avait des modifications, depuis sa copie de récupération), tuiles de nouveau servies,
 *  message à l'écran. Deuxième plantage sur le même document : il est fermé. Blocage : le moteur
 *  est arrêté puis relancé. */
async function runM3Engine(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const events: EngineRestart[] = [];
  const off = await engine.onEngineRestarted((e) => events.push(e));
  const nextEvent = async (n: number, ms = 45000) => waitFor(() => (events.length >= n ? events[n - 1] : null), ms);
  const tileOk = async (doc: number, generation: number) => {
    const res = await fetch(engine.tileUrl(doc, generation, 0, 0, 0.5, 0, 0)).catch(() => null);
    return !!res && res.ok && (await res.blob()).size > 0;
  };
  try {
    const a = await actions.openPath(dir + "04-vectoriel-transparence.pdf");
    const b = await actions.openPath(dir + "07-tailles-mixtes-rotation.pdf");
    if (!a || !b) throw new Error("ouverture impossible");
    // Modification sur A, puis copie de récupération (comme le fait la minuterie).
    await engine.addNote(a.id, 0, 100, 100, "Avant le plantage", [255, 200, 0]);
    await engine.recoverySnapshot(a.id, a.path, a.fingerprint);
    const genA = a.generation;
    const genB = b.generation;

    // 1. Plantage pendant une demande sur B.
    void engine.e2eEngineFault("crash", b.id).catch(() => undefined);
    const e1 = await nextEvent(1);
    const ra = e1.docs.find((d) => d.id === a.id);
    const rb = e1.docs.find((d) => d.id === b.id);
    const notes = ra ? (await engine.annotations(a.id, 0)).annots.filter((x) => x.contents === "Avant le plantage").length : 0;
    const tiles = !!ra && !!rb && (await tileOk(a.id, ra.info.generation)) && (await tileOk(b.id, rb.info.generation));
    const shown = await waitFor(() => (document.body.textContent?.includes("Le moteur PDF s'est arrêté") ? true : null), 4000).catch(() => false);
    const state = actions.openDocs();
    // Messages à l'écran : celui de la relance, et aucune erreur venue des demandes interrompues.
    const toasts = document.querySelector('[aria-label="Notifications"]')?.textContent ?? "";
    r.crash = { reason: e1.reason, culprit: e1.culprit, a: ra?.from, b: rb?.from, notes, tiles, shown, toasts };
    checks.crash =
      e1.reason === "crash" &&
      e1.culprit === b.id &&
      ra?.from === "snapshot" &&
      rb?.from === "file" &&
      ra.info.generation > genA &&
      rb.info.generation > genB &&
      notes === 1 &&
      tiles &&
      shown &&
      !toasts.includes("engine_restarted") &&
      state.find((d) => d.id === a.id)?.dirty === true &&
      state.find((d) => d.id === b.id)?.dirty === false;

    // 2. Deuxième plantage sur B : B est fermé, A reste ouvert.
    void engine.e2eEngineFault("crash", b.id).catch(() => undefined);
    const e2 = await nextEvent(2);
    const stillA = e2.docs.some((d) => d.id === a.id);
    const tabGone = await waitFor(() => (actions.openDocs().some((d) => d.id === b.id) ? null : true), 4000).catch(() => false);
    r.second = { closed: e2.closed, stillA, tabGone };
    checks.second = e2.closed.includes(b.id) && stillA && tabGone;

    // 3. Blocage pendant une demande sur A : arrêté par la surveillance, puis relancé.
    const t0 = performance.now();
    void engine.e2eEngineFault("hang", a.id).catch(() => undefined);
    const e3 = await nextEvent(3);
    const ra3 = e3.docs.find((d) => d.id === a.id);
    const hangMs = Math.round(performance.now() - t0);
    const tileAfter = !!ra3 && (await tileOk(a.id, ra3.info.generation));
    r.hang = { reason: e3.reason, culprit: e3.culprit, hangMs, tileAfter };
    checks.hang = e3.reason === "hang" && e3.culprit === a.id && tileAfter;

    // Ménage : la copie de récupération de A ne sert plus.
    await engine.recoveryClear(a.path).catch(() => undefined);
    await actions.closeDoc(a.id);
  } catch (e) {
    r.error = String(e);
  }
  off();
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 3;
  return r;
}

/** Phase 2, « Organiser les pages » : vue en grille ouverte depuis la barre d'outils, pages choisies
 *  à la souris, supprimées (touche Suppr), pivotées, page blanche insérée, annuler / rétablir au
 *  clavier, enregistrement puis relecture du fichier ; extraction, découpage, combinaison ; document
 *  protégé : pas de copie sans protection. */
async function runPhase2Pages(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).find((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const button = (label: string) => visible<HTMLButtonElement>(`button[aria-label="${label}"]`);
  let step = "début";
  /** Vrai clic de souris (un clic « virtuel » vaut Entrée : il ouvrirait la page). */
  const mouseClick = (el: Element | undefined, opts: PointerEventInit = {}) => {
    if (!el) return;
    const r = el.getBoundingClientRect();
    const init: PointerEventInit = { bubbles: true, cancelable: true, composed: true, pointerType: "mouse", pointerId: 1, isPrimary: true, button: 0, buttons: 1, clientX: r.left + r.width / 2, clientY: r.top + r.height / 3, ...opts };
    el.dispatchEvent(new PointerEvent("pointerdown", init));
    el.dispatchEvent(new MouseEvent("mousedown", init));
    el.dispatchEvent(new PointerEvent("pointerup", { ...init, buttons: 0 }));
    el.dispatchEvent(new MouseEvent("mouseup", { ...init, buttons: 0 }));
    el.dispatchEvent(new MouseEvent("click", { ...init, buttons: 0, detail: 1 }));
  };
  try {
    // Copie fraîche du document de 10 pages (la combinaison d'un seul fichier en fait une copie).
    const work = dir + "pages-organiser.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const info = () => actions.openDocs().find((d) => d.id === doc.id);
    step = "bouton Organiser";
    (await waitFor(() => button("Organiser les pages"), 6000)).click();
    step = "grille";
    const grid = await waitFor(() => visible<HTMLElement>("[data-organize] [role='grid']"), 6000);
    const rows = () => Array.from(grid.querySelectorAll<HTMLElement>("[role='row']"));
    step = "10 vignettes";
    await waitFor(() => (rows().length === 10 ? true : null), 4000);
    const status = () => visible<HTMLElement>("[data-organize-status]")?.textContent ?? "";
    const keyOn = (el: Element, k: string, opts: KeyboardEventInit = {}) => el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...opts }));

    // Supprimer la page 2 : clic puis Suppr.
    mouseClick(rows()[1]);
    await waitFor(() => (status().includes("1 pages sélectionnées") || status().includes("1 page") ? true : null), 3000).catch(() => null);
    step = "suppression";
    keyOn(rows()[1] ?? grid, "Delete");
    await waitFor(() => (rows().length === 9 ? true : null), 6000);
    const afterDelete = { rows: rows().length, dirty: info()?.dirty };
    // Pivoter la première page à droite (bouton).
    mouseClick(rows()[0]);
    await sleep(100);
    const gen0 = info()?.generation ?? 0;
    step = "rotation";
    button("Pivoter à droite")?.click();
    await waitFor(() => ((info()?.generation ?? 0) > gen0 ? true : null), 6000);
    // Page blanche après la page choisie (menu Insérer).
    step = "page blanche";
    button("Insérer des pages")?.click();
    const blank = await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>("[role='menuitem']")).find((m) => m.textContent?.includes("Page blanche")), 3000);
    blank.click();
    await waitFor(() => (rows().length === 10 ? true : null), 6000);
    // Annuler (Ctrl+Z) puis rétablir (Ctrl+Y).
    step = "annuler";
    keyOn(grid, "z", { ctrlKey: true });
    await waitFor(() => (rows().length === 9 ? true : null), 6000);
    step = "rétablir";
    keyOn(grid, "y", { ctrlKey: true });
    await waitFor(() => (rows().length === 10 ? true : null), 6000);
    r.ui = { afterDelete, rowsEnd: rows().length, status: status() };
    checks.ui = afterDelete.rows === 9 && afterDelete.dirty === true && rows().length === 10;

    // Déplacement au clavier : la dernière page en tête (Alt+Début).
    step = "déplacement";
    mouseClick(rows()[9]);
    await sleep(100);
    const gen1 = info()?.generation ?? 0;
    keyOn(rows()[9] ?? grid, "Home", { altKey: true });
    await waitFor(() => ((info()?.generation ?? 0) > gen1 ? true : null), 6000);
    r.moveStatus = status();
    // Retour à la lecture (Échap), puis enregistrement et relecture du fichier.
    step = "retour lecture";
    // Échap vide d'abord la sélection (comportement de la grille), puis ferme la vue.
    keyOn(grid, "Escape");
    await sleep(150);
    if (visible("[data-organize]")) keyOn(grid, "Escape");
    await waitFor(() => (visible("[data-organize]") ? null : true), 4000);
    step = "enregistrement";
    const saved = await actions.save(doc.id);
    await actions.closeDoc(doc.id);
    await sleep(200);
    const back = await actions.openPath(work);
    if (!back) throw new Error("relecture impossible");
    const words = async (p: number) => (await engine.textLayer(back.id, p)).flat().map((w) => w.t).join("");
    const firstText = await words(0);
    const pages = back.pages;
    r.saved = { saved, pageCount: back.pageCount, first: firstText.slice(0, 40), sizes: pages.slice(0, 3) };
    // Ordre attendu : [10, 1 (pivotée), blanche, 3, 4, …, 9] — la 2 a disparu.
    const labels: string[] = [];
    for (let p = 0; p < back.pageCount; p++) {
      const t = (await words(p)).replace(/\s/g, "");
      labels.push(/—page(\d+)/.exec(t)?.[1] ?? "-");
    }
    r.labels = labels;
    const [w0, h0] = pages[1] ?? [0, 0];
    checks.saved = saved && back.pageCount === 10 && labels.join(",") === "10,1,-,3,4,5,6,7,8,9" && w0 > h0;

    // Extraire, diviser, combiner (fichiers écrits, document ouvert inchangé).
    step = "extraction";
    const ext = dir + "pages-extrait.pdf";
    await engine.extractPages(back.id, [0, 1], ext);
    const split = await engine.splitPages(back.id, 4, dir.replace(/[\\/]$/, ""));
    const comb = dir + "pages-combine.pdf";
    const combined = await engine.combine([ext, dir + "07-tailles-mixtes-rotation.pdf"], comb, { size: { kind: "a4" }, margin: 0 });
    const e = await engine.open(ext);
    const extCount = e.pageCount;
    engine.close(e.id);
    r.files = { extCount, split: split.map((f) => f.split(/[\\/]/).pop()), combined };
    checks.files = extCount === 2 && split.length === 3 && split[0]?.endsWith("pages-organiser - partie 1.pdf") === true && combined > 2;
    await actions.closeDoc(back.id);

    // Document protégé : réorganiser oui (il reste chiffré), mais pas de copie sans protection.
    step = "document protégé";
    const locked = await actions.openPath(dir + "09-chiffre-aes256.pdf", "test1234");
    if (!locked) throw new Error("document protégé non ouvert");
    const refused = await engine.extractPages(locked.id, [0], dir + "pages-fuite.pdf").then(() => "accepté", (err) => String(err));
    r.locked = { refused };
    checks.locked = refused.includes("encrypted");
    await actions.closeDoc(locked.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
    r.status = visible<HTMLElement>("[data-organize-status]")?.textContent ?? null;
    r.rowsNow = visible<HTMLElement>("[data-organize] [role='grid']")?.querySelectorAll("[role='row']").length ?? null;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 4;
  return r;
}

/** Phase 2, « Exporter en image » : boîte ouverte depuis la barre d'outils (pages, format,
 *  résolution) et depuis l'organisation (pages choisies) ; images écrites aux bonnes dimensions,
 *  renommées si le fichier existe ; refus si l'auteur interdit la copie (bouton désactivé). */
async function runPhase2Image(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).find((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const button = (label: string) => visible<HTMLButtonElement>(`button[aria-label="${label}"]`);
  let step = "début";
  try {
    const doc = await actions.openPath(dir + "07-tailles-mixtes-rotation.pdf");
    if (!doc) throw new Error("07 introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    step = "boîte depuis la barre";
    (await waitFor(() => button("Exporter en image"), 6000)).click();
    const dlg = await waitFor(() => visible<HTMLElement>("[data-export-image]"), 4000);
    const radios = Array.from(dlg.querySelectorAll("label")).map((l) => l.textContent ?? "");
    const fromBar = { radios: radios.filter((x) => x.startsWith("Page") || x.startsWith("Toutes")), hasFormat: !!dlg.textContent?.includes("Format"), hasDpi: !!dlg.textContent?.includes("Résolution") };
    Array.from(document.querySelectorAll<HTMLButtonElement>("[role='dialog'] button")).find((b) => b.textContent === "Annuler")?.click();
    await waitFor(() => (visible("[data-export-image]") ? null : true), 3000);
    step = "boîte depuis l'organisation";
    (await waitFor(() => button("Organiser les pages"), 3000)).click();
    const grid = await waitFor(() => visible<HTMLElement>("[data-organize] [role='grid']"), 6000);
    const row = grid.querySelectorAll<HTMLElement>("[role='row']")[1];
    if (row) {
      const b = row.getBoundingClientRect();
      const init: PointerEventInit = { bubbles: true, cancelable: true, pointerType: "mouse", pointerId: 1, isPrimary: true, button: 0, buttons: 1, clientX: b.left + b.width / 2, clientY: b.top + b.height / 3 };
      row.dispatchEvent(new PointerEvent("pointerdown", init));
      row.dispatchEvent(new PointerEvent("pointerup", { ...init, buttons: 0 }));
      row.dispatchEvent(new MouseEvent("click", { ...init, buttons: 0, detail: 1 }));
    }
    await sleep(150);
    (await waitFor(() => button("Exporter les pages choisies en image"), 3000)).click();
    const dlg2 = await waitFor(() => visible<HTMLElement>("[data-export-image]"), 4000);
    const chosenLabel = Array.from(dlg2.querySelectorAll("label")).map((l) => l.textContent ?? "").find((x) => x.startsWith("Pages choisies")) ?? null;
    Array.from(document.querySelectorAll<HTMLButtonElement>("[role='dialog'] button")).find((b) => b.textContent === "Annuler")?.click();
    await waitFor(() => (visible("[data-export-image]") ? null : true), 3000);
    grid.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    await sleep(150);
    if (visible("[data-organize]")) grid.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    r.dialog = { fromBar, chosenLabel };
    checks.dialog = fromBar.radios.length >= 3 && fromBar.hasFormat && fromBar.hasDpi && chosenLabel === "Pages choisies (2)";

    step = "fichiers";
    const png = await engine.exportImage(doc.id, 0, { format: "png", dpi: 72, quality: 85, annotations: true }, dir + "image-p1.png", false);
    const jpg1 = await engine.exportImage(doc.id, 1, { format: "jpeg", dpi: 150, quality: 80, annotations: true }, dir + "image-p2.jpg", true);
    const jpg2 = await engine.exportImage(doc.id, 1, { format: "jpeg", dpi: 150, quality: 80, annotations: true }, dir + "image-p2.jpg", true);
    const size = doc.pages[1] ?? [0, 0];
    r.files = { png: [png.width, png.height], jpg: [jpg1.width, jpg1.height, jpg1.bytes], second: jpg2.path.split(/[\\/]/).pop() };
    checks.files =
      Math.abs(png.width - Math.round(doc.pages[0]?.[0] ?? 0)) <= 1 &&
      Math.abs(jpg1.width - Math.round(((size[0] ?? 0) * 150) / 72)) <= 1 &&
      jpg2.path.endsWith("image-p2 (2).jpg") &&
      jpg1.bytes > 1000;
    await actions.closeDoc(doc.id);

    step = "copie interdite";
    const locked = await actions.openPath(dir + "09-chiffre-aes256.pdf", "test1234");
    if (!locked) throw new Error("document protégé non ouvert");
    await waitFor(() => (actions.activeId() === locked.id ? true : null), 4000);
    await sleep(200);
    const disabled = button("Export en image désactivé par l'auteur")?.disabled ?? null;
    const refused = await engine.exportImage(locked.id, 0, { format: "png", dpi: 72, quality: 85, annotations: true }, dir + "image-fuite.png", false).then(() => "accepté", (e) => String(e));
    r.locked = { disabled, refused };
    checks.locked = disabled === true && refused.includes("copy_forbidden");
    await actions.closeDoc(locked.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 3;
  return r;
}

/** Phase 2, « Créer un PDF depuis des images » : images produites par l'export, PDF créé en A4
 *  (sens de l'image) ou à la taille de l'image, mélange PDF + image, image insérée dans un document
 *  ouvert (page de la taille des voisines), image absente refusée. */
async function runPhase2Images(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  let step = "début";
  try {
    step = "images de test";
    const src = await engine.open(dir + "07-tailles-mixtes-rotation.pdf");
    const portrait = await engine.exportImage(src.id, 0, { format: "png", dpi: 72, quality: 85, annotations: true }, dir + "img-portrait.png", false);
    const landscape = await engine.exportImage(src.id, 1, { format: "jpeg", dpi: 150, quality: 85, annotations: true }, dir + "img-paysage.jpg", false);
    engine.close(src.id);

    step = "A4";
    const a4 = dir + "images-a4.pdf";
    const n1 = await engine.combine([portrait.path, landscape.path], a4, { size: { kind: "a4" }, margin: 0 });
    const d1 = await engine.open(a4);
    const sizes1 = d1.pages.map(([w, h]) => [Math.round(w), Math.round(h)]);
    engine.close(d1.id);
    r.a4 = { n1, sizes1 };
    checks.a4 = n1 === 2 && sizes1[0]?.join("x") === "595x842" && sizes1[1]?.join("x") === "842x595";

    step = "taille de l'image";
    const natural = dir + "images-naturel.pdf";
    await engine.combine([portrait.path], natural, { size: { kind: "image" }, margin: 0 });
    const d2 = await engine.open(natural);
    // PNG sans résolution inscrite : 96 ppp, soit les trois quarts des pixels en points.
    const [w2, h2] = d2.pages[0] ?? [0, 0];
    engine.close(d2.id);
    r.natural = { px: [portrait.width, portrait.height], pt: [Math.round(w2), Math.round(h2)] };
    checks.natural = Math.abs(w2 - (portrait.width * 72) / 96) < 1 && Math.abs(h2 - (portrait.height * 72) / 96) < 1;

    step = "mélange PDF et image";
    const mixed = dir + "images-melange.pdf";
    const n3 = await engine.combine([dir + "01-texte-10p.pdf", landscape.path], mixed, { size: { kind: "letter" }, margin: 28.35 });
    r.mixed = n3;
    checks.mixed = n3 === 11;

    step = "image insérée";
    const doc = await actions.openPath(mixed);
    if (!doc) throw new Error("mélange non ouvert");
    const ins = await engine.pages(doc.id, { kind: "insertFile", at: 1, path: portrait.path, password: null, pages: null });
    const [iw, ih] = ins.info.pages[1] ?? [0, 0];
    const [nw, nh] = ins.info.pages[0] ?? [1, 1];
    r.inserted = { count: ins.info.pageCount, size: [Math.round(iw), Math.round(ih)], canUndo: ins.canUndo };
    checks.inserted = ins.info.pageCount === 12 && Math.round(iw) === Math.round(nw) && Math.round(ih) === Math.round(nh) && ins.canUndo;

    step = "fichier refusé";
    const bad = await engine.combine([dir + "img-absente.png"], dir + "images-faux.pdf", { size: { kind: "a4" }, margin: 0 }).then(
      () => "accepté",
      (e) => String(e),
    );
    r.bad = bad;
    checks.bad = bad !== "accepté";
    await actions.closeDoc(doc.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 5;
  return r;
}

/** Phase 2, « Protéger par mot de passe » : boîte ouverte depuis la barre, mots de passe et
 *  restrictions saisis, « Protéger et enregistrer » ; le fichier demande le mot de passe et limite
 *  les droits ; l'auteur garde tous les droits dans sa session et retire la protection. */
async function runPhase2Password(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).find((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const button = (label: string) => visible<HTMLButtonElement>(`button[aria-label="${label}"]`);
  const dialogButton = (text: string) => Array.from(document.querySelectorAll<HTMLButtonElement>("[role='dialog'] button")).find((b) => b.textContent?.trim() === text);
  const labelled = (text: string) => Array.from(document.querySelectorAll<HTMLElement>("[data-protect] label")).find((l) => l.textContent?.trim().startsWith(text));
  let step = "début";
  try {
    const work = dir + "mot-de-passe.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const gen = () => actions.openDocs().find((d) => d.id === doc.id)?.generation ?? 0;

    step = "boîte";
    (await waitFor(() => button("Protéger le document"), 6000)).click();
    await waitFor(() => visible("[data-protect]"), 4000);
    step = "saisie";
    const pw = () => Array.from(document.querySelectorAll<HTMLInputElement>("[data-protect] input[type='password']"));
    setNativeValue(pw()[0] as HTMLInputElement, "ouvre-moi");
    setNativeValue(pw()[1] as HTMLInputElement, "ouvre-moi");
    step = "restrictions";
    const box = labelled("Limiter l'impression");
    (box?.querySelector("input") ?? box)?.click();
    await waitFor(() => (pw().length === 4 ? true : null), 3000);
    setNativeValue(pw()[2] as HTMLInputElement, "droits-auteur");
    setNativeValue(pw()[3] as HTMLInputElement, "droits-auteur");
    await sleep(100);
    const g0 = gen();
    step = "protéger";
    (await waitFor(() => dialogButton("Protéger et enregistrer"), 3000)).click();
    await waitFor(() => (gen() > g0 && !visible("[data-protect]") ? true : null), 8000);
    const dirty = actions.openDocs().find((d) => d.id === doc.id)?.dirty;

    step = "fichier protégé";
    const noPw = await engine.open(work).then(
      (d) => (engine.close(d.id), "ouvert"),
      (e) => (isOpenError(e) ? e.kind : String(e)),
    );
    const asUser = await engine.open(work, "ouvre-moi");
    const userPerms = asUser.permissions;
    engine.close(asUser.id);
    r.protected = { dirty, noPw, userPerms };
    checks.protected = dirty === false && noPw === "password_required" && userPerms.print && !userPerms.copy && !userPerms.assemble && userPerms.annotate;

    step = "retirer";
    const g1 = gen();
    (await waitFor(() => button("Protéger le document"), 3000)).click();
    await waitFor(() => visible("[data-protect]"), 4000);
    const banner = !!document.querySelector("[data-protect]")?.textContent?.includes("déjà protégé");
    (await waitFor(() => dialogButton("Retirer la protection"), 3000)).click();
    await waitFor(() => (gen() > g1 && !visible("[data-protect]") ? true : null), 8000);
    const clear = await engine.open(work);
    const clearPerms = clear.permissions;
    engine.close(clear.id);
    r.removed = { banner, encrypted: clear.encrypted, assemble: clearPerms.assemble };
    checks.removed = banner && !clear.encrypted && clearPerms.assemble && clearPerms.copy;

    step = "copie interdite sans les droits";
    // Ouvert avec le seul mot de passe d'ouverture d'un document limité : pas de changement possible.
    const restricted = await actions.openPath(dir + "09-chiffre-aes256.pdf", "test1234");
    if (!restricted) throw new Error("document protégé non ouvert");
    const refused = await engine.protect(restricted.id, null, null).then(
      () => "accepté",
      (e) => String(e),
    );
    r.refused = refused;
    checks.refused = refused.includes("owner_required");
    await actions.closeDoc(restricted.id);
    await actions.closeDoc(doc.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 3;
  return r;
}

/** Phase 2, « Compresser » : PDF lourd fabriqué (images à 600 ppp), compressé depuis la boîte
 *  (« Standard », « Compresser et remplacer ») ; fichier bien plus léger, toujours lisible ;
 *  mode sans perte dans une copie ; document protégé refusé. */
async function runPhase2Compress(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).find((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const button = (label: string) => visible<HTMLButtonElement>(`button[aria-label="${label}"]`);
  const dialogButton = (text: string) => Array.from(document.querySelectorAll<HTMLButtonElement>("[role='dialog'] button")).find((b) => b.textContent?.trim() === text);
  let step = "début";
  try {
    step = "PDF lourd";
    const src = await engine.open(dir + "04-vectoriel-transparence.pdf");
    const big = await engine.exportImage(src.id, 0, { format: "jpeg", dpi: 600, quality: 100, annotations: true }, dir + "lourd.jpg", false);
    const big2 = await engine.exportImage(src.id, 0, { format: "png", dpi: 400, quality: 85, annotations: true }, dir + "lourd.png", false);
    engine.close(src.id);
    const heavy = dir + "lourd.pdf";
    await engine.combine([big.path, big2.path], heavy, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(heavy);
    if (!doc) throw new Error("PDF lourd non ouvert");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const before = (await engine.properties(doc.id)).fileSize;
    const gen = () => actions.openDocs().find((d) => d.id === doc.id)?.generation ?? 0;

    step = "boîte";
    (await waitFor(() => button("Réduire la taille du fichier"), 6000)).click();
    await waitFor(() => visible("[data-compress]"), 4000);
    const g0 = gen();
    (await waitFor(() => dialogButton("Compresser et remplacer"), 3000)).click();
    await waitFor(() => (gen() > g0 && !visible("[data-compress]") ? true : null), 30000);
    const after = (await engine.properties(doc.id)).fileSize;
    const toast = document.querySelector('[aria-label="Notifications"]')?.textContent ?? "";
    const pages = actions.openDocs().find((d) => d.id === doc.id) ? (await engine.properties(doc.id)).pageCount : 0;
    const tile = await fetch(engine.tileUrl(doc.id, gen(), 0, 0, 0.3, 0, 0)).then((x) => x.ok && x.blob().then((b) => b.size > 0)).catch(() => false);
    r.dialog = { before, after, pages, tile, toast: /lourd\.pdf[^)]*\)/.exec(toast)?.[0] ?? null };
    checks.dialog = after < before / 3 && pages === 2 && !!tile && !!r.dialog && (r.dialog as { toast: string | null }).toast !== null;
    await actions.closeDoc(doc.id);

    step = "sans perte";
    const text = dir + "texte-compact.pdf";
    await engine.combine([dir + "02-texte-1000p.pdf"], dir + "texte-source.pdf", { size: { kind: "a4" }, margin: 0 });
    const t = await actions.openPath(dir + "texte-source.pdf");
    if (!t) throw new Error("texte non ouvert");
    const lossless = await engine.compress(t.id, { images: null }, text).catch((e) => String(e));
    r.lossless = typeof lossless === "string" ? lossless : lossless.report;
    checks.lossless = typeof lossless !== "string" ? lossless.report.after <= lossless.report.before : lossless.includes("no_gain");
    await actions.closeDoc(t.id);

    step = "protégé";
    const locked = await actions.openPath(dir + "09-chiffre-aes256.pdf", "test1234");
    if (!locked) throw new Error("document protégé non ouvert");
    const refused = await engine.compress(locked.id, { images: { dpi: 150, quality: 75 } }, null).then(
      () => "accepté",
      (e) => String(e),
    );
    r.refused = refused;
    checks.refused = refused.includes("encrypted");
    await actions.closeDoc(locked.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 3;
  return r;
}

/** Phase 2, « Ajouter du texte » : outil « Écrire dans la page », texte tapé dans la zone de
 *  saisie, devenu du vrai texte (couche de texte) ; bloc choisi, mis en gras, déplacé au clavier,
 *  modifié par double-clic ; enregistré et relu ; supprimé ; cyrillique accepté. */
async function runPhase2PageText(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).find((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const typeInDraft = async (text: string) => {
    const ta = await waitFor(() => visible<HTMLTextAreaElement>('textarea[aria-label="Texte écrit dans la page"]'), 4000);
    setNativeValue(ta, text);
    await sleep(50);
    ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
  };
  const press = (el: Element) => {
    const b = el.getBoundingClientRect();
    const init: PointerEventInit = { bubbles: true, cancelable: true, pointerType: "mouse", pointerId: 1, isPrimary: true, button: 0, buttons: 1, clientX: b.left + 3, clientY: b.top + 3 };
    el.dispatchEvent(new PointerEvent("pointerdown", init));
    el.dispatchEvent(new PointerEvent("pointerup", { ...init, buttons: 0 }));
  };
  const words = async (id: number) => (await engine.textLayer(id, 0)).flat().map((w) => w.t).join("");
  let step = "début";
  try {
    const work = dir + "texte-ajoute.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    const a = await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    await waitFor(() => Array.from(document.querySelectorAll('[data-page-index="0"] img')).find((el) => !el.closest("[hidden]")), 8000);

    step = "écrire";
    a.setTool("pagetext");
    await sleep(150);
    a.place(0, 300, 650);
    await typeInDraft("Bonjour PDFReader\nDeuxième ligne");
    const b1 = await until(async () => ((await a.pageTexts(0)).length === 1 ? (await a.pageTexts(0))[0] : null), 6000);
    const dirty = actions.openDocs().find((d) => d.id === doc.id)?.dirty;
    const w1 = await words(doc.id);
    r.write = { text: b1?.text, x: b1?.x, dirty, inTextLayer: w1.includes("Bonjour") && w1.includes("Deuxième") };
    checks.write = b1?.text === "Bonjour PDFReader\nDeuxième ligne" && dirty === true && w1.includes("Bonjour");

    step = "choisir, gras, déplacer";
    const outline = await waitFor(() => visible<HTMLElement>("[data-page-text]"), 4000);
    press(outline);
    await waitFor(() => (visible("[data-pagetext-bar]")?.textContent ? true : null), 3000);
    visible<HTMLButtonElement>('[data-pagetext-bar] button[aria-label="Gras"]')?.click();
    await until(async () => ((await a.pageTexts(0))[0]?.style.bold ? true : null), 6000);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", shiftKey: true, bubbles: true, cancelable: true }));
    const b2 = await until(async () => {
      const b = (await a.pageTexts(0))[0];
      return b && b.x === 310 ? b : null;
    }, 6000);
    r.select = { bold: b2?.style.bold, x: b2?.x };
    checks.select = b2?.style.bold === true && b2.x === 310;

    step = "déplacer après enregistrement";
    await actions.save(doc.id);
    await sleep(800);
    // Après l'enregistrement (nouvelle génération), seule la version 0 est demandée : une ancienne
    // version de la page, gardée en cache, montrerait un contenu périmé.
    const afterSave = Array.from(document.querySelectorAll<HTMLImageElement>('[data-page-index="0"] img'))
      .filter((i) => !i.closest("[hidden]"))
      .map((i) => i.src.split("/").slice(-7, -4).join("/"));
    r.afterSaveTiles = [...new Set(afterSave)];
    checks.freshAfterSave = afterSave.length > 0 && afterSave.every((x) => x.split("/")[2] === "0");
    const outlineS = await waitFor(() => visible<HTMLElement>("[data-page-text]"), 4000);
    // Glisser à la souris : appui, mouvements, relâchement (comme une vraie main).
    {
      const bb = outlineS.getBoundingClientRect();
      const base: PointerEventInit = { bubbles: true, cancelable: true, pointerType: "mouse", pointerId: 7, isPrimary: true, button: 0, buttons: 1 };
      let cx = bb.left + 5;
      let cy = bb.top + 5;
      outlineS.dispatchEvent(new PointerEvent("pointerdown", { ...base, clientX: cx, clientY: cy }));
      for (let k = 0; k < 10; k++) {
        cx += 6;
        cy += 4;
        await sleep(16);
        outlineS.dispatchEvent(new PointerEvent("pointermove", { ...base, clientX: cx, clientY: cy }));
      }
      await sleep(30);
      outlineS.dispatchEvent(new PointerEvent("pointerup", { ...base, buttons: 0, clientX: cx, clientY: cy }));
    }
    await sleep(2000);
    const imgs = () =>
      Array.from(document.querySelectorAll<HTMLImageElement>('[data-page-index="0"] img'))
        .filter((i) => !i.closest("[hidden]"))
        .map((i) => `${i.src.split("/").slice(-7).join("/")} op=${i.style.opacity || "1"}`);
    const afterDrag = (await a.pageTexts(0))[0];
    const shown = imgs().filter((x) => x.endsWith("op=1"));
    r.dragAfterSave = { x: afterDrag?.x, y: afterDrag?.y, shownVersion: shown[1]?.split("/")[2] ?? null };
    // Bloc déplacé vers la droite et le bas ; la page affichée est la nouvelle version (1 après l'enregistrement).
    checks.drag = !!afterDrag && afterDrag.x > 330 && afterDrag.y > 655 && shown.length > 0 && shown.every((x) => x.split("/")[2] === "1");
    step = "modifier";
    const outline2 = await waitFor(() => visible<HTMLElement>("[data-page-text]"), 4000);
    outline2.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true }));
    const ta = await waitFor(() => visible<HTMLTextAreaElement>('textarea[aria-label="Texte écrit dans la page"]'), 4000);
    const initial = ta.value;
    await typeInDraft("Texte modifié");
    const b3 = await until(async () => ((await a.pageTexts(0))[0]?.text === "Texte modifié" ? (await a.pageTexts(0))[0] : null), 6000);
    const w3 = await words(doc.id);
    r.edit = { initial, text: b3?.text, gone: !w3.includes("Bonjour") };
    checks.edit = initial === "Bonjour PDFReader\nDeuxième ligne" && b3?.text === "Texte modifié" && b3.style.bold && !w3.includes("Bonjour");

    step = "cyrillique";
    a.place(0, 60, 760);
    await typeInDraft("Привет, мир");
    await until(async () => ((await a.pageTexts(0)).length === 2 ? true : null), 6000);
    checks.cyrillic = (await words(doc.id)).includes("Привет");

    step = "enregistrer et relire";
    a.setTool("select");
    const saved = await actions.save(doc.id);
    await actions.closeDoc(doc.id);
    await sleep(200);
    const back = await actions.openPath(work);
    if (!back) throw new Error("relecture impossible");
    const a2 = await waitFor(() => (actions.activeId() === back.id ? actions.doc() : null));
    const blocks = await a2.pageTexts(0);
    const wb = await words(back.id);
    r.reload = { saved, blocks: blocks.map((b) => [b.text, b.x, b.y, b.style.bold]), original: wb.includes("page 1") || wb.includes("Textesimple") };
    checks.reload = saved && blocks.length === 2 && blocks.some((b) => b.text === "Texte modifié" && b.x > 330 && b.style.bold) && wb.includes("Привет");

    step = "supprimer";
    a2.setTool("pagetext");
    await waitFor(() => visible<HTMLElement>("[data-page-text]"), 4000);
    const target = Array.from(document.querySelectorAll<HTMLElement>("[data-page-text]")).find((el) => !el.closest("[hidden]") && el.getAttribute("aria-label")?.includes("Texte modifié"));
    if (target) press(target);
    await sleep(150);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true, cancelable: true }));
    const left = await until(async () => ((await a2.pageTexts(0)).length === 1 ? true : null), 6000);
    const remaining = (await a2.pageTexts(0)).map((x) => x.text);
    r.delete = { targetFound: !!target, remaining };
    checks.delete = !!left && remaining.length === 1 && remaining[0] === "Привет, мир";
    a2.setTool("select");
    await actions.save(back.id);
    await actions.closeDoc(back.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 8;
  return r;
}

/** Phase 2, « Modifier le texte » : outil choisi, ligne cliquée, texte modifié dans la zone de
 *  saisie (police d'origine gardée, puis police proche pour des lettres absentes d'une police
 *  intégrée, avec message), Ctrl+Z, ligne effacée, enregistré et relu. */
async function runPhase2TextEdit(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).find((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const lineEl = (start: string) => Array.from(document.querySelectorAll<HTMLElement>("[data-edit-line]")).find((el) => !el.closest("[hidden]") && el.getAttribute("aria-label")?.includes(start));
  const words = async (id: number) => (await engine.textLayer(id, 0)).flat().map((w) => w.t).join("");
  const replaceLine = async (start: string, text: string) => {
    (await waitFor(() => lineEl(start), 6000)).click();
    const ta = await waitFor(() => visible<HTMLTextAreaElement>('textarea[aria-label="Texte écrit dans la page"]'), 4000);
    const initial = ta.value;
    setNativeValue(ta, text);
    await sleep(50);
    ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    return initial;
  };
  const toasts = () => document.querySelector('[aria-label="Notifications"]')?.textContent ?? "";
  let step = "début";
  try {
    const work = dir + "texte-a-modifier.pdf";
    await engine.combine([dir + "14-police-integree.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    const a = await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    await waitFor(() => Array.from(document.querySelectorAll('[data-page-index="0"] img')).find((el) => !el.closest("[hidden]")), 8000);
    a.setTool("edittext");
    // Ici, une ligne à la fois (les paragraphes ont leur propre partie).
    (await waitFor(() => visible<HTMLElement>('[data-edittext-bar] button[aria-label="Une seule ligne"]'), 4000)).click();
    await sleep(100);

    step = "police gardée";
    const initial = await replaceLine("Bonjour le monde", "Bonjour monde");
    const kept = await until(async () => ((await a.textLines(0)).some((l) => l.text === "Bonjour monde") ? true : null), 6000);
    await sleep(200);
    const noFallback = !toasts().includes("police proche");
    r.kept = { initial, kept, noFallback };
    checks.kept = initial === "Bonjour le monde" && !!kept && noFallback;

    step = "police proche";
    await replaceLine("Une ligne simple", "Zèbre et kiwi");
    const changed = await until(async () => ((await a.textLines(0)).some((l) => l.text === "Zèbre et kiwi") ? true : null), 6000);
    const fallbackToast = await waitFor(() => (toasts().includes("police proche") ? true : null), 4000).catch(() => false);
    const w = await words(doc.id);
    r.fallback = { changed, fallbackToast, inTextLayer: w.includes("Zèbre") };
    checks.fallback = !!changed && fallbackToast && w.includes("Zèbre");

    step = "annuler";
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "z", ctrlKey: true, bubbles: true, cancelable: true }));
    const undone = await until(async () => {
      const ls = await a.textLines(0);
      return ls.some((l) => l.text.startsWith("Une ligne simple")) && !ls.some((l) => l.text === "Zèbre et kiwi") ? true : null;
    }, 8000);
    r.undo = { undone, stillKept: (await a.textLines(0)).some((l) => l.text === "Bonjour monde") };
    checks.undo = !!undone && (r.undo as { stillKept: boolean }).stillKept;

    step = "effacer";
    a.setTool("edittext");
    await replaceLine("Texte bleu", "");
    const erased = await until(async () => (!(await a.textLines(0)).some((l) => l.text.startsWith("Texte bleu")) ? true : null), 6000);
    checks.erase = !!erased;

    step = "enregistrer et relire";
    a.setTool("select");
    const saved = await actions.save(doc.id);
    await actions.closeDoc(doc.id);
    await sleep(200);
    const back = await actions.openPath(work);
    if (!back) throw new Error("relecture impossible");
    const a2 = await waitFor(() => (actions.activeId() === back.id ? actions.doc() : null));
    const texts = (await a2.textLines(0)).map((l) => l.text);
    r.reload = { saved, texts };
    checks.reload = saved && texts.join("|") === "Bonjour monde|Une ligne simple avec peu de lettres.";
    await actions.closeDoc(back.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 5;
  return r;
}

/** Phase 2, « Modifier le texte », par paragraphe : cadres, zone de saisie à la largeur de la colonne,
 *  texte remis en page (gras gardé, le reste immobile), saut de ligne, suite descendue pour lui laisser la
 *  place, refus qui rend le texte saisi, Ctrl+Z, une seule ligne, enregistré et relu ; puis un document
 *  protégé : lien et trait qui suivent leurs mots, texte écrit de côté, protection gardée. */
async function runPhase2Paragraph(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).find((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const frames = () => Array.from(document.querySelectorAll<HTMLElement>("[data-edit-line]")).filter((el) => !el.closest("[hidden]"));
  const area = () => visible<HTMLTextAreaElement>('textarea[aria-label="Texte écrit dans la page"]');
  const toasts = () => document.querySelector('[aria-label="Notifications"]')?.textContent ?? "";
  const open = async (start: string) => {
    (await waitFor(() => frames().find((el) => el.getAttribute("aria-label")?.includes(start)), 6000)).click();
    return await waitFor(area, 4000);
  };
  const type = async (ta: HTMLTextAreaElement, text: string) => {
    setNativeValue(ta, text);
    await sleep(80 + pauseMs);
    ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
  };
  let step = "début";
  try {
    const work = dir + "paragraphes-a-modifier.pdf";
    await engine.combine([dir + "paragraphes.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    const a = await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    await waitFor(() => Array.from(document.querySelectorAll('[data-page-index="0"] img')).find((el) => !el.closest("[hidden]")), 8000);
    a.setTool("edittext");

    step = "paragraphes";
    const found = await until(async () => (frames().length === 4 ? true : null), 6000);
    const start = await a.textParagraphs(0);
    r.found = { frames: frames().length, lines: start.map((p) => p.layout?.lines), align: start.map((p) => p.layout?.align) };
    checks.found = !!found && start.map((p) => p.layout?.align).join() === "center,left,justify,left";
    await sleep(pauseMs);

    step = "remis en page";
    const first = start[1];
    const second = start[2];
    if (!first?.layout || !second?.layout) throw new Error("paragraphe absent");
    const img = await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>('[data-page-index="0"]')).find((el) => !el.closest("[hidden]")));
    const scale = img.getBoundingClientRect().width / 595.28;
    const ta = await open("Le présent règlement");
    const box = ta.getBoundingClientRect();
    r.area = { value: ta.value === first.text, width: box.width / scale, column: first.layout.width, height: box.height / scale };
    checks.area = ta.value === first.text && Math.abs(box.width / scale - first.layout.width) < 5 && box.height / scale > first.layout.leading * 2.5 && box.height / scale < first.layout.leading * 4.5;
    const longer = first.text.replace("lors de son adhésion", "et à chaque visiteur lors de son arrivée");
    await type(ta, longer);
    const changed = await until(async () => (await a.textParagraphs(0)).find((p) => p.text === longer) ?? null, 6000);
    const bold = (await a.textLines(0)).filter((l) => l.bold && l.size < 12).map((l) => l.text);
    const still = (await a.textParagraphs(0)).find((p) => p.text === second.text);
    r.changed = { changed: !!changed, bold, layout: changed?.layout };
    checks.changed = !!changed?.layout && changed.layout.width <= first.layout.width + 1 && bold.join() === "chaque membre" && !!still && still.rect[0] === second.rect[0] && still.rect[1] >= second.rect[1] - 0.1 && still.rect[1] <= second.rect[1] + first.layout.leading + 0.1 && still.rect[1] >= changed.rect[1] + changed.rect[3];
    await sleep(pauseMs);

    step = "saut de ligne et suite descendue";
    await type(await open("Le présent règlement"), longer.replace(" Toute", "\nToute").replace("dix jours.", "dix jours. Le bureau peut demander un justificatif, et garde une trace écrite de chaque échange pendant toute la durée de l'adhésion, puis encore une année."));
    const told = await until(async () => (toasts().includes("descendu pour lui laisser la place") ? true : null), 6000);
    const after = await a.textParagraphs(0);
    const split = after.find((p) => p.text.startsWith("Toute demande"));
    const lower = after.find((p) => p.text === second.text);
    r.pushed = { told, split: split?.rect, lower: lower?.rect, before: second.rect };
    checks.pushed = !!told && !!split && !!lower && lower.rect[1] > second.rect[1] + 5 && lower.rect[1] >= split.rect[1] + split.rect[3] && Math.abs(lower.rect[0] - second.rect[0]) < 0.1;
    await sleep(pauseMs);

    step = "annuler";
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "z", ctrlKey: true, bubbles: true, cancelable: true }));
    const undone = await until(async () => ((await a.textParagraphs(0)).some((p) => p.text === longer) ? true : null), 8000);
    checks.undo = !!undone;

    step = "trop long";
    a.setTool("edittext");
    const much = "mot ".repeat(2500).trim();
    await type(await open("Le bureau est"), much);
    const refused = await until(async () => (toasts().includes("dépasserait le bas de la page") ? true : null), 8000);
    const back = await waitFor(area, 4000);
    r.refused = { refused, given: back.value.length };
    checks.refused = !!refused && back.value === much;
    back.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    await sleep(150);

    step = "une seule ligne";
    (await waitFor(() => visible<HTMLElement>('[data-edittext-bar] button[aria-label="Une seule ligne"]'), 4000)).click();
    const single = await until(async () => (frames().length > 9 ? true : null), 4000);
    r.single = frames().length;
    checks.single = !!single;

    step = "enregistrer et relire";
    a.setTool("select");
    const saved = await actions.save(doc.id);
    await actions.closeDoc(doc.id);
    await sleep(200);
    const again = await actions.openPath(work);
    if (!again) throw new Error("relecture impossible");
    const a2 = await waitFor(() => (actions.activeId() === again.id ? actions.doc() : null));
    const texts = (await a2.textParagraphs(0)).map((p) => p.text);
    checks.reload = saved && texts.length === 4 && texts[1] === longer && texts[2] === second.text;
    await actions.closeDoc(again.id);

    step = "document protégé";
    const sealed = await actions.openPath(dir + "suite.pdf");
    if (!sealed) throw new Error("document protégé introuvable");
    const b = await waitFor(() => (actions.activeId() === sealed.id ? actions.doc() : null));
    await waitFor(() => Array.from(document.querySelectorAll('[data-page-index="0"] img')).find((el) => !el.closest("[hidden]")), 8000);
    b.setTool("edittext");
    const list = await b.textParagraphs(0);
    const site = list.find((p) => p.text.startsWith("Les cotisations"));
    const next = list.find((p) => p.text.startsWith("Le paragraphe suivant"));
    const side = list.find((p) => p.turn);
    const linksOf = async () => (await engine.links(sealed.id, 0)).map((l) => [l.x, l.y, l.w, l.h] as const);
    const [link] = await linksOf();
    if (!site || !next || !side?.layout || !link) throw new Error(`contenu inattendu : ${JSON.stringify(list.map((p) => p.text))}`);
    await type(await open("Les cotisations"), site.text.replace("au bureau", "au bureau ou aupres de l'accueil de la maison des associations, pendant les heures d'ouverture,"));
    const moved = await until(async () => (await b.textParagraphs(0)).find((p) => p.text === next.text && p.rect[1] > next.rect[1] + 5) ?? null, 6000);
    const [link2] = await linksOf();
    r.sealed = { moved: moved?.rect, before: next.rect, link, link2 };
    checks.sealed = !!moved && !!link2 && link2[1] > link[1] + 5 && Math.abs(link2[2] - link[2]) < 3;
    await sleep(pauseMs);

    step = "texte de côté";
    const lying = await open("Mention ecrite");
    const [sx, sy, sw, sh] = side.rect;
    const page = document.querySelector('[data-page-index="0"]:not([hidden] *)')!.getBoundingClientRect();
    const over = lying.getBoundingClientRect();
    const z = page.width / 595.28;
    r.side = { turn: side.turn, box: [(over.left - page.left) / z, (over.top - page.top) / z, over.width / z, over.height / z], text: side.rect };
    checks.side = over.height > over.width * 2 && Math.abs((over.left + over.right) / 2 - page.left - (sx + sw / 2) * z) < 6 * z && Math.abs(over.bottom - page.top - (sy + sh) * z) < 6 * z;
    await sleep(pauseMs);
    const aside = side.text.replace("a lire de cote", "a lire en tournant la page");
    await type(lying, aside);
    checks.sideChanged = !!(await until(async () => (await b.textParagraphs(0)).find((p) => p.text === aside && p.turn === side.turn) ?? null, 6000));
    await sleep(pauseMs);
    b.setTool("select");
    const kept = await actions.save(sealed.id);
    await actions.closeDoc(sealed.id);
    await sleep(200);
    const back2 = await actions.openPath(dir + "suite.pdf");
    if (!back2) throw new Error("relecture du document protégé impossible");
    const c = await waitFor(() => (actions.activeId() === back2.id ? actions.doc() : null));
    r.sealedKept = { kept, copy: back2.permissions.copy, texts: (await c.textParagraphs(0)).map((p) => p.text) };
    checks.sealedKept = kept && !back2.permissions.copy && (await c.textParagraphs(0)).some((p) => p.text === aside);
    await actions.closeDoc(back2.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 8;
  return r;
}

/** Phase 2, « Exporter vers Word » : fenêtre, pages choisies, avancement, arrêt entre deux pages,
 *  message d'une page numérisée, refus d'un document dont la copie est interdite. Le choix du fichier
 *  (fenêtre de Windows) est remplacé le temps du parcours. */
async function runPhase2Word(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).filter((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const toasts = () => document.querySelector('[aria-label="Notifications"]')?.textContent ?? "";
  const dialog = () => document.querySelector<HTMLElement>("[data-export-office=word]")?.closest<HTMLElement>('[role="dialog"]') ?? null;
  const button = (name: string) => Array.from(dialog()?.querySelectorAll<HTMLButtonElement>("button") ?? []).find((b) => b.textContent?.trim() === name);
  const { exportOffice, pickWordPath } = engine;
  let target = "";
  let calls: string[] = [];
  let report: OfficeReport | null = null;
  let onStep: (kind: string) => void = () => {};
  engine.pickWordPath = async () => target;
  engine.exportOffice = async (doc, step) => {
    const out = await exportOffice(doc, step);
    calls.push(step.kind);
    if (out) report = out;
    onStep(step.kind);
    return out;
  };
  /** Ouvre un fichier et la fenêtre d'export. */
  const start = async (name: string) => {
    const doc = await actions.openPath(dir + name);
    if (!doc) throw new Error(name + " introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    (await waitFor(() => visible<HTMLButtonElement>('button[aria-label="Exporter vers Word"]').find((b) => !b.disabled), 6000)).click();
    await waitFor(dialog, 4000);
    [calls, report] = [[], null];
    await sleep(100 + pauseMs);
    return doc;
  };
  let step = "document balisé";
  try {
    const tagged = await start("balise.pdf");
    target = dir + "balise.docx";
    r.choices = dialog()?.querySelectorAll('input[type="radio"]').length;
    (await waitFor(() => button("Exporter…"), 3000)).click();
    const said = await until(async () => (toasts().includes("Document Word enregistré : « balise.docx »") ? true : null), 15000);
    const first = report as OfficeReport | null;
    r.tagged = { calls, report: first, said };
    checks.exported = !!said && !dialog() && calls.join() === "start,page,finish" && first?.pages === 1 && first.tables === 1 && first.chars > 300 && first.bytes > 2000 && r.choices === 3;
    checks.open = toasts().includes("Ouvrir");
    await sleep(pauseMs);
    await actions.closeDoc(tagged.id);

    step = "arrêt entre deux pages";
    const long = await start("01-texte-10p.pdf");
    target = dir + "arrete.docx";
    onStep = (kind) => {
      if (kind === "page") button("Arrêter")?.click();
    };
    (await waitFor(() => button("Exporter…"), 3000)).click();
    const stopped = await until(async () => (toasts().includes("aucun fichier n'a été écrit") ? true : null), 15000);
    onStep = () => {};
    // Un fichier jamais écrit ne s'ouvre pas.
    const unknown = await engine.openExported(target).then(() => "ouvert", (e) => String(e));
    r.stopped = { calls, stopped, unknown };
    checks.stopped = !!stopped && calls.at(-1) === "cancel" && !calls.includes("finish") && calls.length < 11 && unknown.includes("inconnu");

    step = "quelques pages";
    (await waitFor(() => visible<HTMLButtonElement>('button[aria-label="Exporter vers Word"]').find((b) => !b.disabled), 4000)).click();
    await waitFor(dialog, 4000);
    [calls, report] = [[], null];
    target = dir + "pages-2-4.docx";
    (await waitFor(() => Array.from(dialog()?.querySelectorAll<HTMLInputElement>('input[type="radio"]') ?? []).at(-1), 3000)).click();
    setNativeValue(await waitFor(() => dialog()?.querySelector<HTMLInputElement>('input[aria-label="Pages à exporter"]'), 3000), "2-4");
    (await waitFor(() => Array.from(dialog()?.querySelectorAll<HTMLButtonElement>("button") ?? []).find((b) => b.textContent?.trim() === "Exporter…" && !b.disabled), 3000)).click();
    await until(async () => (report ? true : null), 15000);
    const some = report as OfficeReport | null;
    r.some = { calls, report: some };
    checks.some = some?.pages === 3 && some.chars > 3000;
    await until(async () => (dialog() ? null : true), 4000);
    await actions.closeDoc(long.id);

    step = "page numérisée";
    const scan = await start("06-scan-sans-texte.pdf");
    target = dir + "scan.docx";
    (await waitFor(() => button("Exporter…"), 3000)).click();
    const image = await until(async () => (toasts().includes("ses pages sont des images") ? true : null), 20000);
    r.scan = { report, image };
    checks.scan = !!image && (report as OfficeReport | null)?.scanned === 1;
    await actions.closeDoc(scan.id);

    step = "copie interdite";
    const locked = await actions.openPath(dir + "09-chiffre-aes256.pdf", "test1234");
    if (!locked) throw new Error("document protégé non ouvert");
    await waitFor(() => (actions.activeId() === locked.id ? true : null), 4000);
    const off = await until(async () => (visible<HTMLButtonElement>('button[aria-label="Export vers Word désactivé par l\'auteur"]')[0]?.disabled ? true : null), 4000);
    const refused = await exportOffice(locked.id, { kind: "start", target: dir + "fuite.docx" }).then(() => "accepté", (e) => String(e));
    const wrong = await exportOffice(locked.id, { kind: "start", target: dir + "fuite.exe" }).then(() => "accepté", (e) => String(e));
    await actions.closeDoc(locked.id);
    r.refused = { off, refused, wrong };
    checks.refused = !!off && refused.includes("copy_forbidden") && wrong.includes("fichier Word attendu");
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  } finally {
    Object.assign(engine, { exportOffice, pickWordPath });
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length === 6;
  return r;
}

/** Phase 2, « Exporter vers Excel » : une feuille par tableau, tout sur une feuille avec les nombres
 *  laissés en texte, document sans tableau, page numérisée, refus. */
async function runPhase2Excel(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).filter((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const toasts = () => document.querySelector('[aria-label="Notifications"]')?.textContent ?? "";
  const dialog = () => document.querySelector<HTMLElement>("[data-export-office=excel]")?.closest<HTMLElement>('[role="dialog"]') ?? null;
  const radio = (label: string) => Array.from(dialog()?.querySelectorAll<HTMLElement>("label") ?? []).find((l) => l.textContent?.includes(label))?.querySelector<HTMLInputElement>('input[type="radio"]') ?? null;
  const { exportOffice, pickExcelPath } = engine;
  let target = "";
  let asked = "";
  let report: OfficeReport | null = null;
  let sheets: unknown = null;
  engine.pickExcelPath = async (p) => {
    asked = p;
    return target;
  };
  engine.exportOffice = async (doc, step) => {
    if (step.kind === "start") sheets = step.sheets;
    const out = await exportOffice(doc, step);
    if (out) report = out;
    return out;
  };
  /** Ouvre la fenêtre d'export du document affiché. */
  const show = async (name: string) => {
    (await waitFor(() => visible<HTMLButtonElement>('button[aria-label="Exporter vers Excel"]').find((b) => !b.disabled), 6000)).click();
    await waitFor(dialog, 4000);
    target = dir + name;
    report = null;
    await sleep(100 + pauseMs);
  };
  const open = async (name: string) => {
    const doc = await actions.openPath(dir + name);
    if (!doc) throw new Error(name + " introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    return doc;
  };
  const go = async (said: string) => {
    (await waitFor(() => Array.from(dialog()?.querySelectorAll<HTMLButtonElement>("button") ?? []).find((b) => b.textContent?.trim() === "Exporter…" && !b.disabled), 3000)).click();
    const ok = await until(async () => (toasts().includes(said) && !dialog() ? true : null), 20000);
    await sleep(pauseMs);
    return !!ok;
  };
  let step = "une feuille par tableau";
  try {
    const doc = await open("tableaux.pdf");
    await show("tableaux.xlsx");
    const said = await go("Classeur Excel enregistré : « tableaux.xlsx » (tableaux : 2, feuilles : 2).");
    const first = report as OfficeReport | null;
    r.tables = { said, asked, sheets, report: first };
    checks.tables = said && asked.endsWith("tableaux.xlsx") && first?.pages === 3 && first.tables === 2 && first.numbers === 169 && first.byTable && first.bytes > 3000;
    checks.open = toasts().includes("Ouvrir");

    step = "tout sur une feuille, en texte";
    await show("tout.xlsx");
    (await waitFor(() => radio("Une seule pour tout"), 3000)).click();
    const list = await waitFor(() => dialog()?.querySelector<HTMLSelectElement>("select"), 3000);
    list.value = "text";
    list.dispatchEvent(new Event("change", { bubbles: true }));
    await sleep(100 + pauseMs);
    const whole = await go("« tout.xlsx » (tableaux : 2, feuilles : 1).");
    const all = report as OfficeReport | null;
    r.whole = { whole, sheets, report: all };
    checks.whole = whole && all?.numbers === 0 && all.sheets === 1 && all.chars > (first?.chars ?? 0);

    step = "refus d'un autre type de fichier";
    const bad = { layout: "table", numbers: "auto", dayFirst: true, tableName: "T", pageName: "P" } as const;
    const wrong = await exportOffice(doc.id, { kind: "start", target: dir + "fuite.docx", sheets: bad }).then(() => "accepté", (e) => String(e));
    await actions.closeDoc(doc.id);
    await sleep(200);

    step = "sans tableau";
    const text = await open("paragraphes.pdf");
    await show("paragraphes.xlsx");
    checks.noTable = (await go("Aucun tableau trouvé : « paragraphes.xlsx »")) && (report as OfficeReport | null)?.byTable === false;
    await actions.closeDoc(text.id);
    await sleep(200);

    step = "page numérisée";
    const scan = await open("06-scan-sans-texte.pdf");
    await show("scan.xlsx");
    const none = await go("Aucun texte à exporter");
    const unknown = await engine.openExported(target).then(() => "ouvert", (e) => String(e));
    r.scan = { none, unknown };
    checks.scan = none && !report && unknown.includes("inconnu");
    await actions.closeDoc(scan.id);
    await sleep(200);

    step = "copie interdite";
    const locked = await actions.openPath(dir + "09-chiffre-aes256.pdf", "test1234");
    if (!locked) throw new Error("document protégé non ouvert");
    await waitFor(() => (actions.activeId() === locked.id ? true : null), 4000);
    const off = await until(async () => (visible<HTMLButtonElement>('button[aria-label="Export vers Excel désactivé par l\'auteur"]')[0]?.disabled ? true : null), 4000);
    const refused = await exportOffice(locked.id, { kind: "start", target: dir + "fuite.xlsx", sheets: bad }).then(() => "accepté", (e) => String(e));
    await actions.closeDoc(locked.id);
    r.refused = { off, refused, wrong };
    checks.refused = !!off && refused.includes("copy_forbidden") && wrong.includes("classeur Excel attendu");
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  } finally {
    Object.assign(engine, { exportOffice, pickExcelPath });
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length === 6;
  return r;
}

/** Phase 2, export vers PowerPoint : une diapositive par page, pages choisies, page numérisée, refus. */
async function runPhase2PowerPoint(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).filter((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const toasts = () => document.querySelector('[aria-label="Notifications"]')?.textContent ?? "";
  const dialog = () => document.querySelector<HTMLElement>("[data-export-office=powerpoint]")?.closest<HTMLElement>('[role="dialog"]') ?? null;
  const { exportOffice, pickPowerPointPath } = engine;
  let target = "";
  let asked = "";
  let report: OfficeReport | null = null;
  engine.pickPowerPointPath = async (p) => {
    asked = p;
    return target;
  };
  engine.exportOffice = async (doc, step) => {
    const out = await exportOffice(doc, step);
    if (out) report = out;
    return out;
  };
  /** Ouvre la fenêtre d'export du document affiché. */
  const show = async (name: string) => {
    (await waitFor(() => visible<HTMLButtonElement>('button[aria-label="Exporter vers PowerPoint"]').find((b) => !b.disabled), 6000)).click();
    await waitFor(dialog, 4000);
    target = dir + name;
    report = null;
    await sleep(100 + pauseMs);
  };
  const open = async (name: string) => {
    const doc = await actions.openPath(dir + name);
    if (!doc) throw new Error(name + " introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    return doc;
  };
  const go = async (said: string) => {
    (await waitFor(() => Array.from(dialog()?.querySelectorAll<HTMLButtonElement>("button") ?? []).find((b) => b.textContent?.trim() === "Exporter…" && !b.disabled), 3000)).click();
    const ok = await until(async () => (toasts().includes(said) && !dialog() ? true : null), 20000);
    await sleep(pauseMs);
    return !!ok;
  };
  let step = "une diapositive par page";
  try {
    const doc = await open("tableaux.pdf");
    await show("tableaux.pptx");
    const said = await go("Présentation PowerPoint enregistrée : « tableaux.pptx » (diapositives : 3).");
    const all = report as OfficeReport | null;
    r.all = { said, asked, report: all };
    checks.all = said && asked.endsWith("tableaux.pptx") && all?.pages === 3 && all.tables === 3 && all.scanned === 0 && all.bytes > 5000;
    checks.open = toasts().includes("Ouvrir");

    step = "page affichée seulement";
    await show("page.pptx");
    (await waitFor(() => Array.from(dialog()?.querySelectorAll<HTMLElement>("label") ?? []).find((l) => l.textContent?.includes("Page affichée"))?.querySelector<HTMLInputElement>('input[type="radio"]'), 3000)).click();
    await sleep(100 + pauseMs);
    const one = await go("« page.pptx » (diapositives : 1).");
    const single = report as OfficeReport | null;
    r.one = { one, report: single };
    checks.one = one && single?.pages === 1 && single.chars < (all?.chars ?? 0);

    step = "refus d'un autre type de fichier";
    const slides = { titleName: "T", bodyName: "C", blankName: "V" };
    const wrong = await exportOffice(doc.id, { kind: "start", target: dir + "fuite.docx", slides }).then(() => "accepté", (e) => String(e));
    await actions.closeDoc(doc.id);
    await sleep(200);

    step = "page numérisée";
    const scan = await open("06-scan-sans-texte.pdf");
    await show("scan.pptx");
    const image = await go("Pages numérisées, restées en image");
    const kept = report as OfficeReport | null;
    r.scan = { image, report: kept };
    checks.scan = image && !!kept && kept.scanned > 0 && kept.pictures > 0;
    await actions.closeDoc(scan.id);
    await sleep(200);

    step = "copie interdite";
    const locked = await actions.openPath(dir + "09-chiffre-aes256.pdf", "test1234");
    if (!locked) throw new Error("document protégé non ouvert");
    await waitFor(() => (actions.activeId() === locked.id ? true : null), 4000);
    const off = await until(async () => (visible<HTMLButtonElement>('button[aria-label="Export vers PowerPoint désactivé par l\'auteur"]')[0]?.disabled ? true : null), 4000);
    const refused = await exportOffice(locked.id, { kind: "start", target: dir + "fuite.pptx", slides }).then(() => "accepté", (e) => String(e));
    await actions.closeDoc(locked.id);
    r.refused = { off, refused, wrong };
    checks.refused = !!off && refused.includes("copy_forbidden") && wrong.includes("présentation PowerPoint attendue");
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  } finally {
    Object.assign(engine, { exportOffice, pickPowerPointPath });
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length === 5;
  return r;
}

export async function runStage(stage: string, engine: EngineClient, actions: AppActions, first: DocInfo | null) {
  const r: Record<string, unknown> = { stage, focus: watchFocus() };
  try {
    if (stage === "annotations") {
      // Seulement les commentaires, pour répéter vite cette partie (check.py --stage).
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.annotations = (await runAnnotations(actions, first, path)).report;
      r.ok = (r.annotations as { ok: boolean }).ok;
    } else if (stage === "filigrane") {
      // Seulement le filigrane, le fond et le nettoyage.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      const stamps = await runPhase2Stamps(engine, actions, path, await engine.e2ePause());
      const clean = await runPhase2Clean(engine, actions, path);
      Object.assign(r, { stamps, clean, ok: stamps.ok === true && clean.ok === true });
    } else if (stage === "lecture") {
      // Seulement la lecture par les balises.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.reading = await runPhase2Reading(engine, actions, path, await engine.e2ePause());
      r.ok = (r.reading as { ok: boolean }).ok;
    } else if (stage === "certificat") {
      // Seulement la protection par certificat.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.seal = await runPhase2Seal(engine, actions, path, await engine.e2ePause());
      r.ok = (r.seal as { ok: boolean }).ok;
    } else if (stage === "articles") {
      // Seulement les articles.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.articles = await runPhase2Articles(engine, actions, path, await engine.e2ePause());
      r.ok = (r.articles as { ok: boolean }).ok;
    } else if (stage === "champs") {
      // Seulement les champs de formulaire.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.forms = await runPhase2Forms(engine, actions, path, await engine.e2ePause());
      r.ok = (r.forms as { ok: boolean }).ok;
    } else if (stage === "paragraphe") {
      // Seulement la modification d'un paragraphe entier.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.paragraph = await runPhase2Paragraph(engine, actions, path, await engine.e2ePause());
      r.ok = (r.paragraph as { ok: boolean }).ok;
    } else if (stage === "word") {
      // Seulement l'export vers Word.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.word = await runPhase2Word(engine, actions, path, await engine.e2ePause());
      r.ok = (r.word as { ok: boolean }).ok;
    } else if (stage === "excel") {
      // Seulement l'export vers Excel.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.excel = await runPhase2Excel(engine, actions, path, await engine.e2ePause());
      r.ok = (r.excel as { ok: boolean }).ok;
    } else if (stage === "powerpoint") {
      // Seulement l'export vers PowerPoint.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.powerpoint = await runPhase2PowerPoint(engine, actions, path, await engine.e2ePause());
      r.ok = (r.powerpoint as { ok: boolean }).ok;
    } else if (stage === "scan") {
      // Seulement le redressement et le nettoyage d'un scan.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.scan = await runPhase2Scan(engine, actions, path, await engine.e2ePause());
      r.ok = (r.scan as { ok: boolean }).ok;
    } else if (stage === "calques") {
      // Seulement le panneau Calques.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.layers = await runPhase2Layers(engine, actions, path, await engine.e2ePause());
      r.ok = (r.layers as { ok: boolean }).ok;
    } else if (stage === "certifier") {
      // Seulement la certification d'un document par son auteur.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.certify = await runPhase2Certify(engine, actions, path, await engine.e2ePause());
      r.ok = (r.certify as { ok: boolean }).ok;
    } else if (stage === "rogner") {
      // Seulement le rognage des pages.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.crop = await runPhase2Crop(engine, actions, path, await engine.e2ePause());
      r.ok = (r.crop as { ok: boolean }).ok;
    } else if (stage === "numeros") {
      // Seulement les propriétés et les numéros de page.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.labels = await runPhase2Labels(engine, actions, path, await engine.e2ePause());
      r.ok = (r.labels as { ok: boolean }).ok;
    } else if (stage === "impression") {
      // Seulement les dispositions d'impression.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.print = await runPhase2Print(engine, actions, path, await engine.e2ePause());
      r.ok = (r.print as { ok: boolean }).ok;
    } else if (stage === "tampons") {
      // Seulement les tampons personnalisés.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.custom = await runPhase2CustomStamps(engine, actions, path, await engine.e2ePause());
      r.ok = (r.custom as { ok: boolean }).ok;
    } else if (stage === "creer") {
      // Seulement la création d'un PDF (pages blanches, presse-papiers).
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.create = await runPhase2Create(engine, actions, path, await engine.e2ePause());
      r.ok = (r.create as { ok: boolean }).ok;
    } else if (stage === "numeriser") {
      // Seulement la numérisation d'un papier (scanner simulé).
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.scanner = await runPhase2Scanner(engine, actions, path, await engine.e2ePause());
      r.ok = (r.scanner as { ok: boolean }).ok;
    } else if (stage === "defilement") {
      // Seulement le défilement automatique.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.autoscroll = await runPhase2AutoScroll(engine, actions, path, await engine.e2ePause());
      r.ok = (r.autoscroll as { ok: boolean }).ok;
    } else if (stage === "web") {
      // Seulement la création depuis une page web.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.web = await runPhase2Web(engine, actions, path, await engine.e2ePause());
      r.ok = (r.web as { ok: boolean }).ok;
    } else if (stage === "imprimante") {
      // Seulement l'imprimante « PDFReader ».
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.printer = await runPhase2Printer(engine, actions, path, await engine.e2ePause());
      r.ok = (r.printer as { ok: boolean }).ok;
    } else if (stage === "fiche") {
      // Écrans à photographier pour une fiche de présentation (outil externe), sur le document donné.
      const pause = (await engine.e2ePause()) || 2500;
      const d = await waitFor(() => actions.doc());
      const words = await waitFor(() => {
        const w = Array.from(document.querySelectorAll<HTMLElement>('[data-page-index="0"] .pdf-text-layer [data-w]'));
        return w.length > 80 ? w : null;
      });
      await actions.setAuthor("Camille Martin");
      const mark = async (from: string, count: number) => {
        const i = words.findIndex((w) => w.textContent?.trim().startsWith(from));
        const sel = window.getSelection()!;
        sel.setBaseAndExtent(words[i]!.firstChild!, 0, words[i + count - 1]!.firstChild!, words[i + count - 1]!.textContent!.trimEnd().length);
        await d.markupSelection("highlight");
        sel.removeAllRanges();
      };
      await mark("184", 2);
      await mark("70", 4);
      const note = await d.createNote(0, 520, 330, "Ajouter le nombre de bénévoles ?");
      (await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>('[role="dialog"] button')).find((b) => b.textContent === "Fermer"))).click();
      if (note) await d.reply(0, note, "Oui : 46 cette année.");
      await d.placeStamp(0, 470, 120, "approved", true);
      key("Escape");
      d.openPanel("comments");
      await sleep(200);
      document.querySelector('[role="document"]')!.scrollTo(0, 0);
      await sleep(pause);
      actions.setPref("theme", "dark");
      d.openPanel("thumbnails");
      d.jumpTo(2);
      await sleep(pause);
      actions.setPref("theme", "light");
      d.openPanel(null);
      (await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>('button[aria-label^="Organiser"]')).find((b) => !b.closest("[hidden]")))).click();
      await sleep(pause);
      r.ok = true;
    } else if (stage === "store") {
      // Version du Microsoft Store : rien n'y propose de chercher des mises à jour, et personne n'en cherche.
      const shown = (label: string) => Array.from(document.querySelectorAll("button, label, span")).some((e) => e.textContent?.trim() === label);
      (await waitFor(() => document.querySelector<HTMLElement>('button[aria-label="À propos de PDFReader"]'))).click();
      r.about = await waitFor(() => shown("Mises à jour par le Microsoft Store."), 5000).then(() => !shown("Rechercher des mises à jour"), () => false);
      await sleep(await engine.e2ePause());
      Array.from(document.querySelectorAll<HTMLElement>('[role="dialog"] button')).find((x) => x.textContent === "Fermer")?.click();
      await waitFor(() => (document.querySelector('[role="dialog"]') ? null : true), 4000);
      key("k", { ctrlKey: true });
      const prefs = await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>('[role="dialog"]')).find((d) => d.textContent?.includes("Affichage des pages")), 5000);
      await sleep(400 + (await engine.e2ePause()));
      // Même onglet que d'habitude : celui où se trouve ce réglage dans l'autre version.
      r.preferences = !!prefs.textContent?.includes("Accessibilité") && !prefs.textContent?.includes("Rechercher automatiquement les mises à jour");
      r.none = (await engine.updateCheck().catch(String)) === null;
      r.ok = r.about === true && r.preferences === true && r.none === true;
    } else if (stage === "office") {
      // Seulement la création depuis Word, Excel ou PowerPoint.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.office = await runPhase2Office(engine, actions, path, await engine.e2ePause());
      r.ok = (r.office as { ok: boolean }).ok;
    } else if (stage === "reactions") {
      // Seulement les réactions et les commentaires non lus.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.reactions = await runPhase2Reactions(engine, actions, path, await engine.e2ePause());
      r.ok = (r.reactions as { ok: boolean }).ok;
    } else if (stage === "bates") {
      // Seulement la numérotation Bates.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.bates = await runPhase2Bates(engine, actions, path, await engine.e2ePause());
      r.ok = (r.bates as { ok: boolean }).ok;
    } else if (stage === "joindre") {
      // Seulement les fichiers joints à une page.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.joined = await runPhase2Joined(engine, actions, path, await engine.e2ePause());
      r.ok = (r.joined as { ok: boolean }).ok;
    } else if (stage === "optimiser") {
      // Seulement l'audit de l'espace et la compression personnalisée.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.optimise = await runPhase2Optimise(engine, actions, path, await engine.e2ePause());
      r.ok = (r.optimise as { ok: boolean }).ok;
    } else if (stage === "orthographe") {
      // Seulement le correcteur orthographique.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.spelling = await runPhase2Spelling(engine, actions, path, await engine.e2ePause());
      r.ok = (r.spelling as { ok: boolean }).ok;
    } else if (stage === "dossier") {
      // Seulement la recherche dans un dossier.
      const path = first?.path;
      if (!first || !path) throw new Error("aucun fichier passé en argument");
      r.folder = await runPhase2Folder(engine, actions, path, await engine.e2ePause());
      r.ok = (r.folder as { ok: boolean }).ok;
    } else if (stage === "crash") {
      if (!first) throw new Error("aucun fichier passé en argument");
      const a = await waitFor(() => actions.doc());
      r.mark = await a.addMark(0, 300, 300);
      r.snapshots = (await until(async () => (await actions.snapshotNow()) || null)) ?? 0;
      r.listed = (await engine.recoveryList()).map((x) => x.name);
      r.ok = r.snapshots === 1 && (r.listed as string[]).includes(first.name);
    } else if (stage === "recover") {
      const item = await waitFor(() => document.querySelector<HTMLElement>("[data-recovery]"), 8000);
      r.offered = item.dataset.recovery;
      const pause = await engine.e2ePause();
      if (pause) await sleep(pause);
      const btn = Array.from(item.querySelectorAll("button")).find((x) => x.textContent === "Récupérer");
      btn?.click();
      const a = await waitFor(() => actions.doc(), 8000);
      const id = actions.activeId();
      const annots = await a.annots(0);
      r.restoredMarks = annots.filter((x) => x.kind === "mark").length;
      r.title = document.title;
      const dirty = !!document.querySelector('[role="tab"][aria-selected="true"]')?.textContent?.includes("•") || annots.length > 0;
      r.saved = id ? await actions.save(id) : false;
      r.leftAfterSave = (await engine.recoveryList()).length;
      r.ok = !!r.offered && (r.restoredMarks as number) >= 1 && dirty && r.saved === true && r.leftAfterSave === 0;
    } else if (stage === "shots") {
      // Captures d'écran (outil externe) : propriétés du document, puis mode lecture.
      if (!first) throw new Error("aucun fichier passé en argument");
      await waitFor(() => actions.doc());
      await waitFor(() => document.querySelector(`[data-page-index="0"] img`), 8000);
      const pause = (await engine.e2ePause()) || 3000;
      const d = actions.doc()!;
      // Document avec pièces jointes : recherche avancée puis pièces jointes ; sinon propriétés puis mode lecture.
      if (first.name.includes("calculs")) {
        const fl = await d.fields(0);
        const at = (n: string) => fl.find((f) => f.name === n)?.index ?? -1;
        await d.setField(0, at("qte"), { kind: "text", value: "3" });
        await d.setField(0, at("prix"), { kind: "text", value: "12,5" });
        await d.setField(0, at("remise"), { kind: "text", value: "5" });
        await d.setField(0, at("qte"), { kind: "text", value: "150" });
        await sleep(pause);
      } else if (first.name.includes("tailles-mixtes")) {
        // Signets en cours de modification.
        await engine.setBookmarks(first.id, [
          { title: "Introduction", page: 0, top: null, uri: null, children: [] },
          { title: "Chapitre 1 — Méthode", page: 1, top: 120, uri: null, children: [{ title: "1.1 Données", page: 2, top: null, uri: null, children: [] }] },
          { title: "Annexes", page: 4, top: null, uri: null, children: [] },
        ]);
        d.openPanel("bookmarks");
        await sleep(400);
        const rows = Array.from(document.querySelectorAll<HTMLElement>('[data-bookmarks-panel] [role="row"]'));
        rows.find((x) => x.textContent?.startsWith("Chapitre 1"))?.click();
        await sleep(pause);
      } else if (first.name.includes("courier")) {
        // Formes, tampon et fil de réponses.
        await d.createShape(0, "square", [[80, 330], [230, 400]], true);
        await d.createShape(0, "circle", [[260, 330], [380, 400]], false);
        await d.createShape(0, "arrow", [[90, 450], [230, 520]], false);
        await d.createShape(0, "cloud", [[260, 440], [420, 440], [420, 530], [260, 530]], false);
        await d.placeStamp(0, 470, 380, "approved", true);
        const note = await d.createNote(0, 470, 470, "Faut-il garder ce paragraphe ?");
        key("Escape");
        if (note) {
          await d.reply(0, note, "Oui, on le garde.");
          await d.setStatus(0, note, "accepted");
        }
        d.openPanel("comments");
        await sleep(pause);
      } else if (first.attachmentCount > 0) {
        d.advancedSearch("contrat");
        await sleep(pause);
        d.openPanel("attachments");
        await sleep(pause);
      } else {
        actions.setPropertiesOpen(true);
        await waitFor(() => document.querySelector("[data-properties]"), 6000);
        await sleep(pause);
        actions.setPropertiesOpen(false);
        actions.setImmersive("reading");
        await sleep(pause);
        actions.setImmersive(null);
      }
      r.ok = true;
    } else if (stage === "update") {
      // Interroge le vrai flux de mises à jour (latest.json publié) : une erreur réseau ou un
      // fichier illisible lève une exception ; sinon, version proposée ou rien si déjà à jour.
      const found = await engine.updateCheck();
      r.app = (await engine.appInfo()).version;
      r.offered = found?.version ?? null;
      r.ok = true;
    } else {
      throw new Error("étape inconnue : " + stage);
    }
  } catch (e) {
    r.error = String(e);
    r.ok = false;
  }
  return r;
}

/** Phase 2, imprimante « PDFReader » : des documents passent par le même tuyau que ceux du service d'impression ; le premier
 *  est enregistré sous le nom proposé et ouvert, le deuxième remplacé au second essai, le troisième abandonné. Le réglage est
 *  proposé dans les préférences. L'ajout à Windows, qui demande un administrateur, n'est pas fait ici. */
async function runPhase2Printer(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  let step = "début";
  try {
    const titled = await engine.open(dir + "01-texte-10p.pdf");
    const title = titled.title ?? "";
    await engine.close(titled.id);

    step = "recevoir";
    await engine.e2ePrint(dir + "01-texte-10p.pdf");
    await engine.e2ePrint(dir + "01-texte-10p.pdf");
    const waiting = await engine.printedList();
    checks.received = waiting.length === 2 && waiting.every((p) => /^[0-9a-f]{32}$/.test(p.id));

    step = "enregistrer";
    const asked: string[] = [];
    const target = dir + "imprime.pdf";
    // Deux demandes en même temps : une seule boîte à la fois, chaque impression proposée une fois.
    let open = 0;
    let together = 0;
    const pick = async (name: string) => {
      together = Math.max(together, ++open);
      asked.push(name);
      await sleep(80);
      open--;
      return asked.length === 1 ? target : asked.length === 2 ? dir + "absent\\impression.pdf" : null;
    };
    await Promise.all([actions.receivePrinted(pick), actions.receivePrinted(pick)]);
    const doc = await waitFor(() => actions.openDocs().find((d) => d.path === target), 8000);
    r.asked = asked;
    checks.saved = doc.pages.length === 10 && actions.activeId() === doc.id;
    checks.oneAtATime = together === 1;
    // Dossier introuvable : la question revient, et l'annulation abandonne l'impression.
    checks.askedAgain = asked.length === 3 && asked[1] === asked[2];
    checks.name = asked[0] === (title ? asked[1] : "Impression.pdf") && !!asked[0]?.endsWith(".pdf");
    checks.empty = (await engine.printedList()).length === 0;

    step = "nom inventé";
    checks.confined = await engine.printedSave("../../secret", dir + "non.pdf").then(
      () => false,
      () => true,
    );

    step = "préférences";
    actions.openPreferences();
    const tab = await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>('[role="dialog"] [role="tab"]')).find((x) => x.textContent === "Documents"), 5000);
    for (const type of ["pointerdown", "pointerup"]) tab.dispatchEvent(new PointerEvent(type, { bubbles: true, button: 0, pointerType: "mouse", pointerId: 1 }));
    tab.click();
    const section = await waitFor(() => document.querySelector<HTMLElement>("[data-printer]"), 5000);
    checks.offered = section.dataset.printer === "off" && !!section.textContent?.includes("Ajouter l'imprimante");
    section.scrollIntoView({ block: "end" });
    await sleep(200 + pauseMs);
    // Pendant les tests, rien n'est ajouté à Windows : le refus s'affiche.
    section.querySelector("button")!.click();
    checks.explained = await waitFor(() => section.querySelector('[role="alert"]')?.textContent?.includes("Windows"), 5000).then(
      () => true,
      () => false,
    );
    await sleep(pauseMs);
    Array.from(document.querySelectorAll<HTMLElement>('[role="dialog"] button')).find((x) => x.textContent === "Fermer")?.click();
    await waitFor(() => (document.querySelector('[role="dialog"]') ? null : true), 4000);
    await actions.closeDoc(doc.id);
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).length > 0 && Object.values(checks).every(Boolean);
  return r;
}

/** Phase 2, « Filigrane, fond, en-têtes et pieds de page » : boîte ouverte depuis la barre, filigrane
 *  coché et renommé, nom du fichier inséré dans l'en-tête, numéros de page en bas ; appliqué à
 *  toutes les pages, annulé depuis la notification, appliqué de nouveau, boîte qui reprend le
 *  réglage, enregistré et relu, puis tout retiré. */
async function runPhase2Stamps(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).find((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const button = (label: string) => visible<HTMLButtonElement>(`button[aria-label="${label}"]`);
  const dialogButton = (text: string) => Array.from(document.querySelectorAll<HTMLButtonElement>("[role='dialog'] button")).find((b) => b.textContent?.trim() === text);
  /** Champ de la boîte d'après le texte de son étiquette. */
  const field = (label: string) => {
    const l = Array.from(document.querySelectorAll<HTMLLabelElement>("[data-stamps] label")).find((x) => x.textContent?.trim() === label);
    return l?.htmlFor ? (document.getElementById(l.htmlFor) as HTMLInputElement | null) : null;
  };
  const slot = (s: string) => document.querySelector<HTMLInputElement>(`[data-stamp-slot="${s}"] input, input[data-stamp-slot="${s}"]`);
  const text = async (id: number, page: number) => (await engine.textLayer(id, page)).flat().map((w) => w.t).join("");
  let step = "début";
  try {
    const work = dir + "filigrane.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const gen = () => actions.openDocs().find((d) => d.id === doc.id)?.generation ?? 0;
    const openDialog = async () => {
      (await waitFor(() => button("Filigrane, fond, en-têtes et pieds de page"), 6000)).click();
      await waitFor(() => visible("[data-stamps]"), 4000);
      await sleep(150);
    };

    step = "boîte";
    await openDialog();
    const defaultFooter = slot("fc")?.value ?? null;
    const box = await waitFor(() => Array.from(document.querySelectorAll<HTMLInputElement>("[data-stamps] input[type=checkbox]"))[0], 3000);
    box.click();
    const wmText = await waitFor(() => field("Texte du filigrane"), 3000);
    setNativeValue(wmText, "BROUILLON");
    const hl = await waitFor(() => slot("hl"), 3000);
    hl.focus();
    hl.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
    await sleep(50);
    (await waitFor(() => dialogButton("Nom du fichier"), 3000)).click();
    await sleep(100);
    const headerLeft = slot("hl")?.value ?? null;
    r.dialog = { defaultFooter, headerLeft };
    checks.dialog = defaultFooter === "Page {page} sur {pages}" && headerLeft === "{fichier}";

    step = "appliquer";
    const g0 = gen();
    (await waitFor(() => dialogButton("Appliquer"), 3000)).click();
    await waitFor(() => (gen() > g0 && !visible("[data-stamps]") ? true : null), 10000);
    const p1 = await text(doc.id, 0);
    const p5 = await text(doc.id, 4);
    const tile = await fetch(engine.tileUrl(doc.id, gen(), 0, 0, 0.3, 0, 0)).then((x) => x.ok).catch(() => false);
    r.applied = { p1: p1.slice(-120), watermark: p1.includes("BROUILLON"), file: p1.includes("filigrane.pdf"), p5: p5.includes("Page 5 sur 10"), tile };
    checks.applied = p1.includes("Page 1 sur 10") && p1.includes("BROUILLON") && p1.includes("filigrane.pdf") && p5.includes("Page 5 sur 10") && tile;

    step = "annuler";
    const g1 = gen();
    const undo = await waitFor(() => Array.from(document.querySelectorAll<HTMLButtonElement>('[aria-label="Notifications"] button')).find((b) => b.textContent?.trim() === "Annuler"), 4000);
    undo.click();
    await waitFor(() => (gen() > g1 ? true : null), 8000);
    const undone = await text(doc.id, 0);
    r.undo = { undone: !undone.includes("Page 1 sur") && !undone.includes("BROUILLON") };
    checks.undo = !undone.includes("Page 1 sur") && !undone.includes("BROUILLON");

    step = "de nouveau";
    await openDialog();
    const fresh = !dialogButton("Tout retirer");
    const g2 = gen();
    (await waitFor(() => dialogButton("Appliquer"), 3000)).click();
    await waitFor(() => (gen() > g2 && !visible("[data-stamps]") ? true : null), 10000);
    await openDialog();
    const reopened = { remove: !!dialogButton("Tout retirer"), footer: slot("fc")?.value ?? null };
    (await waitFor(() => dialogButton("Annuler"), 3000)).click();
    await waitFor(() => (!visible("[data-stamps]") ? true : null), 3000);
    r.again = { fresh, reopened };
    checks.again = fresh && reopened.remove && reopened.footer === "Page {page} sur {pages}";

    step = "enregistrer et relire";
    const saved = await actions.save(doc.id);
    await actions.closeDoc(doc.id);
    await sleep(200);
    const back = await actions.openPath(work);
    if (!back) throw new Error("relecture impossible");
    await waitFor(() => (actions.activeId() === back.id ? actions.doc() : null));
    const reread = await text(back.id, 2);
    const cur = await engine.stamps(back.id, { kind: "current" });
    r.reload = { saved, page3: reread.includes("Page 3 sur 10"), current: !!cur.current };
    checks.reload = saved && reread.includes("Page 3 sur 10") && !!cur.current && !cur.current.watermark;

    step = "retirer";
    const removed = await engine.stamps(back.id, { kind: "remove" });
    const clean = await text(back.id, 2);
    r.remove = { count: removed.count, clean: !clean.includes("Page 3 sur") };
    checks.remove = removed.count === 10 && !clean.includes("Page 3 sur") && removed.current === null;

    // Le fichier image est donné au moteur (la fenêtre de Windows ne se pilote pas) ; la boîte reprend
    // ensuite l'image depuis le document, sans son fichier.
    step = "image et fond";
    const other = await engine.open(dir + "01-texte-10p.pdf");
    const picture = (await engine.exportImage(other.id, 0, { format: "png", dpi: 40, quality: 90, annotations: false }, dir + "logo.png", false)).path;
    await engine.close(other.id);
    const color = async (x: number, y: number) => {
      const img = new Image();
      img.crossOrigin = "anonymous";
      img.src = engine.tileUrl(back.id, gen2(), 0, 0, 0.3, 0, 0);
      await img.decode();
      const c = document.createElement("canvas");
      [c.width, c.height] = [img.naturalWidth, img.naturalHeight];
      const g = c.getContext("2d")!;
      g.drawImage(img, 0, 0);
      return Array.from(g.getImageData(Math.floor(x * c.width), Math.floor(y * c.height), 1, 1).data.slice(0, 3));
    };
    const gen2 = () => Math.max(generation, actions.openDocs().find((d) => d.id === back.id)?.generation ?? 0);
    let generation = removed.info?.generation ?? 0;
    const applied = await engine.stamps(back.id, {
      kind: "apply",
      date: "",
      config: {
        watermark: { text: "", size: 72, color: [0, 0, 0], opacity: 0.5, diagonal: false, image: picture, scale: 0.4, behind: true },
        background: { color: [255, 200, 100], opacity: 1 },
        header: { left: "", center: "", right: "" },
        footer: { left: "", center: "", right: "" },
        size: 10,
        color: [0, 0, 0],
        margin: 28,
        pages: [],
        firstNumber: 1,
      },
    });
    generation = applied.info?.generation ?? 0;
    const corner = await color(0.02, 0.02);
    await openDialog();
    const seen = { image: visible("[data-stamp-image]")?.textContent ?? null, ready: !dialogButton("Appliquer")?.disabled };
    // Fond en image, pas encore choisie : rien à appliquer ; puis de nouveau en couleur.
    const radio = (text: string) => Array.from(document.querySelectorAll<HTMLLabelElement>("[data-stamps] label")).find((l) => l.textContent?.trim() === text)?.querySelector("input");
    radio("Image (couvre toute la page)")?.click();
    await sleep(100);
    const waiting = !!dialogButton("Appliquer")?.disabled;
    radio("Couleur")?.click();
    await sleep(100);
    if (pauseMs) await sleep(pauseMs);
    (await waitFor(() => dialogButton("Appliquer"), 3000)).click();
    await waitFor(() => ((actions.openDocs().find((d) => d.id === back.id)?.generation ?? 0) > generation && !visible("[data-stamps]") ? true : null), 10000);
    if (pauseMs) await sleep(pauseMs);
    const kept = (await engine.stamps(back.id, { kind: "current" })).current;
    const corner2 = await color(0.02, 0.02);
    r.image = { corner, seen, waiting, kept: kept?.watermark, corner2 };
    const orange = (c: number[]) => Math.abs((c[0] ?? 0) - 255) < 8 && Math.abs((c[1] ?? 0) - 200) < 8 && Math.abs((c[2] ?? 0) - 100) < 8;
    checks.image = orange(corner) && orange(corner2) && seen.image === "Image déjà dans le document" && seen.ready && waiting && kept?.watermark?.image === "" && kept.watermark.behind && !!kept.background;
    await actions.save(back.id);
    await actions.closeDoc(back.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length === 7;
  return r;
}

/** Phase 2, « Reconnaître le texte (OCR) » : un scan ouvert affiche le bandeau « numérisé », son
 *  bouton ouvre la boîte, la reconnaissance (OCR de Windows) rend la page cherchable et sa couche
 *  de texte sélectionnable, sans changer son aspect ; annulée depuis la notification, refaite,
 *  enregistrée et relue ; une page qui a déjà du texte est laissée telle quelle. */
async function runPhase2Ocr(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).find((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const dialogButton = (text: string) => Array.from(document.querySelectorAll<HTMLButtonElement>("[role='dialog'] button")).find((b) => b.textContent?.trim() === text);
  const words = async (id: number) => (await engine.textLayer(id, 0)).flat();
  const toasts = () => document.querySelector('[aria-label="Notifications"]')?.textContent ?? "";
  let step = "début";
  try {
    const work = dir + "scan-ocr.pdf";
    await engine.combine([dir + "06-scan-sans-texte.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const langs = (await engine.ocr(doc.id, { kind: "languages" })).languages;
    r.languages = langs.map((l) => l.tag);
    if (!langs.length) {
      // Aucune langue OCR dans ce Windows : rien à vérifier de plus.
      r.skipped = "aucune langue OCR installée";
      r.ok = true;
      await actions.closeDoc(doc.id);
      return r;
    }
    const gen = () => actions.openDocs().find((d) => d.id === doc.id)?.generation ?? 0;

    step = "bandeau";
    const banner = await waitFor(() => visible("[data-scanned-banner]"), 6000);
    const open = await waitFor(() => Array.from(banner.closest("[role]")?.parentElement?.querySelectorAll<HTMLButtonElement>("button") ?? []).find((b) => b.textContent?.trim() === "Reconnaître le texte") ?? Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((b) => b.textContent?.trim() === "Reconnaître le texte" && !b.closest("[hidden]")), 3000);
    open.click();
    await waitFor(() => visible("[data-ocr]"), 4000);
    const go = await waitFor(() => {
      const b = dialogButton("Reconnaître");
      return b && !b.disabled && b.getAttribute("aria-disabled") !== "true" ? b : null;
    }, 6000);
    r.banner = true;
    checks.banner = true;

    step = "reconnaître";
    const g0 = gen();
    const tile0 = await fetch(engine.tileUrl(doc.id, g0, 0, 0, 0.5, 0, 0)).then((x) => x.arrayBuffer()).catch(() => null);
    go.click();
    await waitFor(() => (gen() > g0 && !visible("[data-ocr]") ? true : null), 60000);
    // « Annuler » de la notification, repéré tout de suite (elle se ferme après 10 s).
    // (la notification de l'OCR, pas celle d'une partie précédente encore affichée).
    const undo = await waitFor(
      () =>
        Array.from(document.querySelectorAll<HTMLButtonElement>('[aria-label="Notifications"] button')).find(
          (b) => b.textContent?.trim() === "Annuler" && /mots reconnus/.test(b.parentElement?.textContent ?? ""),
        ),
      4000,
    );
    const ws = await words(doc.id);
    const probe = ws.map((w) => w.t.trim().replace(/[^\p{L}\p{N}]/gu, "")).find((t) => t.length >= 7) ?? "";
    const found = probe ? await engine.search(doc.id, 0, 1, probe, false, false) : null;
    const tile1 = await fetch(engine.tileUrl(doc.id, gen(), 0, 0, 0.5, 0, 0)).then((x) => x.arrayBuffer()).catch(() => null);
    const same = !!tile0 && !!tile1 && tile0.byteLength === tile1.byteLength && new Uint8Array(tile0).every((v, i) => v === new Uint8Array(tile1)[i]);
    const spans = await waitFor(() => {
      const n = document.querySelectorAll('[data-page-index="0"] span').length;
      return n > 100 ? n : null;
    }, 6000).catch(() => 0);
    const message = toasts();
    const bannerGone = !visible("[data-scanned-banner]");
    r.recognized = { words: ws.length, probe, hits: found?.pages[0]?.hits.length ?? 0, sameLook: same, spans, message: /\d+ mots reconnus[^.]*\./.exec(message)?.[0] ?? message.slice(0, 80), bannerGone };
    checks.recognized = ws.length >= 200 && !!found && (found.pages[0]?.hits.length ?? 0) > 0 && same && spans > 100 && /\d+ mots reconnus\./.test(message) && bannerGone;

    step = "annuler";
    const g1 = gen();
    undo.click();
    await waitFor(() => (gen() > g1 ? true : null), 8000);
    const undone = (await words(doc.id)).length;
    r.undo = { words: undone };
    checks.undo = undone === 0;

    step = "refaire, enregistrer, relire";
    await engine.ocr(doc.id, { kind: "page", page: 0, lang: langs[0]?.tag ?? null, first: true, skipText: true });
    const fin = await engine.ocr(doc.id, { kind: "finish" });
    r.finish = !!fin.info;
    const saved = await actions.save(doc.id);
    await actions.closeDoc(doc.id);
    await sleep(200);
    const back = await actions.openPath(work);
    if (!back) throw new Error("relecture impossible");
    await waitFor(() => (actions.activeId() === back.id ? actions.doc() : null));
    const reread = (await words(back.id)).length;
    const noBanner = await sleep(800).then(() => !visible("[data-scanned-banner]"));
    r.reload = { saved, words: reread, noBanner };
    checks.reload = saved && reread >= 200 && noBanner;
    await actions.closeDoc(back.id);

    step = "page avec texte";
    const t = await engine.open(dir + "01-texte-10p.pdf");
    const kept = await engine.ocr(t.id, { kind: "page", page: 0, lang: langs[0]?.tag ?? null, first: true, skipText: true });
    engine.close(t.id);
    r.textPage = { skipped: kept.skipped, words: kept.words };
    checks.textPage = kept.skipped && kept.words === 0;
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 5;
  return r;
}

/** Phase 2, « Redresser et nettoyer un scan » : proposé par le bandeau « numérisé » ; une page penchée,
 *  jaunie et bordée de noir devient droite et blanche, une page à l'envers est remise debout, la page
 *  de texte ne change pas ; annulé depuis la notification ; un seul réglage sur une seule page ;
 *  enregistré, relu, puis refait sans rien trouver à corriger ; refusé sur un document protégé. */
/** Panneau Calques : liste, affichage, retour à l'origine, et rien dans le fichier. */
async function runPhase2Layers(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).filter((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const rail = () => visible<HTMLButtonElement>('button[aria-label="Calques"]')[0] ?? null;
  const panel = () => visible<HTMLElement>("[data-layers]")[0] ?? null;
  const box = (name: string) => Array.from(panel()?.querySelectorAll("label") ?? []).find((l) => l.textContent?.trim().startsWith(name))?.querySelector("input") ?? null;
  const press = async (label: string) => (await waitFor(() => visible<HTMLButtonElement>("button").find((b) => (b.getAttribute("aria-label") ?? b.textContent?.trim()) === label && !b.disabled), 4000)).click();
  /** Ce que la page affichée montre à l'écran : points encrés (prise, meuble, cloisons, remarque). */
  const spots = { socket: [116, 206], sofa: [140, 350], wallA: [340, 480], wallB: [420, 480], note: [660, 460], mark: [500, 250] } as const;
  const read = async (src: string) => {
    const img = new Image();
    img.crossOrigin = "anonymous";
    img.src = src;
    await img.decode();
    const c = document.createElement("canvas");
    [c.width, c.height] = [img.naturalWidth, img.naturalHeight];
    const g = c.getContext("2d")!;
    g.drawImage(img, 0, 0);
    return Object.entries(spots)
      .filter(([, [x, y]]) => g.getImageData(Math.round((x / 842) * c.width), Math.round((1 - y / 595) * c.height), 1, 1).data.slice(0, 3).some((v) => v < 245))
      .map(([k]) => k)
      .join(" ");
  };
  let id = 0;
  const doc = () => actions.openDocs().find((d) => d.id === id);
  /** Version d'image que l'écran emploie pour la page 1. */
  const version = () => Math.max(...visible<HTMLImageElement>("img").map((i) => new RegExp(`/tile/[^/]+/${doc()?.id}/${doc()?.generation}/(\\d+)/0/`).exec(i.src)?.[1] ?? -1).map(Number));
  const seen = () => read(engine.tileUrl(doc()!.id, doc()!.generation, version(), 0, 0.5, 0, 0));
  const becomes = async (want: string) => {
    const ok = await until(async () => (version() >= 0 && (await seen()) === want ? true : null), 6000);
    await sleep(pauseMs);
    return !!ok;
  };
  let step = "document sans calque";
  try {
    const plain = await actions.openPath(dir + "01-texte-10p.pdf");
    if (!plain) throw new Error("01-texte-10p.pdf introuvable");
    const none = await engine.layers(plain.id, { kind: "list" });
    await sleep(1000);
    r.none = { rows: none.rows.length, rail: !!rail() };
    checks.none = none.rows.length === 0 && !rail();
    await actions.closeDoc(plain.id);

    step = "liste";
    const opened = await actions.openPath(dir + "plan.pdf");
    if (!opened) throw new Error("plan.pdf introuvable");
    id = opened.id;
    (await waitFor(rail, 6000)).click();
    await waitFor(() => box("Murs"), 4000);
    const names = Array.from(panel()!.querySelectorAll("li")).map((l) => l.textContent?.trim());
    // La remarque d'un calque masqué, que PDFium montrerait, n'est pas affichée.
    r.list = { names, first: await becomes("socket wallA"), seen: await seen(), locked: box("Cartouche")?.disabled };
    checks.list = names.length === 12 && !!(r.list as { first: boolean }).first && box("Cartouche")?.disabled === true && box("Meubles")?.checked === false && box("Prises")?.checked === true;

    step = "un par un";
    box("Meubles")!.click();
    const sofa = await becomes("socket sofa wallA");
    box("Prises")!.click();
    const socket = await becomes("sofa wallA");
    box("Cloison déplacée")!.click();
    const variant = await becomes("sofa wallB");
    r.single = { sofa, socket, variant, other: box("Cloison d'origine")?.checked, dirty: doc()?.dirty };
    checks.single = doc()?.dirty === false && sofa && socket && variant && box("Cloison d'origine")?.checked === false;

    step = "modification et export";
    // Une forme dessinée ensuite s'affiche avec les calques choisis ; l'export montre la même chose.
    const export0 = async () => (await engine.exportImage(id, 0, { format: "png", dpi: 72, quality: 90, annotations: true }, dir + "plan-calques.png", false)).bytes;
    await engine.addShape(id, 0, "square", [[480, 325], [520, 365]], [200, 0, 0], 1, 2, [200, 0, 0]);
    const drawn = await read(engine.tileUrl(id, doc()!.generation, 9999, 0, 0.5, 0, 0));
    const full = await export0();
    r.edit = { drawn };
    checks.edit = drawn === "sofa wallB mark";

    step = "tout, puis l'origine";
    await press("Tout masquer");
    const nothing = await becomes("mark");
    const bare = await export0();
    await press("Tout afficher");
    const everything = await becomes("socket sofa wallA note mark");
    await press("Revenir à l'affichage d'origine");
    const back = await becomes("socket wallA mark");
    // L'image, si le navigateur l'a redemandée, peut devancer le panneau : cliquer alors une case encore à
    // l'ancien état ne changerait rien.
    await waitFor(() => (box("Meubles")?.checked === false ? true : null), 4000);
    r.all = { nothing, everything, back, full, bare };
    checks.all = nothing && everything && back && bare < full && !visible("button").some((b) => b.textContent?.trim() === "Revenir à l'affichage d'origine");

    step = "enregistrer";
    box("Meubles")!.click();
    const again = await becomes("socket sofa wallA mark");
    const g0 = doc()!.generation;
    const written = await actions.save(id, dir + "plan-enregistre.pdf");
    await waitFor(() => (doc()!.generation > g0 ? true : null), 5000);
    // Le choix reste à l'écran…
    const kept = (await becomes("socket sofa wallA mark")) && box("Meubles")?.checked === true;
    // … et le fichier garde l'affichage voulu par son auteur.
    const copy = await engine.open(dir + "plan-enregistre.pdf");
    const state = await engine.layers(copy.id, { kind: "list" });
    const furniture = state.rows.find((x) => x.name === "Meubles")!;
    r.saved = { again, written, kept, on: state.on.includes(furniture.index!), changed: state.changed };
    checks.saved = again && written && kept && !state.changed && !state.on.includes(furniture.index!);
    engine.close(copy.id);
    await actions.closeDoc(opened.id);
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  }
  r.checks = checks;
  r.ok = !r.error && Object.keys(checks).length === 6 && Object.values(checks).every(Boolean);
  return r;
}

async function runPhase2Scan(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).filter((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const toasts = () => document.querySelector('[aria-label="Notifications"]')?.textContent ?? "";
  const dialog = () => document.querySelector<HTMLElement>("[data-scan]")?.closest<HTMLElement>('[role="dialog"]') ?? null;
  const button = (text: string) => Array.from(dialog()?.querySelectorAll<HTMLButtonElement>("button") ?? []).find((b) => b.textContent?.trim() === text);
  const input = (text: string) => Array.from(dialog()?.querySelectorAll<HTMLLabelElement>("label") ?? []).find((l) => l.textContent?.trim().startsWith(text))?.querySelector("input") ?? null;
  const openIt = async (name: string, password?: string) => {
    const doc = await actions.openPath(dir + name, password);
    if (!doc) throw new Error(name + " introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? true : null), 5000);
    return doc;
  };
  const gen = (id: number) => actions.openDocs().find((d) => d.id === id)?.generation ?? 0;
  /** Couleur moyenne d'un petit carré de la page (parts de sa largeur et de sa hauteur). */
  const color = async (id: number, page: number, x: number, y: number) => {
    const img = new Image();
    img.crossOrigin = "anonymous";
    img.src = engine.tileUrl(id, gen(id), page, 0, 0.3, 0, 0);
    await img.decode();
    const c = document.createElement("canvas");
    [c.width, c.height] = [img.naturalWidth, img.naturalHeight];
    const g = c.getContext("2d")!;
    g.drawImage(img, 0, 0);
    const d = g.getImageData(Math.floor(x * c.width), Math.floor(y * c.height), 4, 4).data;
    return [0, 1, 2].map((k) => Math.round(Array.from({ length: 16 }, (_, i) => d[i * 4 + k] ?? 0).reduce((a, b) => a + b, 0) / 16));
  };
  const white = (c: number[]) => c.every((v) => v >= 252);
  const show = async () => {
    (await waitFor(() => visible<HTMLButtonElement>('button[aria-label="Redresser et nettoyer un scan"]').find((b) => !b.disabled), 6000)).click();
    await waitFor(dialog, 4000);
    await sleep(100 + pauseMs);
  };
  /** Lance, puis attend le message et la fermeture de la fenêtre. */
  const go = async (said: string) => {
    (await waitFor(() => (button("Améliorer")?.disabled === false ? button("Améliorer") : null), 3000))!.click();
    const ok = await until(async () => (toasts().includes(said) && !dialog() ? true : null), 40000);
    await sleep(pauseMs);
    return !!ok;
  };
  let step = "bandeau";
  try {
    const flat = await openIt("06-scan-sans-texte.pdf");
    await waitFor(() => visible("[data-scanned-banner]")[0], 6000);
    (await waitFor(() => visible<HTMLButtonElement>("button").find((b) => b.textContent?.trim() === "Redresser et nettoyer"), 3000)).click();
    await waitFor(dialog, 4000);
    // Aucune amélioration cochée : rien à lancer.
    const boxes = ["Redresser les pages", "Remettre à l'endroit", "Blanchir le papier", "Effacer les poussières"];
    const canTurn = (await engine.ocr(flat.id, { kind: "languages" })).languages.length > 0;
    await sleep(200);
    const all = boxes.map((b) => input(b)?.checked);
    boxes.forEach((b) => input(b)?.checked && input(b)?.click());
    await sleep(100);
    const off = button("Améliorer")?.disabled;
    button("Annuler")?.click();
    await waitFor(() => (!dialog() ? true : null), 4000);
    r.banner = { all, off, canTurn };
    checks.banner = all[0] === true && all[1] === canTurn && all[2] === true && all[3] === true && off === true;
    await actions.closeDoc(flat.id);
    await sleep(200);

    step = "tout le document";
    const doc = await openIt("scans.pdf");
    const before = [await color(doc.id, 0, 0.5, 0.8), await color(doc.id, 0, 0.977, 0.3)];
    const size = actions.openDocs().find((d) => d.id === doc.id)?.pages[1];
    const g0 = gen(doc.id);
    await sleep(pauseMs);
    await show();
    const said = await go(`2 pages améliorées (redressées : 1, ${canTurn ? "remises à l'endroit : 1, " : ""}blanchies : 2, nettoyées : 1). Une page non numérisée est restée telle quelle.`);
    const message = toasts();
    const undo = Array.from(document.querySelectorAll<HTMLButtonElement>('[aria-label="Notifications"] button')).find((b) => b.textContent?.trim() === "Annuler" && /pages améliorées/.test(b.parentElement?.textContent ?? ""));
    const after = [await color(doc.id, 0, 0.5, 0.8), await color(doc.id, 0, 0.977, 0.3), await color(doc.id, 1, 0.5, 0.95)];
    const text = (await engine.textLayer(doc.id, 2)).flat().length;
    r.all = { said, message: message.slice(0, 160), before, after, text, size };
    checks.all = said && gen(doc.id) > g0 && before[0]![2]! < 215 && before[1]![0]! < 60 && after.every(white) && text > 20;

    step = "annuler";
    const g1 = gen(doc.id);
    if (!undo) throw new Error("« Annuler » absent de la notification");
    undo.click();
    await waitFor(() => (gen(doc.id) > g1 ? true : null), 8000);
    const back = await color(doc.id, 0, 0.5, 0.8);
    r.undo = { back };
    checks.undo = back.every((v, i) => Math.abs(v - before[0]![i]!) <= 1);
    await sleep(pauseMs);

    step = "une page, un seul réglage";
    await show();
    boxes.slice(1).forEach((b) => input(b)?.checked && input(b)?.click());
    input("Page affichée")?.click();
    await sleep(100 + pauseMs);
    const one = await go("1 page améliorée (redressées : 1).");
    const kept = await color(doc.id, 0, 0.5, 0.8);
    r.one = { one, kept };
    checks.one = one && !white(kept) && kept.every((v, i) => Math.abs(v - before[0]![i]!) <= 6);

    step = "enregistrer, relire";
    await show();
    const rest = await go(`2 pages améliorées (${canTurn ? "remises à l'endroit : 1, " : ""}blanchies : 2, nettoyées : 1).`);
    const saved = await actions.save(doc.id);
    await actions.closeDoc(doc.id);
    await sleep(200);
    const again = await openIt("scans.pdf");
    const reread = [await color(again.id, 0, 0.5, 0.8), await color(again.id, 1, 0.5, 0.95)];
    await show();
    const nothing = await go("Rien à corriger : le scan est déjà droit et net.");
    r.saved = { rest, saved, reread, nothing, dirty: actions.openDocs().find((d) => d.id === again.id)?.generation };
    checks.saved = rest && saved && reread.every(white) && nothing;
    await actions.closeDoc(again.id);
    await sleep(200);

    step = "document protégé";
    const locked = await openIt("09-chiffre-aes256.pdf", "test1234");
    await show();
    (await waitFor(() => (button("Améliorer")?.disabled === false ? button("Améliorer") : null), 3000))!.click();
    const refused = await until(async () => (toasts().includes("Ce document est protégé par un mot de passe. Retirez la protection") ? true : null), 6000);
    const free = await until(async () => (button("Améliorer")?.disabled === false ? true : null), 2000);
    await sleep(pauseMs);
    button("Annuler")?.click();
    await waitFor(() => (!dialog() ? true : null), 4000);
    await actions.closeDoc(locked.id);
    r.refused = { refused, free };
    checks.refused = !!refused && !!free;
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length === 6;
  return r;
}

/** Phase 2, « Caviarder » : l'outil s'ouvre depuis la barre ; « Rechercher et marquer » marque un
 *  mot, une zone tracée à la souris s'ajoute (un clic dessus la retire) ; « Appliquer » confirme,
 *  le mot disparaît du texte (son voisin reste cherchable) ; annulé depuis la notification ;
 *  refait, enregistré et relu sans le mot. */
async function runPhase2Redact(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).find((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const dialogButton = (text: string) => Array.from(document.querySelectorAll<HTMLButtonElement>("[role='dialog'] button, [role='alertdialog'] button")).find((b) => b.textContent?.trim() === text);
  const barButton = (text: string) => Array.from(document.querySelectorAll<HTMLButtonElement>("[data-redact-bar] button")).find((b) => b.textContent?.trim() === text && !b.closest("[hidden]"));
  const clean = (t: string) => t.trim().replace(/[^\p{L}\p{N}]/gu, "");
  const hits = async (id: number, q: string) => (await engine.search(id, 0, 1, q, true, false)).pages[0]?.hits.length ?? 0;
  let step = "début";
  try {
    const work = dir + "caviarder.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const gen = () => actions.openDocs().find((d) => d.id === doc.id)?.generation ?? 0;
    const ws = (await engine.textLayer(doc.id, 0)).flat();
    const count = (w: string) => ws.filter((x) => clean(x.t) === w).length;
    const target = ws.find((x) => clean(x.t).length >= 6 && count(clean(x.t)) === 1);
    if (!target) throw new Error("aucun mot unique");
    const secret = clean(target.t);
    const near = ws.find((x) => Math.abs(x.y - target.y) < 1 && clean(x.t).length >= 4 && clean(x.t) !== secret && Math.abs(x.x - target.x) > target.w + 4);
    const kept = near ? clean(near.t) : "";
    r.words = { secret, kept };
    const page0 = await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>('[data-page-index="0"]')).find((el) => !el.closest("[hidden]") && el.querySelector("img")), 8000);
    const marks = () => page0.querySelectorAll("[data-redact-mark]").length;

    step = "outil";
    const toolBtn = await waitFor(() => Array.from(document.querySelectorAll<HTMLButtonElement>('button[aria-label="Caviarder"]')).find((b) => !b.closest("[hidden]") && !b.disabled), 4000);
    toolBtn.click();
    await waitFor(() => visible("[data-redact-bar]"), 4000);
    checks.tool = true;

    step = "rechercher et marquer";
    (await waitFor(() => barButton("Rechercher et marquer…"), 3000)).click();
    const input = await waitFor(() => visible<HTMLInputElement>("[data-redact-search] input"), 4000);
    setNativeValue(input, secret);
    await sleep(50);
    (await waitFor(() => {
      const b = dialogButton("Marquer");
      return b && !b.disabled && b.getAttribute("aria-disabled") !== "true" ? b : null;
    }, 3000)).click();
    await waitFor(() => (marks() >= 1 && !visible("[data-redact-search]") ? true : null), 8000);
    const countText = visible("[data-redact-count]")?.textContent ?? "";
    r.search = { marks: marks(), countText };
    checks.search = marks() === 1 && /zones? marquées?/.test(countText);

    step = "zone tracée";
    (await waitFor(() => visible<HTMLButtonElement>('[data-redact-bar] button[aria-label="Marquer une zone (tracez un rectangle)"]'), 3000)).click();
    const layer = await waitFor(() => page0.querySelector<HTMLElement>("[data-draw-layer]"), 4000);
    const lr = layer.getBoundingClientRect();
    const at = (fx: number, fy: number) => ({ clientX: lr.left + lr.width * fx, clientY: lr.top + lr.height * fy, pointerId: 11, button: 0, bubbles: true, cancelable: true });
    const drag = (x0: number, y0: number, x1: number, y1: number) => {
      layer.dispatchEvent(new PointerEvent("pointerdown", at(x0, y0)));
      for (let i = 1; i <= 5; i++) layer.dispatchEvent(new PointerEvent("pointermove", at(x0 + ((x1 - x0) * i) / 5, y0 + ((y1 - y0) * i) / 5)));
      layer.dispatchEvent(new PointerEvent("pointerup", at(x1, y1)));
    };
    drag(0.1, 0.9, 0.3, 0.95);
    const drawn = await waitFor(() => (marks() === 2 ? true : null), 3000).catch(() => false);
    // Un clic sur la marque la retire, puis on la retrace.
    layer.dispatchEvent(new PointerEvent("pointerdown", at(0.2, 0.925)));
    layer.dispatchEvent(new PointerEvent("pointerup", at(0.2, 0.925)));
    const removed = await waitFor(() => (marks() === 1 ? true : null), 3000).catch(() => false);
    drag(0.1, 0.9, 0.3, 0.95);
    const again = await waitFor(() => (marks() === 2 ? true : null), 3000).catch(() => false);
    r.area = { drawn, removed, again };
    checks.area = drawn === true && removed === true && again === true;

    step = "appliquer";
    const g0 = gen();
    (await waitFor(() => barButton("Appliquer"), 3000)).click();
    await waitFor(() => visible("[data-redact-confirm]"), 4000);
    (await waitFor(() => dialogButton("Caviarder"), 3000)).click();
    await waitFor(() => (gen() > g0 && !visible("[data-redact-confirm]") ? true : null), 30000);
    const toast = await waitFor(() => (/Caviardage appliqué/.test(document.querySelector('[aria-label="Notifications"]')?.textContent ?? "") ? true : null), 4000).catch(() => false);
    const gone = await hits(doc.id, secret);
    const stays = kept ? await hits(doc.id, kept) : 1;
    const cleared = await waitFor(() => (document.querySelectorAll("[data-redact-mark]").length === 0 ? true : null), 3000).catch(() => false);
    r.applied = { toast, secretHits: gone, keptHits: stays, cleared };
    checks.applied = toast === true && gone === 0 && stays >= 1 && cleared === true;

    step = "annuler";
    const g1 = gen();
    const undo = await waitFor(() => Array.from(document.querySelectorAll<HTMLButtonElement>('[aria-label="Notifications"] button')).find((b) => b.textContent?.trim() === "Annuler" && /Caviardage appliqué/.test(b.parentElement?.textContent ?? "")), 4000);
    undo.click();
    await waitFor(() => (gen() > g1 ? true : null), 8000);
    const back = await hits(doc.id, secret);
    r.undo = { secretHits: back };
    checks.undo = back >= 1;

    step = "refaire, enregistrer, relire";
    const ph = doc.pages[0]?.[1] ?? 842;
    const red = await engine.redact(doc.id, [{ page: 0, rects: [[target.x, ph - (target.y + target.h), target.x + target.w, ph - target.y]] }], [0, 0, 0]);
    const saved = await actions.save(doc.id);
    await actions.closeDoc(doc.id);
    await sleep(200);
    const again2 = await actions.openPath(work);
    if (!again2) throw new Error("relecture impossible");
    await waitFor(() => (actions.activeId() === again2.id ? actions.doc() : null));
    const reread = await hits(again2.id, secret);
    const keptAfter = kept ? await hits(again2.id, kept) : 1;
    r.reload = { chars: red.report.chars, saved, secretHits: reread, keptHits: keptAfter };
    checks.reload = red.report.chars >= secret.length && saved && reread === 0 && keptAfter >= 1;
    actions.doc()?.setTool("select");
    await actions.closeDoc(again2.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 6;
  return r;
}

/** Phase 2, « Nettoyer le document » et « Exporter en texte » : la boîte s'ouvre depuis la barre,
 *  « Nettoyer et remplacer » retire les pièces jointes et les métadonnées du fichier rouvert ;
 *  les scripts d'un formulaire de calcul sont retirés dans une copie ; le texte d'un document est
 *  exporté. */
async function runPhase2Clean(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).find((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const dialogButton = (text: string) => Array.from(document.querySelectorAll<HTMLButtonElement>("[role='dialog'] button")).find((b) => b.textContent?.trim() === text);
  let step = "début";
  try {
    step = "nettoyer sur place";
    const doc = await actions.openPath(dir + "12-pieces-jointes.pdf");
    if (!doc) throw new Error("12-pieces-jointes.pdf introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const gen = () => actions.openDocs().find((d) => d.id === doc.id)?.generation ?? 0;
    const before = (await engine.attachments(doc.id)).length;
    const btn = await waitFor(() => Array.from(document.querySelectorAll<HTMLButtonElement>('button[aria-label="Nettoyer le document"]')).find((b) => !b.closest("[hidden]") && !b.disabled), 4000);
    btn.click();
    await waitFor(() => visible("[data-clean]"), 4000);
    const g0 = gen();
    (await waitFor(() => dialogButton("Nettoyer et remplacer"), 3000)).click();
    await waitFor(() => (gen() > g0 && !visible("[data-clean]") ? true : null), 20000);
    const toast = document.querySelector('[aria-label="Notifications"]')?.textContent ?? "";
    const after = (await engine.attachments(doc.id)).length;
    const props = await engine.properties(doc.id);
    r.inPlace = { before, after, toast: /nettoyé/.exec(toast) ? toast.slice(toast.indexOf("«"), toast.indexOf("«") + 120) : toast.slice(0, 120), producer: props.producer, author: props.author };
    checks.inPlace = before >= 3 && after === 0 && /pièces jointes/.test(toast) && !props.producer && !props.author;
    await actions.closeDoc(doc.id);

    step = "scripts dans une copie";
    const calc = await engine.open(dir + "13-formulaire-calculs.pdf");
    const res = await engine.clean(calc.id, { metadata: false, attachments: false, scripts: true, comments: false, bookmarks: false, hiddenText: false, hiddenLayers: false }, dir + "calculs-sans-scripts.pdf");
    engine.close(res.info.id);
    r.scripts = { scripts: res.report.scripts, path: res.save.path.split(/[\/]/).pop() };
    checks.scripts = res.report.scripts >= 1 && /calculs-sans-scripts\.pdf$/.test(res.save.path);

    step = "calques masqués";
    const layered = await engine.open(dir + "calques-masques.pdf");
    const peeled = await engine.clean(layered.id, { metadata: false, attachments: false, scripts: false, comments: false, bookmarks: false, hiddenText: false, hiddenLayers: true }, dir + "sans-calques.pdf");
    const left = (await engine.textLayer(peeled.info.id, 0)).flat().map((w) => w.t).join("");
    engine.close(peeled.info.id);
    r.layers = { removed: peeled.report.hiddenLayers, left };
    checks.layers = peeled.report.hiddenLayers === 2 && left.includes("Visible") && !left.includes("SECRET");

    step = "exporter en texte";
    const t = await actions.openPath(dir + "01-texte-10p.pdf");
    if (!t) throw new Error("01-texte-10p.pdf introuvable");
    await waitFor(() => (actions.activeId() === t.id ? actions.doc() : null));
    const textBtn = await waitFor(() => Array.from(document.querySelectorAll<HTMLButtonElement>('button[aria-label="Exporter en texte"]')).find((b) => !b.closest("[hidden]") && !b.disabled), 4000);
    const exp = await engine.exportText(t.id, [], dir + "texte-exporte.txt");
    const one = await engine.exportText(t.id, [1], dir + "page-2.txt");
    r.text = { button: !!textBtn, chars: exp.chars, page2: one.chars };
    checks.text = !!textBtn && exp.chars > 2000 && one.chars > 100 && one.chars < exp.chars / 5;
    await actions.closeDoc(t.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length === 4;
  return r;
}

/** Phase 2, lecture par les balises : ce qu'un lecteur d'écran trouve dans la page d'un document
 *  balisé (titres, listes, tableau, image décrite, langue, ordre), les passages de la lecture à voix
 *  haute, les lignes d'un document sans balises, et une sélection sur deux pages. */
async function runPhase2Reading(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const layer = (kind: string, page = 0) => Array.from(document.querySelectorAll<HTMLElement>(`[data-page-index="${page}"] [data-reading="${kind}"]`)).find((e) => !e.closest("[hidden]"));
  let step = "début";
  try {
    step = "document balisé";
    const doc = await actions.openPath(dir + "balise.pdf");
    if (!doc) throw new Error("balise.pdf introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const tags = await waitFor(() => layer("tags"), 8000);
    const texts = (sel: string) => Array.from(tags.querySelectorAll<HTMLElement>(sel)).map((e) => (e.textContent ?? "").trim());
    const heads = Array.from(tags.querySelectorAll<HTMLElement>('[role="heading"]')).map((e) => `${e.getAttribute("aria-level")} ${e.textContent}`);
    const all = tags.textContent ?? "";
    const place = (t: string) => Array.from(tags.querySelectorAll<HTMLElement>('[role="paragraph"]')).find((e) => e.textContent?.startsWith(t))?.getBoundingClientRect();
    r.tagged = {
      lang: tags.lang,
      heads,
      items: tags.querySelectorAll('[role="list"] > [role="listitem"]').length,
      headers: texts('[role="table"] [role="columnheader"]'),
      rowHeaders: texts('[role="table"] [role="rowheader"]'),
      span: tags.querySelector('[role="cell"][aria-colspan]')?.getAttribute("aria-colspan"),
      image: tags.querySelector('[role="img"]')?.getAttribute("aria-label"),
      english: tags.querySelector<HTMLElement>('[lang="en"]')?.textContent,
      wordsHidden: tags.parentElement?.querySelector(".pdf-text-layer")?.getAttribute("aria-hidden"),
    };
    const t = r.tagged as Record<string, unknown>;
    checks.tagged =
      t.lang === "fr" &&
      heads.join("|") === "1 Rapport annuel|2 Deux colonnes|2 Liste|2 Tableau|2 Image" &&
      t.items === 5 &&
      (t.headers as string[]).join() === "Ville,Habitants" &&
      (t.rowHeaders as string[]).join() === "Lyon" &&
      t.span === "2" &&
      t.image === "Courbe des ventes en hausse" &&
      (t.english as string).startsWith("This sentence") &&
      t.wordsHidden === "true";
    // La première colonne du document est affichée à droite : lue d'abord, et à sa place.
    checks.order = all.indexOf("Premier texte") < all.indexOf("Second texte") && (place("Premier")?.left ?? 0) > (place("Second")?.left ?? 1e9);

    step = "voix haute";
    const reading = await engine.reading(doc.id, 0);
    const passages = reading ? readingPassages(reading) : [];
    r.speech = passages;
    checks.speech = passages[0]?.text === "Rapport annuel" && passages.some((p) => p.text === "Lyon, 520 000") && passages.some((p) => p.text.endsWith("Courbe des ventes en hausse")) && passages[passages.length - 1]?.lang === "en";
    if (pauseMs) await sleep(pauseMs);
    await actions.closeDoc(doc.id);

    step = "champs à leur place";
    const form = await actions.openPath(dir + "08-formulaire-acroform.pdf");
    if (!form) throw new Error("formulaire introuvable");
    await waitFor(() => (actions.activeId() === form.id ? actions.doc() : null));
    const formLines = await waitFor(() => layer("lines"), 8000);
    const inputs = await waitFor(() => {
      const f = Array.from(formLines.closest("[data-page-index]")!.querySelectorAll<HTMLElement>("input, select, textarea"));
      return f.length ? f : null;
    }, 5000);
    // Chaque champ est rattaché une fois, et une seule, à une ligne du texte.
    r.fields = inputs.map((f) => {
      const at = Array.from(formLines.querySelectorAll(`[aria-owns="${CSS.escape(f.id)}"]`));
      return `${f.getAttribute("aria-label")} → ${at.length === 1 ? (at[0]!.closest('[role="paragraph"]')?.textContent ?? "tête de page") : `${at.length} fois`}`;
    });
    if (pauseMs) await sleep(pauseMs * 4);
    checks.fields = (r.fields as string[]).some((x) => /^Nom → Nom/.test(x)) && !(r.fields as string[]).some((x) => x.endsWith("fois"));
    await actions.closeDoc(form.id);

    step = "document sans balises";
    const copy = dir + "lecture.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], copy, { size: { kind: "a4" }, margin: 0 });
    const plain = await actions.openPath(copy);
    if (!plain) throw new Error("lecture.pdf introuvable");
    await waitFor(() => (actions.activeId() === plain.id ? actions.doc() : null));
    await waitFor(() => layer("lines"), 8000);
    // Assez petit pour que les deux premières pages soient affichées.
    for (let i = 0; i < 4; i++) key("-", { ctrlKey: true });
    const lines = await waitFor(() => layer("lines"), 8000);
    const next = await waitFor(() => layer("lines", 1), 8000);
    r.plain = { paragraphs: lines.querySelectorAll('[role="paragraph"]').length, first: lines.firstElementChild?.textContent };
    checks.plain = lines.querySelectorAll('[role="paragraph"]').length > 10 && (lines.firstElementChild?.textContent ?? "").startsWith("Texte simple");

    step = "sélection sur deux pages";
    const root = lines.closest("[data-page-index]")?.parentElement as HTMLElement;
    const words = (l: HTMLElement) => Array.from(l.parentElement?.querySelectorAll<HTMLElement>(".pdf-text-layer [data-w]") ?? []);
    const [w1, w2] = [words(lines), words(next)];
    const from = w1[w1.length - 3]?.firstChild;
    const to = w2[2]?.firstChild;
    const sel = window.getSelection();
    if (!from || !to || !sel) throw new Error("mots introuvables");
    sel.setBaseAndExtent(from, 0, to, to.textContent?.length ?? 0);
    const wanted = [...w1.slice(-3), ...w2.slice(0, 3)].map((e) => e.textContent?.trim()).join(" ");
    const got = sel.toString().replace(/\s+/g, " ").trim();
    const rects = selectionToPageRects(root);
    const tallest = Math.max(...Array.from(rects.values()).flat().map((q) => q[3] - q[1]));
    const rawTallest = Math.max(...Array.from(sel.getRangeAt(0).getClientRects()).map((q) => q.height));
    r.selection = { wanted, got, pages: Array.from(rects.keys()), tallest, rawTallest };
    checks.selection = got === wanted && rects.size === 2 && tallest < 40;
    sel.removeAllRanges();
    step = "commentaire à sa place";
    // Un commentaire est annoncé là où il est posé.
    await actions.doc()!.createNote(0, 60, 60, "Remarque lue à sa place");
    checks.comment = await waitFor(() => layer("lines")?.querySelector('[role="note"]')?.textContent?.includes("Remarque lue à sa place"), 4000).catch(() => false) === true;
    await actions.closeDoc(plain.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length === 7;
  return r;
}

/** Phase 2, « Liens » : l'outil s'ouvre depuis la barre ; un rectangle tracé crée un lien vers une
 *  adresse web ; un clic sur le lien le change en lien vers une page ; une adresse dangereuse est
 *  refusée dans la boîte ; le lien est supprimé, la suppression annulée depuis la notification ;
 *  enregistré et relu. */
async function runPhase2Links(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <T extends Element>(sel: string) => Array.from(document.querySelectorAll<T>(sel)).find((el) => !el.closest("[hidden]") && !el.closest(".hidden"));
  const dialogButton = (text: string) => Array.from(document.querySelectorAll<HTMLButtonElement>("[role='dialog'] button")).find((b) => b.textContent?.trim() === text);
  const click = async (text: string) =>
    (await waitFor(() => {
      const b = dialogButton(text);
      return b && !b.disabled && b.getAttribute("aria-disabled") !== "true" ? b : null;
    }, 4000)).click();
  let step = "début";
  try {
    const work = dir + "liens.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const gen = () => actions.openDocs().find((d) => d.id === doc.id)?.generation ?? 0;
    const links = () => engine.links(doc.id, 0);
    const page0 = await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>('[data-page-index="0"]')).find((el) => !el.closest("[hidden]") && el.querySelector("img")), 8000);
    const waitGen = async (g: number) => waitFor(() => (gen() > g && !visible("[data-link-dialog]") ? true : null), 10000);

    step = "outil";
    (await waitFor(() => Array.from(document.querySelectorAll<HTMLButtonElement>('button[aria-label="Liens"]')).find((b) => !b.closest("[hidden]") && !b.disabled), 4000)).click();
    await waitFor(() => visible("[data-link-bar]"), 4000);
    checks.tool = true;

    step = "créer";
    // Le calque de dessin est recréé à chaque relecture du document : cherché à chaque geste.
    const getLayer = () => waitFor(() => page0.querySelector<HTMLElement>("[data-draw-layer]"), 4000);
    const fire = async (type: string, pts: [number, number][]) => {
      const layer = await getLayer();
      const lr = layer.getBoundingClientRect();
      for (const [fx, fy] of pts) layer.dispatchEvent(new PointerEvent(type, { clientX: lr.left + lr.width * fx, clientY: lr.top + lr.height * fy, pointerId: 12, button: 0, bubbles: true, cancelable: true }));
    };
    const drag = async (x0: number, y0: number, x1: number, y1: number) => {
      await fire("pointerdown", [[x0, y0]]);
      await fire("pointermove", [1, 2, 3, 4, 5].map((i) => [x0 + ((x1 - x0) * i) / 5, y0 + ((y1 - y0) * i) / 5] as [number, number]));
      await fire("pointerup", [[x1, y1]]);
    };
    const tap = async (fx: number, fy: number) => {
      await fire("pointerdown", [[fx, fy]]);
      await fire("pointerup", [[fx, fy]]);
    };
    await drag(0.2, 0.3, 0.45, 0.34);
    const input = await waitFor(() => visible<HTMLInputElement>("[data-link-dialog] input[type='text'], [data-link-dialog] input:not([type])"), 4000);
    setNativeValue(input, "exemple.fr/contact");
    let g = gen();
    await click("Créer le lien");
    await waitGen(g);
    let l = await links();
    const boxes = await waitFor(() => (page0.querySelectorAll("[data-link-box]").length === 1 ? true : null), 4000).catch(() => false);
    r.created = { links: l.length, action: l[0]?.action, boxes };
    checks.created = l.length === 1 && l[0]?.action.kind === "uri" && (l[0].action as { uri: string }).uri === "https://exemple.fr/contact" && boxes === true;

    step = "modifier : ouvrir le lien";
    await tap(0.32, 0.32);
    await waitFor(() => (visible("[data-link-dialog]") && dialogButton("Supprimer le lien") ? true : null), 4000);
    step = "modifier : choisir une page";
    const radio = await waitFor(() => Array.from(document.querySelectorAll<HTMLLabelElement>("[data-link-dialog] label")).find((x) => x.textContent?.includes("Une page de ce document")), 3000);
    radio.click();
    const pageInput = await waitFor(() => {
      const i = visible<HTMLInputElement>("[data-link-dialog] input[inputmode='numeric']");
      return i ?? null;
    }, 3000);
    setNativeValue(pageInput, "3");
    step = "modifier : enregistrer";
    g = gen();
    await click("Enregistrer");
    await waitGen(g);
    l = await links();
    r.updated = { links: l.length, action: l[0]?.action };
    checks.updated = l.length === 1 && l[0]?.action.kind === "goto" && (l[0].action as { page: number }).page === 2;

    step = "adresse refusée";
    await drag(0.2, 0.5, 0.45, 0.54);
    const input2 = await waitFor(() => visible<HTMLInputElement>("[data-link-dialog] input[type='text'], [data-link-dialog] input:not([type])"), 4000);
    setNativeValue(input2, "javascript:alert(1)");
    await click("Créer le lien");
    const refused = await waitFor(() => (/Adresse non valide/.test(visible("[data-link-dialog]")?.textContent ?? "") ? true : null), 5000).catch(() => false);
    await click("Annuler");
    await waitFor(() => (!visible("[data-link-dialog]") ? true : null), 3000);
    r.refused = { refused, links: (await links()).length };
    checks.refused = refused === true && (await links()).length === 1;

    step = "supprimer et annuler";
    await tap(0.32, 0.32);
    g = gen();
    await click("Supprimer le lien");
    await waitGen(g);
    const afterDelete = (await links()).length;
    const g1 = gen();
    const undo = await waitFor(() => Array.from(document.querySelectorAll<HTMLButtonElement>('[aria-label="Notifications"] button')).find((b) => b.textContent?.trim() === "Annuler" && /Lien supprimé/.test(b.parentElement?.textContent ?? "")), 4000);
    undo.click();
    await waitFor(() => (gen() > g1 ? true : null), 8000);
    const afterUndo = (await links()).length;
    r.deleted = { afterDelete, afterUndo };
    checks.deleted = afterDelete === 0 && afterUndo === 1;

    step = "enregistrer, relire";
    const saved = await actions.save(doc.id);
    actions.doc()?.setTool("select");
    await actions.closeDoc(doc.id);
    await sleep(200);
    const back = await actions.openPath(work);
    if (!back) throw new Error("relecture impossible");
    await waitFor(() => (actions.activeId() === back.id ? actions.doc() : null));
    const rl = await engine.links(back.id, 0);
    r.reload = { saved, links: rl.length, action: rl[0]?.action };
    checks.reload = saved && rl.length === 1 && rl[0]?.action.kind === "goto";
    await actions.closeDoc(back.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 6;
  return r;
}

/** Phase 2, « Images de la page » : ajouter, glisser, redimensionner, flèches, pivoter, remplacer,
 *  supprimer, annuler, enregistrer. */
async function runPhase2PageImages(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  let step = "début";
  try {
    const work = dir + "images-page.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    const a = await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    // Image de test : une page du document exportée en PNG, puis en JPEG.
    step = "fichiers image";
    const png = (await engine.exportImage(doc.id, 1, { format: "png", dpi: 72, quality: 90, annotations: false }, dir + "image-a.png", false)).path;
    const jpg = (await engine.exportImage(doc.id, 2, { format: "jpeg", dpi: 96, quality: 90, annotations: false }, dir + "image-b.jpg", false)).path;
    const list = async () => (await engine.pageImages(doc.id, 0, null)).images;
    const start = (await list()).length;
    const page0 = await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>('[data-page-index="0"]')).find((el) => !el.closest("[hidden]") && el.querySelector("img")), 8000);
    const k = page0.getBoundingClientRect().width / Number(page0.dataset.pw);
    const chosen = () => page0.querySelector<HTMLElement>('[data-page-image][aria-pressed="true"]');
    const near = (p: number[], q: number[], tol = 1.5) => p.every((v, i) => Math.abs(v - (q[i] ?? 0)) <= tol);
    const settled = () => waitFor(() => (document.querySelector('[data-image-bar][aria-busy="false"]') ? true : null), 15000);
    const last = async () => {
      await settled();
      return (await list()).at(-1)!;
    };
    const drag = async (el: HTMLElement, dx: number, dy: number, opts: PointerEventInit = {}) => {
      const b = el.getBoundingClientRect();
      const at = [b.left + b.width / 2, b.top + b.height / 2] as const;
      const fire = (type: string, f: number) => el.dispatchEvent(new PointerEvent(type, { clientX: at[0] + dx * k * f, clientY: at[1] + dy * k * f, pointerId: 14, button: 0, bubbles: true, cancelable: true, ...opts }));
      fire("pointerdown", 0);
      for (const f of [0.3, 0.6, 1]) fire("pointermove", f);
      fire("pointerup", 1);
      await sleep(30);
    };

    step = "outil";
    (await waitFor(() => Array.from(document.querySelectorAll<HTMLButtonElement>('button[aria-label="Images"]')).find((b) => !b.closest("[hidden]") && !b.disabled), 4000)).click();
    await waitFor(() => page0.querySelector("[data-page-images]"), 6000);
    checks.tool = true;

    step = "ajouter";
    await a.addImages([png]);
    let img = await last();
    const added = [...img.rect];
    await waitFor(chosen, 4000);
    r.added = { count: (await list()).length - start, rect: added, pixels: img.pixels };
    checks.added = (await list()).length === start + 1 && img.rect[2] > 50 && !!chosen();

    step = "glisser";
    await drag(chosen()!, -40, 30);
    img = await last();
    r.moved = img.rect;
    checks.moved = near(img.rect, [added[0]! - 40, added[1]! + 30, added[2]!, added[3]!]);

    step = "redimensionner";
    const before = [...img.rect];
    await drag(await waitFor(() => page0.querySelector<HTMLElement>('[data-image-handle="1,1"]'), 3000), 30, 0);
    img = await last();
    const ratio = before[2]! / before[3]!;
    r.resized = img.rect;
    checks.resized = near(img.rect, [before[0]!, before[1]!, before[2]! + 30, (before[2]! + 30) / ratio]);

    step = "flèches";
    const b2 = [...img.rect];
    document.querySelector<HTMLElement>('[role="document"]')?.focus();
    for (let i = 0; i < 5; i++) key("ArrowRight");
    key("ArrowDown", { shiftKey: true });
    await sleep(500);
    img = await last();
    r.nudged = img.rect;
    checks.nudged = near(img.rect, [b2[0]! + 5, b2[1]! + 10, b2[2]!, b2[3]!]);

    step = "pivoter";
    const barButton = (text: string) =>
      waitFor(() => Array.from(document.querySelectorAll<HTMLButtonElement>("[data-image-bar] button")).find((b) => b.textContent?.trim() === text && !b.disabled && b.getAttribute("aria-disabled") !== "true"), 4000);
    const b3 = [...img.rect];
    (await barButton("Pivoter")).click();
    await sleep(50);
    img = await last();
    r.rotated = img.rect;
    checks.rotated = near([img.rect[2], img.rect[3]], [b3[3]!, b3[2]!]);

    step = "remplacer";
    await a.replaceImage(jpg);
    img = await last();
    r.replaced = { rect: img.rect, pixels: img.pixels };
    checks.replaced = (await list()).length === start + 1 && img.pixels[0] > 700 && !!(await waitFor(chosen, 4000));

    step = "fichier refusé";
    await a.addImages([dir + "01-texte-10p.pdf"]);
    checks.refused = (await waitFor(() => (/pas une image lisible/.test(document.querySelector('[aria-label="Notifications"]')?.textContent ?? "") ? true : null), 4000).catch(() => false)) === true && (await list()).length === start + 1;

    step = "supprimer et annuler";
    const box = await waitFor(() => Array.from(page0.querySelectorAll<HTMLElement>("[data-page-image]")).at(-1), 6000);
    await drag(box, 0, 0);
    await waitFor(chosen, 3000);
    key("Delete");
    await sleep(50);
    await settled();
    const afterDelete = (await list()).length - start;
    key("z", { ctrlKey: true });
    const undone = await until(async () => (await list()).length === start + 1, 8000);
    r.deleted = { afterDelete, undone };
    checks.deleted = afterDelete === 0 && undone === true;

    step = "enregistrer, relire";
    const saved = await actions.save(doc.id);
    actions.doc()?.setTool("select");
    await actions.closeDoc(doc.id);
    await sleep(200);
    const back = await actions.openPath(work);
    if (!back) throw new Error("relecture impossible");
    const again = (await engine.pageImages(back.id, 0, null)).images;
    const text = (await engine.textLayer(back.id, 0)).length;
    r.reload = { saved, images: again.length - start, rect: again.at(-1)?.rect, lines: text };
    checks.reload = saved && again.length === start + 1 && near(again.at(-1)!.rect, img.rect) && text > 0;
    await actions.closeDoc(back.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 10;
  return r;
}

/** Phase 2, « Champs de formulaire » : tracer, régler, ajouter un choix, aligner, ordonner, supprimer,
 *  annuler, remplir, enregistrer et relire. */
async function runPhase2Forms(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  let step = "début";
  try {
    const work = dir + "formulaire-cree.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    const a = await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const page0 = await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>('[data-page-index="0"]')).find((el) => !el.closest("[hidden]") && el.querySelector("img")), 8000);
    const k = page0.getBoundingClientRect().width / Number(page0.dataset.pw);
    const list = async () => (await engine.formEdit(doc.id, 0, null, null)).fields;
    const near = (p: number[], q: number[], tol = 1.5) => p.every((v, i) => Math.abs(v - (q[i] ?? 0)) <= tol);
    // Les autres onglets ont la même barre, cachée.
    const bar = () => Array.from(document.querySelectorAll<HTMLElement>("[data-form-bar]")).find((b) => !b.closest("[hidden]"));
    const settled = () => waitFor(() => (bar()?.getAttribute("aria-busy") === "false" ? true : null), 15000);
    const layer = () => waitFor(() => page0.querySelector<HTMLElement>("[data-form-layer]"), 6000);
    const box = (i: number) => waitFor(() => page0.querySelector<HTMLElement>(`[data-form-field="${i}"]`), 6000);
    /** Glisser (ou clic) entre deux points de l'écran. */
    const drag = async (el: HTMLElement, x: number, y: number, dx: number, dy: number, opts: PointerEventInit = {}) => {
      const fire = (type: string, f: number) => el.dispatchEvent(new PointerEvent(type, { clientX: x + dx * f, clientY: y + dy * f, pointerId: 15, button: 0, bubbles: true, cancelable: true, ...opts }));
      fire("pointerdown", 0);
      if (dx || dy) for (const f of [0.3, 0.6, 1]) fire("pointermove", f);
      fire("pointerup", 1);
      await sleep(40);
      await settled();
    };
    const onPage = async (x: number, y: number, w: number, h: number) => {
      const el = await layer();
      const b = el.getBoundingClientRect();
      await drag(el, b.left + x * k, b.top + y * k, w * k, h * k);
    };
    const onField = async (i: number, dx = 0, dy = 0, opts: PointerEventInit = {}) => {
      const el = await box(i);
      const b = el.getBoundingClientRect();
      await drag(el, b.left + b.width / 2, b.top + b.height / 2, dx * k, dy * k, opts);
    };
    const pressed = (label: string) => waitFor(() => Array.from(bar()?.querySelectorAll<HTMLButtonElement>("button") ?? []).find((b) => (b.getAttribute("aria-label") ?? b.textContent?.trim()) === label && !b.disabled && b.getAttribute("aria-disabled") !== "true"), 4000);
    /** Appui de souris sur une commande de la barre (un simple « click » compterait comme le clavier) ;
     *  React Aria déclenche lui-même le clic peu après. */
    const kind = async (label: string) => {
      const b = await pressed(label);
      const c = b.getBoundingClientRect();
      const o = { clientX: c.left + 5, clientY: c.top + 5, pointerId: 1, pointerType: "mouse", button: 0, width: 1, height: 1, pressure: 0.5, detail: 1, bubbles: true, cancelable: true };
      b.dispatchEvent(new PointerEvent("pointerdown", o));
      b.dispatchEvent(new PointerEvent("pointerup", o));
      await waitFor(() => (b.getAttribute("aria-pressed") === "true" ? true : null), 3000);
    };
    const menu = async (label: string) => {
      (await pressed("Disposer")).click();
      (await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>('[role="menuitem"]')).find((m) => m.textContent?.trim() === label), 4000)).click();
      await waitFor(() => (document.querySelector('[role="menu"]') ? null : true), 4000);
      await sleep(40);
      await settled();
    };

    step = "outil";
    (await waitFor(() => Array.from(document.querySelectorAll<HTMLButtonElement>('button[aria-label="Champs de formulaire"]')).find((b) => !b.closest("[hidden]") && !b.disabled), 4000)).click();
    await layer();
    checks.tool = true;

    step = "tracer un champ";
    await kind("Champ de texte");
    await onPage(60, 60, 180, 22);
    let f = await list();
    r.drawn = f.map((x) => [x.kind, x.name, x.rect]);
    checks.drawn = f.length === 1 && f[0]!.kind === "text" && near(f[0]!.rect, [60, 60, 180, 22]) && (await box(f[0]!.index)).getAttribute("aria-pressed") === "true";
    const text = f[0]!.index;

    step = "régler";
    (await pressed("Régler…")).click();
    const dlg = await waitFor(() => document.querySelector<HTMLElement>("[data-field-dialog]"), 5000);
    const inputs = Array.from(dlg.querySelectorAll<HTMLInputElement>('input[type="text"]'));
    setNativeValue(inputs[0]!, "a.b");
    await sleep(60);
    const apply = () => Array.from(document.querySelectorAll<HTMLButtonElement>('[role="dialog"] button')).find((b) => b.textContent?.trim() === "Appliquer")!;
    apply().click();
    const refused = await waitFor(() => (/Nom refusé/.test(dlg.textContent ?? "") ? true : null), 5000).catch(() => false);
    setNativeValue(inputs[0]!, "Nom");
    setNativeValue(inputs[1]!, "Votre nom");
    await sleep(60);
    apply().click();
    await waitFor(() => (document.querySelector("[data-field-dialog]") ? null : true), 5000);
    await settled();
    f = await list();
    r.settings = { refused, name: f[0]!.name, label: f[0]!.label };
    checks.settings = refused === true && f[0]!.name === "Nom" && f[0]!.label === "Votre nom";

    step = "boutons radio";
    await kind("Bouton radio");
    await onPage(60, 120, 0, 0);
    (await pressed("Ajouter un choix")).click();
    await sleep(40);
    await settled();
    f = await list();
    const radios = f.filter((x) => x.kind === "radio");
    r.radios = radios.map((x) => [x.name, x.exportValue, x.rect]);
    checks.radios = radios.length === 2 && radios[0]!.name === radios[1]!.name && radios[0]!.exportValue !== radios[1]!.exportValue;

    step = "case à cocher";
    await kind("Case à cocher");
    await onPage(300, 200, 0, 0);
    f = await list();
    const check = f.find((x) => x.kind === "checkbox")!.index;
    checks.checkbox = f.length === 4;

    step = "déplacer et aligner";
    await onField(check, 20, 30);
    const moved = (await list()).find((x) => x.index === check)!.rect;
    await onField(text);
    await onField(check, 0, 0, { shiftKey: true });
    await menu("À gauche");
    const aligned = (await list()).find((x) => x.index === check)!.rect;
    r.aligned = { moved, aligned };
    checks.aligned = near(moved, [320, 223, 14, 14]) && near(aligned, [60, 223, 14, 14]);

    step = "flèches";
    await onField(check);
    document.querySelector<HTMLElement>('[role="document"]')?.focus();
    for (let i = 0; i < 4; i++) key("ArrowRight");
    await sleep(500);
    await settled();
    const nudged = (await list()).find((x) => x.index === check)!.rect;
    r.nudged = nudged;
    checks.nudged = near(nudged, [64, 223, 14, 14]);

    step = "ordre";
    await menu("En premier");
    const order = (await list()).map((x) => x.kind);
    r.order = order;
    checks.order = order.join() === "checkbox,text,radio,radio";

    step = "supprimer et annuler";
    await onField((await list())[0]!.index);
    key("Delete");
    await sleep(50);
    await settled();
    const afterDelete = (await list()).length;
    key("z", { ctrlKey: true });
    const undone = await until(async () => (await list()).length === 4, 8000);
    r.deleted = { afterDelete, undone };
    checks.deleted = afterDelete === 3 && undone === true;

    step = "code-barres";
    await kind("Code-barres");
    await onPage(300, 60, 100, 100);
    f = await list();
    const code = f.find((x) => x.kind === "barcode")!;
    r.barcode = { value: code.value, rect: code.rect };
    (await pressed("Régler…")).click();
    const codeDlg = await waitFor(() => document.querySelector<HTMLElement>("[data-field-dialog]"), 5000);
    const ticks = () => Array.from(codeDlg.querySelectorAll<HTMLInputElement>('fieldset input[type="checkbox"]'));
    const offered = ticks().map((c) => c.checked);
    await sleep(pauseMs);
    // La case à cocher n'est pas codée.
    ticks()[offered.length - 1]!.click();
    await sleep(60);
    apply().click();
    await waitFor(() => (document.querySelector("[data-field-dialog]") ? null : true), 5000);
    await settled();
    const fewer = (await list()).find((x) => x.kind === "barcode")!.value;
    r.barcodeSet = { offered, fewer };
    checks.barcode = near(code.rect, [300, 60, 100, 100]) && offered.length === 3 && offered.every(Boolean) && code.value.split("\n")[0]!.split("\t").length === 3 && fewer.split("\n")[0]!.split("\t").length === 2;

    step = "remplir";
    actions.doc()?.setTool("select");
    await waitFor(() => (page0.querySelector("[data-form-layer]") ? null : true), 4000);
    const input = await waitFor(() => page0.querySelector<HTMLInputElement>('input[type="text"][aria-label^="Votre nom"]'), 6000).catch(() => null);
    f = await list();
    await a.setField(0, f.find((x) => x.kind === "text")!.index, { kind: "text", value: "Élodie" });
    await a.setField(0, f.filter((x) => x.kind === "radio")[1]!.index, { kind: "checked", checked: true });
    checks.shown = !!input;
    await sleep(pauseMs);
    const coded = await waitFor(() => page0.querySelector<HTMLElement>("[data-barcode-field]"), 4000).catch(() => null);
    r.coded = coded?.getAttribute("aria-label");
    checks.coded = !!coded && /Élodie/.test(coded.getAttribute("aria-label") ?? "");

    step = "enregistrer, relire";
    const saved = await actions.save(doc.id);
    await actions.closeDoc(doc.id);
    await sleep(200);
    const back = await actions.openPath(work);
    if (!back) throw new Error("relecture impossible");
    const again = await engine.fields(back.id, 0);
    r.reload = { saved, fields: again.map((x) => [x.kind, x.name, x.value, x.checked]) };
    checks.reload = saved && back.hasForm && again.length === 5 && again.find((x) => x.kind === "barcode")!.value.includes("Élodie") && again.find((x) => x.kind === "text")!.value === "Élodie" && again.filter((x) => x.kind === "radio")[1]!.checked;
    await actions.closeDoc(back.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
    r.notices = document.querySelector('[aria-label="Notifications"]')?.textContent?.slice(-300) ?? "";
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 11;
  return r;
}

/** Phase 2, « Protéger par certificat » : identité créée et destinataire ajouté dans la boîte, droits de chacun,
 *  enregistrement qui garde la protection, ouverture avec un fichier .pfx, retrait. */
async function runPhase2Seal(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const { pickRecipients, pickCertificate } = engine;
  let step = "début";
  try {
    const visible = <E extends HTMLElement>(css: string) => Array.from(document.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]"));
    const button = (label: string) =>
      waitFor(() => visible<HTMLButtonElement>("button").find((b) => (b.getAttribute("aria-label") ?? b.textContent?.trim()) === label && !b.disabled), 6000).catch(() => {
        throw new Error(`bouton « ${label} » introuvable`);
      });
    const choose = async (scope: string, text: string) => {
      const box = await waitFor(() => visible(`${scope} label`).find((l) => l.textContent?.trim().startsWith(text)), 5000);
      (box.querySelector("input") ?? box).click();
    };
    const pfx = dir + "remi.pfx";
    await engine.createCertificate({ name: "Rémi Receveur", organization: "", email: "", file: [pfx, "essai-e2e"] });
    await engine.savePublicCertificate({ kind: "file", path: pfx, password: "essai-e2e" }, dir + "remi.cer");
    const work = dir + "certificat.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const now = () => actions.openDocs().find((d) => d.id === doc.id);

    step = "boîte";
    (await button("Protéger le document")).click();
    await choose("[data-protect]", "Par certificat");
    await waitFor(() => visible("[data-seal]")[0], 4000);
    step = "mon identité";
    if (!(await waitFor(() => visible<HTMLButtonElement>("[data-seal] button").some((b) => b.textContent?.trim() === "Enregistrer mon certificat…" && !b.disabled), 1500).catch(() => false))) {
      const field = visible<HTMLInputElement>("[data-seal] input[type='text'], [data-seal] input:not([type])")[0]!;
      setNativeValue(field, "Paule Protectrice");
      (await button("Créer l'identité")).click();
    }
    await button("Enregistrer mon certificat…");
    step = "destinataire";
    engine.pickRecipients = async () => [path];
    (await button("Ajouter un certificat…")).click();
    const refused = await waitFor(() => visible("[data-seal] [role='alert']")[0]?.textContent ?? null, 4000);
    engine.pickRecipients = async () => [dir + "remi.cer", dir + "remi.cer"];
    (await button("Ajouter un certificat…")).click();
    await waitFor(() => (visible("[data-recipient='Rémi Receveur']").length === 1 ? true : null), 4000);
    await choose("[data-seal]", "Limiter l'impression");
    await waitFor(() => visible("[data-seal] label").find((l) => l.textContent?.trim() === "Commenter"), 3000);
    await sleep(pauseMs);
    checks.refused = /pas un certificat lisible/.test(refused);
    step = "protéger";
    const g = now()!.generation;
    (await button("Protéger et enregistrer")).click();
    await waitFor(() => (now()!.generation > g && !visible("[data-protect]").length ? true : null), 10000);

    step = "droits";
    const open = async (identity?: { kind: "file"; path: string; password: string }) => {
      const d = await engine.open(work, undefined, identity);
      engine.close(d.id);
      return d;
    };
    const remi = { kind: "file" as const, path: pfx, password: "essai-e2e" };
    const [mine, his] = [await open(), await open(remi)];
    r.rights = { mine: mine.permissions, his: his.permissions, sealed: mine.sealed };
    checks.rights = mine.sealed && mine.encrypted && mine.permissions.copy && mine.permissions.assemble && his.permissions.print && !his.permissions.copy && !his.permissions.assemble;

    step = "commenter et enregistrer";
    await engine.addNote(doc.id, 0, 100, 700, "Remarque protégée", [255, 200, 0]);
    const g1 = now()!.generation;
    const saved = await engine.save(doc.id, undefined, false);
    const after = await engine.open(work, undefined, remi);
    const notes = (await engine.annotations(after.id, 0)).annots.map((a) => a.contents);
    engine.close(after.id);
    r.saved = { saved: saved.generation, g1, notes, copy: after.permissions.copy };
    checks.saved = after.sealed && notes.includes("Remarque protégée") && !after.permissions.copy;
    await actions.closeDoc(doc.id);

    step = "ouvrir avec un fichier";
    const his2 = dir + "pour-remi.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], his2, { size: { kind: "a4" }, margin: 0 });
    const d2 = await engine.open(his2);
    await engine.seal(d2.id, { owners: [], readers: [{ kind: "file", path: dir + "remi.cer" }], allowed: null }, null);
    engine.close(d2.id);
    void actions.openPath(his2);
    await waitFor(() => visible("[data-certificate-prompt]")[0], 6000);
    engine.pickCertificate = async () => pfx;
    (await button("Fichier .pfx…")).click();
    const pw = () => visible<HTMLInputElement>("[data-certificate-prompt] input[type='password']")[0];
    setNativeValue(await waitFor(pw, 4000), "faux");
    await sleep(100);
    (await button("Ouvrir")).click();
    const wrong = await waitFor(() => visible("[data-certificate-prompt] [role='alert']")[0]?.textContent ?? null, 6000);
    await sleep(pauseMs);
    setNativeValue(pw()!, "essai-e2e");
    await sleep(100);
    (await button("Ouvrir")).click();
    const opened = await waitFor(() => actions.openDocs().find((d) => d.path.endsWith("pour-remi.pdf")), 8000);
    r.prompt = { wrong };
    checks.prompt = /n'ouvre pas ce fichier/.test(wrong) && !visible("[data-certificate-prompt]").length;

    step = "retirer";
    await waitFor(() => (actions.activeId() === opened.id ? actions.doc() : null));
    (await button("Protéger le document")).click();
    (await button("Retirer la protection")).click();
    await waitFor(() => (actions.openDocs().find((d) => d.id === opened.id)!.generation > opened.generation ? true : null), 8000);
    const clear = await engine.open(his2);
    engine.close(clear.id);
    checks.removed = !clear.encrypted && !clear.sealed;
    await actions.closeDoc(opened.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
    r.notices = document.querySelector('[aria-label="Notifications"]')?.textContent?.slice(-300) ?? "";
  } finally {
    Object.assign(engine, { pickRecipients, pickCertificate });
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 5;
  return r;
}

/** Phase 2, « Articles » : tracer des cadres sur deux pages, lire de cadre en cadre au clavier, retrouver la vue,
 *  renommer, supprimer et annuler, relire le fichier enregistré. */
async function runPhase2Articles(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  let step = "début";
  try {
    const visible = <E extends HTMLElement>(css: string) => Array.from(document.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]"));
    const button = (label: string) =>
      waitFor(() => visible<HTMLButtonElement>("button").find((b) => (b.getAttribute("aria-label") ?? b.textContent?.trim()) === label && !b.disabled), 6000).catch(() => {
        throw new Error(`bouton « ${label} » introuvable`);
      });
    const work = dir + "articles.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const pageAt = (i: number) => waitFor(() => visible(`[data-page-index="${i}"]`).find((el) => el.querySelector("img")), 8000);
    await pageAt(0);
    const scroller = visible('[role="document"]')[0]!;

    step = "panneau vide";
    (await button("Articles (fils de lecture)")).click();
    (await button("Nouvel article")).click();
    const count = () => Number(visible("[data-article-count]")[0]?.dataset.articleCount ?? -1);
    await waitFor(() => (count() === 0 ? true : null), 4000);

    step = "tracer";
    const drag = async (page: number, x0: number, y0: number, x1: number, y1: number) => {
      const layer = await waitFor(() => visible(`[data-page-index="${page}"] [data-draw-layer]`)[0], 5000);
      const lr = layer.getBoundingClientRect();
      const fire = (type: string, x: number, y: number) => layer.dispatchEvent(new PointerEvent(type, { clientX: lr.left + lr.width * x, clientY: lr.top + lr.height * y, pointerId: 14, button: 0, bubbles: true, cancelable: true }));
      fire("pointerdown", x0, y0);
      await sleep(30);
      fire("pointermove", x1, y1);
      await sleep(30);
      fire("pointerup", x1, y1);
      await sleep(60);
    };
    await drag(0, 0.1, 0.1, 0.45, 0.8);
    await drag(0, 0.55, 0.1, 0.9, 0.3);
    await drag(0, 0.2, 0.85, 0.4, 0.9);
    const three = count();
    // Un clic sur un cadre le retire.
    await drag(0, 0.3, 0.87, 0.3, 0.87);
    const two = count();
    actions.doc()?.jumpTo(2);
    await sleep(200);
    await drag(1, 0.1, 0.1, 0.9, 0.25);
    r.drawn = { three, two, end: count(), shown: visible("[data-bead]").length };
    checks.drawn = three === 3 && two === 2 && count() === 3;
    await sleep(pauseMs);
    const title = await waitFor(() => visible<HTMLInputElement>('[data-article-draft] input[type="text"]')[0], 3000);
    setNativeValue(title, "Grande enquête");
    await sleep(60);
    (await button("Terminer")).click();
    const row = (name: string) => waitFor(() => visible(`[data-article="${name}"]`)[0], 8000);
    await row("Grande enquête");
    let list = (await engine.articles(doc.id, null)).articles;
    r.created = list;
    checks.created = list.length === 1 && list[0]!.beads.map((b) => b.page).join() === "0,0,1" && Math.abs(list[0]!.beads[0]!.rect[0] - 59.5) < 2 && Math.abs(list[0]!.beads[1]!.rect[1] - 84) < 2;

    step = "lire";
    actions.doc()?.jumpTo(4);
    await sleep(200);
    const zoom = () => visible('[data-page-index]')[0]!.getBoundingClientRect().width;
    const before = { width: zoom(), top: scroller.scrollTop };
    (await row("Grande enquête")).querySelector("button")!.click();
    const at = () => visible("[data-article-bar] [role='status']")[0]?.textContent ?? "";
    await waitFor(() => (at().startsWith("Cadre 1") ? true : null), 4000);
    await sleep(300);
    const seen: string[] = [];
    const inView = () => {
      const b = visible("[data-bead]")[0]?.getBoundingClientRect();
      const s = scroller.getBoundingClientRect();
      return !!b && b.left >= s.left - 1 && b.right <= s.right + 1 && b.top < s.bottom && b.bottom > s.top;
    };
    const widened = zoom() > before.width * 1.2;
    await sleep(pauseMs);
    let framed = true;
    for (let i = 0; i < 20 && at(); i++) {
      if (seen[seen.length - 1] !== at()) seen.push(at());
      framed &&= inView();
      (document.activeElement ?? scroller).dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
      await sleep(250);
    }
    await sleep(300);
    r.read = { seen, widened, framed, before, after: { width: zoom(), top: scroller.scrollTop } };
    checks.read = seen.join() === "Cadre 1 sur 3,Cadre 2 sur 3,Cadre 3 sur 3" && widened && framed;
    checks.restored = Math.abs(zoom() - before.width) < 1 && Math.abs(scroller.scrollTop - before.top) < 3;

    step = "revenir et arrêter";
    const press = async (key: string, shiftKey = false) => {
      (document.activeElement ?? scroller).dispatchEvent(new KeyboardEvent("keydown", { key, shiftKey, bubbles: true, cancelable: true }));
      await sleep(250);
    };
    (await row("Grande enquête")).querySelector("button")!.click();
    await waitFor(() => (at().startsWith("Cadre 1") ? true : null), 4000);
    await sleep(200);
    for (let i = 0; i < 12 && !at().startsWith("Cadre 2"); i++) await press("Enter");
    const onSecond = at();
    await press("Enter", true);
    const back = at();
    await press("Escape");
    r.back = { onSecond, back, end: at() };
    checks.back = onSecond.startsWith("Cadre 2") && back.startsWith("Cadre 1") && at() === "";

    step = "renommer";
    (await button("Modifier « Grande enquête »")).click();
    const field = await waitFor(() => visible<HTMLInputElement>('[data-article-draft] input[type="text"]')[0], 3000);
    setNativeValue(field, "Enquête");
    await sleep(60);
    (await button("Terminer")).click();
    await row("Enquête");
    list = (await engine.articles(doc.id, null)).articles;
    checks.renamed = list.length === 1 && list[0]!.title === "Enquête" && list[0]!.beads.length === 3;

    step = "supprimer et annuler";
    (await button("Supprimer « Enquête »")).click();
    await waitFor(() => (visible("[data-article]").length === 0 ? true : null), 8000);
    const none = (await engine.articles(doc.id, null)).articles.length;
    const undo = await waitFor(() => Array.from(document.querySelectorAll<HTMLButtonElement>('[aria-label="Notifications"] button')).find((b) => b.textContent?.trim() === "Annuler" && /Article supprimé/.test(b.parentElement?.textContent ?? "")), 4000);
    undo.click();
    const undone = await row("Enquête").then(() => true).catch(() => false);
    checks.deleted = none === 0 && undone;

    step = "enregistrer, relire";
    const saved = await actions.save(doc.id);
    await actions.closeDoc(doc.id);
    await sleep(200);
    const again = await actions.openPath(work);
    if (!again) throw new Error("relecture impossible");
    list = (await engine.articles(again.id, null)).articles;
    const count2 = (await engine.layers(again.id, { kind: "list" })).articles;
    r.reload = { saved, list, count2 };
    checks.reload = saved && list.length === 1 && list[0]!.title === "Enquête" && list[0]!.beads.length === 3 && count2 === 1;
    actions.doc()?.openPanel(null);
    await actions.closeDoc(again.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
    r.notices = document.querySelector('[aria-label="Notifications"]')?.textContent?.slice(-300) ?? "";
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 8;
  return r;
}

/** Phase 2, « Détecter les champs » : une page, tout le document, annulation, relance, page numérisée. */
async function runPhase2Detect(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  let step = "début";
  try {
    const visible = <E extends HTMLElement>(css: string) => Array.from(document.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]"));
    const bar = () => visible("[data-form-bar]")[0];
    const settled = () => waitFor(() => (bar()?.getAttribute("aria-busy") === "false" ? true : null), 15000);
    const button = (label: string) => waitFor(() => Array.from(bar()?.querySelectorAll<HTMLButtonElement>("button") ?? []).find((b) => (b.getAttribute("aria-label") ?? b.textContent?.trim()) === label && !b.disabled), 6000);
    const said = (re: RegExp) => waitFor(() => (re.test(document.body.textContent ?? "") ? true : null), 8000).catch(() => false);
    const open = async (file: string) => {
      const doc = await actions.openPath(dir + file);
      if (!doc) throw new Error(`${file} introuvable`);
      await waitFor(() => (actions.activeId() === doc.id ? true : null));
      await waitFor(() => visible('[data-page-index="0"]').find((el) => el.querySelector("img")), 8000);
      const tool = await waitFor(() => visible<HTMLButtonElement>('button[aria-label="Champs de formulaire"]').find((b) => !b.disabled), 4000);
      // L'outil est commun à tous les onglets : un second appui le quitterait.
      if (!bar()) tool.click();
      await waitFor(bar, 4000);
      return doc;
    };
    const detect = async (where: string) => {
      (await button("Détecter")).click();
      (await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>('[role="menuitem"]')).find((m) => m.textContent?.trim() === where), 4000)).click();
      await sleep(40);
      await settled();
    };

    step = "page sans rien à remplir";
    const work = dir + "formulaire-detecte.pdf";
    await engine.combine([dir + "15-formulaire-a-plat.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await open("formulaire-detecte.pdf");
    const count = async () => Promise.all([0, 1, 2].map(async (p) => (await engine.formEdit(doc.id, p, null, null)).fields.length));
    await detect("Dans cette page");
    checks.nothing = (await said(/Aucun nouvel espace à remplir repéré dans cette page/)) === true && (await count()).every((n) => n === 0);

    step = "tout le document";
    await detect("Dans tout le document");
    r.counts = await count();
    const f = (await engine.formEdit(doc.id, 1, null, null)).fields;
    r.names = f.map((x) => `${x.kind} ${x.name}`);
    checks.all = String(r.counts) === "0,8,2" && f[0]!.name === "Nom" && f[7]!.kind === "signature";
    checks.message = (await said(/10 champs créés dans 2 pages/)) === true;
    // La vue va à la première page qui a des champs, et ils y sont tous choisis.
    checks.shown = !!(await waitFor(() => (visible('[data-page-index="1"] [data-form-field][aria-pressed="true"]').length === 8 ? true : null), 6000).catch(() => null));

    step = "relancer puis annuler";
    await detect("Dans tout le document");
    checks.twice = String(await count()) === "0,8,2" && (await said(/Aucun nouvel espace à remplir repéré dans ce document/)) === true;
    (await button("Annuler")).click();
    await sleep(60);
    await settled();
    for (let i = 0; i < 40 && String(await count()) !== "0,0,0"; i++) await sleep(100);
    checks.undone = String(await count()) === "0,0,0";

    step = "page numérisée";
    await open("06-scan-sans-texte.pdf");
    const before = await button("Détecter");
    before.click();
    const item = await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>('[role="menuitem"]')).find((m) => m.textContent?.trim() === "Dans cette page"), 700).catch(() => null);
    item?.click();
    await sleep(40);
    await settled();
    checks.scan = (await said(/Cette page est une image/)) === true;
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
    checks.noError = false;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 7;
  return r;
}

/** Signer avec un certificat : outil, identité créée, cadre, champ, garde-fou, fichier .pfx. Les
 *  identités de Windows ne sont ni lues ni modifiées (magasin en mémoire pendant le scénario). */
async function runPhase2Sign(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  let step = "début";
  try {
    const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
    const click = async (label: string, root = "body") =>
      (await waitFor(() => visible<HTMLButtonElement>(`${root} button`).find((b) => (b.getAttribute("aria-label") ?? b.textContent?.trim()) === label && !b.disabled && b.getAttribute("aria-disabled") !== "true"), 6000)).click();
    const box = "[role='dialog']";
    const type = async (label: string, text: string) => {
      const l = await waitFor(() => visible<HTMLLabelElement>("[data-cert-sign] label").find((x) => x.textContent === label), 3000);
      setNativeValue(document.getElementById(l.htmlFor) as HTMLInputElement, text);
      await sleep(30);
    };
    const work = dir + "a-signer.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const gen = () => actions.openDocs().find((d) => d.id === doc.id)?.generation ?? 0;
    const signed = async (page: number) => (await engine.fields(doc.id, page)).filter((f) => f.kind === "signature" && f.readOnly);
    const page0 = () => waitFor(() => visible('[data-page-index="0"]').find((el) => el.querySelector("img")), 8000);
    const draw = async (x0: number, y0: number, x1: number, y1: number) => {
      const layer = await waitFor(() => visible('[data-page-index="0"] [data-draw-layer]')[0], 6000);
      const b = layer.getBoundingClientRect();
      const fire = (kind: string, fx: number, fy: number) => layer.dispatchEvent(new PointerEvent(kind, { clientX: b.left + b.width * fx, clientY: b.top + b.height * fy, pointerId: 14, button: 0, bubbles: true, cancelable: true }));
      fire("pointerdown", x0, y0);
      await sleep(30);
      fire("pointermove", x1, y1);
      await sleep(30);
      fire("pointerup", x1, y1);
    };

    step = "outil et cadre";
    await page0();
    // Notifications des parties précédentes : elles cacheraient la boîte.
    for (const b of document.querySelectorAll<HTMLButtonElement>('[aria-label="Notifications"] button')) if (b.getAttribute("aria-label")) b.click();
    await click("Signer (cliquez sur la page)");
    await click("Signer avec un certificat…");
    await waitFor(() => visible("[data-certsign-bar]")[0], 3000);
    await draw(0.5, 0.08, 0.92, 0.17);
    await waitFor(() => visible("[data-cert-empty]")[0], 6000);
    checks.empty = !!visible<HTMLButtonElement>(`${box} button`).find((b) => b.textContent?.trim() === "Signer et remplacer")?.disabled;

    step = "créer une identité";
    await click("Créer une identité…", box);
    await type("Nom", "Łucja Nowak");
    await type("Organisation (facultatif)", "Essais");
    await sleep(500); // laisse le temps de capturer l'écran
    await click("Créer l'identité", box);
    await waitFor(() => visible("[data-cert-preview]")[0], 15000);
    await type("Motif (facultatif)", "Bon pour accord");
    await type("Lieu (facultatif)", "Orléans");
    const preview = visible("[data-cert-preview]")[0]?.textContent ?? "";
    r.preview = preview;
    checks.preview = /Signé numériquement par Łucja Nowak.*Motif : Bon pour accord.*Lieu : Orléans/.test(preview);
    await sleep(900);

    step = "signer";
    let g = gen();
    await click("Signer et remplacer", box);
    await waitFor(() => (gen() > g && !visible("[data-cert-sign]").length ? true : null), 20000);
    const first = await signed(0);
    r.first = first.map((f) => f.rect.map(Math.round));
    checks.signed = first.length === 1 && Math.abs(first[0]!.rect[2] - 0.42 * 595) < 6;
    checks.clean = !actions.openDocs().find((d) => d.id === doc.id)?.dirty && !visible("[role='status']").some((b) => b.textContent?.includes("contient un formulaire"));
    checks.noButton = !visible("button").some((b) => b.textContent?.includes("Signer ici"));
    await page0();
    await sleep(1200);

    step = "deuxième signature";
    await click("Signer (cliquez sur la page)");
    await click("Signer avec un certificat…");
    await click("Placer sur cette page");
    // L'identité utilisée la dernière fois est proposée d'emblée.
    await waitFor(() => visible("[data-cert-preview]")[0], 6000);

    step = "horodatage sans réponse";
    // Aucun service n'écoute à cette adresse de l'ordinateur : rien ne part sur Internet, rien n'est signé.
    const asked = () => visible("[data-timestamp] input[type='checkbox']")[0] ?? document.querySelector<HTMLInputElement>("[data-timestamp] input[type='checkbox']");
    checks.stampOff = !(asked() as HTMLInputElement).checked;
    asked()!.click();
    (await waitFor(() => visible("[data-timestamp] button")[0], 3000)).click();
    (await waitFor(() => visible('[role="option"]').find((o) => o.textContent?.trim() === "Autre adresse"), 3000)).click();
    await type("Adresse du service", "http://127.0.0.1:9/tsr");
    await sleep(900);
    await click("Signer et remplacer", box);
    await waitFor(() => visible("[data-cert-sign] [role='alert']").find((a) => a.textContent?.includes("rien n'a été signé")), 25000);
    checks.stampRefused = (await signed(0)).length === 1;
    await sleep(600);
    asked()!.click();
    await waitFor(() => (visible("[data-timestamp] button").length ? null : true), 3000);

    step = "signer sans horodatage";
    g = gen();
    await click("Signer et remplacer", box);
    await waitFor(() => (gen() > g && !visible("[data-cert-sign]").length ? true : null), 20000);
    checks.second = (await signed(0)).length === 2;

    step = "fichier .pfx";
    const pfx = dir + "essai.pfx";
    const made = await engine.createCertificate({ name: "Jean Essai", organization: "", email: "", file: [pfx, "essai-e2e"] });
    const wrong = await engine.checkCertificate({ kind: "file", path: pfx, password: "autre" }).then(() => "ouvert", String);
    const opened = await engine.checkCertificate({ kind: "file", path: pfx, password: "essai-e2e" });
    checks.pfx = wrong.includes("wrong_password") && opened.id === made.id && opened.selfSigned && !opened.problem && (await engine.certificates()).every((i) => i.id !== made.id);

    step = "champ existant";
    const form = await actions.openPath(dir + "01-texte-10p.pdf");
    if (!form) throw new Error("document à champ introuvable");
    await engine.formEdit(form.id, 0, { kind: "add", field: "signature", rect: [72, 600, 200, 60], base: "Accord", choice: "" }, null);
    const target = (await engine.fields(form.id, 0)).find((f) => f.kind === "signature")!;
    const out = await engine.certSign(form.id, { page: 0, field: target.index, rect: target.rect, source: { kind: "file", path: pfx, password: "essai-e2e" }, reason: "", location: "", lines: ["Signé par Jean Essai"] }, false, null, dir + "champ-signe.pdf");
    const after = (await engine.fields(form.id, 0)).filter((f) => f.kind === "signature");
    r.field = { count: out.info.signatureCount, names: after.map((f) => f.name) };
    checks.field = out.info.signatureCount === 1 && after.length === 1 && after[0]!.readOnly && out.save.path.endsWith("champ-signe.pdf");
    await actions.closeDoc(form.id);
    await waitFor(() => (actions.openDocs().some((d) => d.id === form.id) ? null : true), 4000);

    step = "commentaire après signature";
    await engine.addNote(doc.id, 0, 60, 300, "Reçu", [255, 225, 77]);
    checks.noteSaved = await actions.save(doc.id);

    step = "garde-fou";
    await engine.pages(doc.id, { kind: "delete", pages: [9] });
    checks.refused = !(await actions.save(doc.id));
    await waitFor(() => visible("[role='alertdialog']").find((d) => d.textContent?.includes("ne sera plus valide")), 4000);
    await sleep(600);
    await click("Annuler", "[role='alertdialog']");
    await waitFor(() => (visible("[role='alertdialog']").length ? null : true), 3000);
    const again = await engine.certSign(doc.id, { page: 0, field: null, rect: [60, 60, 200, 60], source: { kind: "file", path: pfx, password: "essai-e2e" }, reason: "", location: "", lines: [] }, false, null, null).then(() => "signé", String);
    checks.protected = again.includes("breaks_signature");
    checks.forced = !(await actions.save(doc.id));
    await click("Enregistrer quand même", "[role='alertdialog']");
    checks.forced &&= !!(await waitFor(() => (document.querySelector('[aria-label="Notifications"]')?.textContent?.includes("a-signer.pdf") ? true : null), 6000).catch(() => null));
    await actions.closeDoc(doc.id);
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 14;
  return r;
}

/** Certifier un document : choix du niveau, panneau Signatures, avertissement avant d'enregistrer ce que
 *  l'auteur ne permet pas, certification proposée à la première signature seulement. */
async function runPhase2Certify(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  let step = "début";
  try {
    const visible = <E extends HTMLElement>(css: string) => Array.from(document.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
    const click = async (label: string, root = "body") =>
      (await waitFor(() => visible<HTMLButtonElement>(`${root} button`).find((b) => (b.getAttribute("aria-label") ?? b.textContent?.trim()) === label && !b.disabled && b.getAttribute("aria-disabled") !== "true"), 6000)).click();
    const box = "[role='dialog']";
    const input = (label: string) => visible<HTMLElement>("[data-certify] label").find((l) => l.textContent?.includes(label))?.querySelector<HTMLInputElement>("input") ?? null;
    const preview = () => visible("[data-cert-preview]")[0]?.textContent ?? "";
    const work = dir + "a-certifier.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    // Magasin de certificats en mémoire pendant le scénario : rien n'est ajouté à Windows.
    await engine.createCertificate({ name: "Anne Autrice", organization: "", email: "", file: null });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const gen = () => actions.openDocs().find((d) => d.id === doc.id)?.generation ?? 0;
    await waitFor(() => visible('[data-page-index="0"] img')[0], 8000);
    for (const b of document.querySelectorAll<HTMLButtonElement>('[aria-label="Notifications"] button')) if (b.getAttribute("aria-label")) b.click();
    const openDialog = async () => {
      await click("Signer (cliquez sur la page)");
      await click("Signer avec un certificat…");
      await click("Placer sur cette page");
      await waitFor(() => (preview() ? true : null), 8000);
    };

    step = "choisir le niveau";
    await openDialog();
    const before = preview();
    checks.offered = before.includes("Signé numériquement par") && !visible("[data-certify] input[type='radio']").length;
    (await waitFor(() => input("Certifier le document"), 3000)).click();
    await waitFor(() => (visible("[data-certify] input[type='radio']").length === 3 ? true : null), 3000);
    checks.level = !!input("Remplir les formulaires et signer")?.checked && preview().includes("Certifié par");
    await sleep(100 + pauseMs);

    step = "certifier";
    let g = gen();
    await click("Signer et remplacer", box);
    await waitFor(() => (gen() > g && !visible("[data-cert-sign]").length ? true : null), 20000);
    const [report] = await engine.signatures(doc.id);
    r.report = report && { purpose: report.purpose, allowed: report.allowed, verdict: report.verdict };
    checks.certified = report?.purpose === "certification" && report.allowed === 2 && report.verdict === "valid" && report.current;

    step = "panneau";
    if (!visible("[data-signatures]").length) await click("Signatures (1)");
    const card = await waitFor(() => visible("[data-signature]")[0], 6000);
    r.card = card.textContent?.slice(0, 200);
    checks.panel = !!card.textContent?.includes("Certifié par son auteur. Il permet seulement de remplir les champs et de signer.");
    await sleep(pauseMs);

    step = "modification interdite";
    await engine.addNote(doc.id, 0, 60, 300, "Remarque", [255, 225, 77]);
    const again = await engine.certSign(doc.id, { page: 0, field: null, rect: [60, 60, 200, 60], source: { kind: "store", id: (await engine.certificates()).find((i) => i.name === "Anne Autrice")!.id }, reason: "", location: "", lines: [] }, false, null, null).then(() => "signé", String);
    checks.signRefused = again.includes("breaks_certification");
    checks.warned = !(await actions.save(doc.id)) && !!(await waitFor(() => visible("[role='alertdialog']").find((d) => d.textContent?.includes("ne permet pas ces modifications")), 4000).catch(() => null));
    await sleep(100 + pauseMs);
    await click("Annuler", "[role='alertdialog']");
    await waitFor(() => (visible("[role='alertdialog']").length ? null : true), 3000);
    checks.untouched = (await engine.signatures(doc.id))[0]?.verdict === "valid";

    step = "enregistrer quand même";
    g = gen();
    await actions.save(doc.id);
    await click("Enregistrer quand même", "[role='alertdialog']");
    await waitFor(() => (gen() > g ? true : null), 8000);
    const [after] = await engine.signatures(doc.id);
    r.after = after && { verdict: after.verdict, breaking: after.breaking };
    checks.told = after?.verdict === "changed" && after.breaking.join() === "comments";

    step = "deuxième signature";
    await openDialog();
    checks.once = !visible("[data-certify]").length;
    await click("Annuler", box);
    await waitFor(() => (visible("[data-cert-sign]").length ? null : true), 3000);
    await actions.closeDoc(doc.id);
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 9;
  return r;
}

/** Remplacer des pages : boîte ouverte depuis l'organisation, aperçus, nombres différents, annuler,
 *  enregistrer et relire ; commentaire gardé, document protégé refusé. */
async function runPhase2Replace(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  let step = "début";
  try {
    const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
    const click = async (label: string, root = "body") =>
      (await waitFor(() => visible<HTMLButtonElement>(`${root} button`).find((b) => (b.getAttribute("aria-label") ?? b.textContent?.trim()) === label && !b.disabled), 6000)).click();
    const labels = async (id: number, count: number) => {
      const out: string[] = [];
      for (let p = 0; p < count; p++) out.push(/—page(\d+)/.exec((await engine.textLayer(id, p)).flat().map((w) => w.t).join("").replace(/\s/g, ""))?.[1] ?? "-");
      return out.join();
    };

    step = "documents";
    const work = dir + "a-remplacer.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const other = await actions.openPath(dir + "16-contrat-v1.pdf");
    const doc = await actions.openPath(work);
    if (!other || !doc) throw new Error("documents introuvables");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    await engine.addNote(doc.id, 1, 60, 300, "À garder", [255, 225, 77]);
    const info = () => actions.openDocs().find((d) => d.id === doc.id);

    step = "page choisie";
    await click("Organiser les pages");
    const grid = (await waitFor(() => visible("[data-organize] [role='grid']")[0], 6000)) as HTMLElement;
    const rows = () => Array.from(grid.querySelectorAll<HTMLElement>("[role='row']"));
    await waitFor(() => (rows().length === 10 ? true : null), 4000);
    const cell = rows()[1]!;
    const box = cell.getBoundingClientRect();
    const at: PointerEventInit = { bubbles: true, cancelable: true, composed: true, pointerType: "mouse", pointerId: 1, isPrimary: true, button: 0, buttons: 1, clientX: box.left + box.width / 2, clientY: box.top + box.height / 3 };
    cell.dispatchEvent(new PointerEvent("pointerdown", at));
    cell.dispatchEvent(new MouseEvent("mousedown", at));
    cell.dispatchEvent(new PointerEvent("pointerup", { ...at, buttons: 0 }));
    cell.dispatchEvent(new MouseEvent("mouseup", { ...at, buttons: 0 }));
    cell.dispatchEvent(new MouseEvent("click", { ...at, buttons: 0, detail: 1 }));

    step = "boîte";
    await click("Remplacer les pages");
    const dialog = await waitFor(() => visible("[data-replace-dialog]")[0], 4000);
    const fields = () => visible<HTMLInputElement>("input:not([type='checkbox'])", dialog);
    const primary = () => visible<HTMLButtonElement>("[role='dialog'] button").find((b) => b.textContent?.trim() === "Remplacer");
    checks.start = fields()[0]?.value === "2" && primary()?.disabled === true;
    await click("Choisir…", "[role='dialog']");
    (await waitFor(() => visible("[role='menuitem']").find((m) => m.textContent?.includes("16-contrat-v1")), 3000)).click();
    await waitFor(() => (fields()[1]?.value === "1" ? true : null), 6000);
    const pictures = await waitFor(() => {
      const l = visible<HTMLImageElement>("[data-replace-pairs] img", dialog);
      return l.length === 2 && l.every((i) => i.complete && i.naturalWidth > 0) ? l : null;
    }, 6000);
    checks.previews = pictures.length === 2;
    const type = (el: HTMLInputElement, v: string) => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(el, v);
      el.dispatchEvent(new Event("input", { bubbles: true }));
    };
    type(fields()[1]!, "1-9");
    checks.refused = !!(await waitFor(() => (primary()?.disabled ? true : null), 3000));
    type(fields()[1]!, "1-2");
    checks.more = !!(await waitFor(() => (dialog.textContent?.includes("plus nombreuses : 1") ? true : null), 3000));
    type(fields()[0]!, "2-5");
    checks.less = !!(await waitFor(() => (dialog.textContent?.includes("moins nombreuses : 4-5") ? true : null), 3000));
    await sleep(800); // laisse le temps de capturer l'écran
    type(fields()[0]!, "2");
    await waitFor(() => (dialog.textContent?.includes("plus nombreuses : 1") ? true : null), 3000);

    step = "remplacement";
    await click("Remplacer", "[role='dialog']");
    await waitFor(() => (rows().length === 11 && !visible("[data-replace-dialog]").length ? true : null), 8000);
    r.status = visible("[data-organize-status]")[0]?.textContent;
    checks.selected = /^2 /.test(String(r.status));
    checks.order = (await labels(doc.id, 11)) === "1,-,-,3,4,5,6,7,8,9,10";
    await sleep(600);
    step = "annuler, rétablir";
    await click("Annuler", "[data-organize]");
    await waitFor(() => (rows().length === 10 ? true : null), 6000);
    checks.undone = (await labels(doc.id, 10)) === "1,2,3,4,5,6,7,8,9,10";
    await click("Rétablir", "[data-organize]");
    await waitFor(() => (rows().length === 11 ? true : null), 6000);

    step = "relecture";
    await click("Terminer", "[data-organize]");
    checks.saved = !!info()?.dirty && (await actions.save(doc.id));
    await actions.closeDoc(doc.id);
    await waitFor(() => (info() ? null : true), 4000);
    // Le document ouvert qui a servi de source l'est toujours.
    checks.source = (await engine.textLayer(other.id, 0)).length > 0;
    const back = await actions.openPath(work);
    if (!back) throw new Error("relecture impossible");
    const sizes = [back.pages[1], other.pages[0]].map((s) => s?.map(Math.round).join("×"));
    const notes = (await engine.annotations(back.id, 1)).annots.map((a) => a.contents);
    r.back = { count: back.pageCount, sizes, notes };
    checks.back = back.pageCount === 11 && sizes[0] === sizes[1] && notes.includes("À garder") && (await labels(back.id, 11)) === "1,-,-,3,4,5,6,7,8,9,10";

    step = "image";
    const picture = (await engine.exportImage(other.id, 0, { format: "png", dpi: 72, quality: 90, annotations: false }, dir + "remplace.png", false)).path;
    const drawn = await engine.pages(back.id, { kind: "replace", pages: [10], path: picture, from: [0], keepComments: true });
    checks.image = drawn.info.pageCount === 11 && drawn.info.pages[10]?.map(Math.round).join() === back.pages[10]?.map(Math.round).join() && (await labels(back.id, 11)).endsWith(",9,-");
    await actions.closeDoc(back.id);
    await actions.closeDoc(other.id);

    step = "document protégé";
    const locked = await engine.open(dir + "09-chiffre-aes256.pdf", "test1234");
    checks.locked = await engine.pages(locked.id, { kind: "replace", pages: [0], path: dir + "16-contrat-v1.pdf", from: [0], keepComments: true }).then(
      () => false,
      (e) => String(e).includes("replace_encrypted"),
    );
    engine.close(locked.id);
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 13;
  return r;
}

/** Tampons personnalisés : créer (texte, image), champs remplis, modifier, supprimer et annuler, relire. */
async function runPhase2CustomStamps(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
  const bar = () => visible("[data-stamp-bar]")[0] ?? null;
  const dialog = () => visible("[data-custom-stamp]")[0]?.closest<HTMLElement>('[role="dialog"]') ?? null;
  const find = (label: string, root: ParentNode | null) => (root ? visible<HTMLButtonElement>("button", root).find((b) => b.textContent?.trim() === label && !b.disabled) : undefined);
  const click = async (label: string, root: () => ParentNode | null) => (await waitFor(() => find(label, root()), 6000)).click();
  const field = (label: string) =>
    Array.from(dialog()?.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>("input:not([type=radio]), textarea") ?? []).find((i) => Array.from(i.labels ?? []).some((l) => l.textContent?.trim().startsWith(label))) ?? null;
  const type = async (label: string, v: string) => {
    const el = await waitFor(() => field(label), 3000);
    el.focus();
    setNativeValue(el, v);
    await sleep(60);
  };
  const save = async () => {
    await sleep(pauseMs);
    await click("Enregistrer", dialog);
    await waitFor(() => (dialog() ? null : true), 6000);
  };
  const preview = () => dialog()?.querySelector("[data-stamp-preview]")?.textContent ?? "";
  const options = () => Array.from(bar()?.querySelectorAll("option") ?? []).map((o) => o.textContent ?? "");
  const mine = async () => (await engine.customStamps()).map((s) => s.text);
  const before = await engine.customStamps();
  let step = "document";
  try {
    const work = dir + "a-tamponner.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("document introuvable");
    const d = await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const author = await engine.author();
    const day = new Date().toLocaleDateString("fr-FR", { day: "numeric", month: "long", year: "numeric" });
    // Le tampon posé à cet endroit : son texte dans les commentaires.
    const place = async (x: number, y: number) => {
      const known = new Set((await d.annots(0)).map((a) => a.id));
      d.place(0, x, y);
      return until(async () => (await d.annots(0)).find((a) => !known.has(a.id)), 6000);
    };

    step = "tampon de texte";
    d.setTool("stamp");
    await click("Créer un tampon…", bar);
    await waitFor(dialog, 4000);
    checks.empty = !find("Enregistrer", dialog());
    await type("Texte", "Reçu le ");
    await click("Date", dialog);
    await sleep(60);
    await type("Lignes dessous", "Bureau 12\n");
    await click("Mon nom", dialog);
    await sleep(60);
    r.fields = [field("Texte")?.value, field("Lignes dessous")?.value];
    checks.fields = r.fields instanceof Array && r.fields[0] === "Reçu le {date}" && r.fields[1] === "Bureau 12\n{nom}";
    checks.preview = preview() === `Reçu le ${day}Bureau 12${author}`;
    await save();
    checks.chosen = options().includes(`Reçu le ${day}`) && !!find("Modifier…", bar());
    const text = await place(300, 200);
    r.text = text?.contents;
    checks.text = text?.kind === "stamp" && text.contents === `Reçu le ${day} — Bureau 12 · ${author}`;

    step = "modifier";
    await click("Modifier…", bar);
    await type("Texte", "Vu");
    await type("Lignes dessous", "");
    const size = await waitFor(() => field("Taille du texte"), 3000);
    size.focus();
    setNativeValue(size, "36");
    leave(size);
    await save();
    const large = await place(300, 330);
    r.large = large && [large.contents, ...large.rect.map(Math.round)];
    checks.edited = large?.contents === "Vu" && large.rect[3] > 60 && options().includes("Vu") && (await mine()).length === before.length + 1;

    step = "tampon image";
    await click("Créer un tampon…", bar);
    await waitFor(dialog, 4000);
    (await waitFor(() => Array.from(dialog()!.querySelectorAll<HTMLLabelElement>("label")).find((l) => l.textContent?.trim() === "Image"), 3000)).click();
    const input = await waitFor(() => dialog()?.querySelector<HTMLInputElement>("input[type=file]"), 3000);
    checks.needsImage = !find("Enregistrer", dialog());
    const c = document.createElement("canvas");
    [c.width, c.height] = [200, 100];
    const g = c.getContext("2d")!;
    g.fillStyle = "#1f4e9e";
    g.fillRect(0, 0, 200, 100);
    const blob = await new Promise<Blob | null>((ok) => c.toBlob(ok, "image/png"));
    const files = new DataTransfer();
    files.items.add(new File([blob!], "logo société.png", { type: "image/png" }));
    input.files = files.files;
    input.dispatchEvent(new Event("change", { bubbles: true }));
    await waitFor(() => (field("Nom du tampon")?.value === "logo société" ? true : null), 4000);
    await type("Lignes dessous", "SIRET 000 000 000");
    await save();
    const image = await place(300, 480);
    r.image = image && [image.contents, ...image.rect.map(Math.round)];
    checks.image = image?.contents === "logo société — SIRET 000 000 000" && image.rect[2] > 113 && image.rect[2] < 140 && image.rect[3] > 60;
    await sleep(pauseMs);

    step = "supprimer et annuler";
    await click("Supprimer", bar);
    await until(async () => (await mine()).length === before.length + 1);
    const gone = !(await mine()).includes("logo société");
    const notices = () => document.querySelector<HTMLElement>('[aria-label="Notifications"]');
    await click("Annuler", notices);
    checks.undo = gone && !!(await until(async () => (await mine()).includes("logo société")));

    step = "tampon prédéfini";
    const list = await waitFor(() => bar()?.querySelector("select"), 3000);
    setNativeValue(list, "draft");
    await waitFor(() => (find("Modifier…", bar()) ? null : true), 3000);
    const preset = await place(300, 620);
    checks.preset = !!preset?.contents.startsWith("BROUILLON — ");

    step = "relire";
    await actions.save(doc.id);
    await actions.closeDoc(doc.id);
    await sleep(200);
    const again = await actions.openPath(work);
    const d2 = await waitFor(() => (again && actions.activeId() === again.id ? actions.doc() : null));
    // Le document de départ peut déjà porter des commentaires d'une autre partie.
    r.reread = (await d2.annots(0)).filter((a) => a.kind === "stamp").map((a) => `${a.kind}:${a.contents}`);
    checks.reread = (r.reread as string[]).length === 4 && (r.reread as string[]).includes("stamp:Vu");
    // L'outil repris dans un autre document propose les mêmes tampons.
    d2.setTool("stamp");
    checks.kept = !!(await waitFor(() => (options().includes("Vu") && options().includes("logo société") ? true : null), 4000).catch(() => false));
    d2.setTool("select");
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  } finally {
    // Rien ne reste d'un passage à l'autre.
    for (const s of await engine.customStamps()) if (!before.some((b) => b.id === s.id)) await engine.deleteCustomStamp(s.id);
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 12;
  return r;
}

/** Phase 2, « Rechercher dans un dossier » : résultats de plusieurs fichiers et sous-dossiers, fichiers
 *  protégé, numérisé, abîmé ou qui fait tomber son processus, ouverture au bon résultat, options, arrêt. */
async function runPhase2Folder(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path) + "dossier";
  const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
  const button = (label: string) => visible<HTMLButtonElement>("button").find((b) => b.textContent?.trim() === label && !b.disabled);
  const click = async (label: string) => (await waitFor(() => button(label), 6000)).click();
  const view = () => visible("[data-folder-search]")[0] ?? null;
  const status = () => view()?.querySelector("[data-folder-status]")?.textContent ?? "";
  const files = () => visible<HTMLElement>("[data-found-file]").map((e) => e.dataset.foundFile ?? "");
  const type = async (text: string) => {
    const input = await waitFor(() => view()?.querySelector<HTMLInputElement>("input[type=search]"), 4000);
    setNativeValue(input, text);
    await sleep(60);
  };
  const finished = () => waitFor(() => (/parcourus?$/.test(status()) && !button("Arrêter") ? status() : null), 40000);
  const check = async (label: string) => {
    const box = await waitFor(() => Array.from(view()?.querySelectorAll<HTMLInputElement>("input[type=checkbox]") ?? []).find((i) => i.closest("label")?.textContent?.includes(label)), 3000);
    box.click();
    await sleep(60);
  };
  const { pickFolder } = engine;
  let step = "accueil";
  try {
    for (let id = actions.activeId(); id; id = actions.activeId()) {
      await actions.closeDoc(id);
      await sleep(200);
    }
    await click("Rechercher dans un dossier");
    await waitFor(view, 4000);
    engine.pickFolder = async () => dir;
    checks.asksFolder = !button("Rechercher") && !!button("Choisir un dossier…");
    await sleep(pauseMs);
    await click("Choisir un dossier…");
    await type("contrat");

    step = "recherche";
    await click("Rechercher");
    r.status = await finished();
    r.files = files();
    checks.found = ["rapport.pdf", "volume.pdf", "contrat.pdf"].every((f) => files().includes(f)) && files().length === 3 && files()[2] === "contrat.pdf";
    checks.read = status().endsWith("7 fichiers parcourus");
    checks.more = !!view()?.textContent?.includes("plus de 200 résultats");
    await sleep(pauseMs);

    step = "fichiers écartés";
    (await waitFor(() => view()?.querySelector<HTMLElement>("[data-skipped-toggle]"), 3000)).click();
    const skipped = await waitFor(() => {
      const list = visible<HTMLElement>("[data-skipped]");
      return list.length ? list.map((e) => `${e.dataset.skipped} ${e.querySelector("span.truncate")?.textContent}`) : null;
    }, 3000);
    r.skipped = skipped;
    checks.skipped = ["unreadable abime.pdf", "unreadable arrete-le-moteur.pdf", "protected protege.pdf", "noText scan.pdf"].every((s) => skipped.includes(s)) && skipped.length === 4;
    view()?.querySelector("[data-skipped-toggle]")?.scrollIntoView();
    await sleep(pauseMs);

    step = "ouverture au résultat";
    const group = visible<HTMLElement>("[data-found-file]").find((e) => e.dataset.foundFile === "rapport.pdf");
    group?.querySelector<HTMLElement>("[data-show-all]")?.click();
    await sleep(100);
    const hits = Array.from(group?.querySelectorAll<HTMLElement>('[data-hit="folder"]') ?? []);
    const wanted = hits[hits.length - 1];
    const page = Number(/^Page (\d+)/.exec(wanted?.textContent ?? "")?.[1]);
    wanted?.click();
    const bar = await waitFor(() => /(\d+) sur (\d+)$/.exec(visible('[role="search"]')[0]?.textContent?.trim() ?? ""), 8000);
    await waitFor(() => (actions.doc()?.view().page === page ? true : null), 4000).catch(() => null);
    r.opened = { hits: hits.length, page, view: actions.doc()?.view().page, bar: bar[0] };
    // Le dernier résultat du fichier : le dernier aussi dans la barre de recherche du document.
    checks.opened = actions.openDocs().some((d) => d.id === actions.activeId() && d.path.endsWith("rapport.pdf")) && actions.doc()?.view().page === page && Number(bar[1]) === hits.length && Number(bar[2]) === hits.length;
    await sleep(pauseMs);

    step = "depuis un document";
    actions.doc()?.advancedSearch("locataire");
    await sleep(700);
    await sleep(pauseMs);
    await click("Chercher dans tout le dossier…");
    await waitFor(view, 4000);
    r.again = await finished();
    r.againFiles = files();
    checks.fromDocument = view()?.querySelector("[data-folder]")?.textContent === dir && files().includes("contrat.pdf") && !status().startsWith("Aucun");

    step = "options";
    await type("CONTRAT");
    await check("Respecter la casse");
    await check("Chercher aussi dans les sous-dossiers");
    await click("Rechercher");
    r.flat = await finished();
    checks.options = !files().includes("contrat.pdf");

    step = "arrêt";
    await type("introuvable");
    await click("Rechercher");
    await click("Arrêter");
    r.stopped = await waitFor(() => (status().startsWith("Recherche arrêtée") ? status() : null), 4000);
    checks.stopped = !!button("Rechercher");

    step = "fermeture";
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "w", ctrlKey: true, bubbles: true, cancelable: true }));
    checks.closed = await waitFor(() => (document.querySelector("[data-folder-search]") ? null : true), 4000).catch(() => false);
    // Un fichier qui a fait tomber son processus n'a rien changé aux documents ouverts.
    const left = actions.openDocs().find((d) => d.path.endsWith("rapport.pdf"));
    r.left = actions.openDocs().map((d) => d.path.split(/[\\/]/).pop());
    checks.engineAlive = !!left && (await engine.textLayer(left.id, 0)).length > 0;
    if (left) await actions.closeDoc(left.id);
    await sleep(200);
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  } finally {
    engine.pickFolder = pickFolder;
  }
  return { ...r, checks, ok: !r.error && Object.keys(checks).length === 11 && Object.values(checks).every(Boolean) };
}

/** Phase 2, « Créer un PDF » : menu de l'accueil (pages blanches), presse-papiers (texte corrigé,
 *  image, fichiers copiés, rien) appelé par le menu ou par Ctrl+V. Le presse-papiers de l'utilisateur
 *  n'est jamais lu : le contenu est fourni par `e2eClipboard`. */
async function runPhase2Create(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
  const dialog = () => visible('[role="dialog"]').find((d) => d.querySelector("[data-modal-open]")) ?? null;
  const button = (label: string, root: ParentNode | null = document) => (root ? visible<HTMLButtonElement>("button", root).find((b) => b.textContent?.trim() === label && !b.disabled) : undefined);
  const click = async (label: string, root: () => ParentNode | null = () => document) => (await waitFor(() => button(label, root()), 6000)).click();
  const menu = async (label: string) => {
    await click("Créer un PDF");
    const item = await waitFor(() => visible('[role="menuitem"]').find((m) => m.textContent?.startsWith(label)), 4000);
    await sleep(pauseMs);
    item.click();
  };
  const choose = async (label: string, value: string) => {
    const select = await waitFor(() => Array.from(dialog()?.querySelectorAll("select") ?? []).find((s) => Array.from(s.options).some((o) => o.value === value)), 3000);
    setNativeValue(select, value);
    await sleep(60);
    r[label] = select.value;
  };
  // Une boîte se ferme avec une animation : on attend qu'elle ait disparu.
  const gone = () => waitFor(() => (dialog() ? null : true), 6000);
  const paste = () => document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "v", ctrlKey: true, bubbles: true, cancelable: true }));
  const message = (part: string) => waitFor(() => document.querySelector('[aria-label="Notifications"]')?.textContent?.includes(part), 6000).then(() => true, () => false);
  const home = async () => {
    const id = actions.activeId();
    if (id) await actions.closeDoc(id);
    await waitFor(() => button("Créer un PDF"), 4000);
    await sleep(200);
  };
  /** Valide la boîte ; le fichier est écrit sous `name`, puis ouvert. */
  const create = async (name: string) => {
    const target = dir + name;
    engine.pickSavePath = async (suggested) => {
      r[`suggested ${name}`] = suggested;
      return target;
    };
    await sleep(pauseMs);
    await click("Créer le PDF…", dialog);
    await gone();
    return waitFor(() => actions.openDocs().find((d) => d.path.toLowerCase() === target.toLowerCase() && d.id === actions.activeId()), 8000);
  };
  const words = async (doc: number, page: number) => (await engine.textLayer(doc, page)).flat().map((w) => w.t.trim());
  const size = (d: { pages: [number, number][] }, i = 0) => d.pages[i]?.map(Math.round).join("x");
  const pick = engine.pickSavePath;
  let step = "accueil";
  try {
    while (actions.activeId()) await home();

    step = "pages blanches";
    await menu("Pages blanches…");
    await waitFor(() => dialog()?.querySelector("[data-create-pdf]"), 4000);
    await choose("orientation", "landscape");
    const count = await waitFor(() => Array.from(dialog()?.querySelectorAll<HTMLInputElement>("input") ?? []).find((i) => i.labels?.[0]?.textContent === "Nombre de pages"), 3000);
    count.focus();
    setNativeValue(count, "3");
    leave(count);
    await sleep(100);
    const blank = await create("vierge.pdf");
    r.blank = [blank.pages.length, size(blank)];
    checks.blank = blank.pages.length === 3 && size(blank, 2) === "842x595";
    await home();

    step = "rien à coller";
    await engine.e2eClipboard({ files: [], text: null, image: null });
    await menu("Depuis le presse-papiers…");
    checks.nothing = (await message("ne contient ni texte, ni image, ni fichier")) && !dialog();

    step = "texte et image";
    const src = await engine.open(dir + "07-tailles-mixtes-rotation.pdf");
    const png = await engine.exportImage(src.id, 1, { format: "png", dpi: 96, quality: 85, annotations: true }, dir + "colle.png", false);
    engine.close(src.id);
    await engine.e2eClipboard({ files: [], text: "Nom\tPrix\nCafé\t1,50 €", image: png.path });
    paste();
    const area = await waitFor(() => dialog()?.querySelector("textarea"), 4000);
    checks.both = area.value === "Nom\tPrix\nCafé\t1,50 €" && dialog()?.querySelectorAll('input[type="radio"]').length === 2;
    setNativeValue(area, `${area.value}\nÇa marche ✓ — Αθήνα\n${Array.from({ length: 120 }, (_, i) => `Ligne ${i + 1}`).join("\n")}`);
    await choose("police", "serif");
    const text = await create("texte-colle.pdf");
    const w = await words(text.id, 0);
    const last = await words(text.id, text.pages.length - 1);
    r.text = { pages: text.pages.length, size: size(text), first: w.slice(0, 9), last: last.slice(-2) };
    checks.text = text.pages.length === 3 && size(text) === "595x842" && w.slice(0, 8).join(" ") === "Nom Prix Café 1,50 € Ça marche ✓" && last.slice(-2).join(" ") === "Ligne 120";
    await home();

    step = "image";
    paste();
    await waitFor(() => dialog()?.querySelector("textarea"), 4000);
    const radio = dialog()?.querySelector<HTMLInputElement>('input[type="radio"][value="image"]');
    radio?.click();
    const shown = await waitFor(() => dialog()?.querySelector("img"), 3000);
    checks.preview = shown.src.startsWith("data:image/png;base64,");
    await choose("page", "image");
    const picture = await create("image-collee.pdf");
    r.picture = [png.width, png.height, size(picture)];
    checks.picture = picture.pages.length === 1 && size(picture) === `${Math.round(png.width * 0.75)}x${Math.round(png.height * 0.75)}`;
    await home();

    step = "fichiers copiés";
    await engine.e2eClipboard({ files: [dir + "01-texte-10p.pdf", png.path, dir + "notes.txt"], text: null, image: null });
    paste();
    await waitFor(() => dialog()?.querySelector("ol"), 4000);
    checks.files = dialog()?.querySelectorAll("ol li").length === 2 && !!button("Combiner…", dialog());
    await sleep(pauseMs);
    await click("Annuler", dialog);
    await gone();
    await engine.e2eClipboard({ files: [dir + "notes.txt"], text: null, image: null });
    paste();
    checks.refused = (await message("aucun n'est un PDF, une image ou un document Word")) && !dialog();
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  } finally {
    engine.pickSavePath = pick;
    await engine.e2eClipboard({ files: [], text: null, image: null });
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 8;
  return r;
}

/** Correcteur orthographique : le vrai correcteur de Windows, sans jamais écrire dans son dictionnaire. */
async function runPhase2Joined(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
  const press = (root: ParentNode, label: string) => visible<HTMLButtonElement>("button", root).find((b) => b.textContent?.trim() === label)!.click();
  const file = (name: string, root: ParentNode = document) => visible(`[data-joined-file="${name}"]`, root)[0];
  let step = "préparer";
  try {
    const doc = await actions.openPath(dir + "a-joindre.pdf");
    if (!doc) throw new Error("copie introuvable");
    const a = (await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null)))!;
    await waitFor(() => visible('[data-page-index="0"] img')[0], 8000);

    step = "outil";
    visible<HTMLButtonElement>('button[aria-label^="Joindre un fichier"]')[0]!.click();
    checks.tool = await waitFor(() => visible("*").some((e) => e.children.length === 0 && e.textContent === "Joindre un fichier"), 3000).then(() => true, () => false);
    await sleep(pauseMs);

    step = "joindre";
    const pdf = await a.joinFile(0, 60, 40, dir + "16-contrat-v1.pdf");
    const text = await a.joinFile(0, 100, 40, dir + "dossier\\notes.txt");
    const wrong = await a.joinFile(1, 60, 40, dir + "17-contrat-v2.pdf");
    if (!pdf || !text || !wrong) throw new Error("fichier non joint");
    const list = (await engine.annotations(doc.id, 0)).annots;
    r.names = list.map((x) => [x.kind, x.file]);
    checks.joined = list.find((x) => x.id === pdf)?.file === "16-contrat-v1.pdf" && list.find((x) => x.id === text)?.file === "notes.txt" && list.every((x) => x.id !== pdf || x.kind === "file");
    checks.folder = await engine.addFile(doc.id, 0, 10, 10, dir + "dossier", [0, 0, 0]).then(() => false, (e) => String(e).includes("not_file"));

    step = "commentaires";
    a.openPanel("comments");
    const items = () => visible("[data-comment]").filter((li) => li.querySelector("[data-joined-file]"));
    await waitFor(() => items().length === 3, 10000);
    // Seul un PDF peut être ouvert.
    checks.actions = !!file("16-contrat-v1.pdf")?.textContent?.includes("Ouvrir") && !file("notes.txt")!.textContent!.includes("Ouvrir");
    await sleep(pauseMs);
    checks.saved = (await engine.saveAttachment(doc.id, { page: 0, id: text }, "notes.txt", dir + "notes-joint.txt")) === 7;
    checks.refused = await engine.attachmentPdfPath(doc.id, { page: 0, id: text }).then(() => false, (e) => String(e).includes("not_pdf"));

    step = "supprimer";
    await a.deleteAnnot(1, wrong);
    await waitFor(() => items().length === 2, 5000);
    a.openPanel("attachments");
    await waitFor(() => visible("[data-joined] li").length === 2, 8000);
    checks.panel = !!file("notes.txt", visible("[data-joined]")[0]);
    await sleep(pauseMs);
    const gen = actions.openDocs().find((d) => d.id === doc.id)?.generation ?? 0;
    await actions.save(doc.id);
    await waitFor(() => (actions.openDocs().find((d) => d.id === doc.id)?.generation ?? 0) > gen, 15000);
    const held = (await engine.audit(doc.id)).parts.find((p) => p.kind === "attachments");
    const leftovers = (await engine.audit(doc.id)).parts.find((p) => p.kind === "leftovers")?.bytes ?? 0;
    r.held = { held, leftovers };
    checks.scrubbed = held?.count === 2 && leftovers < 300;

    step = "ouvrir";
    press(await waitFor(() => file("16-contrat-v1.pdf"), 8000), "Ouvrir");
    const opened = await waitFor(() => actions.openDocs().find((d) => d.path.includes("16-contrat-v1") && d.id !== doc.id), 10000);
    checks.opened = opened.pages.length > 0;
    await sleep(pauseMs);
    await actions.closeDoc(opened.id);
    await sleep(200);
    await actions.closeDoc(doc.id);
    await sleep(200);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 9;
  return r;
}

/** Réactions et commentaires non lus : remarques d'un collègue, lues, remises en « non lu », puis document renvoyé. */
async function runPhase2Reactions(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
  const button = (label: string, root: ParentNode = document) => visible<HTMLButtonElement>("button", root).find((b) => (b.textContent?.trim() || b.getAttribute("aria-label")) === label);
  const item = (id: string) => visible(`[data-comment="${id}"]`)[0];
  const count = () => Number(visible("div[data-unread]")[0]?.dataset.unread ?? 0);
  const dot = () => visible("[data-unread-dot]").length > 0;
  const open = async (file: string) => {
    const doc = await actions.openPath(dir + file);
    if (!doc) throw new Error(`${file} non ouvert`);
    const a = (await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null)))!;
    return { doc, a };
  };
  const close = async (id: number) => {
    await actions.closeDoc(id);
    await sleep(200);
  };
  const me = await engine.author();
  /** Écrit au nom d'un autre, sans passer par l'interface. */
  const as = async <T,>(name: string, f: () => Promise<T>) => {
    await engine.setPreference("author", name);
    try {
      return await f();
    } finally {
      await engine.setPreference("author", me);
    }
  };
  const rename = async (name: string) => {
    (await waitFor(() => visible<HTMLButtonElement>('button[aria-label="Changer le nom d\'auteur"]')[0], 3000)).click();
    const f = await waitFor(() => visible("form").map((x) => x.querySelector<HTMLInputElement>("input")).find((x) => x), 3000);
    setNativeValue(f, name);
    await sleep(50);
    button("OK")!.click();
    await waitFor(() => (visible("strong").some((s) => s.textContent === name) ? true : null), 3000);
  };
  let step = "préparer";
  try {
    const one = await open("a-commenter.pdf");
    const [first, second] = await as("Paul Martin", async () => {
      const x = (await engine.addNote(one.doc.id, 0, 300, 60, "Ce titre est-il définitif ?", [255, 225, 77])).id!;
      const y = (await engine.addNote(one.doc.id, 1, 300, 60, "Date à vérifier.", [255, 225, 77])).id!;
      await engine.addReply(one.doc.id, 0, x, "Je propose « Rapport ».");
      return [x, y];
    });
    await engine.addNote(one.doc.id, 2, 300, 60, "Ma propre note", [255, 225, 77]);
    await actions.save(one.doc.id);
    await close(one.doc.id);

    step = "non lus";
    let { doc, a } = await open("a-commenter.pdf");
    a.openPanel("comments");
    await waitFor(() => (count() === 2 ? true : null), 10000);
    checks.unread = dot() && item(first!)?.dataset.unread === "true" && item(second!)?.dataset.unread === "true" && visible("li[data-unread]").length === 2;
    await sleep(pauseMs);

    step = "lire";
    item(first!)!.querySelector<HTMLButtonElement>("button[aria-current], button")!.click();
    await waitFor(() => (count() === 1 ? true : null), 3000);
    checks.read = !item(first!)!.dataset.unread && !!item(second!)!.dataset.unread;
    (await waitFor(() => button("Marquer comme non lu", item(first!)), 3000)).click();
    await waitFor(() => (count() === 2 ? true : null), 3000);
    (await waitFor(() => button("Marquer comme lu", item(first!)), 3000)).click();
    checks.again = await waitFor(() => (count() === 1 ? true : null), 3000).then(() => true, () => false);

    step = "réagir";
    const react = async (label: string) => {
      (await waitFor(() => button("Réagir", item(first!)), 3000)).click();
      const entry = await waitFor(() => visible('[role="menuitem"]').find((m) => m.textContent?.includes(label)), 3000);
      await sleep(pauseMs);
      entry.click();
    };
    await react("J'aime");
    const chip = (await waitFor(() => item(first!)?.querySelector<HTMLButtonElement>('[data-reaction="like"]'), 4000))!;
    r.chip = { text: chip.textContent, label: chip.getAttribute("aria-label"), pressed: chip.getAttribute("aria-pressed") };
    const mine = (await engine.annotations(doc.id, 0)).annots.find((x) => x.reaction);
    checks.reaction = chip.getAttribute("aria-pressed") === "true" && mine?.reaction === "like" && mine.contents === "👍" && mine.author === me && mine.replyTo === first && item(first!)!.querySelectorAll("[data-reply]").length === 1;
    await sleep(pauseMs);
    chip.click();
    checks.withdrawn = await waitFor(() => (item(first!)?.querySelector("[data-reaction]") ? null : true), 4000).then(() => true, () => false);
    await react("Bravo");
    await waitFor(() => item(first!)?.querySelector('[data-reaction="celebrate"]'), 4000);
    await sleep(pauseMs);

    // Le statut d'un autre, puis le mien : le dernier donné compte.
    await as("Paul Martin", () => engine.setStatus(doc.id, 0, first!, "rejected", null));
    await sleep(1100);
    await a.setStatus(0, first!, "accepted");
    checks.status = (await engine.annotations(doc.id, 0)).annots.find((x) => x.id === first)?.status === "accepted" && item(first!)?.querySelector("[data-status]")?.getAttribute("data-status") === "accepted";
    await sleep(pauseMs);

    step = "changer de nom";
    await rename("Un autre nom");
    await sleep(200);
    checks.renamed = count() === 1;
    await rename(me);

    step = "document renvoyé";
    const third = await as("Paul Martin", async () => (await engine.addNote(doc.id, 3, 300, 60, "Nouvelle remarque", [255, 225, 77])).id!);
    await actions.save(doc.id, dir + "a-commenter-renvoye.pdf");
    await close(actions.openDocs().find((d) => d.path?.includes("a-commenter-renvoye"))?.id ?? doc.id);
    ({ doc, a } = await open("a-commenter-renvoye.pdf"));
    a.openPanel("comments");
    await waitFor(() => item(third) && item(first!)?.querySelector('[data-reaction="celebrate"]') && count() > 0, 10000);
    await sleep(200);
    const kept = (await engine.annotations(doc.id, 0)).annots.find((x) => x.id === first);
    r.back = { count: count(), status: kept?.status, by: kept?.statusBy };
    checks.back = kept?.status === "accepted" && kept.statusBy === me && count() === 2 && !item(first!)!.dataset.unread && !!item(third)!.dataset.unread;

    step = "tout lire";
    button("Tout marquer comme lu")!.click();
    checks.all = await waitFor(() => (count() === 0 && !dot() ? true : null), 3000).then(() => true, () => false);
    await sleep(pauseMs);
    await close(doc.id);
  } catch (e) {
    r.error = `${step} : ${e}`;
  } finally {
    await engine.setPreference("author", me).catch(() => undefined);
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 9;
  return r;
}

/** Numérotation Bates : un document ouvert (annulable), puis une série de fichiers copiés dans un dossier. */
async function runPhase2Bates(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const { pickFiles, pickFolder } = engine;
  const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
  const box = () => document.querySelector<HTMLElement>('[role="dialog"]:has([data-bates])');
  const button = (label: string, root: ParentNode | null = box()) => visible<HTMLButtonElement>("button", root ?? document).find((b) => (b.textContent?.trim() || b.getAttribute("aria-label")) === label);
  const field = (label: string) => {
    const l = Array.from(box()?.querySelectorAll<HTMLLabelElement>("label") ?? []).find((x) => x.textContent?.trim() === label);
    return l?.htmlFor ? (document.getElementById(l.htmlFor) as HTMLInputElement | null) : null;
  };
  const fill = async (label: string, value: string) => {
    const f = (await waitFor(() => field(label), 3000))!;
    f.focus();
    setNativeValue(f, value);
    f.blur();
    await sleep(80);
  };
  const preview = () => box()?.querySelector("[data-bates-preview]")?.textContent ?? "";
  const text = async (id: number, page: number) => (await engine.textLayer(id, page)).flat().map((w) => w.t).join("");
  const open = async (file: string) => {
    const doc = await actions.openPath(file);
    if (!doc) throw new Error(`${file} non ouvert`);
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    return doc;
  };
  const close = async (id: number) => {
    await actions.closeDoc(id);
    await sleep(200);
  };
  let step = "document";
  try {
    const doc = await open(dir + "a-numeroter.pdf");
    const gen = () => actions.openDocs().find((d) => d.id === doc.id)?.generation ?? 0;
    const show = async () => {
      (await waitFor(() => visible<HTMLButtonElement>('button[aria-label="Filigrane, fond, en-têtes et pieds de page"]')[0], 6000)).click();
      (await waitFor(() => button("Numérotation Bates…", document.querySelector('[role="dialog"]')), 4000)).click();
      await waitFor(box, 4000);
      await sleep(100);
    };
    await show();
    await fill("Préfixe", "DOS-");
    await fill("Premier numéro", "41");
    r.preview = preview();
    checks.preview = preview().includes("DOS-000041 – DOS-000050");
    await sleep(pauseMs);
    const g0 = gen();
    button("Numéroter")!.click();
    await waitFor(() => (gen() > g0 && !box() ? true : null), 10000);
    checks.numbered = (await text(doc.id, 0)).includes("DOS-000041") && (await text(doc.id, 9)).includes("DOS-000050");
    await sleep(pauseMs);

    step = "annuler";
    const g1 = gen();
    (await waitFor(() => Array.from(document.querySelectorAll<HTMLButtonElement>('[aria-label="Notifications"] button')).find((b) => b.textContent?.trim() === "Annuler"), 4000)).click();
    await waitFor(() => (gen() > g1 ? true : null), 8000);
    checks.undo = !(await text(doc.id, 0)).includes("DOS-");

    step = "à la suite";
    await show();
    checks.next = preview().includes("DOS-000051 – DOS-000060") && !button("Retirer les numéros");
    const g2 = gen();
    button("Numéroter")!.click();
    await waitFor(() => (gen() > g2 && !box() ? true : null), 10000);
    await actions.save(doc.id);
    await close(doc.id);
    const back = await open(dir + "a-numeroter.pdf");
    const saved = (await engine.stamps(back.id, { kind: "current" })).bates;
    const removed = await engine.stamps(back.id, { kind: "removeNumbers" });
    r.saved = { saved, removed: removed.count };
    checks.saved = saved?.start === 51 && removed.count === 10 && removed.bates === null && !(await text(back.id, 3)).includes("DOS-");
    // Rétabli : le document n'est pas « modifié » à la fermeture.
    await actions.save(back.id);
    await close(back.id);

    step = "série";
    engine.pickFiles = async () => [dir + "serie-2.pdf", dir + "09-chiffre-aes256.pdf", dir + "serie-1.pdf"];
    engine.pickFolder = async () => dir + "numerotes";
    (await waitFor(() => visible('[role="tab"]').find((x) => x.textContent?.trim() === "Accueil"), 4000)).click();
    (await waitFor(() => visible<HTMLButtonElement>('button[aria-label="Autres outils"]')[0], 4000)).click();
    (await waitFor(() => visible('[role="menuitem"]').find((m) => m.textContent?.includes("Bates")), 4000)).click();
    const rows = () => Array.from(box()?.querySelectorAll<HTMLElement>("[data-bates-file]") ?? []);
    const told = () => rows().map((x) => x.textContent ?? "");
    await waitFor(() => (rows().length === 3 && told()[1]!.includes("protégé") && told()[2]!.includes("DOS-") ? true : null), 8000);
    await sleep(pauseMs);
    checks.refused = !!button("Numéroter dans un dossier…")?.disabled;
    button("Retirer « 09-chiffre-aes256.pdf »")!.click();
    await sleep(100);
    button("Descendre « serie-2.pdf »")!.click();
    await waitFor(() => (told()[0]?.includes("serie-1.pdf") ? true : null), 2000);
    r.series = { rows: told(), preview: preview() };
    const go = button("Numéroter dans un dossier…");
    checks.series = !!go && !go.disabled && told()[0]!.includes("DOS-000061 – DOS-000062") && told()[1]!.includes("DOS-000063");
    await sleep(pauseMs);
    go!.click();
    await waitFor(() => (!box() ? true : null), 20000);
    await sleep(pauseMs);

    step = "copies";
    const one = await open(dir + "numerotes\\serie-1.pdf");
    const a = [await text(one.id, 0), await text(one.id, 1)];
    await close(one.id);
    const two = await open(dir + "numerotes\\serie-2.pdf");
    const b = await text(two.id, 0);
    await close(two.id);
    const original = await open(dir + "serie-1.pdf");
    checks.copies = a[0]!.includes("DOS-000061") && a[1]!.includes("DOS-000062") && b.includes("DOS-000063");
    checks.originals = !(await text(original.id, 0)).includes("DOS-");
    await close(original.id);
  } catch (e) {
    r.error = `${step} : ${e}`;
  } finally {
    Object.assign(engine, { pickFiles, pickFolder });
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 9;
  return r;
}

async function runPhase2Optimise(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <E extends HTMLElement>(css: string) => Array.from(document.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
  const box = () => visible('[role="dialog"]').find((d) => d.querySelector("[data-space]")) ?? null;
  const measured = () => waitFor(() => box()?.querySelector('[data-space="done"], [data-space="failed"]'), 15000);
  const button = (label: string) => Array.from(box()?.querySelectorAll<HTMLButtonElement>("button") ?? []).find((b) => b.textContent?.trim() === label && !b.disabled);
  const check = (label: string) => Array.from(box()?.querySelectorAll<HTMLElement>("label") ?? []).find((l) => l.textContent?.includes(label))?.querySelector<HTMLInputElement>('input[type="checkbox"]') ?? null;
  const parts = (a: SpaceAudit) => Object.fromEntries(a.parts.map((p) => [p.kind, p.bytes]));
  const summed = (a: SpaceAudit) => Math.abs(a.parts.reduce((n, p) => n + p.bytes, 0) - a.total) < 64 + a.total / 200;
  const open = async (file: string, password?: string) => {
    const doc = await actions.openPath(file, password);
    if (!doc) throw new Error(`${file} non ouvert`);
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    return doc;
  };
  const show = async () => {
    (await waitFor(() => visible<HTMLButtonElement>('button[aria-label="Réduire la taille du fichier"]')[0], 6000)).click();
    await measured();
  };
  const custom = async () => {
    (await waitFor(() => box()?.querySelector<HTMLInputElement>('input[type="radio"][value="custom"]'), 3000)).click();
    await waitFor(() => box()?.querySelector("[data-compress-custom]"), 3000);
  };
  const replace = async (id: number) => {
    const gen = () => actions.openDocs().find((d) => d.id === id)?.generation ?? 0;
    const g = gen();
    (await waitFor(() => button("Compresser et remplacer"), 3000)).click();
    await waitFor(() => (gen() > g && !box() ? true : null), 30000);
    return gen();
  };
  const close = async (id: number) => {
    await actions.closeDoc(id);
    await sleep(200);
  };
  /** Écart de couleur le plus fort de la première page : 0, tout est gris. */
  const colour = async (id: number, gen: number) => {
    const bmp = await createImageBitmap(await (await fetch(engine.tileUrl(id, gen, 0, 0, 0.3, 0, 0))).blob());
    const g = new OffscreenCanvas(bmp.width, bmp.height).getContext("2d")!;
    g.drawImage(bmp, 0, 0);
    const d = g.getImageData(0, 0, bmp.width, bmp.height).data;
    let most = 0;
    for (let i = 0; i < d.length; i += 4) most = Math.max(most, Math.max(d[i]!, d[i + 1]!, d[i + 2]!) - Math.min(d[i]!, d[i + 1]!, d[i + 2]!));
    return most;
  };
  let step = "préparer";
  try {
    const src = await engine.open(dir + "04-vectoriel-transparence.pdf");
    const shot = await engine.exportImage(src.id, 0, { format: "jpeg", dpi: 300, quality: 95, annotations: true }, dir + "a-optimiser.jpg", false);
    engine.close(src.id);
    // La même image deux fois : un seul exemplaire doit rester.
    await engine.combine([shot.path, shot.path], dir + "a-optimiser.pdf", { size: { kind: "a4" }, margin: 0 });

    step = "mesurer";
    const doc = await open(dir + "a-optimiser.pdf");
    const before = await engine.audit(doc.id);
    const vivid = await colour(doc.id, 0);
    await show();
    r.before = before;
    const lines = Array.from(box()!.querySelectorAll<HTMLElement>("[data-part]")).map((l) => l.dataset.part);
    checks.audit = summed(before) && lines.length === before.parts.length && lines[0] === "images" && (box()!.querySelector("[data-space-images]")?.textContent?.includes("ppp") ?? false);
    checks.dpi = before.images.length > 0 && Math.abs((before.images[0]!.dpi ?? 0) - 300) < 12 && before.images.map((i) => i.page).sort().join() === "0,1";
    await sleep(pauseMs);

    step = "personnalisé";
    await custom();
    checks.offered = !check("pièces jointes") && !check("balises") && !!check("vignettes");
    const dpi = box()!.querySelector<HTMLInputElement>("[data-compress-custom] input[inputmode]")!;
    dpi.focus();
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(dpi, "100");
    dpi.dispatchEvent(new Event("input", { bubbles: true }));
    await sleep(50);
    // Validé par Entrée : une fenêtre en arrière-plan ne reçoit pas toujours la sortie du champ.
    dpi.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    dpi.blur();
    check("niveaux de gris")!.click();
    await waitFor(() => check("niveaux de gris")?.checked, 3000);
    await sleep(pauseMs);
    const gen = await replace(doc.id);
    const after = await engine.audit(doc.id);
    r.after = after;
    checks.reduced = summed(after) && after.total < before.total / 4 && after.images.length === 1 && Math.abs((after.images[0]!.dpi ?? 0) - 100) < 5;
    const grey = await colour(doc.id, gen);
    r.colour = { vivid, grey };
    checks.grey = vivid > 60 && grey < 8;
    await show();
    await sleep(pauseMs);
    button("Annuler")!.click();
    await waitFor(() => (box() ? null : true), 4000);
    await close(doc.id);

    step = "balises";
    const tagged = await engine.open(dir + "balise.pdf");
    await engine.compress(tagged.id, { images: null }, dir + "balise-copie.pdf");
    engine.close(tagged.id);
    const copy = await open(dir + "balise-copie.pdf");
    await show();
    await custom();
    (await waitFor(() => check("balises d'accessibilité"), 3000)).click();
    checks.warned = await waitFor(() => box()?.textContent?.includes("un lecteur d'écran ne connaît plus"), 3000).then(() => true, () => false);
    await sleep(pauseMs);
    const kept = parts(await engine.audit(copy.id)).tags ?? 0;
    await replace(copy.id);
    checks.tags = kept > 0 && !parts(await engine.audit(copy.id)).tags;
    await close(copy.id);

    step = "pièces jointes";
    const joined = await engine.open(dir + "a-alleger.pdf");
    const held = parts(await engine.audit(joined.id)).attachments ?? 0;
    const lighter = await engine.compress(joined.id, { images: null, attachments: true }, dir + "sans-pieces.pdf");
    engine.close(joined.id);
    const bare = await engine.open(dir + "sans-pieces.pdf");
    r.attachments = { held, ...lighter.report, left: parts(await engine.audit(bare.id)).attachments ?? 0, listed: await engine.attachments(bare.id) };
    const j = r.attachments as { left: number; listed: unknown[] };
    checks.attachments = held > 0 && lighter.report.after < lighter.report.before && j.left === 0 && j.listed.length === 0;
    engine.close(bare.id);

    step = "protégé";
    const locked = await open(dir + "09-chiffre-aes256.pdf", "test1234");
    await show();
    checks.locked = box()!.textContent!.includes("protégé par mot de passe ne peut pas être mesuré");
    await sleep(pauseMs);
    button("Annuler")!.click();
    await waitFor(() => (box() ? null : true), 4000);
    await close(locked.id);
  } catch (err) {
    r.error = `${step} : ${String(err)}`;
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 9;
  return r;
}

async function runPhase2Spelling(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const work = dirOf(path) + "a-corriger.pdf";
  const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
  const box = () => visible('[role="dialog"]').find((d) => d.querySelector("[data-spelling]")) ?? null;
  const button = (label: string) => (box() ? visible<HTMLButtonElement>("button", box()!).find((b) => b.textContent?.trim() === label && !b.disabled && b.getAttribute("aria-disabled") !== "true") : undefined);
  const click = async (label: string) => {
    (await waitFor(() => button(label), 5000).catch(() => Promise.reject(new Error(`bouton « ${label} » absent : ${box()?.textContent?.slice(0, 400)}`)))).click();
    await sleep(60);
  };
  const word = () => box()?.querySelector("mark")?.textContent ?? null;
  const at = async (w: string) => void (await waitFor(() => word() === w, 6000).catch(() => Promise.reject(new Error(`« ${w} » attendu, « ${word()} » montré`))));
  const field = () => box()?.querySelector<HTMLInputElement>("[data-spelling] input[type=text]") ?? null;
  const says = (part: string) => waitFor(() => box()?.textContent?.includes(part), 6000).then(() => true, () => false);
  const open = async () => {
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "F7", bubbles: true, cancelable: true }));
    await waitFor(() => box()?.querySelector('[data-spelling="checking"], [data-spelling="done"]'), 10000);
  };
  const closed = () => waitFor(() => (box() ? null : true), 6000);
  let step = "préparer";
  try {
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("copie introuvable");
    const a = (await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null)))!;
    await waitFor(() => visible('[data-page-index="0"] img')[0], 8000);
    const target = (await a.fields(0)).find((f) => f.kind === "text" && !f.readOnly && !f.password && !f.comb);
    if (!target) throw new Error("champ de texte introuvable");
    for (const f of await a.fields(0)) if (f.kind === "text" && !f.readOnly && f.value) await a.setField(0, f.index, { kind: "text", value: "" });
    const note = (await a.createNote(0, 60, 80, "Le loier est dû le cinq."))!;
    const twice = (await a.createNote(0, 60, 130, "Le le contrat du Grumbelwald est signé."))!;
    const zone = (await a.addTextBox(0, [300, 60, 170, 20], "Signatture du locataire du Grumbelwald", null))!;
    const answer = (await a.reply(0, zone, "Une fote, puis une fote."))!;
    await a.setField(0, target.index, { kind: "text", value: "Un apartement" });
    const texts = async () => Object.fromEntries((await engine.annotations(doc.id, 0)).annots.map((x) => [x.id, x]));
    const before = await texts();

    step = "première faute";
    await open();
    await at("loier");
    checks.place = (await says("Note, page 1")) && (await says("Le loier est dû le cinq."));
    await waitFor(() => visible('[role="option"]', box()!).some((o) => o.textContent?.trim() === "loyer"), 5000);
    r.languages = Array.from(box()!.querySelectorAll("select option")).map((o) => o.textContent);
    checks.language = !!button("Remplacer") && (r.languages as string[]).some((l) => l.startsWith("Français"));
    visible('[role="option"]', box()!).find((o) => o.textContent?.trim() === "loyer")!.click();
    await waitFor(() => field()?.value === "loyer", 3000);
    await sleep(pauseMs);
    await click("Remplacer");

    step = "mot répété";
    await at("le");
    checks.repeated = (await says("est écrit deux fois de suite")) && (await waitFor(() => document.activeElement?.textContent === "Retirer la répétition", 2000).then(() => true, () => false));
    await sleep(pauseMs);
    await click("Retirer la répétition");

    step = "ignorer partout";
    await at("Grumbelwald");
    checks.focus = await waitFor(() => document.activeElement === field(), 2000).then(() => true, () => false);
    await click("Ignorer partout");

    step = "remplacer partout";
    await at("Signatture");
    checks.everywhere = !button("Remplacer partout");
    await waitFor(() => field()?.value === "Signature", 3000);
    await click("Remplacer");
    await at("fote");
    await waitFor(() => button("Remplacer partout"), 3000);
    setNativeValue(field()!, "faute");
    await sleep(80);
    await sleep(pauseMs);
    await click("Remplacer partout");

    step = "champ de formulaire";
    await at("apartement");
    checks.field = await says("Champ « ");
    checks.last = await says("Dernier mot à voir");
    await waitFor(() => field()?.value === "appartement", 3000);
    await click("Remplacer");
    checks.done = await says("Vérification terminée : 6 corrections.");
    await sleep(pauseMs);
    await click("Fermer");
    await closed();

    step = "textes corrigés";
    const after = await texts();
    r.after = Object.values(after).map((x) => x.contents);
    checks.written =
      after[note]?.contents === "Le loyer est dû le cinq." &&
      after[twice]?.contents === "Le contrat du Grumbelwald est signé." &&
      after[zone]?.contents === "Signature du locataire du Grumbelwald" &&
      after[answer]?.contents === "Une faute, puis une faute." &&
      (await engine.fields(doc.id, 0)).find((f) => f.index === target.index)?.value === "Un appartement";
    // Une note ouverte derrière suit la correction : l'enregistrer ne la perd pas.
    const behind = visible<HTMLTextAreaElement>("textarea").find((x) => x.getAttribute("aria-label") === "Texte de la note");
    checks.editor = behind?.value === "Le contrat du Grumbelwald est signé.";
    // La zone de texte est restée le même commentaire, avec sa réponse, au même endroit.
    checks.same = after[answer]?.replyTo === zone && after[zone]?.created === before[zone]?.created && Math.abs(after[zone]!.rect[0] - before[zone]!.rect[0]) < 1 && Object.keys(after).length === Object.keys(before).length;

    step = "arrêter en route";
    await a.createNote(0, 60, 180, "Une fote et un loier.");
    await open();
    await at("Grumbelwald");
    await click("Ajouter au dictionnaire");
    await at("fote");
    setNativeValue(field()!, "faute");
    await sleep(80);
    await click("Remplacer");
    await at("loier");
    await click("Arrêter et garder les corrections");
    await closed();
    checks.kept = Object.values(await texts()).some((x) => x.contents === "Une faute et un loier.");

    step = "enregistrer et relire";
    if (!(await actions.save(doc.id))) throw new Error("enregistrement refusé");
    await actions.closeDoc(doc.id);
    await sleep(200);
    const again = await engine.open(work);
    const saved = (await engine.annotations(again.id, 0)).annots;
    checks.saved = saved.some((x) => x.id === zone && x.contents === "Signature du locataire du Grumbelwald") && (await engine.fields(again.id, 0)).some((f) => f.value === "Un appartement");
    await engine.close(again.id);
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 13;
  return r;
}

/** Créer un PDF depuis une page web, servie par l'application elle-même (webpage::fake) : rien ne part sur Internet. */
async function runPhase2Web(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const target = dirOf(path) + "depuis-web.pdf";
  const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
  const dialog = () => visible('[role="dialog"]').find((d) => d.querySelector("[data-create-pdf]")) ?? null;
  const button = (label: string, root: ParentNode | null) => (root ? visible<HTMLButtonElement>("button", root).find((b) => b.textContent?.trim() === label && !b.disabled && b.getAttribute("aria-disabled") !== "true") : undefined);
  const click = async (label: string, root: () => ParentNode | null = dialog) => (await waitFor(() => button(label, root()), 8000)).click();
  // Le navigateur lancé pour chaque page est lent à démarrer quand trois passages tournent ensemble.
  const took: number[] = [];
  const says = async (part: string) => {
    const t = performance.now();
    const ok = await waitFor(() => dialog()?.textContent?.includes(part), 45000).then(() => true, () => false);
    took.push(Math.round(performance.now() - t));
    return ok;
  };
  const type = async (text: string) => {
    setNativeValue(await waitFor(() => dialog()?.querySelector<HTMLInputElement>("input:not([type='checkbox'])"), 4000), text);
    await sleep(60);
  };
  const { pickSavePath } = engine;
  const offered: string[] = [];
  let step = "accueil";
  try {
    for (let id = actions.activeId(); id; id = actions.activeId()) {
      await actions.closeDoc(id);
      await sleep(200);
    }
    engine.pickSavePath = async (suggested) => (offered.push(suggested), target);
    const site = await engine.e2eSite();
    await click("Créer un PDF", () => document);
    (await waitFor(() => visible('[role="menuitem"]').find((m) => m.textContent?.startsWith("Depuis une page web…")), 4000)).click();
    await waitFor(dialog, 4000);

    step = "adresses refusées";
    checks.address = true;
    for (const bad of ["", "bonjour", "file:///C:/Windows/win.ini", "javascript:alert(1)", "deux mots.fr"]) {
      await type(bad);
      checks.address &&= !button("Créer le PDF…", dialog());
    }
    await type("www.exemple.fr/article");
    checks.address &&= !!button("Créer le PDF…", dialog());

    step = "page perdue";
    await type(site + "/perdu");
    await click("Créer le PDF…");
    checks.missing = await says("n'existe pas (erreur 404)");
    await sleep(pauseMs);
    step = "fichier";
    await type(site + "/fichier");
    await click("Créer le PDF…");
    checks.file = await says("un fichier à télécharger");
    step = "déjà un PDF";
    await type(site + "/deja.pdf");
    await click("Créer le PDF…");
    checks.isPdf = await says("est déjà un PDF");
    step = "personne ne répond";
    await type("http://127.0.0.1:9/");
    await click("Créer le PDF…");
    checks.unreachable = await says("n'a pas pu être chargée");
    r.took = took;

    step = "arrêt";
    await type(site + "/lent");
    await click("Créer le PDF…");
    await sleep(600);
    await click("Arrêter");
    await waitFor(() => button("Créer le PDF…", dialog()), 12000);
    checks.stop = !dialog()?.querySelector('[role="alert"]') && !actions.activeId();

    step = "article";
    const t0 = performance.now();
    await type(site + "/redirige");
    await click("Créer le PDF…");
    const made = await waitFor(() => actions.openDocs().find((d) => d.id === actions.activeId() && d.path.endsWith("depuis-web.pdf")), 40000);
    r.ms = Math.round(performance.now() - t0);
    const text = (await Promise.all(made.pages.map((_, i) => engine.textLayer(made.id, i)))).flat(2).map((w) => w.t).join(" ").replace(/\s+/g, " ");
    r.text = text.slice(0, 400);
    const links = (await Promise.all(made.pages.map((_, i) => engine.links(made.id, i)))).flat();
    r.links = links;
    checks.pages = made.pages.length >= 2 && Math.abs(made.pages[0]![0] - (navigator.language === "en-US" ? 612 : 595)) < 2;
    checks.name = offered.at(-1) === "127.0.0.1.pdf";
    checks.link = JSON.stringify(links).includes("https://exemple.fr/suite");
    // L'image qui n'arrive qu'en faisant défiler est là ; la page n'a lu aucun fichier et ne voit pas l'application.
    checks.image = text.includes("Image tardive reçue");
    checks.apart = text.includes("Rien lu") && text.includes("Rien vu");
    await sleep(pauseMs * 2);
    await actions.closeDoc(made.id);
    await sleep(200);
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  } finally {
    engine.pickSavePath = pickSavePath;
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 11;
  return r;
}

/** Créer un PDF depuis Word, Excel ou PowerPoint, avec le convertisseur simulé (office::fake). */
async function runPhase2Office(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const target = dirOf(path) + "depuis-office.pdf";
  const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
  const dialog = () => visible('[role="dialog"]').find((d) => d.querySelector("[data-create-pdf]")) ?? null;
  const button = (label: string, root: ParentNode | null) => (root ? visible<HTMLButtonElement>("button", root).find((b) => b.textContent?.trim() === label && !b.disabled && b.getAttribute("aria-disabled") !== "true") : undefined);
  const click = async (label: string, root: () => ParentNode | null = dialog) => (await waitFor(() => button(label, root()), 6000)).click();
  const says = (part: string) => waitFor(() => dialog()?.textContent?.includes(part), 6000).then(() => true, () => false);
  /** Le PDF créé, passé devant (d'autres documents peuvent être ouverts). */
  const created = () => actions.openDocs().find((d) => d.id === actions.activeId() && d.path.endsWith("depuis-office.pdf"));
  const closed = () => waitFor(() => (dialog() ? null : true), 6000);
  const open = async (name: string) => {
    engine.pickFiles = async (kind) => (kind === "office" ? [dirOf(path) + name] : []);
    await click("Créer un PDF", () => document);
    (await waitFor(() => visible('[role="menuitem"]').find((m) => m.textContent?.startsWith("Depuis Word, Excel ou PowerPoint…")), 4000)).click();
    await waitFor(() => dialog()?.textContent?.includes(name), 5000);
  };
  const { pickFiles, pickSavePath, officeSource } = engine;
  const offered: string[] = [];
  let step = "accueil";
  try {
    for (let id = actions.activeId(); id; id = actions.activeId()) {
      await actions.closeDoc(id);
      await sleep(200);
    }
    engine.pickSavePath = async (suggested) => (offered.push(suggested), target);

    step = "aucun logiciel";
    engine.officeSource = async () => ({ kind: "word", tools: [], fromInternet: false });
    await open("contrat.docx");
    checks.none = (await says("Il faut Microsoft Office ou LibreOffice")) && !button("Créer le PDF…", dialog());
    await sleep(pauseMs);
    await click("Fermer");
    await closed();

    step = "protégé, d'Internet";
    engine.officeSource = async (p) => ({ ...(await officeSource(p)), fromInternet: true });
    await open("protege.docx");
    checks.internet = (await says("Ce fichier vient d'Internet")) && (await says("Microsoft Word"));
    await click("Créer le PDF…");
    checks.busy = await says("Conversion avec Microsoft Word…");
    checks.password = await says("protégé par un mot de passe");
    await sleep(pauseMs);
    await click("Annuler");
    await closed();
    engine.officeSource = officeSource;

    step = "abîmé";
    await open("abime.pptx");
    await click("Créer le PDF…");
    checks.broken = (await says("Microsoft PowerPoint")) && (await says("Il répond : « fichier endommagé »"));
    await click("Annuler");
    await closed();

    step = "arrêt";
    await open("long.docx");
    await click("Créer le PDF…");
    await sleep(300);
    await click("Arrêter");
    await waitFor(() => button("Créer le PDF…", dialog()), 4000);
    checks.stop = !dialog()?.querySelector('[role="alert"]') && !actions.activeId();
    await click("Annuler");
    await closed();

    step = "classeur";
    await open("budget 2026.xlsx");
    (await waitFor(() => dialog()?.querySelector<HTMLInputElement>('input[type="checkbox"]'), 3000)).click();
    await sleep(80);
    await sleep(pauseMs);
    await click("Créer le PDF…");
    const made = await waitFor(created, 8000);
    checks.workbook = made.pages.length === 2;
    checks.name = offered.at(-1)?.endsWith("budget 2026.pdf") ?? false;
    await actions.closeDoc(made.id);
    await sleep(300);

    step = "LibreOffice, depuis des fichiers copiés";
    await engine.e2eClipboard({ files: [dirOf(path) + "budget 2026.xlsx"], text: null, image: null });
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "v", ctrlKey: true, bubbles: true, cancelable: true }));
    await waitFor(dialog, 4000);
    const tool = await waitFor(() => Array.from(dialog()?.querySelectorAll("select") ?? []).find((s) => Array.from(s.options).some((o) => o.value === "libreoffice")), 4000);
    setNativeValue(tool, "libreoffice");
    await sleep(120);
    checks.option = !dialog()?.querySelector('input[type="checkbox"]');
    await click("Créer le PDF…");
    const other = await waitFor(created, 8000);
    checks.libreoffice = other.pages.length === 2;
    await actions.closeDoc(other.id);
    await sleep(200);
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  }
  Object.assign(engine, { pickFiles, pickSavePath, officeSource });
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 10;
  return r;
}

/** Défilement automatique : vitesse, pause, sens, molette, fin du document, page par page. */
async function runPhase2AutoScroll(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
  const bar = () => visible("[data-autoscroll]")[0] ?? null;
  const area = () => visible('[role="document"]')[0]!;
  const key = (k: string, more: KeyboardEventInit = {}) => document.body.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...more }));
  const press = async (label: string) => (await waitFor(() => visible<HTMLButtonElement>("button", bar() ?? document).find((b) => b.getAttribute("aria-label") === label && !b.disabled), 4000)).click();
  const says = (text: string) => waitFor(() => bar()?.querySelector('[role="status"]')?.textContent === text, 3000).then(() => true, () => false);
  /** Pixels par seconde, mesurés. */
  const pace = async (ms = 700) => {
    const [y, t0] = [area().scrollTop, performance.now()];
    await sleep(ms);
    return Math.round(((area().scrollTop - y) * 1000) / (performance.now() - t0));
  };
  const near = (v: number, want: number) => Math.abs(v - want) <= Math.abs(want) * 0.35 + 4;
  let step = "démarrer";
  try {
    for (let id = actions.activeId(); id; id = actions.activeId()) {
      await actions.closeDoc(id);
      await sleep(200);
    }
    const doc = await actions.openPath(dirOf(path) + "01-texte-10p.pdf");
    if (!doc) throw new Error("01-texte-10p.pdf introuvable");
    const view = await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null), 5000);
    view.jumpTo(1);
    await sleep(500);
    await engine.setPreference("autoScrollSpeed", 5);
    key("H", { ctrlKey: true, shiftKey: true });
    checks.starts = await says("Vitesse 5");
    r.usual = await pace();
    await sleep(pauseMs);

    step = "vitesse";
    key("8");
    checks.speed = (await says("Vitesse 8")) && near(r.usual as number, 60);
    r.fast = await pace();
    key("ArrowUp");
    checks.slower = (await says("Vitesse 7")) && near(r.fast as number, 220);
    await press("Plus vite");
    checks.faster = await says("Vitesse 8");

    step = "pause";
    await press("Pause");
    await says("En pause");
    r.paused = await pace(300);
    await sleep(pauseMs);
    checks.paused = r.paused === 0;
    await press("Reprendre");

    step = "autre endroit";
    // Aller ailleurs n'arrête pas le défilement : il repart de là.
    view.jumpTo(5);
    await sleep(300);
    const from = view.view().page;
    r.elsewhere = [from, await pace()];
    checks.elsewhere = from === 5 && near((r.elsewhere as number[])[1]!, 220);

    step = "remonter";
    await press("Défiler vers le haut");
    await sleep(100);
    r.up = await pace();
    checks.up = near(r.up as number, -220);
    await sleep(pauseMs);

    step = "arrêter";
    key("Escape");
    await waitFor(() => (bar() ? null : true), 3000);
    checks.stops = (await pace(300)) === 0;
    checks.remembered = (await engine.preferences()).autoScrollSpeed === 8;

    step = "fin du document";
    view.jumpTo(10);
    await sleep(400);
    key("H", { ctrlKey: true, shiftKey: true });
    await says("Vitesse 8");
    key("9");
    checks.ends = await waitFor(() => (bar() ? null : true), 15000).then(() => area().scrollTop >= area().scrollHeight - area().clientHeight - 2, () => false);

    step = "page par page";
    key("l", { ctrlKey: true });
    await sleep(600);
    view.jumpTo(1);
    await sleep(400);
    key("H", { ctrlKey: true, shiftKey: true });
    await waitFor(bar, 3000);
    key("9");
    await sleep(pauseMs);
    checks.pages = await waitFor(() => (view.view().page >= 3 ? true : null), 20000).then(() => true, () => false);
    // Échap arrête le défilement avant de quitter le plein écran.
    key("Escape");
    await waitFor(() => (bar() ? null : true), 3000);
    checks.fullscreen = !!visible("[data-immersive-bar]")[0];
    key("Escape");
    await waitFor(() => (visible("[data-immersive-bar]")[0] ? null : true), 3000);
    await actions.closeDoc(doc.id);
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 12;
  return r;
}

/** Numériser un papier, avec le scanner simulé de l'application (jamais celui de l'utilisateur). */
async function runPhase2Scanner(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const target = dirOf(path) + "numerisation.pdf";
  const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
  const dialog = () => visible('[role="dialog"]').find((d) => d.querySelector("[data-scanner]")) ?? null;
  const button = (label: string, root: ParentNode | null) => (root ? visible<HTMLButtonElement>("button", root).find((b) => (b.getAttribute("aria-label") ?? b.textContent?.trim()) === label && !b.disabled && b.getAttribute("aria-disabled") !== "true") : undefined);
  const click = async (label: string, root: () => ParentNode | null = dialog) => (await waitFor(() => button(label, root()), 6000)).click();
  const select = (value: string) => Array.from(dialog()?.querySelectorAll("select") ?? []).find((s) => Array.from(s.options).some((o) => o.value === value));
  const choose = async (value: string) => {
    setNativeValue(await waitFor(() => select(value), 4000), value);
    await sleep(80);
  };
  const thumbs = () => dialog()?.querySelectorAll("ol li").length ?? 0;
  const says = (part: string) => waitFor(() => dialog()?.textContent?.includes(part), 8000).then(() => true, () => false);
  const idle = () => waitFor(() => (button("Arrêter", dialog()) ? null : (button("Numériser", dialog()) ?? button("Numériser la suite", dialog()))), 12000);
  const open = async () => {
    await click("Créer un PDF", () => document);
    (await waitFor(() => visible('[role="menuitem"]').find((m) => m.textContent?.startsWith("Depuis un scanner…")), 4000)).click();
  };
  const pick = engine.pickSavePath;
  const { scanners } = engine;
  let step = "accueil";
  try {
    for (let id = actions.activeId(); id; id = actions.activeId()) {
      await actions.closeDoc(id);
      await sleep(200);
    }

    step = "aucun scanner";
    engine.scanners = async () => [];
    await open();
    checks.none = await says("Aucun scanner trouvé");
    await sleep(pauseMs);
    engine.scanners = scanners;
    await click("Rechercher à nouveau");

    step = "vitre";
    await choose("150");
    checks.choices = !!select("flatbed") && !!select("mono") && !!select("full") && !button("Créer le PDF…", dialog());
    await sleep(pauseMs);
    await click("Numériser");
    await waitFor(() => thumbs() === 1, 8000);
    checks.glass = dialog()?.querySelector<HTMLImageElement>("ol img")?.src.startsWith("data:image/jpeg") ?? false;
    await idle();

    step = "chargeur recto verso";
    await choose("feeder");
    await choose("mono");
    (await waitFor(() => dialog()?.querySelector<HTMLInputElement>('input[type="checkbox"]'), 3000)).click();
    await sleep(80);
    await click("Numériser la suite");
    await sleep(Math.min(pauseMs, 900));
    await waitFor(() => thumbs() === 5, 8000);
    checks.duplex = true;
    await idle();

    step = "papier coincé";
    await choose("gray");
    await click("Numériser la suite");
    checks.jam = (await says("Le papier est coincé")) && (await says("Les 2 pages déjà prises sont gardées.")) && thumbs() === 7;
    await sleep(pauseMs);
    await idle();

    step = "arrêt";
    await choose("color");
    await click("Numériser la suite");
    await says("1 page prise…");
    await click("Arrêter");
    checks.stop = (await says("Numérisation arrêtée.")) && (await says("sont gardées.").then((s) => s || !!dialog()?.textContent?.includes("est gardée."))) && thumbs() > 7 && thumbs() < 11;
    r.afterStop = thumbs();
    await idle();

    step = "chargeur vide";
    await choose("600");
    await click("Numériser la suite");
    checks.empty = (await says("Le chargeur est vide")) && thumbs() === r.afterStop;
    await idle();

    step = "scanner éteint";
    await choose("eteint");
    checks.offline = (await says("Le scanner ne répond pas")) && !dialog()?.textContent?.includes("Le chargeur est vide") && !button("Numériser la suite", dialog());
    await sleep(pauseMs);
    await choose("essai");
    await idle();
    checks.back = !dialog()?.textContent?.includes("ne répond pas");

    step = "ranger les pages";
    while (thumbs() > 4) {
      const n = thumbs();
      await click(`Retirer la page ${n}`);
      await waitFor(() => thumbs() === n - 1, 3000);
    }
    await click("Reculer la page 1");
    await sleep(80);
    await click("Tourner la page 1");
    await sleep(pauseMs);

    step = "ne pas perdre les pages";
    await click("Annuler");
    const alert = () => visible('[role="alertdialog"]')[0] ?? null;
    await sleep(pauseMs);
    await click("Continuer la numérisation", alert);
    await waitFor(() => (alert() ? null : true), 4000);
    checks.kept = thumbs() === 4;

    step = "créer";
    engine.pickSavePath = async (suggested) => {
      r.suggested = suggested;
      return target;
    };
    await click("Créer le PDF…");
    const made = await waitFor(() => actions.openDocs().find((d) => d.path.toLowerCase() === target.toLowerCase() && d.id === actions.activeId()), 10000);
    r.sizes = made.pages.map((p) => p.map(Math.round).join("x"));
    // Première page : celle du chargeur, tournée ; la feuille de la vitre est passée en deuxième.
    checks.pdf = JSON.stringify(r.sizes) === JSON.stringify(["842x595", "595x842", "595x842", "595x842"]) && r.suggested === "Numérisation.pdf";
    checks.banner = await waitFor(() => document.body.textContent?.includes("Ce document semble numérisé"), 6000).then(() => true, () => false);
    await sleep(pauseMs);
    await actions.closeDoc(made.id);

    step = "rouvrir";
    await open();
    await idle();
    checks.remembered = select("feeder")?.value === "feeder" && select("color")?.value === "color" && thumbs() === 0;
    await click("Annuler");
    checks.closed = await waitFor(() => (dialog() ? null : true), 4000).then(() => true, () => false);
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  } finally {
    engine.pickSavePath = pick;
    engine.scanners = scanners;
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 14;
  return r;
}

/** Plusieurs pages par feuille, livret, affiche : ordre des pages, boîte Imprimer, vraie impression. */
async function runPhase2Print(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const eq = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
  let step = "calculs";
  try {
    const seq = (n: number) => [...Array(n).keys()];
    checks.booklet =
      eq(bookletPages(seq(8), "both", false), [7, 0, 1, 6, 5, 2, 3, 4]) &&
      eq(bookletPages(seq(5), "both", false), [-1, 0, 1, -1, -1, 2, 3, 4]) &&
      eq(bookletPages(seq(8), "front", false), [7, 0, 5, 2]) &&
      eq(bookletPages(seq(8), "back", false), [1, 6, 3, 4]) &&
      eq(bookletPages(seq(4), "both", true), [0, 3, 2, 1]);
    const a4: [number, number] = [595, 842];
    const shape = (n: number, page: [number, number], o: "auto" | "portrait" = "auto") => {
      const b = bestGrid("pages", n, page, a4, o, false);
      return `${b.grid.cols}x${b.grid.rows}${b.landscape ? "L" : "P"}`;
    };
    r.shapes = [shape(2, a4), shape(2, [842, 595]), shape(4, a4), shape(2, a4, "portrait")];
    checks.shapes = eq(r.shapes, ["2x1L", "1x2P", "2x2P", "1x2P"]);

    step = "boîte";
    const doc = await actions.openPath(dir + "01-texte-10p.pdf");
    if (!doc) throw new Error("document introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    actions.openPrint();
    const dialog = () => document.querySelector("[data-print-preview]")?.closest<HTMLElement>('[role="dialog"]') ?? null;
    await waitFor(dialog, 6000);
    /** Pages montrées dans l'aperçu ; les listes déroulantes ont un <select> natif caché. */
    const shown = () => Array.from(dialog()?.querySelectorAll<HTMLElement>("[data-print-preview] img") ?? []).map((i) => i.dataset.page).join(" ");
    const papers = () => dialog()?.querySelector("[data-print-papers]")?.textContent ?? "";
    const choose = async (value: string) => {
      const list = await waitFor(() => Array.from(dialog()?.querySelectorAll("select") ?? []).find((x) => Array.from(x.options).some((o) => o.value === value)), 3000);
      setNativeValue(list, value);
      await sleep(150);
    };
    const next = () => dialog()?.querySelector<HTMLButtonElement>('button[aria-label="Page suivante de l\'aperçu"]')?.click();
    checks.single = shown() === "1" && !papers();
    await sleep(pauseMs);
    await choose("several");
    const two = shown();
    await choose("4");
    const four = shown();
    r.several = { two, four, papers: papers() };
    checks.several = two === "1 2" && four === "1 2 3 4" && papers().startsWith("3 feuilles");
    await sleep(pauseMs);
    await choose("booklet");
    const cover = shown();
    next();
    next();
    await sleep(150);
    r.bookletDialog = { cover, third: shown(), help: dialog()?.querySelector("[data-print-help]")?.textContent };
    checks.bookletDialog = cover === "1" && shown() === "10 3";
    await sleep(pauseMs);
    await choose("poster");
    checks.poster = shown() === "1" && papers().startsWith("40 feuilles");
    await sleep(pauseMs);
    Array.from(dialog()?.querySelectorAll("button") ?? []).find((x) => x.textContent === "Annuler")?.click();
    await waitFor(() => (dialog() ? null : true), 3000);

    step = "impression";
    const printer = (await engine.printers()).find((x) => x.name === "Microsoft Print to PDF");
    if (printer) {
      const out = dir + "livret-e2e.pdf";
      const sent = await engine.print(doc.id, {
        printer: printer.name,
        pages: bookletPages(seq(10), "both", false),
        grid: { kind: "booklet", cols: 2, rows: 1, lines: false },
        scale: "fit",
        customScale: 100,
        orientation: "landscape",
        duplex: "none",
        copies: 1,
        comments: true,
        outputFile: out,
      });
      const back = await until(async () => await engine.open(out).catch(() => null), 20000);
      const [w, h] = back?.pages[0] ?? [0, 0];
      // Les lettres y sont des tracés : la place de chaque page est vérifiée au pixel par le moteur.
      r.printed = { sent, sides: back?.pageCount, w, h };
      checks.printed = sent === 6 && back?.pageCount === 6 && w > h;
      if (back) engine.close(back.id);
      if (pauseMs) {
        await actions.openPath(out);
        const shownFile = await waitFor(() => actions.doc());
        await sleep(pauseMs);
        shownFile.jumpTo(3);
        await sleep(pauseMs);
      }
    } else {
      r.printed = "imprimante « Microsoft Print to PDF » absente : vérification sautée";
    }
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length >= 6;
  return r;
}

async function runPhase2Labels(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
  const dialog = () => visible("[data-numbering-dialog], [data-properties]")[0]?.closest<HTMLElement>('[role="dialog"]') ?? null;
  const find = (label: string, root: ParentNode = document) => visible<HTMLButtonElement>("button", root).find((b) => (b.getAttribute("aria-label") ?? b.textContent?.trim()) === label && !b.disabled);
  const click = async (label: string, root = () => document as ParentNode | null) => (await waitFor(() => find(label, root() ?? document), 6000)).click();
  const field = (label: string) => Array.from(dialog()?.querySelectorAll("input") ?? []).find((i) => Array.from(i.labels ?? []).some((l) => l.textContent?.trim() === label)) ?? null;
  const type = async (label: string, v: string) => {
    const el = await waitFor(() => field(label), 3000);
    el.focus();
    setNativeValue(el, v);
    leave(el);
    await sleep(60);
  };
  let step = "documents";
  try {
    const work = dir + "a-numeroter.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("document introuvable");
    const d = await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const info = () => actions.openDocs().find((x) => x.id === doc.id);
    const labels = () => info()?.labels?.join(" ") ?? "aucun";
    const is = (want: string) => waitFor(() => (labels() === want ? true : null), 8000).catch(() => false);
    checks.none = labels() === "aucun";

    step = "propriétés";
    const open = async () => {
      actions.setPropertiesOpen(true);
      await waitFor(() => field("Titre"), 6000);
    };
    await open();
    checks.untouched = !!find("Fermer", dialog()!) && !find("Appliquer", dialog()!);
    await type("Titre", "Rapport d'été <2026>");
    await type("Mots-clés", "bail, loyer");
    await sleep(pauseMs);
    await click("Appliquer", dialog);
    await waitFor(() => (!dialog() && info()?.title === "Rapport d'été <2026>" ? true : null), 8000);
    const p = await engine.properties(doc.id);
    r.described = { title: p.title, keywords: p.keywords };
    checks.described = p.keywords === "bail, loyer" && !!info()?.dirty;

    step = "numéroter";
    await click("Organiser les pages");
    const organize = () => visible("[data-organize]")[0] ?? null;
    await waitFor(() => (organize()?.querySelectorAll("[role='row']").length === 10 ? true : null), 6000);
    await click("Numéroter les pages", organize);
    await waitFor(dialog, 4000);
    checks.whole = field("Pages à numéroter")?.value === "1-10";
    await type("Pages à numéroter", "1-3");
    checks.sample = dialog()?.querySelector("[data-numbering-sample]")?.textContent === "Aperçu : i, ii, iii";
    await sleep(pauseMs);
    await click("Numéroter", dialog);
    checks.numbered = !!(await is("i ii iii 1 2 3 4 5 6 7")) && !dialog();
    const cells = () => Array.from(organize()?.querySelectorAll("[data-page-label]") ?? []).map((e) => e.textContent);
    checks.grid = cells()[1] === "ii (2)" && cells()[3] === "1 (4)";
    await sleep(pauseMs);

    step = "annuler et rétablir";
    await click("Annuler", organize);
    const undone = !!(await is("aucun"));
    await click("Rétablir", organize);
    checks.undo = undone && !!(await is("i ii iii 1 2 3 4 5 6 7"));
    await click("Terminer", organize);
    // La notification des propriétés est encore là : son bouton n'annule pas la numérotation, faite depuis.
    const notices = () => document.querySelector<HTMLElement>('[aria-label="Notifications"]');
    find("Annuler", notices() ?? document.createElement("div"))?.click();
    checks.notice = !!(await waitFor(() => (notices()?.textContent?.includes("encore été modifié depuis") ? true : null), 3000).catch(() => false)) && labels() === "i ii iii 1 2 3 4 5 6 7";

    step = "aller à un numéro";
    const box = () => visible<HTMLInputElement>('input[aria-label^="Numéro de page affiché"]')[0];
    const goTo = async (v: string, page: number) => {
      const el = await waitFor(box, 4000);
      el.focus();
      setNativeValue(el, v);
      el.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
      return !!(await waitFor(() => (d.currentPage() === page ? true : null), 4000).catch(() => false));
    };
    // « 2 » désigne la page numérotée 2, pas la deuxième ; « 10 » n'est pas un numéro : dixième page.
    checks.goto = (await goTo("2", 5)) && (await goTo("III", 3)) && (await goTo("10", 10)) && (await goTo("ii", 2));
    await sleep(150);
    checks.box = box()?.value === "ii";
    const el = box()!;
    el.focus();
    setNativeValue(el, "zz");
    leave(el);
    await sleep(150);
    checks.unknown = box()?.value === "ii" && d.currentPage() === 2;
    d.openPanel("thumbnails");
    checks.thumbs = !!(await waitFor(() => document.querySelector('[data-thumb="2"][aria-label="Page ii (2 sur 10)"]'), 4000).catch(() => null));
    await sleep(pauseMs);

    step = "enregistrer et rouvrir";
    checks.saved = (await actions.save(doc.id)) === true;
    await actions.closeDoc(doc.id);
    const again = await engine.open(work);
    const kept = await engine.properties(again.id);
    checks.reopened = again.labels?.join(" ") === "i ii iii 1 2 3 4 5 6 7" && kept.title === "Rapport d'été <2026>" && kept.keywords === "bail, loyer";

    step = "les numéros suivent les pages";
    const after = async (op: PageOp) => (await engine.pages(again.id, op)).info.labels?.join(" ") ?? "aucun";
    r.follow = [await after({ kind: "delete", pages: [0] }), await after({ kind: "undo" }), await after({ kind: "move", pages: [0], before: 10 })];
    checks.follow = (r.follow as string[]).join("|") === "i ii 1 2 3 4 5 6 7|i ii iii 1 2 3 4 5 6 7|i ii 1 2 3 4 5 6 7 iii";
    checks.reset = (await engine.editDocument(again.id, { kind: "number", numbering: null })).info.labels === null;
    engine.close(again.id);
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 17;
  return r;
}

/** Rogner des pages : cadre tiré à la souris, marges au clavier, bords blancs, texte masqué, retour. */
async function runPhase2Crop(engine: EngineClient, actions: AppActions, path: string, pauseMs = 0) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
  const toasts = () => document.querySelector('[aria-label="Notifications"]')?.textContent ?? "";
  const dialog = () => visible("[data-crop-dialog]")[0]?.closest<HTMLElement>('[role="dialog"]') ?? null;
  const find = (label: string, root: ParentNode = document) => visible<HTMLButtonElement>("button", root).find((b) => (b.getAttribute("aria-label") ?? b.textContent?.trim()) === label && !b.disabled);
  const click = async (label: string, root = () => document as ParentNode | null) => (await waitFor(() => find(label, root() ?? document), 6000)).click();
  const field = (label: string) => Array.from(dialog()?.querySelectorAll("input") ?? []).find((i) => i.getAttribute("aria-label") === label || Array.from(i.labels ?? []).some((l) => l.textContent?.trim() === label)) ?? null;
  const shown = (label: string) => Number((field(label)?.value ?? "").replace(",", "."));
  const type = async (label: string, v: string) => {
    const el = await waitFor(() => field(label), 3000);
    el.focus();
    setNativeValue(el, v);
    leave(el);
    await sleep(60);
  };
  const near = (a: number | undefined, b: number, tol = 1.5) => a !== undefined && Math.abs(a - b) <= tol;
  const CM = 72 / 2.54;
  let step = "documents";
  try {
    const work = dir + "a-rogner.pdf";
    await engine.combine([dir + "01-texte-10p.pdf"], work, { size: { kind: "a4" }, margin: 0 });
    const doc = await actions.openPath(work);
    if (!doc) throw new Error("document introuvable");
    await waitFor(() => (actions.activeId() === doc.id ? actions.doc() : null));
    const info = () => actions.openDocs().find((d) => d.id === doc.id);
    const [w, h] = doc.pages[1] ?? [0, 0];
    const letters = async (p: number) => (await engine.textLayer(doc.id, p)).flat().map((x) => x.t).join("").replace(/\s/g, "").length;
    const before = await letters(1);

    step = "boîte";
    await click("Organiser les pages");
    const grid = await waitFor(() => visible("[data-organize] [role='grid']")[0], 6000);
    const rows = () => grid.querySelectorAll("[role='row']").length;
    await waitFor(() => (rows() === 10 ? true : null), 4000);
    const pick = () => {
      const cell = grid.querySelectorAll<HTMLElement>("[role='row']")[1]!;
      const box = cell.getBoundingClientRect();
      const at: PointerEventInit = { bubbles: true, cancelable: true, composed: true, pointerType: "mouse", pointerId: 1, isPrimary: true, button: 0, buttons: 1, clientX: box.left + box.width / 2, clientY: box.top + box.height / 3 };
      cell.dispatchEvent(new PointerEvent("pointerdown", at));
      cell.dispatchEvent(new MouseEvent("mousedown", at));
      cell.dispatchEvent(new PointerEvent("pointerup", { ...at, buttons: 0 }));
      cell.dispatchEvent(new MouseEvent("mouseup", { ...at, buttons: 0 }));
      cell.dispatchEvent(new MouseEvent("click", { ...at, buttons: 0, detail: 1 }));
    };
    pick();
    const open = async () => {
      await click("Rogner les pages", () => visible("[data-organize]")[0] ?? null);
      await waitFor(dialog, 4000);
      await waitFor(() => {
        const img = dialog()?.querySelector<HTMLImageElement>("[data-crop-dialog] img");
        return img?.complete && img.naturalWidth > 0 ? true : null;
      }, 6000);
    };
    await open();
    checks.start = field("Pages à rogner")?.value === "2" && !find("Rogner", dialog()!);
    // Suppr dans la boîte ne doit pas effacer la page choisie derrière.
    const pagesField = field("Pages à rogner")!;
    pagesField.focus();
    pagesField.dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true, cancelable: true }));
    await sleep(300);
    checks.keys = rows() === 10 && !!dialog();

    step = "glisser une poignée";
    await type("Pages à rogner", "2-3");
    const pull = async (css: string, dx: number, dy: number) => {
      const el = await waitFor(() => dialog()?.querySelector<HTMLElement>(css), 3000);
      const b = el.getBoundingClientRect();
      const p: PointerEventInit = { bubbles: true, cancelable: true, composed: true, pointerType: "mouse", pointerId: 7, isPrimary: true, button: 0, buttons: 1, clientX: b.left + b.width / 2, clientY: b.top + b.height / 2 };
      el.dispatchEvent(new PointerEvent("pointerdown", p));
      await sleep(30);
      el.dispatchEvent(new PointerEvent("pointermove", { ...p, clientX: p.clientX! + dx, clientY: p.clientY! + dy }));
      await sleep(30);
      el.dispatchEvent(new PointerEvent("pointerup", { ...p, buttons: 0 }));
      await sleep(60);
    };
    await pull('[data-crop-handle="-1,-1"]', 40, 60);
    const drawn = [shown("Gauche"), shown("Haut")];
    await pull("[data-crop-frame]", -500, 0);
    const slid = [shown("Gauche"), shown("Haut"), shown("Droite")];
    r.drag = { drawn, slid };
    checks.drag = drawn.every((v) => v > 1) && slid[0] === 0 && slid[1] === drawn[1] && near(slid[2], drawn[0] ?? 0, 0.11);
    await sleep(pauseMs);

    step = "marges impossibles";
    await type("Gauche", "30");
    checks.refused = !!(await waitFor(() => (dialog()?.textContent?.includes("ne laissent presque rien") && !find("Rogner", dialog()!) ? true : null), 3000));

    step = "marges au clavier";
    await type("Gauche", "1");
    await type("Droite", "2");
    await type("Haut", "0");
    await type("Bas", String(Math.round(h / 2 / CM)));
    await sleep(pauseMs);
    await click("Rogner", dialog);
    await waitFor(() => (!dialog() && info()?.pages[1] && !near(info()!.pages[1]![0], w) ? true : null), 8000);
    const size = info()!.pages[1]!;
    r.size = { whole: [w, h], size };
    const cut = Math.round(h / 2 / CM) * CM;
    checks.cropped = near(size[0], w - 3 * CM) && near(size[1], h - cut) && near(info()!.pages[2]?.[0], w - 3 * CM) && near(info()!.pages[0]?.[0], w) && rows() === 10;
    const after = await letters(1);
    // Le numéro, en bas de page, n'est plus lu, mais le caviardage le voit toujours.
    const word = (await engine.textLayer(doc.id, 0)).flat().at(-1)?.t.trim() ?? "";
    const seek = async (id: number, p: number, q: string) => {
      const s = (await engine.search(id, p, 1, q, false, false)).pages[0];
      return [s?.hits.length ?? 0, s?.hidden.length ?? 0];
    };
    const [seen0, masked0] = await seek(doc.id, 0, word);
    const [seen1, masked1] = await seek(doc.id, 1, word);
    r.text = { before, after, word, seen0, masked0, seen1, masked1 };
    checks.text = after > 0 && after < before * 0.8 && masked0 === 0 && (masked1 ?? 0) > 0 && (seen1 ?? 0) + (masked1 ?? 0) > 0;
    await sleep(pauseMs);

    step = "annuler, rétablir";
    await click("Annuler", () => visible("[data-organize]")[0] ?? null);
    await waitFor(() => (near(info()?.pages[1]?.[0], w) ? true : null), 6000);
    const undone = await letters(1);
    await click("Rétablir", () => visible("[data-organize]")[0] ?? null);
    await waitFor(() => (near(info()?.pages[1]?.[0], w - 3 * CM) ? true : null), 6000);
    checks.undo = undone === before && (await letters(1)) === after;

    step = "pages entières";
    pick(); // rétablir vide la sélection
    await open();
    await type("Pages à rogner", "1-10");
    await click("Rétablir les pages entières", dialog);
    await waitFor(() => (!dialog() && info()?.pages.every((s) => near(s[0], w) && near(s[1], h)) ? true : null), 8000);
    checks.whole = (await letters(1)) === before;
    await open();
    await click("Rétablir les pages entières", dialog);
    checks.already = !!(await waitFor(() => (toasts().includes("déjà entières") ? true : null), 5000));

    step = "marges blanches";
    await type("Pages à rogner", "1-10");
    await click("Retirer les marges blanches", dialog);
    await waitFor(() => (shown("Gauche") > 0.5 && find("Rogner", dialog()!) ? true : null), 15000);
    r.trim = ["Haut", "Bas", "Gauche", "Droite"].map(shown);
    await sleep(pauseMs);
    await click("Rogner", dialog);
    await waitFor(() => (!dialog() && !near(info()?.pages[0]?.[0], w) ? true : null), 8000);
    const edges = await Promise.all([0, 4, 9].map((p) => engine.pageEdges(doc.id, p)));
    r.edges = edges;
    // Rien du contenu n'est masqué, et il reste un peu de blanc autour.
    checks.trim = (await letters(1)) === before && (r.trim as number[]).every((v) => v > 0.5) && edges.every((e) => !!e && e.every((v) => v > 5 && v < 25));

    step = "relecture";
    await click("Terminer", () => visible("[data-organize]")[0] ?? null);
    const kept = info()!.pages[3]!;
    checks.saved = !!info()?.dirty && (await actions.save(doc.id));
    await sleep(pauseMs);
    await actions.closeDoc(doc.id);
    await waitFor(() => (info() ? null : true), 4000);
    const back = await engine.open(work);
    const full = await engine.pages(back.id, { kind: "crop", pages: [3], margins: null });
    checks.back = near(back.pages[3]?.[0], kept[0]) && near(back.pages[3]?.[1], kept[1]) && near(full.info.pages[3]?.[0], w) && near(full.info.pages[3]?.[1], h);
    engine.close(back.id);

    step = "page tournée";
    const mixed = await engine.open(dir + "07-tailles-mixtes-rotation.pdf");
    const m: [number, number, number, number] = [10, 20, 30, 40];
    const all = mixed.pages.map((_, i) => i);
    const cropped = await engine.pages(mixed.id, { kind: "crop", pages: all, margins: m });
    checks.rotated = cropped.info.pages.every((s, i) => near(s[0], (mixed.pages[i]?.[0] ?? 0) - 40) && near(s[1], (mixed.pages[i]?.[1] ?? 0) - 60));
    const wrong = await engine.pages(mixed.id, { kind: "crop", pages: all, margins: [5000, 0, 0, 0] }).then(() => "accepté", (e) => String(e));
    checks.safe = wrong.includes("crop_small");
    engine.close(mixed.id);
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 14;
  return r;
}

/** Valider les signatures : bandeau, panneau, confiance, version signée, document modifié ou falsifié. */
async function runPhase2Verify(engine: EngineClient, actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  let step = "début";
  try {
    const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]") && !e.closest(".hidden"));
    const click = async (label: string, root = "body") =>
      (await waitFor(() => visible<HTMLButtonElement>(`${root} button`).find((b) => (b.getAttribute("aria-label") ?? b.textContent?.trim()) === label && !b.disabled), 6000)).click();
    const banner = (level: string) => waitFor(() => visible(`[data-signature-banner="${level}"]`)[0], 8000);
    const card = (level: string) => waitFor(() => visible(`[data-signature][data-level="${level}"]`)[0], 8000);
    const open = async (file: string) => {
      const d = await actions.openPath(dir + file);
      if (!d) throw new Error(`${file} introuvable`);
      await waitFor(() => (actions.activeId() === d.id ? actions.doc() : null));
      return d;
    };

    step = "document signé";
    const pfx = dir + "verifier.pfx";
    const source = { kind: "file" as const, path: pfx, password: "essai-e2e" };
    await engine.createCertificate({ name: "Jeanne Essai", organization: "", email: "", file: [pfx, "essai-e2e"] });
    await engine.combine([dir + "01-texte-10p.pdf"], dir + "a-verifier.pdf", { size: { kind: "a4" }, margin: 0 });
    const first = await open("a-verifier.pdf");
    await engine.certSign(first.id, { page: 0, field: null, rect: [320, 60, 220, 70], source, reason: "Bon pour accord", location: "", lines: ["Signé par Jeanne Essai"] }, false, null, null);
    await actions.closeDoc(first.id);
    await waitFor(() => (actions.openDocs().some((d) => d.id === first.id) ? null : true), 4000);
    const doc = await open("a-verifier.pdf");
    r.banner = (await banner("unsure")).textContent;
    checks.banner = /Signé par Jeanne Essai.*identité du signataire n'est pas vérifiée/.test(String(r.banner));
    // Clic sur la signature dans la page : le panneau s'ouvre dessus.
    (await waitFor(() => visible<HTMLButtonElement>("[data-signed-field]")[0], 8000)).click();
    const one = (await card("unsure")).textContent ?? "";
    checks.card = one.includes("Signature intacte, signataire non vérifié") && one.includes("n'a pas été modifié depuis") && one.includes("Bon pour accord");
    checks.focus = !!(await waitFor(() => (document.activeElement?.matches("[data-signature]") ? true : null), 3000).catch(() => null));
    await sleep(900); // laisse le temps de capturer l'écran

    step = "faire confiance";
    await click("Faire confiance…");
    const ask = await waitFor(() => visible("[data-trust-dialog]")[0], 3000);
    checks.fingerprint = /([0-9A-F]{4} ){15}[0-9A-F]{4}/.test(ask.textContent ?? "");
    await sleep(700);
    await click("Faire confiance", "[role='dialog']");
    checks.trusted = !!(await card("ok")).textContent?.includes("Vous faites confiance à ce signataire") && !!(await banner("ok")).textContent;
    await sleep(500);

    step = "ajout permis";
    await engine.addNote(doc.id, 0, 60, 300, "Reçu", [255, 225, 77]);
    checks.saved = await actions.save(doc.id);
    const later = await waitFor(() => visible('[data-signature][data-level="ok"]').find((e) => e.textContent?.includes("des commentaires")), 8000);
    checks.allowed = /contenu signé est intact/.test(later.textContent ?? "");

    step = "version signée";
    await click("Voir la version signée");
    const old = await waitFor(() => actions.openDocs().find((d) => d.path.endsWith("a-verifier (version signée).pdf") && d.id === actions.activeId()), 8000);
    const [report] = await engine.signatures(old.id);
    checks.version = !!report?.current && report.verdict === "valid" && (await engine.signatures(doc.id))[0]?.end === report.end;
    await actions.closeDoc(old.id);
    await waitFor(() => (actions.activeId() === doc.id ? true : null), 4000).catch(() => actions.openPath(dir + "a-verifier.pdf"));

    step = "pages modifiées";
    await engine.pages(doc.id, { kind: "delete", pages: [9] });
    await actions.save(doc.id);
    await click("Enregistrer quand même", "[role='alertdialog']");
    r.changed = (await waitFor(() => visible('[data-signature][data-level="bad"]')[0], 10000)).textContent?.slice(0, 200);
    r.reports = (await engine.signatures(doc.id)).map((s) => `${s.verdict} ${s.breaking.join()}`);
    checks.broken = !!(await banner("bad"));
    await sleep(700);
    await actions.closeDoc(doc.id);

    step = "signature d'une autorité inconnue";
    const other = await open("signe-autorite.pdf");
    checks.issuer = /Dominique Essai/.test((await banner("unsure")).textContent ?? "");
    await click("Voir les signatures");
    checks.stamp = /selon Horodatage fictif/.test((await card("unsure")).textContent ?? "");
    await sleep(700);
    await actions.closeDoc(other.id);

    step = "document falsifié";
    const fake = await open("signe-falsifie.pdf");
    checks.fake = /n'est pas valide/.test((await banner("bad")).textContent ?? "");
    await click("Voir les signatures");
    checks.fakeCard = /Signature non valide.*Ne vous fiez pas/.test((await card("bad")).textContent ?? "");
    await sleep(700);
    await actions.closeDoc(fake.id);
    await engine.setPreference("trustedSigners", {});
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
  }
  r.checks = checks;
  r.ok = !r.error && Object.values(checks).every(Boolean) && Object.keys(checks).length === 13;
  return r;
}

/** Comparer deux versions : boîte, différences, défilement commun, filtres, clavier, fermeture. */
async function runPhase2Compare(actions: AppActions, path: string) {
  const r: Record<string, unknown> = {};
  const checks: Record<string, boolean> = {};
  const dir = dirOf(path);
  let step = "début";
  try {
    const visible = <E extends HTMLElement>(css: string, root: ParentNode = document) => Array.from(root.querySelectorAll<E>(css)).filter((e) => !e.closest("[hidden]"));
    const named = (label: string, root: ParentNode = document) =>
      waitFor(() => visible<HTMLButtonElement>("button", root).find((b) => (b.getAttribute("aria-label") ?? b.textContent?.trim()) === label && !b.disabled), 6000);
    const dialog = () => waitFor(() => document.querySelector<HTMLElement>("[data-compare-dialog]")?.closest<HTMLElement>('[role="dialog"]'), 4000);
    const choose = async (which: string, file: string) => {
      (await named(`Choisir… ${which}`, await dialog())).click();
      (await waitFor(() => Array.from(document.querySelectorAll<HTMLElement>('[role="menuitem"]')).find((m) => m.textContent?.trim() === file), 4000)).click();
      await waitFor(() => (document.querySelector('[role="menu"]') ? null : true), 3000);
    };
    const view = () => waitFor(() => visible("[data-comparison][data-compare-done]")[0], 20000);
    const rows = () => visible("[data-change]").map((e) => `${e.dataset.kind} ${e.querySelector("ins, p")?.textContent ?? ""}`.trim());

    step = "choisir les deux versions";
    const v1 = (await actions.openPath(dir + "16-contrat-v1.pdf"))!;
    const v2 = (await actions.openPath(dir + "17-contrat-v2.pdf"))!;
    await waitFor(() => (actions.activeId() === v2.id ? true : null));
    (await named("Comparer avec un autre fichier")).click();
    const slot = (w: string) => document.querySelector(`[data-compare-slot="${w}"]`)?.textContent ?? "";
    await dialog();
    checks.prefilled = slot("new").includes("17-contrat-v2.pdf") && slot("old").includes("Aucun fichier choisi");
    await choose("Ancienne version", "17-contrat-v2.pdf");
    checks.twin = !!(await waitFor(() => (document.body.textContent?.includes("Choisissez deux fichiers différents.") ? true : null), 2000).catch(() => null));
    await choose("Ancienne version", "16-contrat-v1.pdf");
    (await named("Inverser", await dialog())).click();
    checks.swap = !!(await waitFor(() => (slot("old").includes("17-contrat-v2") && slot("new").includes("16-contrat-v1") ? true : null), 2000).catch(() => null));
    (await named("Inverser", await dialog())).click();
    await waitFor(() => (slot("old").includes("16-contrat-v1") ? true : null), 2000);
    (await named("Comparer", await dialog())).click();

    step = "différences";
    const main = await view();
    r.changes = rows();
    const kinds = visible("[data-change]").map((e) => e.dataset.kind);
    checks.kinds = kinds.join() === "replaced,added,removed,moved,format,look,pageAdded";
    checks.texts = rows()[0] === "replaced 920" && rows()[1] === "added soigneusement" && /animaux/.test(rows()[2] ?? "");
    // Aucun des deux documents ouverts n'est touché.
    checks.untouched = actions.openDocs().filter((d) => d.id === v1.id || d.id === v2.id).every((d) => !d.dirty);
    await waitFor(() => (visible<HTMLImageElement>("[data-compare-page] img", main).filter((i) => i.complete && i.naturalWidth > 0).length > 4 ? true : null), 8000);
    checks.pages = visible("[data-compare-page]", main).length >= 2;
    await sleep(900); // laisse le temps de capturer l'écran

    step = "différence suivante";
    const count = () => visible("[data-compare-count]")[0]?.textContent ?? "";
    checks.count = count() === "7 différences";
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "F8", bubbles: true }));
    await waitFor(() => (count() === "Différence 1 sur 7" ? true : null), 2000);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "F8", shiftKey: true, bubbles: true }));
    await waitFor(() => (count() === "Différence 7 sur 7" ? true : null), 2000);
    const pane = (w: string) => visible(`[data-compare-pane="${w}"] > [tabindex]`, main)[0]!;
    // Page ajoutée : la nouvelle version y va ; un trait montre l'endroit dans l'ancienne.
    checks.next = !!(await waitFor(() => (pane("new").scrollTop > 800 && visible("[data-current]", main).length === 1 && visible("[data-compare-here]", main).length === 1 ? true : null), 3000).catch(() => null));
    await sleep(600);

    step = "défiler ensemble";
    pane("new").scrollTop = 0;
    checks.top = !!(await waitFor(() => (pane("old").scrollTop < 2 ? true : null), 2000).catch(() => null));
    await sleep(100);
    pane("old").scrollTop = 1e6;
    checks.bottom = !!(await waitFor(() => (pane("new").scrollTop > 1000 && Math.abs(pane("new").scrollTop - (pane("new").scrollHeight - pane("new").clientHeight)) < 3 ? true : null), 2000).catch(() => null));

    step = "filtrer";
    const box = visible<HTMLInputElement>('input[type="checkbox"]', main).find((i) => i.closest("label")?.textContent?.startsWith("Texte (5)"));
    box!.click();
    checks.filter = !!(await waitFor(() => (visible("[data-change]").map((e) => e.dataset.kind).join() === "format,look" ? true : null), 2000).catch(() => null));

    step = "fermer, puis comparer deux fois le même contenu";
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "w", ctrlKey: true, bubbles: true }));
    checks.closed = !!(await waitFor(() => (document.querySelector("[data-comparison]") ? null : true), 3000).catch(() => null)) && actions.openDocs().some((d) => d.id === v1.id);
    (await named("Comparer deux fichiers…")).click();
    await dialog();
    checks.empty = slot("old").includes("Aucun fichier") && slot("new").includes("Aucun fichier");
    const copy = dir + "contrat-copie.pdf";
    await actions.save(v1.id, copy);
    await choose("Ancienne version", "contrat-copie.pdf");
    await actions.openPath(dir + "16-contrat-v1.pdf");
    await choose("Nouvelle version", "16-contrat-v1.pdf");
    (await named("Comparer", await dialog())).click();
    await view();
    checks.identical = !!(await waitFor(() => (/Aucune différence : le texte/.test(document.body.textContent ?? "") ? true : null), 4000).catch(() => null));
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "F4", ctrlKey: true, bubbles: true }));
    await waitFor(() => (document.querySelector("[data-comparison]") ? null : true), 3000);
  } catch (e) {
    r.error = `${step} : ${String(e)}`;
    checks.noError = false;
  }
  r.checks = checks;
  r.ok = Object.values(checks).every(Boolean) && Object.keys(checks).length >= 15;
  return r;
}
