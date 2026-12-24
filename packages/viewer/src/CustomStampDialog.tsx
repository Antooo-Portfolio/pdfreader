/** « Tampons personnalisés » : un texte (avec des lignes plus petites dessous) ou une image, sa
 *  couleur, sa taille et son cadre. Les champs {nom}, {date}, {heure} et {fichier} sont remplis au
 *  moment où l'on pose le tampon. Gardés sur cet ordinateur. */
import { t, Button, Checkbox, ColorSwatches, Dialog, locale, msg, NumberField, RadioGroup } from "@pdfreader/ui";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { fromHex, toHex } from "./annot";
import type { CustomStamp } from "./engine";
import { imageToPng } from "./FillTools";

const CM = 72 / 2.54;

/** Couleurs d'encre : assez foncées pour se lire sur du papier (les mêmes que les tampons prédéfinis). */
const INKS = [
  { id: "red", name: msg("Rouge"), value: "#be1e2d" },
  { id: "green", name: msg("Vert"), value: "#16783c" },
  { id: "blue", name: msg("Bleu"), value: "#1f4e9e" },
  { id: "purple", name: msg("Violet"), value: "#6b3fa0" },
  { id: "black", name: msg("Noir"), value: "#16181c" },
];

/** Champs d'un tampon : leur nom français est gardé dans le fichier, l'anglais est compris aussi. */
const FIELDS = [
  { fr: "{nom}", en: "{name}", label: msg("Mon nom") },
  { fr: "{date}", en: "{date}", label: msg("Date") },
  { fr: "{heure}", en: "{time}", label: msg("Heure") },
  { fr: "{fichier}", en: "{file}", label: msg("Nom du fichier") },
];
const field = (f: (typeof FIELDS)[number]) => (locale().startsWith("fr") ? f.fr : f.en);

/** Remplace les champs d'un texte de tampon par leur valeur du moment. */
export function fillStamp(text: string, author: string, file: string, now = new Date()): string {
  const values = [
    author,
    now.toLocaleDateString(locale(), { day: "numeric", month: "long", year: "numeric" }),
    now.toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" }),
    file,
  ];
  // Un seul passage : un nom de fichier qui contient « {date} » reste tel quel.
  return text.replace(/\{[a-z]+\}/g, (m) => values[FIELDS.findIndex((f) => f.fr === m || f.en === m)] ?? m);
}

function blank(): CustomStamp {
  const [name, date] = FIELDS;
  return { id: "", text: "", details: `${field(name!)} · ${field(date!)}`, color: [190, 30, 45], size: 18, frame: true, image: null };
}

const inputClass = "focus-ring w-full rounded-md border border-border-input bg-bg px-2.5 text-base font-normal";

