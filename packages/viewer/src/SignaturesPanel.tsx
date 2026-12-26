/** Phase 2, « Valider une signature numérique » : ce que valent les signatures du document, dit en
 *  clair, et la confiance accordée par l'utilisateur à un signataire. */
import { Button, Dialog, EmptyState, IconButton, locale, PanelHeader, Spinner, t } from "@pdfreader/ui";
import { clsx } from "clsx";
import { Clock, ShieldAlert, ShieldCheck, ShieldQuestion, ShieldX, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import type { DocInfo, EngineClient, SignatureChange, SignatureReport } from "./engine";

/** Signataires approuvés par l'utilisateur : empreinte SHA-256 du certificat → nom. */
export type Trusted = Record<string, string>;
const PREF = "trustedSigners";

export type Level = "ok" | "unsure" | "bad" | "unknown";

/** Verdict d'ensemble : le document d'abord, puis l'identité du signataire. */
export function levelOf(r: SignatureReport, trusted: Trusted): Level {
  if (r.verdict === "unsupported") return "unknown";
  if (r.verdict !== "valid" || r.signer?.trust === "refused") return "bad";
  return identified(r, trusted) ? "ok" : "unsure";
}

function identified(r: SignatureReport, trusted: Trusted): boolean {
  const s = r.signer;
  return !!s && s.trust !== "refused" && (s.trust === "trusted" || s.mine || Object.hasOwn(trusted, s.sha256));
}

/** La signature la moins sûre donne le ton. */
export function worst(list: SignatureReport[], trusted: Trusted): Level {
  const levels = list.map((r) => levelOf(r, trusted));
  return (["bad", "unknown", "unsure"] as const).find((l) => levels.includes(l)) ?? "ok";
}

export const signerName = (r: SignatureReport) => r.signer?.name || r.name || t("Signataire inconnu");

/** Noms des signataires, sans doublon ni simples horodatages. */
export function signerNames(list: SignatureReport[]): string {
  const people = list.filter((r) => r.purpose !== "timestamp");
  const names = [...new Set((people.length ? people : list).map(signerName))];
  return new Intl.ListFormat(locale(), { type: "conjunction" }).format(names.length > 3 ? [...names.slice(0, 3), "…"] : names);
}

export type SignaturesState = { status: "none" } | { status: "loading" } | { status: "error" } | { status: "ready"; list: SignatureReport[] };

/** Contrôle à l'ouverture et après chaque enregistrement ; confiance gardée sur cet ordinateur. */
export function useSignatures(engine: EngineClient, info: DocInfo) {
  const [state, setState] = useState<SignaturesState>({ status: info.signatureCount > 0 ? "loading" : "none" });
  const [trusted, setTrusted] = useState<Trusted>({});
  const has = info.signatureCount > 0;
  useEffect(() => {
    if (!has) return setState({ status: "none" });
    // Première signature du document : en cours de vérification, et non « aucune signature ».
    setState((s) => (s.status === "none" ? { status: "loading" } : s));
    let alive = true;
    // Après l'affichage des premières pages.
    const timer = setTimeout(() => {
      Promise.all([engine.signatures(info.id), engine.preferences().catch(() => ({}) as Record<string, unknown>)])
        .then(([list, prefs]) => {
          if (!alive) return;
          setTrusted(readTrusted(prefs[PREF]));
          // Signature vue à l'affichage mais introuvable au contrôle : on ne peut rien en dire.
          setState(list.length ? { status: "ready", list } : { status: "error" });
        })
        .catch(() => alive && setState({ status: "error" }));
    }, 250);
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [engine, info.id, info.fingerprint, info.generation, has]);

  // Accord donné ou retiré dans un autre onglet.
  useEffect(() => {
    const heard = (e: Event) => setTrusted((e as CustomEvent<Trusted>).detail);
    window.addEventListener(PREF, heard);
    return () => window.removeEventListener(PREF, heard);
  }, []);

  const trust = useCallback(
    async (sha256: string, name: string | null) => {
      // Relu avant d'écrire : un autre onglet a pu changer la liste.
      const next = { ...readTrusted((await engine.preferences())[PREF]) };
      if (name === null) delete next[sha256];
      else next[sha256] = name;
      await engine.setPreference(PREF, next);
      window.dispatchEvent(new CustomEvent(PREF, { detail: next }));
    },
    [engine],
  );
  return { state, trusted, trust };
}

function readTrusted(v: unknown): Trusted {
  if (!v || typeof v !== "object" || Array.isArray(v)) return {};
  return Object.fromEntries(Object.entries(v).filter((e): e is [string, string] => /^[0-9a-f]{64}$/.test(e[0]) && typeof e[1] === "string"));
}

/* ---------------------------------------------------------------- phrases */

/** Ce que l'auteur qui a certifié le document permet ensuite. */
function aboutRule(allowed: SignatureReport["allowed"]): string {
  if (allowed === 1) return t("Il ne permet aucune modification.");
  if (allowed === 3) return t("Il permet de remplir les champs, de signer et de commenter.");
  return t("Il permet seulement de remplir les champs et de signer.");
}

function title(r: SignatureReport, trusted: Trusted): string {
  switch (r.verdict) {
    case "changed":
      return t("Document modifié après la signature");
    case "broken":
      return t("Signature non valide");
    case "damaged":
      return t("Signature abîmée");
    case "unsupported":
      return t("Signature impossible à vérifier");
    default:
      if (r.signer?.trust === "refused") return t("Certificat refusé");
      if (r.purpose === "timestamp") return identified(r, trusted) ? t("Horodatage valide") : t("Horodatage intact, autorité non vérifiée");
      return identified(r, trusted) ? t("Signature valide") : t("Signature intacte, signataire non vérifié");
  }
}

const CHANGES: Record<SignatureChange, () => string> = {
  signed: () => t("une autre signature"),
  archive: () => t("des preuves d'archivage"),
  filled: () => t("des champs remplis"),
  comments: () => t("des commentaires"),
  bookmarks: () => t("des signets"),
  fields: () => t("des champs ajoutés, retirés ou réglés autrement"),
  pages: () => t("des pages ajoutées, retirées ou déplacées"),
  content: () => t("le contenu de pages"),
  signature: () => t("une signature déjà faite"),
  document: () => t("des éléments cachés du document (calques, scripts, pièces jointes…)"),
  unknown: () => t("des changements impossibles à analyser"),
};

const join = (l: string[]) => new Intl.ListFormat(locale(), { type: "conjunction" }).format(l);

/** Ce que la signature dit du document. */
function aboutDocument(r: SignatureReport): string {
  switch (r.verdict) {
    case "changed":
      return r.breaking.includes("content") && r.pages.length
        ? t("Changé depuis la signature : {changes} (pages {pages}). La signature ne vaut que pour la version signée.", { changes: join(r.breaking.map((c) => CHANGES[c]())), pages: pageList(r.pages) })
        : t("Changé depuis la signature : {changes}. La signature ne vaut que pour la version signée.", { changes: join(r.breaking.map((c) => CHANGES[c]())) });
    case "broken":
      return t("Le contenu signé a été modifié, ou la signature est fausse. Ne vous fiez pas à ce document.");
    case "damaged":
      return t("Le fichier a été réécrit après la signature, ou la signature est illisible : elle ne garantit plus rien.");
    case "unsupported":
      return t("Son format est trop ancien ou inconnu de Windows. PDFReader ne peut pas dire si elle est valide.");
    default:
      if (!r.changes.length) return t("Le document n'a pas été modifié depuis.");
      return t("Le contenu signé est intact. Ajouté depuis, ce qui est permis : {changes}.", { changes: join(r.changes.map((c) => CHANGES[c]())) });
  }
}

function pageList(pages: number[]): string {
  const l = pages.slice(0, 6).map((p) => String(p + 1));
  return l.join(", ") + (pages.length > 6 ? "…" : "");
}

/** Ce qu'on sait de la personne. */
function aboutSigner(r: SignatureReport, trusted: Trusted): string | null {
  const s = r.signer;
  if (!s) return null;
  if (s.trust === "refused") return t("Windows refuse ce certificat : il est révoqué, interdit ou mal formé.");
  if (s.mine) return t("C'est une de vos identités numériques.");
  if (s.trust === "trusted") return t("Identité garantie par {issuer}, une autorité reconnue par Windows.", { issuer: s.issuer });
  if (Object.hasOwn(trusted, s.sha256)) return t("Vous faites confiance à ce signataire.");
  if (s.trust === "self_signed") return t("Ce signataire a créé lui-même son identité : n'importe qui peut en créer une à ce nom. Assurez-vous auprès de lui que c'est bien la sienne.");
  if (s.trust === "out_of_date") return t("Le certificat n'était pas en cours de validité à la date de la signature.");
  return t("L'autorité « {issuer} » n'est pas connue de cet ordinateur : l'identité n'est pas garantie.", { issuer: s.issuer });
}

const dateTime = (ms: number) => new Intl.DateTimeFormat(locale(), { dateStyle: "long", timeStyle: "short" }).format(ms);
const day = (ms: number) => new Intl.DateTimeFormat(locale(), { dateStyle: "medium" }).format(ms);
const grouped = (hex: string) => hex.toUpperCase().match(/.{1,4}/g)?.join(" ") ?? "";

const LOOK = {
  ok: { Icon: ShieldCheck, color: "text-success" },
  unsure: { Icon: ShieldAlert, color: "text-warning" },
  bad: { Icon: ShieldX, color: "text-danger" },
  unknown: { Icon: ShieldQuestion, color: "text-muted" },
} as const;

/* ---------------------------------------------------------------- panneau */

export function SignaturesPanel({
  state,
  trusted,
  focus,
  dirty,
  onTrust,
  onGoTo,
  onOpenVersion,
  onClose,
}: {
  state: SignaturesState;
  trusted: Trusted;
  /** Signature à montrer (clic sur son dessin dans la page). */
  focus: { field: string; signal: number } | null;
  /** Des modifications ne sont pas encore enregistrées. */
  dirty: boolean;
  onTrust: (sha256: string, name: string | null) => Promise<void>;
  onGoTo: (r: SignatureReport) => void;
  onOpenVersion: (r: SignatureReport) => void;
  onClose: () => void;
}) {
  const [asking, setAsking] = useState<SignatureReport | null>(null);
  const body = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!focus || state.status !== "ready") return;
    const el = [...(body.current?.querySelectorAll<HTMLElement>("[data-signature]") ?? [])].find((e) => e.dataset.signature === focus.field);
    el?.scrollIntoView({ block: "nearest" });
    el?.focus({ preventScroll: true });
  }, [focus, state.status]);

  return (
    <section aria-label={t("Signatures")} className="flex min-h-0 flex-1 flex-col">
      <PanelHeader title={t("Signatures")} actions={<IconButton label={t("Fermer le panneau")} size="sm" icon={<X size={16} />} onPress={onClose} />} />
      <div ref={body} className="min-h-0 flex-1 overflow-y-auto p-2">
        {state.status === "loading" ? (
          <div className="grid place-items-center p-6">
            <Spinner label={t("Vérification des signatures")} />
          </div>
        ) : state.status === "error" ? (
          <p className="p-3 text-sm text-danger">{t("Les signatures de ce document n'ont pas pu être vérifiées : ne les tenez pas pour valides.")}</p>
        ) : state.status === "none" ? (
          <EmptyState icon={<ShieldQuestion size={24} />} title={t("Aucune signature numérique")} />
        ) : (
          <>
            {dirty && <p className="px-1 pb-2 text-sm text-muted">{t("Vos modifications en cours ne sont pas prises en compte : la vérification porte sur le fichier enregistré.")}</p>}
            <ul className="flex flex-col gap-2" aria-label={t("Signatures du document")} data-signatures>
              {state.list.map((r) => (
                <Card key={`${r.end}-${r.field}`} r={r} trusted={trusted} onGoTo={onGoTo} onOpenVersion={onOpenVersion} onAsk={() => setAsking(r)} onForget={() => void onTrust(r.signer!.sha256, null)} />
              ))}
            </ul>
            <p className="mt-3 px-1 text-xs text-muted">{t("Vérification faite sur cet ordinateur, sans Internet : PDFReader ne peut pas savoir si un certificat a été révoqué récemment.")}</p>
          </>
        )}
      </div>
      {asking?.signer && (
        <Dialog
          title={t("Faire confiance à ce signataire ?")}
          isOpen
          onOpenChange={(o) => !o && setAsking(null)}
          footer={() => (
            <>
              <Button onPress={() => setAsking(null)}>{t("Annuler")}</Button>
              <Button
                variant="primary"
                onPress={() => {
                  void onTrust(asking.signer!.sha256, asking.signer!.name);
                  setAsking(null);
                }}
              >
                {t("Faire confiance")}
              </Button>
            </>
          )}
        >
          <div className="flex flex-col gap-3 text-base" data-trust-dialog>
            <p>{t("Les signatures faites avec le certificat de « {name} » seront montrées comme valides dans PDFReader, sur cet ordinateur.", { name: asking.signer.name })}</p>
            <p>{t("Avant d'accepter, comparez cette empreinte avec celle que le signataire vous donne de vive voix ou par un autre moyen que ce document :")}</p>
            <p className="rounded-md border border-border bg-surface p-2 font-mono text-sm break-words select-text">{grouped(asking.signer.sha256)}</p>
          </div>
        </Dialog>
      )}
    </section>
  );
}

