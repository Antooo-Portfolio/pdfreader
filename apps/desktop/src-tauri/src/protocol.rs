//! Échanges entre l'application et le processus moteur (même exécutable, lancé avec
//! `--engine-host`). Chaque message est une trame : longueur de l'en-tête JSON (u32 LE),
//! longueur des données binaires (u32 LE), l'en-tête, puis les données (tuile WebP, miniature,
//! image de signature, pièce jointe). Les deux côtés sont le même binaire : mêmes types.

use std::io::{self, Read, Write};
use std::path::PathBuf;

use pdfreader_engine as eng;
use serde::{Deserialize, Serialize};

/// Taille maximale d'une trame (en-tête ou données) : au-delà, le flux est considéré corrompu.
const MAX_PART: u32 = 1 << 30;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocInfo {
    pub id: u32,
    pub path: String,
    pub name: String,
    pub title: Option<String>,
    pub page_count: i32,
    /// Taille de chaque page en points PDF (largeur, hauteur), rotation comprise.
    pub pages: Vec<[f32; 2]>,
    /// Numéros affichés, quand le document en a d'autres que 1, 2, 3… (i, ii, A-1).
    pub labels: Option<Vec<String>>,
    pub encrypted: bool,
    /// Protégé par certificat (et non par mot de passe).
    pub sealed: bool,
    pub has_form: bool,
    pub is_xfa: bool,
    /// Signatures numériques présentes : réécrire le fichier les rendrait non valides.
    pub signature_count: usize,
    pub permissions: serde_json::Value,
    /// Nombre de pièces jointes (panneau affiché seulement s'il y en a).
    pub attachment_count: u16,
    /// Le fichier porte la « marque du Web » (téléchargé) : vue protégée.
    pub from_internet: bool,
    /// Les signets peuvent être modifiés (document non chiffré).
    pub bookmarks_editable: bool,
    /// Empreinte du fichier (clé des récents et de l'état de vue).
    pub fingerprint: String,
    /// Dernier état de vue mémorisé, rempli par la commande `doc_open`.
    pub view_state: Option<serde_json::Value>,
    /// Change à chaque rechargement (après enregistrement) : invalide le cache des tuiles.
    pub generation: u32,
}

/// Résultat d'une ouverture ; la miniature voyage dans les données binaires de la trame.
#[derive(Debug, Serialize, Deserialize)]
pub struct OpenResult {
    pub info: DocInfo,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveResult {
    pub path: String,
    pub bytes: u64,
    pub generation: u32,
    pub fingerprint: String,
    pub old_fingerprint: String,
}

/// Opération sur les commentaires d'une page.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum AnnotOp {
    List,
    Markup { kind: String, rects: Vec<[f32; 4]>, color: [u8; 3], opacity: f32, author: String },
    Note { x: f32, y: f32, contents: String, color: [u8; 3], author: String },
    Ink { strokes: Vec<Vec<[f32; 2]>>, color: [u8; 3], opacity: f32, width: f32, author: String },
    Update { id: String, patch: eng::annotations::AnnotPatch },
    Text { x: f32, y: f32, text: String, size: f32, color: [u8; 3], author: String },
    Mark { x: f32, y: f32, size: f32, cross: bool, color: [u8; 3], author: String },
    TextBox { rect: [f32; 4], text: String, size: f32, color: [u8; 3], filled: bool, anchor: Option<[f32; 2]>, author: String },
    /// L'image PNG voyage dans les données binaires de la trame.
    Image { rect: [f32; 4], kind: String, author: String },
    Delete { id: String },
    Shape { kind: String, points: Vec<[f32; 2]>, color: [u8; 3], opacity: f32, width: f32, fill: Option<[u8; 3]>, author: String },
    Stamp { x: f32, y: f32, preset: String, label: String, subtitle: Option<String>, author: String },
    /// Tampon personnalisé ; son image PNG, s'il en a une, voyage dans les données binaires.
    CustomStamp { x: f32, y: f32, look: eng::fill::StampLook, author: String },
    /// Fichier joint ; son contenu voyage dans les données binaires.
    File { x: f32, y: f32, name: String, color: [u8; 3], author: String },
    Reply { parent: String, contents: String, author: String },
    /// Ajoute une réaction, ou retire la même du même auteur.
    React { parent: String, reaction: String, author: String },
    Status { id: String, status: Option<String>, marked: Option<bool>, author: String },
}

