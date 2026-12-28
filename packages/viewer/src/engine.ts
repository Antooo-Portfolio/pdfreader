/** Contrat entre l'interface et le moteur. La coquille Tauri l'implémente (apps/desktop) ;
 *  un faux moteur peut l'implémenter pour les tests, sans toucher aux écrans. */

export type OpenErrorKind = "password_required" | "wrong_password" | "certificate_required" | "identity" | "not_found" | "corrupted" | "other";

export interface OpenError {
  kind: OpenErrorKind;
  detail?: string;
}

export function isOpenError(e: unknown): e is OpenError {
  return typeof e === "object" && e !== null && "kind" in e;
}

export interface DocInfo {
  id: number;
  path: string;
  name: string;
  title?: string | null;
  pageCount: number;
  /** Taille de chaque page en points PDF : [largeur, hauteur]. */
  pages: [number, number][];
  /** Numéros affichés, quand le document en a d'autres que 1, 2, 3… (i, ii, A-1) ; null sinon. */
  labels: string[] | null;
  encrypted: boolean;
  /** Protégé par certificat (et non par mot de passe). */
  sealed: boolean;
  hasForm: boolean;
  isXfa: boolean;
  /** Signatures numériques posées dans le document. */
  signatureCount: number;
  permissions: Permissions;
  /** Nombre de pièces jointes. */
  attachmentCount: number;
  /** Fichier téléchargé (marque du Web) : ouvert en vue protégée si la préférence est active. */
  fromInternet: boolean;
  /** Les signets peuvent être modifiés (document non chiffré). */
  bookmarksEditable: boolean;
  /** Clé du document dans les récents et l'état de vue. */
  fingerprint: string;
  /** Dernière vue mémorisée (page, zoom, mode, rotation, panneau), s'il y en a une. */
  viewState: ViewState | null;
  generation: number;
}

/** Droits accordés par l'auteur du document. */
export interface Permissions {
  print: boolean;
  printHighQuality: boolean;
  copy: boolean;
  modify: boolean;
  annotate: boolean;
  fillForms: boolean;
  assemble: boolean;
}

export type ZoomMode = "fit-page" | "fit-width" | "custom";
export type Layout = "continuous" | "single" | "double" | "continuous-double";
export type Rotation = 0 | 90 | 180 | 270;
export type PanelId = "thumbnails" | "bookmarks" | "comments" | "attachments" | "signatures" | "layers" | "articles" | "search";

export interface ViewState {
  page: number;
  zoomMode: ZoomMode;
  zoom: number | null;
  layout: Layout;
  cover: boolean;
  rotation: Rotation;
  panel: PanelId | null;
}

/** Aller à une page (index 0, ordonnée du haut en points si connue) ou ouvrir une adresse. */
export type LinkAction = { kind: "goto"; page: number; top: number | null } | { kind: "uri"; uri: string } | { kind: "none" };

/** Lien d'une page, en points depuis le haut à gauche. */
export interface PageLink {
  x: number;
  y: number;
  w: number;
  h: number;
  action: LinkAction;
}

export interface Bookmark {
  title: string;
  action: LinkAction;
  children: Bookmark[];
}

/** Signet à écrire : page (index 0, -1 : aucune), haut de la vue en points depuis le haut. */
export interface OutlineItem {
  title: string;
  page: number;
  top: number | null;
  uri: string | null;
  children: OutlineItem[];
}

/** [x, y, largeur, hauteur] en points depuis le haut à gauche. */
export type Box = [number, number, number, number];

export interface SearchBatch {
  /** Un résultat = une ou plusieurs boîtes (coupé sur plusieurs lignes). */
  /** `hidden` : résultats dans une partie masquée de la page (rognage), à caviarder comme les autres. */
  pages: { page: number; hits: Box[][]; hidden: Box[][] }[];
  pagesWithText: number;
}

export type Theme = "system" | "light" | "dark" | "contrast";

export interface PrinterInfo {
  name: string;
  isDefault: boolean;
  /** Sait imprimer en recto verso. */
  duplex: boolean;
}

export type PrintScale = "fit" | "actual" | "shrink" | "custom";
export type PrintOrientation = "auto" | "portrait" | "landscape";
export type PrintDuplex = "none" | "long" | "short";

/** Cases d'une feuille, ou feuilles d'une affiche, remplies ligne par ligne. */
export interface PrintGrid {
  kind: "pages" | "booklet" | "poster";
  cols: number;
  rows: number;
  /** Cadre autour des pages ; repères de collage d'une affiche. */
  lines: boolean;
}

export interface PrintOptions {
  printer: string;
  /** Pages à imprimer, dans l'ordre (index 0) ; dans une grille, -1 : case blanche. */
  pages: number[];
  /** Plusieurs pages par feuille, livret ou affiche ; l'échelle est alors calculée. */
  grid?: PrintGrid | null;
  scale: PrintScale;
  /** Pourcentage, pour l'échelle « custom ». */
  customScale: number;
  orientation: PrintOrientation;
  duplex: PrintDuplex;
  copies: number;
  /** Imprimer les commentaires ; les champs et « Remplir et signer » sont toujours imprimés. */
  comments: boolean;
  /** Fichier de sortie (tests seulement ; ignoré en usage normal). */
  outputFile?: string | null;
  title?: string;
}

/** Copie de récupération laissée par une fermeture inattendue. */
export interface RecoveryItem {
  id: string;
  originalPath: string;
  name: string;
  createdAt: number;
}

export type AnnotKind =
  | "highlight"
  | "underline"
  | "strikeout"
  | "squiggly"
  | "note"
  | "ink"
  | "freetext"
  | "line"
  | "square"
  | "circle"
  | "polygon"
  | "polyline"
  | "stamp"
  | "arrow"
  | "cloud"
  | "text"
  | "mark"
  | "signature"
  | "textbox"
  | "callout"
  | "file"
  | "other";

export type Rgb = [number, number, number];

/** Commentaire d'une page. Coordonnées en points depuis le haut à gauche de la page. */
export interface Annot {
  /** /NM du commentaire, ou « #rang » s'il n'en a pas (valable jusqu'à la prochaine modification). */
  id: string;
  page: number;
  kind: AnnotKind;
  rect: Box;
  /** Zones d'un surlignage, souligné ou barré (une par ligne). */
  boxes: Box[];
  /** Tracés d'un dessin. */
  strokes: [number, number][][];
  color: Rgb | null;
  opacity: number;
  width: number;
  contents: string;
  author: string;
  /** Dates PDF brutes (« D:20261109183000+01'00' »). */
  modified: string | null;
  created: string | null;
  replyTo: string | null;
  locked: boolean;
  /** Taille du texte d'un tampon « texte ». */
  fontSize: number | null;
  /** Zone de texte ou légende : cadre [x, y, largeur, hauteur minimale] et point désigné. */
  textBox: Box | null;
  anchor: [number, number] | null;
  filled: boolean;
  /** Statut de révision, null si aucun. */
  status: ReviewStatus | null;
  /** Qui a donné ce statut (absent : inconnu). */
  statusBy: string | null;
  /** Coché dans la liste des commentaires. */
  marked: boolean;
  /** Intérieur d'un rectangle ou d'une ellipse. */
  fill: Rgb | null;
  /** Nom du fichier joint. */
  file: string | null;
  /** Réponse qui n'est qu'une réaction. */
  reaction: Reaction | null;
}

export type Reaction = "like" | "dislike" | "love" | "celebrate" | "question" | "seen";
export type ReviewStatus = "accepted" | "rejected" | "cancelled" | "completed";
export type ShapeKind = "square" | "circle" | "line" | "arrow" | "polygon" | "polyline" | "cloud";
export type StampPreset = "approved" | "notApproved" | "draft" | "final" | "confidential" | "forComment" | "forPublicRelease" | "notForPublicRelease" | "expired";

/** Identité numérique (certificat et sa clé). */
export interface Identity {
  id: string;
  name: string;
  issuer: string;
  /** Période de validité, en millisecondes. */
  from: number;
  until: number;
  selfSigned: boolean;
  /** Pourquoi elle ne peut pas signer. */
  problem: "expired" | "not_yet" | "usage" | null;
}

