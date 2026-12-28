import { t, Button, Checkbox, Dialog, msg, NumberField, RadioGroup, Select, useToast } from "@pdfreader/ui";
import { useState } from "react";
import type { ClipboardContent, CreatedPdf, EngineClient, NewPdf } from "./engine";

/** Formats de page proposés, en points (portrait). */
const FORMATS = [
  { id: "a4", label: msg("A4 (21 × 29,7 cm)"), size: [595.28, 841.89] },
  { id: "a3", label: msg("A3 (29,7 × 42 cm)"), size: [841.89, 1190.55] },
  { id: "a5", label: msg("A5 (14,8 × 21 cm)"), size: [419.53, 595.28] },
  { id: "letter", label: msg("Lettre US (21,6 × 27,9 cm)"), size: [612, 792] },
  { id: "legal", label: msg("Légal US (21,6 × 35,6 cm)"), size: [612, 1008] },
] as const;
type Format = (typeof FORMATS)[number]["id"];

export const american = () => navigator.language === "en-US" || navigator.language === "en-CA";
/** Marge des pages de texte : 2 cm. */
const TEXT_MARGIN = 56.7;
export const MAX_TEXT = 1_000_000;
/** Écritures de droite à gauche, ou dont les lettres changent de forme : pas encore mises en forme. */
const COMPLEX = /[\u0590-\u08ff\u0900-\u0dff\ufb1d-\ufdff\ufe70-\ufefc]/;

export function usePageFormat() {
  const [format, setFormat] = useState<Format>(() => (american() ? "letter" : "a4"));
  const [landscape, setLandscape] = useState(false);
  const [w, h] = FORMATS.find((f) => f.id === format)?.size ?? FORMATS[0].size;
  return { format, setFormat, landscape, setLandscape, width: landscape ? h : w, height: landscape ? w : h };
}

export function PageFormat({ page: p, isDisabled }: { page: ReturnType<typeof usePageFormat>; isDisabled: boolean }) {
  return (
    <>
      <Select label={t("Format des pages")} options={FORMATS.map((f) => ({ id: f.id, label: t(f.label) }))} selectedKey={p.format} onSelectionChange={(k) => setFormatFrom(k, p.setFormat)} isDisabled={isDisabled} className="w-60" />
      <Select
        label={t("Orientation")}
        options={[
          { id: "portrait", label: t("Portrait") },
          { id: "landscape", label: t("Paysage") },
        ]}
        selectedKey={p.landscape ? "landscape" : "portrait"}
        onSelectionChange={(k) => p.setLandscape(k === "landscape")}
        isDisabled={isDisabled}
        className="w-36"
      />
    </>
  );
}

function setFormatFrom(k: React.Key | null, set: (f: Format) => void) {
  const f = FORMATS.find((x) => x.id === k);
  if (f) set(f.id);
}

function officeFailure(code: string, detail: string) {
  const why =
    code === "office_password"
      ? t("Ce fichier est protégé par un mot de passe. Ouvrez-le dans son logiciel, enregistrez-en une copie sans mot de passe, puis recommencez avec elle.")
      : code === "office_read"
        ? t("Ce fichier n'a pas pu être lu : il a peut-être été déplacé ou supprimé.")
        : code === "office_start"
          ? t("Le logiciel de conversion n'a pas pu démarrer. Ouvrez-le une fois vous-même pour voir s'il demande quelque chose.")
          : code === "office_open"
            ? t("Le logiciel n'a pas pu ouvrir ce fichier : il est abîmé, ou protégé par un mot de passe.")
            : code === "office_busy"
              ? t("Une conversion est déjà en cours.")
              : t("Le logiciel n'a pas pu en faire un PDF : le document est peut-être vide.");
  // Sans explication du logiciel, il ne reste qu'un code, qui n'aiderait pas.
  return detail && !/0x[0-9a-f]{8}/i.test(detail) ? `${why} ${t("Il répond : « {detail} »", { detail })}` : why;
}

/** Demande où enregistrer, crée le fichier, dit ce qui s'est passé ; `onDone` reçoit son chemin.
 *  `explain` : explication propre à une source, ou `null`. */