function Card({
  r,
  trusted,
  onGoTo,
  onOpenVersion,
  onAsk,
  onForget,
}: {
  r: SignatureReport;
  trusted: Trusted;
  onGoTo: (r: SignatureReport) => void;
  onOpenVersion: (r: SignatureReport) => void;
  onAsk: () => void;
  onForget: () => void;
}) {
  const level = levelOf(r, trusted);
  const { Icon, color } = LOOK[level];
  const s = r.signer;
  const person = aboutSigner(r, trusted);
  const approved = !!s && Object.hasOwn(trusted, s.sha256);
  const canTrust = !!s && !s.mine && !approved && (s.trust === "self_signed" || s.trust === "unknown_issuer");
  const readable = r.verdict === "valid" || r.verdict === "changed";
  const details: [string, string][] = [
    ...(r.reason ? [[t("Motif"), r.reason] as [string, string]] : []),
    ...(r.location ? [[t("Lieu"), r.location] as [string, string]] : []),
    [t("Champ"), r.field],
    ...(r.filled.length ? [[t("Champs remplis depuis"), r.filled.join(", ")] as [string, string]] : []),
    ...(s
      ? ([
          [t("Certificat émis par"), s.issuer],
          [t("Valable"), t("du {from} au {until}", { from: day(s.from), until: day(s.until) })],
          [t("Empreinte SHA-256"), grouped(s.sha256)],
        ] as [string, string][])
      : []),
    ...(r.hash ? [[t("Algorithme"), r.hash] as [string, string]] : []),
  ];
  return (
    <li tabIndex={-1} data-signature={r.field} data-level={level} className="focus-ring flex flex-col gap-1.5 rounded-md border border-border p-2.5">
      <div className="flex items-start gap-2">
        <Icon size={20} aria-hidden className={clsx("mt-0.5 shrink-0", color)} />
        <div className="min-w-0 flex-1">
          <p className="text-base font-semibold break-words">{title(r, trusted)}</p>
          <p className="text-base break-words">{!s && r.name ? t("Au nom de {name}, sans preuve", { name: r.name }) : signerName(r)}</p>
          {r.purpose === "certification" && <p className="text-sm text-muted">{`${t("Certifié par son auteur.")} ${aboutRule(r.allowed)}`}</p>}
          {r.stamp ? (
            <p className="flex items-start gap-1 text-sm text-muted">
              <Clock size={13} aria-hidden className="mt-1 shrink-0" />
              <span>{r.stamp.trusted ? t("Le {date}, date certifiée par {name}", { date: dateTime(r.stamp.time), name: r.stamp.by }) : t("Le {date}, selon {name}, autorité non vérifiée", { date: dateTime(r.stamp.time), name: r.stamp.by })}</span>
            </p>
          ) : (
            r.date !== null && <p className="text-sm text-muted">{t("Le {date}, selon l'ordinateur du signataire", { date: dateTime(r.date) })}</p>
          )}
        </div>
      </div>
      <p className="text-sm">{aboutDocument(r)}</p>
      {person && <p className="text-sm">{person}</p>}
      {readable && s?.expired && s.trust !== "out_of_date" && <p className="text-sm text-muted">{t("Le certificat a expiré depuis, le {date}.", { date: day(s.until) })}</p>}
      {readable && (r.hash === "SHA-1" || r.hash === "MD5") && <p className="text-sm text-warning">{t("Cette signature utilise un algorithme ancien ({hash}), qui n'est plus considéré comme sûr.", { hash: r.hash })}</p>}
      <details className="text-sm">
        <summary className="focus-ring w-fit cursor-pointer rounded-sm text-accent-text">{t("Détails")}</summary>
        <dl className="mt-1 flex flex-col gap-1 select-text">
          {details.map(([k, v]) => (
            <div key={k}>
              <dt className="text-xs text-muted">{k}</dt>
              <dd className="break-words">{v}</dd>
            </div>
          ))}
        </dl>
      </details>
      <div className="flex flex-wrap gap-1">
        {r.page !== null && (
          <Button size="sm" onPress={() => onGoTo(r)}>
            {t("Aller à la page {page}", { page: r.page + 1 })}
          </Button>
        )}
        {readable && !r.current && (
          <Button size="sm" onPress={() => onOpenVersion(r)}>
            {t("Voir la version signée")}
          </Button>
        )}
        {readable && canTrust && (
          <Button size="sm" variant="ghost" onPress={onAsk}>
            {t("Faire confiance…")}
          </Button>
        )}
        {approved && (
          <Button size="sm" variant="ghost" onPress={onForget}>
            {t("Ne plus lui faire confiance")}
          </Button>
        )}
      </div>
    </li>
  );
}

