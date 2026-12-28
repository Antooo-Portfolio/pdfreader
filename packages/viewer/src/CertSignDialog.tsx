/** Phase 2, « Signer avec un certificat » : choisir une identité numérique (de Windows, d'un fichier
 *  .pfx, ou créée ici), ce que montre le cadre, puis signer et enregistrer. */
import { Banner, Button, Checkbox, Dialog, locale, RadioGroup, Select, t, TextField, useToast } from "@pdfreader/ui";
import { useEffect, useMemo, useState } from "react";
import type { Box, CertifyLevel, CertSource, DocInfo, EngineClient, Identity, SavedSignature, SaveResult } from "./engine";

export interface SignPlace {
  page: number;
  rect: Box;
  /** Champ de signature existant (rang sur la page) et son nom. */
  field?: { index: number; label: string };
}

export function signError(e: unknown): string {
  const m = String(e);
  if (m.includes("cancelled")) return t("Signature annulée.");
  if (m.includes("wrong_password")) return t("Ce mot de passe n'ouvre pas ce fichier.");
  if (m.includes("bad_file")) return t("Ce fichier n'est pas une identité numérique lisible (.pfx ou .p12).");
  if (m.includes("no_key")) return t("La clé de cette identité est introuvable : insérez la carte ou la clé USB qui la contient, ou choisissez un fichier .pfx complet.");
  if (m.includes("not_found")) return t("Cette identité n'est plus dans Windows. Rouvrez la liste.");
  if (m.includes("not_yet")) return t("Ce certificat n'est pas encore valable.");
  if (m.includes("expired")) return t("Ce certificat a expiré : il ne peut plus signer.");
  if (m.includes("usage")) return t("Ce certificat n'est pas prévu pour signer.");
  if (m.includes("breaks_signature")) return t("Ce document est déjà signé et vous avez modifié ses pages : l'enregistrer rendrait la signature précédente non valide. Rouvrez-le sans ces modifications pour le signer.");
  if (m.includes("breaks_certification")) return t("Vous avez fait des modifications que l'auteur de ce document ne permet pas : les enregistrer rendrait sa certification non valide. Rouvrez-le sans ces modifications pour le signer.");
  if (m.includes("already_signed")) return t("Ce document est déjà signé : seule la première signature peut le certifier.");
  if (m.includes("certified")) return t("L'auteur de ce document l'a certifié en interdisant toute modification, y compris une nouvelle signature.");
  if (m.includes("encrypted")) return t("Ce document est protégé : retirez d'abord la protection (Protéger), puis signez-le.");
  if (m.includes("xfa")) return t("Ce formulaire (XFA) ne peut pas être signé ici.");
  if (m.includes("signed_field")) return t("Ce champ est déjà signé.");
  if (m.includes("file_too_big")) return t("Ce fichier est trop gros pour être signé (512 Mo au plus).");
  if (m.includes("file_changed")) return t("Le fichier a été modifié par un autre programme. Utilisez « Signer et enregistrer sous… » pour ne rien perdre.");
  if (m.includes("file_locked")) return t("Le fichier est ouvert dans un autre programme.");
  if (m.includes("bad_name")) return t("Indiquez un nom (64 caractères au plus par ligne).");
  if (m.includes("short_password")) return t("Le mot de passe doit faire au moins 6 caractères.");
  if (m.includes("timestamp_address")) return t("Indiquez l'adresse complète du service d'horodatage, par exemple http://timestamp.digicert.com.");
  if (m.includes("timestamp_failed")) return t("Le service d'horodatage n'a pas donné de réponse valable : rien n'a été signé. Vérifiez votre connexion, choisissez un autre service, ou signez sans horodatage.");
  return t("La signature a échoué : {detail}", { detail: m });
}

const day = (ms: number) => new Intl.DateTimeFormat(locale(), { dateStyle: "medium" }).format(ms);

/** Lettres de la police standard des PDF ; un texte qui en a d'autres devient une image. */
const STANDARD = /^[\x20-\x7e\xa0-\xff€‚ƒ„…†‡ˆ‰Š‹ŒŽ‘’“”•–—˜™š›œžŸ]*$/;