/// Où est un fichier joint : dans la liste du document (rang), ou sur un commentaire.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AttachmentSource {
    Document(u16),
    Comment { page: i32, id: String },
}

/// Demande envoyée au moteur. Les numéros de document sont choisis par l'application : après un
/// redémarrage du moteur, les documents sont rouverts sous le même numéro.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "cmd")]
pub enum Request {
    /// `shown_as` : le fichier lu est une copie de récupération, présentée (et enregistrée) sous
    /// le chemin du document d'origine.
    Open { doc: u32, path: PathBuf, shown_as: Option<PathBuf>, password: Option<String>, identity: Option<eng::certs::Source>, generation: u32 },
    TextLayer { doc: u32, page: i32 },
    /// Lecture par les balises (titres, listes, tableaux…) ; `null` si la page n'en a pas.
    Reading { doc: u32, page: i32 },
    Annot { doc: u32, page: i32, op: AnnotOp },
    Save { doc: u32, path: Option<PathBuf>, force: bool },
    CountHighlights { doc: u32, page: i32 },
    /// Impression : avance d'une page chaque fois que le moteur n'a rien d'autre à faire ; la
    /// progression arrive en événements.
    Print { doc: u32, opts: eng::print_win::PrintOptions },
    CancelPrint,
    /// Copie de récupération : enregistre l'état actuel ailleurs, sans toucher au document ouvert.
    Snapshot { doc: u32, target: PathBuf },
    /// Le fichier a-t-il été modifié (ou supprimé) par un autre programme depuis l'ouverture ?
    ChangedOnDisk { doc: u32 },
    /// Relit le fichier depuis le disque (abandonne les modifications en mémoire).
    Reload { doc: u32 },
    Fields { doc: u32, page: i32 },
    SetField { doc: u32, page: i32, index: i32, input: eng::fill::FieldInput, scripts: bool },
    Links { doc: u32, page: i32 },
    Bookmarks { doc: u32 },
    Properties { doc: u32 },
    /// Bords vides autour du contenu d'une page.
    PageEdges { doc: u32, page: i32 },
    /// Propriétés (titre, auteur…) ou numéros des pages.
    EditDocument { doc: u32, op: DocOp },
    /// Remplace les signets (écrits au prochain enregistrement).
    SetBookmarks { doc: u32, items: Vec<eng::outline::OutlineItem> },
    Attachments { doc: u32 },
    AttachmentBytes { doc: u32, source: AttachmentSource },
    SearchSnippets { doc: u32, from: i32, count: i32, query: String, match_case: bool, whole_word: bool, already: usize },
    Search { doc: u32, from: i32, count: i32, query: String, match_case: bool, whole_word: bool },
    Close { doc: u32 },
    Tile { doc: u32, page: i32, scale: f32, x: i32, y: i32, size: i32 },
    /// Modifier le texte existant d'une page (lignes ; annulable avec les pages).
    TextEdit { doc: u32, page: i32, op: TextEditOp },
    /// Texte écrit dans le contenu d'une page (pas un commentaire).
    PageText { doc: u32, page: i32, op: PageTextOp },
    /// Organiser les pages du document ouvert (annulable).
    Pages { doc: u32, op: PageOp },
    /// Filigrane, en-têtes et pieds de page (annulable avec les pages).
    Stamps { doc: u32, op: StampOp },
    /// Reconnaître le texte (OCR) : page par page, puis « finish » (annulable avec les pages).
    Ocr { doc: u32, op: OcrOp },
    /// Redresser et nettoyer un scan : page par page, puis « finish » (annulable avec les pages).
    Scan { doc: u32, op: ScanOp },
    /// Calques : liste, et affichage choisi (le document ne change pas).
    Layers { doc: u32, op: LayerOp },
    /// Caviarder : supprime réellement ce qui est sous les zones, recouvertes de `fill`
    /// (annulable avec les pages ; le document est ensuite enregistré en entier).
    Redact { doc: u32, areas: Vec<RedactArea>, fill: [u8; 3] },
    /// Ajouter, modifier ou supprimer un lien (annulable avec les pages).
    EditLink { doc: u32, op: eng::links::LinkOp },
    /// Articles (fils de lecture) : liste, ou remplacement par `list` (annulable avec les pages).
    Articles { doc: u32, list: Option<Vec<eng::articles::Article>> },
    /// Images du contenu d'une page : liste (`op` absent), ajout, placement, remplacement, suppression
    /// (annulables avec les pages).
    PageImages { doc: u32, page: i32, op: Option<eng::pageimages::ImageOp> },
    /// Champs de formulaire d'une page : création, réglages, ordre, suppression (annulables avec les
    /// pages). Sans `op` : les réglages du champ `select`.
    FormEdit { doc: u32, page: i32, op: Option<eng::formedit::FormOp>, select: Option<i32> },
    /// Repérer les espaces à remplir de la page (`page` absent : tout le document) et en faire des
    /// champs (annulable avec les pages). `bases` : nom des champs sans libellé, par type.
    FormDetect { doc: u32, page: Option<i32>, bases: std::collections::HashMap<eng::formedit::FieldKind, String>, choice: String },
    /// Identités numériques : liste, vérification d'un fichier .pfx, création.
    Certs { op: CertOp },
    /// Signe avec un certificat, enregistre et rouvre. Données : signature dessinée (`picture` octets)
    /// puis image du texte (le reste).
    Sign { doc: u32, req: SignRequest, picture: usize, target: Option<PathBuf> },
    /// Contrôle les signatures numériques du fichier enregistré.
    Signatures { doc: u32 },
    /// Début du fichier, jusqu'à `end` : la version que voyait un signataire.
    SignedVersion { doc: u32, end: u64 },
    /// Compare le texte de deux documents ouverts (`doc` : l'ancien). Aucun n'est modifié.
    Compare { doc: u32, other: u32 },
    /// Compare l'aspect de deux pages, ou relève les images d'une page sans équivalent.
    CompareLook { doc: u32, other: u32, old: Option<i32>, new: Option<i32> },
    /// Écrit des pages dans un nouveau fichier.
    ExtractPages { doc: u32, pages: Vec<i32>, target: PathBuf },
    /// Découpe le document en fichiers de `per_file` pages dans `folder` ; renvoie les chemins écrits.
    SplitPages { doc: u32, per_file: i32, folder: PathBuf },
    /// Combine des fichiers PDF et des images (une page par image), dans l'ordre, en un nouveau
    /// fichier ; renvoie le nombre de pages.
    Combine { sources: Vec<PathBuf>, target: PathBuf, image_page: eng::images::ImagePageOptions },
    /// Numérotation Bates d'une série : lit un fichier fermé (pages, signature) ou, avec un réglage,
    /// en écrit une copie numérotée dans le dossier. L'original ne change pas.
    NumberFile { path: PathBuf, numbering: Option<(eng::bates::Bates, PathBuf)> },
    /// Cherche dans quelques pages d'un fichier fermé (recherche dans un dossier). Le fichier reste
    /// ouvert jusqu'à sa dernière page.
    FindInFile { path: PathBuf, from: i32, count: i32, query: String, match_case: bool, whole_word: bool },
    /// Crée un fichier : pages blanches, texte mis en pages, ou image (son contenu voyage dans les
    /// données binaires de la trame).
    Create { content: NewContent, target: PathBuf },
    /// Protège le document par mot de passe (AES-256), ou retire la protection (`protection`
    /// absente), puis l'enregistre sur place ou sous `target` et le rouvre.
    Protect { doc: u32, protection: Option<eng::security::Protection>, target: Option<PathBuf> },
    /// Protège le document par certificat.
    Seal { doc: u32, sealing: eng::pubsec::Sealing, target: Option<PathBuf> },
    /// Ce qui prend de la place dans le fichier, tel qu'il est enregistré.
    Audit { doc: u32 },
    /// Compresse le document (images réduites et réencodées, structure compacte), sur place ou sous
    /// `target`, puis le rouvre.
    Compress { doc: u32, options: eng::compress::CompressOptions, target: Option<PathBuf> },
    /// Nettoyer le document (informations cachées), sur place ou dans une copie.
    Clean { doc: u32, options: eng::clean::CleanOptions, target: Option<PathBuf> },
    /// Texte des pages (toutes si `pages` est vide) écrit dans un fichier texte UTF-8.
    ExportText { doc: u32, pages: Vec<i32>, target: PathBuf },
    /// Étape d'un export vers Word ou Excel (un seul à la fois).
    ExportOffice { doc: u32, step: OfficeStep },
    /// Exporte une page en image. `unique` : si le fichier existe, « nom (2).ext »…
    ExportImage { doc: u32, page: i32, options: eng::export::ImageOptions, target: PathBuf, unique: bool },
    /// Tests de bout en bout seulement (PDFREADER_E2E) : arrêt brutal ou blocage du moteur.
    TestCrash { doc: Option<u32> },
    TestHang { doc: Option<u32> },
}

