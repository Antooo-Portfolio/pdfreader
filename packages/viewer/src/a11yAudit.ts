/** Contrôle d'accessibilité pendant le scénario de test : tout ce qui s'affiche est relu, écran après écran, avec les règles
 *  qu'un lecteur d'écran ou une vue faible rendent sensibles. Ne remplace pas une écoute réelle. */

const CONTROL =
  'button, a[href], input:not([type="hidden"]), select, textarea, [role="button"], [role="checkbox"], [role="radio"], [role="switch"], [role="combobox"], [role="slider"], [role="tab"], [role="menuitem"], [role="menuitemradio"], [role="menuitemcheckbox"], [role="option"], [role="spinbutton"], [role="textbox"], [role="searchbox"], [role="treeitem"], [role="link"]';
/** Zones et groupes qu'il faut nommer pour s'y retrouver. */
const GROUP = '[role="dialog"], [role="alertdialog"], [role="toolbar"], [role="tablist"], [role="menu"], [role="listbox"], [role="grid"], [role="tree"], [role="radiogroup"], [role="region"], main, nav, aside';

const byId = (ids: string | null) => (ids ?? "").split(/\s+/).filter(Boolean).map((id) => document.getElementById(id));

function text(el: Element): string {
  let out = "";
  for (const n of el.childNodes) {
    if (n.nodeType === Node.TEXT_NODE) out += n.textContent;
    else if (n instanceof Element && n.getAttribute("aria-hidden") !== "true") out += n.getAttribute("aria-label") ?? (n instanceof HTMLImageElement ? n.alt : n instanceof SVGElement ? (n.querySelector("title")?.textContent ?? "") : text(n));
  }
  return out.trim();
}

/** Nom lu par un lecteur d'écran (calcul simplifié). */
function nameOf(el: Element): string {
  const linked = byId(el.getAttribute("aria-labelledby")).map((e) => (e ? (e.getAttribute("aria-label") ?? text(e)) : "")).join(" ").trim();
  if (linked) return linked;
  const own = el.getAttribute("aria-label")?.trim();
  if (own) return own;
  if (el instanceof HTMLInputElement || el instanceof HTMLSelectElement || el instanceof HTMLTextAreaElement) {
    const l = Array.from(el.labels ?? []).map(text).join(" ").trim();
    return l || el.title.trim();
  }
  return text(el) || el.getAttribute("title")?.trim() || "";
}

function where(el: Element): string {
  if (el instanceof SVGElement) return `icône de ${where(el.closest(CONTROL + ", label") ?? el.parentElement!)}`;
  const at = el.closest("[data-create-pdf], [role=dialog], [role=toolbar], aside, main");
  const attrs = Array.from(el.attributes).filter((a) => a.name.startsWith("data-") && !/^data-(rac|hovered|focus|pressed|react)/.test(a.name)).map((a) => a.name).slice(0, 2).join(" ");
  return `${el.tagName.toLowerCase()}${el.getAttribute("role") ? `[${el.getAttribute("role")}]` : ""} ${attrs} « ${text(el).slice(0, 40)} » dans « ${at ? nameOf(at).slice(0, 40) : "?"} »`;
}

/* ------------------------------------------------------------------ contraste du texte */