function textImage(lines: string[]): string {
  const size = 44;
  const canvas = document.createElement("canvas");
  const c = canvas.getContext("2d")!;
  const font = `${size}px "Segoe UI", Arial, sans-serif`;
  c.font = font;
  canvas.width = Math.min(3000, Math.ceil(Math.max(...lines.map((l) => c.measureText(l).width), 10)) + 8);
  canvas.height = Math.ceil(lines.length * size * 1.25) + 8;
  c.font = font;
  c.fillStyle = "#000";
  c.textBaseline = "top";
  lines.forEach((l, i) => c.fillText(l, 4, 4 + i * size * 1.25, canvas.width - 8));
  return canvas.toDataURL("image/png");
}

/** Services d'horodatage gratuits et ouverts à tous. */
const SERVICES = [
  { id: "digicert", name: "DigiCert", url: "http://timestamp.digicert.com" },
  { id: "freetsa", name: "FreeTSA", url: "https://freetsa.org/tsr" },
];
const PREF = "timestampService";

/** Dernière identité utilisée pendant cette séance. */
let lastUsed: string | null = null;

export function CertSignDialog({
  engine,
  info,
  place,
  author,
  drawn,
  onDone,
  onClose,
}: {
  engine: EngineClient;
  info: DocInfo;
  place: SignPlace;
  author: string;
  /** Signature dessinée mémorisée, qui peut figurer dans le cadre. */
  drawn: SavedSignature | null;
  onDone: (info: DocInfo, save: SaveResult) => void;
  onClose: () => void;
}) {
  const toast = useToast();
  const [ids, setIds] = useState<Identity[] | null>(null);
  /** Identité lue dans un fichier, avec de quoi la rouvrir pour signer. */
  const [filed, setFiled] = useState<{ id: Identity; source: CertSource } | null>(null);
  const [chosen, setChosen] = useState<string | null>(null);
  const [view, setView] = useState<"sign" | "file" | "create">("sign");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [reason, setReason] = useState("");
  const [location, setLocation] = useState("");
  const [withDrawn, setWithDrawn] = useState(true);
  /** Certifier : possible tant que personne n'a signé. */
  const [certifying, setCertifying] = useState(false);
  const [level, setLevel] = useState<CertifyLevel>(2);
  /** Date attestée : à demander à chaque signature, seul le choix du service est retenu. */
  const [stamping, setStamping] = useState(false);
  const [service, setService] = useState(SERVICES[0]!.id);
  const [address, setAddress] = useState("");
  const timestamp = !stamping ? null : (SERVICES.find((s) => s.id === service)?.url ?? address.trim());
  const certify = certifying && info.signatureCount === 0 ? level : null;
  // Fichier .pfx
  const [path, setPath] = useState("");
  const [password, setPassword] = useState("");
  // Nouvelle identité
  const [name, setName] = useState(author);
  const [organization, setOrganization] = useState("");
  const [email, setEmail] = useState("");
  const [where, setWhere] = useState<"windows" | "file">("windows");
  const [password2, setPassword2] = useState("");

  const load = async (prefer?: string) => {
    const l = await engine.certificates().catch((e) => {
      setError(signError(e));
      return [] as Identity[];
    });
    setIds(l);
    const usable = l.filter((i) => !i.problem);
    setChosen((c) => prefer ?? c ?? (usable.find((i) => i.id === lastUsed) ?? usable[0])?.id ?? null);
  };
  useEffect(() => {
    void load();
    void engine.preferences().then(
      (p) => {
        const v = p[PREF] as { service?: unknown; address?: unknown } | undefined;
        if (typeof v?.service === "string") setService(v.service);
        if (typeof v?.address === "string") setAddress(v.address);
      },
      () => undefined,
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const all = useMemo(() => [...(filed ? [filed.id] : []), ...(ids ?? []).filter((i) => i.id !== filed?.id.id)], [ids, filed]);
  const current = all.find((i) => i.id === chosen) ?? null;
  // Heure figée à l'ouverture : l'aperçu montre ce qui sera écrit.
  const [now] = useState(() => new Date());
  const lines = useMemo(() => {
    if (!current) return [];
    const when = new Intl.DateTimeFormat(locale(), { dateStyle: "short", timeStyle: "short" }).format(now);
    return [
      certify ? t("Certifié par {name}", { name: current.name }) : t("Signé numériquement par {name}", { name: current.name }),
      t("Le {date}", { date: when }),
      ...(reason.trim() ? [t("Motif : {reason}", { reason: reason.trim() })] : []),
      ...(location.trim() ? [t("Lieu : {place}", { place: location.trim() })] : []),
    ];
  }, [current, now, reason, location, certify]);

  const go = (v: typeof view) => {
    setError(null);
    setPassword("");
    setPassword2("");
    setView(v);
  };
  const attempt = async (job: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await job();
    } catch (e) {
      setError(signError(e));
    } finally {
      setBusy(false);
    }
  };

  const pickFile = async () => {
    const p = await engine.pickCertificate();
    if (!p) return;
    go("file");
    setPath(p);
  };
  const openFile = () =>
    attempt(async () => {
      const source: CertSource = { kind: "file", path, password };
      const id = await engine.checkCertificate(source);
      setFiled({ id, source });
      setChosen(id.id);
      go("sign");
    });
  const create = () =>
    attempt(async () => {
      let file: [string, string] | null = null;
      if (where === "file") {
        const target = await engine.pickCertificatePath(`${name.trim().replace(/[\\/:*?"<>|]/g, " ")}.pfx`);
        if (!target) return;
        file = [target, password];
      }
      const id = await engine.createCertificate({ name, organization, email, file });
      if (file) setFiled({ id, source: { kind: "file", path: file[0], password } });
      else await load(id.id);
      setChosen(id.id);
      go("sign");
    });
  const sign = async (copy: boolean) => {
    if (!current) return;
    let target: string | null = null;
    if (copy) {
      target = await engine.pickSavePath(info.path.replace(/\.pdf$/i, "") + t(" (signé).pdf"));
      if (!target) return;
    }
    await attempt(async () => {
      const source: CertSource = filed?.id.id === current.id ? filed.source : { kind: "store", id: current.id };
      const r = await engine.certSign(
        info.id,
        { page: place.page, field: place.field?.index ?? null, rect: place.rect, source, reason, location, lines, certify, timestamp },
        withDrawn && !!drawn,
        lines.every((l) => STANDARD.test(l)) ? null : textImage(lines),
        target,
      );
      lastUsed = current.id;
      if (stamping) void engine.setPreference(PREF, { service, address: address.trim() }).catch(() => undefined);
      onDone(r.info, r.save);
      toast({ tone: "success", message: certify ? t("« {name} » est certifié et enregistré.", { name: r.info.name }) : t("« {name} » est signé et enregistré.", { name: r.info.name }) });
      onClose();
    });
  };

  const badCreate = !name.trim() || (where === "file" && (password.length < 6 || password !== password2));
  const label = (i: Identity) =>
    [
      i.name,
      i.selfSigned ? t("auto-signée") : t("délivrée par {issuer}", { issuer: i.issuer }),
      i.problem === "expired" ? t("expirée le {date}", { date: day(i.until) }) : i.problem ? signError(i.problem) : t("valable jusqu'au {date}", { date: day(i.until) }),
    ].join(" · ");
  const [, , w, h] = place.rect;

  return (
    <Dialog
      title={view === "create" ? t("Créer une identité numérique") : view === "file" ? t("Ouvrir une identité numérique") : t("Signer avec un certificat")}
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => {
        if (!o && !busy) onClose();
      }}
      footer={(close) =>
        view === "sign" ? (
          <>
            <Button onPress={close} isDisabled={busy}>
              {t("Annuler")}
            </Button>
            <Button onPress={() => void sign(false)} isDisabled={busy || !current || !!current.problem}>
              {t("Signer et remplacer")}
            </Button>
            <Button variant="primary" onPress={() => void sign(true)} isPending={busy} isDisabled={!current || !!current.problem}>
              {t("Signer et enregistrer sous…")}
            </Button>
          </>
        ) : (
          <>
            <Button onPress={() => go("sign")} isDisabled={busy}>
              {t("Retour")}
            </Button>
            {view === "file" ? (
              <Button variant="primary" onPress={() => void openFile()} isPending={busy}>
                {t("Ouvrir")}
              </Button>
            ) : (
              <Button variant="primary" onPress={() => void create()} isPending={busy} isDisabled={badCreate}>
                {t("Créer l'identité")}
              </Button>
            )}
          </>
        )
      }
    >
      <div className="flex flex-col gap-4 text-base" data-cert-sign={view}>
        {error && (
          <p role="alert" className="text-sm text-danger">
            {error}
          </p>
        )}
        {view === "sign" && (
          <>
            <section className="flex flex-col gap-2">
              {all.length > 0 ? (
                // Une identité qui ne peut pas signer reste visible, avec la raison ; « Signer » est alors grisé.
                <RadioGroup label={t("Identité numérique")} value={chosen ?? ""} onChange={setChosen} isDisabled={busy} options={all.map((i) => ({ id: i.id, label: label(i) }))} />
              ) : (
                ids && (
                  <p className="text-muted" data-cert-empty>
                    {t("Aucune identité numérique sur cet ordinateur. Ouvrez un fichier .pfx reçu d'un organisme de certification, ou créez la vôtre.")}
                  </p>
                )
              )}
              <div className="flex flex-wrap gap-2">
                <Button size="sm" onPress={() => void pickFile()} isDisabled={busy}>
                  {t("Fichier .pfx…")}
                </Button>
                <Button size="sm" onPress={() => go("create")} isDisabled={busy}>
                  {t("Créer une identité…")}
                </Button>
              </div>
              {current?.selfSigned && (
                <p className="text-sm text-muted">
                  {t("Une identité auto-signée prouve que le document n'a pas changé depuis la signature, mais pas qui vous êtes : votre destinataire verra « signataire non vérifié » tant qu'il ne l'a pas approuvée.")}
                </p>
              )}
            </section>
            <div className="flex flex-wrap gap-3">
              <TextField label={t("Motif (facultatif)")} value={reason} onChange={setReason} maxLength={120} isDisabled={busy} className="w-56" />
              <TextField label={t("Lieu (facultatif)")} value={location} onChange={setLocation} maxLength={80} isDisabled={busy} className="w-56" />
            </div>
            {drawn && (
              <Checkbox isSelected={withDrawn} onChange={setWithDrawn} isDisabled={busy}>
                {t("Ajouter ma signature dessinée")}
              </Checkbox>
            )}
            <section className="flex flex-col gap-2" data-timestamp>
              <Checkbox isSelected={stamping} onChange={setStamping} isDisabled={busy}>
                {t("Faire attester la date et l'heure par un service sur Internet")}
              </Checkbox>
              {stamping && (
                <div className="flex flex-col gap-2 pl-6">
                  <div className="flex flex-wrap gap-3">
                    <Select
                      label={t("Service d'horodatage")}
                      options={[...SERVICES.map((s) => ({ id: s.id, label: s.name })), { id: "other", label: t("Autre adresse") }]}
                      selectedKey={service}
                      onSelectionChange={(k) => k !== null && setService(String(k))}
                      isDisabled={busy}
                      className="w-48"
                    />
                    {service === "other" && <TextField label={t("Adresse du service")} value={address} onChange={setAddress} maxLength={500} isDisabled={busy} className="w-72" />}
                  </div>
                  {service === "freetsa" && <p className="text-sm text-muted">{t("Windows ne connaît pas FreeTSA : la date sera donnée comme « autorité non vérifiée ».")}</p>}
                  <p className="text-sm text-muted">
                    {t("PDFReader n'envoie à ce service qu'une empreinte de votre signature : ni le document, ni votre nom. Comme pour tout site, il voit votre adresse IP. La date ne dépend plus alors de l'horloge de cet ordinateur.")}
                  </p>
                </div>
              )}
            </section>
            {info.signatureCount === 0 && (
              <section className="flex flex-col gap-2" data-certify>
                <Checkbox isSelected={certifying} onChange={setCertifying} isDisabled={busy}>
                  {t("Certifier le document, en tant qu'auteur")}
                </Checkbox>
                {certifying && (
                  <div className="flex flex-col gap-2 pl-6">
                    <RadioGroup
                      label={t("Ce que les autres pourront faire ensuite")}
                      value={String(level)}
                      onChange={(v) => setLevel(Number(v) as CertifyLevel)}
                      isDisabled={busy}
                      options={[
                        { id: "1", label: t("Rien, pas même signer") },
                        { id: "2", label: t("Remplir les formulaires et signer") },
                        { id: "3", label: t("Remplir les formulaires, signer et commenter") },
                      ]}
                    />
                    <p className="text-sm text-muted">{t("Ce n'est pas un verrou : toute autre modification reste possible, mais elle rend la certification non valide, et cela se voit.")}</p>
                  </div>
                )}
              </section>
            )}
            {current && (
              <section className="flex flex-col gap-1">
                <span className="text-sm font-medium">
                  {place.field ? t("Aperçu, dans le champ « {name} », page {page}", { name: place.field.label, page: place.page + 1 }) : t("Aperçu, page {page}", { page: place.page + 1 })}
                </span>
                <div
                  data-cert-preview
                  className={`flex items-center gap-2 overflow-hidden rounded-sm border border-border bg-page p-2 text-black ${w > h * 1.6 ? "flex-row" : "flex-col"}`}
                  style={{ aspectRatio: `${Math.max(w, 1)} / ${Math.max(h, 1)}`, maxHeight: 130, maxWidth: "100%", alignSelf: "flex-start", height: 130 }}
                >
                  {withDrawn && drawn && <img src={drawn.data} alt="" className="min-h-0 min-w-0 flex-[0.42] object-contain" style={{ maxHeight: "100%", maxWidth: w > h * 1.6 ? "42%" : "100%" }} />}
                  <div className="min-w-0 flex-[0.54] text-xs leading-tight">
                    {lines.map((l, i) => (
                      <div key={i}>{l}</div>
                    ))}
                  </div>
                </div>
              </section>
            )}
            {info.signatureCount > 0 && <Banner tone="info">{t("Ce document est déjà signé : la signature précédente reste valide.")}</Banner>}
          </>
        )}
        {view === "file" && (
          <>
            <p className="break-all">{path.split(/[\\/]/).pop()}</p>
            <TextField label={t("Mot de passe du fichier")} type="password" value={password} onChange={setPassword} onKeyDown={(e) => e.key === "Enter" && void openFile()} isDisabled={busy} className="w-72" autoFocus />
            <p className="text-sm text-muted">{t("L'identité est lue pour cette signature seulement : elle n'est pas installée dans Windows et le mot de passe n'est pas gardé.")}</p>
          </>
        )}
        {view === "create" && (
          <>
            <TextField label={t("Nom")} value={name} onChange={setName} maxLength={64} isDisabled={busy} className="w-72" autoFocus />
            <div className="flex flex-wrap gap-3">
              <TextField label={t("Organisation (facultatif)")} value={organization} onChange={setOrganization} maxLength={64} isDisabled={busy} className="w-56" />
              <TextField label={t("Adresse e-mail (facultatif)")} value={email} onChange={setEmail} maxLength={64} isDisabled={busy} className="w-56" />
            </div>
            <RadioGroup
              label={t("La garder")}
              value={where}
              onChange={(v) => setWhere(v as typeof where)}
              isDisabled={busy}
              options={[
                { id: "windows", label: t("Dans Windows, sur votre compte") },
                { id: "file", label: t("Dans un fichier .pfx protégé par un mot de passe") },
              ]}
            />
            {where === "file" && (
              <div className="flex flex-wrap gap-3">
                <TextField label={t("Mot de passe du fichier")} type="password" value={password} onChange={setPassword} description={t("6 caractères au moins")} isDisabled={busy} className="w-56" />
                <TextField label={t("Confirmer")} type="password" value={password2} onChange={setPassword2} isDisabled={busy} className="w-56" />
              </div>
            )}
            <p className="text-sm text-muted">{t("Identité auto-signée, valable cinq ans. Ces renseignements seront visibles dans chaque document signé.")}</p>
          </>
        )}
      </div>
    </Dialog>
  );
}
