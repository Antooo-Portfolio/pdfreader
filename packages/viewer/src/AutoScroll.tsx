/** Défilement automatique : le document avance seul, à la vitesse choisie, dans un sens ou dans
 *  l'autre. La molette et les flèches de page restent utilisables : le défilement repart de là. */
import { IconButton, t } from "@pdfreader/ui";
import { ArrowDown, ArrowUp, ChevronsDown, Minus, Pause, Play, Plus, Square } from "lucide-react";
import { type RefObject, useCallback, useEffect, useRef, useState } from "react";
import type { EngineClient } from "./engine";

/** Pixels par seconde de chaque vitesse, de 1 à 9. */
const SPEEDS = [8, 15, 25, 40, 60, 90, 140, 220, 350];
const USUAL = 4;
/** Page par page : durée d'attente en bas d'une page, au moins (ms). */
const SHORTEST_STAY = 1500;

export interface AutoScrollState {
  speed: number;
  up: boolean;
  paused: boolean;
}

export interface AutoScroll {
  state: AutoScrollState | null;
  toggle: () => void;
  stop: () => void;
  /** Touche du clavier ; vrai si elle a servi. `inDoc` : le curseur est dans le document. */
  onKey: (key: string, inDoc: boolean) => boolean;
  change: (c: Partial<AutoScrollState>) => void;
}

interface Pages {
  continuous: boolean;
  /** Page par page : passe à la suivante ou à la précédente ; faux s'il n'y en a plus. */
  step: (dir: 1 | -1) => boolean;
  /** Une boîte ou un autre écran cache le document : le défilement attend. */
  hidden: () => boolean;
}

export function useAutoScroll(engine: EngineClient, scroller: RefObject<HTMLElement | null>, isActive: boolean, pages: Pages): AutoScroll {
  const [state, setState] = useState<AutoScrollState | null>(null);
  const now = useRef(state);
  now.current = state;
  const doc = useRef(pages);
  doc.current = pages;

  const stop = useCallback(() => setState(null), []);
  const change = useCallback(
    (c: Partial<AutoScrollState>) => {
      const cur = now.current;
      if (!cur) return;
      const next = { ...cur, ...c, speed: Math.min(SPEEDS.length, Math.max(1, c.speed ?? cur.speed)) };
      now.current = next;
      setState(next);
      if (next.speed !== cur.speed) void engine.setPreference("autoScrollSpeed", next.speed).catch(() => undefined);
    },
    [engine],
  );
  const toggle = useCallback(() => {
    if (now.current) return stop();
    const start = (speed: unknown) => {
      if (!now.current) setState({ speed: typeof speed === "number" && SPEEDS[speed - 1] ? speed : USUAL, up: false, paused: false });
    };
    engine.preferences().then(
      (p) => start(p.autoScrollSpeed),
      () => start(null),
    );
  }, [engine, stop]);

  // Un autre onglet passe devant : on ne fait pas défiler ce qu'on ne voit pas.
  useEffect(() => {
    if (!isActive) stop();
  }, [isActive, stop]);

  const running = !!state && !state.paused;
  useEffect(() => {
    const el = scroller.current;
    if (!running || !el) return;
    let frame = 0;
    let last = performance.now();
    let at = el.scrollTop;
    let set = at;
    /** Temps passé en bout de page, page par page. */
    let stayed = 0;
    // Bouton de la souris enfoncé sur la page (sélection de texte, dessin) : la page ne bouge pas dessous.
    let held = false;
    const press = (e: PointerEvent) => (held = e.target !== el);
    const release = (e: Event) => {
      if (e.type !== "pointermove" || (e as PointerEvent).buttons === 0) held = false;
    };
    const tick = (time: number) => {
      frame = requestAnimationFrame(tick);
      const cur = now.current;
      // Après une longue interruption, on reprend où l'on en était, sans saut.
      const dt = Math.min(100, time - last);
      last = time;
      if (!cur || held || doc.current.hidden() || el.clientHeight === 0) return;
      // Molette, touche, lien, zoom : on repart de là où l'on est.
      if (Math.abs(el.scrollTop - set) > 1.5) at = el.scrollTop;
      const speed = SPEEDS[cur.speed - 1] ?? 0;
      const end = el.scrollHeight - el.clientHeight;
      const there = cur.up ? at <= 0.5 : at >= end - 1;
      if (!there) {
        stayed = 0;
        at = Math.min(end, Math.max(0, at + ((cur.up ? -1 : 1) * speed * dt) / 1000));
        el.scrollTop = at;
        set = el.scrollTop;
        return;
      }
      if (doc.current.continuous) return stop();
      // Page par page : le temps de lire l'écran, puis la suite.
      stayed += dt;
      if (stayed < Math.max(SHORTEST_STAY, (el.clientHeight / speed) * 1000)) return;
      stayed = 0;
      if (!doc.current.step(cur.up ? -1 : 1)) stop();
    };
    frame = requestAnimationFrame(tick);
    el.addEventListener("pointerdown", press);
    const ends = ["pointerup", "pointercancel", "pointermove", "blur"];
    for (const n of ends) window.addEventListener(n, release);
    // L'écran ne doit pas s'éteindre pendant la lecture.
    let lock: WakeLockSentinel | null = null;
    let over = false;
    navigator.wakeLock?.request("screen").then(
      (l) => (over ? void l.release() : (lock = l)),
      () => undefined,
    );
    return () => {
      over = true;
      void lock?.release().catch(() => undefined);
      cancelAnimationFrame(frame);
      el.removeEventListener("pointerdown", press);
      for (const n of ends) window.removeEventListener(n, release);
    };
  }, [running, scroller, stop]);

  const onKey = useCallback(
    (key: string, inDoc: boolean) => {
      const cur = now.current;
      if (!cur) return false;
      if (key === "Escape") stop();
      else if (key === "ArrowDown") change({ speed: cur.speed + 1 });
      else if (key === "ArrowUp") change({ speed: cur.speed - 1 });
      else if (/^[1-9]$/.test(key)) change({ speed: Number(key) });
      else if (key === "-") change({ up: !cur.up });
      else if (key === " " && inDoc) change({ paused: !cur.paused });
      else return false;
      return true;
    },
    [change, stop],
  );
  return { state, toggle, stop, onKey, change };
}