impl Request {
    /// Document concerné (pour savoir lequel a fait tomber le moteur).
    pub fn doc(&self) -> Option<u32> {
        use Request::*;
        match self {
            Open { doc, .. }
            | TextLayer { doc, .. }
            | Reading { doc, .. }
            | Annot { doc, .. }
            | Save { doc, .. }
            | CountHighlights { doc, .. }
            | Print { doc, .. }
            | Snapshot { doc, .. }
            | ChangedOnDisk { doc }
            | Reload { doc }
            | Fields { doc, .. }
            | SetField { doc, .. }
            | Links { doc, .. }
            | Bookmarks { doc }
            | Properties { doc }
            | PageEdges { doc, .. }
            | EditDocument { doc, .. }
            | SetBookmarks { doc, .. }
            | Attachments { doc }
            | Signatures { doc }
            | SignedVersion { doc, .. }
            | AttachmentBytes { doc, .. }
            | SearchSnippets { doc, .. }
            | Search { doc, .. }
            | Close { doc }
            | Pages { doc, .. }
            | Stamps { doc, .. }
            | Ocr { doc, .. }
            | Scan { doc, .. }
            | Layers { doc, .. }
            | Redact { doc, .. }
            | EditLink { doc, .. }
            | Articles { doc, .. }
            | PageImages { doc, .. }
            | FormEdit { doc, .. }
            | FormDetect { doc, .. }
            | Compare { doc, .. }
            | Sign { doc, .. }
            | CompareLook { doc, .. }
            | PageText { doc, .. }
            | TextEdit { doc, .. }
            | ExtractPages { doc, .. }
            | SplitPages { doc, .. }
            | ExportImage { doc, .. }
            | Protect { doc, .. }
            | Seal { doc, .. }
            | Audit { doc }
            | Compress { doc, .. }
            | Clean { doc, .. }
            | ExportText { doc, .. }
            | ExportOffice { doc, .. }
            | Tile { doc, .. } => Some(*doc),
            TestCrash { doc } | TestHang { doc } => *doc,
            CancelPrint | FindInFile { .. } | Combine { .. } | NumberFile { .. } | Create { .. } | Certs { .. } => None,
        }
    }