export function CustomStampDialog({
  stamp,
  author,
  file,
  onSave,
  onClose,
}: {
  /** Tampon à modifier ; absent : nouveau. */
  stamp?: CustomStamp;
  author: string;
  file: string;
  onSave: (s: CustomStamp) => Promise<void>;
  onClose: () => void;
}) {
  const [s, setS] = useState<CustomStamp>(() => stamp ?? blank());
  const [picture, setPicture] = useState(!!stamp?.image);
  // Taille gardée séparément : des points pour un texte, des centimètres pour une image.
  const [textSize, setTextSize] = useState(stamp && !stamp.image ? stamp.size : 18);
  const [width, setWidth] = useState(stamp?.image ? Math.round((stamp.size / CM) * 10) / 10 : 4);
  const [chosen, setChosen] = useState<File | null>(null);
  const [removeWhite, setRemoveWhite] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const textRef = useRef<HTMLInputElement>(null);
  const detailsRef = useRef<HTMLTextAreaElement>(null);
  const last = useRef<"text" | "details">("details");

  useEffect(() => {
    if (!chosen) return;
    let live = true;
    setError(null);
    imageToPng(chosen, removeWhite)
      .then((image) => {
        if (!live) return;
        if (!image) return setError(t("Cette image est vide."));
        // Sans nom donné, celui du fichier.
        setS((o) => ({ ...o, image, text: o.text.trim() ? o.text : chosen.name.replace(/\.[^.]+$/, "").slice(0, 60) }));
      })
      .catch(() => live && setError(t("Cette image n'a pas pu être lue.")));
    return () => {
      live = false;
    };
  }, [chosen, removeWhite]);

  const write = (key: "text" | "details", v: string) => {
    last.current = key;
    setS((o) => ({ ...o, [key]: v }));
  };

  /** Ajoute un champ à l'endroit du curseur (dans les détails, pour une image). */
  const insert = (token: string) => {
    const key = picture ? "details" : last.current;
    const el = key === "text" ? textRef.current : detailsRef.current;
    const v = s[key];
    const from = el?.selectionStart ?? v.length;
    const to = el?.selectionEnd ?? from;
    setS({ ...s, [key]: v.slice(0, from) + token + v.slice(to) });
    requestAnimationFrame(() => {
      el?.focus();
      el?.setSelectionRange(from + token.length, from + token.length);
    });
  };

  const result: CustomStamp = { ...s, text: s.text.trim(), details: s.details.trim(), size: picture ? width * CM : textSize, image: picture ? s.image : null };
  const ready = !!result.text && (!picture || !!result.image);

  return (
    <Dialog
      title={stamp ? t("Modifier le tampon") : t("Créer un tampon")}
      size="md"
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => !o && !busy && onClose()}
      footer={(close) => (
        <>
          <Button onPress={close} isDisabled={busy}>
            {t("Annuler")}
          </Button>
          <Button
            variant="primary"
            isDisabled={!ready || busy}
            isPending={busy}
            onPress={async () => {
              setBusy(true);
              setError(null);
              try {
                await onSave(result);
                onClose();
              } catch (e) {
                setBusy(false);
                setError(String(e).includes("too_many_stamps") ? t("Vous avez déjà 100 tampons : supprimez-en un d'abord.") : t("L'enregistrement a échoué ({detail}).", { detail: String(e) }));
              }
            }}
          >
            {t("Enregistrer")}
          </Button>
        </>
      )}
    >
      <div className="flex flex-col gap-4 text-base" data-custom-stamp>
        <RadioGroup
          label={t("Contenu du tampon")}
          value={picture ? "image" : "text"}
          onChange={(v) => setPicture(v === "image")}
          isDisabled={busy}
          options={[
            { id: "text", label: t("Texte") },
            { id: "image", label: t("Image") },
          ]}
        />
        {picture && (
          <div className="flex flex-col gap-2">
            <label className="flex flex-col gap-1 text-sm font-medium">
              {s.image ? t("Changer d'image") : t("Image (PNG, JPEG…)")}
              <input type="file" accept="image/png,image/jpeg,image/webp,image/bmp,image/gif" onChange={(e) => setChosen(e.target.files?.[0] ?? null)} className="text-sm font-normal" />
            </label>
            {chosen && (
              <Checkbox isSelected={removeWhite} onChange={setRemoveWhite} isDisabled={busy}>
                {t("Rendre le fond blanc transparent")}
              </Checkbox>
            )}
          </div>
        )}
        <label className="flex flex-col gap-1 text-sm font-medium">
          {picture ? t("Nom du tampon") : t("Texte")}
          <input ref={textRef} value={s.text} maxLength={60} autoFocus={!picture} disabled={busy} onFocus={() => (last.current = "text")} onChange={(e) => write("text", e.target.value)} className={`${inputClass} h-(--control-md)`} />
        </label>
        <div className="flex flex-col gap-2">
          <label className="flex flex-col gap-1 text-sm font-medium">
            {t("Lignes dessous (facultatif, 5 au plus)")}
            <textarea ref={detailsRef} value={s.details} rows={2} maxLength={500} disabled={busy} onFocus={() => (last.current = "details")} onChange={(e) => write("details", e.target.value)} className={`${inputClass} resize-none py-1.5`} />
          </label>
          <div className="flex flex-wrap items-center gap-2" role="group" aria-label={t("Ajouter un champ")}>
            <span className="text-sm text-muted">{t("Ajouter :")}</span>
            {FIELDS.map((f) => (
              <Button key={f.fr} size="sm" onPress={() => insert(field(f))} isDisabled={busy}>
                {t(f.label)}
              </Button>
            ))}
          </div>
          <p className="text-sm text-muted">{t("Ces champs sont remplis au moment où vous posez le tampon.")}</p>
        </div>
        <div className="flex flex-wrap items-end gap-5">
          {picture ? (
            <NumberField label={t("Largeur de l'image")} value={width} minValue={1} maxValue={20} step={0.5} onChange={(v) => Number.isFinite(v) && setWidth(v)} isDisabled={busy} className="w-36" suffix="cm" />
          ) : (
            <NumberField label={t("Taille du texte")} value={textSize} minValue={8} maxValue={72} onChange={(v) => Number.isFinite(v) && setTextSize(v)} isDisabled={busy} className="w-36" suffix="pt" />
          )}
          <div className="flex flex-col gap-1.5">
            <span className="text-sm font-medium">{t("Couleur")}</span>
            <ColorSwatches
              aria-label={t("Couleur du tampon")}
              colors={INKS}
              value={toHex(s.color)}
              onChange={(c) => {
                const rgb = fromHex(c.toString("hex"));
                if (rgb) setS((o) => ({ ...o, color: rgb }));
              }}
            />
          </div>
          <Checkbox isSelected={s.frame} onChange={(frame) => setS({ ...s, frame })} isDisabled={busy} className="mb-1.5">
            {t("Cadre")}
          </Checkbox>
        </div>
        <Preview stamp={result} author={author} file={file} />
        {error && (
          <p className="text-sm text-danger" role="alert">
            {error}
          </p>
        )}
      </div>
    </Dialog>
  );
}

