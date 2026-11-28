use super::{task, Shared};
use editor_md_core::{CopyOutcome, DirectoryListing, Document, PathChange, SaveOutcome, Workspace};
use std::{path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}}};
use tauri::State;

#[derive(Default)]
pub(super) struct ListingQueue {
    generation: Arc<AtomicU64>,
    worker: Arc<Mutex<()>>,
}

async fn mutation<T: Send + 'static>(state: &State<'_, Shared>, queue: &ListingQueue,
    action: impl FnOnce(&mut Workspace) -> Result<T, String> + Send + 'static) -> Result<T, String> {
    queue.generation.fetch_or(1, Ordering::Relaxed);
    let worker = queue.worker.clone();
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _worker = worker.lock().map_err(|_| "No se pudo reservar el explorador.")?;
        let mut workspace = state.lock().map_err(|_| "El motor de archivos no está disponible")?;
        action(&mut workspace)
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub(super) fn cancel_folder_listing(queue: State<'_, ListingQueue>, request: u64) {
    if let Some(ticket) = request.checked_mul(2) {
        queue.generation.fetch_max(ticket | 1, Ordering::Relaxed);
    }
}

#[tauri::command]
pub(super) async fn list_folder(state: State<'_, Shared>, queue: State<'_, ListingQueue>, path: PathBuf, show_all: bool, request: u64) -> Result<DirectoryListing, String> {
    let generation = queue.generation.clone();
    let ticket = request.checked_mul(2).ok_or("Identificador de lectura inválido.")?;
    generation.fetch_max(ticket, Ordering::Relaxed);
    let worker = queue.worker.clone();
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _worker = worker.lock().map_err(|_| "No se pudo iniciar la lectura.")?;
        let canceled = || generation.load(Ordering::Relaxed) != ticket;
        if canceled() { return Err("Lectura cancelada.".into()); }
        let path = state.lock().map_err(|_| "El motor de archivos no está disponible")?.authorize_directory(&path)?;
        Workspace::directory_listing(&path, show_all, canceled)
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub(super) async fn explorer_open(state: State<'_, Shared>, path: PathBuf) -> Result<Document, String> {
    task(&state, move |w| w.explorer_open(&path)).await
}

#[tauri::command]
pub(super) async fn explorer_create(state: State<'_, Shared>, parent: PathBuf, name: String, directory: bool) -> Result<Option<SaveOutcome>, String> {
    task(&state, move |w| w.explorer_create(&parent, &name, directory)).await
}

#[tauri::command]
pub(super) async fn explorer_duplicate(state: State<'_, Shared>, path: PathBuf, name: String) -> Result<CopyOutcome, String> {
    task(&state, move |w| w.explorer_duplicate(&path, &name)).await
}

#[tauri::command]
pub(super) async fn explorer_rename(state: State<'_, Shared>, queue: State<'_, ListingQueue>, path: PathBuf, name: String) -> Result<PathChange, String> {
    mutation(&state, &queue, move |w| w.explorer_rename(&path, &name)).await
}

#[tauri::command]
pub(super) async fn explorer_reveal(state: State<'_, Shared>, path: PathBuf) -> Result<(), String> {
    task(&state, move |w| w.explorer_shell(&path, false, |_, _| shell::reveal(&path))).await
}

#[tauri::command]
pub(super) async fn explorer_remove(state: State<'_, Shared>, queue: State<'_, ListingQueue>, path: PathBuf) -> Result<bool, String> {
    let candidate = path.clone();
    let (directory, nonempty) = task(&state, move |w| w.explorer_shell(&candidate, true, |d,n| Ok((d,n)))).await?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let warning = if nonempty { "\nLa carpeta contiene elementos. Se enviarán junto con ella." } else { "" };
    let answer = rfd::AsyncMessageDialog::new().set_title("Enviar a la Papelera")
        .set_description(format!("¿Enviar {} «{name}» a la Papelera?{warning}", if directory { "la carpeta" } else { "el archivo" }))
        .set_level(rfd::MessageLevel::Warning).set_buttons(rfd::MessageButtons::YesNo).show().await;
    if answer != rfd::MessageDialogResult::Yes { return Ok(false); }
    mutation(&state, &queue, move |w| w.explorer_shell(&path, true, |d,n| {
        if d != directory || (n && !nonempty) { return Err("El elemento cambió. Revísalo antes de eliminarlo.".into()); }
        shell::recycle(&path)
    })).await
}

#[cfg(windows)]
mod shell {
    use super::Path;
    use std::os::windows::ffi::OsStrExt;
    use windows::{core::{PCWSTR, HRESULT}, Win32::{Foundation::RPC_E_CHANGED_MODE, System::Com::*, UI::Shell::*}};

    struct Apartment(bool);
    impl Drop for Apartment {
        fn drop(&mut self) { if self.0 { unsafe { CoUninitialize(); } } }
    }
    fn apartment() -> Result<Apartment, String> {
        let status = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if status != RPC_E_CHANGED_MODE { status.ok().map_err(|e| e.to_string())?; }
        Ok(Apartment(status.is_ok()))
    }

    fn shell_path(path: &Path) -> Vec<u16> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        let unc: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
        let verbatim: Vec<u16> = r"\\?\".encode_utf16().collect();
        if let Some(rest) = wide.strip_prefix(unc.as_slice()) {
            return [92, 92].into_iter().chain(rest.iter().copied()).chain(Some(0)).collect();
        }
        wide.strip_prefix(verbatim.as_slice()).unwrap_or(&wide).iter().copied().chain(Some(0)).collect()
    }

    pub fn reveal(path: &Path) -> Result<(), String> {
        let _apartment = apartment()?;
        let path = shell_path(path);
        unsafe {
            let mut item = std::ptr::null_mut();
            SHParseDisplayName(PCWSTR(path.as_ptr()), None, &mut item, 0, None).map_err(|e| e.to_string())?;
            let result = SHOpenFolderAndSelectItems(item, None, 0);
            CoTaskMemFree(Some(item.cast()));
            result.map_err(|e| e.to_string())
        }
    }

    pub fn recycle(path: &Path) -> Result<bool, String> {
        let _apartment = apartment()?;
        let path = shell_path(path);
        unsafe {
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None).map_err(|e| e.to_string())?;
            let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
            operation.SetOperationFlags(FOFX_RECYCLEONDELETE | FOF_WANTNUKEWARNING | FOF_NO_CONNECTED_ELEMENTS).map_err(|e| e.to_string())?;
            operation.DeleteItem(&item, None).map_err(|e| e.to_string())?;
            if let Err(error) = operation.PerformOperations() {
                if error.code() == HRESULT::from_win32(1223) { return Ok(false); }
                return Err(error.to_string());
            }
            Ok(!operation.GetAnyOperationsAborted().map_err(|e| e.to_string())?.as_bool())
        }
    }
}

#[cfg(not(windows))]
mod shell {
    use super::Path;
    pub fn reveal(_: &Path) -> Result<(), String> { Err("Requiere el Explorador de Windows.".into()) }
    pub fn recycle(_: &Path) -> Result<bool, String> { Err("Requiere la Papelera de Windows.".into()) }
}
