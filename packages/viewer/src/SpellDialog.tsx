/** Phase 2, « Vérifier l'orthographe » (F7) : commentaires et champs de formulaire du document, avec le
 *  correcteur de Windows. Les corrections sont écrites dans le document à la fin, ou à la fermeture. */
import { Button, ChoiceList, Dialog, Select, Spinner, t, TextField } from "@pdfreader/ui";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { EngineClient, Mistake } from "./engine";
import { around, correct, correctAll, languageName, type Pass, skip, usefulLanguages, wordOf } from "./spelling";

/** Texte du document à vérifier. */
export interface SpellItem {
  text: string;
  /** Où il se trouve : « Note, page 3 ». */
  place: string;
  write: (text: string) => Promise<boolean>;
}

type Phase = "reading" | "checking" | "done" | "writing" | "none" | "failed";

export function SpellDialog({ engine, read, onClose }: { engine: EngineClient; read: (alive: () => boolean) => Promise<SpellItem[]>; onClose: (written: number, failed: number) => void }) {
  const [languages, setLanguages] = useState<string[]>([]);
  const [language, setLanguage] = useState<string | null>(null);
  const [items, setItems] = useState<SpellItem[]>([]);
  const [pass, setPass] = useState<Pass>({ texts: [], left: [], fixed: 0 });
  const [phase, setPhase] = useState<Phase>("reading");
  /** Corrections proposées, et la faute à laquelle elles répondent : jamais appliquées à une autre. */
  const [ideas, setIdeas] = useState<{ of: Mistake; list: string[] } | null>(null);
  const [by, setBy] = useState("");
  /** Mots laissés partout : ils le restent si la langue change. */
  const spared = useRef(new Set<string>());
  const root = useRef<HTMLDivElement>(null);

  const check = useCallback(
    async (texts: string[], lang: string, fixed: number) => {
      setPhase("reading");
      try {
        const all = await engine.spellCheck(lang, texts);
        const p = { texts, left: all, fixed };
        setPass({ ...p, left: all.filter((m) => m.repeated || !spared.current.has(wordOf(p, m))) });
        setPhase("checking");
      } catch {
        setPhase("failed");
      }
    },
    [engine],
  );

  // Une seule fois, à l'ouverture.
  useEffect(() => {
    let left = false;
    (async () => {
      const [known, found, prefs] = await Promise.all([engine.spellLanguages().catch(() => [] as string[]), read(() => !left), engine.preferences().catch(() => ({}) as Record<string, unknown>)]);
      if (left) return;
      const useful = usefulLanguages(known);
      const first = useful.find((l) => l === prefs.spellLanguage) ?? useful[0];
      setLanguages(useful);
      setItems(found);
      if (!first) return setPhase("none");
      setLanguage(first);
      await check(found.map((x) => x.text), first, 0);
    })().catch(() => !left && setPhase("failed"));
    return () => {
      left = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const now: Mistake | undefined = phase === "checking" ? pass.left[0] : undefined;
  const word = now ? wordOf(pass, now) : "";
  const [before, , after] = useMemo(() => (now ? around(pass, now) : ["", "", ""]), [now, pass]);

  // Corrections proposées pour la faute montrée.
  useEffect(() => {
    if (!now || !language) return;
    let left = false;
    setBy(now.repeated ? "" : (now.replacement ?? word));
    if (now.repeated) return setIdeas({ of: now, list: [] });
    engine
      .spellSuggest(language, word)
      .catch(() => [] as string[])
      .then((list) => {
        if (left) return;
        const all = now.replacement ? [...new Set([now.replacement, ...list])] : list;
        setIdeas({ of: now, list: all });
        if (all[0]) setBy(all[0]);
      });
    return () => {
      left = true;
    };
  }, [engine, language, now, word]);

  /** Écrit les textes corrigés dans le document. */
  const written = useRef<[number, number] | null>(null);
  const write = useCallback(async () => {
    if (written.current) return written.current;
    setPhase("writing");
    let [good, bad] = [0, 0];
    for (const [i, item] of items.entries()) {
      const text = pass.texts[i];
      if (text === undefined || text === item.text) continue;
      if (await item.write(text)) good++;
      else bad++;
    }
    written.current = [good, bad];
    return written.current;
  }, [items, pass.texts]);

  // Plus rien à voir : les corrections sont écrites, puis le bilan s'affiche.
  const finished = phase === "checking" && pass.left.length === 0;
  useEffect(() => {
    if (finished) void write().then(() => setPhase("done"));
  }, [finished, write]);

  // Le clavier va sur la correction suivante, puis sur « Fermer ».
  useEffect(() => {
    if (now) root.current?.querySelector<HTMLElement>(now.repeated ? "[data-fix] button" : "input[type=text]")?.focus();
    else if (phase === "done") Array.from(root.current?.closest('[role="dialog"]')?.querySelectorAll<HTMLElement>("button") ?? []).at(-1)?.focus();
  }, [now, phase]);

  const close = async () => {
    if (phase === "writing") return;
    onClose(...(await write()));
  };
  const list = ideas && ideas.of === now ? ideas.list : null;
  const locked = !now || (!now.repeated && !list);
  const many = !!now && !now.repeated && pass.left.filter((m) => !m.repeated && wordOf(pass, m) === word).length > 1;

  return (
    <Dialog
      title={t("Vérifier l'orthographe")}
      isOpen
      isDismissable={phase !== "writing"}
      onOpenChange={(o) => !o && void close()}
      footer={(shut) => (
        <Button variant={phase === "checking" ? "secondary" : "primary"} onPress={shut} isDisabled={phase === "writing"}>
          {phase === "checking" && pass.fixed > 0 ? t("Arrêter et garder les corrections") : t("Fermer")}
        </Button>
      )}
    >
      <div className="flex flex-col gap-4 text-base" data-spelling={phase} ref={root}>
        {phase === "none" && <p>{t("Windows n'a aucun dictionnaire sur cet ordinateur. Ajoutez une langue dans les Paramètres de Windows (Heure et langue, puis Langue et région), avec la saisie de base.")}</p>}
        {phase === "failed" && <p role="alert">{t("Le correcteur de Windows n'a pas répondu. Fermez cette fenêtre et réessayez.")}</p>}
        {languages.length > 0 && phase !== "done" && phase !== "writing" && (
          <Select
            label={t("Langue des textes")}
            options={languages.map((l) => ({ id: l, label: languageName(l) }))}
            selectedKey={language}
            onSelectionChange={(k) => {
              const lang = String(k);
              if (lang === language) return;
              setLanguage(lang);
              void engine.setPreference("spellLanguage", lang).catch(() => undefined);
              void check(pass.texts, lang, pass.fixed);
            }}
            isDisabled={phase === "reading"}
            className="w-72"
          />
        )}
        {phase === "reading" && <Spinner label={t("Lecture des commentaires et des formulaires…")} />}
        {phase === "writing" && <Spinner label={t("Écriture des corrections…")} />}
        {now && (
          <>
            <div className="flex flex-col gap-1">
              <p className="flex justify-between gap-3 text-sm text-muted" role="status">
                <span className="min-w-0 truncate">{items[now.text]?.place}</span>
                <span className="shrink-0">{pass.left.length === 1 ? t("Dernier mot à voir") : t("{count} mots à voir", { count: pass.left.length })}</span>
              </p>
              <p className="max-h-28 min-h-16 overflow-auto rounded-md border border-border bg-bg p-3 break-words whitespace-pre-wrap" data-context>
                {before}
                <mark className="rounded-xs bg-danger-bg font-semibold text-danger">{word}</mark>
                {after}
              </p>
            </div>
            {now.repeated ? (
              <p>{t("Le mot « {word} » est écrit deux fois de suite.", { word })}</p>
            ) : (
              <div className="flex flex-col gap-2">
                <TextField label={t("Remplacer par")} value={by} onChange={setBy} onKeyDown={(e) => e.key === "Enter" && !locked && by.trim() && by !== word && setPass(correct(pass, now, by))} />
                {list && list.length === 0 ? (
                  <p className="h-36 rounded-md border border-border p-3 text-sm text-muted">{t("Aucune proposition : écrivez la correction vous-même.")}</p>
                ) : (
                  <ChoiceList label={t("Corrections proposées")} options={list ?? []} selected={by} onSelect={setBy} className="h-36" />
                )}
              </div>
            )}
            <div className="flex flex-wrap gap-2" data-fix>
              <Button variant="primary" isDisabled={locked || (!now.repeated && (!by.trim() || by === word))} onPress={() => setPass(correct(pass, now, now.repeated ? "" : by))}>
                {now.repeated ? t("Retirer la répétition") : t("Remplacer")}
              </Button>
              {many && (
                <Button isDisabled={locked || !by.trim() || by === word} onPress={() => setPass(correctAll(pass, now, by))}>
                  {t("Remplacer partout")}
                </Button>
              )}
              <Button onPress={() => setPass(skip(pass, now, false))}>{t("Ignorer")}</Button>
              {!now.repeated && (
                <>
                  {many && (
                    <Button
                      onPress={() => {
                        spared.current.add(word);
                        setPass(skip(pass, now, true));
                      }}
                    >
                      {t("Ignorer partout")}
                    </Button>
                  )}
                  <Button
                    onPress={() => {
                      spared.current.add(word);
                      if (language) void engine.spellLearn(language, word).catch(() => undefined);
                      setPass(skip(pass, now, true));
                    }}
                  >
                    {t("Ajouter au dictionnaire")}
                  </Button>
                </>
              )}
            </div>
            <p className="text-sm text-muted">{t("Le dictionnaire est celui de Windows : un mot ajouté y reste, pour vos autres logiciels aussi.")}</p>
          </>
        )}
        {phase === "done" && (
          <p role="status">
            {items.length === 0
              ? t("Ce document n'a ni commentaire écrit, ni champ de formulaire rempli que vous puissiez corriger.")
              : pass.fixed === 0
                ? t("Vérification terminée : rien n'a été changé.")
                : pass.fixed === 1
                  ? t("Vérification terminée : 1 correction.")
                  : t("Vérification terminée : {count} corrections.", { count: pass.fixed })}
          </p>
        )}
      </div>
    </Dialog>
  );
}
