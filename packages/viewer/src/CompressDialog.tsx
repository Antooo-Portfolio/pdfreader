/** Phase 2, « Compresser » : ce qui prend de la place dans le fichier, puis réduction (images réduites et réencodées
 *  selon le niveau choisi ou des réglages précis, doublons et restes retirés), dans une copie ou à la place du fichier. */
import { t, Banner, Button, Checkbox, Dialog, msg, NumberField, RadioGroup, Slider, Spinner, useToast } from "@pdfreader/ui";
import { useEffect, useState } from "react";
import type { CompressOptions, DocInfo, EngineClient, SaveResult, SpaceAudit, SpaceKind } from "./engine";

type Level = "screen" | "standard" | "print" | "lossless" | "custom";

const KINDS: Record<SpaceKind, string> = {
  images: msg("Images"),
  fonts: msg("Polices"),
  content: msg("Texte et dessins des pages"),
  annots: msg("Commentaires et formulaires"),
  attachments: msg("Pièces jointes"),
  tags: msg("Balises d'accessibilité"),
  metadata: msg("Métadonnées et vignettes"),
  leftovers: msg("Anciennes versions, restes inutilisés"),
  structure: msg("Structure du fichier"),
};

/** Réglages du niveau « Personnalisé ». */
interface Custom {
  shrink: boolean;
  dpi: number;
  quality: number;
  gray: boolean;
  private: boolean;
  tags: boolean;
  attachments: boolean;
}
const CUSTOM: Custom = { shrink: true, dpi: 150, quality: 75, gray: false, private: true, tags: false, attachments: false };

const LEVELS: Record<Exclude<Level, "custom">, CompressOptions> = {
  screen: { images: { dpi: 96, quality: 60 } },
  standard: { images: { dpi: 150, quality: 75 } },
  print: { images: { dpi: 300, quality: 85 } },
  lossless: { images: null },
};

/** Taille lisible : « 12,4 Mo », « 830 Ko ». */
export function sizeLabel(bytes: number): string {
  const fmt = (n: number) => n.toLocaleString(undefined, { maximumFractionDigits: n < 10 ? 1 : 0 });
  if (bytes >= 1024 * 1024) return t("{n} Mo", { n: fmt(bytes / (1024 * 1024)) });
  return t("{n} Ko", { n: fmt(Math.max(1, bytes / 1024)) });
}