    /// La demande peut-elle changer le document ? Dans le doute, oui.
    pub fn edits(&self) -> bool {
        use Request::*;
        !matches!(
            self,
            Open { .. }
                | Annot { op: AnnotOp::List, .. }
                | TextLayer { .. }
                | Reading { .. }
                | Layers { .. }
                | Articles { list: None, .. }
                | CountHighlights { .. }
                | Print { .. }
                | Snapshot { .. }
                | Save { .. }
                | ChangedOnDisk { .. }
                | Reload { .. }
                | Fields { .. }
                | Links { .. }
                | Bookmarks { .. }
                | SetBookmarks { .. }
                | Properties { .. }
                | Audit { .. }
                | PageEdges { .. }
                | Attachments { .. }
                | AttachmentBytes { .. }
                | Signatures { .. }
                | SignedVersion { .. }
                | SearchSnippets { .. }
                | Search { .. }
                | Close { .. }
                | Compare { .. }
                | CompareLook { .. }
                | ExtractPages { .. }
                | SplitPages { .. }
                | ExportImage { .. }
                | ExportText { .. }
                | ExportOffice { .. }
                | Scan { op: ScanOp::Page { .. } | ScanOp::Cancel, .. }
                | Tile { .. }
        )
    }

    /// Délai au-delà duquel un moteur muet est considéré bloqué. Les opérations qui lisent ou
    /// écrivent tout le fichier ont droit à beaucoup plus de temps que l'affichage.
    pub fn patience(&self) -> std::time::Duration {
        use Request::*;
        let secs = match self {
            Open { .. }
            | Save { .. }
            | Snapshot { .. }
            | Reload { .. }
            | AttachmentBytes { .. }
            | Search { .. }
            | SearchSnippets { .. }
            | Pages { .. }
            | Stamps { .. }
            | Ocr { .. }
            | Scan { .. }
            | Redact { .. }
            | EditLink { .. }
            | Articles { list: Some(_), .. }
            | EditDocument { .. }
            | PageImages { .. }
            | FormEdit { .. }
            | FormDetect { .. }
            | Compare { .. }
            | Signatures { .. }
            | SignedVersion { .. }
            | Sign { .. }
            | Certs { .. }
            | TextEdit { .. }
            | ExtractPages { .. }
            | SplitPages { .. }
            | ExportImage { .. }
            | Protect { .. }
            | Seal { .. }
            | Compress { .. }
            | Clean { .. }
            | ExportText { .. }
            | ExportOffice { .. }
            | Combine { .. }
            | NumberFile { .. }
            | Create { .. } => 600,
            // Lus sans que l'utilisateur le demande : un fichier qui bloque ne doit pas tout retenir.
            Layers { .. } | Articles { .. } | Audit { .. } => 60,
            _ => 30,
        };
        std::time::Duration::from_secs(secs)
    }
}