export function useCreate(engine: EngineClient, onDone: (path: string | null) => void, explain?: (error: string) => string | null) {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const create = async (content: NewPdf | ((path: string) => Promise<CreatedPdf>), suggested: string) => {
    setError(null);
    const path = await engine.pickSavePath(suggested);
    if (!path) return;
    setBusy(true);
    try {
      const r = await (typeof content === "function" ? content(path) : engine.createPdf(content, path));
      const name = path.split(/[\\/]/).pop() ?? path;
      toast({ tone: "success", message: r.pages === 1 ? t("« {name} » créé (1 page).", { name }) : t("« {name} » créé ({count} pages).", { name, count: r.pages }) });
      if (r.missing) toast({ tone: "info", message: t("Aucune police de cet ordinateur ne contient certains caractères ({count}) : ils sont remplacés par « ? ».", { count: r.missing }) });
      onDone(path);
    } catch (e) {
      const m = String(e);
      setBusy(false);
      if (m.includes("cancelled")) return;
      const known = explain?.(m);
      if (known) return setError(known);
      const [, code, detail] = /(office_\w+)(?: : (.*))?/s.exec(m) ?? [];
      if (code) return setError(officeFailure(code, detail ?? ""));
      setError(
        m.includes("text_too_long")
          ? t("Ce texte est trop long (1 million de caractères au plus).")
          : m.includes("image_unreadable")
            ? t("Cette image n'a pas pu être lue.")
            : m.includes("file_locked")
              ? t("Ce fichier est ouvert dans un autre programme : fermez-le ou choisissez un autre nom.")
              : t("Le PDF n'a pas pu être créé : {detail}", { detail: m }),
      );
    }
  };
  return { busy, error, create };
}

export const Failure = ({ error }: { error: string | null }) =>
  error && (
    <p className="text-sm text-danger" role="alert">
      {error}
    </p>
  );

/** Créer un PDF fait de pages blanches. */
export function BlankPdfDialog({ engine, onDone }: { engine: EngineClient; onDone: (path: string | null) => void }) {
  const page = usePageFormat();
  const [count, setCount] = useState(1);
  const { busy, error, create } = useCreate(engine, onDone);
  return (
    <Dialog
      title={t("Créer un PDF vierge")}
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => !o && !busy && onDone(null)}
      footer={(close) => (
        <>
          <Button onPress={close} isDisabled={busy}>
            {t("Annuler")}
          </Button>
          <Button variant="primary" isPending={busy} onPress={() => void create({ kind: "blank", count, width: page.width, height: page.height }, t("Document vierge.pdf"))}>
            {t("Créer le PDF…")}
          </Button>
        </>
      )}
    >
      <div className="flex flex-col gap-4 text-base" data-create-pdf>
        <div className="flex flex-wrap items-end gap-4">
          <PageFormat page={page} isDisabled={busy} />
          <NumberField label={t("Nombre de pages")} size="md" value={count} minValue={1} maxValue={500} onChange={(v) => Number.isFinite(v) && setCount(v)} isDisabled={busy} className="w-36" />
        </div>
        <Failure error={error} />
      </div>
    </Dialog>
  );
}

type Family = "sans" | "serif" | "mono";
const FAMILIES: { id: Family; label: string; css: string }[] = [
  { id: "sans", label: msg("Sans empattements (Arial)"), css: "Arial, sans-serif" },
  { id: "serif", label: msg("Avec empattements (Times New Roman)"), css: "'Times New Roman', serif" },
  { id: "mono", label: msg("Largeur fixe (Courier New)"), css: "'Courier New', monospace" },
];

