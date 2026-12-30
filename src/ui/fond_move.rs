//! Preferences → Fond folder: move the data file into the shared Fond folder
//! (`Documents/fond-<name>/Skrizhal/cv-elements.yaml`), or switch back to the old file.
//!
//! Moving in copies the one file and checks it byte for byte (fond-backup's
//! `move_file_in`); the old file and its history are left as they are. Moving back only points
//! Skrizhal at the old file again, so nothing is ever deleted either way. The Fond folder backs
//! itself up through the other Fond apps; Skrizhal only commits its own file there.

use std::path::{Path, PathBuf};

use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use super::state::{ChangeCallback, SharedState};
use crate::config::Config;
use crate::git_backup;

/// A path as people see it: `~/Documents/…` for their own home.
fn shown(path: &Path) -> String {
    match std::env::var_os("HOME").map(PathBuf::from) {
        Some(home) => match path.strip_prefix(&home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        },
        None => path.display().to_string(),
    }
}

fn profile() -> Option<fond_backup::Profile> {
    fond_backup::Profile::load(&fond_backup::fond_dir()?)
        .ok()
        .flatten()
}

fn remember(path: &Path) {
    let mut cfg = Config::load();
    cfg.data_path = path.to_path_buf();
    let _ = cfg.save();
}

/// The Fond folder group, or `None` until a Fond name exists (chosen in Porog).
pub fn group(
    window: &adw::PreferencesWindow,
    state: &SharedState,
    on_change: &ChangeCallback,
    path_row: &adw::ActionRow,
) -> Option<adw::PreferencesGroup> {
    let profile = profile()?;
    let data_path = state.borrow().data_path.clone();
    let in_fond = git_backup::fond_folder_of(&data_path).is_some();
    let target = profile.folder.join(git_backup::FOND_APP).join(
        data_path
            .file_name()
            .unwrap_or_else(|| "cv-elements.yaml".as_ref()),
    );

    let group = adw::PreferencesGroup::builder()
        .title("Fond Folder")
        .build();
    let row = adw::ActionRow::builder()
        .title("Your Fond folder")
        .subtitle_lines(0)
        .build();
    let old = profile.moved_from.get(git_backup::FOND_APP).cloned();
    let button = if in_fond {
        row.set_subtitle(&format!(
            "Your CV elements are in {}, with your other Fond work, which backs itself up \
             to one private repository.",
            shown(&data_path)
        ));
        let b = gtk4::Button::with_label("Use Old File Again");
        b.set_sensitive(old.is_some());
        b
    } else {
        row.set_subtitle(&format!(
            "Keep your CV elements in {} with your other Fond work, backed up to one private \
             repository, {}. The file is copied and checked; the old file and its history \
             stay as they are.",
            shown(&target),
            profile.repo_name()
        ));
        let b = gtk4::Button::with_label("Move Into Fond Folder");
        b.add_css_class("suggested-action");
        b
    };
    button.set_valign(gtk4::Align::Center);
    row.add_suffix(&button);
    group.add(&row);

    let window = window.clone();
    let state = state.clone();
    let on_change = on_change.clone();
    let path_row = path_row.clone();
    button.connect_clicked(move |button| {
        if in_fond {
            ask_back(&window, &state, &on_change, &path_row, button, old.clone());
        } else {
            ask_in(
                &window,
                &state,
                &on_change,
                &path_row,
                button,
                target.clone(),
            );
        }
    });
    Some(group)
}

fn toast(window: &adw::PreferencesWindow, text: &str) {
    window.add_toast(adw::Toast::new(text));
}