/** `place` : où poser la barre sans gêner la lecture ni les autres barres. */
export function AutoScrollBar({ auto, place }: { auto: AutoScroll; place: string }) {
  const { state, change, stop } = auto;
  if (!state) return null;
  return (
    <div
      role="group"
      aria-label={t("Défilement automatique")}
      data-autoscroll
      className={`absolute ${place} left-1/2 z-(--z-toolbar) flex -translate-x-1/2 items-center gap-1 rounded-lg border border-border bg-bg/95 py-1 pr-1 pl-3 shadow-lg`}
    >
      <ChevronsDown size={16} aria-hidden className={state.up ? "rotate-180 text-accent-text" : "text-accent-text"} />
      <IconButton label={t("Moins vite")} shortcut="↑" size="sm" icon={<Minus size={16} />} onPress={() => change({ speed: state.speed - 1 })} isDisabled={state.speed === 1} />
      <span role="status" className="min-w-16 text-center text-sm tabular-nums">
        {state.paused ? t("En pause") : t("Vitesse {speed}", { speed: state.speed })}
      </span>
      <IconButton label={t("Plus vite")} shortcut="↓" size="sm" icon={<Plus size={16} />} onPress={() => change({ speed: state.speed + 1 })} isDisabled={state.speed === SPEEDS.length} />
      <IconButton label={state.up ? t("Défiler vers le bas") : t("Défiler vers le haut")} shortcut="-" size="sm" icon={state.up ? <ArrowDown size={16} /> : <ArrowUp size={16} />} onPress={() => change({ up: !state.up })} />
      <IconButton label={state.paused ? t("Reprendre") : t("Pause")} size="sm" icon={state.paused ? <Play size={16} /> : <Pause size={16} />} onPress={() => change({ paused: !state.paused })} />
      <IconButton label={t("Arrêter le défilement")} shortcut="Ctrl+Maj+H" size="sm" icon={<Square size={16} />} onPress={stop} />
    </div>
  );
}