export function CompressDialog({
  engine,
  info,
  onDone,
  onClose,
}: {
  engine: EngineClient;
  info: DocInfo;
  /** Fichier compressé enregistré et rouvert dans cet onglet. */
  onDone: (info: DocInfo, save: SaveResult) => void;
  onClose: () => void;
}) {
  const toast = useToast();
  const [level, setLevel] = useState<Level>("standard");
  const [busy, setBusy] = useState(false);
  const [custom, setCustom] = useState(CUSTOM);
  const set = (patch: Partial<Custom>) => setCustom((c) => ({ ...c, ...patch }));
  const [audit, setAudit] = useState<SpaceAudit | string | null>(null);
  useEffect(() => {
    let left = false;
    engine.audit(info.id).then(
      (a) => !left && setAudit(a),
      (e) => !left && setAudit(String(e)),
    );
    return () => {
      left = true;
    };
  }, [engine, info.id]);
  const bytes = (kind: SpaceKind) => (audit && typeof audit !== "string" ? (audit.parts.find((p) => p.kind === kind)?.bytes ?? 0) : 0);
  const options = (): CompressOptions => {
    if (level !== "custom") return LEVELS[level];
    const { shrink, dpi, quality, ...rest } = custom;
    return { ...rest, attachments: rest.attachments && bytes("attachments") > 0, images: shrink ? { dpi, quality } : null };
  };

  const run = async (copy: boolean) => {
    let path: string | null = null;
    if (copy) {
      path = await engine.pickSavePath(info.path.replace(/\.pdf$/i, "") + t(" (compressé).pdf"));
      if (!path) return;
    }
    setBusy(true);
    try {
      const r = await engine.compress(info.id, options(), path);
      onDone(r.info, r.save);
      const gain = r.report.before > 0 ? Math.round((1 - r.report.after / r.report.before) * 100) : 0;
      toast({
        tone: "success",
        message:
          gain > 0
            ? t("« {name} » : {before} → {after} (−{gain} %).", { name: r.info.name, before: sizeLabel(r.report.before), after: sizeLabel(r.report.after), gain })
            : t("« {name} » : {before} → {after}.", { name: r.info.name, before: sizeLabel(r.report.before), after: sizeLabel(r.report.after) }),
      });
      onClose();
    } catch (e) {
      const m = String(e);
      toast({
        tone: m.includes("no_gain") ? "info" : "error",
        message: m.includes("no_gain")
          ? t("Ce document est déjà compact : la compression n'apporterait rien. Le fichier n'a pas été modifié.")
          : m.includes("encrypted")
            ? t("Ce document est protégé par mot de passe : retirez d'abord la protection, compressez, puis protégez-le de nouveau.")
            : m.includes("file_changed")
              ? t("Le fichier a été modifié par un autre programme. Utilisez « Copie compressée… » pour ne rien perdre.")
              : m.includes("file_locked")
                ? t("Le fichier est ouvert dans un autre programme.")
                : t("La compression a échoué : {detail}", { detail: m }),
      });
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog
      title={t("Réduire la taille du fichier")}
      size="lg"
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => {
        if (!o && !busy) onClose();
      }}
      footer={(close) => (
        <>
          <Button onPress={close} isDisabled={busy}>
            {t("Annuler")}
          </Button>
          <Button onPress={() => void run(false)} isDisabled={busy}>
            {t("Compresser et remplacer")}
          </Button>
          <Button variant="primary" onPress={() => void run(true)} isPending={busy}>
            {t("Copie compressée…")}
          </Button>
        </>
      )}
    >
      <div className="flex flex-col gap-4 text-base" data-compress>
        {info.signatureCount > 0 && <Banner tone="warning">{t("Ce document est signé : le fichier sera réécrit et sa signature numérique ne sera plus valide. Gardez l'original.")}</Banner>}
        <RadioGroup
          label={t("Niveau")}
          value={level}
          onChange={(v) => setLevel(v as Level)}
          isDisabled={busy}
          options={[
            { id: "screen", label: t("Écran : le plus léger, pour l'envoyer par e-mail (images à 96 ppp)") },
            { id: "standard", label: t("Standard : bon compromis (images à 150 ppp)") },
            { id: "print", label: t("Impression : qualité préservée (images à 300 ppp)") },
            { id: "lossless", label: t("Sans perte : images inchangées, doublons et restes retirés") },
            { id: "custom", label: t("Personnalisé…") },
          ]}
        />
        {level === "custom" && (
          <div className="flex flex-col gap-2 rounded-md border border-border bg-surface p-3" data-compress-custom>
            <Checkbox isSelected={custom.shrink} onChange={(shrink) => set({ shrink })} isDisabled={busy}>
              {t("Réduire les images trop fines")}
            </Checkbox>
            {custom.shrink && (
              <div className="flex flex-wrap items-end gap-x-6 gap-y-2 pl-6">
                <NumberField label={t("Résolution maximale (ppp)")} size="md" value={custom.dpi} minValue={36} maxValue={1200} step={1} onChange={(dpi) => Number.isFinite(dpi) && set({ dpi })} isDisabled={busy} className="w-44" />
                <Slider label={t("Qualité des photos")} value={custom.quality} minValue={20} maxValue={100} step={5} unit=" %" onChange={(quality) => set({ quality: quality as number })} isDisabled={busy} className="max-w-56" />
              </div>
            )}
            <Checkbox isSelected={custom.gray} onChange={(gray) => set({ gray })} isDisabled={busy}>
              {t("Passer les photos en niveaux de gris")}
            </Checkbox>
            <Checkbox isSelected={custom.private} onChange={(v) => set({ private: v })} isDisabled={busy}>
              {t("Retirer les vignettes et les données d'autres logiciels")}
            </Checkbox>
            {bytes("attachments") > 0 && (
              <Checkbox isSelected={custom.attachments} onChange={(attachments) => set({ attachments })} isDisabled={busy}>
                {t("Retirer les pièces jointes ({size})", { size: sizeLabel(bytes("attachments")) })}
              </Checkbox>
            )}
            {bytes("tags") > 0 && (
              <Checkbox isSelected={custom.tags} onChange={(tags) => set({ tags })} isDisabled={busy}>
                {t("Retirer les balises d'accessibilité ({size})", { size: sizeLabel(bytes("tags")) })}
              </Checkbox>
            )}
            {custom.tags && bytes("tags") > 0 && <p className="pl-6 text-sm text-muted">{t("Sans elles, un lecteur d'écran ne connaît plus les titres, l'ordre de lecture ni la description des images.")}</p>}
          </div>
        )}
        <p className="text-sm text-muted">
          {t("Les images plus fines que nécessaire sont réduites et réencodées en JPEG ; le texte et les dessins restent nets. Les modifications en cours sont incluses.")}
        </p>
        <SpaceReport audit={audit} />
      </div>
    </Dialog>
  );
}

