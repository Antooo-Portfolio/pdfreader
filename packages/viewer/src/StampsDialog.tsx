/** Phase 2, « Filigrane, fond, en-têtes et pieds de page » : filigrane transparent (texte ou image,
 *  diagonal ou horizontal, devant ou derrière la page), fond de page (couleur ou image), en-tête et pied de page à gauche, au centre et à droite, avec numéros de page,
 *  nombre de pages, date et nom du fichier ; pages choisies, premier numéro. Appliquer de nouveau
 *  remplace l'ancien jeu ; « Retirer » enlève tout. Annulable (Ctrl+Z dans la notification). */
import { t, Button, Checkbox, ColorSwatches, Dialog, locale, NumberField, RadioGroup, Slider, TextField, useToast } from "@pdfreader/ui";
import { useEffect, useRef, useState } from "react";
import { fromHex, toHex } from "./annot";
import type { DocInfo, EngineClient, PageBackground, Rgb, StampConfig, StampsResult, Watermark } from "./engine";
import { rangesLabel } from "./OrganizeView";
import { parseRange } from "./prefs";

const MM = 72 / 25.4;
type Slot = "hl" | "hc" | "hr" | "fl" | "fc" | "fr";

/** Réglage proposé la première fois : numéros de page en bas au centre. */
function defaults(): StampConfig {
  return {
    watermark: null,
    background: null,
    header: { left: "", center: "", right: "" },
    footer: { left: "", center: t("Page {page} sur {pages}"), right: "" },
    size: 10,
    color: [0, 0, 0],
    margin: Math.round(10 * MM),
    pages: [],
    firstNumber: 1,
  };
}

/** Choix d'une image : son nom, et le bouton pour en prendre une (autre). */
function ImageChoice({ label, image, busy, onPick }: { label: string; image: string | undefined; busy: boolean; onPick: () => void }) {
  const name = image === "" ? t("Image déjà dans le document") : (image?.split(/[\\/]/).pop() ?? t("Aucune image choisie"));
  return (
    <div className="flex min-w-0 items-center gap-3" role="group" aria-label={label}>
      <Button size="sm" onPress={onPick} isDisabled={busy}>
        {image === undefined ? t("Choisir une image…") : t("Changer d'image…")}
      </Button>
      <span className="min-w-0 truncate text-sm text-muted" title={image || undefined} data-stamp-image>
        {name}
      </span>
    </div>
  );
}

