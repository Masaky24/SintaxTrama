#![cfg(windows)]

use editor_md_core::{Workspace, supports_document};
use std::{cell::Cell, fs, path::Path, process::Command};
use tempfile::tempdir;

#[test]
fn lazy_listing_filters_files_keeps_directories_and_refreshes_external_changes() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("novela");
    fs::create_dir_all(root.join("Parte/Capítulo")).unwrap();
    fs::write(root.join("notas.Txt"), "nota").unwrap();
    fs::write(root.join("código.ts"), "let texto = ''").unwrap();
    fs::write(root.join("Parte/Capítulo/final.md"), "final").unwrap();
    let mut work = Workspace::new(temp.path().join("data")).unwrap();
    let root = work.select_folder(&root).unwrap().roots.remove(0);
    let first = Workspace::directory_listing(&root, false, || false).unwrap();
    assert_eq!(first.entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Parte", "notas.Txt"]);
    let next = Workspace::directory_listing(&root.join("Parte/Capítulo"), false, || false).unwrap();
    assert_eq!(next.entries[0].title, "final.md");
    assert!(next.entries[0].editable);
    fs::write(root.join("nuevo.md"), "contenido").unwrap();
    let refreshed = Workspace::directory_listing(&root, true, || false).unwrap();
    assert!(refreshed.entries.iter().any(|e| e.title == "nuevo.md" && e.editable));
    assert!(refreshed.entries.iter().any(|e| e.title == "código.ts" && !e.editable));
    assert!(!supports_document(Path::new("código.ts")));
}

#[test]
fn create_duplicate_and_save_cannot_overwrite_or_escape() {
    let temp = tempdir().unwrap();
    let folder = temp.path().join("novela");
    fs::create_dir(&folder).unwrap();
    let mut work = Workspace::new(temp.path().join("data")).unwrap();
    let root = work.select_folder(&folder).unwrap().roots.remove(0);
    work.explorer_create(&root, "Capítulo", true).unwrap();
    let nested = root.join("Capítulo");
    for name in ["..", "../escape.md", "otra.txt:datos", "CON.md", "LPT¹.txt", "nombre. ", "datos.ts"] {
        assert!(work.explorer_create(&nested, name, false).is_err(), "{name}");
    }
    let doc = work.explorer_create(&nested, "Inicio.md", false).unwrap().unwrap().document;
    let saved = work.save(&doc.id, "# Inicio\n".into(), None, None).unwrap();
    assert_eq!(saved.document.path.as_deref(), Some(nested.join("Inicio.md").as_path()));
    assert_eq!(fs::read(nested.join("Inicio.md")).unwrap(), b"# Inicio\r\n");
    assert!(work.explorer_create(&nested, "Inicio.md", false).is_err());
    let result = work.explorer_duplicate(&nested.join("Inicio.md"), "Copia.md").unwrap();
    assert!(result.warning.is_none());
    let copy = result.path;
    assert_eq!(fs::read(&copy).unwrap(), b"# Inicio\r\n");
    assert!(work.explorer_rename(&copy, "Inicio.md").is_err());
    assert!(copy.is_file());
    assert_eq!(work.explorer_open(&nested.join("Inicio.md")).unwrap().id, doc.id);
}

#[test]
fn new_file_and_copy_never_inherit_a_removed_files_note() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("novela");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("anterior.md"), "").unwrap();
    let mut work = Workspace::new(temp.path().join("data")).unwrap();
    let root = work.select_folder(&root).unwrap().roots.remove(0);
    let old = work.explorer_open(&root.join("anterior.md")).unwrap();
    work.save_note(&old.id, "nota anterior".into()).unwrap();
    fs::remove_file(root.join("anterior.md")).unwrap();
    let new = work.explorer_create(&root, "nuevo.md", false).unwrap().unwrap().document;
    assert_ne!(new.note_id, old.note_id);
    assert_eq!(new.note, "");
    let copy = work.explorer_duplicate(&root.join("nuevo.md"), "copia.md").unwrap();
    let reopened = work.explorer_open(&copy.path).unwrap();
    assert_ne!(reopened.note_id, old.note_id);
    assert_ne!(reopened.note_id, new.note_id);
    assert_eq!(reopened.note, "");
}