/// Contenu d'un PDF créé de toutes pièces.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NewContent {
    Blank { count: i32, width: f32, height: f32 },
    Text { text: String, page: eng::create::TextPageOptions },
    Image { page: eng::images::ImagePageOptions },
}

/// Fichier créé : nombre de pages, caractères qu'aucune police n'a su écrire.
#[derive(Debug, Serialize, Deserialize)]
pub struct Created {
    pub pages: usize,
    pub missing: usize,
}

/// Export vers Word, Excel ou PowerPoint, page par page : l'interface suit l'avancement et peut arrêter entre deux pages.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum OfficeStep {
    /// Prépare une copie du document ; refuse tout de suite un fichier de sortie déjà ouvert ailleurs.
    /// `sheets` : classeur Excel, rangé ainsi ; `slides` : présentation PowerPoint ; aucun, document Word.
    Start { target: PathBuf, sheets: Option<pdfreader_engine::xlsx::SheetOptions>, slides: Option<pdfreader_engine::pptx::SlideOptions> },
    Page { page: i32 },
    /// Écrit le fichier et rend le bilan.
    Finish,
    Cancel,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CertOp {
    List,
    Check { source: eng::certs::Source },
    Create { new: eng::certs::NewIdentity },
    /// Certificat d'une personne pour qui protéger un document.
    Describe { recipient: eng::certs::Recipient },
    /// Écrit le certificat d'une identité, sans sa clé.
    SavePublic { source: eng::certs::Source, path: PathBuf },
}

/// Signature numérique demandée : où, avec quelle identité, et ce qu'on y lit.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignRequest {
    pub page: i32,
    /// Champ de signature existant (rang sur la page) ; sinon, un champ est créé dans `rect`.
    pub field: Option<i32>,
    pub rect: [f32; 4],
    pub source: eng::certs::Source,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub location: String,
    pub lines: Vec<String>,
    /// Certifier (1 à 3) : voir `eng::sign::Request`.
    #[serde(default)]
    pub certify: Option<u8>,
    /// Adresse du service qui atteste la date et l'heure ; sans elle, rien n'est envoyé.
    #[serde(default)]
    pub timestamp: Option<String>,
}

/// Texte existant : lignes et paragraphes de la page, ou nouveau texte de l'un d'eux (vide : effacé).
/// `whole` : paragraphe, remis en page.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TextEditOp {
    List,
    Edit {
        objects: Vec<i32>,
        expected: String,
        text: String,
        #[serde(default)]
        whole: bool,
    },
}

/// Texte ajouté dans une page : liste des blocs, ajout ou remplacement (`id`), suppression.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PageTextOp {
    List,
    Set { id: Option<String>, x: f32, y: f32, text: String, style: eng::pagetext::TextStyle },
    Delete { id: String },
}

/// Filigrane, en-têtes et pieds de page : réglage en place, application (remplace l'ancien jeu ;
/// `date` remplit {date}), retrait.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum StampOp {
    Current,
    Apply { config: Box<eng::stamps::StampConfig>, date: String },
    Remove,
    /// Numérotation Bates, à part des en-têtes et pieds de page.
    Number { config: Box<eng::bates::Bates> },
    RemoveNumbers,
}