#[allow(deprecated)]
fn ask_in(
    window: &adw::PreferencesWindow,
    state: &SharedState,
    on_change: &ChangeCallback,
    path_row: &adw::ActionRow,
    button: &gtk4::Button,
    target: PathBuf,
) {
    let old = state.borrow().data_path.clone();
    let ask = adw::MessageDialog::new(
        Some(window),
        Some("Move your CV elements into your Fond folder?"),
        Some(&format!(
            "Skrizhal copies {} into {}, checks it, and works from there. The old file is not \
             changed or deleted.",
            shown(&old),
            shown(&target)
        )),
    );
    ask.add_response("cancel", "Cancel");
    ask.add_response("move", "Move");
    ask.set_response_appearance("move", adw::ResponseAppearance::Suggested);
    ask.set_default_response(Some("move"));
    ask.set_close_response("cancel");

    let window = window.clone();
    let state = state.clone();
    let on_change = on_change.clone();
    let path_row = path_row.clone();
    let button = button.clone();
    ask.connect_response(None, move |ask, response| {
        ask.close();
        if response != "move" {
            return;
        }
        match move_in(&state, &old) {
            Ok(new) => {
                remember(&new);
                path_row.set_subtitle(&new.display().to_string());
                button.set_sensitive(false);
                on_change(None);
                toast(
                    &window,
                    &format!("Your CV elements are now in {}", shown(&new)),
                );
            }
            Err(e) => toast(&window, &format!("Nothing was moved: {e}")),
        }
    });
    ask.present();
}

/// Save what's open, record it in the old file's history if it has one, then copy it in.
fn move_in(state: &SharedState, old: &Path) -> Result<PathBuf, String> {
    let fond_dir = fond_backup::fond_dir().ok_or("there's no home folder")?;
    if !old.is_file() {
        return Err(format!("there's no file at {} yet", shown(old)));
    }
    super::state::persist(state)?;
    if git_backup::is_repo(old) {
        git_backup::commit(
            old,
            "Last Skrizhal snapshot before moving into the Fond folder",
        )?;
    }
    let dir = old.parent().ok_or("the file has no folder")?;
    let author = git_backup::author(dir)?;
    let moved =
        fond_backup::move_file_in(&fond_dir, git_backup::FOND_APP, old, &author).map_err(|e| {
            match e {
                fond_backup::BackupError::TargetNotEmpty(p) => format!(
                    "{} is already there, from an earlier move; nothing was copied over it",
                    shown(&p)
                ),
                fond_backup::BackupError::ChangedInBoth(_) => {
                    "your CV elements changed both here and in the Fond folder's copy since the \
                     move. Nothing was copied; make the two the same, then try again"
                        .to_string()
                }
                fond_backup::BackupError::FolderMissing(p) => format!(
                    "your Fond folder isn't at {} any more; Skrizhal won't make a new one in its \
                 place",
                    shown(&p)
                ),
                other => other.to_string(),
            }
        })?;
    let new = moved
        .dir
        .join(old.file_name().ok_or("the file has no name")?);
    super::state::set_data_path(state, new.clone());
    super::state::reload(state)?;
    Ok(new)
}

#[allow(deprecated)]
fn ask_back(
    window: &adw::PreferencesWindow,
    state: &SharedState,
    on_change: &ChangeCallback,
    path_row: &adw::ActionRow,
    button: &gtk4::Button,
    old: Option<PathBuf>,
) {
    let Some(old) = old else { return };
    let ask = adw::MessageDialog::new(
        Some(window),
        Some("Use the old file again?"),
        Some(&format!(
            "Skrizhal switches back to {}. Changes made in the Fond folder since the move stay \
             there and aren't copied back. Nothing is deleted.",
            shown(&old)
        )),
    );
    ask.add_response("cancel", "Cancel");
    ask.add_response("back", "Use Old File");
    ask.set_default_response(Some("cancel"));
    ask.set_close_response("cancel");

    let window = window.clone();
    let state = state.clone();
    let on_change = on_change.clone();
    let path_row = path_row.clone();
    let button = button.clone();
    ask.connect_response(None, move |ask, response| {
        ask.close();
        if response != "back" {
            return;
        }
        let result = (|| -> Result<PathBuf, String> {
            if !old.is_file() {
                return Err(format!("the old file isn't at {} any more", shown(&old)));
            }
            super::state::persist(&state)?;
            let fond_dir = fond_backup::fond_dir().ok_or("there's no home folder")?;
            fond_backup::move_app_back(&fond_dir, git_backup::FOND_APP)
                .map_err(|e| e.to_string())?;
            super::state::set_data_path(&state, old.clone());
            super::state::reload(&state)?;
            Ok(old.clone())
        })();
        match result {
            Ok(path) => {
                remember(&path);
                path_row.set_subtitle(&path.display().to_string());
                button.set_sensitive(false);
                on_change(None);
                toast(&window, &format!("Back to {}", shown(&path)));
            }
            Err(e) => toast(&window, &format!("Couldn't switch back: {e}")),
        }
    });
    ask.present();
}