export function StampsDialog({
  engine,
  info,
  chosen,
  onApplied,
  onBates,
  onClose,
}: {
  engine: EngineClient;
  info: DocInfo;
  /** Pages choisies dans « Organiser les pages » (index à partir de 0), s'il y en a. */
  chosen?: number[];
  /** Document modifié (nouvelle génération), avec le message à afficher (annulable). */
  onApplied: (r: StampsResult, message: string) => void;
  /** Passer à la numérotation Bates. */
  onBates: () => void;
  onClose: () => void;
}) {
  const toast = useToast();
  const [cfg, setCfg] = useState<StampConfig>(defaults);
  const [hasCurrent, setHasCurrent] = useState(false);
  const [wmOn, setWmOn] = useState(false);
  const [wm, setWm] = useState({ text: t("CONFIDENTIEL"), size: 72, color: [229, 72, 77] as Rgb, opacity: 0.3, diagonal: true, scale: 0.5, behind: false } as Watermark);
  const [wmImage, setWmImage] = useState(false);
  const [bgOn, setBgOn] = useState(false);
  const [bgImage, setBgImage] = useState(false);
  const [bg, setBg] = useState<PageBackground>({ color: [255, 225, 77], opacity: 0.2 });
  const [which, setWhich] = useState<"all" | "chosen" | "range">(chosen?.length ? "chosen" : "all");
  const [range, setRange] = useState("");
  const [busy, setBusy] = useState(false);
  const lastSlot = useRef<Slot>("fc");

  // Réglage déjà appliqué : la boîte reprend là où on l'avait laissée.
  useEffect(() => {
    let live = true;
    void engine
      .stamps(info.id, { kind: "current" })
      .then((r) => {
        if (!live || !r.current) return;
        const c = r.current;
        setHasCurrent(true);
        setCfg({ ...c, watermark: null, background: null });
        if (c.watermark) {
          setWmOn(true);
          setWmImage(c.watermark.image !== undefined);
          setWm((d) => ({ ...c.watermark!, text: c.watermark!.text || d.text }));
        }
        if (c.background) {
          setBgOn(true);
          setBgImage(c.background.image !== undefined);
          setBg(c.background);
        }
        if (c.pages.length && c.pages.length < info.pageCount) {
          setWhich("range");
          setRange(rangesLabel(c.pages));
        }
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [engine, info.id, info.pageCount]);

  const pages: number[] | string = which === "all" ? [] : which === "chosen" ? (chosen ?? []) : parseRange(range, info.pageCount);
  const rangeError = typeof pages === "string" && which === "range" && range.trim() ? pages : null;
  const bands = [cfg.header.left, cfg.header.center, cfg.header.right, cfg.footer.left, cfg.footer.center, cfg.footer.right];
  const watermark: Watermark | null = !wmOn ? null : wmImage ? (wm.image === undefined ? null : { ...wm, text: "" }) : wm.text.trim() ? { ...wm, image: undefined } : null;
  const background: PageBackground | null = !bgOn ? null : bgImage ? (bg.image === undefined ? null : bg) : { ...bg, image: undefined };
  const empty = !watermark && !background && bands.every((b) => !b.trim());
  // Image demandée mais pas encore choisie.
  const waiting = (wmOn && wmImage && wm.image === undefined) || (bgOn && bgImage && bg.image === undefined);
  const invalid = typeof pages === "string" || (which !== "all" && !pages.length) || empty || waiting;
  const pickImage = async (then: (path: string) => void) => {
    const [file] = await engine.pickFiles("images");
    if (file) then(file);
  };

  const get = (s: Slot) => (s[0] === "h" ? cfg.header : cfg.footer)[s[1] === "l" ? "left" : s[1] === "c" ? "center" : "right"];
  const set = (s: Slot, v: string) =>
    setCfg((c) => {
      const band = s[0] === "h" ? "header" : "footer";
      const side = s[1] === "l" ? "left" : s[1] === "c" ? "center" : "right";
      return { ...c, [band]: { ...c[band], [side]: v } };
    });
  /** Ajoute un champ (numéro de page…) à la dernière zone utilisée. */
  const insert = (token: string) => {
    const s = lastSlot.current;
    const cur = get(s);
    set(s, cur && !cur.endsWith(" ") ? `${cur} ${token}` : cur + token);
  };

  const fail = (e: unknown) => {
    const m = String(e);
    toast({
      tone: "error",
      message: m.includes("modify_forbidden")
        ? t("L'auteur de ce document interdit d'en modifier le contenu.")
        : m.includes("stamps_encrypted")
          ? t("Ce document est protégé par mot de passe : retirez d'abord la protection pour y mettre une image, un fond ou un filigrane derrière le texte.")
          : m.includes("image_too_big")
            ? t("Cette image est trop grande.")
            : m.includes("image_missing")
              ? t("L'image n'est plus dans le document : choisissez-la de nouveau.")
              : m.includes("bad_image")
                ? t("Cette image n'a pas pu être lue.")
                : t("Le filigrane n'a pas pu être appliqué : {detail}", { detail: m }),
    });
  };
  const apply = async () => {
    if (invalid || typeof pages === "string") return;
    setBusy(true);
    try {
      const config: StampConfig = { ...cfg, pages, watermark, background };
      const r = await engine.stamps(info.id, { kind: "apply", config, date: new Date().toLocaleDateString(locale()) });
      onApplied(r, t("Filigrane et en-têtes appliqués à {count} pages.", { count: r.count }));
      onClose();
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  };
  const remove = async () => {
    setBusy(true);
    try {
      const r = await engine.stamps(info.id, { kind: "remove" });
      onApplied(r, t("Filigrane, fond, en-têtes et pieds de page retirés."));
      onClose();
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  };

  const slot = (s: Slot, label: string) => (
    <TextField
      label={label}
      value={get(s)}
      onChange={(v) => set(s, v)}
      onFocus={() => (lastSlot.current = s)}
      isDisabled={busy}
      className="min-w-0 [&_input]:w-full [&_input]:min-w-0"
      data-stamp-slot={s}
    />
  );
  const pageOptions = [
    { id: "all", label: t("Toutes les pages ({count})", { count: info.pageCount }) },
    ...(chosen?.length ? [{ id: "chosen", label: t("Pages choisies ({pages})", { pages: rangesLabel(chosen) }) }] : []),
    { id: "range", label: t("Pages :") },
  ];

  return (
    <Dialog
      title={t("Filigrane, fond, en-têtes et pieds de page")}
      size="lg"
      isOpen
      isDismissable={!busy}
      onOpenChange={(o) => {
        if (!o && !busy) onClose();
      }}
      footer={(close) => (
        <>
          {hasCurrent && (
            <Button onPress={() => void remove()} isDisabled={busy} className="mr-auto">
              {t("Tout retirer")}
            </Button>
          )}
          <Button onPress={close} isDisabled={busy}>
            {t("Annuler")}
          </Button>
          <Button variant="primary" onPress={() => void apply()} isPending={busy} isDisabled={invalid}>
            {t("Appliquer")}
          </Button>
        </>
      )}
    >
      <div className="flex flex-col gap-4 text-base" data-stamps>
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-md bg-surface px-3 py-2 text-sm">
          <span className="min-w-0 flex-1 text-muted">{t("Pour citer chaque page d'un dossier par un numéro unique (DOS-000001…) :")}</span>
          <Button size="sm" onPress={onBates} isDisabled={busy}>
            {t("Numérotation Bates…")}
          </Button>
        </div>
        <fieldset className="flex flex-col gap-3">
          <Checkbox isSelected={wmOn} onChange={setWmOn} isDisabled={busy}>
            {t("Filigrane")}
          </Checkbox>
          {wmOn && (
            <div className="ml-6 flex flex-col gap-3">
              <RadioGroup
                label={t("Contenu du filigrane")}
                value={wmImage ? "image" : "text"}
                onChange={(v) => {
                  setWmImage(v === "image");
                  // Un logo se met plutôt droit ; un mot, en diagonale.
                  setWm((w) => ({ ...w, diagonal: v !== "image" }));
                }}
                isDisabled={busy}
                options={[
                  { id: "text", label: t("Texte") },
                  { id: "image", label: t("Image") },
                ]}
              />
              {wmImage ? (
                <ImageChoice label={t("Image du filigrane")} image={wm.image} busy={busy} onPick={() => void pickImage((image) => setWm((w) => ({ ...w, image })))} />
              ) : (
              <div className="flex flex-wrap items-end gap-3">
                <TextField label={t("Texte du filigrane")} value={wm.text} onChange={(v) => setWm({ ...wm, text: v })} isDisabled={busy} className="w-64" />
                <NumberField label={t("Taille")} value={wm.size} minValue={8} maxValue={400} onChange={(v) => Number.isFinite(v) && setWm({ ...wm, size: v })} isDisabled={busy} className="w-28" suffix="pt" />
              </div>
              )}
              <div className="flex flex-wrap items-center gap-4">
                {wmImage ? (
                  <Slider
                    label={t("Taille")}
                    unit=" %"
                    minValue={5}
                    maxValue={100}
                    step={5}
                    value={Math.round(wm.scale * 100)}
                    onChange={(v) => setWm({ ...wm, scale: (v as number) / 100 })}
                    isDisabled={busy}
                    className="w-48"
                  />
                ) : (
                <ColorSwatches
                  aria-label={t("Couleur du filigrane")}
                  value={toHex(wm.color)}
                  onChange={(c) => {
                    const rgb = fromHex(c.toString("hex"));
                    if (rgb) setWm({ ...wm, color: rgb });
                  }}
                />
                )}
                <Slider
                  label={t("Opacité")}
                  unit=" %"
                  minValue={5}
                  maxValue={100}
                  step={5}
                  value={Math.round(wm.opacity * 100)}
                  onChange={(v) => setWm({ ...wm, opacity: (v as number) / 100 })}
                  isDisabled={busy}
                  className="w-48"
                />
              </div>
              <RadioGroup
                label={t("Orientation")}
                value={wm.diagonal ? "diagonal" : "horizontal"}
                onChange={(v) => setWm({ ...wm, diagonal: v === "diagonal" })}
                isDisabled={busy}
                options={[
                  { id: "diagonal", label: t("En diagonale") },
                  { id: "horizontal", label: t("À l'horizontale") },
                ]}
              />
              <Checkbox isSelected={wm.behind} onChange={(behind) => setWm({ ...wm, behind })} isDisabled={busy}>
                {t("Placer derrière le texte de la page")}
              </Checkbox>
            </div>
          )}
        </fieldset>
        <fieldset className="flex flex-col gap-3">
          <Checkbox isSelected={bgOn} onChange={setBgOn} isDisabled={busy}>
            {t("Fond de page")}
          </Checkbox>
          {bgOn && (
            <div className="ml-6 flex flex-col gap-3">
              <RadioGroup
                label={t("Contenu du fond de page")}
                value={bgImage ? "image" : "color"}
                onChange={(v) => setBgImage(v === "image")}
                isDisabled={busy}
                options={[
                  { id: "color", label: t("Couleur") },
                  { id: "image", label: t("Image (couvre toute la page)") },
                ]}
              />
              <div className="flex flex-wrap items-center gap-4">
                {bgImage ? (
                  <ImageChoice label={t("Image du fond de page")} image={bg.image} busy={busy} onPick={() => void pickImage((image) => setBg((b) => ({ ...b, image })))} />
                ) : (
                  <ColorSwatches
                    aria-label={t("Couleur du fond de page")}
                    value={toHex(bg.color)}
                    onChange={(c) => {
                      const rgb = fromHex(c.toString("hex"));
                      if (rgb) setBg({ ...bg, color: rgb });
                    }}
                  />
                )}
                <Slider
                  label={t("Opacité")}
                  unit=" %"
                  minValue={5}
                  maxValue={100}
                  step={5}
                  value={Math.round(bg.opacity * 100)}
                  onChange={(v) => setBg({ ...bg, opacity: (v as number) / 100 })}
                  isDisabled={busy}
                  className="w-48"
                />
              </div>
            </div>
          )}
          {(bgOn || (wmOn && wm.behind)) && <p className="text-sm text-muted">{t("Sur une page numérisée, l'image de la page cache ce qui est placé derrière.")}</p>}
        </fieldset>

        <fieldset className="flex flex-col gap-2">
          <legend className="mb-1 text-sm font-medium">{t("En-tête")}</legend>
          <div className="grid grid-cols-3 gap-2">
            {slot("hl", t("À gauche"))}
            {slot("hc", t("Au centre"))}
            {slot("hr", t("À droite"))}
          </div>
        </fieldset>
        <fieldset className="flex flex-col gap-2">
          <legend className="mb-1 text-sm font-medium">{t("Pied de page")}</legend>
          <div className="grid grid-cols-3 gap-2">
            {slot("fl", t("À gauche"))}
            {slot("fc", t("Au centre"))}
            {slot("fr", t("À droite"))}
          </div>
        </fieldset>
        <div className="flex flex-wrap items-center gap-2 text-sm">
          <span className="text-muted">{t("Insérer dans la dernière zone :")}</span>
          <Button size="sm" onPress={() => insert("{page}")} isDisabled={busy}>
            {t("Numéro de page")}
          </Button>
          <Button size="sm" onPress={() => insert("{pages}")} isDisabled={busy}>
            {t("Nombre de pages")}
          </Button>
          <Button size="sm" onPress={() => insert("{date}")} isDisabled={busy}>
            {t("Date")}
          </Button>
          <Button size="sm" onPress={() => insert(locale().startsWith("fr") ? "{fichier}" : "{file}")} isDisabled={busy}>
            {t("Nom du fichier")}
          </Button>
        </div>
        <div className="flex flex-wrap items-end gap-3">
          <NumberField label={t("Taille du texte")} value={cfg.size} minValue={4} maxValue={72} onChange={(v) => Number.isFinite(v) && setCfg({ ...cfg, size: v })} isDisabled={busy} className="w-32" suffix="pt" />
          <NumberField
            label={t("Marge")}
            value={Math.round(cfg.margin / MM)}
            minValue={0}
            maxValue={70}
            onChange={(v) => Number.isFinite(v) && setCfg({ ...cfg, margin: v * MM })}
            isDisabled={busy}
            className="w-32"
            suffix="mm"
          />
          <NumberField label={t("Premier numéro")} value={cfg.firstNumber} minValue={0} maxValue={99999} onChange={(v) => Number.isFinite(v) && setCfg({ ...cfg, firstNumber: v })} isDisabled={busy} className="w-32" />
          <ColorSwatches
            aria-label={t("Couleur du texte")}
            value={toHex(cfg.color)}
            onChange={(c) => {
              const rgb = fromHex(c.toString("hex"));
              if (rgb) setCfg({ ...cfg, color: rgb });
            }}
          />
        </div>
        <div className="flex flex-col gap-1">
          <RadioGroup label={t("Pages")} options={pageOptions} value={which} onChange={(v) => setWhich(v as typeof which)} isDisabled={busy} />
          {which === "range" && (
            <TextField aria-label={t("Pages concernées")} placeholder={t("par exemple 2-10")} value={range} onChange={setRange} isDisabled={busy} errorMessage={rangeError ?? undefined} isInvalid={!!rangeError} className="ml-6 max-w-60" />
          )}
        </div>
        <p className="text-sm text-muted">
          {t("Tout est écrit dans les pages : le texte s'imprime et se recherche. Appliquer de nouveau remplace le filigrane, le fond et les en-têtes précédents.")}
        </p>
      </div>
    </Dialog>
  );
}
