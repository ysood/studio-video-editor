//! The AVFoundation engine: the one implementation of [`Preview`] there is (ADR-0003).
//!
//! Every method here does the same two things. It gets onto the main thread, because
//! AppKit and AVFoundation answer nowhere else, and it hands plain data to `viewer`,
//! which is the only module in the workspace allowed to write `unsafe`. The rules about
//! what should be shown are not here: they are in the commands, which is why this file
//! is short for the amount it drives.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, WebviewWindow};

use super::{Overlay, PlayerFrame, Preview, Rect, Shown, Table};
use crate::viewer;

pub struct Avf;

/// The composition the surface is showing. A rebuild takes a moment on the main thread,
/// and an edit may have landed while one was waiting its turn there, so a rebuild that
/// is no longer the newest is dropped rather than shown.
static SHOWN: AtomicU64 = AtomicU64::new(0);

/// The table file the player is wearing, so the same one is not laid twice: wearing a
/// table means reading and uploading it. A draft leaves this unknown, because the
/// picture is then wearing numbers rather than a file, so the next file is laid
/// whatever it is.
static WORN: Mutex<Option<Option<std::path::PathBuf>>> = Mutex::new(None);

impl Preview for Avf {
    fn set_rect(&self, window: &WebviewWindow, rect: Rect) {
        let _ = window.with_webview(move |webview| {
            viewer::set_rect(webview.ns_window(), rect.x, rect.y, rect.width, rect.height);
        });
    }

    fn set_hidden(&self, window: &WebviewWindow, hidden: bool) {
        let _ = window.with_webview(move |webview| {
            viewer::set_hidden(webview.ns_window(), hidden);
        });
    }

    fn play(&self, window: &WebviewWindow) {
        let _ = window.with_webview(|webview| viewer::play(webview.ns_window()));
    }

    fn pause(&self, window: &WebviewWindow) {
        let _ = window.with_webview(|webview| viewer::pause(webview.ns_window()));
    }

    fn seek(&self, window: &WebviewWindow, micros: i64) {
        let _ = window.with_webview(move |webview| {
            viewer::seek(webview.ns_window(), micros);
        });
    }

    fn show(&self, window: &WebviewWindow, app: &AppHandle, shown: Shown) {
        let generation = SHOWN.fetch_add(1, Ordering::SeqCst) + 1;
        let Shown {
            segments,
            canvas,
            at_us,
            review,
        } = shown;
        // Reading the files is slow and does not need the main thread, so it happens
        // before getting onto it; a review plays one file and needs none of it.
        let assets = if review.is_none() {
            viewer::prepare_assets(&segments)
        } else {
            Default::default()
        };
        let time_app = app.clone();
        let pointer_app = app.clone();
        let _ = window.with_webview(move |webview| {
            if SHOWN.load(Ordering::SeqCst) != generation {
                return;
            }
            let ns_window = webview.ns_window();
            match review {
                Some(path) => viewer::set_review(ns_window, &path.to_string_lossy(), at_us),
                None => viewer::set_segments(ns_window, &assets, &segments, canvas, at_us),
            }
            // The first show installs the player clock. AVFoundation owns playback
            // time; the UI follows it rather than running a clock of its own.
            viewer::observe_time(ns_window, move |micros| {
                let _ = time_app.emit("viewer://time", micros);
            });
            // And the mouse, for the same reason: the surface is above the webview, so
            // nothing over the picture is heard unless it is reported (ADR-0006).
            viewer::watch_pointer(ns_window, move |pointer| {
                let _ = pointer_app.emit("viewer://pointer", crate::commands::pointer(pointer));
            });
        });
    }

    fn set_overlay(&self, window: &WebviewWindow, overlay: Option<Overlay>) {
        let _ = window.with_webview(move |webview| {
            viewer::set_overlay(webview.ns_window(), overlay);
        });
    }

    fn set_still(&self, window: &WebviewWindow, token: u64, path: Option<String>) {
        let _ = window.with_webview(move |webview| {
            // Asked again here: a newer request may have come in while this one waited
            // its turn on the main thread.
            if super::stills().is(token) {
                viewer::set_still(webview.ns_window(), path);
            }
        });
    }

    fn set_table(&self, window: &WebviewWindow, asked: u64, table: Table) {
        let _ = window.with_webview(move |webview| {
            if !super::tables().is(asked) {
                return;
            }
            let Ok(mut worn) = WORN.lock() else {
                return;
            };
            match table {
                Table::File(file) => {
                    if worn.as_ref() == Some(&file) {
                        return;
                    }
                    viewer::set_table(
                        webview.ns_window(),
                        file.as_ref().map(|path| path.display().to_string()),
                    );
                    *worn = Some(file);
                }
                Table::Draft { size, values } => {
                    viewer::set_table_values(webview.ns_window(), size, values);
                    *worn = None;
                }
            }
        });
    }

    fn frame(&self, window: &WebviewWindow) -> Option<PlayerFrame> {
        let (send, receive) = std::sync::mpsc::channel();
        window
            .with_webview(move |webview| {
                let _ = send.send(viewer::frame(webview.ns_window()));
            })
            .ok()?;
        receive
            .recv_timeout(std::time::Duration::from_millis(500))
            .ok()
            .flatten()
    }

    fn font_families(&self, app: &AppHandle) -> Vec<String> {
        // The font manager answers on the main thread only.
        let (send, receive) = std::sync::mpsc::channel();
        let _ = app.run_on_main_thread(move || {
            if let Some(mtm) = objc2::MainThreadMarker::new() {
                let _ = send.send(viewer::font_families(mtm));
            }
        });
        receive
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap_or_default()
    }
}