/** Changement fait après une signature. */
export type SignatureChange = "signed" | "archive" | "filled" | "comments" | "bookmarks" | "fields" | "pages" | "content" | "signature" | "document" | "unknown";

/** Ce que l'auteur qui certifie permet ensuite : 1 rien, 2 remplir et signer, 3 commenter aussi. */
export type CertifyLevel = 1 | 2 | 3;

/** Contrôle d'une signature numérique du fichier enregistré. Dates en millisecondes, pages à partir de 0. */
export interface SignatureReport {
  field: string;
  page: number | null;
  purpose: "approval" | "certification" | "timestamp";
  /** Certification : ce que l'auteur permet encore. */
  allowed: CertifyLevel | null;
  verdict: "valid" | "changed" | "broken" | "damaged" | "unsupported";
  /** Nom inscrit par le logiciel du signataire (le certificat fait foi). */
  name: string;
  reason: string;
  location: string;
  /** Selon l'horloge du signataire. */
  date: number | null;
  signer: {
    name: string;
    issuer: string;
    from: number;
    until: number;
    sha256: string;
    trust: "trusted" | "self_signed" | "unknown_issuer" | "out_of_date" | "refused";
    expired: boolean;
    /** Une des identités de l'utilisateur. */
    mine: boolean;
  } | null;
  stamp: { time: number; by: string; trusted: boolean } | null;
  hash: string;
  changes: SignatureChange[];
  /** Changements qui font que la signature ne vaut plus pour le document actuel. */
  breaking: SignatureChange[];
  filled: string[];
  pages: number[];
  /** Taille de la version signée ; `current` : c'est le fichier actuel. */
  end: number;
  current: boolean;
}

export type CertSource = { kind: "store"; id: string } | { kind: "file"; path: string; password: string };

export interface CertSignRequest {
  page: number;
  /** Champ de signature existant (rang sur la page) ; sinon un champ est créé dans `rect`. */
  field: number | null;
  rect: Box;
  source: CertSource;
  reason: string;
  location: string;
  /** Texte montré dans le cadre. */
  lines: string[];
  /** Certifier le document (première signature seulement). */
  certify?: CertifyLevel | null;
  /** Service qui atteste la date et l'heure (seul envoi sur Internet) ; absent : rien n'est envoyé. */
  timestamp?: string | null;
}

export type FieldKind = "text" | "checkbox" | "radio" | "combo" | "list" | "button" | "signature" | "barcode" | "unknown";

/** Champ de formulaire (un widget). Coordonnées en points depuis le haut à gauche. */
export interface Field {
  /** Rang de l'annotation sur la page : identifiant pour la saisie. */
  index: number;
  page: number;
  name: string;
  /** Nom lisible (infobulle du champ), sinon le nom technique. */
  label: string;
  kind: FieldKind;
  rect: Box;
  value: string;
  checked: boolean;
  exportValue: string;
  options: { label: string; selected: boolean }[];
  readOnly: boolean;
  required: boolean;
  multiline: boolean;
  password: boolean;
  editableCombo: boolean;
  multiSelect: boolean;
  comb: boolean;
  /** 0 : taille automatique. */
  fontSize: number;
}

/** Effets des scripts du formulaire après une saisie. */
export interface FormOutcome {
  /** Pages dont des champs ont été recalculés. */
  changedPages: number[];
  /** Saisie refusée (valeur rétablie) : « number », « range:min:max », « min:x », « max:x »,
   *  « message:texte » ou « invalid ». */
  rejected: string | null;
  alerts: string[];
  scriptErrors: number;
  /** Codes-barres recalculés qui ne se liront pas. */
  unread: UnreadBarcode[];
}
/** `small` : carrés trop fins une fois imprimés ; `tooLong` : plus de texte que le code n'en contient. */
export interface UnreadBarcode {
  name: string;
  problem: "small" | "tooLong";
}

export interface SetFieldResult {
  fields: Field[];
  outcome: FormOutcome;
}

export type FieldInput = { kind: "text"; value: string } | { kind: "checked"; checked: boolean } | { kind: "choice"; index: number };

export type SignatureKind = "signature" | "initials";

/** Tampon personnalisé, gardé sur cet ordinateur. Le texte et les détails peuvent contenir des champs
 *  ({nom}, {date}, {heure}, {fichier}), remplis quand on le pose. */
export interface CustomStamp {
  /** Vide pour un nouveau tampon. */
  id: string;
  /** Texte principal ; pour une image, son nom. */
  text: string;
  /** Petites lignes sous le texte ou l'image. */
  details: string;
  color: Rgb;
  /** Taille du texte principal, ou largeur de l'image, en points. */
  size: number;
  frame: boolean;
  /** Image PNG (data URL), ou null pour un tampon de texte. */
  image: string | null;
}

export interface SavedSignature {
  kind: SignatureKind;
  method: "typed" | "drawn" | "image";
  /** Image PNG (data URL). */
  data: string;
  font: string | null;
  updatedAt: number;
}

export interface AnnotResult {
  /** Commentaire créé, le cas échéant. */
  id: string | null;
  /** Liste à jour des commentaires de la page. */
  annots: Annot[];
}

export interface AnnotPatch {
  color?: Rgb;
  opacity?: number;
  width?: number;
  contents?: string;
}

export type MarkupKind = "highlight" | "underline" | "strikeout";