/** Aperçu aux proportions du tampon posé (voir `draw_stamp` du moteur), réduit pour tenir. */
function Preview({ stamp: s, author, file }: { stamp: CustomStamp; author: string; file: string }) {
  const box = useRef<HTMLDivElement>(null);
  const inner = useRef<HTMLDivElement>(null);
  const [scale, setScale] = useState(1);
  const k = s.image ? 1 : s.size / 18;
  const color = toHex(s.color);
  const details = fillStamp(s.details, author, file)
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean)
    .slice(0, 5);
  const text = fillStamp(s.text, author, file);
  // 1 point = 4/3 pixel, moins s'il le faut pour tenir dans le cadre.
  useLayoutEffect(() => {
    const fit = () => {
      if (!box.current || !inner.current) return;
      setScale(Math.min(4 / 3, (box.current.clientWidth - 24) / Math.max(1, inner.current.offsetWidth), (box.current.clientHeight - 24) / Math.max(1, inner.current.offsetHeight)));
    };
    fit();
    const o = new ResizeObserver(fit);
    if (inner.current) o.observe(inner.current);
    return () => o.disconnect();
  }, []);
  return (
    <div ref={box} role="group" aria-label={t("Aperçu du tampon")} className="grid h-36 shrink-0 place-items-center overflow-hidden rounded-md border border-border bg-page">
      <div
        ref={inner}
        data-stamp-preview
        className="relative flex w-max flex-col items-center text-center whitespace-nowrap"
        style={{
          transform: `scale(${scale})`,
          padding: s.frame ? 8 * k : 1,
          color,
          fontFamily: "Helvetica, Arial, sans-serif",
          boxShadow: s.frame ? `0 0 0 ${k}px ${color}, inset 0 0 0 ${k}px ${color}` : undefined,
          borderRadius: 5 * k,
        }}
      >
        {s.frame && <span aria-hidden className="absolute" style={{ inset: 2.6 * k, border: `${0.75 * k}px solid ${color}`, borderRadius: 3 * k }} />}
        {s.image ? <img src={s.image} alt={s.text} style={{ width: s.size, maxWidth: "none" }} /> : <span style={{ fontSize: 18 * k, lineHeight: `${18 * k}px`, fontWeight: 700 }}>{text || " "}</span>}
        {details.map((d, i) => (
          <span key={i} style={{ fontSize: 8 * k, lineHeight: `${11 * k}px` }}>
            {d}
          </span>
        ))}
      </div>
    </div>
  );
}
