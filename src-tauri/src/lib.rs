//! Studio desktop shell. A thin adapter: commands validate input, call `studio-core`,
//! spawn FFmpeg where needed, and return snapshots. No editing logic lives here.

mod agent;
mod attach;
mod bake_mode;
mod chat;
mod commands;
mod error;
mod filmstrip;
mod jobs;
mod luts;
mod menu;
mod peaks;
mod pictures;
mod preview;
mod recents;
mod review;
mod scene_protocol;
mod scenes;
mod state;
mod tools;
#[cfg(target_os = "macos")]
mod viewer;

use state::{Document, Jobs, ToolPolicy, Toolchain};

pub fn run() {
    // Decided before anything exists: a bake that was asked for badly says so on one
    // line and ends, with no window ever made.
    let bake = match bake_mode::from_args(std::env::args().skip(1)) {
        Ok(bake) => bake,
        Err(why) => {
            eprintln!("studio-app: {why}");
            std::process::exit(2);
        }
    };
    let mut context = tauri::generate_context!();
    if bake.is_some() {
        bake_mode::shrink_windows(context.config_mut());
    }
    let document = Document::new();
    let baking = bake.is_some();
    let project = bake.map(|(_, project)| project);
    if let Some(project) = &project {
        bake_mode::adopt(&document, project.clone());
    }
    tauri::Builder::default()
        // Scene scripts are untrusted: their page comes from here, with headers of ours.
        .register_uri_scheme_protocol(scene_protocol::SCHEME, scene_protocol::handler)
        .plugin(tauri_plugin_dialog::init())
        .manage(document)
        .manage(bake_mode::BakeMode::new(baking))
        .manage(Jobs::new())
        .manage(ToolPolicy::new())
        .manage(Toolchain::new())
        .manage(scenes::Bakes::new())
        .setup(move |app| {
            use tauri::Manager;
            studio_core::export::managed::set_bundled_worker(&app.path().resource_dir()?);
            if let Some(project) = &project {
                // A guest: no menu, no socket, nothing a person would notice.
                bake_mode::be_a_guest(app);
                bake_mode::watch(app.handle(), project);
                return Ok(());
            }
            if menu::wanted() {
                menu::install(app.handle())?;
            }
            // A client in another process can drive whatever project this window has
            // open, rather than waiting for it to be closed.
            attach::start(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            bake_mode::bake_mode,
            bake_mode::bake_done,
            commands::session_snapshot,
            commands::tools_status,
            commands::project_new,
            commands::project_open,
            commands::project_save,
            commands::project_close,
            commands::recents_list,
            commands::recents_forget,
            commands::edit,
            commands::edit_all,
            commands::undo,
            commands::redo,
            commands::media_import,
            peaks::media_peaks,
            filmstrip::media_filmstrip,
            filmstrip::clip_graded_thumb,
            commands::export_interchange,
            commands::export_package,
            commands::render_start,
            commands::render_cancel,
            commands::media_make_proxy,
            commands::media_source_encoding,
            commands::viewer_exact_frame,
            commands::lut_digest,
            luts::lut_library,
            luts::lut_folder,
            luts::lut_reveal,
            commands::native_menu_active,
            commands::viewer_set_rect,
            commands::viewer_sync,
            commands::viewer_table,
            commands::viewer_draft_table,
            commands::viewer_scopes,
            commands::viewer_node_thumbs,
            commands::font_families,
            review::viewer_review,
            commands::viewer_set_hidden,
            commands::viewer_set_overlay,
            commands::viewer_play,
            commands::viewer_pause,
            commands::viewer_seek,
            scenes::scene_bakes,
            scenes::scene_bake_begin,
            scenes::scene_bake_frame,
            scenes::scene_bake_finish,
            scenes::scene_bake_cancel,
            scenes::scene_script_keys,
            scenes::scene_script_report,
            agent::agent_list_tools,
            agent::agent_tool_settings,
            agent::agent_set_tool_enabled,
            agent::agent_call_tool,
            agent::pane_call_tool,
            chat::chat_status,
            chat::chat_sign_in,
            chat::chat_sign_out,
            chat::chat_send,
            chat::chat_approve,
            chat::chat_reset,
            chat::chat_models,
            chat::chat_settings,
            chat::chat_set_settings,
        ])
        .run(context)
        .expect("error while running Studio");
}