/** Mot de la couche de texte, en points PDF, origine en haut à gauche. */
export interface TextWord {
  t: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

/** Un élément de la page dans l'ordre de lecture voulu par l'auteur. */
export interface ReadNode {
  role: "text" | "p" | "h" | "list" | "item" | "table" | "row" | "cell" | "header" | "figure";
  /** Niveau d'un titre (1 à 6). */
  level?: number;
  text?: string;
  /** Description d'une image. */
  alt?: string;
  lang?: string;
  cols?: number;
  rows?: number;
  /** Titre d'une ligne et non d'une colonne. */
  of_row?: boolean;
  /** x, y depuis le haut de la page, largeur, hauteur, en points. */
  rect?: Box;
  kids?: ReadNode[];
}

export interface Reading {
  /** Langue du document ("" si elle n'est pas dite). */
  lang: string;
  nodes: ReadNode[];
}

export interface RecentFile {
  id: string;
  path: string;
  name: string;
  folder: string;
  sizeBytes: number;
  pageCount: number | null;
  starred: boolean;
  lastOpenedAt: number;
  exists: boolean;
}

/** Pièce jointe du document (nom déjà nettoyé : jamais de chemin). */
/** Fichier joint : rang dans la liste du document, ou commentaire qui le porte. */
export type AttachmentSource = number | { page: number; id: string };

export interface Attachment {
  index: number;
  name: string;
  size: number;
}

/** Résultat de la recherche avancée : page (index 0), rectangles en points depuis le haut, extrait. */
export interface SnippetHit {
  page: number;
  rects: Box[];
  before: string;
  matched: string;
  after: string;
}

/** Recherche dans un dossier : ce que l'on cherche, et comment. */
export interface Wanted {
  query: string;
  matchCase: boolean;
  wholeWord: boolean;
}

export interface FoundFile {
  path: string;
  name: string;
  /** Sous-dossier, depuis le dossier choisi (vide : le dossier lui-même). */
  folder: string;
}

/** PDF d'un dossier : `online`, laissés dans le nuage ; `denied`, dossiers refusés par Windows. */
export interface FolderList {
  files: FoundFile[];
  online: number;
  denied: number;
  truncated: boolean;
}

/** Propriétés du document. Dates PDF brutes. */
export interface DocProperties {
  title: string;
  author: string;
  subject: string;
  keywords: string;
  creator: string;
  producer: string;
  created: string;
  modified: string;
  version: string | null;
  pageCount: number;
  pageSize: [number, number] | null;
  fileSize: number;
  tagged: boolean;
  linearized: boolean;
  /** Révision du chiffrement, null si le document n'est pas protégé. */
  securityRevision: number | null;
  fonts: { name: string; embedded: boolean; subset: boolean }[];
  /** Pages parcourues pour lister les polices. */
  fontsPages: number;
}

export interface SaveResult {
  path: string;
  bytes: number;
  generation: number;
  fingerprint: string;
}

/** Rectangle en points PDF : gauche, bas, droite, haut (origine en bas à gauche). */
export type PdfRect = [number, number, number, number];

/** Différence entre deux versions d'un document. `format` : mêmes mots, autre police ou taille ;
 *  `look` : dessin, image ou couleur. */
export type ChangeKind = "added" | "removed" | "replaced" | "moved" | "pageAdded" | "pageRemoved" | "format" | "look";

export interface ChangePlace {
  page: number;
  /** En points, depuis le haut à gauche de la page affichée. */
  rects: Box[];
}

export interface DocChange {
  kind: ChangeKind;
  old: ChangePlace[];
  new: ChangePlace[];
  oldText: string;
  newText: string;
  /** Endroit correspondant dans chaque version : page et hauteur. */
  oldAt: [number, number];
  newAt: [number, number];
  /** En-tête ou pied de page. */
  repeated: boolean;
}

export interface CompareTexts {
  changes: DocChange[];
  pairs: [number | null, number | null][];
  /** Repères de défilement : page et hauteur de l'ancienne version, page et hauteur de la nouvelle. */
  anchors: [number, number, number, number][];
  oldWords: number;
  newWords: number;
  sameWords: number;
}

export interface ComparePicture {
  id: string;
  page: number;
  rect: Box;
}

export interface CompareLooks {
  changes: DocChange[];
  checked: boolean;
  oldPictures: ComparePicture[];
  newPictures: ComparePicture[];
}

export interface PrinterState {
  /** Faux si cette version ne peut pas ajouter d'imprimante (Microsoft Store). */
  offered: boolean;
  installed: boolean;
  name: string;
}

export interface Printed {
  id: string;
  /** Nom de fichier proposé, sans extension ; vide si le document n'en avait pas. */
  name: string;
}

export interface EngineClient {
  launchFiles(): Promise<string[]>;
  /** Rejette avec un OpenError typé. */
  open(path: string, password?: string, identity?: CertSource): Promise<DocInfo>;
  textLayer(doc: number, page: number): Promise<TextWord[][]>;
  /** Lecture par les balises du PDF ; null si la page n'en a pas (ou trop peu). */
  reading(doc: number, page: number): Promise<Reading | null>;
  annotations(doc: number, page: number): Promise<AnnotResult>;
  /** Rectangles en points PDF (origine en bas à gauche), un par ligne. */
  addMarkup(doc: number, page: number, kind: MarkupKind, rects: PdfRect[], color: Rgb, opacity: number): Promise<AnnotResult>;
  /** Note dont le coin haut gauche est en (x, y), points depuis le haut. */
  /** Joint un fichier du disque à la page. Erreurs : « too_big » (plus de 100 Mo), « not_file ». */
  addFile(doc: number, page: number, x: number, y: number, path: string, color: Rgb): Promise<AnnotResult>;
  addNote(doc: number, page: number, x: number, y: number, contents: string, color: Rgb): Promise<AnnotResult>;
  addInk(doc: number, page: number, strokes: [number, number][][], color: Rgb, opacity: number, width: number): Promise<AnnotResult>;
  /** Forme : points depuis le haut à gauche (deux coins pour un rectangle ou une ellipse). */
  addShape(doc: number, page: number, kind: ShapeKind, points: [number, number][], color: Rgb, opacity: number, width: number, fill: Rgb | null): Promise<AnnotResult>;
  /** Tampon prédéfini centré en (x, y) ; `label` déjà traduit, `subtitle` facultatif (nom, date). */
  addStamp(doc: number, page: number, x: number, y: number, preset: StampPreset, label: string, subtitle: string | null): Promise<AnnotResult>;
  customStamps(): Promise<CustomStamp[]>;
  /** Ajoute ou modifie un tampon personnalisé ; renvoie son identifiant. */
  saveCustomStamp(stamp: CustomStamp): Promise<string>;
  deleteCustomStamp(id: string): Promise<void>;
  /** Tampon personnalisé centré en (x, y) ; textes aux champs déjà remplis. */
  addCustomStamp(doc: number, page: number, x: number, y: number, id: string, text: string, details: string): Promise<AnnotResult>;
  addReply(doc: number, page: number, parent: string, contents: string): Promise<AnnotResult>;
  /** Statut ("" : aucun) et coche ; null : inchangé. */
  /** Ajoute une réaction, ou retire la même si elle est déjà de l'utilisateur. */
  react(doc: number, page: number, parent: string, reaction: Reaction): Promise<AnnotResult>;
  /** Lecture des commentaires, gardée sur l'ordinateur (jamais dans le document). `keys` décrit chaque commentaire ;
   *  `read` : lu, remis en « non lu », ou null s'il n'a jamais été vu ; `since` : date (ms) depuis laquelle ils comptent. */
  commentsRead(keys: string[]): Promise<{ since: number; read: (boolean | null)[] }>;
  setCommentsRead(keys: string[], read: boolean): Promise<void>;
  setStatus(doc: number, page: number, id: string, status: ReviewStatus | "" | null, marked: boolean | null): Promise<AnnotResult>;
  updateAnnot(doc: number, page: number, id: string, patch: AnnotPatch): Promise<AnnotResult>;
  fields(doc: number, page: number): Promise<Field[]>;
  /** Saisie dans un champ ; renvoie les champs à jour de la page. */
  /** Saisie ; avec `scripts`, les calculs et validations du formulaire s'exécutent (isolés). */
  setField(doc: number, page: number, index: number, input: FieldInput, scripts: boolean): Promise<SetFieldResult>;
  /** Texte posé sur la page (formulaire plat), coin haut gauche en (x, y). */
  addText(doc: number, page: number, x: number, y: number, text: string, size: number, color: Rgb): Promise<AnnotResult>;
  addMark(doc: number, page: number, x: number, y: number, size: number, cross: boolean, color: Rgb): Promise<AnnotResult>;
  /** Zone de texte encadrée [x, y, largeur, hauteur minimale] ; avec `anchor`, légende. */
  addTextBox(doc: number, page: number, rect: Box, text: string, size: number, color: Rgb, filled: boolean, anchor: [number, number] | null): Promise<AnnotResult>;
  /** Pose la signature mémorisée dans le rectangle [x, y, largeur, hauteur]. */
  addSignature(doc: number, page: number, rect: Box, kind: SignatureKind): Promise<AnnotResult>;
  signature(kind: SignatureKind): Promise<SavedSignature | null>;
  setSignature(kind: SignatureKind, method: SavedSignature["method"], data: string, font: string | null): Promise<void>;
  deleteSignature(kind: SignatureKind): Promise<void>;
  deleteAnnot(doc: number, page: number, id: string): Promise<AnnotResult>;
  countHighlights(doc: number, page: number): Promise<number>;
  links(doc: number, page: number): Promise<PageLink[]>;
  bookmarks(doc: number): Promise<Bookmark[]>;
  /** Remplace les signets ; écrits au prochain enregistrement. Rejette avec « encrypted ». */
  setBookmarks(doc: number, items: OutlineItem[]): Promise<void>;
  properties(doc: number): Promise<DocProperties>;
  /** Bords vides autour du contenu d'une page (gauche, haut, droite, bas, en points) ; null : page vide. */
  pageEdges(doc: number, page: number): Promise<[number, number, number, number] | null>;
  attachments(doc: number): Promise<Attachment[]>;
  /** Enregistre une pièce jointe (emplacement choisi par l'utilisateur, ou `path`) ; null si annulé. */
  saveAttachment(doc: number, source: AttachmentSource, name: string, path?: string): Promise<number | null>;
  /** Copie une pièce jointe PDF pour l'ouvrir dans PDFReader ; renvoie son chemin. Rejette avec
   *  « not_pdf » pour tout autre fichier. */
  attachmentPdfPath(doc: number, source: AttachmentSource): Promise<string>;
  /** Recherche avec extraits, pages from..from+count ; `already` : résultats déjà trouvés. */
  searchSnippets(doc: number, from: number, count: number, query: string, matchCase: boolean, wholeWord: boolean, already: number): Promise<{ hits: SnippetHit[]; truncated: boolean }>;
  /** Recherche dans un dossier : liste ses PDF et donne le numéro de cette recherche ; la précédente
   *  s'arrête. Erreur `folder_unreadable`. */
  folderSearchStart(folder: string, deep: boolean): Promise<{ search: number; list: FolderList }>;
  /** Cherche dans quelques pages d'un de ces fichiers, avec le processus `worker` (0 à 3). Erreurs :
   *  `encrypted`, `unreadable`, `engine_failed` (ce fichier seulement), `stopped`, `engine_unavailable`. */
  folderSearchFile(search: number, worker: number, path: string, from: number, count: number, wanted: Wanted): Promise<{ pages: number; hits: SnippetHit[]; truncated: boolean; hasText: boolean }>;
  folderSearchStop(search: number): Promise<void>;
  /** Cherche dans les pages from..from+count (lots courts : le rendu passe entre deux lots). */
  search(doc: number, from: number, count: number, query: string, matchCase: boolean, wholeWord: boolean): Promise<SearchBatch>;
  setViewState(fingerprint: string, state: ViewState): Promise<void>;
  preferences(): Promise<Record<string, unknown>>;
  setPreference(key: string, value: unknown): Promise<void>;
  /** Ouvre une adresse http(s) ou mailto dans le navigateur par défaut. */
  openUrl(url: string): Promise<void>;
  /** Plein écran de la fenêtre. */
  setFullscreen(on: boolean): Promise<void>;
  /** Exporte les préférences (fichier choisi par l'utilisateur, ou `path`) ; null si annulé. */
  exportPreferences(path?: string): Promise<number | null>;
  /** Importe des préférences exportées ; null si annulé. Rejette avec « invalid_file ». */
  importPreferences(path?: string): Promise<number | null>;
  /** Thème de la barre de titre de la fenêtre (null : celui du système). */
  setWindowTheme(theme: "light" | "dark" | null): Promise<void>;
  /** Rejette avec "file_changed", "file_locked", "breaks_certification" si l'auteur
   *  ne permet pas ces modifications, ou "breaks_signature" si le fichier doit être réécrit
   *  alors qu'il est signé (`force` : enregistrer quand même). */
  save(doc: number, path?: string, force?: boolean): Promise<SaveResult>;
  /** Identités numériques de Windows qui ont une clé privée. */
  signatures(doc: number): Promise<SignatureReport[]>;
  /** Version signée (début du fichier), copiée sous ce nom ; renvoie son chemin. */
  signedVersionPath(doc: number, end: number, stem: string): Promise<string>;
  certificates(): Promise<Identity[]>;
  /** Ouvre une identité (mot de passe d'un fichier .pfx compris) sans rien installer. */
  checkCertificate(source: CertSource): Promise<Identity>;
  /** Certificat d'une personne (.cer, .crt, .pem) ; `problem` : pourquoi on ne peut rien protéger pour elle. */
  describeCertificate(path: string): Promise<Identity>;
  /** Écrit le certificat d'une identité, sans sa clé. */
  savePublicCertificate(source: CertSource, path: string): Promise<void>;
  pickRecipients(): Promise<string[]>;
  pickCertificateCopy(defaultPath: string): Promise<string | null>;
  createCertificate(identity: { name: string; organization: string; email: string; file: [path: string, password: string] | null }): Promise<Identity>;
  /** Signe, enregistre (sur place si `path` est nul) et rouvre le document. */
  certSign(doc: number, request: CertSignRequest, drawn: boolean, textImage: string | null, path: string | null): Promise<{ info: DocInfo; save: SaveResult }>;
  /** Choix d'un fichier .pfx ou .p12 à ouvrir, ou d'un .pfx à écrire (null : annulé). */
  pickCertificate(): Promise<string | null>;
  pickCertificatePath(defaultPath: string): Promise<string | null>;
  close(doc: number): void;
  recents(): Promise<RecentFile[]>;
  removeRecent(id: string): Promise<void>;
  starRecent(id: string, starred: boolean): Promise<void>;
  author(): Promise<string>;
  tileUrl(doc: number, generation: number, version: number, page: number, scale: number, x: number, y: number): string;
  thumbUrl(id: string, bust: number): string;
  /** Choix de fichiers : PDF (par défaut), images, les deux, ou n'importe lesquels. */
  pickFiles(kind?: FileKind): Promise<string[]>;
  pickSavePath(defaultPath: string): Promise<string | null>;
  /** Choix d'un dossier (null : annulé). */
  pickFolder(): Promise<string | null>;
  /** Choix du fichier image à écrire (null : annulé). */
  pickImagePath(defaultPath: string, format: ImageFormat): Promise<string | null>;
  /** Protège par mot de passe (null : retire la protection), sur place ou dans une copie (`path`) ;
   *  le document est enregistré puis rouvert. */
  protect(doc: number, protection: Protection | null, path: string | null): Promise<{ info: DocInfo; save: SaveResult }>;
  /** Protège par certificat : seules ces personnes ouvriront le document. */
  seal(doc: number, sealing: Sealing, path: string | null): Promise<{ info: DocInfo; save: SaveResult }>;
  /** Ce qui prend de la place dans le fichier enregistré. Erreurs : « encrypted », « too_big ». */
  audit(doc: number): Promise<SpaceAudit>;
  /** Compresse le document (sur place ou dans une copie `path`) ; il est enregistré puis rouvert. */
  compress(doc: number, options: CompressOptions, path: string | null): Promise<{ info: DocInfo; save: SaveResult; report: { before: number; after: number; images: number; imagesRecompressed: number } }>;
  /** Nettoie le document (informations cachées), sur place (`path` nul) ou dans une copie. */
  clean(doc: number, options: CleanOptions, path: string | null): Promise<{ info: DocInfo; save: SaveResult; report: CleanReport }>;
  /** Texte des pages (toutes si `pages` est vide) écrit dans un fichier texte. */
  exportText(doc: number, pages: number[], path: string): Promise<{ path: string; chars: number }>;
  pickTextPath(defaultPath: string): Promise<string | null>;
  /** Étape d'un export vers Word, Excel ou PowerPoint : préparer, lire une page, écrire (rend le bilan), abandonner. */
  exportOffice(doc: number, step: OfficeStep): Promise<OfficeReport | null>;
  pickWordPath(defaultPath: string): Promise<string | null>;
  pickExcelPath(defaultPath: string): Promise<string | null>;
  pickPowerPointPath(defaultPath: string): Promise<string | null>;
  /** Ouvre un fichier Word, Excel ou PowerPoint que l'application vient d'écrire. */
  openExported(path: string): Promise<void>;
  /** Exporte une page en image ; `unique` : renomme si le fichier existe. */
  exportImage(doc: number, page: number, options: ImageOptions, path: string, unique: boolean): Promise<{ path: string; width: number; height: number; dpi: number; bytes: number }>;

