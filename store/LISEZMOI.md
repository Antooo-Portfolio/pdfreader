# Microsoft Store : ce qui est prêt, ce qui vous revient

L'inscription, le nom, l'acceptation des conditions et l'envoi doivent venir de vous. Le reste est préparé ici.

## Ce que vous faites

1. **S'inscrire** sur <https://storedeveloper.microsoft.com> comme personne, pas comme entreprise. C'est gratuit pour une personne ;
   si un prix s'affiche, arrêtez-vous et dites-le-moi. Une pièce d'identité peut être demandée.
2. **Réserver le nom** (Applications et jeux → Nouveau produit → Application MSIX). « PDFReader » est très courant : il peut être déjà pris.
   Dans ce cas, choisissez un nom à vous, sans marque existante.
3. **Recopier trois valeurs** dans `store/identite.json`, depuis « Gestion du produit → Identité du produit » : Package/Identity/Name
   (« nom »), Package/Identity/Publisher (« editeur »), Publisher display name (« editeurAffiche »). Si le nom réservé n'est pas
   « PDFReader », changez aussi « titre ».
4. **Faire le paquet** (ou me demander de le faire) :

       python tools/release/build.py --no-bundle
       python tools/release/store.py

5. **Déposer** `target/store/PDFReader_….msix`, remplir les pages avec les textes de `store/fiche/`, puis envoyer pour examen.

## Réponses aux questions du formulaire

| Question | Réponse |
| --- | --- |
| Prix | Gratuit, sans achat intégré |
| Catégorie | Productivité |
| Politique de confidentialité | Adresse de la page `confidentialite.html` du site |
| Collecte de données personnelles | Non |
| Classification par âge | Aucun contenu sensible : répondre « non » partout (l'application ouvre des fichiers de l'utilisateur, sans échange entre personnes) |
| Fonctionnalité limitée `runFullTrust` | Texte dans `store/fiche/note-examen.md` |
| Captures d'écran | Les trois images de `store/captures/` (documents fictifs) |

## Bon à savoir

- Le Store refuse les versions qui commencent par 0 : la 0.26.0 y porte le numéro 1.26.0.0. PDFReader, lui, affiche toujours 0.26.0.
- Le Store signe le paquet lui-même : plus d'avertissement SmartScreen à l'installation.
- Dans cette version, les mises à jour viennent du Store ; PDFReader ne cherche plus les siennes et ne le propose plus.
- Les réglages et les fichiers récents de la version du site ne sont pas repris : les deux versions sont deux applications séparées.
- Le paquet n'a pas encore été installé sur un ordinateur : il faut le « mode développeur » de Windows pour l'essayer avant l'envoi.
- Tant que `store/identite.json` est vide, le paquet produit est un paquet d'essai que le Store refuserait.
