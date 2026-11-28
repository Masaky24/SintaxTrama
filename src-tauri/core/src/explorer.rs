use super::{path_key, same_path, storage, title, Document, Entry, NoteIndex, SaveOutcome, Workspace};
use serde::Serialize;
use std::{fs::{self, File, Metadata}, path::{Component, Path, PathBuf}};

pub const WRITING_EXTENSIONS: &[&str] = &["md", "txt"];
pub const FUTURE_CODE_EXTENSIONS: &[&str] = &["html", "css", "js", "ts", "tsx", "jsx", "py", "java", "json", "xml"];
pub fn supports_document(path: &Path) -> bool {
    path.extension().and_then(|s| s.to_str()).is_some_and(|ext|
        WRITING_EXTENSIONS.iter().any(|choice| ext.eq_ignore_ascii_case(choice)))
}

const SHOWN_LIMIT: usize = 2_000;
const SCAN_LIMIT: usize = 12_000;
const RECENT_LIMIT: usize = 15;

#[derive(Serialize)]
pub struct DirectoryListing { pub entries: Vec<Entry>, pub truncated: bool }
#[derive(Serialize)]
pub struct FolderState { pub roots: Vec<PathBuf>, pub recents: Vec<PathBuf> }
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathChange {
    pub from: PathBuf, pub to: PathBuf, pub documents: Vec<RelocatedDocument>,
    pub folders: FolderState, pub warnings: Vec<String>,
}
#[derive(Serialize)]
pub struct RelocatedDocument { pub id: String, pub path: PathBuf, pub title: String }
#[derive(Serialize)]
pub struct CopyOutcome { pub path: PathBuf, pub warning: Option<String> }

fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)] {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))] { metadata.file_type().is_symlink() }
}

fn checked_name(name: &str) -> Result<&str, String> {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ["COM", "LPT"].iter().any(|prefix| stem.strip_prefix(prefix).is_some_and(|s|
            matches!(s, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")));
    if name.is_empty() || name.ends_with(['.', ' ']) || name.encode_utf16().count() > 255 || device
        || name.chars().any(|c| c.is_control() || "<>:\"/\\|?*".contains(c)) {
        return Err("El nombre no es válido en Windows.".into());
    }
    Ok(name)
}

// Prevent directory replacement while using path-based Win32 operations. Open
// reparse points themselves and reject them, including junctions and mount points.
fn pin(path: &Path, directory: bool) -> Result<File, String> {
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().read(true).access_mode(if directory { 0x80 } else { 0x80000000 })
            .share_mode(if directory { 3 } else { 1 }).custom_flags(0x02200000)
            .open(path).map_err(|e| e.to_string())?
    };
    #[cfg(not(windows))]
    let file = File::open(path).map_err(|e| e.to_string())?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if is_link(&metadata) || (directory && !metadata.is_dir()) || (!directory && !metadata.is_file()) {
        return Err("La ruta contiene un enlace o no tiene el tipo esperado.".into());
    }
    Ok(file)
}

fn pin_directories(path: &Path) -> Result<Vec<File>, String> {
    let ancestors = path.ancestors().filter(|p| p.is_absolute()).collect::<Vec<_>>();
    ancestors.into_iter().rev().map(|p| pin(p, true)).collect()
}

fn move_without_replace(from: &Path, to: &Path) -> Result<(), String> {
    #[cfg(windows)] {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
        let wide = |p: &Path| p.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<_>>();
        if unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), 0) } != 0 { return Ok(()); }
        Err(std::io::Error::last_os_error().to_string())
    }
    #[cfg(not(windows))] {
        let _ = (from, to);
        Err("Renombrar desde el explorador requiere Windows.".into())
    }
}

