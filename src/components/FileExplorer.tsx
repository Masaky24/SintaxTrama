import { memo, useEffect, useId, useMemo, useRef, useState } from 'react';
import type { KeyboardEvent, FormEvent } from 'react';
import type { DirectoryListing, Entry, Invoke } from '../domain/types';
import type { Workspace } from '../domain/workspace';

type Row = Entry & { level: number; parent?: string };
type CacheEntry = DirectoryListing & { error?: string };
type Draft = { kind: 'file' | 'folder' | 'rename' | 'duplicate'; path: string; name: string };
const openLimit = 24;
const cacheLimit = 32;
const rowLimit = 4_000;
let lastRequest = Date.now() * 1_000;
export const pathTitle = (path: string) => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
const normalize = (path: string) => path.replaceAll('\\', '/').replace(/\/$/, '').toLowerCase();
const samePath = (left: string, right: string | null | undefined) => !!right && normalize(left) === normalize(right);

export const FileExplorer = memo(function FileExplorer({ root, activePath, store, invoke }: {
  root: string; activePath?: string | null; store: Workspace; invoke: Invoke;
}) {
  const [showAll, setShowAll] = useState(false);
  const [expanded, setExpanded] = useState(() => new Set([root]));
  const [cache, setCache] = useState<Map<string, CacheEntry>>(() => new Map());
  const [selected, setSelected] = useState(root);
  const [error, setError] = useState('');
  const [draft, setDraft] = useState<Draft | null>(null);
  const [working, setWorking] = useState(false);
  const [refreshVersion, setRefreshVersion] = useState(0);
  const refocus = useRef(false);
  const tree = useRef<HTMLDivElement>(null);
  const actions = useRef<HTMLDetailsElement>(null);
  const fieldId = useId();

  const rows = useMemo(() => {
    const result: Row[] = [];
    const add = (entry: Entry, level: number, parent?: string) => {
      if (result.length >= rowLimit) return;
      result.push({ ...entry, level, parent });
      if (entry.directory && expanded.has(entry.path)) {
        for (const child of cache.get(entry.path)?.entries ?? []) add(child, level + 1, entry.path);
      }
    };
    add({ path: root, directory: true, editable: false, title: pathTitle(root) }, 1);
    return result;
  }, [root, cache, expanded]);
  const nextPath = working ? undefined : rows.find(row => row.directory && expanded.has(row.path) && !cache.has(row.path))?.path;
  const current = rows.find(row => row.path === selected) ?? rows[0];

  useEffect(() => {
    if (!nextPath) return;
    let stale = false;
    const requestId = ++lastRequest;
    const load = async () => {
      let listing: CacheEntry;
      try { listing = await invoke<DirectoryListing>('list_folder', { path: nextPath, showAll, request: requestId }); }
      catch (reason) { listing = { entries: [], truncated: false, error: String(reason) }; }
      if (!stale) {
        setCache(previous => {
          const result = new Map(previous);
          result.delete(nextPath);
          result.set(nextPath, listing);
          if (result.size > cacheLimit) {
            const candidate = [...result.keys()].find(path => !expanded.has(path) && path !== nextPath);
            if (candidate) result.delete(candidate);
          }
          return result;
        });
      }
    };
    void load();
    return () => {
      stale = true;
      void invoke('cancel_folder_listing', { request: requestId }).catch(() => undefined);
    };
    // The first missing visible path determines the single active listing.
  }, [nextPath, showAll, refreshVersion, invoke]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (!refocus.current) return;
    const target = tree.current?.querySelector<HTMLElement>('[tabindex="0"]');
    if (target?.dataset.path === selected) { target.focus(); refocus.current = false; }
  }, [rows, selected]);

  function select(row: Row, focus = false) {
    setSelected(row.path);
    if (focus) [...(tree.current?.querySelectorAll<HTMLElement>('[role="treeitem"]') ?? [])]
      .find(node => node.dataset.path === row.path)?.focus();
  }
  function toggle(path: string, want = !expanded.has(path)) {
    if (want && !expanded.has(path) && expanded.size >= openLimit) {
      setError('Contrae alguna rama antes de abrir otra.'); return;
    }
    setError('');
    setExpanded(old => {
      const next = new Set(old);
      if (want) next.add(path); else next.delete(path);
      return next;
    });
  }
  function refresh(path?: string, verifyOpenFiles = false) {
    setError('');
    setCache(old => {
      if (!path) return new Map();
      const next = new Map(old); next.delete(path); return next;
    });
    setRefreshVersion(v => v + 1);
    if (verifyOpenFiles) void store.checkExternal();
  }
  function open(row: Row) {
    if (row.directory) toggle(row.path);
    else if (row.editable) void store.openFromTree(row.path);
  }
  function key(event: KeyboardEvent, row: Row, index: number) {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    let next: Row | undefined;
    switch (event.key) {
      case 'ArrowDown': next = rows[index + 1]; break;
      case 'ArrowUp': next = rows[index - 1]; break;
      case 'Home': next = rows[0]; break;
      case 'End': next = rows.at(-1); break;
      case 'ArrowRight':
        if (row.directory && !expanded.has(row.path)) toggle(row.path, true);
        else if (rows[index + 1]?.parent === row.path) next = rows[index + 1];
        break;
      case 'ArrowLeft':
        if (row.directory && expanded.has(row.path)) toggle(row.path, false);
        else next = rows.find(candidate => candidate.path === row.parent);
        break;
      case 'Enter': case ' ': open(row); break;
      case 'F2': if (row.directory || row.editable) begin('rename', row.path, row.title); break;
      default: return;
    }
    event.preventDefault();
    if (next) select(next, true);
  }
  function begin(kind: Draft['kind'], path: string, name: string) {
    if (working) return;
    actions.current?.removeAttribute('open');
    setError(''); setDraft({ kind, path, name });
  }
  async function run(action: () => Promise<unknown>) {
    if (working) return;
    setWorking(true); setError('');
    try { await action(); } catch (reason) { setError(String(reason)); }
    finally { setWorking(false); }
  }
  function submit(event: FormEvent) {
    event.preventDefault();
    if (!draft) return;
    void run(async () => {
      const { kind, path, name } = draft;
      if (kind === 'rename') {
        const change = await store.renameInFolder(path, name);
        const move = (p: string) => samePath(p, change.from) || normalize(p).startsWith(normalize(change.from) + '/')
          ? change.to + p.slice(change.from.length) : p;
        setExpanded(previous => new Set([...previous].map(move)));
        setSelected(change.to);
        refresh();
      } else if (kind === 'duplicate') {
        setSelected(await store.duplicateInFolder(path, name));
        refresh(current.parent);
      } else {
        await store.createInFolder(path, name, kind === 'folder');
        toggle(path, true);
        refresh(path);
      }
      setDraft(null); refocus.current = true;
    });
  }
  const parent = current.directory ? current.path : current.parent ?? root;
  const errors = rows.filter(row => row.directory && expanded.has(row.path) && cache.get(row.path)?.error);
  const limited = rows.some(row => row.directory && expanded.has(row.path) && cache.get(row.path)?.truncated);
  return <div className="folder-tree">
    <div className="explorer-tools">
      <button type="button" title="Actualizar carpetas abiertas" aria-label="Actualizar carpetas abiertas" onClick={() => refresh(undefined, true)}>↻</button>
      <details ref={actions} className="explorer-actions">
        <summary>Acciones</summary>
        <div className="explorer-action-list" onClick={() => actions.current?.removeAttribute('open')}>
          {current.editable && <button onClick={() => open(current)}>Abrir</button>}
          <button disabled={working} onClick={() => begin('file', parent, 'Sin título.md')}>Crear documento…</button>
          <button disabled={working} onClick={() => begin('folder', parent, 'Nueva carpeta')}>Crear subcarpeta…</button>
          <button disabled={working || (!current.directory && !current.editable)} onClick={() => begin('rename', current.path, current.title)}>Renombrar…</button>
          {current.editable && <button disabled={working} onClick={() => begin('duplicate', current.path, current.title.replace(/(\.[^.]+)$/, ' - copia$1'))}>Duplicar archivo…</button>}
          {current.directory && <button onClick={() => { toggle(current.path, true); refresh(current.path, true); }}>Actualizar contenido</button>}
          <button disabled={working} onClick={() => void run(() => invoke('explorer_reveal', { path: current.path }))}>Mostrar en el Explorador de Windows</button>
          {current.path !== root && (current.directory || current.editable) && <button disabled={working} onClick={() => void run(async () => {
            if (await store.recycleFromTree(current.path)) { setSelected(current.parent ?? root); refresh(current.parent); }
          })}>Enviar a la Papelera…</button>}
        </div>
      </details>
      <button aria-label={`Cerrar carpeta ${pathTitle(root)}`} title="Cerrar carpeta" disabled={working} onClick={() => void store.removeFolder(root)}>×</button>
    </div>
    <label className="explorer-filter"><input type="checkbox" checked={showAll} onChange={e => { setShowAll(e.currentTarget.checked); refresh(); }} /> Mostrar otros archivos</label>
    {draft && <form className="explorer-form" onSubmit={submit} onKeyDown={e => {
      if (e.key === 'Enter' && e.nativeEvent.isComposing) e.preventDefault();
      if (e.key === 'Escape' && !working) { setDraft(null); tree.current?.querySelector<HTMLElement>('[tabindex="0"]')?.focus(); }
    }}>
      <label htmlFor={fieldId}>{draft.kind === 'rename' ? 'Nuevo nombre' : draft.kind === 'duplicate' ? 'Nombre de la copia' : 'Nombre'}</label>
      <input id={fieldId} autoFocus value={draft.name} maxLength={255} required onChange={e => setDraft({ ...draft, name: e.currentTarget.value })}/>
      <div><button disabled={working} type="submit">Aceptar</button><button disabled={working} type="button" onClick={() => {
        setDraft(null); tree.current?.querySelector<HTMLElement>('[tabindex="0"]')?.focus();
      }}>Cancelar</button></div>
    </form>}
    {error && <p role="alert" className="small-error">{error}</p>}
    <div ref={tree} role="tree" aria-label="Archivos y carpetas" aria-busy={!!nextPath}>
      {rows.map((row, index) => <div
        className={`tree-row${row.path === current.path ? ' explorer-selected' : ''}${samePath(row.path, activePath) ? ' explorer-active' : ''}${!row.directory && !row.editable ? ' explorer-unsupported' : ''}`}
        role="treeitem" key={row.path} tabIndex={row.path === current.path ? 0 : -1}
        aria-level={row.level} aria-expanded={row.directory ? expanded.has(row.path) : undefined}
        aria-selected={row.path === current.path} aria-current={samePath(row.path, activePath) || undefined}
        style={{ paddingInlineStart: 8 + Math.min(12, row.level - 1) * 13 }}
        data-path={row.path} title={row.path}
        onFocus={() => setSelected(row.path)} onKeyDown={e => key(e, row, index)}
        onClick={() => { select(row, true); if (row.directory) toggle(row.path); }}
        onDoubleClick={() => { if (!row.directory && row.editable) open(row); }}>
        <span aria-hidden="true">{row.directory ? (expanded.has(row.path) ? '▾ ▱' : '▸ ▱') : '▤'}</span> <span>{row.title}</span>
        {!row.directory && !row.editable && <span className="visually-hidden"> (no editable)</span>}
      </div>)}
    </div>
    {nextPath && <p role="status" className="muted">Leyendo carpeta…</p>}
    {errors.map(row => <p key={row.path} role="alert" className="small-error">{row.title}: {cache.get(row.path)?.error}</p>)}
    {limited && <p className="muted">Listado parcial por tamaño. Abre una subcarpeta para ver más.</p>}
    {rows.length >= rowLimit && <p className="muted">Contrae alguna rama para mostrar otros elementos.</p>}
  </div>;
});

