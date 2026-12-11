use std::{cell::RefCell, path::PathBuf, rc::Rc};

use slint::ComponentHandle;

use crate::{i18n::Localizer, model_download::ModelDownload};

use super::{Editor, Runtime, error_messages};

pub(super) fn connect_model_download(
    editor: &Editor,
    runtime: Rc<RefCell<Runtime>>,
    destination: PathBuf,
    localizer: &Rc<Localizer>,
) {
    editor.set_model_setup_required(true);
    editor.set_model_status(localizer.text("model-download-invitation").into());
    let editor_ref = editor.as_weak();
    let localizer = Rc::clone(localizer);
    editor.on_download_model(move || {
        let Some(editor) = editor_ref.upgrade() else {
            return;
        };
        let mut runtime = runtime.borrow_mut();
        if runtime.download.is_some() {
            return;
        }
        match ModelDownload::start(destination.clone()) {
            Ok(download) => {
                runtime.download = Some(download);
                log::info!("model_download_started");
                editor.set_download_progress(0.0);
                editor.set_downloading_model(true);
                editor.set_model_status(localizer.text("model-downloading").into());
            }
            Err(error) => {
                log::warn!(
                    "model_download_failed error=worker_start kind={:?}",
                    error.kind()
                );
                editor.set_model_status(localizer.text("model-download-start-failed").into());
            }
        }
    });
}

pub(super) fn poll_download(
    editor: &Editor,
    download: &mut Option<ModelDownload>,
    localizer: &Localizer,
) -> Option<PathBuf> {
    let active_download = download.as_ref()?;
    let progress = active_download.progress();
    if editor.get_download_progress() < 1.0 && progress >= 1.0 {
        editor.set_model_status(localizer.text("model-verifying").into());
    }
    editor.set_download_progress(progress);
    if !active_download.is_finished() {
        return None;
    }
    let download = download.take()?;
    editor.set_downloading_model(false);
    match download.finish() {
        Ok(path) => {
            log::info!("model_download_completed");
            Some(path)
        }
        Err(error) => {
            log::warn!("model_download_failed error={}", error.category());
            editor.set_model_status(error_messages::download_error(error, localizer).into());
            None
        }
    }
}