  /** Texte existant d'une page : lignes, ou modification d'une ligne (annulable avec les pages). */
  textEdit(doc: number, page: number, op: TextEditOp): Promise<TextEditResult>;
  /** Texte écrit dans le contenu d'une page (pas un commentaire) : liste, ajout / remplacement, suppression. */
  pageText(doc: number, page: number, op: PageTextOp): Promise<{ id: string | null; blocks: TextBlock[] }>;
  /** Organiser les pages du document ouvert (annulable) ; la génération du document change. */
  pages(doc: number, op: PageOp): Promise<PagesResult>;
  /** Filigrane, fond, en-têtes et pieds de page : réglage en place, application, retrait (annulables
   *  avec les pages ; la génération du document change). */
  stamps(doc: number, op: StampOp): Promise<StampsResult>;
  /** Reconnaître le texte (OCR, moteur de Windows) : langues, une page, fin de série, retrait. */
  ocr(doc: number, op: OcrOp): Promise<OcrResult>;
  /** Redresser et nettoyer un scan : une page étudiée, puis écriture de toutes, ou abandon. */
  scan(doc: number, op: ScanOp): Promise<ScanResult>;
  /** Calques : liste, et affichage choisi. Le document ne change pas ; ses pages sont redessinées. */
  layers(doc: number, op: LayerOp): Promise<LayersResult>;
  /** Images du contenu d'une page : liste (`op` nul), ou modification (annulable avec les pages ; la
   *  génération du document change). */
  pageImages(doc: number, page: number, op: ImageOp | null): Promise<PageImagesResult>;
  /** Champs de formulaire d'une page : liste, réglages du champ `select`, ou modification (annulable
   *  avec les pages ; la génération du document change). */
  formEdit(doc: number, page: number, op: FormOp | null, select: number | null): Promise<FormEditResult>;
  /** Repérer les espaces à remplir d'une page (`page` nul : tout le document) et en faire des champs
   *  (une seule annulation). `bases` : nom des champs sans libellé ; `choice` : valeur d'un bouton
   *  radio sans texte. */
  formDetect(doc: number, page: number | null, bases: Record<FormFieldKind, string>, choice: string): Promise<FormDetectResult>;
  /** Compare le texte de deux documents ouverts ; aucun des deux n'est modifié. */
  compare(old: number, other: number): Promise<CompareTexts>;
  /** Compare l'aspect de deux pages ; une seule : relève ses images. */
  compareLook(old: number, other: number, oldPage: number | null, newPage: number | null): Promise<CompareLooks>;
  /** Ajouter, modifier ou supprimer un lien (annulable avec les pages). */
  /** Propriétés du document (titre, auteur…) ou numéros des pages ; annulable comme une opération sur les pages. */
  editDocument(doc: number, op: DocOp): Promise<{ info: DocInfo; canUndo: boolean; canRedo: boolean }>;
  editLink(doc: number, op: LinkOp): Promise<{ info: DocInfo; canUndo: boolean; canRedo: boolean }>;
  /** Articles (fils de lecture) : liste (`list` nul), ou remplacement (annulable avec les pages). */
  articles(doc: number, list: Article[] | null): Promise<ArticlesResult>;
  /** Caviarder : supprime réellement ce qui est sous les zones, recouvertes de `fill`. */
  redact(doc: number, areas: RedactArea[], fill: [number, number, number]): Promise<RedactResult>;
  /** Écrit des pages dans un nouveau fichier ; renvoie sa taille. */
  extractPages(doc: number, pages: number[], path: string): Promise<number>;
  /** Découpe en fichiers de `perFile` pages dans `folder` ; renvoie les fichiers écrits. */
  splitPages(doc: number, perFile: number, folder: string): Promise<string[]>;
  /** Combine des PDF (tels qu'enregistrés) et des images (une page chacune), dans l'ordre, en un
   *  nouveau fichier ; renvoie le nombre de pages. */
  combine(paths: string[], path: string, imagePage: ImagePageOptions): Promise<number>;
  /** Numérotation Bates d'une série : lit un fichier fermé ou, avec un réglage, en écrit une copie
   *  numérotée dans `folder` (jamais par-dessus un fichier). Échecs : "encrypted", "assemble_forbidden",
   *  "modify_forbidden", "unreadable: …", "folder_missing". */
  numberFile(path: string, numbering: Bates | null, folder?: string): Promise<NumberedFile>;
  /** Crée un PDF. `missing` : caractères qu'aucune police installée ne sait écrire (remplacés par « ? »). */
  createPdf(content: NewPdf, path: string): Promise<CreatedPdf>;
  /** Document Word, Excel ou PowerPoint : son genre, et de quoi le convertir. */
  officeSource(path: string): Promise<OfficeSource>;
  /** Le convertit avec le logiciel installé. Erreurs : « office_… », « cancelled ». */
  createFromOffice(source: string, path: string, how: OfficeHow): Promise<CreatedPdf>;
  cancelOffice(): Promise<void>;
  /** Charge une page web à part et la met en PDF. Erreurs : « web_… », « cancelled ». */
  createFromWeb(page: WebPage, path: string): Promise<CreatedPdf>;
  cancelWeb(): Promise<void>;
  /** Imprimante « PDFReader » de Windows. */
  printerState(): Promise<PrinterState>;
  /** L'ajoute ou la retire ; Windows demande l'accord d'un administrateur. Erreurs : « printer_… ». */
  printerSet(on: boolean): Promise<void>;
  /** Impressions reçues, pas encore enregistrées. */
  printedList(): Promise<Printed[]>;
  /** Enregistre une impression et la retire de l'attente. Erreur « file_locked » si le fichier est ouvert ailleurs. */
  printedSave(id: string, path: string): Promise<void>;
  printedDrop(id: string): Promise<void>;
  onPrinted(cb: () => void): Promise<() => void>;
  /** Tests seulement : envoie un fichier comme le ferait le service d'impression. */
  e2ePrint(path: string): Promise<void>;
  /** Tests seulement : adresse d'un petit site servi par l'application. */
  e2eSite(): Promise<string>;
  /** Langues que le correcteur de Windows sait vérifier (« fr-FR »…). */
  spellLanguages(): Promise<string[]>;
  /** Fautes de plusieurs textes, dans l'ordre. */
  spellCheck(language: string, texts: string[]): Promise<Mistake[]>;
  /** Corrections proposées, la meilleure d'abord. */
  spellSuggest(language: string, word: string): Promise<string[]>;
  /** Ajoute un mot au dictionnaire personnel de Windows. */
  spellLearn(language: string, word: string): Promise<void>;
  /** Scanners que Windows peut joindre maintenant. */
  scanners(): Promise<Scanner[]>;
  /** Ce que sait faire un scanner. Erreur « scanner_offline » s'il ne répond pas. */
  scannerSources(id: string): Promise<ScannerSource[]>;
  /** Numérise ; les pages prises sont gardées par l'application jusqu'à `releaseScan`. */
  digitize(job: ScanJob): Promise<{ pages: ScannedPage[]; error: string | null }>;
  cancelScan(): Promise<void>;
  /** Nombre de pages prises depuis le début de la numérisation. */
  onScanProgress(cb: (pages: number) => void): Promise<() => void>;
  /** PDF des pages choisies, dans l'ordre ; `turns` : quarts de tour (sens des aiguilles d'une montre). */
  createFromScan(pages: { id: number; turns: number }[], path: string): Promise<CreatedPdf>;
  /** Oublie les pages numérisées. */
  releaseScan(): Promise<void>;
  readClipboard(): Promise<ClipboardContent>;
  /** Oublie l'image gardée par `readClipboard`. */
  releaseClipboard(): Promise<void>;
  /** Tests seulement : ce que `readClipboard` rendra (image : chemin d'un PNG). */
  e2eClipboard(content: { files: string[]; text: string | null; image: string | null }): Promise<void>;
  /** Fichiers ouverts par un second lancement (double-clic) ou déposés sur la fenêtre. */
  onExternalFiles(cb: (paths: string[]) => void): Promise<() => void>;
  /** Fermeture de la fenêtre : `cb` renvoie true pour laisser fermer. */
  onCloseRequested(cb: () => Promise<boolean>): Promise<() => void>;
  closeWindow(): Promise<void>;
  setTitle(title: string): Promise<void>;
  e2eEnabled(): Promise<boolean>;
  e2eReport(report: unknown): Promise<void>;
  /** Pause (ms) demandée par l'outil de capture pendant le scénario (0 : aucune). */
  e2ePause(): Promise<number>;
  /** Étape du scénario demandée par l'outil de test (« crash », « recover »), sinon "". */
  e2eStage(): Promise<string>;

