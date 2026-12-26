# Journal de construction

Une ligne par écran ou par jalon : date, état, ce qui manque, ce qui a été plus dur que prévu.

## M1 — tranche verticale (2026-11-09)

Parcours validé de bout en bout, **dans l'application installée** par le setup :
installer `PDFReader_0.1.0_x64-setup.exe` (6,2 Mo, sans droits admin) → ouvrir un PDF passé en
argument (équivalent du double-clic) → première tuile affichée en 57 à 118 ms → couche de texte
(500 mots) → sélection d'un mot → surlignage → Ctrl+S (incrémental, original intact, /AP présente,
drapeau Imprimer) → fermeture → réouverture : le surlignage est là → fichier ajouté aux récents.
Scénario automatique : `PDFREADER_E2E=rapport.json PDFReader.exe fichier.pdf` (voir
`packages/viewer/src/e2e.ts`). Instance unique vérifiée : un second lancement ouvre son fichier dans
un nouvel onglet de la fenêtre existante.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| S03 Vue document | 2026-11-09 | partiel (brut, comme prévu en M1) | panneaux latéraux, recherche, autres annotations, rotation, modes d'affichage, menu de zoom « ajuster », aperçu basse résolution, sélection au clavier, liens | positionner la couche de texte (mise à l'échelle horizontale mot par mot) ; une fausse alerte « apparence absente » due à un contrôle mal écrit (`'AP'` au lieu de `'/AP'` avec pikepdf), 30 minutes perdues |
| S01 Accueil | 2026-11-09 | partiel (récents seulement, comme prévu) | favoris, recherche, vue grille, onglets Récents / Favoris | rien |
| S04 Mot de passe | 2026-11-09 | codé, non testé | test de bout en bout avec `09-chiffre-aes256.pdf` | — |
| Installation | 2026-11-09 | fait | ProgID de l'association à renommer (`PDF` → `PDFReader.Document`) ; l'installeur Tauri écrit la valeur par défaut de `HKCU\Software\Classes\.pdf` (sans effet tant que Windows a un choix utilisateur, mais contraire au principe « proposer, pas imposer ») → modèle NSIS personnalisé en M2 | — |

### Définition de « fini » (M1)

- [x] parcours complet sans erreur, dans l'app installée
- [x] états : vide (aucun récent), chargement (ouverture), erreurs (introuvable, endommagé, mot de passe, fichier modifié ailleurs, fichier verrouillé), modifications non enregistrées
- [~] clavier seul : ouvrir, enregistrer, fermer, zoomer, naviguer, changer d'onglet : oui ; **sélectionner du texte au clavier : non** (prévu en M2)
- [~] largeurs : appli de bureau, fenêtre minimale 640 px ; 390 px sans objet
- [x] aucun texte repris de l'original
- [x] features.csv mis à jour (must : 8 oui, 14 partiels, 32 non)
- [x] captures : `replica/clone-screens/S01.png`, `S03.png`
- [ ] test manuel avec NVDA
- [x] commits : voir l'historique git

### Notes techniques

- Le banc WebView du spike M0 (`apps/desktop/src/main.ts`) a été remplacé par la vraie interface ; ses résultats restent dans `replica/m0-report.md`.
- PDFium écrit une clé privée `/PDFIUM_HasGeneratedAP` dans les annotations dont il génère l'apparence : sans effet ailleurs, à retirer plus tard si on veut des fichiers parfaitement propres.
- La sauvegarde écrit maintenant directement dans un fichier temporaire (plus de copie en mémoire), même pour 2 Go.

## M2 — lot « lecture », recherche, vignettes, signets (2026-11-09)

Validé dans l'application compilée en release, par le scénario automatique étendu
(`PDFREADER_E2E`, partie `m2` de `packages/viewer/src/e2e.ts`) et par des tests du moteur
(`cargo test -p pdfreader-engine --test all reading::`, sur un PDF fabriqué dans le test : liens, signets
imbriqués, recherche, droits ; plus les droits du fichier AES-256 du corpus).

Résultats du scénario : signets lus ; recherche moteur de « contrat » dans 10 pages en 31 ms
(85 résultats) ; recherche par Ctrl+F dans l'interface (« 1 sur 85 », résultat courant surligné) ;
rotation à 90° : la page passe en paysage et la sélection d'un mot donne les mêmes coordonnées PDF
qu'avant (écart maximal 0,6 pt) ; fichier AES-256 : `password_required` sans mot de passe,
`wrong_password` avec un mauvais, ouverture avec le bon, copie interdite et impression autorisée
lues correctement. Contrôles visuels par captures : deux pages en continu + page entière + panneau
Vignettes avec la page 37 restaurée (S06), thème sombre + vue tournée + panneau Signets (S07), une
page à la fois (fenêtre de 1100 px), dialogue de mot de passe (S04).

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| S03 Vue document | 2026-11-09 | partiel | annotations autres que le surlignage, bandeaux formulaire / signé / vue protégée, sélection au clavier, annulation des tuiles invisibles, table des polices CJK, barre d'actions rapides | l'ancrage du défilement quand le zoom, la rotation ou le mode changent ; la page restaurée était écrasée par un premier calcul de défilement fait avant que la zone soit mesurée (corrigé) |
| S04 Mot de passe | 2026-11-09 | fait | — | — |
| S05 Recherche | 2026-11-09 | partiel | recherche avancée (commentaires, signets, plusieurs PDF : M3), option « ignorer les accents », capture d'écran (la barre ne s'ouvre qu'au clavier, l'outil de capture ne sait pas taper) | le gestionnaire de clavier appelait `contains()` sur une cible qui n'est pas un élément (événement envoyé à `window`) : exception silencieuse, Ctrl+F sans effet dans le test (corrigé) |
| S06 Vignettes | 2026-11-09 | fait (lecture) | menu contextuel pivoter / supprimer / insérer / extraire (outils de pages, phase 2), sélection multiple | — |
| S07 Signets | 2026-11-09 | fait (lecture) | ajouter / renommer / supprimer (M3) | — |
| Accueil (S01) | 2026-11-09 | inchangé | favoris, recherche, grille | — |

### Notes techniques

- Rotation de la vue : la page entière (tuiles, résultats, texte, liens) est tournée d'un bloc en
  CSS ; les tuiles restent rendues sans rotation (cache partagé). `selection.ts` ramène les
  rectangles de la sélection sur la page non tournée avant de les fusionner par ligne.
- Mise en page calculée dans `layout.ts` (fonctions pures) : rangées d'une ou deux pages, position
  absolue de chaque page, seules les rangées proches de l'écran sont montées.
- L'aperçu flou d'une page utilise exactement l'URL de sa vignette : une seule image en cache.
- Après Ctrl+S, l'empreinte du fichier change : `Db::rekey` la reporte sur le récent et sur son
  état de vue (sinon la vue mémorisée était perdue à chaque enregistrement).
- Les liens web passent par la commande `open_url`, qui n'accepte que http, https et mailto, et
  seulement après la boîte de confirmation.
- Les signets d'un PDF piégé sont bornés (20 000 entrées, profondeur 48).
- Non fait dans ce lot : table de correspondance des polices CJK (`FPDF_SetSystemFontInfo`),
  sélection du texte au clavier, Lingui (FR / EN).

## M2 — lots « accueil » et « annotations » (2026-11-09)

Validé dans l'application compilée en release par le scénario automatique (partie `annotations`
de `packages/viewer/src/e2e.ts`, 11 contrôles) et par un test du moteur
(`cargo test -p pdfreader-engine --test all annotations::`).

