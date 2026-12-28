/** Phase 2, « Commentaires non lus » : ceux des autres que l'on n'a pas encore ouverts. L'état reste sur
 *  l'ordinateur ; il suit le commentaire, pas le fichier : un document renvoyé avec de nouvelles remarques
 *  ne montre que celles-ci comme non lues. */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { parsePdfDate } from "./annot";
import type { Annot, EngineClient } from "./engine";

const PREF = "formerAuthors";
const place = (a: Annot) => `${a.page}:${a.id}`;
/** Ce qui fait qu'un commentaire est « le même », texte compris : modifié par un autre, il redevient non lu. */
const describe = (a: Annot) => {
  let d = described.get(a);
  if (d === undefined) {
    d = JSON.stringify([a.id.startsWith("#") ? a.rect.map(Math.round) : a.id, a.author, a.created, a.kind, a.contents]);
    described.set(a, d);
  }
  return d;
};
const described = new WeakMap<Annot, string>();

export interface Unread {
  has: (a: Annot) => boolean;
  /** Marque comme lus, ou remet en « non lu ». */
  mark: (list: Annot[], read: boolean) => void;
}

export function useUnread(engine: EngineClient, annots: Map<number, Annot[]>, author: string, generation: number): Unread {
  const [read, setRead] = useState<Map<string, boolean | null>>(new Map());
  const [since, setSince] = useState(0);
  const [names, setNames] = useState<string[]>([]);
  const asked = useRef(new Set<string>());
  // Dernière description de chaque commentaire : modifié ici, il reste lu.
  const last = useRef({ generation, keys: new Map<string, string>() });
  const readRef = useRef(read);
  readRef.current = read;

  // Noms d'auteur employés avant : leurs commentaires sont aussi les siens.
  const before = useRef("");
  useEffect(() => {
    void engine.preferences().then(
      (p) => Array.isArray(p[PREF]) && setNames((n) => [...new Set([...n, ...(p[PREF] as unknown[]).filter((x): x is string => typeof x === "string")])]),
      () => undefined,
    );
  }, [engine]);
  useEffect(() => {
    const old = before.current;
    before.current = author;
    if (!old || !author || old === author) return;
    setNames((n) => {
      const next = [...new Set([...n, old])].slice(-20);
      void engine.setPreference(PREF, next).catch(() => undefined);
      return next;
    });
  }, [engine, author]);

  const put = useCallback(
    (keys: string[], value: boolean) => {
      if (!keys.length) return;
      setRead((m) => {
        const next = new Map(m);
        for (const k of keys) next.set(k, value);
        return next;
      });
      void engine.setCommentsRead(keys, value).catch(() => undefined);
    },
    [engine],
  );

  useEffect(() => {
    if (last.current.generation !== generation) last.current = { generation, keys: new Map() };
    const known = last.current.keys;
    const fresh: string[] = [];
    const edited: string[] = [];
    for (const a of [...annots.values()].flat()) {
      if (a.reaction) continue;
      const key = describe(a);
      const old = known.get(place(a));
      known.set(place(a), key);
      if (old && old !== key && readRef.current.get(old)) edited.push(key);
      if (!asked.current.has(key)) {
        asked.current.add(key);
        fresh.push(key);
      }
    }
    put(edited, true);
    if (!fresh.length) return;
    engine.commentsRead(fresh).then(
      (r) => {
        setSince(r.since);
        // Un état choisi entre-temps l'emporte.
        setRead((m) => new Map([...fresh.map((k, i) => [k, r.read[i] ?? null] as const), ...m]));
      },
      () => undefined,
    );
  }, [engine, annots, generation, put]);

  const mine = useMemo(() => new Set([author, ...names]), [author, names]);
  const has = useCallback(
    (a: Annot) => {
      if (a.reaction) return false;
      const state = read.get(describe(a));
      if (state !== null) return state === false;
      // Cocher ou colorer un ancien commentaire change sa date de modification, pas sa création.
      const at = parsePdfDate(a.created ?? a.modified)?.getTime();
      return !mine.has(a.author) && (at === undefined || at >= since);
    },
    [read, mine, since],
  );
  const mark = useCallback(
    (list: Annot[], value: boolean) => {
      const useful = (a: Annot) => {
        const state = readRef.current.get(describe(a));
        return !a.reaction && state !== value && (!value || !mine.has(a.author) || state === false);
      };
      put(list.filter(useful).map(describe), value);
    },
    [put, mine],
  );
  return useMemo(() => ({ has, mark }), [has, mark]);
}