  printers(): Promise<PrinterInfo[]>;
  /** Taille de la feuille par défaut de l'imprimante (points, en portrait), pour l'aperçu. */
  printerSheet(name: string): Promise<[number, number] | null>;
  /** Imprime ; renvoie le nombre de pages envoyées. Rejette avec « print_cancelled »,
   *  « print_forbidden » ou « print_busy » dans ces cas. */
  print(doc: number, options: PrintOptions): Promise<number>;
  cancelPrint(): Promise<void>;
  onPrintProgress(cb: (done: number, total: number) => void): Promise<() => void>;

  /** Le fichier a-t-il été modifié ou supprimé par un autre programme depuis l'ouverture ? */
  changedOnDisk(doc: number): Promise<boolean>;
  /** Relit le fichier depuis le disque (les modifications en mémoire sont abandonnées). */
  reload(doc: number): Promise<DocInfo>;

  recoverySnapshot(doc: number, path: string, fingerprint: string): Promise<void>;
  recoveryClear(path: string): Promise<void>;
  recoveryList(): Promise<RecoveryItem[]>;
  /** Rouvre la copie à la place du document d'origine (rejette avec un OpenError typé). */
  recoveryRestore(id: string, password?: string, identity?: CertSource): Promise<DocInfo>;
  recoveryDiscard(id: string): Promise<void>;

