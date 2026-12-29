# PDFReader

Lecteur PDF gratuit pour Windows : lire, annoter, remplir des formulaires, signer et imprimer.
Sans compte, sans publicité ; vos documents restent sur votre ordinateur.

- **Télécharger** : [dernière version](../../releases/latest)
- [Confidentialité](site/confidentialite.html) ·
  [Contrat de licence](apps/desktop/src-tauri/legal/LICENCE.txt) ·
  [Composants tiers](apps/desktop/src-tauri/legal/THIRD-PARTY-NOTICES.txt)

## Code

Application de bureau Tauri 2 (Rust, WebView2) ; rendu et édition des PDF par PDFium.

- `apps/desktop` : l'application (pont Tauri, installeur NSIS, mises à jour signées)
- `crates/engine` : moteur PDF (lecture, annotations, formulaires, impression)
- `packages/ui`, `packages/viewer` : interface React (français et anglais)
- `tools/` : corpus de test, traductions, licences, préparation des versions
- `store/` : préparation du paquet Microsoft Store

Le code est visible mais n'est pas sous licence libre : voir le
[contrat de licence](apps/desktop/src-tauri/legal/LICENCE.txt).

---

Free PDF reader for Windows: read, annotate, fill in forms, sign and print. No account, no ads;
your documents stay on your computer. [Download the latest version](../../releases/latest)