const pen = document.createElement("canvas").getContext("2d", { willReadFrequently: true })!;
const seen = new Map<string, [number, number, number, number]>();
function rgba(css: string): [number, number, number, number] {
  let c = seen.get(css);
  if (!c) {
    pen.canvas.width = pen.canvas.height = 1;
    pen.fillStyle = css;
    pen.fillRect(0, 0, 1, 1);
    const d = pen.getImageData(0, 0, 1, 1).data;
    c = [d[0]!, d[1]!, d[2]!, d[3]! / 255];
    seen.set(css, c);
  }
  return c;
}
const light = (c: number[]) => {
  const [r, g, b] = c.slice(0, 3).map((v) => (v / 255 <= 0.04045 ? v / 255 / 12.92 : ((v / 255 + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
};
const over = (top: number[], below: number[]) => [0, 1, 2].map((i) => top[i]! * top[3]! + below[i]! * (1 - top[3]!));

/** Rapport de contraste d'un texte avec ce qu'il y a derrière ; `null` si une image s'y trouve. */
function contrast(el: Element): number | null {
  const layers: number[][] = [];
  let base = [255, 255, 255];
  for (let e: Element | null = el; e; e = e.parentElement) {
    const s = getComputedStyle(e);
    if (s.backgroundImage !== "none") return null;
    const c = rgba(s.backgroundColor);
    if (c[3] >= 0.99) {
      base = c.slice(0, 3);
      break;
    }
    // Posé par-dessus autre chose, sans fond à lui : on ne sait pas ce qu'il recouvre.
    if (s.position === "absolute") return null;
    if (c[3] > 0) layers.push(c);
  }
  for (const l of layers.reverse()) base = over(l, base);
  const ink = over(rgba(getComputedStyle(el).color), base);
  const [a, b] = [light(ink), light(base)];
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}

/** Estompé, ou en train de changer d'aspect. */
function dimmed(el: Element) {
  if (moving.some((m) => m.contains(el))) return true;
  for (let e: Element | null = el; e; e = e.parentElement) if (Number(getComputedStyle(e).opacity) < 1) return true;
  return false;
}

let moving: Element[] = [];

/* ------------------------------------------------------------------ relevé */

export function audit(found: Map<string, string>) {
  const note = (rule: string, el: Element) => {
    const w = where(el);
    const key = `${rule} : ${w}`;
    if (!found.has(key)) found.set(key, w);
  };
  moving = document.getAnimations().flatMap((a) => (a.effect instanceof KeyframeEffect && a.effect.target ? [a.effect.target] : []));
  const shown = (el: Element) => el.checkVisibility({ visibilityProperty: true }) && !el.closest('[inert], [hidden], [aria-hidden="true"]');
  for (const el of document.querySelectorAll(CONTROL)) if (shown(el) && !nameOf(el)) note("sans nom", el);
  for (const el of document.querySelectorAll(GROUP)) if (shown(el) && !nameOf(el)) note("zone sans nom", el);
  for (const el of document.querySelectorAll("img")) if (shown(el) && !el.hasAttribute("alt")) note("image sans texte", el);
  for (const el of document.querySelectorAll('[aria-hidden="true"]')) {
    const f = Array.from(el.querySelectorAll<HTMLElement>("button, a[href], input, select, textarea, [tabindex]")).find((x) => x.tabIndex >= 0 && x.checkVisibility() && !x.closest("[inert]"));
    if (f && !document.querySelector('[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]')) note("atteint au clavier mais caché aux lecteurs d'écran", f);
  }
  for (const attr of ["aria-labelledby", "aria-describedby", "aria-controls", "aria-activedescendant"])
    for (const el of document.querySelectorAll(`[${attr}]`)) if (el.getAttribute(attr) && shown(el) && attr !== "aria-controls" && byId(el.getAttribute(attr)).every((e) => !e)) note(`${attr} ne mène à rien`, el);
  for (const el of document.querySelectorAll("[tabindex]")) if (Number(el.getAttribute("tabindex")) > 0) note("ordre du clavier forcé", el);
  // Icône d'une commande ou marque d'une case, confondue avec son fond : 3 au moins.
  for (const el of document.querySelectorAll("svg")) {
    if (!shown(el.parentElement!) || !el.closest(CONTROL + ", label") || el.closest('[disabled], [data-disabled], [aria-disabled="true"], .pdf-page, [data-reading]') || dimmed(el)) continue;
    const c = contrast(el);
    if (c !== null && c < 2.95) note(`icône ${c.toFixed(1)}`, el);
  }
  // Texte trop pâle : 4,5 (3 pour un grand texte), hors commandes inactives et contenu du document.
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  const checked = new Set<Element>();
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    const el = n.parentElement;
    if (!el || checked.has(el) || !n.textContent?.trim()) continue;
    checked.add(el);
    if (!shown(el) || el.closest('[disabled], [data-disabled], [aria-disabled="true"], .pdf-page, [data-reading], [data-cert-preview], option, .sr-only')) continue;
    if (dimmed(el)) continue;
    const s = getComputedStyle(el);
    const size = parseFloat(s.fontSize);
    const need = size >= 24 || (size >= 18.6 && Number(s.fontWeight) >= 700) ? 3 : 4.5;
    const c = contrast(el);
    if (c !== null && c < need - 0.05) note(`contraste ${c.toFixed(1)}`, el);
  }
}

/** Relit l'écran chaque fois qu'il se stabilise. */
export function watchAccessibility() {
  const found = new Map<string, string>();
  let last = 0;
  let screens = 0;
  let timer = 0;
  let longest = 0;
  const run = () => {
    timer = 0;
    const t = performance.now();
    last = t;
    screens++;
    audit(found);
    longest = Math.max(longest, performance.now() - t);
  };
  const plan = () => {
    // Au plus une fois par 400 ms, pour ne pas ralentir le scénario.
    if (!timer) timer = window.setTimeout(run, Math.max(150, 400 - (performance.now() - last)));
  };
  const obs = new MutationObserver(plan);
  obs.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ["aria-label", "role", "hidden", "data-selected", "class"] });
  return () => {
    obs.disconnect();
    window.clearTimeout(timer);
    return { screens, longest: Math.round(longest), highContrast: matchMedia("(forced-colors: active)").matches, issues: [...found.keys()] };
  };
}
