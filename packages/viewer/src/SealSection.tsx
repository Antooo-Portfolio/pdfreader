/** Phase 2, « Protéger par certificat » : choisir qui pourra ouvrir le document, et ouvrir avec son
 *  identité un document reçu ainsi protégé. */
import { Banner, Button, Checkbox, Dialog, IconButton, locale, Select, t, TextField, useToast } from "@pdfreader/ui";
import { X } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import { signError } from "./CertSignDialog";
import type { Allowed, CertSource, EngineClient, Identity, Sealing } from "./engine";

const day = (ms: number) => new Intl.DateTimeFormat(locale(), { dateStyle: "medium" }).format(ms);
const NOBODY = "nobody";

/** Ce que permet l'auteur ; mêmes cases pour un mot de passe et pour des certificats. */
export function AllowedChecks({ label, value, onChange, isDisabled }: { label: string; value: Allowed; onChange: (v: Allowed) => void; isDisabled: boolean }) {
  const allow = (k: keyof Allowed) => (v: boolean) => onChange({ ...value, [k]: v });
  return (
    <div className="flex flex-col gap-1">
      <span className="text-sm font-medium">{label}</span>
      <Checkbox isSelected={value.print} onChange={allow("print")} isDisabled={isDisabled}>
        {t("Imprimer")}
      </Checkbox>
      <Checkbox isSelected={value.print && value.printHighQuality} onChange={allow("printHighQuality")} isDisabled={isDisabled || !value.print} className="ml-6">
        {t("en haute qualité")}
      </Checkbox>
      <Checkbox isSelected={value.copy} onChange={allow("copy")} isDisabled={isDisabled}>
        {t("Copier le texte et les images")}
      </Checkbox>
      <Checkbox isSelected={value.annotate} onChange={allow("annotate")} isDisabled={isDisabled}>
        {t("Commenter")}
      </Checkbox>
      <Checkbox isSelected={value.fillForms || value.annotate} onChange={allow("fillForms")} isDisabled={isDisabled || value.annotate}>
        {t("Remplir les formulaires et signer")}
      </Checkbox>
      <Checkbox isSelected={value.modify} onChange={allow("modify")} isDisabled={isDisabled}>
        {t("Modifier le document et organiser ses pages")}
      </Checkbox>
    </div>
  );
}

function certificateError(e: unknown): string {
  const m = String(e);
  if (m.includes("bad_certificate")) return t("Ce fichier n'est pas un certificat lisible (.cer, .crt ou .pem).");
  if (m.includes("not_yet")) return t("Ce certificat n'est pas encore valable.");
  if (m.includes("expired")) return t("Ce certificat a expiré : demandez-en un nouveau à cette personne.");
  if (m.includes("usage")) return t("Ce certificat ne sert qu'à signer : il ne permet pas de protéger un document pour cette personne.");
  return signError(e);
}

