import { createRoot } from 'react-dom/client';
import App from '../src/App';
import { Workspace } from '../src/domain/workspace';
import type { Document, Invoke } from '../src/domain/types';
import '../src/styles.css';
// UI integration fixture. Native storage is exercised separately by the Rust tests.
const docs = new Map<string, Document>();
const sample: Document = { id: 'sample', title: 'Prólogo.md', path: 'C:/Novela/Prólogo.md', text: '# Prólogo\n\nLa lluvia golpeaba los tejados de la ciudad. Desde la ventana, alguien contemplaba las calles vacías.\n\n**Aquella noche todo estaba a punto de cambiar.**\n\nNadie había previsto lo que sucedería al amanecer.\n', baseText: '', diskHash: 'sample-hash', format: { encoding: 'UTF-8', eol: 'CRLF' }, recovered: false };
sample.baseText = sample.text; docs.set(sample.id, sample);
const invoke: Invoke = async <T,>(command: string, args: Record<string, unknown> = {}) => {
  let result: unknown;
  if (command === 'bootstrap') result = { documents: [...docs.values()], recents: [{ path: sample.path, title: sample.title }], warning: null };
  else if (command === 'system_fonts') result = ['Georgia', 'Cambria', 'Segoe UI', 'Consolas'];
  else if (command === 'spell_check') {
    const text = args.text as string; const from = text.indexOf('ciudadd');
    result = { language: 'es-ES', warning: null, issues: from < 0 ? [] : [{ from, to: from + 7, word: 'ciudadd', suggestions: ['ciudad'] }] };
  }
  else if (command === 'save_note') { const doc = docs.get(args.id as string); if (doc) doc.note = args.note as string; }
  else if (command === 'open_folder') result = { roots: ['C:/Novela'], recents: ['C:/Novela'] };
  else if (command === 'list_folder') {
    const entries = args.path === 'C:/Novela'
      ? [{ path: 'C:/Novela/Capítulos', title: 'Capítulos', directory: true, editable: false },
        { path: 'C:/Novela/Prólogo.md', title: 'Prólogo.md', directory: false, editable: true },
        ...(args.showAll ? [{ path: 'C:/Novela/datos.json', title: 'datos.json', directory: false, editable: false }] : [])]
      : args.path === 'C:/Novela/Capítulos'
        ? [{ path: 'C:/Novela/Capítulos/Acto', title: 'Acto', directory: true, editable: false }]
        : [{ path: 'C:/Novela/Capítulos/Acto/Final.txt', title: 'Final.txt', directory: false, editable: true }];
    result = { entries, truncated: false };
  }
  else if (command === 'explorer_open') {
    const path = args.path as string;
    if (path === sample.path) result = sample;
    else {
      const doc = { ...sample, id: 'final', path, title: 'Final.txt', text: 'Última escena', baseText: 'Última escena' };
      docs.set(doc.id, doc); result = doc;
    }
  }
  else if (command === 'new_document') { const doc = { ...sample, id: crypto.randomUUID(), path: null, title: 'Sin título.md', text: '', baseText: '' }; docs.set(doc.id, doc); result = doc; }
  else if (command === 'save_document') { const doc = { ...docs.get(args.id as string)!, text: args.text as string, baseText: args.text as string }; docs.set(doc.id, doc); result = { document: doc, warnings: [] }; }
  else if (command === 'check_external') result = false;
  else if (command === 'confirm_discard') result = 'discard';
  else if (command === 'close_document') docs.delete(args.id as string);
  return result as T;
};
const store = new Workspace(invoke); void store.initialize();
createRoot(document.getElementById('root')!).render(<App store={store} invoke={invoke} desktop={false} />);