export function ExplorerSeparator() {
  const [width, setWidth] = useState<number | undefined>();
  const drag = useRef<{ start: number; width: number } | undefined>(undefined);
  function resize(target: HTMLElement, requested: number) {
    const workspace = target.parentElement!;
    const upper = Math.max(150, Math.min(420, workspace.clientWidth - 540));
    const width = Math.min(upper, Math.max(150, requested));
    workspace.style.setProperty('--explorer-width', width + 'px');
    setWidth(width);
  }
  return <div className="explorer-separator" role="separator" aria-orientation="vertical" aria-controls="file-explorer"
    aria-label="Cambiar ancho del explorador" aria-valuemin={150} aria-valuemax={420} aria-valuenow={width ?? 224} tabIndex={0}
    onPointerDown={e => {
      if (e.button !== 0) return;
      e.currentTarget.focus();
      drag.current = { start: e.clientX, width: e.currentTarget.previousElementSibling!.getBoundingClientRect().width };
      e.currentTarget.setPointerCapture(e.pointerId);
    }}
    onPointerMove={e => { if (drag.current) resize(e.currentTarget, drag.current.width + e.clientX - drag.current.start); }}
    onLostPointerCapture={() => { drag.current = undefined; }}
    onKeyDown={e => {
      if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(e.key)) return;
      e.preventDefault();
      const current = e.currentTarget.previousElementSibling!.getBoundingClientRect().width;
      resize(e.currentTarget, e.key === 'Home' ? 150 : e.key === 'End' ? 420 : current + (e.key === 'ArrowRight' ? 16 : -16));
    }}/>;
}