/** Phrase du bandeau montré à l'ouverture d'un document signé. */
export function signaturesSummary(state: SignaturesState, trusted: Trusted): { level: Level; text: string } | null {
  if (state.status === "error") return { level: "unknown", text: t("Ce document porte une signature numérique qui n'a pas pu être vérifiée : ne la tenez pas pour valide.") };
  if (state.status !== "ready") return null;
  const level = worst(state.list, trusted);
  const names = signerNames(state.list);
  if (level === "bad")
    return {
      level,
      text: state.list.every((r) => r.verdict === "valid" || r.verdict === "changed" || r.verdict === "unsupported") && state.list.some((r) => r.verdict === "changed")
        ? t("Attention : ce document a été modifié après avoir été signé par {names}.", { names })
        : t("Attention : une signature de ce document n'est pas valide."),
    };
  if (level === "unknown") return { level, text: t("Ce document porte une signature que PDFReader ne sait pas vérifier.") };
  if (level === "unsure") return { level, text: t("Signé par {names}, contenu signé intact, mais l'identité du signataire n'est pas vérifiée.", { names }) };
  return { level, text: state.list.some((r) => r.changes.length) ? t("Signé par {names}. Signature valide ; seuls des ajouts permis ont été faits depuis.", { names }) : t("Signé par {names}. Signature valide, document non modifié depuis.", { names }) };
}
