import type { DocInfo } from "./engine";

export interface OpenDoc {
  info: DocInfo;
  dirty: boolean;
  /** Version par page : incrémentée après une annotation pour recharger ses tuiles. */
  pageVersions: Record<number, number>;
  /** Nombre de modifications depuis l'ouverture : la copie de récupération n'est refaite que
   *  si ce nombre a changé depuis la précédente. */
  edits: number;
}

export type Action =
  | { type: "opened"; info: DocInfo; dirty?: boolean }
  | { type: "reloaded"; info: DocInfo }
  /** Pages réorganisées (pivotées, supprimées, déplacées, insérées). */
  | { type: "restructured"; info: DocInfo }
  /** Rouvert après un redémarrage du moteur ; `dirty` : depuis une copie de récupération. */
  | { type: "restarted"; info: DocInfo; dirty: boolean }
  | { type: "closed"; id: number }
  | { type: "annotated"; id: number; page: number }
  /** Autre affichage des calques : pages à redessiner, document inchangé. */
  | { type: "redrawn"; id: number }
  | { type: "saved"; id: number; generation: number; path: string; fingerprint: string };

export function reducer(docs: OpenDoc[], a: Action): OpenDoc[] {
  switch (a.type) {
    case "opened":
      return [...docs, { info: a.info, dirty: a.dirty ?? false, pageVersions: {}, edits: a.dirty ? 1 : 0 }];
    case "reloaded":
      return docs.map((d) => (d.info.id === a.info.id ? { info: a.info, dirty: false, pageVersions: {}, edits: 0 } : d));
    case "restructured":
      return docs.map((d) => (d.info.id === a.info.id ? { ...d, info: { ...a.info, viewState: d.info.viewState }, dirty: true, edits: d.edits + 1, pageVersions: {} } : d));
    case "restarted":
      return docs.map((d) => (d.info.id === a.info.id ? { info: a.info, dirty: a.dirty, pageVersions: {}, edits: a.dirty ? d.edits : 0 } : d));
    case "closed":
      return docs.filter((d) => d.info.id !== a.id);
    case "annotated":
      return docs.map((d) =>
        d.info.id === a.id ? { ...d, dirty: true, edits: d.edits + 1, pageVersions: { ...d.pageVersions, [a.page]: (d.pageVersions[a.page] ?? 0) + 1 } } : d,
      );
    case "redrawn":
      return docs.map((d) =>
        d.info.id === a.id ? { ...d, pageVersions: Object.fromEntries(Array.from({ length: d.info.pageCount }, (_, p) => [p, (d.pageVersions[p] ?? 0) + 1])) } : d,
      );
    case "saved":
      return docs.map((d) => {
        if (d.info.id !== a.id) return d;
        const name = a.path.split(/[\\/]/).pop() ?? d.info.name;
        return { ...d, dirty: false, pageVersions: {}, info: { ...d.info, generation: a.generation, path: a.path, name, fingerprint: a.fingerprint } };
      });
  }
}