impl Workspace {
    fn recent_folder_paths(&self) -> Vec<PathBuf> {
        storage::read_limited(&self.data.join("folder-recents.json"), 256 * 1024).ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<PathBuf>>(&bytes).ok())
            .unwrap_or_else(|| self.roots.clone())
    }

    pub fn folder_state(&self) -> FolderState {
        FolderState { roots: self.roots.clone(), recents: self.recent_folder_paths() }
    }

    pub fn limit_explorer_to_one_root(&mut self) -> Result<(), String> {
        if self.roots.len() <= 1 { return Ok(()); }
        // Retain legacy roots as picker shortcuts, and restrict current authority
        // even if the preferences file is temporarily unwritable.
        let active = self.roots.last().unwrap().clone();
        let recents = self.recent_folder_paths();
        self.roots = vec![active];
        storage::atomic_private(&self.data.join("folder-recents.json"), &serde_json::to_vec(&recents).map_err(|e| e.to_string())?)?;
        storage::atomic_private(&self.data.join("folders.json"), &serde_json::to_vec(&self.roots).map_err(|e| e.to_string())?)
    }

    // A recent folder is a suggestion; the native picker grants access anew.
    pub fn recent_folder(&self, path: &Path) -> Option<PathBuf> {
        self.recent_folder_paths().into_iter().find(|p| same_path(p, path) && p.is_dir())
    }

    pub fn select_folder(&mut self, path: &Path) -> Result<FolderState, String> {
        let canonical = fs::canonicalize(path).map_err(|e| e.to_string())?;
        let _handles = pin_directories(&canonical)?;
        let mut recents = self.recent_folder_paths();
        recents.retain(|p| !same_path(p, &canonical));
        recents.insert(0, canonical.clone());
        recents.truncate(RECENT_LIMIT);
        storage::atomic_private(&self.data.join("folder-recents.json"), &serde_json::to_vec(&recents).map_err(|e| e.to_string())?)?;
        let roots = vec![canonical];
        storage::atomic_private(&self.data.join("folders.json"), &serde_json::to_vec(&roots).map_err(|e| e.to_string())?)?;
        self.roots = roots;
        Ok(FolderState { roots: self.roots.clone(), recents })
    }

    fn contained(&self, path: &Path) -> Result<(), String> {
        let relative = self.roots.iter().find_map(|root| path.strip_prefix(root).ok());
        if !path.is_absolute() || relative.is_none_or(|path| path.components().any(|c| match c {
            Component::Normal(part) => part.to_string_lossy().contains(':'),
            _ => true,
        })) {
            return Err("La ruta queda fuera de la carpeta autorizada.".into());
        }
        Ok(())
    }

    fn mutable_path(&self, path: &Path) -> Result<(), String> {
        let data = fs::canonicalize(&self.data).map_err(|e| e.to_string())?;
        #[cfg(windows)]
        let overlaps = {
            let (left, right) = (path_key(&data), path_key(path));
            left == right || left.starts_with(&(right.clone() + "\\")) || right.starts_with(&(left + "\\"))
        };
        #[cfg(not(windows))]
        let overlaps = data.starts_with(path) || path.starts_with(&data);
        if overlaps {
            return Err("Los datos internos de SintaxTrama están protegidos.".into());
        }
        Ok(())
    }

    pub fn authorize_directory(&self, path: &Path) -> Result<PathBuf, String> {
        self.contained(path)?;
        Ok(path.to_path_buf())
    }

    pub fn explorer_open(&mut self, path: &Path) -> Result<Document, String> {
        self.contained(path)?;
        let _parents = pin_directories(path.parent().ok_or("Ruta sin carpeta")?)?;
        let _source = pin(path, false)?;
        self.open(path)
    }

    pub fn directory_listing(path: &Path, show_all: bool, canceled: impl Fn() -> bool) -> Result<DirectoryListing, String> {
        let _handles = pin_directories(path)?;
        let mut entries = Vec::new();
        let mut truncated = false;
        let children = fs::read_dir(path).map_err(|e| e.to_string())?;
        for (index, entry) in children.enumerate() {
            if canceled() { return Err("Lectura cancelada.".into()); }
            if index == SCAN_LIMIT { truncated = true; break; }
            let entry = entry.map_err(|e| e.to_string())?;
            let child = entry.path();
            // On Windows file_type hides some directory reparse points.
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.to_string()),
            };
            if is_link(&metadata) { continue; }
            let directory = metadata.is_dir();
            let editable = metadata.is_file() && supports_document(&child);
            if directory || editable || (show_all && metadata.is_file()) {
                entries.push((!directory, title(&child).to_lowercase(), Entry {
                    path: child, title: entry.file_name().to_string_lossy().into_owned(), directory, editable,
                }));
            }
        }
        entries.sort_unstable_by(|a,b| (&a.0,&a.1,&a.2.title).cmp(&(&b.0,&b.1,&b.2.title)));
        truncated |= entries.len() > SHOWN_LIMIT;
        Ok(DirectoryListing { entries: entries.into_iter().take(SHOWN_LIMIT).map(|(_,_,e)| e).collect(), truncated })
    }

    pub fn explorer_create(&mut self, parent: &Path, name: &str, directory: bool) -> Result<Option<SaveOutcome>, String> {
        self.contained(parent)?;
        let _handles = pin_directories(parent)?;
        let target = parent.join(checked_name(name)?);
        self.mutable_path(&target)?;
        if directory {
            fs::create_dir(target).map_err(|e| e.to_string())?;
            return Ok(None);
        }
        if !supports_document(&target) { return Err("Crea un documento .md o .txt.".into()); }
        let doc = self.create();
        match self.save(&doc.id, String::new(), Some(target), None) {
            Ok(outcome) => Ok(Some(outcome)),
            Err(error) => { self.documents.remove(&doc.id); Err(error) }
        }
    }

    pub fn explorer_duplicate(&mut self, path: &Path, name: &str) -> Result<CopyOutcome, String> {
        self.contained(path)?;
        self.mutable_path(path)?;
        let parent = path.parent().ok_or("Ruta sin carpeta")?;
        let _handles = pin_directories(parent)?;
        let _source = pin(path, false)?;
        let target = parent.join(checked_name(name)?);
        self.mutable_path(&target)?;
        if !supports_document(path) || !supports_document(&target) {
            return Err("La copia debe ser un documento .md o .txt.".into());
        }
        let bytes = storage::read(path)?;
        storage::replace(&target, &bytes, None)?;
        let id = uuid::Uuid::new_v4().to_string();
        let warning = self.write_note(&id, "", 0)
            .and_then(|_| self.bind_note(&id, &target, &storage::hash(&bytes)))
            .err().map(|error| format!("La copia se creó, pero su identidad de notas no se pudo registrar: {error}"));
        Ok(CopyOutcome { path: target, warning })
    }

    pub fn explorer_rename(&mut self, from: &Path, name: &str) -> Result<PathChange, String> {
        self.contained(from)?;
        self.mutable_path(from)?;
        let parent = from.parent().ok_or("No se puede renombrar una unidad.")?;
        let _handles = pin_directories(parent)?;
        let metadata = fs::symlink_metadata(from).map_err(|e| e.to_string())?;
        if is_link(&metadata) { return Err("No se renombra un enlace.".into()); }
        let to = parent.join(checked_name(name)?);
        self.mutable_path(&to)?;
        if !metadata.is_dir() && (!supports_document(from) || !supports_document(&to)) {
            return Err("El archivo debe conservar un formato editable (.md o .txt).".into());
        }
        let relocated = |path: &Path| -> Option<PathBuf> {
            let relative = path.strip_prefix(from).ok()?;
            Some(if relative.as_os_str().is_empty() { to.clone() } else { to.join(relative) })
        };
        if from != to { move_without_replace(from, &to)?; }
        let mut warnings = Vec::new();
        let mut documents = Vec::new();
        for doc in self.documents.values_mut() {
            if let Some(path) = doc.path.as_deref().and_then(&relocated) {
                doc.title = title(&path);
                doc.path = Some(path.clone());
                documents.push(RelocatedDocument { id: doc.id.clone(), path, title: doc.title.clone() });
            }
        }
        for moved in &documents {
            let doc = &self.documents[&moved.id];
            if doc.text != doc.base_text || doc.recovered || doc.metadata_pending {
                if let Err(error) = self.write_recovery(&doc.id, doc) { warnings.push(format!("Recuperación de {}: {error}", doc.title)); }
            }
        }
        let moved_paths: std::collections::HashMap<_, _> = self.note_bindings.iter()
            .filter_map(|b| relocated(&b.path).map(|path| (path_key(&path), b.id.clone())))
            .collect();
        for binding in &mut self.note_bindings {
            if let Some(path) = relocated(&binding.path) { binding.path = path; }
        }
        // A previously indexed missing target must not take the moved file's notes.
        self.note_bindings.retain(|b| moved_paths.get(&path_key(&b.path)).is_none_or(|id| *id == b.id));
        for recent in &mut self.recents {
            if let Some(path) = relocated(&recent.path) { recent.title = title(&path); recent.path = path; }
        }
        for root in &mut self.roots { if let Some(path) = relocated(root) { *root = path; } }
        let recents = self.recent_folder_paths().into_iter().map(|p| relocated(&p).unwrap_or(p)).collect::<Vec<_>>();
        let mut persist = |file: &str, value: Result<Vec<u8>, serde_json::Error>| {
            if let Err(error) = value.map_err(|e| e.to_string()).and_then(|bytes| storage::atomic_private(&self.data.join(file), &bytes)) {
                warnings.push(format!("{file}: {error}"));
            }
        };
        if self.note_index_error.is_none() {
            persist("note-identities.json", serde_json::to_vec(&NoteIndex { version: 1, bindings: self.note_bindings.clone() }));
        }
        persist("recents.json", serde_json::to_vec(&self.recents));
        persist("folders.json", serde_json::to_vec(&self.roots));
        persist("folder-recents.json", serde_json::to_vec(&recents));
        Ok(PathChange { from: from.into(), to, documents, folders: FolderState { roots: self.roots.clone(), recents }, warnings })
    }

    pub fn explorer_shell<T>(&self, path: &Path, remove: bool, operation: impl FnOnce(bool, bool) -> Result<T, String>) -> Result<T, String> {
        self.contained(path)?;
        let parent = path.parent().unwrap_or(path);
        let _handles = pin_directories(parent)?;
        let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if is_link(&metadata) { return Err("No se opera sobre enlaces.".into()); }
        if remove {
            self.mutable_path(path)?;
            if self.roots.iter().any(|root| same_path(root, path)) {
                return Err("La raíz se puede cerrar, pero no enviar a la Papelera desde el editor.".into());
            }
            if !metadata.is_dir() && !supports_document(path) { return Err("Este archivo no es editable.".into()); }
        }
        let nonempty = remove && metadata.is_dir() && fs::read_dir(path).map_err(|e| e.to_string())?.next().transpose().map_err(|e| e.to_string())?.is_some();
        operation(metadata.is_dir(), nonempty)
    }
}