/** Ce qui prend de la place, du plus lourd au plus léger. */
function SpaceReport({ audit }: { audit: SpaceAudit | string | null }) {
  const share = (n: number, total: number) => (n / Math.max(1, total)) * 100;
  const percent = (n: number) => (n < 1 ? t("moins de 1 %") : `${Math.round(n)} %`);
  return (
    <section className="flex flex-col gap-3 border-t border-border pt-4" aria-label={t("Ce qui prend de la place")} data-space={audit === null ? "reading" : typeof audit === "string" ? "failed" : "done"}>
      <h3 className="font-semibold">
        {t("Ce qui prend de la place")}
        {audit && typeof audit !== "string" && <span className="font-normal text-muted"> · {t("{size} en tout", { size: sizeLabel(audit.total) })}</span>}
      </h3>
      {audit === null && <Spinner label={t("Mesure du fichier…")} />}
      {typeof audit === "string" && (
        <p className="text-sm text-muted">
          {audit.includes("encrypted")
            ? t("Le contenu d'un document protégé par mot de passe ne peut pas être mesuré.")
            : audit.includes("too_big")
              ? t("Ce fichier est trop gros pour être mesuré.")
              : t("Ce fichier n'a pas pu être mesuré.")}
        </p>
      )}
      {audit && typeof audit !== "string" && (
        <>
          <ul className="flex flex-col gap-1.5">
            {audit.parts.map((p) => (
              <li key={p.kind} data-part={p.kind} className="grid grid-cols-[minmax(0,15rem)_minmax(3rem,1fr)_4.5rem_6rem] items-center gap-3 text-sm">
                <span className="truncate">
                  {t(KINDS[p.kind])}
                  {p.count > 0 && <span className="text-muted"> ({p.count})</span>}
                </span>
                <span aria-hidden className="h-2 rounded-xs bg-surface-hover">
                  <span className="block h-full min-w-0.5 rounded-xs bg-accent" style={{ width: `${share(p.bytes, audit.total)}%` }} />
                </span>
                <span className="text-right tabular-nums">{sizeLabel(p.bytes)}</span>
                <span className="text-right text-muted tabular-nums">{percent(share(p.bytes, audit.total))}</span>
              </li>
            ))}
          </ul>
          {audit.images.length > 0 && (
            <div className="flex flex-col gap-1 text-sm">
              <h4 className="font-medium">{t("Images les plus lourdes")}</h4>
              <ul className="flex flex-col gap-0.5" data-space-images>
                {audit.images.map((i, n) => (
                  <li key={n} className="flex flex-wrap gap-x-3 tabular-nums">
                    <span>{sizeLabel(i.bytes)}</span>
                    <span className="text-muted">
                      {[i.page === null ? null : t("page {page}", { page: i.page + 1 }), t("{width} × {height} pixels", { width: i.width, height: i.height }), i.dpi ? t("{dpi} ppp", { dpi: i.dpi }) : null].filter(Boolean).join(" · ")}
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          )}
          <p className="text-sm text-muted">{t("Mesuré dans le fichier tel qu'il est enregistré.")}</p>
        </>
      )}
    </section>
  );
}
