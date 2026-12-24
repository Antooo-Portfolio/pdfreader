-- Tampons personnalisés. Ne quittent jamais l'appareil, sauf posés dans un document.
create table custom_stamps (
  id          text primary key,
  -- Texte, lignes de détail, couleur, taille et cadre (JSON).
  look        text not null,
  -- Image PNG en data URL ; absente pour un tampon de texte.
  image       text,
  created_at  integer not null,
  updated_at  integer not null
);