/// Reconnaître le texte : langues disponibles ; une page (`first` : début d'une série, l'état
/// d'avant est mémorisé pour annuler ; `skip_text` : page laissée telle quelle si elle a déjà du
/// texte) ; fin de série (le document change de génération) ; retrait de la couche OCR.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum OcrOp {
    Languages,
    Page { page: i32, lang: Option<String>, first: bool, skip_text: bool },
    Finish,
    Remove,
}

/// Redresser et nettoyer un scan : une page étudiée (`first` : début d'une série ; le document ne
/// change pas encore), puis les pages étudiées sont écrites d'un coup, ou oubliées.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ScanOp {
    Page { page: i32, first: bool, options: eng::scans::ScanOptions },
    Finish,
    Cancel,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LayerOp {
    List,
    Show { index: usize, on: bool },
    All { on: bool },
    /// Retour à l'affichage que demande le document.
    Reset,
}

/// Zones à caviarder d'une page : points PDF depuis le bas à gauche de la page affichée
/// (gauche, bas, droite, haut).
#[derive(Debug, Serialize, Deserialize)]
pub struct RedactArea {
    pub page: i32,
    pub rects: Vec<[f32; 4]>,
}

/// Modification qui porte sur tout le document.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DocOp {
    Describe { description: eng::metadata::Description },
    /// Sans `numbering` : retour à 1, 2, 3…
    Number { numbering: Option<eng::labels::Numbering> },
}

/// Opération sur les pages (index dans l'ordre actuel du document).
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PageOp {
    /// `quarters` : 1 = quart de tour horaire, -1 = antihoraire.
    Rotate { pages: Vec<i32>, quarters: i32 },
    Delete { pages: Vec<i32> },
    /// Avant la page `before` (nombre de pages : à la fin).
    Move { pages: Vec<i32>, before: i32 },
    /// Marges retirées de la partie visible (gauche, haut, droite, bas, en points, telles qu'à
    /// l'affichage) ; absentes : pages entières.
    Crop { pages: Vec<i32>, margins: Option<[f32; 4]> },
    InsertBlank { at: i32, width: f32, height: f32 },
    /// Pages d'un autre PDF (toutes si `pages` est absent), ou une image (page de la taille des
    /// pages voisines).
    InsertFile { at: i32, path: PathBuf, password: Option<String>, pages: Option<Vec<i32>> },
    /// Les pages `pages` prennent le contenu des pages `from` d'un autre PDF, ou d'une image.
    Replace {
        pages: Vec<i32>,
        path: PathBuf,
        from: Vec<i32>,
        #[serde(rename = "keepComments")]
        keep_comments: bool,
    },
    Undo,
    Redo,
}

/// En-tête envoyé par l'application.
#[derive(Debug, Serialize, Deserialize)]
pub struct Envelope {
    pub id: u64,
    #[serde(flatten)]
    pub req: Request,
}

/// En-tête envoyé par le moteur : réponse (`ok` ou `err`) ou progression d'une impression.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Answer {
    Ok { id: u64, value: serde_json::Value },
    Err { id: u64, error: serde_json::Value },
    Progress { id: u64, done: usize, total: usize },
}

pub fn write_frame(w: &mut impl Write, header: &impl Serialize, data: &[u8]) -> io::Result<()> {
    let head = serde_json::to_vec(header).map_err(io::Error::other)?;
    let mut buf = Vec::with_capacity(8 + head.len() + data.len());
    buf.extend_from_slice(&(head.len() as u32).to_le_bytes());
    buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
    buf.extend_from_slice(&head);
    buf.extend_from_slice(data);
    w.write_all(&buf)?;
    w.flush()
}

/// Lit une trame ; `Ok(None)` en fin de flux (l'autre côté s'est arrêté).
pub fn read_frame<T: for<'de> Deserialize<'de>>(r: &mut impl Read) -> io::Result<Option<(T, Vec<u8>)>> {
    let mut lens = [0u8; 8];
    match r.read_exact(&mut lens) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let hl = u32::from_le_bytes(lens[..4].try_into().unwrap());
    let dl = u32::from_le_bytes(lens[4..].try_into().unwrap());
    if hl > MAX_PART || dl > MAX_PART {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "trame démesurée"));
    }
    let mut head = vec![0u8; hl as usize];
    r.read_exact(&mut head)?;
    let mut data = vec![0u8; dl as usize];
    r.read_exact(&mut data)?;
    let header = serde_json::from_slice(&head).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Some((header, data)))
}
