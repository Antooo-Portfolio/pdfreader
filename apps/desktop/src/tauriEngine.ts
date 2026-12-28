import { t } from "@pdfreader/ui";
import type { AnnotResult, EngineRestart, PagesResult, Field, PrinterInfo, RecoveryItem, SavedSignature, Attachment, Bookmark, DocInfo, DocProperties, SetFieldResult, SnippetHit, EngineClient, PageLink, PdfRect, Reading, RecentFile, SaveResult, SearchBatch, TextWord } from "@pdfreader/viewer";
import { IMAGE_EXTENSIONS, isOfficePath, OFFICE_EXTENSIONS } from "@pdfreader/viewer";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open, save } from "@tauri-apps/plugin-dialog";

const BASE = navigator.userAgent.includes("Windows") ? "http://pdfpage.localhost" : "pdfpage://localhost";
/** Identifiant de ce lancement, dans l'adresse des tuiles : les numéros de document repartent de 1
 *  à chaque lancement et les tuiles sont gardées en cache, une tuile d'une session précédente ne
 *  doit jamais être resservie (autre fichier, ou même fichier modifié autrement). */
const SESSION = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 8)}`;

/** Implémentation du moteur par les commandes Tauri (Rust + PDFium). */
export const tauriEngine: EngineClient = {
  launchFiles: () => invoke<string[]>("get_launch_files"),
  open: (path, password, identity) => invoke<DocInfo>("doc_open", { path, password: password ?? null, identity: identity ?? null }),
  textLayer: (doc, page) => invoke<TextWord[][]>("doc_text_layer", { doc, page }),
  reading: (doc, page) => invoke<Reading | null>("doc_reading", { doc, page }),
  annotations: (doc, page) => invoke<AnnotResult>("doc_annotations", { doc, page }),
  addMarkup: (doc, page, kind, rects: PdfRect[], color, opacity) => invoke<AnnotResult>("annot_add_markup", { doc, page, kind, rects, color, opacity }),
  addFile: (doc, page, x, y, path, color) => invoke<AnnotResult>("annot_add_file", { doc, page, x, y, path, color }),
  addNote: (doc, page, x, y, contents, color) => invoke<AnnotResult>("annot_add_note", { doc, page, x, y, contents, color }),
  addInk: (doc, page, strokes, color, opacity, width) => invoke<AnnotResult>("annot_add_ink", { doc, page, strokes, color, opacity, width }),
  addShape: (doc, page, kind, points, color, opacity, width, fill) => invoke<AnnotResult>("annot_add_shape", { doc, page, kind, points, color, opacity, width, fill }),
  customStamps: () => invoke("stamp_list"),
  saveCustomStamp: (stamp) => invoke<string>("stamp_save", { stamp }),
  deleteCustomStamp: (id) => invoke("stamp_delete", { id }),
  addCustomStamp: (doc, page, x, y, id, text, details) => invoke<AnnotResult>("annot_add_custom_stamp", { doc, page, x, y, id, text, details }),
  addStamp: (doc, page, x, y, preset, label, subtitle) => invoke<AnnotResult>("annot_add_stamp", { doc, page, x, y, preset, label, subtitle }),
  addReply: (doc, page, parent, contents) => invoke<AnnotResult>("annot_reply", { doc, page, parent, contents }),
  react: (doc, page, parent, reaction) => invoke<AnnotResult>("annot_react", { doc, page, parent, reaction }),
  commentsRead: (keys) => invoke("comments_read", { keys }),
  setCommentsRead: (keys, read) => invoke("comments_set_read", { keys, read }),
  setStatus: (doc, page, id, status, marked) => invoke<AnnotResult>("annot_set_status", { doc, page, id, status, marked }),
  updateAnnot: (doc, page, id, patch) => invoke<AnnotResult>("annot_update", { doc, page, id, patch }),
  deleteAnnot: (doc, page, id) => invoke<AnnotResult>("annot_delete", { doc, page, id }),
  fields: (doc, page) => invoke<Field[]>("doc_fields", { doc, page }),
  setField: (doc, page, index, input, scripts) => invoke<SetFieldResult>("field_set", { doc, page, index, input, scripts }),
  addText: (doc, page, x, y, text, size, color) => invoke<AnnotResult>("fill_add_text", { doc, page, x, y, text, size, color }),
  addMark: (doc, page, x, y, size, cross, color) => invoke<AnnotResult>("fill_add_mark", { doc, page, x, y, size, cross, color }),
  addTextBox: (doc, page, rect, text, size, color, filled, anchor) => invoke<AnnotResult>("fill_add_textbox", { doc, page, rect, text, size, color, filled, anchor }),
  addSignature: (doc, page, rect, kind) => invoke<AnnotResult>("fill_add_signature", { doc, page, rect, kind }),
  signature: (kind) => invoke<SavedSignature | null>("signature_get", { kind }),
  setSignature: (kind, method, data, font) => invoke("signature_set", { kind, method, data, font }),
  deleteSignature: (kind) => invoke("signature_delete", { kind }),
  countHighlights: (doc, page) => invoke<number>("doc_count_highlights", { doc, page }),
  links: (doc, page) => invoke<PageLink[]>("doc_links", { doc, page }),
  bookmarks: (doc) => invoke<Bookmark[]>("doc_bookmarks", { doc }),
  setBookmarks: (doc, items) => invoke<void>("doc_set_bookmarks", { doc, items }),
  properties: (doc) => invoke<DocProperties>("doc_properties", { doc }),
  attachments: (doc) => invoke<Attachment[]>("doc_attachments", { doc }),
  async saveAttachment(doc, source, name, path) {
    const target = path ?? (await save({ defaultPath: name }));
    return target ? invoke<number>("attachment_save", { doc, source, path: target }) : null;
  },
  attachmentPdfPath: (doc, source) => invoke<string>("attachment_open_pdf", { doc, source }),
  searchSnippets: (doc, from, count, query, matchCase, wholeWord, already) =>
    invoke<{ hits: SnippetHit[]; truncated: boolean }>("doc_search_snippets", { doc, from, count, query, matchCase, wholeWord, already }),
  folderSearchStart: (folder, deep) => invoke("folder_search_start", { folder, deep }),
  folderSearchFile: (search, worker, path, from, count, wanted) => invoke("folder_search_file", { search, worker, path, from, count, wanted }),
  folderSearchStop: (search) => invoke("folder_search_stop", { search }),
  search: (doc, from, count, query, matchCase, wholeWord) => invoke<SearchBatch>("doc_search", { doc, from, count, query, matchCase, wholeWord }),
  setViewState: (fingerprint, state) => invoke("view_state_set", { fingerprint, state }),
  preferences: () => invoke<Record<string, unknown>>("pref_all"),
  setPreference: (key, value) => invoke("pref_set", { key, value }),
  openUrl: (url) => invoke("open_url", { url }),
  setWindowTheme: (theme) => getCurrentWindow().setTheme(theme),
  setFullscreen: (on) => getCurrentWindow().setFullscreen(on),
  async exportPreferences(path) {
    const target = path ?? (await save({ defaultPath: "PDFReader-preferences.json", filters: [{ name: t("Préférences PDFReader"), extensions: ["json"] }] }));
    return target ? invoke<number>("pref_export", { path: target }) : null;
  },
  async importPreferences(path) {
    const r = path ?? (await open({ multiple: false, directory: false, filters: [{ name: t("Préférences PDFReader"), extensions: ["json"] }] }));
    const target = Array.isArray(r) ? r[0] : r;
    return target ? invoke<number>("pref_import", { path: target }) : null;
  },
  save: (doc, path, force) => invoke<SaveResult>("doc_save", { doc, path: path ?? null, force: force ?? false }),
  signatures: (doc) => invoke("doc_signatures", { doc }),
  signedVersionPath: (doc, end, stem) => invoke<string>("signed_version", { doc, end, stem }),
  certificates: () => invoke("certificates", { op: { kind: "list" } }),
  checkCertificate: (source) => invoke("certificates", { op: { kind: "check", source } }),
  describeCertificate: (path) => invoke("certificates", { op: { kind: "describe", recipient: { kind: "file", path } } }),
  savePublicCertificate: (source, path) => invoke("certificates", { op: { kind: "savePublic", source, path } }),
  async pickRecipients() {
    const r = await open({ multiple: true, directory: false, filters: [{ name: t("Certificats"), extensions: ["cer", "crt", "pem", "der"] }] });
    return r === null ? [] : Array.isArray(r) ? r : [r];
  },
  pickCertificateCopy: (defaultPath) => save({ defaultPath, filters: [{ name: t("Certificat"), extensions: ["cer"] }] }),
  createCertificate: (identity) => invoke("certificates", { op: { kind: "create", new: identity } }),
  certSign: (doc, req, drawn, textImage, path) => invoke("doc_sign", { doc, req, drawn, textImage, path }),
  async pickCertificate() {
    const r = await open({ multiple: false, directory: false, filters: [{ name: t("Identité numérique"), extensions: ["pfx", "p12"] }] });
    return Array.isArray(r) ? (r[0] ?? null) : r;
  },
  pickCertificatePath: (defaultPath) => save({ defaultPath, filters: [{ name: t("Identité numérique"), extensions: ["pfx"] }] }),
  close: (doc) => void invoke("doc_close", { doc }),
  recents: () => invoke<RecentFile[]>("recent_list"),
  removeRecent: (id) => invoke("recent_remove", { id }),
  starRecent: (id, starred) => invoke("recent_star", { id, starred }),
  author: () => invoke<string>("author"),
  tileUrl: (doc, gen, ver, page, scale, x, y) => `${BASE}/tile/${SESSION}/${doc}/${gen}/${ver}/${page}/${scale.toFixed(4)}/${x}/${y}`,
  thumbUrl: (id, bust) => `${BASE}/thumb/${id}?v=${bust}`,
  async pickFiles(kind = "pdf") {
    const pdf = { name: t("Documents PDF"), extensions: ["pdf"] };
    const images = { name: t("Images"), extensions: IMAGE_EXTENSIONS };
    const filters = kind === "any" ? [] : kind === "pdf" ? [pdf] : kind === "images" ? [images] : kind === "office" ? [{ name: t("Word, Excel, PowerPoint et OpenDocument"), extensions: OFFICE_EXTENSIONS }] : [{ name: t("PDF et images"), extensions: ["pdf", ...IMAGE_EXTENSIONS] }, pdf, images];
    const r = await open({ multiple: true, directory: false, filters });
    return r === null ? [] : Array.isArray(r) ? r : [r];
  },
  pickSavePath: (defaultPath) => save({ defaultPath, filters: [{ name: t("Document PDF"), extensions: ["pdf"] }] }),
  pickTextPath: (defaultPath) => save({ defaultPath, filters: [{ name: t("Texte"), extensions: ["txt"] }] }),
  pickWordPath: (defaultPath) => save({ defaultPath, filters: [{ name: t("Document Word"), extensions: ["docx"] }] }),
  pickExcelPath: (defaultPath) => save({ defaultPath, filters: [{ name: t("Classeur Excel"), extensions: ["xlsx"] }] }),
  pickPowerPointPath: (defaultPath) => save({ defaultPath, filters: [{ name: t("Présentation PowerPoint"), extensions: ["pptx"] }] }),
  async pickFolder() {
    const r = await open({ multiple: false, directory: true });
    return Array.isArray(r) ? (r[0] ?? null) : r;
  },
  pickImagePath: (defaultPath, format) =>
    save({ defaultPath, filters: [format === "png" ? { name: t("Image PNG"), extensions: ["png"] } : { name: t("Image JPEG"), extensions: ["jpg", "jpeg"] }] }),
  audit: (doc) => invoke("doc_audit", { doc }),
  compress: (doc, options, path) => invoke("doc_compress", { doc, options, path }),
  protect: (doc, protection, path) => invoke<{ info: DocInfo; save: SaveResult }>("doc_protect", { doc, protection, path }),
  seal: (doc, sealing, path) => invoke<{ info: DocInfo; save: SaveResult }>("doc_seal", { doc, sealing, path }),
  exportImage: (doc, page, options, path, unique) => invoke("doc_export_image", { doc, page, options, path, unique }),
  pageEdges: (doc, page) => invoke<[number, number, number, number] | null>("doc_page_edges", { doc, page }),
  pages: (doc, op) => invoke<PagesResult>("doc_pages", { doc, op }),
  pageText: (doc, page, op) => invoke("doc_page_text", { doc, page, op }),
  stamps: (doc, op) => invoke("doc_stamps", { doc, op }),
  ocr: (doc, op) => invoke("doc_ocr", { doc, op }),
  scan: (doc, op) => invoke("doc_scan", { doc, op }),
  layers: (doc, op) => invoke("doc_layers", { doc, op }),
  redact: (doc, areas, fill) => invoke("doc_redact", { doc, areas, fill }),
  pageImages: (doc, page, op) => invoke("doc_page_images", { doc, page, op }),
  formEdit: (doc, page, op, select) => invoke("doc_form_edit", { doc, page, op, select }),
  formDetect: (doc, page, bases, choice) => invoke("doc_form_detect", { doc, page, bases, choice }),
  compare: (old, other) => invoke("doc_compare", { doc: old, other }),
  compareLook: (old, other, oldPage, newPage) => invoke("doc_compare_look", { doc: old, other, old: oldPage, new: newPage }),
  editDocument: (doc, op) => invoke("doc_edit_document", { doc, op }),
  editLink: (doc, op) => invoke("doc_edit_link", { doc, op }),
  articles: (doc, list) => invoke("doc_articles", { doc, list }),
  clean: (doc, options, path) => invoke("doc_clean", { doc, options, path }),
  exportText: (doc, pages, path) => invoke("doc_export_text", { doc, pages, path }),
  exportOffice: (doc, step) => invoke("doc_export_office", { doc, step }),
  openExported: (path) => invoke("open_exported", { path }),
  textEdit: (doc, page, op) => invoke("doc_text_edit", { doc, page, op }),
  extractPages: (doc, pages, path) => invoke<number>("doc_extract_pages", { doc, pages, path }),
  splitPages: (doc, perFile, folder) => invoke<string[]>("doc_split_pages", { doc, perFile, folder }),
  numberFile: (path, numbering, folder) => invoke("pdf_number", { path, numbering, folder: folder ?? "" }),
  combine: (paths, path, imagePage) => invoke<number>("pdf_combine", { paths, path, imagePage }),
  createPdf: (content, path) => invoke("pdf_create", { content, path }),
  scanners: () => invoke("scanner_list"),
  scannerSources: (id) => invoke("scanner_sources", { id }),
  digitize: (job) => invoke("scan_run", { job }),
  cancelScan: () => invoke("scan_cancel"),
  onScanProgress: (cb) => listen<number>("scan-progress", (e) => cb(e.payload)),
  createFromScan: (pages, path) => invoke("scan_create", { pages, path }),
  releaseScan: () => invoke("scan_release"),
  officeSource: (path) => invoke("office_source", { path }),
  createFromOffice: (source, path, how) => invoke("office_create", { source, path, how }),
  cancelOffice: () => invoke("office_cancel"),
  createFromWeb: (page, path) => invoke("web_create", { page, path }),
  cancelWeb: () => invoke("web_cancel"),
  e2eSite: () => invoke("e2e_site"),
  printerState: () => invoke("printer_state"),
  printerSet: (on) => invoke("printer_set", { on }),
  printedList: () => invoke("printed_list"),
  printedSave: (id, path) => invoke("printed_save", { id, path }),
  printedDrop: (id) => invoke("printed_drop", { id }),
  onPrinted: (cb) => listen("printed", () => cb()),
  e2ePrint: (path) => invoke("e2e_print", { path }),
  spellLanguages: () => invoke("spell_languages"),
  spellCheck: (language, texts) => invoke("spell_check", { language, texts }),
  spellSuggest: (language, word) => invoke("spell_suggest", { language, word }),
  spellLearn: (language, word) => invoke("spell_learn", { language, word }),
  readClipboard: () => invoke("clipboard_read"),
  releaseClipboard: () => invoke("clipboard_release"),
  e2eClipboard: (content) => invoke("e2e_clipboard", { content }),
  async onExternalFiles(cb) {
    const off1 = await listen<string[]>("open-files", (e) => cb(e.payload));
    const off2 = await getCurrentWebview().onDragDropEvent((e) => {
      if (e.payload.type === "drop") cb(e.payload.paths.filter((p) => p.toLowerCase().endsWith(".pdf") || isOfficePath(p)));
    });
    return () => {
      off1();
      off2();
    };
  },
  async onCloseRequested(cb) {
    return getCurrentWindow().onCloseRequested(async (e) => {
      if (!(await cb())) e.preventDefault();
    });
  },
  closeWindow: () => getCurrentWindow().destroy(),
  setTitle: (title) => getCurrentWindow().setTitle(title),
  e2eEnabled: () => invoke<boolean>("e2e_enabled"),
  e2ePause: () => invoke<number>("e2e_pause"),
  e2eStage: () => invoke<string>("e2e_stage"),
  printers: () => invoke<PrinterInfo[]>("printers"),
  printerSheet: (name) => invoke<[number, number] | null>("printer_sheet", { name }),
  print: (doc, options) => invoke<number>("doc_print", { doc, options: { ...options, outputFile: options.outputFile ?? null, title: options.title ?? "" } }),
  cancelPrint: () => invoke("print_cancel"),
  onPrintProgress: (cb) => listen<{ done: number; total: number }>("print-progress", (e) => cb(e.payload.done, e.payload.total)),
  changedOnDisk: (doc) => invoke<boolean>("doc_changed_on_disk", { doc }),
  reload: (doc) => invoke<DocInfo>("doc_reload", { doc }),
  recoverySnapshot: (doc, path, fingerprint) => invoke("recovery_snapshot", { doc, path, fingerprint }),
  recoveryClear: (path) => invoke("recovery_clear", { path }),
  recoveryList: () => invoke<RecoveryItem[]>("recovery_list"),
  recoveryRestore: (id, password, identity) => invoke<DocInfo>("recovery_restore", { id, password: password ?? null, identity: identity ?? null }),
  recoveryDiscard: (id) => invoke("recovery_discard", { id }),
  resetPreferences: () => invoke("pref_reset"),
  legalDocument: (name) => invoke<string>("legal_document", { name }),
  updateCheck: () => invoke<{ version: string; notes: string | null; date: string | null } | null>("update_check"),
  updateInstall: () => invoke("update_install"),
  onUpdateProgress: (cb) => listen<{ done: number; total: number | null }>("update-progress", (e) => cb(e.payload.done, e.payload.total)),
  appInfo: async () => {
    const i = await invoke<{ name: string; version: string; pdfium: string; data_dir: string; store: boolean }>("app_info");
    return { name: i.name, version: i.version, pdfium: i.pdfium, dataDir: i.data_dir, store: i.store };
  },
  openSettings: (page) => invoke("open_settings", { page }),
  onEngineRestarted: (cb) => listen<EngineRestart>("engine-restarted", (e) => cb(e.payload)),
  e2eEngineFault: (kind, doc) => invoke("e2e_engine_fault", { kind, doc }),
  e2eReport: (report) => invoke("e2e_report", { report: JSON.stringify(report, null, 2) }),
};