#[test]
fn renames_preserve_open_document_notes_and_recovery_after_restart() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("novela");
    let data = temp.path().join("data");
    fs::create_dir_all(root.join("Parte/Capítulo")).unwrap();
    fs::write(root.join("Parte/Capítulo/viejo.md"), b"original").unwrap();
    let mut work = Workspace::new(data.clone()).unwrap();
    let root = work.select_folder(&root).unwrap().roots.remove(0);
    let old = root.join("Parte/Capítulo/viejo.md");
    let doc = work.explorer_open(&old).unwrap();
    work.checkpoint(&doc.id, "borrador pendiente".into()).unwrap();
    work.save_note(&doc.id, "nota privada".into()).unwrap();
    let moved = work.explorer_rename(&old, "nuevo.md").unwrap();
    assert!(moved.warnings.is_empty(), "{:?}", moved.warnings);
    assert_eq!(moved.documents[0].id, doc.id);
    let moved = work.explorer_rename(&root.join("Parte"), "Parte nueva").unwrap();
    assert!(moved.warnings.is_empty(), "{:?}", moved.warnings);
    let path = root.join("Parte nueva/Capítulo/nuevo.md");
    assert_eq!(moved.documents[0].path, path);
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert_eq!(work.explorer_open(&path).unwrap().id, doc.id);
    drop(work);
    let mut work = Workspace::new(data).unwrap();
    let restored = work.restore().unwrap().remove(0);
    assert_eq!(restored.path.as_deref(), Some(path.as_path()));
    assert_eq!(restored.text, "borrador pendiente");
    assert_eq!(restored.note, "nota privada");
    assert_eq!(restored.note_id, doc.note_id);
    work.save(&restored.id, restored.text, None, None).unwrap();
    assert_eq!(fs::read(path).unwrap(), b"borrador pendiente");
}

#[test]
fn closing_folder_preserves_tabs_and_external_deletion_preserves_draft() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("novela");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("escena.md"), "texto").unwrap();
    let mut work = Workspace::new(temp.path().join("data")).unwrap();
    let root = work.select_folder(&root).unwrap().roots.remove(0);
    let path = root.join("escena.md");
    let doc = work.explorer_open(&path).unwrap();
    work.checkpoint(&doc.id, "pendiente".into()).unwrap();
    fs::remove_file(&path).unwrap();
    assert!(work.changed(&doc.id).unwrap());
    assert!(work.save(&doc.id, "pendiente".into(), None, None).is_err());
    work.remove_root(&root).unwrap();
    assert!(work.authorize_directory(&root).is_err());
    assert_eq!(work.folder_state().recents, [root]);
    assert_eq!(work.documents[&doc.id].text, "pendiente");
}

#[test]
fn listing_caps_large_directories_and_stops_when_canceled() {
    let temp = tempdir().unwrap();
    for number in 0..2_030 { fs::write(temp.path().join(format!("{number:04}.txt")), "").unwrap(); }
    let root = fs::canonicalize(temp.path()).unwrap();
    let listing = Workspace::directory_listing(&root, false, || false).unwrap();
    assert!(listing.truncated);
    assert_eq!(listing.entries.len(), 2_000);
    let visits = Cell::new(0);
    assert!(Workspace::directory_listing(&root, false, || {
        visits.set(visits.get() + 1);
        visits.get() == 3
    }).is_err());
    assert_eq!(visits.get(), 3);
}

#[test]
fn explorer_rejects_junctions_and_parent_traversal() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("novela");
    let outside = temp.path().join("afuera");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("privado.md"), "intacto").unwrap();
    let junction = root.join("enlace");
    let made = Command::new("cmd.exe").args(["/D", "/C", "mklink", "/J"]).arg(&junction).arg(&outside).output().unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    let mut work = Workspace::new(temp.path().join("data")).unwrap();
    let root = work.select_folder(&root).unwrap().roots.remove(0);
    assert!(Workspace::directory_listing(&root, true, || false).unwrap().entries.is_empty());
    assert!(Workspace::directory_listing(&root.join("enlace"), true, || false).is_err());
    assert!(work.explorer_open(&root.join("enlace/privado.md")).is_err());
    assert!(work.explorer_create(&root.join("enlace"), "escrito.md", false).is_err());
    assert!(work.explorer_duplicate(&root.join("enlace/privado.md"), "copia.md").is_err());
    assert!(work.explorer_rename(&root.join("enlace"), "movido").is_err());
    assert!(work.explorer_open(&root.join("../afuera/privado.md")).is_err());
    assert!(work.explorer_shell::<()>(&root.join("enlace"), true, |_,_| panic!("no debe invocar a Windows")).is_err());
    assert_eq!(fs::read(outside.join("privado.md")).unwrap(), b"intacto");
}