/** Destinataires et droits ; `sealing` est nul tant que personne n'est choisi. */
export function useSealing(engine: EngineClient, author: string, busy: boolean): { sealing: Sealing | null; section: ReactNode } {
  const toast = useToast();
  const [mine, setMine] = useState<Identity[] | null>(null);
  const [me, setMe] = useState(NOBODY);
  const [name, setName] = useState(author);
  const [people, setPeople] = useState<{ path: string; who: Identity }[]>([]);
  const [limited, setLimited] = useState(false);
  const [allowed, setAllowed] = useState<Allowed>({ print: true, printHighQuality: true, copy: false, annotate: true, fillForms: true, modify: false });
  const [error, setError] = useState<string | null>(null);
  const [working, setWorking] = useState(false);
  const off = busy || working;

  const load = async (prefer?: string) => {
    const list = (await engine.certificates()).filter((i) => !i.problem);
    setMine(list);
    setMe(prefer ?? list[0]?.id ?? NOBODY);
  };
  const attempt = async (job: () => Promise<void>) => {
    setWorking(true);
    setError(null);
    try {
      await job();
    } catch (e) {
      setError(certificateError(e));
    } finally {
      setWorking(false);
    }
  };
  useEffect(() => {
    void attempt(() => load());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const add = () =>
    attempt(async () => {
      const found = [...people];
      let failure: unknown = null;
      for (const path of await engine.pickRecipients()) {
        try {
          const who = await engine.describeCertificate(path);
          if (who.problem) throw who.problem;
          if (!found.some((p) => p.who.id === who.id)) found.push({ path, who });
        } catch (e) {
          failure = e;
        }
      }
      setPeople(found);
      if (failure !== null) throw failure;
    });
  const create = () => attempt(async () => load((await engine.createCertificate({ name, organization: "", email: "", file: null })).id));
  const share = () =>
    attempt(async () => {
      const who = mine?.find((i) => i.id === me);
      const path = who && (await engine.pickCertificateCopy(`${who.name.replace(/[\\/:*?"<>|]/g, " ")}.cer`));
      if (!path) return;
      await engine.savePublicCertificate({ kind: "store", id: me }, path);
      toast({ tone: "success", message: t("Certificat enregistré : envoyez-le à ceux qui veulent protéger un document pour vous. Il ne contient pas votre clé.") });
    });

  const owners = me === NOBODY ? [] : [{ kind: "store" as const, id: me }];
  const readers = people.filter((p) => p.who.id !== me).map((p) => ({ kind: "file" as const, path: p.path }));
  const sealing = owners.length + readers.length > 0 ? { owners, readers, allowed: limited && readers.length > 0 ? allowed : null } : null;

  const section = (
    <div className="flex flex-col gap-4" data-seal>
      {error && (
        <p role="alert" className="text-sm text-danger">
          {error}
        </p>
      )}
      <section className="flex flex-col gap-2">
        {mine?.length === 0 ? (
          <>
            <p className="text-sm text-muted">{t("Vous n'avez pas encore d'identité numérique. Créez-la pour pouvoir rouvrir ce document ; elle restera dans Windows, sur votre compte.")}</p>
            <div className="flex items-end gap-2">
              <TextField label={t("Votre nom")} value={name} onChange={setName} maxLength={64} isDisabled={off} className="w-56" />
              <Button onPress={() => void create()} isPending={working} isDisabled={!name.trim() || busy}>
                {t("Créer l'identité")}
              </Button>
            </div>
          </>
        ) : (
          <div className="flex flex-wrap items-end gap-2">
            <Select
              label={t("Vous, avec tous les droits")}
              className="min-w-64 flex-1"
              selectedKey={me}
              onSelectionChange={(k) => k !== null && setMe(String(k))}
              isDisabled={off || !mine}
              options={[...(mine ?? []).map((i) => ({ id: i.id, label: `${i.name} · ${t("valable jusqu'au {date}", { date: day(i.until) })}` })), { id: NOBODY, label: t("Ne pas m'ajouter") }]}
            />
            <Button onPress={() => void share()} isDisabled={off || me === NOBODY}>
              {t("Enregistrer mon certificat…")}
            </Button>
          </div>
        )}
      </section>
      <section className="flex flex-col gap-2">
        <span className="text-sm font-medium">{t("Personnes qui pourront ouvrir le document")}</span>
        {people.length > 0 && (
          <ul className="flex flex-col gap-1" aria-label={t("Personnes qui pourront ouvrir le document")}>
            {people.map((p) => (
              <li key={p.who.id} className="flex items-center gap-2 rounded-md border border-border py-1 pr-1 pl-2.5" data-recipient={p.who.name}>
                <span className="min-w-0 flex-1 truncate">
                  {p.who.name}
                  <span className="text-sm text-muted"> · {p.who.selfSigned ? t("auto-signée") : t("délivrée par {issuer}", { issuer: p.who.issuer })}</span>
                </span>
                <IconButton size="sm" icon={<X size={16} aria-hidden />} label={t("Retirer {name}", { name: p.who.name })} onPress={() => setPeople((l) => l.filter((x) => x !== p))} isDisabled={off} />
              </li>
            ))}
          </ul>
        )}
        <div>
          <Button size="sm" onPress={() => void add()} isDisabled={off}>
            {t("Ajouter un certificat…")}
          </Button>
        </div>
        <p className="text-sm text-muted">{t("Demandez à chaque personne son certificat (.cer) : il ne contient pas sa clé et s'envoie sans risque. Vérifiez qu'il vient bien d'elle.")}</p>
      </section>
      {people.length > 0 && (
        <section className="flex flex-col gap-2">
          <Checkbox isSelected={limited} onChange={setLimited} isDisabled={off}>
            {t("Limiter l'impression, la copie et la modification")}
          </Checkbox>
          {limited && (
            <div className="ml-6">
              <AllowedChecks label={t("Permis à ces personnes :")} value={allowed} onChange={setAllowed} isDisabled={off} />
            </div>
          )}
        </section>
      )}
      {me === NOBODY && people.length > 0 && <Banner tone="warning">{t("Sans votre identité, vous ne pourrez plus ouvrir ce document : gardez l'original.")}</Banner>}
      <p className="text-sm text-muted">{t("Chiffrement AES-256, sans mot de passe à échanger. Chacun ouvre le document avec sa clé : sans elle, personne ne pourra en retrouver l'accès.")}</p>
    </div>
  );
  return { sealing, section };
}

/** Document protégé par certificat qu'aucune identité de Windows n'ouvre : en proposer une d'un fichier. */
export function CertificatePrompt({ engine, name, failure, onOpen, onClose }: { engine: EngineClient; name: string; failure: string | null; onOpen: (identity: CertSource) => Promise<unknown>; onClose: () => void }) {
  const [path, setPath] = useState("");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    setBusy(true);
    await onOpen({ kind: "file", path, password });
    setBusy(false);
  };
  const pick = async () => setPath((await engine.pickCertificate()) ?? path);
  return (
    <Dialog
      title={t("Document protégé par certificat")}
      size="sm"
      isOpen
      isDismissable={!busy}
      onOpenChange={(open) => !open && onClose()}
      footer={(close) => (
        <>
          <Button onPress={close} isDisabled={busy}>
            {t("Annuler")}
          </Button>
          <Button variant="primary" onPress={() => void submit()} isPending={busy} isDisabled={!path}>
            {t("Ouvrir")}
          </Button>
        </>
      )}
    >
      <form
        className="flex flex-col gap-3 text-base"
        data-certificate-prompt
        onSubmit={(e) => {
          e.preventDefault();
          if (path) void submit();
        }}
      >
        <p>{t("« {name} » ne s'ouvre qu'avec l'identité numérique des personnes choisies par son auteur. Aucune de celles de Windows ne convient.", { name })}</p>
        <p className="text-sm text-muted">{t("Si la vôtre est sur une carte ou une clé USB, insérez-la puis rouvrez le document. Si elle est dans un fichier, choisissez-le :")}</p>
        <div className="flex items-center gap-2">
          <Button onPress={() => void pick()} isDisabled={busy}>
            {t("Fichier .pfx…")}
          </Button>
          <span className="min-w-0 truncate">{path.split(/[\\/]/).pop()}</span>
        </div>
        {path && <TextField label={t("Mot de passe du fichier")} type="password" autoFocus value={password} onChange={setPassword} isDisabled={busy} />}
        {failure && !busy && (
          <p role="alert" className="text-sm text-danger">
            {failure === "other" ? t("Cette identité n'est pas une de celles qui peuvent ouvrir ce document.") : signError(failure)}
          </p>
        )}
      </form>
    </Dialog>
  );
}