  resetPreferences(): Promise<void>;
  /** Contrat de licence, mentions des composants tiers (texte) ou leur résumé (JSON). */
  legalDocument(name: "licence" | "notices" | "summary"): Promise<string>;
  appInfo(): Promise<{ name: string; version: string; pdfium: string; dataDir: string; /** Installée par le Microsoft Store, qui la met à jour. */ store: boolean }>;
  /** Recherche une mise à jour (seulement avec l'accord de l'utilisateur). null : à jour. */
  updateCheck(): Promise<{ version: string; notes: string | null; date: string | null } | null>;
  /** Télécharge, vérifie, installe et redémarre. */
  updateInstall(): Promise<void>;
  onUpdateProgress(cb: (done: number, total: number | null) => void): Promise<() => void>;

  /** Ouvre une page des Paramètres de Windows. */
  openSettings(page: "defaultapps" | "printers"): Promise<void>;

  /** Le moteur PDF (processus à part) s'est arrêté ou ne répondait plus : il a été relancé et les
   *  documents rouverts sous le même numéro. */
  onEngineRestarted(cb: (e: EngineRestart) => void): Promise<() => void>;
  /** Tests seulement : fait planter ou bloquer le moteur pendant une demande sur `doc`. */
  e2eEngineFault(kind: "crash" | "hang", doc: number | null): Promise<void>;
}

/** Compression : images réduites à `dpi` là où elles sont posées et réencodées, ou rien que la structure (images null). */
export interface CompressOptions {
  images: { dpi: number; quality: number } | null;
  /** Photos en niveaux de gris. */
  gray?: boolean;
  /** Retirer les vignettes et les données privées d'autres logiciels. */
  private?: boolean;
  /** Retirer les balises d'accessibilité. */
  tags?: boolean;
  attachments?: boolean;
}

export type SpaceKind = "images" | "fonts" | "content" | "annots" | "attachments" | "tags" | "metadata" | "leftovers" | "structure";

/** Place prise par chaque famille d'objets (audit.rs), de la plus lourde à la plus légère. */
export interface SpaceAudit {
  total: number;
  parts: { kind: SpaceKind; bytes: number; count: number }[];
  /** Images les plus lourdes ; page à partir de 0. */
  images: { page: number | null; width: number; height: number; bytes: number; dpi: number | null }[];
}

/** Ce qui reste permis sans le mot de passe des droits. */
export interface Allowed {
  print: boolean;
  printHighQuality: boolean;
  copy: boolean;
  annotate: boolean;
  fillForms: boolean;
  modify: boolean;
}
export interface Protection {
  openPassword: string | null;
  /** Mot de passe des droits et ce qui reste permis sans lui. */
  restrictions: [string, Allowed] | null;
}

/** Certificat pour lequel protéger un document : une identité de Windows ou un fichier. */
export type CertRecipient = { kind: "store"; id: string } | { kind: "file"; path: string };
export interface Sealing {
  /** Tous les droits. */
  owners: CertRecipient[];
  readers: CertRecipient[];
  /** Ce que peuvent faire les lecteurs (null : tout). */
  allowed: Allowed | null;
}

export type FileKind = "pdf" | "images" | "pdfAndImages" | "office" | "any";
/** Extensions des images acceptées pour créer des pages. */
export const IMAGE_EXTENSIONS = ["png", "jpg", "jpeg", "jfif", "webp", "bmp", "gif", "tif", "tiff"];
/** Fichiers qu'un Office ou un LibreOffice installé sait mettre en PDF (mêmes extensions dans office.rs). */
export const OFFICE_EXTENSIONS = ["docx", "doc", "docm", "rtf", "odt", "xlsx", "xls", "xlsm", "xlsb", "ods", "pptx", "ppt", "pptm", "ppsx", "pps", "odp"];
export const isOfficePath = (p: string) => OFFICE_EXTENSIONS.includes(p.split(".").pop()?.toLowerCase() ?? "");
export const isImagePath = (p: string) => IMAGE_EXTENSIONS.includes(p.split(".").pop()?.toLowerCase() ?? "");
/** Taille des pages créées pour des images. */
export interface ImagePageOptions {
  size: { kind: "a4" } | { kind: "letter" } | { kind: "image" } | { kind: "fixed"; width: number; height: number };
  /** Marge autour de l'image (points). */
  margin: number;
}

/** Contenu du presse-papiers. Des fichiers copiés excluent le reste. */
export interface ClipboardContent {
  files: string[];
  text: string | null;
  /** `preview` : image réduite, en adresse « data: ». L'original reste côté application. */
  image: { width: number; height: number; preview: string } | null;
}
/** Page web à mettre en PDF ; papier en points. */
export interface WebPage {
  url: string;
  width: number;
  height: number;
  /** Couleurs et images de fond. */
  backgrounds: boolean;
  /** Titre, adresse et date sur chaque page. */
  header: boolean;
}
export interface CreatedPdf {
  pages: number;
  missing: number;
}
/** Faute vue par le correcteur de Windows (spelling.rs). */
export interface Mistake {
  /** Rang du texte. */
  text: number;
  start: number;
  length: number;
  /** Mot écrit deux fois de suite, à retirer. */
  repeated: boolean;
  /** Correction sûre, sinon null. */
  replacement: string | null;
}

export type OfficeTool = "office" | "libreoffice";
export interface OfficeSource {
  kind: "word" | "excel" | "powerpoint";
  /** Logiciels de cet ordinateur capables de le convertir, le plus fidèle d'abord. */
  tools: OfficeTool[];
  fromInternet: boolean;
}
export interface OfficeHow {
  tool: OfficeTool;
  /** Excel : chaque feuille réduite à la largeur d'une page. */
  onePageWide: boolean;
}

export interface Scanner {
  id: string;
  name: string;
}
export type ScanTint = "color" | "gray" | "mono";
export type ScanPaper = "a4" | "a5" | "letter" | "legal" | "full" | "auto";
/** Vitre, ou chargeur de feuilles. */
export interface ScannerSource {
  kind: "flatbed" | "feeder";
  duplex: boolean;
  tints: ScanTint[];
  resolutions: number[];
  papers: ScanPaper[];
}
export interface ScanJob {
  scanner: string;
  source: ScannerSource["kind"];
  duplex: boolean;
  tint: ScanTint;
  resolution: number;
  paper: ScanPaper;
}
export interface ScannedPage {
  id: number;
  width: number;
  height: number;
  dpi: [number, number];
  /** Image réduite, en adresse « data: ». */
  preview: string;
}
/** PDF à créer de toutes pièces (mesures en points). « image » : celle du presse-papiers lu en dernier. */
export type NewPdf =
  | { kind: "blank"; count: number; width: number; height: number }
  | { kind: "text"; text: string; page: { width: number; height: number; margin: number; family: "sans" | "serif" | "mono"; size: number } }
  | { kind: "image"; page: ImagePageOptions };

export type ImageFormat = "png" | "jpeg";
export interface ImageOptions {
  format: ImageFormat;
  /** Points par pouce (72 : taille réelle à l'écran). */
  dpi: number;
  /** Qualité JPEG (1 à 100). */
  quality: number;
  /** Commentaires et champs remplis inclus. */
  annotations: boolean;
}

export type FontFamily = "sans" | "serif" | "mono";
export interface TextStyle {
  family: FontFamily;
  bold: boolean;
  italic: boolean;
  /** Taille en points. */
  size: number;
  color: Rgb;
}
/** Bloc de texte ajouté dans le contenu d'une page (points, depuis le haut). */
export interface TextBlock {
  id: string;
  page: number;
  x: number;
  y: number;
  /** Rectangle occupé (gauche, haut, largeur, hauteur). */
  rect: [number, number, number, number];
  text: string;
  style: TextStyle;
}
/** Ligne de texte existant (points, depuis le haut). */
export interface TextLine {
  objects: number[];
  page: number;
  rect: [number, number, number, number];
  text: string;
  font: string;
  size: number;
  bold: boolean;
  italic: boolean;
  family: FontFamily;
  color: Rgb;
  embedded: boolean;
  /** Paragraphe : sa mise en page (points de la page affichée). Absente : une ligne seule. */
  layout?: TextLayout;
  /** Écrit de côté : quarts de tour (sens horaire) à donner à la page pour le lire droit ; `layout` est
   *  dans la page ainsi tournée. */
  turn?: number;
}
export interface TextLayout {
  align: "left" | "right" | "center" | "justify";
  /** Bord gauche et largeur de la colonne. */
  left: number;
  width: number;
  /** Retrait de la première ligne. */
  indent: number;
  leading: number;
  /** Première ligne de base, depuis le haut. */
  baseline: number;
  lines: number;
}
export interface TextEditResult {
  lines: TextLine[];
  /** Absents si le document est trop gros pour être remis en page. */
  paragraphs: TextLine[] | null;
  keptFont: boolean;
  /** Le paragraphe, plus long, recouvre ce qui le suit. */
  covers: boolean;
  /** Ce qui le suit est descendu pour lui faire de la place. */
  pushed: boolean;
  canUndo: boolean;
}
/** Désigne une image du contenu d'une page (matrice de son dessin, rang à matrice égale). */
export interface ImageKey {
  group: boolean;
  matrix: [number, number, number, number, number, number];
  nth: number;
}
/** Image du contenu d'une page ; `rect` : partie visible, en points depuis le haut. */
export interface PageImage extends ImageKey {
  page: number;
  rect: Box;
  pixels: [number, number];
  /** Penchée : à redimensionner en gardant les proportions. */
  angled: boolean;
}
export type ImageOp =
  | { kind: "add"; path: string; x: number; y: number }
  | { kind: "place"; image: ImageKey; rect: Box }
  | { kind: "rotate"; image: ImageKey; quarters: number }
  | { kind: "replace"; image: ImageKey; path: string }
  | { kind: "delete"; image: ImageKey };
export interface PageImagesResult {
  images: PageImage[];
  /** Rang de l'image touchée. */
  selected: number | null;
  info: DocInfo | null;
  canUndo: boolean;
  canRedo: boolean;
}

export type FormFieldKind = "text" | "checkbox" | "radio" | "combo" | "list" | "signature" | "barcode";
export interface BarcodeSettings {
  symbology: "qr" | "pdf417" | "dataMatrix";
  /** Texte toujours le même ; null : valeurs des champs `fields`. */
  fixed: string | null;
  fields: string[];
  /** Première ligne : noms des champs. */
  names: boolean;
  /** Contenu réglé par un autre logiciel. */
  foreign: boolean;
  /** Champs du document qui peuvent être codés. */
  available: string[];
}
/** Réglages d'un champ de formulaire. */
export interface FormFieldProps {
  field: FormFieldKind;
  name: string;
  label: string;
  required: boolean;
  readOnly: boolean;
  multiline: boolean;
  password: boolean;
  comb: boolean;
  /** 0 : sans limite. */
  maxLen: number;
  /** 0 : automatique. */
  fontSize: number;
  /** 0 : gauche, 1 : centre, 2 : droite. */
  align: number;
  options: string[];
  editable: boolean;
  export: string;
  border: boolean;
  barcode: BarcodeSettings | null;
}
export type FormOp =
  | { kind: "add"; field: FormFieldKind; rect: Box; base: string; choice: string }
  | { kind: "place"; items: [number, Box][] }
  | { kind: "update"; index: number; props: FormFieldProps }
  | { kind: "duplicate"; index: number }
  | { kind: "delete"; indexes: number[] }
  | { kind: "order"; indexes: number[] };
export interface FormEditResult {
  fields: Field[];
  /** Rangs des champs touchés. */
  selected: number[];
  props: FormFieldProps | null;
  /** Codes-barres redessinés qui ne se liront pas. */
  unread: UnreadBarcode[];
  info: DocInfo | null;
  canUndo: boolean;
  canRedo: boolean;
}

/** Champs créés par la détection ; `fields` et `selected` : première page où il y en a. */
export interface FormDetectResult {
  count: number;
  /** Nombre de pages qui ont reçu des champs. */
  pages: number;
  page: number;
  fields: Field[];
  selected: number[];
  /** Rien trouvé : pages numérisées (images). */
  scan: boolean;
  info: DocInfo | null;
  canUndo: boolean;
  canRedo: boolean;
}

export type TextEditOp = { kind: "list" } | { kind: "edit"; objects: number[]; expected: string; text: string; whole?: boolean };

/** Filigrane, fond, en-têtes et pieds de page. Champs remplacés page par page : {page}, {pages},
 *  {date}, {fichier} (ou {file}). */
export interface Watermark {
  text: string;
  size: number;
  color: Rgb;
  /** De 0,05 à 1. */
  opacity: number;
  diagonal: boolean;
  /** Image à la place du texte : son fichier, ou "" pour celle que le document contient déjà. */
  image?: string;
  /** Place prise par l'image, en part de la page (0,05 à 1). */
  scale: number;
  /** Dessiné derrière le contenu de la page. */
  behind: boolean;
}
/** Fond de page : image qui couvre la page (comme pour le filigrane), sinon couleur. */
export interface PageBackground {
  color: Rgb;
  image?: string;
  opacity: number;
}
export interface StampBand {
  left: string;
  center: string;
  right: string;
}
export interface StampConfig {
  watermark: Watermark | null;
  background: PageBackground | null;
  header: StampBand;
  footer: StampBand;
  /** Taille du texte des en-têtes et pieds de page (points). */
  size: number;
  color: Rgb;
  /** Distance au bord (points). */
  margin: number;
  /** Pages concernées (index à partir de 0) ; vide : toutes. */
  pages: number[];
  firstNumber: number;
}
export type StampOp = { kind: "current" } | { kind: "apply"; config: StampConfig; date: string } | { kind: "remove" } | { kind: "number"; config: Bates } | { kind: "removeNumbers" };
export type Corner = "topLeft" | "topCenter" | "topRight" | "bottomLeft" | "bottomCenter" | "bottomRight";
/** Numérotation Bates : préfixe, nombre complété par des zéros, suffixe, une page après l'autre. */
export interface Bates {
  prefix: string;
  suffix: string;
  /** Chiffres du nombre (1 à 15). */
  digits: number;
  /** Numéro de la première page. */
  start: number;
  corner: Corner;
  size: number;
  color: Rgb;
  /** Distance au bord (points). */
  margin: number;
  /** Pages numérotées (index à partir de 0) ; vide : toutes. */
  pages: number[];
}
export interface NumberedFile {
  pages: number;
  /** Signé : sa copie numérotée n'aura plus de signature valable. */
  signed: boolean;
  /** Copie écrite. */
  path: string | null;
}
export interface StampsResult {
  current: StampConfig | null;
  bates: Bates | null;
  /** Pages touchées (appliquer) ou objets retirés (retirer). */
  count: number;
  /** Document à jour (absent pour « current »). */
  info: DocInfo | null;
  canUndo: boolean;
  canRedo: boolean;
}

/** Reconnaître le texte (OCR) : langues installées dans Windows, une page (`first` : début d'une
 *  série, annulable en une fois), fin de série (nouvelle génération), retrait de la couche OCR. */
export type OcrOp =
  | { kind: "languages" }
  | { kind: "page"; page: number; lang: string | null; first: boolean; skipText: boolean }
  | { kind: "finish" }
  | { kind: "remove" };
export interface OcrLanguage {
  tag: string;
  name: string;
}
export interface OcrResult {
  languages: OcrLanguage[];
  /** Mots écrits sur la page (ou retirés). */
  words: number;
  /** Page laissée telle quelle : elle avait déjà du texte. */
  skipped: boolean;
  info: DocInfo | null;
  canUndo: boolean;
  canRedo: boolean;
}

/** Redresser et nettoyer un scan. Les pages sont étudiées une à une (`first` : début d'une série) sans
 *  que le document change ; « finish » les écrit d'un coup (annulable), « cancel » les oublie. */
export interface ScanOptions {
  /** Redresser les pages un peu penchées. */
  straighten: boolean;
  /** Remettre debout les pages couchées ou à l'envers (demande une langue d'OCR dans Windows). */
  upright: boolean;
  /** Blanchir le papier et renforcer l'encre. */
  whiten: boolean;
  /** Effacer les poussières et les bords noirs. */
  clean: boolean;
}
export type ScanOp = { kind: "page"; page: number; first: boolean; options: ScanOptions } | { kind: "finish" } | { kind: "cancel" };
export interface ScanReport {
  /** Fausse : la page n'est pas numérisée, elle reste telle quelle. */
  scanned: boolean;
  /** Degrés dont la page penchait. */
  angle: number;
  /** Quarts de tour donnés, dans le sens des aiguilles d'une montre. */
  quarters: number;
  whitened: boolean;
  specks: number;
  edges: number;
}
export interface ScanResult {
  /** Page étudiée. */
  report: ScanReport | null;
  /** Document à jour, s'il a changé. */
  info: DocInfo | null;
  canUndo: boolean;
  canRedo: boolean;
}

export type LayerOp = { kind: "list" } | { kind: "show"; index: number; on: boolean } | { kind: "all"; on: boolean } | { kind: "reset" };
export interface LayerRow {
  /** Rang du calque ; nul pour l'intitulé d'un groupe. */
  index: number | null;
  name: string;
  level: number;
  /** État que demande le document. */
  initial: boolean;
  /** Verrouillé par l'auteur. */
  locked: boolean;
}
export interface LayersResult {
  rows: LayerRow[];
  /** Calques affichés, par rang. */
  on: number[];
  changed: boolean;
  /** Les pages sont à redessiner. */
  redraw: boolean;
  /** Nombre d'articles du document. */
  articles: number;
}

/** Cadre d'un article : page (à partir de 0), rectangle en points depuis le haut à gauche. */
export interface ArticleBead {
  page: number;
  rect: Box;
}
/** Fil de lecture : cadres à lire dans l'ordre. */
export interface Article {
  /** Rang dans le document (null : nouvel article). */
  from: number | null;
  title: string;
  author: string;
  subject: string;
  beads: ArticleBead[];
}
export interface ArticlesResult {
  articles: Article[];
  /** Document à jour, après une modification. */
  info: DocInfo | null;
  canUndo: boolean;
  canRedo: boolean;
}

/** Caviarder : zones d'une page, en points PDF depuis le bas à gauche (gauche, bas, droite, haut). */
export interface RedactArea {
  page: number;
  rects: PdfRect[];
}
export interface RedactReport {
  chars: number;
  images: number;
  paths: number;
  annotations: number;
}
export interface RedactResult {
  report: RedactReport;
  info: DocInfo;
  canUndo: boolean;
  canRedo: boolean;
}

/** Nettoyer le document : ce qu'il faut retirer, et ce qui l'a été. */
export interface CleanOptions {
  metadata: boolean;
  attachments: boolean;
  scripts: boolean;
  comments: boolean;
  bookmarks: boolean;
  hiddenText: boolean;
  hiddenLayers: boolean;
}
/** Classeur Excel : ses feuilles, et comment lire les nombres. */
export interface SheetOptions {
  layout: "table" | "page" | "whole";
  numbers: "auto" | "comma" | "point" | "text";
  /** Tranche quand le document ne dit pas si le jour vient avant le mois. */
  dayFirst: boolean;
  /** Noms donnés aux feuilles, avant leur numéro. */
  tableName: string;
  pageName: string;
}
/** Présentation PowerPoint : noms donnés à ses modèles de diapositive. */
export interface SlideOptions {
  titleName: string;
  bodyName: string;
  blankName: string;
}
/** Étape d'un export vers Word, vers Excel si `sheets` est donné, vers PowerPoint si `slides` l'est (un seul à la fois). */
export type OfficeStep = { kind: "start"; target: string; sheets?: SheetOptions; slides?: SlideOptions } | { kind: "page"; page: number } | { kind: "finish" } | { kind: "cancel" };
export interface OfficeReport {
  pages: number;
  chars: number;
  tables: number;
  pictures: number;
  /** Pages faites d'une image, sans texte reconnu. */
  scanned: number;
  bytes: number;
  /** Classeur : feuilles, nombres et dates reconnus, une feuille par tableau ou non. */
  sheets: number;
  numbers: number;
  byTable: boolean;
}
export interface CleanReport {
  metadata: boolean;
  attachments: number;
  scripts: number;
  comments: number;
  bookmarks: boolean;
  hiddenText: number;
  /** Calques masqués retirés, avec leur contenu. */
  hiddenLayers: number;
  before: number;
  after: number;
}

/** Liens : cible, et opération sur une page (rectangle en points depuis le haut à gauche). */
export type LinkTarget = { kind: "uri"; uri: string } | { kind: "page"; page: number };
export type LinkOp =
  | { kind: "add"; page: number; rect: Box; target: LinkTarget }
  | { kind: "update"; page: number; rect: Box; target: LinkTarget }
  | { kind: "delete"; page: number; rect: Box };

export type PageTextOp =
  | { kind: "list" }
  | { kind: "set"; id: string | null; x: number; y: number; text: string; style: TextStyle }
  | { kind: "delete"; id: string };

/** Opération sur les pages (index à partir de 0, dans l'ordre actuel). */
/** Style des numéros de page ; « none » : le préfixe seul. */
export type LabelStyle = "decimal" | "romanLower" | "romanUpper" | "lettersLower" | "lettersUpper" | "none";

export type DocOp =
  | { kind: "describe"; description: { title: string; author: string; subject: string; keywords: string } }
  /** `restart` : les pages suivantes repartent à 1 ; `numbering` null : retour à 1, 2, 3… */
  | { kind: "number"; numbering: { pages: number[]; style: LabelStyle; prefix: string; first: number; restart: boolean } | null };

export type PageOp =
  | { kind: "rotate"; pages: number[]; quarters: number }
  | { kind: "delete"; pages: number[] }
  | { kind: "move"; pages: number[]; before: number }
  /** Marges retirées (gauche, haut, droite, bas, en points) ; null : pages entières. */
  | { kind: "crop"; pages: number[]; margins: [number, number, number, number] | null }
  | { kind: "insertBlank"; at: number; width: number; height: number }
  | { kind: "insertFile"; at: number; path: string; password: string | null; pages: number[] | null }
  | { kind: "replace"; pages: number[]; path: string; from: number[]; keepComments: boolean }
  | { kind: "undo" }
  | { kind: "redo" };

export interface PagesResult {
  info: DocInfo;
  /** Ancien index → nouvel index (null : page supprimée) ; absent après annuler / rétablir. */
  map: (number | null)[] | null;
  canUndo: boolean;
  canRedo: boolean;
}

/** Relance du moteur PDF après un arrêt. */
export interface EngineRestart {
  /** « crash » : plantage ; « hang » : ne répondait plus ; « unavailable » : ne redémarre pas. */
  reason: "crash" | "hang" | "unavailable";
  /** Document sur lequel le moteur travaillait au moment de l'arrêt. */
  culprit: number | null;
  /** Documents rouverts : depuis leur dernière copie de récupération ou depuis le fichier. */
  docs: { id: number; info: DocInfo; from: "snapshot" | "file" }[];
  /** Documents fermés (fichier disparu, ou document qui fait tomber le moteur à chaque fois). */
  closed: number[];
}

/** 100 % = taille réelle : 1 point PDF = 96/72 pixels CSS. */
export const PT_TO_CSS = 96 / 72;
export const TILE = 512;

/** Largeur des vignettes (px CSS). */
export const THUMB_WIDTH = 120;

/** Échelle de la vignette d'une page : une seule tuile, partagée avec l'aperçu flou affiché
 *  pendant le rendu de la page (même URL, donc même image en cache). */
export function thumbScale(pw: number, ph: number, dpr: number): number {
  const s = Math.min((THUMB_WIDTH * dpr) / pw, (TILE - 2) / ph, (TILE - 2) / pw);
  return Math.round(s * 10000) / 10000;
}