Scénario : nom d'auteur changé puis utilisé ; souligné d'un mot sélectionné ; note (son éditeur
s'ouvre) ; dessin ; souligné passé du rouge au bleu ; dessin effacé ; gestes simulés à la souris
(outil Dessin au clavier « D », tracé sur la page, barre de style de l'outil, sélection du tracé
par un clic, barre « Sélection : Dessin », suppression par la touche Suppr) ; panneau Commentaires
avec les trois commentaires de la page ; enregistrement, fermeture, réouverture : souligné bleu et
note (texte et auteur) toujours là. Test du moteur : création des quatre types, lecture (couleur,
opacité, auteur, dates, zones, tracés), rendu vérifié au pixel (surlignage, tracé, icône de note),
changement de couleur visible au rendu, suppression, enregistrement incrémental et relecture.
Captures : accueil en vignettes avec favoris (S01), panneau Commentaires (S08) ; éditeur de note
et barre de propriétés vérifiés sur des images prises pendant le scénario (variable
`PDFREADER_E2E_PAUSE`).

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| S01 Accueil | 2026-11-09 | fait (local) | onglets Fichiers / Accords (services en ligne : sans objet), panneau « Détails rapides » | — |
| S03 Vue document (annotations) | 2026-11-09 | partiel | zone de texte et légende, formes, tampons, déplacer ou redimensionner un commentaire, annuler / rétablir | PDFium refuse de lire ou de changer la couleur d'une annotation qui a déjà une apparence : la couleur est lue sur les tracés de l'apparence, et une modification retire d'abord l'apparence (et l'indicateur privé de PDFium, qui sinon bloque la régénération) |
| S08 Commentaires | 2026-11-09 | partiel | réponses et statuts (should, M3), filtre par couleur, non lus | — |

### Notes techniques

- Module `crates/engine/src/annotations.rs` : tout en API brute `FPDFAnnot_*`. Identifiant d'un
  commentaire : son /NM (posé à la création), sinon son rang sur la page ; l'interface relit la
  liste de la page après chaque modification.
- Opacité : l'alpha de `FPDFAnnot_SetColor` devient /CA ; lecture par `FPDFAnnot_GetNumberValue`.
- Le tracé en cours de dessin est gardé dans une référence et non dans l'état React : avec des
  mouvements rapides, des points se perdaient (trouvé par le scénario).
- Après une modification, la page garde ses anciennes tuiles jusqu'à ce que les nouvelles soient
  chargées (plus de page floue qui clignote, vu sur les captures).
- Choisir un outil de création désélectionne le commentaire courant (sinon la barre de l'outil
  n'apparaissait pas, trouvé par le scénario).
- Le scénario écrit dans la base locale réelle (nom d'auteur, récents) ; remis en état à la main
  après les essais. À isoler (dossier de données dédié aux tests) avant la CI.

## M2 — lot « formulaires et signature » (2026-11-09)

Validé dans l'application compilée en release par le scénario automatique (partie `fill` de
`packages/viewer/src/e2e.ts`) et par deux tests du moteur (`cargo test -p pdfreader-engine
--test all fill::`).

Scénario, sur le formulaire du corpus : bandeau « formulaire » affiché ; six champs lus ; « Nom »
tapé dans le champ HTML puis validé en quittant le champ, case « J'accepte » cochée d'un clic,
bouton radio « annuelle » choisi, pays changé dans la liste déroulante : les quatre valeurs sont
passées par le moteur de formulaires de PDFium ; texte libre, coche et signature mémorisée posés ;
enregistrement, fermeture, réouverture : valeurs et trois tampons toujours là. Tests du moteur :
même saisie sur tous les types de champ puis relecture du fichier ; texte, coche et signature
avec transparence vérifiés au pixel, puis relecture. Captures : formulaire rempli et tampons (S11),
outil Signer et boîte de création de la signature (S12).

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| S11 Remplir et signer | 2026-11-09 | partiel | listes à choix multiples, calculs et validations JavaScript (M3, QuickJS), formats de date et de nombre des champs, zone de texte /FreeText avec cadre | — |
| S12 Signature | 2026-11-09 | fait | signature numérique à certificat (hors phase 1) | les tampons ne s'affichaient pas : PDFium fixe la boîte de l'apparence au premier objet ajouté, il faut donc poser le rectangle de l'annotation AVANT d'y ajouter le texte, le tracé ou l'image |

### Notes techniques

- Champs : de vrais contrôles HTML (`input`, `textarea`, `select`) posés sur chaque widget, avec
  un fond opaque qui masque l'apparence rendue dessous ; à la validation, la valeur passe par
  `FORM_SetFocusedAnnot` / `FORM_ReplaceSelection` / `FORM_SetIndexSelected` ou un clic simulé
  (cases et boutons radio), puis la perte du focus : PDFium met à jour /V et toutes les apparences.
- Texte libre, coche, signature : annotations Tampon (/Stamp) dont l'apparence contient nos objets
  (`FPDFAnnot_AppendObject`, seul type avec l'encre à l'accepter). PDFium ne génère pas
  l'apparence d'une zone de texte /FreeText. Une clé privée `PDFReaderKind` les distingue ; leur
  aspect ne se modifie pas (l'apparence ne se régénère pas), le texte se change en recréant le
  tampon depuis le panneau Commentaires.
- Signature : image PNG avec transparence (texte tapé rendu dans un canevas avec Caveat, OFL ;
  dessin ; image avec le fond blanc retiré), gardée en data URL dans `saved_signatures`, jamais
  envoyée nulle part ; posée en image bitmap BGRA (PDFium crée le masque de transparence).
- Le scénario écrit encore dans la base locale réelle (auteur, signature de test) : remis en état
  à la main. Toujours à isoler avant la CI.

## M2 — lots « impression », « préférences » et « fichier » (2026-11-12)

Validé dans l'application compilée en release par le scénario automatique (partie `settings` de
`packages/viewer/src/e2e.ts`), par deux lancements qui simulent un plantage (étapes `crash` puis
`recover`) et par les tests du moteur (`cargo test -p pdfreader-engine --test all print::`).

**Les tests de bout en bout n'écrivent plus dans la base de l'utilisateur** : avec PDFREADER_E2E,
l'application prend un dossier de données à part, à côté du rapport (`e2e-data`). Vérifié :
l'empreinte de la vraie base est identique avant et après toutes les exécutions.
PDFREADER_DATA_DIR permet aussi de choisir ce dossier (captures, version portable).

Scénario : plages de pages (« 1-3, 5, 8- », plages à l'envers, doublons, erreurs) ; Ctrl+P ouvre
la boîte Imprimer avec les imprimantes et l'aperçu ; Ctrl+K ne l'empile pas par-dessus ;
impression réelle des pages 1 et 3 vers « Microsoft Print to PDF » : deux pages envoyées, deux
événements de progression, deux pages dans le fichier produit ; Préférences (Ctrl+K), taille de
l'interface à 125 %, raccourcis à une touche désactivés puis réactivés ; un fichier ouvert
remplacé sur le disque : bandeau, rechargement, contenu nouveau, bandeau parti ; copie de
récupération faite puis effacée à l'enregistrement. Plantage simulé : modification, copie,
sortie sans nettoyage, fichier d'origine intact ; au lancement suivant la récupération est
proposée, le document rouvert contient la modification, l'enregistrement l'écrit dans le
fichier d'origine et efface la copie. Tests du moteur : formulaire rempli imprimé même sans les
commentaires, dessin imprimé seulement avec les commentaires, croix « Remplir et signer » toujours
imprimée, deux pages dans l'ordre demandé (3 puis 1), impression en image (basse qualité),
orientation automatique portrait / paysage / portrait.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| S13 Imprimer | 2026-11-12 | fait | plusieurs pages par feuille, livret, affiche (M3, « could ») ; choix du bac et du format de papier (réglages du pilote) | les champs de formulaire remplis ne s'imprimaient pas en vectoriel : chaque page est copiée dans un document temporaire et aplatie pour l'impression (`FPDFPage_Flatten`), le document ouvert n'est jamais touché ; l'impression en image sortait écrasée (format 24 bits déclaré en 32 bits) |
| S14 Préférences | 2026-11-12 | fait | langue anglaise (Lingui), export / import des préférences (M3), réglages de sécurité (vue protégée, M3) | Ctrl+K ouvrait les Préférences par-dessus la boîte Imprimer : aucun raccourci global ne réagit plus quand une boîte modale est ouverte (Suppr aurait pu effacer un commentaire derrière) |
| Fichier (S03) | 2026-11-12 | fait | — | — |

### Notes techniques

- Impression : `crates/engine/src/print_win.rs`, réglages du pilote (DEVMODE : recto verso, copies,
  orientation) validés par `DocumentPropertiesW`, orientation changée page par page avec
  `ResetDCW`, centrage sur la feuille physique. Le thread moteur imprime une page chaque fois qu'il
  n'a aucune autre commande : l'affichage reste fluide pendant une longue impression, et
  l'annulation est prise en compte entre deux pages (`AbortDoc`).
- Copies de récupération : enregistrement incrémental du document en mémoire dans
  `%APPDATA%\app.pdfreader.desktop\recovery\`, une seule par document (la précédente est supprimée), table
  `recovery_snapshots`. Effacées à l'enregistrement, à la fermeture voulue (y compris « Ne pas
  enregistrer ») et au rechargement. Les fichiers orphelins sont supprimés au démarrage.
- Fichier modifié ailleurs : date de modification comparée toutes les 5 s et au retour sur la
  fenêtre ; bandeau « Recharger » ou « Enregistrer mes modifications sous… ».
- Tests du moteur : une seule instance de PDFium par binaire de test (`tests/common`), PDFium ne
  se rechargeant pas après libération dans un même processus.

## M2 — fin du jalon (2026-11-12)

Dernier lot de M2 : polices CJK, sélection au clavier, zone de texte et légende, interface en
anglais, installation et légal, mises à jour sur consentement, site de téléchargement,
intégration continue. Version 0.2.0. Validé par le scénario de bout en bout complet (toutes
les parties, dont « À propos » : 340 composants), le plantage simulé puis la récupération, les 12
tests Rust (moteur et application), le contrôle des traductions et les deux contrôles de
licences ; la base réelle de l'utilisateur est inchangée après tous les essais.

**Installation, vérifiée sur ce poste** (installation silencieuse du setup 0.2.0, puis
désinstallation et réinstallation, dossier de données sauvegardé avant) :
- identifiant `PDFReader.Document`, PDFReader proposé dans « Ouvrir avec » et dans Paramètres >
  Applications par défaut (Capabilities + RegisteredApplications) ;
- le lecteur choisi par l'utilisateur (ici Acrobat, UserChoice) n'est jamais touché, et la valeur
  par défaut de `.pdf` est remise telle qu'elle était : la macro APP_ASSOCIATE de Tauri la
  remplaçait, un script NSIS (`installer-hooks.nsh`) la restaure après l'installation ;
- migration depuis la 0.1.0 : son identifiant générique « PDF », posé comme lecteur par défaut,
  est retiré (seulement s'il lance PDFReader), sauvegarde comprise ;
- désinstallation : toutes nos clés retirées, données conservées ;
- contrat de licence FR / EN affiché par l'installeur ; LICENCE.txt, THIRD-PARTY-NOTICES.txt et
  third-party.json installés avec l'application.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| S35 À propos | 2026-11-12 | fait | — | la version de PDFium venait d'un fichier absent de l'installation : inscrite à la compilation (build.rs) |
| Mises à jour | 2026-11-12 | fait | installation d'une vraie mise à jour (attend une 0.2.1) | l'essai de bout en bout avec un serveur local exige une version de test qui accepte le HTTP non chiffré : construction refusée par le contrôle de sécurité de l'environnement, essai abandonné ; la chaîne de signature est vérifiée par un test Rust (même vérificateur que l'updater : setup construit accepté, setup modifié d'un octet refusé) |
| Site | 2026-11-12 | publié | — | GitHub Pages sert le site par le domaine personnalisé de l'organisation (portfolio.antonyrodrigues.fr) |
| CI | 2026-11-12 | fait | — | l'action cargo-deny est un conteneur Linux, refusé sur Windows : outil installé à la place |
| Polices CJK | 2026-11-12 | fait | — | le correspondant de Windows rend toujours « une » police (latine) : il faut vérifier le nom de la police obtenue avant de l'accepter |
| Sélection au clavier | 2026-11-12 | fait | — | `Selection.modify` se perd dans la couche de texte (mots en position absolue) : navigation écrite à la main sur la liste des mots |
| Zone de texte, légende | 2026-11-12 | fait | — | — |
| Anglais | 2026-11-12 | fait | — | des variables locales nommées `t` masquaient la fonction de traduction (boucles, minuteries) : renommées |

### Ce qui reste à faire par l'utilisateur

- **Clé de signature des mises à jour** : `%USERPROFILE%\.tauri\pdfreader-updater.key` (sans mot
  de passe), copiée sur le second disque et dans les secrets du dépôt de code. Une copie hors de
  l'ordinateur reste à faire : sans elle, plus aucune mise à jour ne pourra être publiée pour les
  versions déjà installées.
- Tester avec NVDA, et avec le mode contraste élevé de Windows activé.
- Une impression papier, recto verso compris, sur l'imprimante réelle.

### Notes techniques

- `tools/licenses/notices.py` : composants livrés (dépendances Rust normales pour Windows, paquets
  npm de production, PDFium et ses bibliothèques, polices) et texte de chaque licence, sans doublon.
- `tools/release/prepare.py` : `latest.json` (signature et adresse de la Release), copie des
  fichiers, pages du site à jour.
- `tools/i18n/` : extraction des clés, traductions anglaises, contrôle (`npm run i18n:check`).
- Rotation de la vue déplacée sur Ctrl+Alt+flèches (Ctrl+Maj+flèche étend la sélection).

### Vérifications complémentaires (2026-11-12)

- **Arbre d'accessibilité** (ce que lit un lecteur d'écran), relevé par UI Automation sur
  l'application en marche (`tools/a11y/uia-dump.ps1`) : 18 boutons, tous nommés ; outils exposés
  comme boutons radio ; document annoncé « 08-formulaire-acroform.pdf, page 1 sur 1 » ; texte de la
  page exposé mot par mot ; champs du formulaire nommés (« Nom », « J'accepte », « Formule :
  mensuelle ») ; bandeau en zone d'état ; une boîte modale masque bien le reste de la fenêtre. À
  améliorer : les champs arrivent après tout le texte de la page, pas à côté de leur libellé. NVDA
  lui-même n'est pas installé sur ce poste : l'écoute reste à faire.
- **Contraste élevé** simulé (forced-colors) sur la page des composants : interface lisible,
  sélection visible. La simulation a montré un risque réel : le mode impose la couleur du texte, y
  compris celle de la couche de texte invisible ; avec le contraste élevé de Windows, le texte du
  PDF serait apparu en double. Corrigé (`forced-color-adjust: none` sur la couche de texte, les
  images de page et les tracés). Le mode de Windows lui-même n'a pas été activé (réglage système).
- **Impression papier** : l'imprimante réseau était hors ligne (ne répond pas sur le réseau) ; rien
  n'a été envoyé, pour ne pas laisser un travail en attente. Test prêt :
  `PDFREADER_TEST_PRINTER="<nom de l'imprimante>" cargo test -p pdfreader-engine --test all print::real_printer -- --ignored`.
- **Clé de signature** copiée sur un second disque, hors du dépôt ; une copie hors de
  l'ordinateur reste à faire.

### Publication (2026-11-12)

- Un seul dépôt public, `Antooo-Portfolio/pdfreader` : code, versions (Releases) et site. Il
  s'appelait d'abord `pdfreader-releases` (versions et site seulement, code dans un dépôt privé) ;
  à la demande de l'utilisateur, le dépôt privé a été supprimé et le dépôt public renommé. GitHub
  redirige les anciennes adresses : la 0.2.0, qui interroge
  `…/pdfreader-releases/releases/latest/download/latest.json`, trouve toujours le flux (ne jamais
  recréer un dépôt nommé `pdfreader-releases`, la redirection cesserait). Le contrat de licence
  reste propriétaire : le code est visible, pas libre.
- Secret `TAURI_SIGNING_PRIVATE_KEY` : la CI construit un setup signé et les fichiers de version
  (artefact « setup »).
- Release v0.2.0 (setup, `.sig`, `latest.json`) ; étiquette sur le commit qui a construit le setup.
- Site : `site/` déployé sur GitHub Pages par `.github/workflows/pages.yml`, servi à
  https://portfolio.antonyrodrigues.fr/pdfreader/ (domaine de l'organisation).
- Vérifié : `latest.json` et le setup téléchargés depuis la Release sont identiques aux fichiers
  construits ; signature acceptée par le test Rust ; adresse du flux présente dans l'exécutable.
- Le setup construit par la CI passe le même test de signature (`PDFREADER_SETUP=chemin`).
- Étape e2e `PDFREADER_E2E_STAGE=update` : l'application réelle interroge le flux publié. Construite
  en 0.2.0 : « à jour » (aucune proposition, aucune erreur) ; construite en 0.1.9 : 0.2.0 proposée.
- Publier une version : monter la version dans `tauri.conf.json`, `python tools/release/build.py`
  (clé lue dans le dossier de l'utilisateur ; ou prendre l'artefact « setup » de la CI), `python tools/release/prepare.py --notes "…"`, puis
  `gh release create vX.Y.Z -R Antooo-Portfolio/pdfreader` avec les trois fichiers de
  `target/release-upload/`.

## M3 — lot « lecture » (2026-11-12)

Branche `m3-lecture`. Vue précédente / suivante, mode lecture et plein écran, propriétés du
document (S15), export et import des préférences. Partie `m3reading` du scénario de bout en bout
(historique avec Alt+flèches, mode lecture et Échap, plein écran avec clic pour avancer et retour
au mode du document, Propriétés avec l'onglet Polices, export puis import des préférences et
fichier refusé) ; test du moteur `document_properties` (métadonnées, version, polices, Courier non
incorporée, chiffrement AES-256 R6). Scénario complet passé quatre fois de suite.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Vue précédente / suivante | 2026-11-12 | fait | — | le premier saut après un retour sur l'onglet échouait : une « ancre » prise lors d'un redimensionnement sans effet sur la mise en page (hauteur seule) restait en attente et ramenait la vue en arrière au changement de page suivant ; les ancres non consommées sont maintenant effacées après chaque rendu |
| S10 Mode lecture, plein écran | 2026-11-12 | fait | défilement automatique (could) | en sortant du plein écran, la vue retombait en page 1 : le recalage était posé dans un effet, qui passe après celui de la mise en page ; il est décidé pendant le rendu |
| S15 Propriétés du document | 2026-11-12 | fait (lecture) | modifier les métadonnées (could) ; type de chaque police | polices lues par l'API brute de PDFium, objets de formulaire imbriqués compris (profondeur limitée) |
| Export / import des préférences | 2026-11-12 | fait | — | — |

Corrigé au passage : quatre phrases de l'interface échappaient à la traduction (bandeau
« Recharger », bandeau des droits du document, « Ouverture de… », demande de mot de passe) ;
le test du formulaire attend chaque saisie avant la suivante (une exécution sur quatre perdait le
bouton radio et la liste, cliqués dans la même milliseconde).

## M3 — lot « navigation » (2026-11-13)

Branche `m3-navigation` (partie de `m3-lecture`). Pièces jointes (S09), recherche avancée, lecture
à voix haute, vue protégée. Partie `m3navigation` du scénario : liste des pièces jointes (nom
piégé nettoyé), enregistrement d'une pièce jointe, ouverture de l'annexe PDF dans un onglet,
refus d'ouvrir un `.exe` ; 85 résultats avec extraits pour « contrat », saut à la page 4, note
retrouvée par la recherche dans les commentaires ; lecture à voix haute démarrée (6 voix
installées) puis arrêtée au clavier ; fichier marqué « venu d'Internet » ouvert en vue protégée,
outils verrouillés, puis déverrouillés. Test du moteur `attachments_snippets_and_internet_mark`.
Corpus : `12-pieces-jointes.pdf` (texte, PDF, nom piégé `..\..\danger.exe`).

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| S09 Pièces jointes | 2026-11-13 | fait | pièces jointes des commentaires /FileAttachment (could) | — |
| Recherche avancée | 2026-11-13 | fait | recherche dans plusieurs PDF d'un dossier (could) | rouvrir le panneau avec une nouvelle requête gardait l'ancienne (état initialisé une seule fois) : la requête transmise est reprise à chaque ouverture |
| Lecture à voix haute | 2026-11-13 | fait | choix de la voix et de la vitesse | les voix de Windows coupent les textes longs : lecture par morceaux de 240 caractères, aux fins de phrase |
| Vue protégée | 2026-11-13 | fait | — | — |
| Modifier les signets | — | reporté | créer, renommer, supprimer | PDFium ne sait pas écrire de signets : il faudra écrire le dictionnaire /Outlines nous-mêmes (mise à jour incrémentale) |

## M3 — lot « commentaires » (2026-11-14)

Branche `m3-commentaires`. Formes, tampons prédéfinis, réponses et statuts. Partie `m3comments`
du scénario : rectangle tracé à la souris (aperçu pendant le glisser), polygone posé par clics
puis Entrée, ellipse remplie, ligne, flèche, nuage, tampon « Brouillon » daté ; réponse saisie
dans le panneau Commentaires, statut « Accepté », coche ; tout relu à l'identique après
enregistrement ; supprimer le commentaire emporte sa réponse. Test du moteur
`shapes_stamps_replies_status` (rendu vérifié au pixel : contour, intérieur, ligne, festons du
nuage ; enregistrement et relecture).

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Formes | 2026-11-14 | fait | modifier les sommets d'une forme posée ; remplissage des polygones | PDFium ne génère l'apparence que des rectangles et ellipses, et ne sait écrire ni /L ni /Vertices : les autres formes sont des tracés d'encre marqués de leur nature |
| Tampons prédéfinis | 2026-11-14 | fait | tampons personnalisés (could) | — |
| Réponses et statuts | 2026-11-14 | fait | — | PDFium ne sait pas écrire la référence /IRT : nos réponses sont reliées par une clé privée et n'ont pas d'apparence (invisibles sur la page, comme ailleurs) ; les fils d'autres logiciels sont lus normalement |

**Défaut ancien trouvé par ce lot** : la liste des commentaires arrivait du moteur avec des noms
de champs en `snake_case` (`reply_to`, `text_box`, `font_size`) alors que l'interface attend du
`camelCase`. Aucune réponse n'était donc rattachée à son commentaire, et la modification du texte
d'une zone de texte (M2) passait par le mauvais chemin (texte du commentaire changé, texte affiché
inchangé). Corrigé dans la sérialisation. Corrigé aussi : la pastille de couleur des rectangles
et ellipses montrait le remplissage au lieu du contour ; trois textes du panneau Commentaires
n'étaient pas traduits.

## M3 — lot « signets et barre d'outils » (2026-11-14)

Branche `m3-signets`. Partie `m3bookmarks` du scénario : deux signets créés depuis le panneau à
la vue actuelle et renommés, remontée, troisième imbriqué sous le précédent ; enregistrés, relus
depuis le fichier avec leurs pages (1, 3, 5) ; clic sur un signet = navigation, Suppr le retire ;
document chiffré non modifiable ; outils masqués puis réaffichés. Test du moteur
`outline_write_and_reload` (titres accentués, imbrication, ordonnée, lien web, remplacement,
vidage, enregistrement PDFium par-dessus, document chiffré refusé et intact).

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Modifier les signets | 2026-11-14 | fait | glisser-déposer dans l'arbre ; documents chiffrés | PDFium ne sait pas écrire les signets : après son enregistrement, une seconde mise à jour incrémentale (lopdf, MIT) ajoute le nouvel arbre /Outlines et le catalogue ; fichiers de plus de 512 Mo refusés (lopdf charge le fichier en mémoire) |
| Barre d'outils personnalisable | 2026-11-14 | fait | ordre des outils | — |

Corrigé au passage : un clic sur un signet l'ouvrait sans le sélectionner (l'arbre ne
sélectionne qu'à la barre d'espace quand une action est définie) : impossible de le modifier
après un clic. Nouvelle dépendance `lopdf` 0.47 (licences vérifiées par cargo-deny ; mentions
des composants tiers régénérées : 366 composants).

## M3 — lot « calculs des formulaires » (2026-11-14)

Branche `m3-formulaires-js`. PDFium (sans V8) n'exécute pas le JavaScript des formulaires.
Après chaque saisie : contrôle de frappe (nombre attendu), validation du champ (valeur rétablie
et message si refusée), puis recalcul des champs calculés jusqu'à stabilité (10 passes au plus).
Les fonctions standard d'Acrobat sont calculées en Rust sans exécuter le code du document ; tout
autre script tourne dans QuickJS (rquickjs, MIT) : globales réduites à `getField`, `event`,
`app.alert`, quelques fonctions AF ; ni `require`, ni réseau, ni fichiers ; 150 ms et 16 Mo par
script. Les champs calculés sont souvent en lecture seule : le drapeau est levé le temps de la
saisie puis rétabli, pour que PDFium régénère l'apparence.

Corpus : `13-formulaire-calculs.pdf` (quantité × prix, notation simplifiée, TVA par script
personnalisé, somme, plage 0–100, nombres seulement, code de 4 caractères validé par script,
boucle sans fin, appel à `app.launchURL`). Test du moteur `form_calculations_and_sandbox` :
chaîne de calcul juste (37,5 / 7,5 / 45, puis remise), trois refus avec valeur rétablie, les deux
pièges échouent sans rien bloquer (moins de 1,5 s en tout), rien du système visible depuis un
script, mémoire limitée, valeurs et lecture seule conservées à l'enregistrement. Partie `m3forms`
du scénario : saisie dans l'interface, total relu à l'écran, message de refus, préférence coupée
puis rétablie.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Calculs et validations | 2026-11-14 | fait | mise en forme d'affichage (AFNumber_Format : « 37,50 € ») ; scripts de frappe personnalisés ; ordre de calcul /CO (remplacé par des passes jusqu'à stabilité) | couper la préférence n'arrêtait que les scripts personnalisés (les calculs standard continuaient) : elle coupe désormais tout |

Mentions des composants tiers : QuickJS (code C embarqué dans rquickjs-sys) ajouté avec sa
propre licence et ses auteurs (371 composants).

## M3 — lot « moteur séparé » (2026-11-14)

Branche `m3-moteur-separe`. PDFium (C++ qui lit des fichiers non fiables) ne tourne plus dans
l'application : il vit dans un second `PDFReader.exe` lancé avec `--engine-host`, sans fenêtre ni
interface. Même exécutable, donc rien à ajouter au setup ni aux mentions tierces. Les demandes et
les réponses passent sur l'entrée et la sortie standard en trames (en-tête JSON + données binaires :
tuiles WebP, miniatures, images de signature, pièces jointes). Les numéros de document sont choisis
par l'application, pour survivre aux redémarrages.

- **Plantage** : fin du flux → les demandes en cours échouent (« engine_restarted », tuiles en 503),
  le moteur est relancé, chaque document est rouvert sous le même numéro avec une génération
  nouvelle (l'interface recharge tuiles, commentaires, champs) : depuis sa dernière copie de
  récupération s'il y en a une (modifications non enregistrées), sinon depuis le fichier. Le
  message dit sur quel document le moteur est tombé et ce qui est perdu.
- **Coupable** : le moteur traite les demandes dans l'ordre, la plus ancienne en attente est celle
  qui l'a fait tomber. Un document qui le fait tomber deux fois est fermé (pas de boucle de
  plantages) ; ses copies de récupération restent proposées au démarrage. Au-delà de 5 arrêts en
  une minute, le moteur n'est plus relancé et l'interface demande de redémarrer PDFReader.
- **Blocage** : surveillance d'un moteur muet (30 s pour l'affichage, 10 min pour ouvrir,
  enregistrer, chercher) → arrêté, puis même chemin qu'un plantage. Pas de surveillance pendant
  une impression : le pilote peut attendre l'utilisateur (« Enregistrer sous » de Microsoft Print
  to PDF), et le moteur a le droit de passer sa fenêtre au premier plan.
- **Objet de tâche Windows** : moteur tué avec l'application (vérifié en tuant l'application de
  force), mémoire plafonnée à 4 Go (une bombe de décompression arrête le moteur, pas la machine ;
  configuré, non éprouvé avec un vrai fichier piégé), pas de boîte « a cessé de fonctionner ».
- Ce n'est pas un bac à sable complet : le moteur garde les droits de l'utilisateur (il doit lire
  et écrire les fichiers, et imprimer).

Tests : `engine_host` (cargo) pilote le vrai processus : ouverture sous un numéro imposé, erreur
typée, 20 tuiles (3,06 ms par le moteur séparé contre 2,80 ms dans le même processus, soit
0,26 ms de surcoût), demande de plantage refusée hors test, flux corrompu → arrêt propre, plantage
volontaire → seul le moteur s'arrête, entrée fermée → le moteur s'arrête seul. Partie `m3engine` du
scénario (3 passages verts) : plantage pendant une demande sur B → A rouvert depuis sa copie
(note présente, onglet toujours « modifié »), B depuis le fichier, tuiles servies, message affiché,
aucune erreur parasite à l'écran ; deuxième plantage sur B → B fermé, A gardé ; blocage sur A →
arrêté en 3,3 s (surveillance raccourcie pour le test) puis relancé. Mémoire du moteur : 13 Mo
au repos.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Moteur séparé | 2026-11-14 | fait | modifications faites depuis la dernière copie de récupération perdues au plantage (copie toutes les N minutes) ; pas de restriction des droits du moteur (jeton restreint, AppContainer) | le numéro de document de l'ouverture portait le même nom que celui de la demande dans l'en-tête : la première version ne répondait jamais (trouvé par le test du processus) |

## M3 — lot « setup hors ligne » (2026-11-14)

Branche `m3-setup-hors-ligne`. PDFReader affiche son interface avec WebView2. Windows 11 l'a
toujours ; le setup normal (8 Mo) le télécharge s'il manque, ce qui échoue sans Internet.
`python tools/release/build.py --offline` construit un second setup,
`PDFReader_<v>_x64-offline-setup.exe` (217 Mo), qui embarque l'installeur autonome « Evergreen »
de Microsoft (210 Mo) : extrait et lancé en silence (`/silent /install`) seulement si WebView2
n'est pas déjà inscrit, sans connexion ; le runtime installé se met ensuite à jour comme celui de
Windows. Pas de runtime figé (« fixed version ») : il ne recevrait jamais les correctifs de
sécurité.

- La signature Authenticode de l'installeur de Microsoft est vérifiée après la construction
  (« Valid », émise pour Microsoft Corporation), sinon le setup est supprimé.
- Le setup normal et sa signature d'updater sont mis de côté pendant la construction (même nom de
  fichier en sortie de Tauri) puis remis : la construction hors ligne ne les touche jamais.
- Pas proposé à l'updater (217 Mo pour une mise à jour) ; `prepare.py` le copie avec la version et
  ajoute au site (fr, en) le paragraphe qui l'annonce, à la première version qui le contient
  (avant, le lien de téléchargement mène à une version qui ne l'a pas).

Vérifié : installation silencieuse du setup hors ligne sur ce poste (17,5 s ; WebView2 déjà
présent, donc branche « déjà installé » ; aucun fichier laissé dans %TEMP%) ; scénario complet
vert sur l'application **installée** (moteur séparé compris : pdfium.dll trouvé dans le dossier
d'installation) ; puis 0.2.0 officielle réinstallée (empreinte SHA-256 identique à celle de la
Release). Non vérifié : la branche « WebView2 absent » sur un poste vierge — il faudrait Windows
Sandbox (non activé ici) ou une machine sans WebView2.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Setup hors ligne | 2026-11-14 | fait | essai sur un poste sans WebView2 et sans Internet | le site ne peut annoncer la version hors ligne qu'avec la version qui la contient : annonce confiée à prepare.py |

## Version 0.3.0 — préparation (2026-11-14)

Branche `release-0.3.0` : version 0.3.0 dans tauri.conf.json, notes dans
`tools/release/notes/0.3.0.md` (la partie française va dans latest.json, affichée par l'updater),
mentions tierces régénérées (ordre désormais stable : tri par nom puis version), site : taille
(9 Mo) et paragraphe de la version hors ligne ajouté par prepare.py.

Construit : setup normal signé pour l'updater (9,3 Mo) et setup hors ligne (217 Mo, WebView2 signé
Microsoft) ; `target/release-upload/` : les deux setups, la signature, latest.json. Vérifié :
signature acceptée par la clé publique de l'application (test `updater_signature`), aucun chemin
personnel dans l'exécutable ; mise à niveau silencieuse 0.2.0 → 0.3.0 en 2,5 s, données de
l'utilisateur identiques octet pour octet, lecteur PDF par défaut (Acrobat) inchangé ; scénario
complet vert sur la 0.3.0 installée ; la 0.3.0 lit le flux publié (rien à proposer, la 0.2.0 étant
la dernière) ; 0.2.0 réinstallée pour essayer la vraie mise à jour par l'updater une fois la 0.3.0
publiée.

## Version 0.3.0 — publiée (2026-11-14)

Release `v0.3.0` (Antooo-Portfolio/pdfreader) : les deux setups, la signature, latest.json ;
empreintes SHA-256 identiques aux fichiers testés. Flux de mises à jour (nouvelle adresse et
ancienne adresse redirigée) : 0.3.0. Site redéployé (9 Mo, version hors ligne annoncée).

Vraie mise à jour essayée de bout en bout : la 0.2.0 installée (dossier de données à part) accepte
la vérification, propose la 0.3.0, « Installer et redémarrer » (cliqué par UI Automation) :
téléchargement, signature vérifiée, installeur en mode passif, application relancée en 0.3.0
avec son moteur séparé. Le setup téléchargé depuis la Release passe aussi le test
`updater_signature`. Note : ces installations d'essai ont eu lieu dans l'espace de l'application
Claude (Windows redirige ses écritures dans AppData et HKCU vers son propre dossier) ; l'installation
de PDFReader faite hors de cet espace n'a pas été touchée.

## Phase 2 — lot « organiser les pages » (2026-11-17)

Branche `phase2-organiser-pages`. Premier lot des outils payants d'Acrobat, gratuits ici.

- **Moteur** (`crates/engine/src/pages.rs`, fonctions natives de PDFium) : pivoter (/Rotate
  enregistré), supprimer (il reste au moins une page), déplacer (FPDF_MovePages), page blanche,
  insérer les pages d'un autre PDF (FPDF_ImportPagesByIndex), extraire, découper, combiner ;
  correspondance ancien index → nouveau pour que les signets en attente suivent leurs pages.
- **Processus moteur** : opérations annulables (copie complète en mémoire avant chaque
  opération : 20 états, 512 Mo en tout, pas d'annulation au-delà de 128 Mo) ; une autre
  modification (commentaire, champ, signet) efface l'historique ; après une suppression,
  l'enregistrement est complet (en incrémental, l'ancienne version — et la page supprimée —
  resterait lisible en tête du fichier) ; refus si l'auteur interdit l'assemblage ; extraire,
  diviser et combiner refusés pour un document chiffré (la copie serait sans protection).
- **Interface** : vue « Organiser les pages » (bouton de la barre d'outils) : grille de vignettes,
  sélection multiple (clic, Ctrl, Maj), glisser-déposer, Alt+flèches, pivoter, supprimer (Suppr),
  insérer (page blanche, autre PDF), extraire, diviser, annuler / rétablir (Ctrl+Z / Ctrl+Y),
  double-clic pour ouvrir la page. « Combiner des fichiers… » sur l'accueil.

Défaut trouvé par l'essai à la vraie souris : le glisser-déposer natif (HTML5) ne marche pas dans
la WebView sous Windows tant que Tauri y reçoit les fichiers de l'Explorateur (option
`dragDropEnabled`, nécessaire pour ouvrir un PDF déposé). Le déplacement est donc géré par
l'application (pointeur, trait d'insertion, défilement au bord), et Alt+flèches au clavier.

Tests : `organize_pages` (moteur) : ordre, rotation qui suit la page, signets remappés, page
blanche, insertion, enregistrement complet sans objets de page supprimés (11 objets /Page pour
11 pages), enregistrement incrémental qui garde l'ancienne version, extraction, découpage,
combinaison, document chiffré qui le reste. Partie `phase2pages` du scénario (3 passages verts) :
vue ouverte depuis la barre, clic + Suppr, rotation, page blanche par le menu, Ctrl+Z / Ctrl+Y,
Alt+Début, Échap, enregistrement et relecture (ordre 10, 1, blanche, 3…9 ; page pivotée), fichiers
extraits / découpés / combinés, document protégé sans copie. Vrai glisser-déposer à la souris
(curseur et bouton pilotés par Windows) : page 1 déposée après la page 3, fichier enregistré relu
par pypdf : 2, 3, 1, 4…

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Organiser les pages | 2026-11-17 | fait | remplacer des pages ; insérer une partie seulement d'un autre PDF ; champs de formulaire d'un PDF inséré non fusionnés | glisser-déposer natif bloqué par la réception des fichiers de Tauri : déplacement réécrit au pointeur |

## Phase 2 — lot « exporter en image » (2026-11-17)

Branche `phase2-export-image`. `crates/engine/src/export.rs` : page rendue par PDFium à la
résolution choisie (taille cible exacte), puis PNG (sans perte) ou JPEG (qualité réglable,
résolution inscrite dans l'en-tête JFIF) avec la crate `image` (fonction JPEG activée : ajoute
zune-jpeg, MIT / Apache-2.0 / Zlib, dans les mentions). Plafond : 100 millions de pixels et 30 000
pixels de côté, la résolution est réduite au besoin (le moteur a 4 Go au plus). Une demande par
page : la boîte affiche la progression et peut s'arrêter. Plusieurs pages : un dossier, noms
« nom - page 001.png » sans jamais écraser un fichier (« (2) » ajouté). Refusé si l'auteur
interdit la copie (bouton désactivé, et refus du moteur).

Tests : `export_images` (moteur) : PNG 595 × 842 à 72 ppp avec du texte et un fond opaque, JPEG
1240 × 1754 à 150 ppp et deux fois plus léger que le PNG, surlignage rouge présent avec les
commentaires et absent sans, pages pivotées exportées dans leur sens, page A0 à 2400 ppp ramenée
sous les plafonds. Partie `phase2image` du scénario (3 passages verts) : boîte ouverte depuis la
barre et depuis l'organisation (« Pages choisies (2) »), images aux bonnes dimensions, second
export renommé « (2) », document dont la copie est interdite : bouton désactivé, export refusé.
Parcours réel (UI Automation) : JPEG choisi, 300 ppp, « Exporter… », vraie fenêtre « Enregistrer
sous » de Windows : image JPEG 2480 × 3508 marquée 300 ppp (A4 exact).

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Exporter en image | 2026-11-17 | fait | TIFF ; une seule image pour plusieurs pages | — |

## Phase 2 — lot « PDF depuis des images » (2026-11-17)

Branche `phase2-pdf-depuis-images`. `crates/engine/src/images.rs` : une page par image. Un JPEG
est intégré tel quel (FPDFImageObj_LoadJpegFileInline : ni recompression ni perte, ses octets se
retrouvent dans le PDF), sauf s'il porte une orientation EXIF (photo prise téléphone tourné) : il
est alors décodé, redressé et intégré sans perte. PNG, WebP, BMP, GIF, TIFF : décodés et intégrés
sans perte (sans couche alpha s'ils sont opaques, plus légers). Taille des pages : A4 ou Lettre
dans le sens de l'image (image centrée, jamais agrandie, marges de 1 cm au choix), taille fixe
(insertion dans un document : celle de la page voisine), ou taille de l'image à sa résolution
(JFIF ou pHYs du PNG, 96 ppp sinon). Plafonds : 256 Mo par fichier, 100 millions de pixels.

Interface : « PDF depuis des images… » sur l'accueil ; « Combiner des fichiers » accepte PDF et
images mélangés ; « Insérer des pages » accepte une image. Nouvelles dépendances (formats BMP,
GIF, TIFF de la crate `image`) : gif, tiff, weezl, fax, color_quant, half, crunchy, zerocopy —
licences MIT / Apache-2.0 / Zlib acceptées par cargo-deny, ajoutées aux mentions (381 composants).

Tests : `pdf_from_images` (moteur) : page de 96 × 48 points pour 400 × 200 pixels à 300 ppp,
rouge à gauche ; grande photo en A4 paysage réduite et centrée ; petite image jamais agrandie ;
orientation EXIF 6 → page portrait, rouge en haut ; PNG transparent sur fond blanc dans une page
de taille imposée ; faux fichier refusé sans abîmer le document ; JPEG retrouvé octet pour octet
dans le PDF. Partie `phase2images` du scénario (3 passages verts) : images produites par l'export
en image, PDF en A4 (portrait puis paysage), à la taille de l'image (96 ppp), mélange PDF + image
(11 pages), image insérée dans un document ouvert à la taille des pages voisines (annulable),
image absente refusée. Parcours réel : « PDF depuis des images… », vraie fenêtre « Ouvrir » (deux
images), « Créer le PDF… », vraie fenêtre « Enregistrer sous » : nouvel onglet, PDF de deux pages
(paysage, portrait).

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| PDF depuis des images | 2026-11-17 | fait | TIFF de plusieurs pages (seule la première est lue) ; HEIC des iPhone | — |

## Phase 2 — lot « protéger par mot de passe » (2026-11-17)

Branche `phase2-mot-de-passe`. PDFium sait lire les PDF chiffrés mais pas en écrire :
`crates/engine/src/security.rs` prend la copie en clair du document ouvert (enregistrement complet
par PDFium, sans chiffrement s'il était protégé : FPDF_REMOVE_SECURITY), y écrit les signets en
attente, puis la chiffre avec lopdf (déjà utilisé pour les signets) en AES-256, révision 6 (PDF
2.0), clé de fichier tirée par getrandom (déjà présent : aucune dépendance nouvelle).

Règles des mots de passe : sans restriction, le propriétaire reçoit le même mot de passe que
l'ouverture (un mot de passe propriétaire vide ouvrirait le document sans rien demander) ; avec
restrictions, un mot de passe des droits est obligatoire et doit différer de celui d'ouverture ;
de 1 à 127 caractères. Changer ou retirer une protection demande tous les droits (document ouvert
avec le mot de passe des droits). Le document est enregistré sur place (ou en copie) et rouvert
avec le mot de passe qui donne tous les droits, pour que l'auteur garde la main dans sa session ;
ce mot de passe suit aussi la réouverture après un plantage du moteur.

Tests : `password_protection` (moteur) : révision 6, sans mot de passe refusé, mauvais mot de
passe refusé, droits limités avec le mot de passe d'ouverture et complets avec celui des droits,
texte absent du fichier en clair, ouverture seule, restrictions seules (s'ouvre sans mot de passe,
droits limités), règles refusées, retrait de la protection, nouvelle protection d'un document déjà
protégé. Compatibilité : fichier relu par qpdf (pikepdf) : R6, AES-256, ouverture refusée sans mot
de passe, droits limités, propriétaire reconnu. Partie `phase2password` du scénario (3 passages
verts) : boîte ouverte depuis la barre, mots de passe et restrictions saisis, « Protéger et
enregistrer », fichier qui demande le mot de passe et limite la copie et l'organisation, retrait
de la protection depuis la même boîte, refus pour un document ouvert sans les droits.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Protéger par mot de passe | 2026-11-17 | fait | chiffrement par certificat ; protection des seules pièces jointes | — |

## Version 0.4.0 — préparation (2026-11-17)

Branche `release-0.4.0` : version 0.4.0, notes dans `tools/release/notes/0.4.0.md` (phase 2 :
organiser les pages, combiner, PDF depuis des images, exporter en image, protéger par mot de
passe), site : taille (10 Mo), deux nouvelles lignes dans « Ce qu'il fait » (fr, en).

Construit : setup normal signé pour l'updater (9,7 Mo) et setup hors ligne (217 Mo, WebView2 signé
Microsoft) ; `target/release-upload/` prêt. Vérifié : signature acceptée par la clé publique de
l'application, aucun chemin personnel dans l'exécutable ; mise à niveau silencieuse 0.3.0 → 0.4.0
en 2,5 s, données de l'utilisateur identiques, lecteur PDF par défaut inchangé ; scénario complet
vert sur la 0.4.0 installée (toutes les parties, phase 2 comprise) ; la 0.4.0 lit le flux publié
(rien à proposer) ; 0.3.0 officielle réinstallée (empreinte identique à la Release) pour essayer
la vraie mise à jour par l'updater après publication.

## Version 0.4.0 — publiée (2026-11-17)

Release `v0.4.0` : deux setups, signature, latest.json ; empreintes identiques aux fichiers
testés. Flux de mises à jour (nouvelle et ancienne adresse) : 0.4.0. Site redéployé (10 Mo,
« Organiser et convertir », « Protéger »). Vraie mise à jour 0.3.0 → 0.4.0 par l'updater
(« Oui, vérifier », « Installer et redémarrer » cliqués par UI Automation) : téléchargée,
signature vérifiée, installée, application relancée en 0.4.0 avec son moteur séparé (essai dans
l'espace de l'application Claude ; l'installation de l'utilisateur n'est pas touchée).

## Phase 2 — lot « compresser » (2026-11-17)

Branche `phase2-compresser`. `crates/engine/src/compress.rs`, à partir de la copie en clair de
PDFium (modifications et signets en attente compris), avec lopdf et la crate `image` (aucune
dépendance nouvelle) :
- images plus fines que la résolution choisie, à la taille de la plus grande page, réduites
  (filtre triangle) et réencodées en JPEG ; un JPEG déjà à la bonne taille n'est réencodé que pour
  un gain d'au moins 30 % ; une image sans perte à la bonne taille (souvent du texte ou un schéma)
  n'est jamais touchée, ni les masques, couleurs indexées ou CMJN, plages /Decode, masques de
  couleur, JBIG2, CCITT, JPEG 2000 ; masque de transparence (SMask) conservé ;
- sans perte : flux compressés, objets que plus rien ne référence retirés, objets regroupés en
  flux d'objets avec table des références compacte.

L'enregistrement (copie ou remplacement, puis réouverture) partage `rewrite_doc` avec la
protection par mot de passe. Rien n'est écrit si la compression ne réduit pas le fichier ;
document chiffré refusé (il perdrait sa protection).

Tests : `compress_pdf` (moteur) : PDF de photos lourdes (JPEG 3000 × 4000 qualité 97, image sans
perte 2400 × 3200, petit schéma) 25,8 Mo → 0,33 Mo au réglage standard, images ramenées à
1754 pixels, schéma intact, dégradé conservé au rendu ; réglage écran plus léger encore ; sans
perte : images inchangées ; 1000 pages de texte 2,06 → 1,81 Mo sans perte ; document chiffré
refusé. Partie `phase2compress` du scénario (3 passages verts) : PDF lourd fabriqué (images à 400
et 600 ppp), « Standard » puis « Compresser et remplacer » dans la boîte : 3,1 Mo → 302 Ko
(−91 %), deux pages toujours affichées ; sans perte dans une copie ; document protégé refusé.
Les photos de test sont synthétiques (dégradés) : sur de vraies photos, le gain sera plus faible.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Compresser | 2026-11-17 | fait | réduction des polices (sous-ensembles), images CMJN, aperçu de la taille avant d'enregistrer | — |

## Phase 2 — lot « ajouter du texte » (2026-11-18)

Branche `phase2-ajouter-texte`. `crates/engine/src/pagetext.rs` : du vrai texte dans le contenu
de la page (objets texte PDFium, un par ligne, contenu régénéré), pas un commentaire. Chaque objet
porte une marque de contenu « PDFReaderText » (identifiant ; la première ligne porte aussi le texte
complet, la position et le style, encodés en hexadécimal) : le bloc est retrouvé après
enregistrement, modifié, déplacé ou supprimé. Polices : les polices standard (Helvetica, Times,
Courier, avec gras et italique) pour tout ce que couvre Windows-1252, sans rien ajouter au fichier ;
au-delà, Arial / Times New Roman / Courier New de Windows intégrées, une seule fois par document.

Interface : outil « Écrire dans la page (texte modifiable) » ; clic sur la page : zone de saisie
(Entrée valide, Maj+Entrée va à la ligne) ; blocs entourés en pointillés ; clic : choisir ;
double-clic ou Entrée : modifier ; glisser ou flèches (Maj : 10 points) : déplacer ; Suppr :
effacer ; barre de style (police, gras, italique, taille, couleur) appliquée tout de suite au bloc
choisi. Écritures en file, chacune partant du dernier état voulu du bloc.

Défauts trouvés et corrigés :
- actions rapprochées qui s'écrasaient (gras puis déplacement, flèche maintenue) ;
- clic très bref (appui et relâchement dans le même instant) non pris en compte ;
- **défaut ancien de l'affichage**, trouvé par l'essai à la vraie souris : après un enregistrement
  (nouvelle génération, versions remises à zéro), la couche affichée demandait encore l'ancien
  numéro de version dans la nouvelle génération ; ces tuiles, gardées en cache, revenaient après la
  modification suivante avec un contenu périmé (le texte déplacé restait affiché à l'ancienne
  place ; même risque pour un commentaire ajouté après un enregistrement). La version affichée est
  désormais liée à la génération ;
- le compteur des tuiles arrivées pouvait rester bloqué si une tuile arrivait avant sa mise à zéro ;
- les adresses des tuiles portent un identifiant propre à chaque lancement : les numéros de
  document repartent de 1 et les tuiles sont gardées en cache d'une session à l'autre.

Tests : `text_in_page_content`, `moved_text_is_rendered_at_new_place`,
`tile_after_move_following_save` (moteur), `page_text_move_after_save_changes_tile` (processus
moteur, avec les demandes d'affichage de l'interface). Partie `phase2pagetext` du scénario
(3 passages verts) : écrire par la vraie zone de saisie, choisir, gras, flèche, enregistrer, seule
la version 0 affichée après l'enregistrement, glisser au pointeur, double-clic et modifier,
cyrillique, relire après réouverture, supprimer. Essai réel (souris et clavier pilotés par
Windows) : texte tapé, enregistré, glissé, réenregistré ; pypdf retrouve le texte et la nouvelle
position ; capture : texte affiché à la nouvelle place.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Ajouter du texte | 2026-11-18 | fait | annuler / rétablir ; chinois, japonais, coréen (polices en collection .ttc) ; retour à la ligne automatique dans un cadre | le défaut d'affichage après enregistrement (versions de tuiles périmées), présent depuis M1 |

## Phase 2 — lot « modifier le texte » (2026-11-18)

Branche `phase2-modifier-texte`. `crates/engine/src/textedit.rs` : les objets texte visibles de la
page (hors texte invisible d'OCR et blocs ajoutés par PDFReader) sont regroupés en lignes (même
ligne de base, même police, même taille, proches) ; une ligne se modifie d'un bloc.

- Police d'origine gardée si elle peut dessiner chaque caractère : police non intégrée (standard
  ou du système) : le glyphe doit exister ; police intégrée : seulement les caractères déjà
  employés avec elle sur la page. Raison : les polices intégrées sont presque toujours des
  sous-ensembles, PDFium retire le préfixe « ABCDEF+ » du nom et renvoie un tracé de remplacement
  pour un glyphe absent — impossible de savoir autrement si une lettre manque (le texte serait
  invisible).
- Sinon police proche (famille, gras, italique déduits des drapeaux et du nom de la police),
  standard ou TrueType intégrée (cyrillique, grec…), à la même matrice (place, taille,
  inclinaison) et dans la même couleur ; message dans l'interface.
- La modification vérifie que la ligne n'a pas changé depuis sa lecture (sinon « stale »).
- Annulable : état complet mémorisé avant chaque modification, dans la pile de « Organiser les
  pages » (Ctrl+Z avec l'outil, bouton « Annuler »).

Interface : outil « Modifier le texte existant » ; lignes entourées au survol ; clic : zone de
saisie posée sur la ligne (même famille de police, gras, italique, taille, couleur, fond opaque,
au moins aussi large que la ligne d'origine) ; Entrée valide, Échap annule ; vider la ligne
l'efface. Corpus : `14-police-integree.pdf` (Arial intégrée en sous-ensemble par reportlab).

Tests : `edit_existing_text` (moteur) : trois lignes retrouvées (police ArialMT intégrée, taille
20, couleur bleue), police gardée pour des lettres présentes, police proche pour z, è, k, w avec
texte bien dessiné à la même place et à la même taille, couleur conservée, refus sur page changée,
ligne effacée, résultat relu après enregistrement, police standard gardée (Helvetica-Bold) sans
toucher aux autres lignes. Partie `phase2textedit` du scénario (3 passages verts) : ligne cliquée,
texte remplacé, message de police proche, Ctrl+Z, ligne effacée, enregistré et relu. Essai réel
(souris et clavier) : « Une ligne simple… » remplacée par « Zèbre, kiwi et wagon » ; captures
pendant la saisie et après ; pypdf relit le nouveau texte.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Modifier le texte | 2026-11-18 | partiel | remise en page du paragraphe ; plusieurs lignes à la fois ; police d'origine pour des lettres absentes de son sous-ensemble (il faudrait intégrer la police complète, rarement disponible) | savoir si une police intégrée a un glyphe : PDFium ne le dit pas, règle prudente |

## Version 0.5.0 — préparation (2026-11-18)

Branche `release-0.5.0` : version 0.5.0, notes dans `tools/release/notes/0.5.0.md` (compresser,
écrire dans la page, modifier le texte existant, correctif de l'affichage après enregistrement),
site : « réduire la taille » et une ligne « Modifier » (fr, en).

Construit : setup normal signé (9,8 Mo) et setup hors ligne (217 Mo). Vérifié : signature
acceptée, aucun chemin personnel ; mise à niveau silencieuse 0.4.0 → 0.5.0 en 2,6 s, données
identiques, lecteur par défaut inchangé ; scénario complet vert sur la 0.5.0 installée (17
parties) ; flux publié lu (rien à proposer) ; 0.4.0 officielle réinstallée (empreinte identique à
la Release) pour essayer la vraie mise à jour après publication.

## Version 0.5.0 — publiée (2026-11-18)

Release `v0.5.0` : deux setups, signature, latest.json ; empreintes identiques aux fichiers
testés. Flux (nouvelle et ancienne adresse) : 0.5.0. Site redéployé (« réduire la taille »,
« Modifier »). Vraie mise à jour 0.4.0 → 0.5.0 par l'updater : téléchargée, signature vérifiée,
installée, relancée en 0.5.0 avec son moteur séparé (essai dans l'espace de l'application
Claude). Premier essai gêné par une instance restée ouverte : réussi au second.

## Phase 2 — lot « filigrane, en-têtes et pieds de page » (2026-11-18)

Branche `phase2-filigrane`. `crates/engine/src/stamps.rs` : un réglage (`StampConfig`) écrit sur
les pages choisies un filigrane et des en-têtes et pieds de page, en vrai texte dans le contenu
(imprimé, cherchable, sélectionnable).

- Filigrane : texte gras centré, en diagonale (45°) ou à l'horizontale, taille, couleur, opacité
  (alpha du remplissage : vraie transparence, sans mélange de couleur).
- En-tête et pied de page : gauche, centre, droite ; champs `{page}`, `{pages}`, `{date}`,
  `{fichier}` (ou `{file}`) remplis page par page ; premier numéro au choix ; marge, taille,
  couleur.
- Placé d'après la page affichée : sur une page pivotée (/Rotate), le point et l'angle sont
  convertis vers le contenu, le texte reste droit et aux bons bords.
- Objets marqués « PDFReaderStamp », le réglage complet (JSON en hexadécimal) sur le premier :
  appliquer de nouveau remplace l'ancien jeu, « Tout retirer » enlève tout, la boîte reprend le
  réglage en place. Les lignes marquées sont ignorées par « Modifier le texte ».
- Requête `Stamps` (current / apply / remove) : annulable dans la pile des pages, nouvelle
  génération du document. Annuler et rétablir sont permis à qui peut modifier le contenu, même
  sans le droit d'assembler.

Interface : bouton « Filigrane, en-têtes et pieds de page » dans la barre ; boîte avec filigrane
(case, texte, taille, couleur, opacité, orientation), six zones de texte, boutons d'insertion des
champs dans la dernière zone utilisée, taille, marge (mm), premier numéro, couleur, pages (toutes,
choisies, plage) ; par défaut « Page {page} sur {pages} » en bas au centre ; notification avec
« Annuler ».

Tests : `watermark_headers_and_numbers` (moteur) : réglage relu, en-tête gauche et droite et pied
centré aux bons endroits, numéros remplis, filigrane centré et en diagonale, rouge pâle (pas de
rouge plein) ; page pivotée vérifiée sur l'image affichée (texte droit, aux bons bords) ; nouvelle
application sur 3 pages numérotées à partir de 10 qui remplace l'ancienne ; enregistré, relu, tout
retiré, caractères d'origine intacts. Partie `phase2stamps` du scénario : boîte ouverte depuis la
barre, filigrane coché et renommé, nom du fichier inséré, appliqué, annulé depuis la notification,
appliqué de nouveau, boîte qui reprend le réglage, enregistré et relu, tout retiré. (4 passages
verts sur 18 parties). Essai réel (souris et clavier) : boîte ouverte, filigrane coché, « COPIE »
tapé, date insérée en haut à droite, Appliquer, Ctrl+S ; captures ; pypdf relit filigrane, numéros
et date (pages 1 et 10). L'essai a montré un débordement des trois zones d'en-tête (champ de
droite coupé) : corrigé (grille de trois colonnes, boîte plus large).

Trouvé en route (antérieur à ce lot, non corrigé ici) : sur une page pivotée par /Rotate, les
coordonnées envoyées à l'interface (couche de texte, annotations, champs, texte ajouté, lignes à
modifier) sont celles du contenu non pivoté retournées avec la hauteur de la page affichée : elles
tombent au mauvais endroit.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Filigrane / arrière-plan | 2026-11-18 | partiel | filigrane image ; arrière-plan ; filigrane derrière le texte | texte en diagonale lu en morceaux par PDFium (vérifié par la boîte englobante) |
| En-tête / pied de page / numéros | 2026-11-18 | fait | — | ordre de lecture et découpage des mots changent quand le contenu est régénéré |

## Phase 2 — correctif « pages pivotées » (2026-11-18)

Branche `phase2-rotation`. Défaut trouvé pendant le lot précédent : sur une page pivotée par
/Rotate (après « Organiser → pivoter », fréquent dans les PDF numérisés), toutes les positions
échangées avec l'interface étaient celles du contenu non pivoté retournées avec la hauteur de la
page affichée. Texte sélectionnable, recherche, liens, commentaires, champs, texte ajouté et
lignes à modifier tombaient au mauvais endroit ; ce qu'on y ajoutait aussi.

`crates/engine/src/frame.rs` : repère de la page affichée (boîte de la page, décalage compris, et
rotation). Conversions point et rectangle dans les deux sens, matrice pour placer un objet
construit à l'écran, points d'attache d'un surlignage dans l'ordre de l'affichage, haut de page
visé par une destination (lecture et écriture des signets). Le moteur calculait déjà tout dans le
repère de la page affichée : la conversion est ajoutée à chaque entrée et sortie.

- Lecture : couche de texte, recherche (deux chemins), lignes à modifier, liens, destinations,
  commentaires (rectangle, zones de surlignage, tracés), champs, texte ajouté.
- Écriture : surlignage et marquages, note, dessin, formes, tampons de « Remplir et signer »
  (rectangle et objets de l'apparence : texte, coche, signature, zone de texte, légende, tampons
  prédéfinis), texte écrit dans la page, filigrane, signets.
- Couche de texte : les mots se forment dans le sens de lecture des lettres (angle de PDFium,
  mesuré en sens horaire), puis leur boîte passe dans la page affichée. Le texte d'une page
  pivotée (vertical à l'écran) et le texte ajouté droit à l'écran donnent de vrais mots.

Tests : `frame` (aller-retour des conversions, 4 rotations, boîte décalée) et
`rotated_pages_use_displayed_coordinates` (moteur), pour chaque quart de tour : plus de 95 % de
l'encre du rendu dans les boîtes de mots ; recherche et ligne à modifier sur le même mot ;
rectangle relu à sa place et dessiné là ; tracé relu tel quel ; surlignage d'un mot relu sur le
mot et dessiné ; texte de « Remplir et signer » relu à sa place et droit à l'écran ; texte écrit
dans la page droit et relu par la couche de texte ; destination de signet aller-retour ;
enregistré puis relu. Tous les tests existants inchangés et verts.

Limites : l'icône d'une note suit le contenu (pivotée avec la page) ; une zone de texte créée
puis la page pivotée garde l'ancienne position mémorisée pour sa modification.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Pages pivotées | 2026-11-18 | fait | icône des notes non redressée | former les mots d'un texte vertical à l'écran (angle des lettres en sens horaire) |

## Version 0.6.0 — préparation (2026-11-18)

Branche `release-0.6.0` : version 0.6.0, notes dans `tools/release/notes/0.6.0.md` (filigrane,
en-têtes, pieds de page et numéros de page ; correctif des pages pivotées), site : la ligne
« Modifier » cite le filigrane, les en-têtes, pieds de page et numéros de page (fr, en).

Construit : setup normal signé (9,9 Mo) et setup hors ligne (217 Mo, WebView2 signé par
Microsoft). Vérifié : signature Ed25519 du setup valide pour la clé publique de l'application
(fichier et commentaire signés), latest.json en 0.6.0, aucun chemin personnel dans l'exécutable ;
mise à niveau silencieuse 0.5.0 → 0.6.0 en 3,8 s, données identiques, lecteur par défaut
inchangé ; scénario complet vert sur la 0.6.0 installée (18 parties) ; 0.5.0 officielle
réinstallée (empreinte identique à la Release) pour essayer la vraie mise à jour après
publication.

## Version 0.6.0 — publiée (2026-11-18)

Release `v0.6.0` : deux setups, signature, latest.json ; empreintes identiques aux fichiers
testés. Flux (nouvelle et ancienne adresse) : 0.6.0. Site redéployé (ligne « Modifier » avec le
filigrane, les en-têtes, pieds de page et numéros de page, fr et en). Vraie mise à jour 0.5.0 →
0.6.0 par l'updater : téléchargée, signature vérifiée, installée, relancée en 0.6.0 avec son
moteur séparé (essai dans l'espace de l'application Claude).

## Phase 2 — lot « reconnaître le texte (OCR) » (2026-11-18)

Branche `phase2-ocr`. `crates/engine/src/ocr.rs` : la page est rendue en image (300 ppp, au plus
10 000 pixels de côté et 40 Mpx) et lue par le moteur OCR intégré à Windows
(Windows.Media.Ocr, appelé par la caisse `windows`) : hors ligne, langues installées avec
Windows (ici français et anglais), rien à embarquer dans l'installation (Tesseract, prévu au
départ, n'est plus nécessaire). Chaque mot reconnu est écrit en texte invisible (mode de rendu
3) exactement sur son encre : police à la hauteur de la ligne, mot étiré à la largeur lue, espace
finale pour le copier-coller, placé par le repère de la page affichée (page pivotée comprise).

- Objets marqués « PDFReaderOCR » : reconnaître de nouveau remplace la couche, et elle se
  retire. « A déjà du texte » ignore cette couche (une page passée à l'OCR par un autre logiciel
  compte comme ayant du texte).
- Requête `Ocr` (languages / page / finish / remove) : page par page pour la progression et
  l'arrêt ; l'état d'avant est mémorisé à la première page (annulation en une fois, pile des
  pages) ; la fin de série change la génération du document.

Interface : bouton « Reconnaître le texte (OCR) » dans la barre ; boîte : langue (celles de
Windows, celle de l'interface par défaut), pages (toutes, affichée, plage), « laisser telles
quelles les pages qui ont déjà du texte », progression, « Arrêter » ; message (mots reconnus,
pages laissées) avec « Annuler ». À l'ouverture, si les premières pages n'ont aucun texte :
bandeau « Ce document semble numérisé » avec « Reconnaître le texte ».

Tests : `ocr_makes_scans_searchable` (moteur, sur `06-scan-sans-texte.pdf`) : 35 lignes, 314
mots en 1,1 s ; rendu identique au pixel près ; plus de 90 % de l'encre dans les boîtes de mots ;
un mot reconnu retrouvé par la recherche ; enregistré et relu ; nouvelle reconnaissance sans
doublon ; retrait complet ; une page de texte « a déjà du texte », pas le scan.
Partie `phase2ocr` du scénario (3 passages verts sur 19 parties) : bandeau « numérisé » sur le
scan, son bouton ouvre la boîte, reconnaissance : 314 mots, mot retrouvé par la recherche (9
fois), tuile identique, couche de texte dans la page, message, bandeau retiré ; « Annuler » de la
notification ; refait, enregistré, relu (pas de bandeau) ; page de texte laissée telle quelle.
Essai réel (souris et clavier) : bandeau, boîte, « Reconnaître », recherche « ligatures » (7
résultats surlignés exactement sur les mots du scan), Ctrl+S ; pypdf relit les 314 mots, lignes
dans l'ordre.

Plus dur que prévu : attendre le résultat de l'OCR sur un fil initialisé en appartement unique
bloque, et l'espace multithread de COM disparaît avec son dernier fil (fabriques gardées en cache
par `windows` → objet libéré, plantage) : chaque appel tourne sur un fil à lui et l'espace
multithread est gardé en vie pour le processus (CoIncrementMTAUsage). Les champs d'une opération
(`skipText`) demandaient `rename_all_fields`.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| OCR d'un document scanné | 2026-11-18 | fait | texte vertical ou très penché (l'OCR de Windows lit les lignes horizontales) ; langues non installées dans Windows | appartement COM et durée de vie de l'espace multithread |
| Détection d'un scan + suggestion | 2026-11-18 | fait | — | — |

## Version 0.7.0 — préparation (2026-12-01)

Branche `release-0.7.0` : version 0.7.0, notes dans `tools/release/notes/0.7.0.md` (reconnaître
le texte des documents numérisés, OCR ; bandeau à l'ouverture d'un scan), site : la ligne
« Organiser et convertir » cite l'OCR (fr, en) ; taille du setup hors ligne portée à environ
290 Mo : Microsoft a publié un installeur autonome de WebView2 plus lourd (1.3.319.41, 294 Mo,
signé par Microsoft, vérifié par build.py).

Construit : setup normal signé (9,9 Mo) et setup hors ligne (294 Mo). Vérifié : signature Ed25519
du setup valide pour la clé publique de l'application (fichier et commentaire signés),
latest.json en 0.7.0, aucun chemin personnel dans l'exécutable (le .pdb n'est cité que par son
nom) ; mise à niveau silencieuse 0.6.0 → 0.7.0 en 2,5 s, données identiques, lecteur par défaut
inchangé ; scénario complet vert sur la 0.7.0 installée (19 parties, dont l'OCR : 314 mots,
aspect inchangé) ; 0.6.0 officielle réinstallée (empreinte identique à la Release) pour essayer
la vraie mise à jour après publication.

## Version 0.7.0 — publiée (2026-12-01)

Release v0.7.0 publiée (4 fichiers : setup, signature, setup hors ligne, latest.json) ; le flux
de mise à jour, y compris l'ancienne adresse redirigée, sert la 0.7.0. Site déployé : OCR cité et
setup hors ligne d'environ 290 Mo (fr, en). Vraie mise à jour vérifiée : la 0.6.0 officielle
installée accepte la vérification, propose la 0.7.0, l'installe (« Installer et redémarrer ») et
se relance en 0.7.0 avec son moteur séparé.

## Phase 2 — lot « caviarder » (2026-12-01)

Branche `phase2-redact`. `crates/engine/src/redact.rs` supprime réellement ce qui est sous les
zones, puis les recouvre d'un rectangle noir :

- Texte : chaque caractère du calque de texte est relié à son objet (FPDFText_GetTextObject) ;
  il est retiré si son centre ou un cinquième de sa boîte est dans la zone. L'objet texte touché
  est remplacé par son image à 300 ppp où les caractères retirés sont effacés (le reste de la
  ligne garde exactement son aspect, quelle que soit la police) ; les mots gardés sont reposés en
  texte invisible, étirés à leur place, avec leur espace : ils restent cherchables,
  sélectionnables et copiables. Un texte d'OCR touché garde sa marque.
- Images : rendues avec leur masque, les pixels sous la zone peints ; un scan opaque est
  réécrit sans masque. Tracés entièrement dans une zone : retirés.
- Formulaires (XObject) touchés : déballés dans la page (objets transformés, même place) ;
  PDFium ne réécrit pas le flux d'un formulaire modifié, et un formulaire partagé reste intact
  sur les autres pages.
- Commentaires, liens et champs touchés : retirés avec leurs fenêtres et leurs réponses ; la
  valeur et l'apparence d'un champ retiré sont effacées.
- `purge` (lopdf) : entrées de ressources que plus aucun contenu ne nomme retirées (page et
  formulaires, dictionnaires partagés par union), champs dont le widget n'est plus sur une page
  retirés de /AcroForm, vignettes et /PieceInfo des pages retirées, objets non référencés
  supprimés. L'hôte relit le document purgé et l'enregistre ensuite en entier (jamais en
  incrémental) ; l'état d'avant reste annulable (pile des pages). Document protégé par mot de
  passe : refusé (la purge passe par une copie en clair).

Interface : bouton « Caviarder » dans la barre ; barre de l'outil : mode « texte » (la sélection
devient une marque) ou « zone » (rectangle tracé, un clic sur une marque la retire), « Rechercher
et marquer… » (toutes les occurrences du document), nombre de zones, « Effacer les marques »,
« Appliquer » ; confirmation (ce qui disparaît, annulable tant que le document est ouvert) ;
message avec « Annuler ». Les marques sont rouges, en attente dans l'interface (PDFium ne sait pas
créer d'annotation /Redact).

Tests : `redaction_removes_content_for_good` (moteur) : un mot de la page 1 retiré, aspect
inchangé hors de la zone (moins de 0,2 % de pixels), zone noire, mot absent du texte et du
contenu de la page après purge, ancien flux retiré du fichier, voisin cherchable, rendu
identique après relecture, autres pages inchangées ; page pivotée (le mot visé à l'écran est
celui retiré) ; mot dans un formulaire XObject (absent de tout flux du fichier) ; scan (pixels
noirs, image d'origine absente du fichier) ; champ rempli et surlignage retirés, valeur absente
du fichier. Partie `phase2redact` du scénario (3 passages verts sur 20 parties) : outil, mot
marqué par la recherche, zone tracée puis retirée d'un clic puis retracée, « Appliquer »
confirmé, mot introuvable et voisin trouvé, marques effacées, « Annuler » de la notification,
refait, enregistré, relu sans le mot. Essai réel (souris) : mot sélectionné à la souris, zone
tracée, confirmation, rectangles noirs, Ctrl+S, recherche : le mot n'est plus sur la page 1 ;
pypdf relit le fichier sans le mot, reste de la ligne et du titre intacts, fichier réécrit en
entier.

Plus dur que prévu : PDFium ne sait ni créer une annotation /Redact, ni réécrire le flux d'un
formulaire modifié, ni oublier les anciens objets à l'enregistrement : marques gardées dans
l'interface, formulaires déballés, purge par lopdf.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Caviarder | 2026-12-01 | fait | tracés vectoriels qui dépassent de la zone gardés (recouverts) ; document protégé par mot de passe refusé ; texte d'un arbre de structure (/ActualText) non retiré | objets anciens gardés par PDFium à l'enregistrement, formulaires non réécrits |

## Phase 2 — lot « nettoyer le document » et « exporter en texte » (2026-12-01)

Branche `phase2-clean`. `crates/engine/src/clean.rs` (lopdf, sur une copie en clair, comme la
compression) : métadonnées (/Info, /Metadata de tous les objets, vignettes, /PieceInfo,
/LastModified), pièces jointes (arbre /EmbeddedFiles, /AF, commentaires « pièce jointe »),
scripts et actions (JavaScript du document, action à l'ouverture risquée, /AA partout, actions
JavaScript, Launch, SubmitForm, ImportData et Rendition des liens et champs), commentaires (tout
sauf liens et champs, fenêtres orphelines comprises), signets ; texte invisible (mode de rendu 3)
retiré par PDFium avant la réécriture. Objets non référencés supprimés, fichier toujours réécrit
en entier. Document protégé par mot de passe : refusé. `export::text` : texte des pages, CR LF,
caractères de contrôle retirés, une ligne vide entre les pages.

Hôte : requêtes `Clean` (sur place ou copie rouverte dans l'onglet, comme « Compresser ») et
`ExportText` (refusé si l'auteur interdit la copie). Interface : boutons « Exporter en texte »
(boîte d'enregistrement .txt, message, avertissement si le document n'a presque pas de texte) et
« Nettoyer le document » (cases : métadonnées, pièces jointes, scripts cochés ; commentaires,
signets, texte invisible au choix ; « Nettoyer et remplacer » ou « Copie nettoyée… » ; message
qui dit ce qui a été retiré).

Tests : `clean_removes_hidden_information` (moteur) : 3 pièces jointes retirées du fichier (plus
d'arbre ni de flux joint), page identique ; 8 scripts du formulaire de calcul retirés, champs
gardés ; métadonnées, surlignage, note (son texte absent du fichier), signets et 2 mots
invisibles retirés, page rendue identique, 10 pages ; texte exporté (pages 1 à 10, CR LF, une
page seule). Partie `phase2clean` du scénario (3 passages verts sur 21 parties) : boîte ouverte
depuis la barre, « Nettoyer et remplacer » : 3 → 0 pièce jointe, auteur et producteur vides,
message ; scripts retirés dans une copie ; texte exporté (32 924 caractères, page 2 seule).
Essai réel (souris) : boîte, commentaires cochés, « Copie nettoyée… » par la boîte
d'enregistrement de Windows, copie rouverte dans l'onglet, message « Retiré : les métadonnées, 3
pièces jointes » ; « Exporter en texte » par la boîte d'enregistrement ; pypdf : copie sans pièce
jointe ni métadonnée, 10 pages ; fichier texte UTF-8 en CR LF.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Nettoyer le document | 2026-12-01 | fait en partie | contenu des calques masqués (retirer un calque demande de réécrire le contenu marqué) | — |
| Exporter en texte brut | 2026-12-01 | fait | — | — |

## Phase 2 — lot « liens » (2026-12-01)

Branche `phase2-links`. `crates/engine/src/links.rs` : PDFium ne sait pas écrire une destination
interne (/Dest) ; les liens sont donc écrits avec lopdf dans une copie en clair, que l'hôte relit
(comme le caviardage ; l'état d'avant reste annulable, enregistrement complet). Ajouter : annotation
/Link sans bordure, imprimable, /A /URI ou /Dest [page /XYZ gauche haut null] (haut de la page
cible, page pivotée comprise) ; modifier et supprimer : lien retrouvé par son rectangle (à un point
près). Adresses : http(s) et mailto acceptés, « www.… » complété en https, une adresse e-mail en
mailto, caractères hors ASCII encodés, javascript:, file: et le reste refusés.

Correctif : `vendor/pdfium-render` parcourait les liens en passant un rang de lien comme position
d'annotation à FPDFLink_Enumerate ; sur une page qui porte aussi des commentaires, le même lien
était lu plusieurs fois (liens en double, depuis le début). L'itérateur avance maintenant la
position rendue par PDFium.

Interface : bouton « Liens » (outil) ; barre d'aide ; liens de la page encadrés en pointillés ;
rectangle tracé → boîte « Nouveau lien » (adresse web ou e-mail, ou page de ce document) ; clic sur
un lien → « Modifier le lien » avec « Supprimer le lien » ; adresse refusée signalée sous le champ ;
message avec « Annuler ».

Tests : `links_are_added_changed_and_removed` (moteur) : adresses normalisées et refusées ; lien
vers une adresse et vers la page 5 (rectangle exact, haut de la page), modifié en lien vers une
page, supprimé ; lien introuvable, page ou adresse invalide refusés ; autres pages inchangées ;
page pivotée (rectangle tracé = rectangle du lien) ; chaque lien lu une seule fois sur une page qui
porte un surlignage et une note. Partie `phase2links` du scénario (3 passages verts sur 22 parties) :
outil, lien créé par un rectangle tracé (un seul contour), modifié en lien vers la page 3 par un
clic, javascript: refusé dans la boîte, suppression puis « Annuler », enregistré et relu. Essai réel
(souris) : lien www.exemple.fr et lien vers la page 5 tracés, clic sur ce dernier (outil fermé) :
la page 5 s'affiche ; pypdf relit les deux liens.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Ajouter et modifier des liens | 2026-12-01 | fait | lien vers un autre fichier ; document protégé par mot de passe refusé | liens lus en double par pdfium-render quand la page porte des commentaires |

## Version 0.8.0 — préparation (2026-12-05)

Branche `release-0.8.0` : version 0.8.0, notes dans `tools/release/notes/0.8.0.md` (caviarder,
nettoyer le document, exporter en texte, liens ; correction des liens lus deux fois), site : « Organiser
et convertir » cite l'export en texte, « Modifier » les liens, « Protéger » le caviardage et le
nettoyage des informations cachées (fr, en).

Construit : setup normal signé (10,0 Mo) et setup hors ligne (294 Mo). Vérifié : signature Ed25519
du setup valide pour la clé publique de l'application (fichier et commentaire signés), latest.json
en 0.8.0 avec la même signature ; aucun nom d'utilisateur dans l'exécutable (le .pdb n'est cité que
par son nom ; seul reste le dossier de compilation de QuickJS, comme en 0.7.0) ; mise à niveau
silencieuse 0.7.0 → 0.8.0 en 2,3 s, données identiques, lecteur par défaut inchangé ; scénario
complet vert sur la 0.8.0 installée (22 parties, dont caviardage, nettoyage et liens) ; 0.7.0
officielle réinstallée (empreinte identique à la Release) pour essayer la vraie mise à jour après
publication.

## Version 0.8.0 — publiée (2026-12-06)

Release v0.8.0 publiée (setup, signature, setup hors ligne, latest.json) ; le flux de mise à jour
sert la 0.8.0, y compris par l'ancienne adresse qui redirige. Branche fusionnée dans main (site et
CI). Vraie mise à jour vérifiée : la 0.7.0 officielle installée, avec un dossier de données neuf,
accepte la recherche de mises à jour, propose la 0.8.0, « Installer et redémarrer » l'installe et
relance l'application (0.8.0, moteur séparé lancé).

## Phase 2 — images de la page (2026-12-22)

Branche `phase2-edit-images`. Moteur : `content.rs` lit le contenu d'une page (états graphiques,
rognages, dessins) et `pageimages.rs` liste, ajoute, place, pivote, remplace ou supprime une image
en ne réécrivant que le passage concerné, par lopdf, puis le document est relu.

Pourquoi ne pas passer par PDFium : quand il réécrit un contenu dont un objet existant a changé, il
garde les rognages mais perd les dégradés (`sh`) et les images en ligne (vérifié par un essai).
Conséquence connue pour des outils déjà livrés (corrigée le 2026-12-23) : « Modifier le
texte », le caviardage et le retrait du texte caché (nettoyage).

Interface : bouton « Images » ; images de la page encadrées ; clic pour choisir, glisser, poignées,
flèches (une seule étape d'annulation par série), Suppr, Échap, Ctrl+Z ; barre Ajouter, Remplacer,
Pivoter, Supprimer, Annuler. Une image ajoutée arrive au centre de la partie visible de la page.

Tests : moteur (`pageimages.rs`, 2 tests) : page avec rognage, image en ligne, groupe, dégradé et
rognage partagé, pages pivotées à 90, 180 et 270°, refus ; page numérisée et page vectorielle.
Partie `phase2pageimages` du scénario (3 passages verts sur 23 parties) : ajouter, glisser, agrandir,
flèches, pivoter, remplacer, fichier refusé, supprimer puis annuler, enregistré et relu. Essai réel
(souris, clavier et boîte de fichiers de Windows) : mêmes gestes, enregistré ; pypdf relit l'image et
le texte.

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Ajouter / remplacer / supprimer des images | 2026-12-22 | fait | image d'un groupe qui contient autre chose ; document protégé par mot de passe refusé | PDFium perd dégradés et images en ligne en réécrivant une page |

## Phase 2 — contenu préservé (2026-12-23)

Branche `phase2-keep-content`. « Modifier le texte », le caviardage et le retrait du texte caché
faisaient réécrire la page par PDFium, qui y perdait les dégradés, les motifs et les images en ligne.
Présent dans la 0.8.0 et avant.

Moteur : `surgery.rs` numérote chaque dessin (contenu marqué) dans une copie temporaire ; PDFium lit
cette copie et dit quel objet vient de quels octets ; seuls ces octets changent dans le vrai contenu.
- Texte retiré : la suite de la ligne est recalée d'après des positions mesurées par des sondes.
- Nouveau texte : codes de caractères demandés à PDFium, écrits à la place des anciens. Police proche
  si besoin : ajout pur, dans un flux à part.
- Groupe (XObject) touché par un caviardage : copié pour cette page, plus déballé.
- Les flux d'une page restent séparés après une modification d'image : retirer ensuite un texte ajouté
  par PDFReader ne réécrit que son propre flux.

Purge du caviardage : elle trie aussi les ressources héritées de l'arbre des pages et celles rangées
par référence, où l'objet d'origine serait resté avec la nouvelle méthode (la 0.8.0 n'a pas ce défaut :
essayé).

Texte de remplacement (`ActualText`, `Alt`, `E`, dans le contenu et dans l'arbre de structure) : retiré
avec le dessin qu'il décrit. Défaut de la 0.8.0, essayé sur son code : après un caviardage, la
description rangée dans l'arbre de structure d'un PDF balisé restait dans le fichier. Le caviardage lit
désormais les lettres dessinées, pas leur texte de remplacement.

Documents protégés ou de plus de 128 Mo : « Modifier le texte » passe encore par PDFium, après un
essai sur une copie de la page ; refusé, avec un message, si le reste de la page en souffrirait.

Tests : `redactleak.rs` (image et texte caviardés absents du fichier, où que soient rangées les
ressources et les descriptions) ; `keepcontent.rs` (page avec dégradé, motif, masque, image en ligne, groupe et textes
enchaînés ; un témoin vérifie que PDFium l'abîme bien) et `keepcorpus.rs` (corpus sauf le fichier de
2 Go et les documents chiffrés, deux premières pages) : aucun pixel nettement changé hors de la ligne
ou de la zone. Trois passages verts du scénario (23 parties). Essai réel (souris) sur une page à
dégradé, motif et image en ligne : ligne modifiée, nom caviardé, enregistré ; page intacte ailleurs, mots
retirés absents du fichier (pypdf, pikepdf).

| ID | date | état | manque | plus dur que prévu |
| --- | --- | --- | --- | --- |
| Contenu préservé (texte, caviardage, texte caché) | 2026-12-23 | fait | texte caché dans un groupe non retiré | PDFium ne dit pas d'où vient un objet : il a fallu numéroter les dessins |

## Vérifications plus rapides (2026-12-23)

`python tools/check.py` lance toute la vérification d'un lot : types, traductions, clippy, tests,
construction de l'application, trois passages du scénario. Rien n'est retiré ; ce qui est indépendant
tourne en même temps. `--tests [mot]` et `--e2e` n'en lancent qu'une partie, pendant le travail.

| Étape, après un changement dans le moteur | avant | après |
| --- | --- | --- |
| compiler les tests | 42 s | 8 s |
| lancer les tests | 38 s | 11 s |
| construire l'application (vérification) | 67 s | 30 s |
| trois passages du scénario | environ 3 min | 93 s |

Vérification complète mesurée : 2 min 23, tout compris.

- Tests du moteur : un seul programme (`tests/all.rs`) au lieu de 21 à assembler. Un fichier oublié dans
  `all.rs` fait échouer `all_files_are_run`. Chaque test tourne dans son propre processus.
- Profil `dev` : informations de débogage réduites aux lignes, bibliothèques optimisées. Une première
  construction complète est plus longue (environ 4 min 30), une seule fois.
- Application : construction incrémentale pour les vérifications seulement. `tools/release/build.py`
  lancé seul garde les réglages des versions publiées, essayées une fois installées.
- Scénario : trois passages en même temps, chacun avec ses données et son profil WebView2. Avec
  `PDFREADER_E2E`, l'application n'impose donc plus la fenêtre unique ; en usage normal, rien ne change.
- `engine_host_round_trip_crash_and_garbage` compare deux durées à 5 ms près : faussé par les tests
  voisins, il tourne seul, à la fin. Seuil inchangé.

## Version 0.9.0 — préparation (2026-12-23)

Branche `release-0.9.0` : version 0.9.0, notes dans `tools/release/notes/0.9.0.md` (images de la page ;
contenu préservé ; correction du caviardage des PDF balisés, avec le conseil de refaire depuis
l'original les documents caviardés en 0.8.0). Site : « Modifier » cite les images (fr, en).

Construit : setup normal signé (10,1 Mo) et setup hors ligne (295 Mo). Vérifié : signature Ed25519 du
setup valide pour la clé publique de l'application (fichier et commentaire signés), latest.json en 0.9.0
avec la même signature ; aucun nom d'utilisateur dans l'exécutable (seul reste le dossier de compilation
de QuickJS, comme en 0.8.0) ; mise à niveau silencieuse 0.8.0 → 0.9.0 en 1,6 s, données identiques,
lecteur par défaut inchangé ; tests du moteur verts ; trois scénarios complets verts sur la 0.9.0
installée (23 parties) et un sur l'exécutable du setup hors ligne, recompilé à part ; 0.8.0 officielle
réinstallée (empreinte identique à la Release) pour essayer la vraie mise à jour après publication.

## Version 0.9.0 — publiée (2026-12-23)

Release v0.9.0 publiée (setup, signature, setup hors ligne, latest.json ; empreintes en ligne identiques
aux fichiers construits) ; le flux de mise à jour sert la 0.9.0, y compris par l'ancienne adresse qui
redirige. Branche fusionnée dans main, site à jour (fr, en). Vraie mise à jour vérifiée : la 0.8.0
officielle installée, avec un dossier de données neuf, propose la 0.9.0, l'installe et relance
l'application (0.9.0, moteur séparé lancé).

Limite de ces essais : lancés depuis l'application Claude (paquet MSIX), les installeurs écrivent dans une
copie privée de `%LOCALAPPDATA%` et du registre, pas dans le vrai profil Windows. L'installation et la mise
à jour y fonctionnent. Seuls les raccourcis (Bureau, menu Démarrer) sortent de cette copie. La 0.9.0 a
ensuite été installée dans le vrai Windows par un terminal ordinaire et lancée depuis le raccourci du
Bureau, lecteur par défaut inchangé. Reste à essayer hors du paquet : la mise à jour automatique, à la
prochaine version.

## Phase 2 — champs de formulaire (2026-12-23)

Branche `phase2-form-editor`. Outil « Champs de formulaire » : créer (rectangle, clic, ou clavier au milieu
de la vue), déplacer, redimensionner, aligner, espacer, ordonner (Tab), dupliquer, régler et supprimer des
champs AcroForm, y compris ceux d'un autre logiciel.

- Moteur : `formedit.rs`. PDFium remplit des champs mais n'en crée pas : dictionnaires, /AcroForm et
  apparences vides écrits avec lopdf dans une copie en clair, relue ensuite ; le document ouvert ne change
  qu'une fois tout réussi. L'apparence d'un champ rempli est refaite par PDFium (valeur effacée puis
  ressaisie) : même rendu que la saisie. Case ou bouton d'un autre logiciel : dessin gardé, étiré.
- Trouvé par les tests : les noms d'états (/AP) sont lus en encodage PDF et non en UTF-8 ; une valeur comme
  « Élevé » est écrite ainsi, les caractères non latins sont refusés.
- Corrigé au passage : après la suppression d'un commentaire, la liste des champs déjà lue gardait les
  anciens rangs, une saisie pouvait viser un autre champ. La liste est maintenant relue.
- Barre d'outils : sur une fenêtre étroite elle passe sur deux lignes au lieu de couper la page et le zoom.
- Refus expliqués : mot de passe, XFA, champ signé, nom déjà pris.
- Limites : pas de boutons d'action, de calculs ni de formats à créer ; pas de détection automatique ;
  renommer un bouton radio avec le nom d'un autre groupe ne les réunit pas (« Ajouter un choix » le fait).

Vérifié : 7 tests du moteur (tous les types, réglages, valeurs accentuées, pages pivotées et recadrées,
ordre, suppression, formulaire existant, refus) ; fichier relu par pypdf ; essai à la vraie souris ;
vérification complète verte, scénario à 24 parties, trois passages.

## Version 0.10.0 — préparation (2026-12-23)

Branche `release-0.10.0` : version 0.10.0, notes dans `tools/release/notes/0.10.0.md` (champs de
formulaire ; rang des champs après la suppression d'un commentaire ; barre d'outils sur deux lignes).
Site : « Modifier » cite les champs de formulaire (fr, en).

Construit : setup normal signé (10,2 Mo) et setup hors ligne (295 Mo). Vérifié : signature Ed25519 valide
pour la clé publique de l'application (fichier et commentaire signés), latest.json en 0.10.0 avec la même
signature ; aucun nom d'utilisateur dans l'exécutable ; mise à niveau silencieuse 0.9.0 → 0.10.0 en 1,9 s,
données identiques, lecteur par défaut inchangé ; trois scénarios complets verts sur la 0.10.0 installée
(24 parties) et un sur l'exécutable du setup hors ligne ; 0.9.0 officielle réinstallée (empreinte identique
à la Release) pour essayer la vraie mise à jour après publication. Ces essais d'installation ont lieu dans
la copie privée du paquet MSIX de Claude, pas dans le vrai profil Windows.

## Version 0.10.0 — publiée (2026-12-23)

Release v0.10.0 publiée (setup, signature, setup hors ligne, latest.json ; empreintes en ligne identiques
aux fichiers construits) ; le flux de mise à jour sert la 0.10.0, y compris par l'ancienne adresse qui
redirige. Branche fusionnée dans main, site à jour (fr, en). Vraie mise à jour vérifiée dans la copie
privée du paquet MSIX : la 0.9.0 officielle, avec un dossier de données neuf, propose la 0.10.0, l'installe
et relance l'application (moteur séparé lancé). Constaté aussi par l'utilisateur dans son vrai Windows :
la 0.9.0 installée a proposé la mise à jour et l'a faite.

## Phase 2 — détection des champs (2026-12-23)

Branche `phase2-detect-fields`. « Détecter », dans l'outil « Champs de formulaire », repère les espaces à
remplir de la page ou de tout le document et en fait des champs, en une seule annulation.

- Moteur : `detect.rs`. Traits et rectangles du dessin (objets réutilisables compris) réunis en lignes et en
  cadres, plus les caractères (« ____ », points, ☐, ○, « [ ] », « |_|_| ») ; chaque champ prend le nom et la
  description du texte voisin. Création par `formedit::add_found` : sans contour, la page en a déjà un.
- Règle : dans le doute, rien. Écartés : texte souligné, filets, sommaires, tableaux de données, graphiques,
  encadrés, notes de bas de page.
- Trouvé par les tests : un plan très serré donnait des centaines de milliers de cadres et bloquait le
  moteur ; limites ajoutées (moins de 50 ms sur ce cas).
- Trouvé à la relecture : un formulaire dont chaque case porte son petit libellé passait pour un tableau de
  données ; corrigé.
- Corrigé au passage : chaque notification relançait le compte à rebours des autres, qui s'empilaient.
- Limites : une page numérisée n'est pas lue (message clair) ; pas de listes, de formats ni de calculs
  devinés ; plusieurs lignes de réponse donnent un champ par ligne ; dans une date « __/__/____ »,
  le texte saisi passe sur les barres imprimées.

Vérifié : 12 tests du moteur (lignes, cadres, tableaux, groupes, pages ordinaires, pages pivotées et
recadrées, dessins serrés, remplissage et relecture) ; rendu de quatre formulaires remplis regardé ;
vérification complète verte, scénario à 25 parties, trois passages. Pas d'essai à la vraie souris : PDFReader
était ouvert chez l'utilisateur.

## Version 0.11.0 — préparation (2026-12-23)

Branche `release-0.11.0` : version 0.11.0, notes dans `tools/release/notes/0.11.0.md` (détection des
champs ; notifications qui s'empilaient). Site : « Modifier » cite la détection (fr, en).

Construit : setup normal signé (10,3 Mo) et setup hors ligne (295 Mo). Vérifié : signature Ed25519 valide
pour la clé publique de l'application (fichier et commentaire signés), latest.json en 0.11.0 avec la même
signature ; aucun nom d'utilisateur dans l'exécutable ; mise à niveau silencieuse 0.10.0 → 0.11.0 en 2 s,
données identiques, lecteur par défaut inchangé ; trois scénarios complets verts sur la 0.11.0 installée
(25 parties) et un sur l'exécutable du setup hors ligne ; 0.10.0 officielle réinstallée (empreinte identique
à la Release) pour essayer la vraie mise à jour après publication. Essais d'installation dans la copie
privée du paquet MSIX de Claude, pas dans le vrai profil Windows.

## Version 0.11.0 — publiée (2026-12-23)

Release v0.11.0 publiée (setup, signature, setup hors ligne, latest.json ; empreintes en ligne identiques
aux fichiers construits) ; le flux de mise à jour sert la 0.11.0, y compris par l'ancienne adresse qui
redirige. Branche fusionnée dans main, site à jour (fr, en). Vraie mise à jour vérifiée dans la copie
privée du paquet MSIX : la 0.10.0 officielle, avec un dossier de données neuf, propose la 0.11.0, l'installe
et relance l'application (moteur séparé lancé).

## Phase 2 — comparer deux PDF (2026-12-23)

Branche `phase2-compare`. « Comparer deux fichiers… » (accueil) ou « Comparer avec un autre fichier »
(document ouvert) : les deux versions côte à côte dans un onglet, et la liste de ce qui change.

- Moteur : `compare.rs`. Les mots des deux documents sont alignés bout à bout : passages uniques d'abord,
  puis plus courte suite de modifications (Myers). Un texte qui change de ligne ou de page n'est pas une
  différence ; mots coupés, ligatures et guillemets sont ramenés à la même forme ; en-têtes et numéros de
  page sont comparés à part. Les pages sont appariées par leur texte, ou par leur image si elles n'en ont pas.
- Aspect, une paire de pages à la fois : police et taille des mots, puis image des pages superposées, texte
  changé masqué. Si le texte a trop bougé, seules les images sont comparées, et l'écran le dit.
- Les deux fichiers sont ouverts à part, tels qu'enregistrés ; aucun n'est modifié. Un document ouvert et
  non enregistré est signalé dans la boîte.
- Trouvé par les tests : page ajoutée prise pour un simple texte ajouté ; page décalée d'une fraction de
  point ou logo resté en place signalés à tort. Trouvé à la relecture : une page géante aurait demandé
  plusieurs gigaoctets d'image ; taille limitée.
- Au passage : l'onglet actif reste visible quand il y en a beaucoup ; le moteur est légèrement optimisé
  pendant les tests (comparaison : 29 s → 6 s).
- Limites : deux pages numérisées ne sont comparées que par leur image (l'OCR donne le texte) ; un
  commentaire ajouté n'est pas une différence ; pas de rapport à exporter.

Vérifié : 18 tests du moteur (dont mille pages, tout le corpus comparé à lui-même, page géante) et 2 de
l'alignement ; nouvelle partie du scénario (choix, différences, F8, défilement commun, filtre, fermeture,
fichiers identiques) ; rendu regardé dans l'application.

Vérification complète verte : 86 tests, 1 test de durée, scénario à 26 parties, trois passages. Pas d'essai à la vraie
souris ; le choix par « Parcourir… » et un fichier protégé par mot de passe ne sont pas couverts par le scénario.

## Phase 2 — signer avec un certificat (2026-12-23)

Branche `phase2-sign`. Outil Signer → « Signer avec un certificat… » : tracer un cadre, cliquer sur la page ou
sur un champ de signature, choisir une identité, signer sur place ou sous un autre nom.

- Identités (`certs.rs`) : tout le chiffrement est fait par Windows, sans bibliothèque ajoutée ni réseau.
  Certificats de l'utilisateur, fichier .pfx / .p12 (ni installé, ni mot de passe gardé), ou identité
  auto-signée créée ici (RSA 3072, cinq ans), dans Windows ou dans un fichier.
- Signature (`sign.rs`) : PAdES niveau B, SHA-256, certificat du signataire couvert. Le fichier est complété,
  jamais réécrit : les signatures précédentes restent valides. Un nom hors de l'alphabet de la police
  standard est écrit en image. Le résultat est relu avant de remplacer le fichier.
- Garde-fou : enregistrer des pages modifiées dans un document signé demande confirmation ; protéger,
  compresser et nettoyer préviennent. Commenter ou remplir un champ ne casse rien.
- Au passage : un champ déjà signé n'affiche plus « Signer ici » par-dessus la signature.
- Limites : pas d'horodatage certifié (il faudrait un serveur) ; documents protégés par mot de passe, XFA ou
  certifiés sans modification refusés avec une explication ; le panneau de validation des signatures est la
  fonction suivante.

Vérifié : 8 tests du moteur (étendue signée, octet modifié détecté, pages pivotées et recadrées, deux
signatures, commentaire après signature, refus, tout le corpus) et 2 à la main : identité créée puis retirée
du magasin de certificats ; certificats RSA et EC délivrés par une autorité d'essai. Trois signatures
contrôlées aussi par OpenSSL (« CAdES Verification successful »). Nouvelle partie du scénario ; rendu regardé
dans l'application. Non essayé : une carte à puce, Acrobat, la vraie souris, les boîtes de fichiers de Windows.

Vérification complète verte : 94 tests, 1 test de durée, scénario à 27 parties, trois passages.

## Version 0.12.0 — préparation (2026-12-23)

Branche `release-0.12.0` : version 0.12.0, notes dans `tools/release/notes/0.12.0.md` (comparaison de deux
PDF, signature par certificat). Site : « Lire » cite la comparaison, « Remplir et signer » le certificat (fr, en).

Scénario corrigé : un premier essai sur la version installée a échoué une fois sur trois (dessin cliqué mais
non sélectionné). En quittant l'outil Dessin, la barre de réglages disparaît et la page remonte de 40 px, 50 à
100 ms plus tard ; le scénario cliquait après un délai fixe de 100 ms, parfois à côté. Mesuré, reproduit en
cliquant à l'ancienne position ; il attend maintenant le changement d'outil. L'application n'est pas en cause.
Les deux setups ont été reconstruits après cette correction et tous les contrôles refaits dessus.

Construit : setup normal signé (10,5 Mo) et setup hors ligne (295 Mo). Vérifié : signature Ed25519 valide
pour la clé publique de l'application (fichier et commentaire signés), latest.json en 0.12.0 avec la même
signature ; aucun nom d'utilisateur dans l'exécutable ; mise à niveau silencieuse 0.11.0 → 0.12.0 en 2 s,
données identiques, lecteur par défaut inchangé ; trois scénarios complets verts sur la 0.12.0 installée
(27 parties) et un sur l'exécutable du setup hors ligne ; 0.11.0 officielle réinstallée (empreinte identique
à la Release) pour essayer la vraie mise à jour après publication. Essais d'installation dans la copie
privée du paquet MSIX de Claude, pas dans le vrai profil Windows.

## Version 0.12.0 — publiée (2026-12-23)

Release v0.12.0 publiée (setup, signature, setup hors ligne, latest.json ; empreintes en ligne identiques
aux fichiers construits) ; le flux de mise à jour sert la 0.12.0, y compris par l'ancienne adresse qui
redirige. Branche fusionnée dans main, site à jour (fr, en). Vraie mise à jour vérifiée dans la copie
privée du paquet MSIX : la 0.11.0 officielle, avec un dossier de données neuf, propose la 0.12.0, l'installe
et relance l'application (moteur séparé lancé).

## Phase 2 — valider les signatures (2026-12-23)

Branche `phase2-verify`. À l'ouverture d'un document signé, un bandeau dit ce que valent ses signatures ; le
panneau « Signatures » (ou un clic sur la signature dans la page) l'explique.

- Deux questions séparées : le document est-il intact, et sait-on qui a signé ? Vert : les deux ; jaune :
  intact mais signataire non vérifié ; rouge : modifié, faux, abîmé ou certificat refusé.
- Contrôle de la signature et du certificat (`certcheck.rs`) par Windows, sans réseau : RSA, PSS, courbes
  elliptiques, anciens formats, horodatages. Autorités : celles que Windows connaît déjà.
- Changements faits après la signature (`signatures.rs`) : la version signée (début du fichier) est comparée
  au document actuel, objet par objet. Permis : autre signature, champs remplis, commentaires, signets,
  preuves d'archivage, sauf si le signataire l'a interdit (DocMDP, FieldMDP). Interdit : contenu, pages,
  champs ajoutés ou déplacés, signature redessinée, calques, scripts. Dans le doute, jamais « valide ».
  Motif, lieu et date sont lus dans la version signée, pas dans ce qui a été réécrit depuis.
- « Voir la version signée » rouvre le document tel que le signataire l'avait. « Faire confiance… » retient
  l'empreinte d'un signataire, sur cet ordinateur seulement (jamais exportée ni importée).
- Limites : une révocation récente n'est pas connue (il faudrait Internet) ; l'autorité d'un certificat
  sérieux peut manquer à Windows ; la liste européenne de confiance n'est pas lue ; un commentaire opaque posé
  sur le texte compte comme un commentaire, signalé mais permis ; le format adbe.x509.rsa_sha1 n'est pas lu.

Vérifié : 8 tests du moteur, dont 21 modifications faites après coup, chacune reconnue (et 2 cas sans
effet, bien laissés valides), et 7 fichiers signés
par OpenSSL (`tests/data/signed`) ; tout le corpus signé, commenté et relu. Nouvelle partie du scénario (28e) :
confiance, ajout permis, version signée, pages supprimées, autorité inconnue, document falsifié. Rendu regardé.
Non essayé : un document signé par un vrai prestataire, un document signé et chiffré, la vraie souris.

### Correction : signatures RSA-PSS selon la version de Windows

La CI (Windows Server 2025, 10.0.26100) a refusé le lot : `rsa-pss.pdf`, pourtant exact, y était annoncé
« Signature non valide » ; sous Windows 11 (10.0.26300) le même fichier est jugé valable. La fonction de haut
niveau de Windows (`CryptVerifyDetachedMessageSignature`) n'est donc plus utilisée pour RSA-PSS : `check_pss`
relit les réglages, compare l'empreinte du contenu, puis contrôle la signature des attributs avec les
fonctions de base (`BCryptVerifySignature`). Un horodatage RSA-PSS que Windows refuse est dit « impossible à
vérifier », pas faux. Tests : signature, date signée et réglage du sel changés, chacun reconnu ; le test essaie
maintenant tous les fichiers avant de conclure.

Confirmé par la CI (96afa39) : les 94 tests du moteur passent sous Windows Server 2025, `rsa-pss` compris.

## Version 0.13.0 — préparation (2026-12-23)

Branche `release-0.13.0` : version 0.13.0, notes dans `tools/release/notes/0.13.0.md` (vérification des
signatures reçues). Site : « Remplir et signer » cite cette vérification (fr, en).

Une première paire de setups, construite avant la correction RSA-PSS ci-dessus, a été écartée ; les deux ont été
reconstruits après elle. Construit : setup normal signé (10,5 Mo) et setup hors ligne (295 Mo). Vérifié :
signature Ed25519 valide pour la clé publique de l'application (fichier et commentaire signés), latest.json en
0.13.0 avec la même signature ; aucun nom d'utilisateur dans l'exécutable ; mise à niveau silencieuse
0.12.0 → 0.13.0 en 2 s, données identiques, lecteur par défaut inchangé ; trois scénarios complets verts sur la
0.13.0 installée (28 parties) et un sur l'exécutable du setup hors ligne ; 0.12.0 officielle réinstallée
(empreinte identique à la Release) pour essayer la vraie mise à jour après publication. Essais d'installation
dans la copie privée du paquet MSIX de Claude, pas dans le vrai profil Windows.

## Version 0.13.0 — publiée (2026-12-23)

Release v0.13.0 publiée (setup, signature, setup hors ligne, latest.json ; empreintes en ligne identiques
aux fichiers construits) ; le flux de mise à jour sert la 0.13.0, y compris par l'ancienne adresse qui
redirige. Branche fusionnée dans main, site à jour (fr, en). Vraie mise à jour vérifiée dans la copie
privée du paquet MSIX : la 0.12.0 officielle, avec un dossier de données neuf, propose la 0.13.0, l'installe
et relance l'application (moteur séparé lancé).

## Phase 2 — remplacer des pages (2026-12-23)

Branche `phase2-replace`. Dans « Organiser les pages », « Remplacer les pages » : les pages choisies prennent
le contenu de pages d'un autre PDF (document ouvert ou fichier), ou d'une image.

- Comme dans Acrobat, la page reste la même et seul ce qu'elle montre change (`replace.rs`) : signets, liens
  qui y mènent, liens et champs qu'elle porte restent en place. Elle prend la taille, le sens et les
  commentaires de la nouvelle page ; ses anciens commentaires restent, sauf si on décoche la case.
- Nombres différents acceptés : les nouvelles pages en plus sont ajoutées à la suite, les anciennes en trop
  sont supprimées ; la boîte le dit avant, avec un aperçu avant / après des trois premières.
- Rien de l'ancienne page ne reste dans le document, ni dans son contenu ni dans les textes de remplacement
  d'un document balisé (arbre de structure).
- Annulable. Refusé pour un document chiffré, un fichier source à mot de passe, ou dont l'auteur l'interdit.
- Limites : les liens et les champs de la page source ne sont pas repris ; les anciens liens, champs et
  commentaires gardent leur position même si la nouvelle page a une autre taille ; dans un document balisé, la
  nouvelle page n'a pas de balises.

Vérifié : 3 tests du moteur (document balisé à rotation et rognage hérités, nombres différents, rendu identique
à la page source pour 5 fichiers du corpus). Nouvelle partie du scénario (29e). Rendu regardé. La sélection
d'une seule page s'écrit maintenant au singulier. Non essayé : choisir le fichier par la fenêtre de Windows
(non pilotable), la vraie souris.

## Version 0.14.0 — préparation (2026-12-24)

Branche `release-0.14.0` : version, notes, site (fr, en). Contenu : le remplacement de pages. CI de main verte
avant la construction.

Vérifié sur les setups construits : signature de mise à jour valide, latest.json correct, aucun nom dans
l'exécutable, mise à niveau 0.13.0 → 0.14.0 (données et lecteur par défaut inchangés), scénario complet trois
fois sur la version installée et une fois sur le programme du setup hors ligne. La 0.13.0 officielle est remise
en place ensuite.

Scénario corrigé : le premier essai sur la version installée a échoué une fois sur trois, sur le même geste que
pour la 0.12.0 (dessin cliqué mais non sélectionné). L'étape, isolée et répétée (`check.py --e2e --stage
annotations --runs 24`), a échoué 3 fois sur 24, avec le même constat : la couche de texte, absente pendant le
dessin, n'était pas encore revenue, et le clic simulé, qui lui est destiné, ne partait pas ; le même clic un
peu plus tard réussit. Le scénario attend maintenant cette couche : 24 réussites sur 24. L'application n'est
pas en cause (un vrai clic tombe sur la page). L'explication notée pour la 0.12.0 était donc incomplète. Les deux
setups ont été reconstruits après cette correction et tous les contrôles refaits dessus.

## Version 0.14.0 — publiée (2026-12-24)

Release v0.14.0 publiée (setup, signature, setup hors ligne, latest.json ; empreintes en ligne identiques
aux fichiers construits) ; le flux de mise à jour sert la 0.14.0, y compris par l'ancienne adresse qui
redirige. Branche fusionnée dans main, site à jour (fr, en). Vraie mise à jour vérifiée dans la copie
privée du paquet MSIX : la 0.13.0 officielle, avec un dossier de données neuf, propose la 0.14.0, l'installe
et relance l'application (moteur séparé lancé).

## Phase 2 — filigrane en image, fond de page, calques masqués (2026-12-24)

Branche `phase2-filigrane`. Complète deux fonctions qui n'étaient faites qu'en partie.

Filigrane et fond (`stamps.rs`) :

- Filigrane en texte ou en image (taille en part de la page, opacité, orientation), devant ou derrière le
  contenu ; fond de page en couleur ou en image, qui couvre la page sans se déformer.
- PDFium n'écrit qu'à la suite du contenu et recopie l'image pour chaque page : ces éléments sont écrits
  directement dans le fichier, dans des flux à part. L'image n'y est qu'une fois ; le contenu d'origine n'est
  pas touché, et « Tout retirer » rend les pages d'origine au pixel près.
- Le chemin et le nom du fichier image ne sont jamais écrits dans le document. Pour changer un réglage plus
  tard, l'image est reprise du document.
- Un filigrane ou un fond n'apparaît plus parmi les images modifiables de la page.
- Limites : refusé sur un document chiffré (le filigrane en texte devant la page, lui, reste possible) ; sur
  une page numérisée, l'image de la page cache ce qui est derrière (la boîte le dit).

Calques masqués (`layers.rs`), dans « Nettoyer le document », coché d'office :

- Retire ce qui dépend d'un calque éteint à l'ouverture : textes, tracés, images, groupes, annotations et
  champs, même quand le calque est éteint par une combinaison de calques. Les calques visibles restent.
- Le texte qui suit un texte retiré ne bouge pas ; les images que plus rien ne dessine quittent le fichier,
  même si des ressources partagées les nomment encore.
- L'état d'un calque est celui de l'écran : un calque réservé à l'impression, donc éteint à l'écran, part aussi.
- PDFium montre à tort les annotations et les champs d'un calque masqué, que le format demande de cacher. Ils
  sont retirés avec lui : l'affichage dans PDFReader change donc à cet endroit.

Vérifié : 4 tests du moteur de plus (rendu comparé au pixel, contenu du fichier relu, page pivotée, état
graphique laissé ouvert) ; scénario complété dans les deux parties existantes, et étape à répéter
(`check.py --e2e --stage filigrane`). Rendu regardé. Non essayé : choisir l'image par la fenêtre de Windows
(non pilotable), un vrai plan à calques venu d'un logiciel de dessin.

## Version 0.15.0 — préparation (2026-12-24)

Branche `release-0.15.0` : version, notes, site (fr, en). Contenu : filigrane en image, fond de page, calques
masqués. Setups construits pendant la CI de main, terminée verte ensuite sur le même code.

Vérifié sur les setups construits : signature de mise à jour valide, latest.json correct, aucun nom dans
l'exécutable, mise à niveau 0.14.0 → 0.15.0 (données et lecteur par défaut inchangés), scénario complet trois
fois sur la version installée et une fois sur le programme du setup hors ligne. La 0.14.0 officielle est remise
en place ensuite.

Publiée le 2026-12-24 (Release v0.15.0) : quatre fichiers identiques en ligne, flux de mise à jour correct, y
compris à l'ancienne adresse, site à jour en français et en anglais. Vraie mise à jour 0.14.0 → 0.15.0 faite
depuis l'application : installée, puis relancée.

## Phase 2 — ordre de lecture des PDF balisés (2026-12-24)

Branche `phase2-lecture`, créée à partir de `release-0.15.0` (préparée, pas encore publiée).

Avant, un lecteur d'écran recevait un cadre par mot, dans l'ordre d'écriture du fichier : ni phrases, ni titres,
ni tableaux. Maintenant :

- `structure.rs` lit l'arbre de balises de la page par PDFium et le relie au texte par les numéros de contenu
  marqué : titres et niveaux, paragraphes, listes imbriquées, tableaux (titres de ligne et de colonne, cases
  fusionnées), description des images, langue. Les mots coupés en fin de ligne sont recollés.
- `ReadingLayer.tsx` pose dans la page un texte invisible fait de phrases entières, à la bonne place. La couche
  de mots ne sert plus qu'à la souris et à la sélection ; elle est cachée aux lecteurs d'écran. Sans balises,
  la page est lue ligne par ligne.
- Le décor (en-têtes, pieds de page et filigranes déclarés comme tels, ou ajoutés par PDFReader) n'est pas lu
  dans une page balisée. Un texte sans balise est lu avant ou après le reste, jamais perdu. Si plus de la
  moitié du texte est sans balise, les balises sont ignorées.
- La lecture à voix haute suit le même ordre, lit les descriptions d'images et change de voix selon la langue,
  seulement avec une voix installée sur l'ordinateur.

Corrigé en route : les rectangles d'une sélection sur deux pages comprenaient aussi ceux des images et cadres
traversés, dont une page entière. Surligner ou marquer à caviarder un tel passage partait de ces rectangles. Ils
viennent maintenant des seuls mots sélectionnés.

Limites : les liens et les champs restent lus après le texte de la page ; en suivant la souris, un lecteur
d'écran n'annonce plus le mot sous le pointeur ; le texte d'un formulaire XObject dont les numéros se confondent
avec ceux de la page est lu à la fin. Word 16, dans l'export essayé, n'écrit pas de balises de tableau : ses cases
sont lues comme des paragraphes.

Vérifié : 6 tests du moteur (PDF imprimé par Edge, PDF écrits à la main, corpus sans balises) ; fichiers de
LibreOffice et de Word lus à part ; nouvelle partie du scénario (`--stage lecture`) ; arbre d'accessibilité de
Windows relevé dans l'application. Non essayé : un vrai lecteur d'écran (NVDA, Narrateur) et l'écoute des voix.

## Version 0.16.0 — préparation (2026-12-24)

Branche `release-0.16.0` : version, notes, site (fr, en). Contenu : ordre de lecture des PDF balisés, correction
de la sélection sur deux pages. Setups construits pendant la CI de main, terminée verte ensuite sur le même code.

Vérifié sur les setups construits : signature de mise à jour valide, latest.json correct, aucun nom dans
l'exécutable, mise à niveau 0.15.0 → 0.16.0 (données et lecteur par défaut inchangés), scénario complet trois
fois sur la version installée et une fois sur le programme du setup hors ligne. La 0.15.0 officielle est remise
en place ensuite.

Publiée le 2026-12-24 (Release v0.16.0) : quatre fichiers identiques en ligne, flux de mise à jour correct, y
compris à l'ancienne adresse, site à jour en français et en anglais. Vraie mise à jour 0.15.0 → 0.16.0 faite
depuis l'application : installée, puis relancée.

## Phase 2 — modification du texte par paragraphe (2026-12-24)

Branche `phase2-paragraphes`, créée à partir de `main` (0.16.0 publiée).

Avant, « Modifier le texte » ne changeait qu'une ligne à la fois : un texte plus long débordait. Maintenant, un clic
prend tout le paragraphe, qui est remis en page dans sa colonne. « Une seule ligne » garde l'ancien comportement.

- `paragraph.rs` retrouve les paragraphes (écart entre les lignes, marges, place laissée au bout de chaque ligne),
  leur alignement, leur retrait et la largeur de leur colonne. Listes, notes de bas de page, cases de tableau et
  lignes à points de conduite restent séparées.
- Chaque lettre gardée reste celle du fichier. Un mot gras le reste ; une lettre collée à un mot en prend le style ;
  un mot ajouté entre deux styles prend le plus courant du paragraphe. Les lignes non touchées gardent leurs octets.
  Un mot coupé en fin de ligne est réuni si sa ligne change.
- `embed.rs` : si la police du fichier n'a pas une lettre, elle est prise dans la même police installée sur
  l'ordinateur (si sa licence permet de l'intégrer et si ses largeurs correspondent), réduite aux lettres utiles.
  Sinon, une police proche, avec un message.
- La zone de saisie a la largeur, l'interligne et l'alignement du paragraphe. Maj+Entrée va à la ligne.
- Le texte est relu après écriture : s'il n'est pas celui voulu, rien n'est modifié.
- Si le paragraphe allongé touche ce qui le suit, un message le dit. S'il dépasse le bas de la page, la modification
  est refusée et le texte saisi est rendu.

Corrigé en route, grâce au scénario : des mots ajoutés juste après un passage en gras devenaient gras.

Limites : ce qui suit le paragraphe n'est pas poussé vers le bas ; les soulignements et les liens ne suivent pas les
mots déplacés ; pas de nouvelle coupure de mots ; texte pivoté, arabe et hébreu ligne par ligne ; documents
protégés ou de plus de 128 Mo ligne par ligne.

Vérifié : 5 tests du moteur (page écrite à la main, justification, repères et matrices, lettres manquantes) ; corpus
(valider sans changer ne modifie aucun pixel, un mot enlevé ne change rien hors du cadre) ; 24 vrais PDF à part
(Word, LibreOffice, Edge, documents livrés avec Acrobat) : 638 modifications, rien ne bouge hors du paragraphe, un seul
refus, faute de place en bas de page ; nouvelle partie du scénario (`--stage paragraphe`).
Vérification complète verte : 121 tests, scénario de 31 parties trois fois.

## Phase 2 — export vers Word (2026-12-24)

Branche `phase2-word`, créée à partir de `main` (paragraphes fusionnés).

Un bouton « Exporter vers Word » écrit un .docx modifiable, sans connexion et sans avoir besoin de Word.

- `word.rs` lit la page (textes, traits, aplats, images) et en tire une structure : colonnes, paragraphes (ceux de
  `paragraph.rs`), titres, listes, tableaux tracés ou seulement alignés, en-têtes et pieds de page répétés. Un titre
  déclaré dans les balises du PDF garde son niveau.
- `docx.rs` écrit le fichier : styles, numérotation, sections, tableaux, images. Les interlignes et les largeurs sont
  calculés comme Word les calcule, pour que les lignes et les pages tombent au même endroit.
- `embed.rs` choisit la police installée la plus proche (mêmes largeurs, graisse, capitales dessinées).
- L'export porte sur une copie du document : les champs remplis deviennent du texte, les calques masqués sont retirés.
  Les pages sont lues une à une ; « Arrêter » n'écrit rien. Un fichier déjà ouvert dans Word est signalé tout de suite.
- « Ouvrir » ne lance que les fichiers que l'application vient d'écrire.

Corrigé en route, grâce aux essais : contenu des calques masqués exporté, arabe et hébreu écrits à l'envers, indices
et exposants mis sur leur propre ligne, cases dessinées une à une prises pour des colonnes. Le regroupement des lignes
et des indices profite aussi à « Modifier le texte ».

Limites : police absente de l'ordinateur remplacée par une proche (quelques lignes peuvent alors se décaler) ; texte
penché et schémas repris en image ; commentaires laissés de côté ; page numérisée en image tant que son texte n'est
pas reconnu ; fichiers de 512 Mo au plus. Les tableaux et colonnes sont devinés : une mise en page inhabituelle peut
demander des retouches.

Vérifié : fichiers ouverts dans Word 16, réenregistrés en PDF puis comparés aux originaux. Cinq documents livrés avec
Acrobat (8 pages chacun) : mêmes nombres de pages, 93 à 100 % des mots sur la bonne page, 70 à 98 % à moins de 4 mm
de leur place. Une vingtaine d'autres fichiers (Edge, LibreOffice, Word, formulaires, pages tournées, chinois,
japonais, arabe, hébreu) : mêmes nombres de pages. 1 000 pages en 16 s, en version non optimisée. 10 tests du moteur
et une nouvelle partie du scénario (`--stage word`).
Vérification complète verte : 131 tests, scénario de 32 parties trois fois.

## Version 0.17.0 — préparation (2026-12-24)

Branche `release-0.17.0` : version, notes, site (fr, en). Contenu : export vers Word, modification du texte par
paragraphe. À fusionner dans `main` seulement après la publication de la Release (le site cite les nouveautés).

Vérifié sur les setups construits : signature de mise à jour valide, latest.json correct, aucun nom dans
l'exécutable, mise à niveau 0.16.0 → 0.17.0 (données et lecteur par défaut inchangés), scénario complet trois
fois sur la version installée et une fois sur le programme du setup hors ligne. La 0.16.0 officielle est remise
en place ensuite.

Publiée le 2026-12-24 (Release v0.17.0) : quatre fichiers identiques en ligne, flux de mise à jour correct, y
compris à l'ancienne adresse, site à jour en français et en anglais. Vraie mise à jour 0.16.0 → 0.17.0 faite
depuis l'application : installée, puis relancée.

## Phase 2 — rogner les pages (2026-12-24)

Branche `phase2-rogner`, créée à partir de `main` (export vers Word fusionné ; 0.17.0 préparée, pas publiée).

- `crop.rs` règle la partie visible (/CropBox) des pages choisies, avec des marges données telles qu'on les voit,
  pages tournées ou dimensions héritées comprises. Rien n'est supprimé : « Rétablir les pages entières » revient à la
  page d'origine, même après enregistrement.
- La boîte « Rogner les pages » montre un cadre à tirer sur l'aperçu et quatre marges en centimètres. « Retirer les
  marges blanches » cherche le blanc commun à toutes les pages choisies et garde 3 mm d'air.

Corrigé en route :

- Page déjà rognée, par PDFReader ou un autre logiciel : le texte masqué restait sélectionnable, trouvable, lu à voix
  haute et exporté (texte, Word). Il ne l'est plus. « Rechercher et marquer » du caviardage le trouve toujours, le dit,
  et le supprime : il est encore dans le fichier.
- « Exporter en texte » perdait des mots sur les pages tournées (pdfium-render ne lit que dans la page non pivotée).
  Le trait d'union d'un mot coupé en fin de ligne est aussi gardé.
- Suppr dans une boîte ouverte depuis « Organiser les pages » ne peut plus atteindre les pages choisies derrière.
- Sur une page rognée, liens, champs et marques hors du cadre se posaient sur la page voisine : écartés.

Limites : un même jeu de marges pour toutes les pages choisies ; le contenu masqué reste dans le fichier (la boîte le
dit et renvoie vers Caviarder).

Vérifié : 6 tests du moteur, une nouvelle partie du scénario (`--stage rogner`), captures de la boîte.
Vérification complète verte : 137 tests, scénario de 33 parties trois fois.

## Phase 2 — propriétés et numéros de page (2026-12-24)

Branche `phase2-proprietes`, créée à partir de `phase2-rogner` (pas encore fusionnée).

- « Propriétés du document » (Ctrl+D) : titre, auteur, sujet et mots-clés se modifient (`metadata.rs`). Ils sont écrits
  dans /Info et, quand le document en a, dans les métadonnées XMP, sans toucher au reste (marque PDF/A, historique).
- « Organiser les pages » → « Numéroter les pages » (`labels.rs`) : i, ii, iii pour les pages de garde puis 1, 2, 3,
  lettres, préfixe, premier numéro, retour à 1, 2, 3… Rien n'est imprimé sur les pages.
- Les documents déjà numérotés ainsi affichent enfin leurs numéros dans la barre d'outils, les vignettes et
  « Organiser les pages ». Taper « iii » ou « A-2 » va à cette page ; un nombre qui n'est pas un numéro reste un rang.
- Pages supprimées, déplacées ou insérées : chaque suite garde ses pages et se renumérote à la file.

Corrigé en route : le bouton « Annuler » d'une notification restée affichée annulait la dernière modification, même
si elle n'était pas la sienne. Il le dit maintenant au lieu d'annuler autre chose.

Limites : les plages de pages (imprimer, extraire, rogner…) se donnent toujours en rangs, rappelés entre parenthèses ;
document protégé par un mot de passe : retirer d'abord la protection.

Vérifié : 7 tests du moteur, une nouvelle partie du scénario (`--stage numeros`), captures des boîtes, fichier relu
par pypdf et pikepdf. Vérification complète verte : 144 tests, scénario de 34 parties trois fois.

## Phase 2 — livret, plusieurs pages par feuille, affiche (2026-12-24)

Branche `phase2-livret`, créée à partir de `main` (rognage, propriétés et numéros de page fusionnés).

- Boîte Imprimer → « Disposition » : une page par feuille (inchangé), plusieurs pages par feuille, livret à plier,
  affiche à assembler. L'aperçu montre chaque face, ou l'affiche entière avec les bords des feuilles, et le nombre de
  feuilles de papier. La disposition n'est pas mémorisée : une impression ordinaire reste ordinaire.
- `printLayout.ts` décide de l'ordre des pages et du sens de la feuille ; `print_win.rs` imprime face par face, avec
  des marges égales de chaque côté pour que le pli d'un livret tombe au milieu.
- Livret : recto verso sur le bord court si l'imprimante sait le faire, sinon « Rectos seulement » puis « Versos
  seulement ». Affiche : feuilles qui se recouvrent d'un centimètre, avec repères de collage.

Corrigé en route : « Recto seulement » et « Non disponible » restaient en français dans l'interface anglaise.

Limites : dans une même feuille, une page en paysage au milieu de pages en portrait n'est pas tournée. Rien n'a été
imprimé sur du papier : le recto verso d'un livret reste à essayer sur une vraie imprimante.

Vérifié : impressions réelles vers « Microsoft Print to PDF » relues au pixel (ordre des cases, cases blanches, qualité
réduite, affiche), une nouvelle partie du scénario (`--stage impression`), captures de la boîte et du livret imprimé.
Vérification complète verte : 145 tests, scénario de 35 parties trois fois.

## Version 0.18.0 — préparation (2026-12-24)

Branche `release-0.18.0` : version, notes, site (fr, en). Contenu : rogner les pages, propriétés modifiables, numéros
de page, impression à plusieurs pages par feuille, en livret et en affiche. À fusionner dans `main` seulement après la
publication de la Release (le site cite les nouveautés).

Vérifié sur les setups construits : signature de mise à jour valide, latest.json correct, aucun nom dans
l'exécutable, mise à niveau 0.17.0 → 0.18.0 (données et lecteur par défaut inchangés), scénario complet trois
fois sur la version installée et une fois sur le programme du setup hors ligne. La 0.17.0 officielle est remise
en place ensuite.

Publiée le 2026-12-24 (Release v0.18.0) : quatre fichiers identiques en ligne, flux de mise à jour correct, y
compris à l'ancienne adresse, site à jour en français et en anglais. Vraie mise à jour 0.17.0 → 0.18.0 faite
depuis l'application : installée, puis relancée.

## Phase 2 — tampons personnalisés (2026-12-24)

Branche locale `phase2-tampons`. Barre de l'outil Tampon : « Créer un tampon… », « Modifier… », « Supprimer »
(annulable depuis la notification) ; les tampons de l'utilisateur passent avant les neuf prédéfinis.

- **Contenu** : un texte ou une image, jusqu'à cinq lignes plus petites dessous, cinq encres, taille (points, ou
  largeur en centimètres), cadre facultatif, aperçu aux proportions réelles.
- **Champs** `{nom}`, `{date}`, `{heure}`, `{fichier}` (et `{name}`, `{time}`, `{file}`) : remplis par l'interface au
  moment de la pose, dans la langue de l'interface ; le moteur ne reçoit que le texte final.
- **Moteur** : `fill::draw_stamp` dessine les tampons prédéfinis et personnalisés. Le tampon est ramené dans la page
  s'il en dépassait, et une police TrueType est intégrée si le texte sort de Windows-1252 (grec, cyrillique…) ;
  les tampons prédéfinis en profitent (nom de l'auteur).
- **Stockage** : table `custom_stamps` (migration 0002, base en version 2), 100 tampons au plus. Ils ne sont pas dans
  l'export des préférences, comme les signatures.
- **Limites** : un tampon posé ne change plus d'aspect (le supprimer et le reposer) ; une police intégrée ajoute
  environ 0,5 à 1 Mo au fichier, seulement pour ces alphabets.

Tests : `fill::custom_stamps` (tailles, proportions du logo, page tournée, coin de page, alphabets, relecture),
`db::tests::upgrade_keeps_data` (base 0.18.0 mise à niveau) ; scénario `--stage tampons`.
Vérification complète verte : 147 tests, scénario de 36 parties trois fois ; captures de la boîte et de la barre relues.

## Phase 2 — créer un PDF : pages blanches et presse-papiers (2026-12-25)

Branche locale `phase2-creer`. Sur l'accueil, le bouton « PDF depuis des images… » devient le menu « Créer un PDF » :
pages blanches, presse-papiers (aussi Ctrl+V), images.

- **Pages blanches** : cinq formats, deux orientations, 1 à 500 pages.
- **Texte copié** : montré dans la boîte, où il se corrige. `create::text_pdf` le met en pages lui-même (coupure entre
  les mots, mots trop longs coupés, coupure entre idéogrammes, tabulations tous les demi-pouces, saut de page gardé) et
  écrit le fichier avec lopdf. Polices de Windows réduites aux lettres employées (`embed`) ; un caractère absent de la
  police choisie est cherché dans une vingtaine d'autres, sinon remplacé par « ? » et annoncé.
- **Image copiée** : le format « PNG » d'abord (transparence), sinon l'image de Windows. L'interface n'en reçoit qu'un
  aperçu ; l'original reste dans l'application et est oublié à la fermeture de la boîte.
- **Fichiers copiés** dans l'Explorateur : PDF et images passent à « Combiner des fichiers ».
- **Vie privée** : le presse-papiers n'est lu qu'à la demande.
- **Limites** : texte sans mise en forme ; arabe, hébreu et hindi mal disposés (la boîte prévient) ; 1 million de
  caractères au plus. Page web : pas faite.

Tests : `create.rs`. Celui du presse-papiers lit le vrai presse-papiers de Windows, dans une station de fenêtres à part
(second programme) : celui de l'utilisateur n'est jamais touché. Scénario : `--stage creer`, contenu fourni par
`e2e_clipboard`.
Vérification complète verte : 153 tests, scénario de 37 parties trois fois ; captures du menu, des boîtes et de la page de
texte relues.

## Phase 2 — rechercher dans tous les PDF d'un dossier (2026-12-25)

Branche locale `phase2-dossier`. Un onglet « Rechercher dans un dossier » : bouton de l'accueil, Ctrl+Maj+F hors d'un
document, ou « Chercher dans tout le dossier… » dans la recherche avancée d'un document (dossier et mot repris).

- **Résultats** par fichier, avec l'extrait et la page, affichés au fur et à mesure. Un clic ouvre le document au mot
  choisi, surligné ; F3 passe aux suivants. L'onglet garde ses résultats.
- **Options** : sous-dossiers, casse, mots entiers. Le dernier dossier est retenu sur ce poste (absent de l'export des
  préférences).
- **Processus à part** (`folder.rs`) : quatre au plus, priorité réduite, 2 Go chacun au plus, arrêtés à la fin. Un fichier
  qui fait tomber le sien est noté « illisible » ; les documents ouverts n'y perdent rien.
- **Rien n'est passé sous silence** : fichiers protégés, numérisés sans texte ou abîmés sont listés ; ceux qui sont restés
  dans OneDrive sont comptés, pas téléchargés ; dossiers refusés par Windows signalés.
- **Limites** : texte des pages seulement ; 200 résultats par fichier, 5 000 en tout, 5 000 fichiers ; un fichier modifié
  dans l'application est lu tel qu'il est enregistré.
- Au passage : la barre Ctrl+F n'affiche plus « Aucun résultat » avant d'avoir cherché.

Tests : `folder::tests` (liste, ordre, sous-dossiers), `engine_host_finds_in_closed_files` (lots, plafond, erreurs) ;
scénario `--stage dossier`, avec un fichier qui arrête volontairement son processus.
Vérification complète verte : 155 tests, scénario de 38 parties trois fois ; captures de l'onglet et de l'ouverture au
résultat relues.

**Scénario instable, expliqué** : un passage avait échoué dans « rogner », « numéros », « tampons » et « créer ». Cause
reproduite : si une autre fenêtre prend le focus pendant le scénario, le navigateur n'envoie plus l'événement de sortie
d'un champ, et sa valeur n'est pas validée. Le scénario l'envoie désormais lui-même (`leave`) et note dans le rapport
l'état du focus. Revérifié sans focus : rogner, numéros, créer ; « tampons » ne l'a pas été.

## Version 0.19.0 — préparation (2026-12-25)

Branche `release-0.19.0` : version, notes, site (fr, en). Contenu : recherche dans tous les PDF d'un dossier, création
d'un PDF (pages blanches, presse-papiers), tampons personnalisés. À fusionner dans `main` seulement après la
publication de la Release (le site cite les nouveautés).

Vérifié sur les setups construits : signature de mise à jour valide, latest.json correct, aucun nom dans
l'exécutable, mise à niveau 0.18.0 → 0.19.0 (données et lecteur par défaut inchangés), scénario complet trois
fois sur la version installée et une fois sur le programme du setup hors ligne. La 0.18.0 officielle est remise
en place ensuite.

Publiée le 2026-12-25 (Release v0.19.0) : quatre fichiers identiques en ligne, flux de mise à jour correct, y
compris à l'ancienne adresse, site à jour en français et en anglais. Vraie mise à jour 0.18.0 → 0.19.0 faite depuis
l'application : installée, puis relancée.

## Phase 2 — exporter vers Excel (2026-12-25)

Branche locale `phase2-excel`. Bouton « Exporter vers Excel » (barre d'outils, et pages choisies dans « Organiser les
pages »). La lecture des pages est celle de l'export vers Word ; `xlsx.rs` écrit le classeur, sans Excel ni bibliothèque.

- **Feuilles** : une par tableau (par défaut), une par page, ou une seule. Sans tableau trouvé, une par page, et un message.
- **Tableaux** : cases réunies, bordures, fonds, polices, largeurs. Un tableau coupé par un saut de page n'en fait qu'un,
  sans ses titres répétés. Sans filets entre les rangées, une colonne de nombres dit où chacune commence.
- **Nombres et dates** : vraies valeurs, avec un format qui les montre comme dans le PDF (`1 249,00 €`, `(6) %`). Virgule ou
  point décimal déduit du document, ou choisi. Dans le doute, le texte reste : `00087`, téléphone, date ambiguë.
  Un texte qui commence par `=` n'est jamais une formule.
- **Pages sans texte** : aucun fichier écrit, « Reconnaître le texte » proposé.
- **Limites** : images et formules non reprises ; un graphique peut être pris pour un tableau ; un libellé sur plusieurs
  lignes, dans un tableau sans filets, peut donner plusieurs rangées.

Les étapes, la fenêtre et les noms de l'export vers Word servent maintenant aux deux (`OfficeStep`,
`ExportOfficeDialog`). PDF d'essai : `tests/data/tableaux.pdf`.

Tests : `xlsx::tests` (nombres, dates, habitudes du document, rangées), `tests/xlsx.rs` (classeur relu case par case) ;
scénario `--stage excel`. Une quinzaine de classeurs, dont ceux de rapports à tableaux complexes, ouverts dans Excel 16
sans réparation ni « #### », et relus avec openpyxl.
Vérification complète verte au troisième passage (une remarque de style, puis le défaut ci-dessous) : 166 tests, scénario de
39 parties trois fois ; captures de la fenêtre et des messages relues.

**Défaut d'impression vu une fois, non expliqué** : pendant un contrôle complet, une page verte est sortie noire dans
« Microsoft Print to PDF », en impression « en image » (celle des documents dont l'auteur interdit la haute qualité). Le
test repassé une quarantaine de fois, puis 210 impressions ciblées sous charge, ne l'ont pas reproduit. Précautions
prises : l'image n'est libérée qu'une fois lue par Windows, et un refus de l'imprimante est signalé au lieu d'être
ignoré. Le test dit maintenant de quel mode il s'agit.

## Phase 2 — exporter vers PowerPoint (2026-12-25)

Branche locale `phase2-powerpoint`. Bouton « Exporter vers PowerPoint » (barre d'outils, et pages choisies dans « Organiser
les pages »). La lecture des pages est celle de l'export vers Word ; `pptx.rs` écrit la présentation, sans PowerPoint ni
bibliothèque.

- **Une diapositive par page**, au format de la plupart des pages ; les autres y sont réduites et centrées.
- **Textes** : zones de texte modifiables, chaque ligne à sa place ; vrai titre, vraies puces et numéros, numéro de page
  qui suit l'ordre des diapositives, liens (sites et pages exportées), textes inclinés.
- **Tableaux** : vrais tableaux, avec cases réunies, bordures, fonds, et nombres alignés à droite.
- **Dessins** : formes modifiables, groupées ; ce que PowerPoint ne sait pas dessiner (motifs, découpes, fondus) devient
  une image. Fond de page repris comme fond de diapositive. Un graphique reste un dessin, avec ses étiquettes en texte.
- **Pages numérisées** : gardées en image, « Reconnaître le texte » proposé.
- **Pages très chargées** (plan, carte) : une image, et l'export reste rapide.
- **Limites** : commentaires et animations non repris ; un graphique n'est pas relié à des données ; une police absente de
  l'ordinateur est remplacée par une proche ; PowerPoint souligne tous les liens.

Mesuré dans PowerPoint 16 : une ligne simple vaut 1,2 fois la taille du texte quelle que soit la police (voir `drop`).

Corrigé au passage, aussi pour Word et Excel :
- des mots se collaient quand leur espace était écrite à part (« regulationsthat ») ;
- un paragraphe était coupé en deux quand sa police était jointe deux fois au fichier (PDF faits par PowerPoint) ;
- le quadrillage d'un graphique n'est plus pris pour un tableau ;
- un « - » seul dans une case disparaissait.

Tests : `tests/pptx.rs` (titres, puces, tableau, graphique, formes, formats de page ; chaque fichier est vérifié : XML,
liens internes, numéros d'objets). Une trentaine de présentations ouvertes dans PowerPoint 16 sans erreur, et une
quarantaine de diapositives comparées à l'œil à leur page. Scénario `--stage powerpoint`.
Texte exporté vers Word comparé à celui de la version précédente sur 24 PDF : seules différences, ces corrections.
Vérification complète verte : 173 tests, scénario de 40 parties trois fois ; captures de la fenêtre et des messages relues.

**Plantage trouvé par le test d'une page très dense, corrigé avant toute publication** : deux tris « à peu près à la même
hauteur » se contredisaient, ce que Rust refuse par un arrêt. Ils passent maintenant par `by_rows`.

## Version 0.20.0 — préparation (2026-12-25)

Branche `release-0.20.0` : version, notes, site (fr, en). Contenu : export vers Excel, export vers PowerPoint,
améliorations de l'export vers Word. À fusionner dans `main` seulement après la publication de la Release (le site
cite les nouveautés).

Vérifié sur les setups construits : signature de mise à jour valide, latest.json correct, aucun nom dans
l'exécutable, mise à niveau 0.19.0 → 0.20.0 (données et lecteur par défaut inchangés), scénario complet trois
fois sur la version installée et une fois sur le programme du setup hors ligne. La 0.19.0 officielle est remise
en place ensuite.

Publiée le 2026-12-25 (Release v0.20.0) : quatre fichiers identiques en ligne, flux de mise à jour correct, y
compris à l'ancienne adresse, site à jour en français et en anglais. Vraie mise à jour 0.19.0 → 0.20.0 faite depuis
l'application : installée, puis relancée.

## Phase 2 — redresser et nettoyer un scan (2026-12-25)

Boîte « Redresser et nettoyer un scan », ouverte par la barre d'outils ou par le bandeau « numérisé ». `paper.rs`
travaille sur les seuls pixels (inclinaison, papier, taches) ; `scans.rs` fait le lien avec le PDF.

- **Redresser** : inclinaison lue sur le bord des lettres (à défaut, sur les longs traits), mesurée à quelques millièmes
  de degré près. L'image est redessinée droite : une image tournée par le lecteur s'affiche floue. Le texte de l'OCR et
  les commentaires suivent ; le filigrane de PDFReader ne bouge pas.
- **Remettre debout** : l'OCR de Windows lit la page dans les deux sens possibles ; réponse indécise, page laissée.
- **Blanchir** : couleur du papier relevée par carreaux, ombres comprises, et prolongée sous l'encre. Photos, cases de
  couleur et surlignages gardés ; une photo pleine page ou une couverture foncée n'est pas touchée.
- **Nettoyer** : points isolés et bandes noires des bords ; points de suite, trames et bandeaux à texte blanc gardés.
- **Toutes les façons de ranger un scan** : une image, des bandes, un pochoir sur un fond, une image tournée, une palette.
  Noir et blanc réécrit sans perte (groupe 4, bibliothèque `fax`, déjà présente par `tiff`), le reste en JPEG.
- Les pages sont étudiées une à une, puis écrites d'un coup : un échec ne change rien. Annulable en une fois.
- **Limites** : page courbe (livre épais) non dépliée ; image de plus de 75 millions de pixels tournée sans être
  redessinée ; document protégé par mot de passe refusé ; une poussière collée au texte reste.

Corrigé au passage, **aussi pour le caviardage** : la purge gardait une ancienne image dans le fichier quand un réglage
graphique de la page portait le même nom qu'elle. Les noms sont maintenant rangés par genre (`Used`), et le test
`redactleak` couvre ce cas.

Trouvé par les essais : PDFium oublie la couleur d'une image à palette ou d'un pochoir quand on lui demande ses pixels
(l'encre bleue devenait noire) ; ces pages passent par le rendu.

Tests : `tests/scans.rs` (angles, vieux scan, sortes d'images, couleurs, texte et commentaires qui suivent, pages
couchées, pages laissées telles quelles, second passage sans effet) ; une trentaine de pages fabriquées comparées à
l'œil, avant et après. Ces pages sont des simulations : pas encore d'essai sur la sortie d'un vrai scanner.
Scénario `--stage scan`.
Vérification complète verte : 181 tests, scénario de 41 parties trois fois ; captures de la fenêtre et des messages relues.
L'attente du test d'impression passe de 15 à 45 s au plus : « Microsoft Print to PDF » avait dépassé la limite une fois,
ordinateur très occupé (trois passages seuls réussis).

## Phase 2 — panneau Calques (2026-12-25)

PDFium dessine les calques comme le document le demande, sans réglage possible. Les choix de l'utilisateur sont donc écrits
(lopdf) dans une copie en mémoire qui ne sert qu'à dessiner (`layerview.rs`) ; le document ouvert ne change pas, un
enregistrement garde l'affichage voulu par l'auteur et les signatures. Les choix restent à l'écran après l'enregistrement.

- La copie est refaite après chaque modification, seulement si le panneau a servi. Tant que rien n'est modifié elle part du
  fichier lui-même : 0,3 s pour 117 Mo en 40 000 objets, contre 2,4 s de plus par une copie de PDFium (cas d'un document modifié).
- Vaut pour les vues, l'impression et les exports image, Word, Excel, PowerPoint. Un calque réservé à l'impression s'imprime
  toujours, sauf si l'utilisateur y a touché.
- Annotations d'un calque masqué : PDFium les montre à tort ; elles sont cachées dès que les calques sont lus.
- /Configs : PDFium préfère à /D le premier réglage destiné à l'écran. « Nettoyer le document » suit maintenant la même règle
  (il aurait pu retirer un calque visible). Test sur le rendu.
- Lecture 0,7 s après l'ouverture ; si elle échoue, pas de nouvel essai (sinon un fichier qui fait tomber le moteur le ferait
  tomber sans fin). Délai de 60 s.
- Au passage : le redressement d'un scan (lot précédent) avait 30 s pour écrire tout le document, il en a 600 comme les autres.

Limites : le texte d'un calque masqué reste trouvé par la recherche et sélectionnable ; l'état d'ouverture ne se change pas.
Fichier d'essai fabriqué (`tests/data/plan.pdf`, calques dans un flux d'objets) ; pas essayé sur un vrai plan d'AutoCAD ou de
Revit, ni sur papier. Scénario `--stage calques`.
Vérification complète verte : 186 tests, scénario de 42 parties trois fois ; captures relues.

## Correction — saisie perdue après « Annuler » (2026-12-26)

Outil « Modifier le texte » : « Annuler », puis un clic aussitôt sur un autre paragraphe. La zone de saisie s'ouvrait sur
l'ancienne page et disparaissait, avec ce qui était tapé, quand la page se rafraîchissait. Trouvé en préparant la 0.21.0
(deux scénarios sur trois en échec sur la version installée) ; le défaut existait avant. Les cadres ne sont plus cliquables
tant que l'annulation est en cours (`undoing`), et l'ancienne liste est vidée avant l'affichage.
Preuve : rafraîchissement retardé exprès de 0 à 400 ms, 5 échecs sur 12 avant, aucun sur 12 après.

## Version 0.21.0 — préparation (2026-12-26)

Branche `release-0.21.0` : version, notes, site (fr, en). Contenu : redresser et nettoyer un scan, panneau Calques, fuite
rare du caviardage d'image, saisie perdue après « Annuler ». À fusionner dans `main` seulement après la publication de la
Release (le site cite les nouveautés).

Premiers installateurs écartés (deux scénarios sur trois en échec, voir ci-dessus). Vérifié sur les seconds : signature de
mise à jour valide, latest.json correct, aucun nom dans l'exécutable, mise à niveau 0.20.0 → 0.21.0 (données et lecteur par
défaut inchangés), scénario complet trois fois sur la version installée et une fois sur le programme du setup hors ligne.
La 0.20.0 officielle est remise en place ensuite.

Publiée le 2026-12-26 (Release v0.21.0) : quatre fichiers identiques en ligne, flux de mise à jour correct, y compris à
l'ancienne adresse, site à jour en français et en anglais. Vraie mise à jour 0.20.0 → 0.21.0 faite depuis l'application :
installée, puis relancée.

## Phase 2 — certifier un document (2026-12-26)

Case « Certifier le document, en tant qu'auteur » dans « Signer avec un certificat », tant que personne n'a signé. L'auteur
fixe ce que les autres peuvent encore faire : rien ; remplir et signer (par défaut) ; commenter aussi.

- `sign.rs` : /Reference avec /DocMDP dans la signature, et /Perms du catalogue. Refus « already_signed » s'il y a déjà une
  signature. Un document qui interdit tout refuse la signature suivante (règle déjà en place).
- La vérification savait déjà lire ces niveaux ; le panneau Signatures dit maintenant ce que l'auteur permet.
- **Avant d'enregistrer** un document certifié, le fichier à écrire est préparé en mémoire et contrôlé par la même
  vérification (`breaks_certification`) : l'utilisateur est prévenu, et peut enregistrer sous un autre nom ou quand même.
  Signer avec de telles modifications en attente est refusé. Vaut aussi pour les documents certifiés par d'autres logiciels.
- Au passage : après la première signature, le panneau affichait un instant « Aucune signature numérique ».

Limites : pas d'horodatage (service en ligne nécessaire) ; pas encore ouvert dans Acrobat ; avertissement absent au-delà de
512 Mo. Test `author_can_certify`, scénario `--stage certifier`.
Vérification complète verte : 187 tests, scénario de 43 parties trois fois ; captures relues.

## Phase 2 — numériser un papier (2026-12-26)

Accueil, « Créer un PDF », « Depuis un scanner… » : scanner, vitre ou chargeur (recto verso), couleurs, résolution, format ;
pages ajoutées à la suite, rangées, tournées ou retirées, puis « Créer le PDF… ».

- `scanner.rs` : `Windows.Devices.Scanners` (tous les pilotes WIA, USB ou réseau). JPEG du scanner repris tel quel, noir et
  blanc en CCITT G4, page à sa taille réelle. Pannes traduites en messages (papier coincé, chargeur vide, capot ouvert…).
- `scan.rs` (application) : la numérisation se fait hors du moteur, qui continue de servir les documents ouverts. Pages dans
  un dossier de travail, vidé à la fermeture de la boîte et au démarrage.
- Un chargeur bloqué ou arrêté garde les pages déjà prises. Quitter la boîte avec des pages demande confirmation.
- Au passage, `scans.rs` : un appel sans effet au compresseur noir et blanc, qui arrêtait les versions de développement
  selon la longueur de l'image (sans conséquence dans les versions publiées), est retiré.

Essai sur une vraie HP OfficeJet 5200 en réseau (`cargo test -p pdfreader-engine --test all real_scanner -- --ignored
--nocapture`) : vitre en couleur, gris et noir et blanc, A4, A5 et vitre entière, arrêt en route, chargeur vide. Trois défauts
que le scanner simulé ne montrait pas, corrigés :

- Windows répond « pas encore démarrée » (0x80000019) dans les premiers instants d'une numérisation : c'était pris pour une
  panne, une fois sur deux, et la page continuait derrière.
- Scanner éteint pendant la connexion : le message disait « Numérisation arrêtée » au lieu de « ne répond pas ».
- Juste après un arrêt, le scanner se dit occupé le temps de revenir : on patiente jusqu'à 20 secondes.

Limites : pas de TWAIN sans WIA ; chargeur pas encore essayé avec de vraies feuilles, recto verso non plus (cette HP ne le
fait pas). Scanner simulé pour les tests ; scénario `--stage numeriser`.
Vérification complète verte : 192 tests, scénario de 44 parties trois fois ; captures relues. Au passage, scénario « Calques » :
il cliquait parfois avant que le panneau soit à jour (échec reproduit à l’identique en forçant le cas, puis supprimé).

## Phase 2 — défilement automatique (2026-12-26)

Ctrl+Maj+H, ou menu « Affichage des pages » : le document avance seul. Petite barre : vitesse de 1 à 9, sens, pause, arrêt ;
au clavier, flèches haut et bas, chiffres, « - », espace, Échap. Tout est dans `AutoScroll.tsx`.

- Molette, lien, zoom ou saut de page : le défilement repart du nouvel endroit. Il attend tant que le bouton de la souris est
  enfoncé sur la page, ou qu'une boîte est ouverte ; il s'arrête en fin de document ou en changeant d'onglet.
- Page par page : attente en bas de page, le temps qu'il aurait fallu pour faire défiler un écran, puis page suivante.
- Écran gardé allumé pendant le défilement ; vitesse retenue. Scénario `--stage defilement`.
Vérification complète verte : 192 tests, scénario de 45 parties trois fois ; captures relues.
