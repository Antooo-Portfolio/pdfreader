-- Commentaires lus ou remis en « non lu ». Rien n'en va dans les documents, et rien des documents
-- n'est gardé ici : seulement une empreinte de chaque commentaire.
create table comment_reads (
  -- SHA-256 raccourci ; la clé vide porte la date depuis laquelle les nouveautés comptent.
  key         blob primary key,
  read        integer not null,
  updated_at  integer not null
) without rowid;