/** Créer un PDF depuis le texte ou l'image du presse-papiers. */
export function ClipboardPdfDialog({ engine, content, onDone }: { engine: EngineClient; content: ClipboardContent; onDone: (path: string | null) => void }) {
  const { image } = content;
  const [picture, setPicture] = useState(content.text === null);
  const [text, setText] = useState(content.text ?? "");
  const [family, setFamily] = useState<Family>("sans");
  const [size, setSize] = useState(11);
  const [imageSize, setImageSize] = useState<"a4" | "letter" | "image">(() => (american() ? "letter" : "a4"));
  const [margins, setMargins] = useState(true);
  const page = usePageFormat();
  const { busy, error, create } = useCreate(engine, onDone);
  const ready = picture ? !!image : text.trim().length > 0;
  const run = () =>
    create(
      picture
        ? { kind: "image", page: { size: { kind: imageSize }, margin: margins && imageSize !== "image" ? 28.35 : 0 } }
        : { kind: "text", text, page: { width: page.width, height: page.height, margin: TEXT_MARGIN, family, size } },
      t("Presse-papiers.pdf"),
    );
  return (
    <Dialog
      title={t("Créer un PDF depuis le presse-papiers")}
      size="lg"
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => !o && !busy && onDone(null)}
      footer={(close) => (
        <>
          <Button onPress={close} isDisabled={busy}>
            {t("Annuler")}
          </Button>
          <Button variant="primary" isPending={busy} isDisabled={!ready} onPress={() => void run()}>
            {t("Créer le PDF…")}
          </Button>
        </>
      )}
    >
      <div className="flex flex-col gap-4 text-base" data-create-pdf>
        {image && content.text !== null && (
          <RadioGroup
            label={t("Le presse-papiers contient du texte et une image")}
            value={picture ? "image" : "text"}
            onChange={(v) => setPicture(v === "image")}
            isDisabled={busy}
            options={[
              { id: "text", label: t("Utiliser le texte") },
              { id: "image", label: t("Utiliser l'image") },
            ]}
          />
        )}
        {picture && image ? (
          <>
            <div className="grid h-72 shrink-0 place-items-center overflow-hidden rounded-md border border-border bg-page p-3">
              <img src={image.preview} alt={t("Image du presse-papiers, {width} × {height} pixels", { width: image.width, height: image.height })} className="max-h-64 max-w-full object-contain shadow-raised" />
            </div>
            <div className="flex flex-wrap items-end gap-4">
              <Select
                label={t("Page")}
                options={[
                  { id: "a4", label: t("A4 (dans le sens de l'image)") },
                  { id: "letter", label: t("Lettre US (dans le sens de l'image)") },
                  { id: "image", label: t("Taille de l'image") },
                ]}
                selectedKey={imageSize}
                onSelectionChange={(k) => (k === "a4" || k === "letter" || k === "image") && setImageSize(k)}
                isDisabled={busy}
                className="w-72"
              />
              <Checkbox isSelected={margins && imageSize !== "image"} onChange={setMargins} isDisabled={busy || imageSize === "image"} className="mb-1.5">
                {t("Marges de 1 cm")}
              </Checkbox>
            </div>
          </>
        ) : (
          <>
            <label className="flex flex-col gap-1 text-sm font-medium">
              {t("Texte (vous pouvez le corriger)")}
              <textarea
                value={text}
                rows={12}
                disabled={busy}
                onChange={(e) => setText(e.target.value)}
                className="focus-ring w-full resize-none rounded-md border border-border-input bg-bg px-2.5 py-2 text-base font-normal"
                style={{ fontFamily: FAMILIES.find((f) => f.id === family)?.css }}
              />
            </label>
            {COMPLEX.test(text) && <p className="text-sm text-muted">{t("Les écritures de droite à gauche (arabe, hébreu) et celles dont les lettres se lient (hindi…) ne seront pas mises en forme correctement.")}</p>}
            {text.length > MAX_TEXT && <p className="text-sm text-danger">{t("Ce texte est trop long (1 million de caractères au plus).")}</p>}
            <div className="flex flex-wrap items-end gap-4">
              <Select label={t("Police")} options={FAMILIES.map((f) => ({ id: f.id, label: t(f.label) }))} selectedKey={family} onSelectionChange={(k) => setFamily(FAMILIES.find((f) => f.id === k)?.id ?? "sans")} isDisabled={busy} className="w-80" />
              <NumberField label={t("Taille du texte")} size="md" value={size} minValue={6} maxValue={36} onChange={(v) => Number.isFinite(v) && setSize(v)} isDisabled={busy} className="w-36" suffix="pt" />
            </div>
            <div className="flex flex-wrap items-end gap-4">
              <PageFormat page={page} isDisabled={busy} />
            </div>
            <p className="text-sm text-muted">{t("Seul le texte est repris : le gras, les couleurs, les tableaux et les images de l'original sont perdus.")}</p>
          </>
        )}
        <Failure error={error} />
      </div>
    </Dialog>
  );
}
