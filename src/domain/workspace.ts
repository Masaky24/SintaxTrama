import { dirty, type Document, type Tab, type Invoke, type Recent, type Folder, type FolderState, type PathChange, type SaveOutcome } from './types';

function needsCloseConfirmation(tab: Tab) {
  return dirty(tab) || tab.recovered || tab.metadataPending || tab.notePending || (!tab.path && !!tab.note);
}

export interface Snapshot { tabs: Tab[]; activeId: string | null; recents: Recent[]; folder: Folder | null; folders: Folder[]; folderRecents: string[]; error: string | null; notice: string | null; ready: boolean; busy: boolean }

export class Workspace {
  private value: Snapshot = { tabs: [], activeId: null, recents: [], folder: null, folders: [], folderRecents: [], error: null, notice: null, ready: false, busy: false };
  private listeners = new Set<() => void>();
  private tail: Promise<unknown> = Promise.resolve();
  private checkpointJob: Promise<unknown> | null = null;
  private queuedExternalCheck: Promise<void | undefined> | null = null;
  private autosaveJob: Promise<unknown> | null = null;
  private failedAutosaves = new Map<string, string>();
  constructor(private invoke: Invoke) {}
  subscribe = (listener: () => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener); }; };
  snapshot = () => this.value;
  private patch(patch: Partial<Snapshot>) {
    if (Object.entries(patch).every(([key, value]) => Object.is(this.value[key as keyof Snapshot], value))) return;
    this.value = { ...this.value, ...patch }; this.listeners.forEach(fn => fn());
  }
  private tab(id: string) { return this.value.tabs.find(t => t.id === id); }
  private update(id: string, patch: Partial<Tab>) {
    const tab = this.tab(id);
    if (!tab || Object.entries(patch).every(([key, value]) => Object.is(tab[key as keyof Tab], value))) return;
    this.patch({ tabs: this.value.tabs.map(t => t.id === id ? { ...t, ...patch } : t) });
  }
  private serial<T>(operation: () => Promise<T>): Promise<T> {
    const job = this.tail.then(operation); this.tail = job.catch(() => undefined); return job;
  }
  private async report<T>(operation: () => Promise<T>): Promise<T | undefined> {
    try { return await operation(); } catch (error) { this.patch({ error: String(error) }); return undefined; }
  }
  dismiss = () => this.patch({ error: null, notice: null });
  activate = (id: string) => this.patch({ activeId: id });
  edit = (id: string, text: string) => {
    const tab = this.tab(id); if (!tab || tab.text === text) return;
    this.failedAutosaves.delete(id);
    this.update(id, { text, revision: (tab.revision ?? 0) + 1, recovery: 'pending' });
  };
  editNote = (id: string, note: string) => { this.update(id, { note, notePending: true }); };
  private accept(doc: Document) {
    const exists = this.tab(doc.id);
    if (!exists) this.patch({ tabs: [...this.value.tabs, { ...doc, revision: 0, external: false, recovery: doc.recovered ? 'saved' : 'none' }], activeId: doc.id });
    else {
      // The native engine can recognize a renamed open file. Only refresh its
      // identity here; React may hold text/notes newer than the last checkpoint.
      this.update(doc.id, { path: doc.path, title: doc.title, noteId: doc.noteId,
        ...(exists.path !== doc.path && (dirty(exists) || exists.recovered) ? { recovery: 'pending' as const } : {}),
        ...(!exists.notePending && (doc.noteRevision ?? 0) >= (exists.noteRevision ?? 0)
          ? { note: doc.note, noteRevision: doc.noteRevision } : {}) });
      this.activate(doc.id);
    }
    if (doc.path) this.patch({ recents: [{ path: doc.path, title: doc.title }, ...this.value.recents.filter(r => r.path !== doc.path)].slice(0, 15) });
  }
  async initialize() {
    await this.report(() => this.serial(async () => {
      const result = await this.invoke<{ documents: Document[]; recents: Recent[]; folders?: Folder[]; folder_recents?: string[]; warning: string | null }>('bootstrap');
      const folders = result.folders ?? [];
      this.patch({ folders, folder: folders[0] ?? null, folderRecents: result.folder_recents ?? [] });
      this.patch({ recents: result.recents, error: result.warning }); result.documents.forEach(d => this.accept(d));
      if (result.documents.some(d => d.recovered)) this.patch({ notice: 'Se recuperaron documentos de la sesión anterior. Revísalos antes de guardar.' });
      this.patch({ ready: true });
    }));
  }
  openPending = () => this.report(() => this.serial(async () => {
    const result = await this.invoke<{ documents: Document[]; warning: string | null }>('open_pending');
    result.documents.forEach(doc => this.accept(doc));
    if (result.warning) this.patch({ error: result.warning });
  }));
  exportCopy = () => this.report(() => this.serial(async () => {
    const id = this.value.activeId; if (!id) return;
    await this.persistAll({ requiredId: id });
    const tab = this.tab(id); if (!tab) return;
    this.patch({ busy: true });
    try {
      const path = await this.invoke<string | null>('export_document', { id: tab.id, text: tab.text });
      if (path) {
        this.patch({ notice: `Copia exportada: ${path}` });
        if (this.tab(tab.id)?.text === tab.text) this.update(tab.id, { recovery: dirty(tab) || tab.recovered ? 'saved' : 'none' });
      }
    } finally { this.patch({ busy: false }); }
  }));
  create = () => this.report(() => this.serial(async () => this.accept(await this.invoke<Document>('new_document'))));
  open = (path?: string) => this.report(() => this.serial(async () => {
    if (!path) await this.persistAll();
    this.patch({ busy: true });
    try { const doc = await this.invoke<Document | null>(path ? 'open_path' : 'open_document', path ? { path } : {}); if (doc) this.accept(doc); }
    finally { this.patch({ busy: false }); }
  }));
  openFolder = (recent?: string) => this.report(() => this.serial(async () => {
    await this.persistAll();
    const result = await this.invoke<FolderState | null>('open_folder', { recent }); if (result) this.applyFolderState(result);
  }));
  private applyFolderState(result: FolderState) {
    const folders = result.roots.map(path => ({ path, entries: [] }));
    this.patch({ folder: folders[0] ?? null, folders, folderRecents: result.recents });
  }
  removeFolder = (path: string) => this.report(() => this.serial(async () => {
    await this.invoke('remove_folder', { path });
    this.patch({ folders: this.value.folders.filter(f => f.path !== path), folder: this.value.folder?.path === path ? null : this.value.folder });
  }));
  openFromTree = (path: string) => this.report(() => this.serial(async () => {
    this.accept(await this.invoke<Document>('explorer_open', { path }));
  }));
  createInFolder = (parent: string, name: string, directory: boolean) => this.serial(async () => {
    const created = await this.invoke<SaveOutcome | null>('explorer_create', { parent, name, directory });
    if (created) {
      this.accept(created.document);
      if (created.warnings.length) this.patch({ notice: created.warnings.join(' ') });
    }
  });
  duplicateInFolder = (path: string, name: string) => this.serial(async () => {
    const copy = await this.invoke<{ path: string; warning?: string | null }>('explorer_duplicate', { path, name });
    if (copy.warning) this.patch({ notice: copy.warning });
    return copy.path;
  });
  renameInFolder = (path: string, name: string) => this.serial(async () => {
    await this.persistAll({ requireAll: true });
    const change = await this.invoke<PathChange>('explorer_rename', { path, name });
    // Preserve text/note edits received while the native command was pending.
    for (const moved of change.documents) {
      const tab = this.tab(moved.id);
      if (tab) this.update(moved.id, { path: moved.path, title: moved.title,
        ...(change.warnings.length && (dirty(tab) || tab.recovered) ? { recovery: 'pending' as const } : {}) });
    }
    const from = change.from.replaceAll('\\', '/');
    this.patch({ recents: this.value.recents.map(recent => {
      const key = recent.path.replaceAll('\\', '/');
      if (key !== from && !key.startsWith(from + '/')) return recent;
      const path = change.to + recent.path.slice(change.from.length);
      return { path, title: path.split(/[\\/]/).at(-1) ?? recent.title };
    }) });
    this.applyFolderState(change.folders);
    if (change.warnings.length) this.patch({ notice: `Cambio aplicado. ${change.warnings.join(' ')}` });
    return change;
  });
  async recycleFromTree(path: string) {
    const removed = await this.serial(async () => {
      await this.persistAll({ requireAll: true });
      return this.invoke<boolean>('explorer_remove', { path });
    });
    if (removed) await this.checkExternal();
    return removed;
  }
  private async persist(id: string) {
    const start = this.tab(id); if (!start) return;
    let noteError: string | undefined;
    if (start.notePending) {
      const note = start.note ?? '';
      try {
        await this.invoke('save_note', { id, note });
        if (this.tab(id)?.note === note) this.update(id, { notePending: false });
      } catch (error) { noteError = String(error); }
    }
    const tab = this.tab(id);
    if (tab && (tab.recovery === 'pending' || tab.recovery === 'error')) {
      try {
        await this.invoke('checkpoint', { id, text: tab.text });
        if (this.tab(id)?.revision === tab.revision) this.update(id, { recovery: dirty(tab) || tab.recovered ? 'saved' : 'none' });
      } catch (error) {
        if (this.tab(id)?.revision === tab.revision) this.update(id, { recovery: 'error' });
        throw noteError === undefined ? error : `Nota: ${noteError}\nRecuperación: ${String(error)}`;
      }
    }
    if (noteError !== undefined) throw `Nota: ${noteError}`;
  }
  private async persistAll({ requiredId, requireAll = false }: { requiredId?: string; requireAll?: boolean } = {}) {
    const failures = new Map<string, string>();
    for (const tab of this.value.tabs) {
      try { await this.persist(tab.id); }
      catch (error) { failures.set(tab.id, `${tab.title}: ${String(error)}`); }
    }
    if (failures.size) {
      const message = [...failures.values()].join('\n');
      if (requireAll || (requiredId && failures.has(requiredId))) throw message;
      this.patch({ error: message });
    }
    return failures;
  }
  checkpoint = () => {
    if (!this.checkpointJob) this.checkpointJob = this.report(() => this.serial(() => this.persistAll()))
      .finally(() => { this.checkpointJob = null; });
    return this.checkpointJob;
  };

  private async saveNow(id: string, saveAs: boolean): Promise<boolean> {
    const start = this.tab(id); if (!start) return false;
    let recoveryWarnings: string[] = [];
    if (saveAs || !start.path) recoveryWarnings = [...(await this.persistAll({ requiredId: id })).values()];
    else if (start.notePending) await this.persist(id);
    const tab = this.tab(id); if (!tab) return false;
    this.patch({ busy: true });
    try {
      const outcome = await this.invoke<SaveOutcome | null>('save_document', { id, text: tab.text, saveAs });
      if (!outcome) return false;
      const doc = outcome.document;
      const current = this.tab(id); if (!current) return false;
      this.update(id, { ...doc, note: current.notePending ? current.note : doc.note, text: current.text, external: false, recovery: current.text !== doc.text ? 'pending' : doc.metadataPending ? 'saved' : 'none' });
      const warnings = [...recoveryWarnings, ...outcome.warnings];
      this.patch({ error: warnings.length ? warnings.join('\n') : null });
      this.failedAutosaves.delete(id);
      if (doc.path) this.patch({ recents: [{ path: doc.path, title: doc.title }, ...this.value.recents.filter(r => r.path !== doc.path)].slice(0, 15) });
      if (current.text !== doc.text) await this.persist(id);
      return !dirty(this.tab(id)!) && !this.tab(id)!.metadataPending;
    } finally { this.patch({ busy: false }); }
  }
  save = (saveAs = false, id = this.value.activeId) => this.report(() => this.serial(async () => id ? this.saveNow(id, saveAs) : false));
  autoSave = () => {
    if (this.value.busy) return Promise.resolve();
    if (!this.autosaveJob) this.autosaveJob = this.report(() => this.serial(async () => {
      for (const candidate of this.value.tabs) {
        const tab = this.tab(candidate.id);
        if (!tab?.path || tab.external || tab.recovered || tab.metadataPending || tab.format.eol === 'Mixto' || !dirty(tab) || this.failedAutosaves.get(tab.id) === tab.text) continue;
        try { await this.saveNow(tab.id, false); }
        catch (error) {
          this.failedAutosaves.set(tab.id, tab.text);
          if (String(error).includes('CONFLICTO')) this.update(tab.id, { external: true });
          this.patch({ error: `Guardado automático: ${String(error)}` });
        }
      }
    })).finally(() => { this.autosaveJob = null; });
    return this.autosaveJob;
  };
  checkExternal = () => {
    if (!this.queuedExternalCheck) this.queuedExternalCheck = this.report(() => this.serial(async () => {
      // Requests can share a scan until it starts. A later request gets one follow-up.
      this.queuedExternalCheck = null;
      const failures: string[] = [];
      for (const tab of this.value.tabs) {
        if (!tab.path) continue;
        try { this.update(tab.id, { external: await this.invoke<boolean>('check_external', { id: tab.id }) }); }
        catch (error) { failures.push(`${tab.title}: ${String(error)}`); }
      }
      if (failures.length) this.patch({ error: failures.join('\n') });
    }));
    return this.queuedExternalCheck;
  };
  reload = () => this.report(() => this.serial(async () => {
    const id = this.value.activeId; const tab = id && this.tab(id); if (!tab || !id) return;
    if (dirty(tab) || tab.recovered) {
      await this.persistAll({ requiredId: id });
      const answer = await this.invoke<string>('confirm_discard', { title: tab.title, reload: true }); if (answer !== 'save') return;
    }
    const beforeRead = this.tab(id)?.text;
    const doc = await this.invoke<Document>('reload_document', { id });
    const current = this.tab(id); if (!current) return;
    const newerInput = current.text !== beforeRead;
    this.update(id, { ...doc, text: newerInput ? current.text : doc.text, revision: newerInput || current.text === doc.text ? current.revision : (current.revision ?? 0) + 1, note: current.note ?? doc.note, external: false, recovery: newerInput ? 'pending' : 'none' });
    if (newerInput) await this.persist(id);
  }));
  private async closeNow(id: string) {
    const start = this.tab(id); if (!start) return true;
    let recoveryFailed = false;
    if (needsCloseConfirmation(start)) {
      recoveryFailed = (await this.persistAll()).has(id);
    } else {
      try { await this.persist(id); }
      catch (error) {
        recoveryFailed = true;
        this.patch({ error: `${start.title}: ${String(error)}` });
      }
    }
    const tab = this.tab(id); if (!tab) return true;
    let preserveRecovery = false;
    if (recoveryFailed || needsCloseConfirmation(tab)) {
      const answer = await this.invoke<string>('confirm_discard', { title: tab.title, reload: false, recoveryFailed });
      if (answer === 'save') {
        if (!await this.saveNow(id, false)) return false;
      } else if (answer === 'discard') {
        const current = this.tab(id);
        if (current?.revision !== tab.revision || current?.note !== tab.note) {
          this.patch({ notice: 'El documento o su nota cambiaron durante el cierre. Revise los cambios antes de cerrar otra vez.' });
          return false;
        }
        preserveRecovery = recoveryFailed;
      } else { return false; }
    }
    if (!preserveRecovery) {
      const beforeFlush = this.tab(id);
      await this.persist(id);
      const afterFlush = this.tab(id);
      if (afterFlush?.revision !== beforeFlush?.revision || afterFlush?.note !== beforeFlush?.note) {
        this.patch({ notice: 'El documento o su nota cambiaron durante el cierre. Revise los cambios antes de cerrar otra vez.' });
        return false;
      }
    }
    await this.invoke('close_document', preserveRecovery ? { id, preserveRecovery } : { id });
    this.failedAutosaves.delete(id);
    const tabs = this.value.tabs.filter(t => t.id !== id);
    this.patch({ tabs, activeId: this.value.activeId === id ? tabs.at(-1)?.id ?? null : this.value.activeId }); return true;
  }
  close = (id: string) => this.report(() => this.serial(() => this.closeNow(id)));
  closeAll = () => this.report(() => this.serial(async () => {
    for (const tab of [...this.value.tabs]) if (!await this.closeNow(tab.id)) return false; return true;
  }));
}
