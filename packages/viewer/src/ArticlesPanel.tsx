/** Articles (fils de lecture) : suivre un texte de cadre en cadre, comme les colonnes d'un journal, et en créer. */
import { Button, EmptyState, IconButton, PanelHeader, Spinner, t, TextField, useToast } from "@pdfreader/ui";
import { ArrowLeft, ArrowRight, BookOpen, Newspaper, Pencil, Plus, Trash2, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import type { Article, DocInfo, EngineClient } from "./engine";

/** Article en cours de tracé. `from` nul : nouvel article. */
export type ArticleDraft = Article;

export interface ArticlesState {
  list: Article[] | null;
  failed: boolean;
  busy: boolean;
  save: (list: Article[], message: string) => Promise<boolean>;
}

/** `wanted` : la liste sert (panneau ouvert). Elle est relue quand le document change. */
export function useArticles(engine: EngineClient, info: DocInfo, wanted: boolean, onSaved: (info: DocInfo, canUndo: boolean, canRedo: boolean, message: string) => void): ArticlesState {
  const toast = useToast();
  const [read, setRead] = useState<{ generation: number; list: Article[] | null } | null>(null);
  const [busy, setBusy] = useState(false);
  const { id, generation } = info;
  useEffect(() => {
    if (!wanted || read?.generation === generation) return;
    let alive = true;
    engine
      .articles(id, null)
      .then((r) => alive && setRead({ generation, list: r.articles }))
      .catch(() => alive && setRead({ generation, list: null }));
    return () => {
      alive = false;
    };
  }, [engine, id, generation, wanted, read]);
  const saved = useRef(onSaved);
  saved.current = onSaved;
  const save = useCallback(
    async (list: Article[], message: string) => {
      setBusy(true);
      try {
        const r = await engine.articles(id, list);
        if (r.info) {
          setRead({ generation: r.info.generation, list: r.articles });
          saved.current(r.info, r.canUndo, r.canRedo, message);
        }
        return true;
      } catch (e) {
        const m = String(e);
        toast({
          tone: "error",
          message: m.includes("encrypted")
            ? t("Ce document est protégé par un mot de passe : retirez d'abord la protection (Protéger), modifiez les articles, puis protégez-le de nouveau.")
            : m.includes("modify_forbidden")
              ? t("L'auteur de ce document interdit d'en modifier le contenu.")
              : t("Les articles n'ont pas pu être enregistrés."),
        });
        return false;
      } finally {
        setBusy(false);
      }
    },
    [engine, id, toast],
  );
  return { list: read?.list ?? null, failed: !!read && !read.list, busy, save };
}

export function ArticlesPanel({
  state,
  canEdit,
  draft,
  drawing,
  onDraft,
  onDraw,
  onRead,
  onClose,
}: {
  state: ArticlesState;
  canEdit: boolean;
  draft: ArticleDraft | null;
  /** Le tracé des cadres est actif (un autre outil peut avoir pris la main). */
  drawing: boolean;
  onDraft: (d: ArticleDraft | null) => void;
  onDraw: () => void;
  onRead: (index: number) => void;
  onClose: () => void;
}) {
  const { list, failed, busy, save } = state;
  const start = () => onDraft({ from: null, title: t("Article {n}", { n: (list?.length ?? 0) + 1 }), author: "", subject: "", beads: [] });
  const finish = async () => {
    if (!draft || !list) return;
    const next = draft.from === null ? [...list, draft] : list.map((a) => (a.from === draft.from ? draft : a));
    if (await save(next, draft.from === null ? t("Article créé.") : t("Article modifié."))) onDraft(null);
  };
  const add = canEdit && list && !draft && (
    <Button size="sm" icon={<Plus size={14} />} onPress={start} isDisabled={busy} className="mt-3 self-start">
      {t("Nouvel article")}
    </Button>
  );
  return (
    <section aria-label={t("Articles")} className="flex min-h-0 flex-1 flex-col">
      <PanelHeader title={t("Articles")} actions={<IconButton label={t("Fermer le panneau")} size="sm" icon={<X size={16} />} onPress={onClose} />} />
      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto p-3" data-articles aria-busy={busy}>
        {draft ? (
          <div className="flex flex-col gap-3" data-article-draft>
            <p className="text-sm text-muted">
              {drawing
                ? t("Tracez un cadre autour de chaque partie du texte, dans l'ordre de lecture, sur une ou plusieurs pages. Un clic sur un cadre le retire.")
                : t("Le tracé des cadres est en pause.")}
            </p>
            {!drawing && (
              <Button size="sm" onPress={onDraw} className="self-start">
                {t("Continuer à tracer")}
              </Button>
            )}
            <p className="text-sm font-medium" role="status" data-article-count={draft.beads.length}>
              {draft.beads.length === 0 ? t("Aucun cadre") : draft.beads.length === 1 ? t("1 cadre") : t("{count} cadres", { count: draft.beads.length })}
            </p>
            <TextField label={t("Titre")} value={draft.title} onChange={(title) => onDraft({ ...draft, title })} isDisabled={busy} />
            <TextField label={t("Auteur")} value={draft.author} onChange={(author) => onDraft({ ...draft, author })} isDisabled={busy} />
            <TextField label={t("Sujet")} value={draft.subject} onChange={(subject) => onDraft({ ...draft, subject })} isDisabled={busy} />
            <div className="flex gap-2">
              <Button size="sm" variant="primary" onPress={() => void finish()} isPending={busy} isDisabled={!draft.beads.length || !draft.title.trim()}>
                {t("Terminer")}
              </Button>
              <Button size="sm" onPress={() => onDraft(null)} isDisabled={busy}>
                {t("Annuler")}
              </Button>
            </div>
          </div>
        ) : failed ? (
          <p className="text-sm text-danger">{t("Les articles n'ont pas pu être lus.")}</p>
        ) : !list ? (
          <div className="grid place-items-center p-6">
            <Spinner label={t("Lecture des articles")} />
          </div>
        ) : list.length === 0 ? (
          <>
            <EmptyState icon={<Newspaper size={24} />} title={t("Aucun article")}>
              {t("Un article guide la lecture d'un texte réparti en colonnes ou sur plusieurs pages : on passe d'un cadre au suivant, bien agrandi.")}
            </EmptyState>
            {add}
          </>
        ) : (
          <>
            <ul aria-label={t("Articles du document")} className="flex flex-col gap-1">
              {list.map((a, i) => {
                const name = a.title || t("Article {n}", { n: i + 1 });
                return (
                  <li key={i} className="flex items-center gap-1" data-article={name}>
                    <Button variant="ghost" size="sm" className="min-w-0 flex-1 justify-start!" icon={<BookOpen size={14} />} onPress={() => onRead(i)} isDisabled={!a.beads.length}>
                      <span className="min-w-0 truncate" title={name}>
                        {name}
                      </span>
                    </Button>
                    {canEdit && (
                      <>
                        <IconButton label={t("Modifier « {name} »", { name })} size="sm" variant="ghost" icon={<Pencil size={14} />} onPress={() => onDraft(a)} isDisabled={busy} />
                        <IconButton
                          label={t("Supprimer « {name} »", { name })}
                          size="sm"
                          variant="ghost"
                          icon={<Trash2 size={14} />}
                          onPress={() => void save(list.filter((_, j) => j !== i), t("Article supprimé."))}
                          isDisabled={busy}
                        />
                      </>
                    )}
                  </li>
                );
              })}
            </ul>
            {add}
            <p className="mt-3 text-xs text-muted">{t("Choisissez un article pour le lire. Entrée passe au cadre suivant, Maj+Entrée au précédent, Échap arrête.")}</p>
          </>
        )}
      </div>
    </section>
  );
}

/** Barre de lecture d'un article : où l'on en est, cadre précédent et suivant. */
export function ArticleBar({ article, step, onStep, onStop }: { article: Article; step: number; onStep: (dir: 1 | -1) => void; onStop: () => void }) {
  const last = step === article.beads.length - 1;
  return (
    <div data-article-bar className="absolute top-4 left-1/2 z-(--z-toolbar) flex max-w-[90%] -translate-x-1/2 items-center gap-1 rounded-lg border border-border bg-bg/95 px-2 py-1 shadow-lg" role="toolbar" aria-label={t("Lecture d'un article")}>
      <IconButton label={t("Cadre précédent")} shortcut="Maj+Entrée" icon={<ArrowLeft size={18} />} onPress={() => onStep(-1)} />
      <span className="min-w-0 truncate px-1 text-sm" title={article.title}>
        {article.title}
      </span>
      <span role="status" className="shrink-0 text-sm text-muted">
        {t("Cadre {n} sur {count}", { n: step + 1, count: article.beads.length })}
      </span>
      <IconButton label={last ? t("Finir la lecture") : t("Cadre suivant")} shortcut="Entrée" icon={<ArrowRight size={18} />} onPress={() => onStep(1)} />
      <IconButton label={t("Arrêter la lecture")} shortcut="Échap" icon={<X size={18} />} onPress={onStop} />
    </div>
  );
}
