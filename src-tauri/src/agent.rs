//! The tool catalogue, reachable from inside the app.
//!
//! Everything this exposes comes from `studio-agent`, so the pane in the window, the
//! assistant and a caller in another process are offered the same list built from the
//! same definitions, and nothing is described twice.
//!
//! An edit made here goes through the same session, the same validation and the same
//! undo stack as one made by clicking, because it is the same command. What this adds
//! is the two things only the shell has: a [`Host`] that can reach the disk and FFmpeg,
//! and the person's own choice of which tools are switched on.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use studio_agent::host::ImportFailure as AgentFailure;
use studio_agent::{Host, JobStatus, Policy, Surface, Tool, ToolError, ToolErrorCode};
use studio_core::export::package::PackagePlan;
use studio_core::export::render::RenderPlan;
use studio_core::ids::MediaId;
use studio_core::model::{MediaAsset, Project};
use studio_core::scene::bake::{BakeKey, Baked};
use tauri::{AppHandle, Manager, State};
use ts_rs::TS;

use crate::commands::{allow_media, probe_file, reply_as, Source};
use crate::jobs;
use crate::state::{Document, Jobs, Snapshot, ToolPolicy, Toolchain};

/// What came back, and the document if it changed.
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AgentReply {
    /// The answer to a question, or what an edit did.
    #[ts(type = "unknown")]
    pub result: Value,
    /// Present only when the document changed, so the window can show the result of an
    /// edit without asking for it again.
    pub snapshot: Option<Snapshot>,
}

/// One tool, and whether it is switched on. What a settings page lists.
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ToolSetting {
    pub tool: Tool,
    pub enabled: bool,
}

// ---------------------------------------------------------------------------
// Which tools are switched on
// ---------------------------------------------------------------------------

/// The stored choice. Only the two lists are kept: the surface is a fact about who is
/// calling, not a preference, and is supplied when the policy is built.
#[derive(Debug, Default, Serialize, Deserialize)]
struct StoredPolicy {
    version: u32,
    also: Vec<String>,
    except: Vec<String>,
}

const POLICY_VERSION: u32 = 1;

fn policy_file(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_config_dir().ok()?.join("agent-tools.json"))
}

/// A file that does not parse is read as no choice having been made, which gives the
/// default list. That can offer a tool somebody had switched off, so the file is left
/// where it is for a person to look at rather than replaced, and is only written again
/// when they next change a setting.
fn read_policy(app: &AppHandle) -> Policy {
    // Everything the window can offer, until somebody switches a tool off. A tool that
    // is not offered is a capability an agent has to be told about in prose instead,
    // and the settings page is where it gets taken away.
    let mut policy = Policy::everything(Surface::InApp);
    let stored = policy_file(app)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<StoredPolicy>(&text).ok());
    if let Some(stored) = stored.filter(|s| s.version == POLICY_VERSION) {
        // The stored choice is read against everything being on: a tool somebody
        // switched off stays off, and one they switched on when the default list was
        // short is on anyway.
        policy.also.extend(stored.also);
        policy.except = stored.except;
    }
    policy
}

fn write_policy(app: &AppHandle, policy: &Policy) -> std::io::Result<()> {
    let Some(path) = policy_file(app) else {
        return Ok(());
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let stored = StoredPolicy {
        version: POLICY_VERSION,
        also: policy.also.clone(),
        except: policy.except.clone(),
    };
    let text = serde_json::to_string_pretty(&stored).unwrap_or_default();
    // Beside the target and renamed, so a crash mid-write cannot leave half a file.
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, &path)
}

/// What a tool call can reach beyond the document: the job it may start and the
/// external tools it runs.
///
/// Taken together because `Host` is defined by needing all three, and apart from
/// everything else for the same reason: a command that only reads the document still
/// asks for the document alone.
#[derive(Clone, Copy)]
pub struct Reach<'a> {
    pub document: &'a Document,
    pub jobs: &'a Jobs,
    pub toolchain: &'a Toolchain,
}

/// Which tools are in play, as the person last left them.
pub fn policy(app: &AppHandle, policy: &ToolPolicy) -> Policy {
    let mut slot = policy.0.lock().unwrap_or_else(|e| e.into_inner());
    slot.get_or_insert_with(|| read_policy(app)).clone()
}

fn settings(policy: &Policy) -> Vec<ToolSetting> {
    studio_agent::catalogue()
        .into_iter()
        // What can never be offered in the app is not a setting.
        .filter(|tool| tool.available_on(Surface::InApp))
        .map(|tool| ToolSetting {
            enabled: policy.allows(&tool),
            tool,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// What this process can do beyond the document
// ---------------------------------------------------------------------------

struct Shell<'a> {
    app: &'a AppHandle,
    reach: Reach<'a>,
    offline: Vec<MediaId>,
}

fn refused(error: crate::error::CommandError) -> ToolError {
    let code = match error.code {
        crate::error::ErrorCode::Busy => ToolErrorCode::Busy,
        _ => ToolErrorCode::Host,
    };
    let out = ToolError::new(code, error.message, 0);
    if code == ToolErrorCode::Busy {
        out.retryable()
    } else {
        out
    }
}

impl Host for Shell<'_> {
    fn baked_scene(&self, key: &BakeKey) -> Option<Baked> {
        crate::scenes::find(key)
    }

    fn probe(&self, paths: &[String]) -> Result<(Vec<MediaAsset>, Vec<AgentFailure>), ToolError> {
        let ffprobe = self.reach.toolchain.ffprobe().ok_or_else(|| {
            ToolError::host(
                "ffprobe was not found. Install FFmpeg (brew install ffmpeg).",
                0,
            )
            .with_remedy("install FFmpeg, then try again")
        })?;
        let mut assets = Vec::new();
        let mut failed = Vec::new();
        for path in paths {
            match probe_file(&ffprobe, path) {
                Ok(asset) => assets.push(asset),
                Err(e) => failed.push(AgentFailure {
                    path: path.clone(),
                    reason: e.message,
                }),
            }
        }
        Ok((assets, failed))
    }

    fn offline(&self) -> Vec<MediaId> {
        self.offline.clone()
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    /// The person's own folders, mounted volumes and the temporary folder: where a
    /// video is ever saved. Not the rest of the disk, which a path written by a model
    /// has no business reaching.
    fn writable(&self, path: &Path) -> Result<(), String> {
        let mut roots = vec![PathBuf::from("/Volumes"), std::env::temp_dir()];
        if let Ok(home) = self.app.path().home_dir() {
            roots.push(home);
        }
        if studio_agent::host::inside(path, &roots) {
            Ok(())
        } else {
            Err(
                "exports go in your home folder, on a mounted volume, or in a folder that exists"
                    .into(),
            )
        }
    }

    fn start_render(&self, plan: RenderPlan, output: &Path) -> Result<(), ToolError> {
        jobs::start_render(
            self.app,
            self.reach.jobs,
            self.reach.toolchain,
            plan,
            output.to_path_buf(),
        )
        .map_err(refused)
    }

    fn write_text(&self, path: &Path, contents: &str) -> Result<(), ToolError> {
        std::fs::write(path, contents).map_err(|e| {
            ToolError::host(format!("could not write {}: {e}", path.display()), 0)
                .with_remedy("check the folder exists and can be written to")
        })
    }

    fn start_package(&self, original: &Project, plan: PackagePlan) -> Result<(), ToolError> {
        jobs::start_package(self.app, self.reach.jobs, original.clone(), plan).map_err(refused)
    }

    fn job(&self) -> JobStatus {
        jobs::status(self.reach.jobs)
    }

    fn cancel_job(&self) -> bool {
        jobs::cancel(self.reach.jobs)
    }

    fn render_still(&self, plan: &RenderPlan) -> Result<(), ToolError> {
        let ffmpeg = self
            .reach
            .toolchain
            .ffmpeg()
            .ok_or_else(|| ToolError::host("ffmpeg was not found", 0))?;
        let mut command = plan
            .command(&ffmpeg)
            .map_err(|e| ToolError::host(e.to_string(), 0))?;
        let (ok, text) =
            studio_agent::host::run_prepared(&mut command, studio_agent::host::SHORT_JOB_LIMIT)
                .map_err(|e| ToolError::host(e.to_string(), 0))?;
        if !ok {
            return Err(ToolError::host(format!("still render failed: {text}"), 0));
        }
        Ok(())
    }

    fn ffmpeg(&self, args: &[String]) -> Result<String, ToolError> {
        let ffmpeg = self.reach.toolchain.ffmpeg().ok_or_else(|| {
            ToolError::host(
                "ffmpeg was not found. Install FFmpeg (brew install ffmpeg).",
                0,
            )
            .with_remedy("install FFmpeg, then try again")
        })?;
        // The analysis filters report on stderr, and the null muxer writes nothing to
        // stdout, so the two together are everything there is to read.
        let (ok, text) = studio_agent::host::run_bounded(
            Command::new(ffmpeg).args(args),
            studio_agent::host::SHORT_JOB_LIMIT,
        )
        .map_err(|e| ToolError::host(format!("ffmpeg did not finish: {e}"), 0))?;
        if !ok {
            return Err(ToolError::host("ffmpeg could not read this file", 0)
                .with_details(serde_json::json!({ "output": tail(&text) })));
        }
        Ok(text)
    }
}

/// The end of FFmpeg's output, which is where it says what went wrong.
fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().rev().take(6).collect();
    lines.into_iter().rev().collect::<Vec<_>>().join("\n")
}

fn no_project() -> ToolError {
    ToolError::new(ToolErrorCode::NotAvailable, "no project is open", 0)
        .with_remedy("open or create a project first")
}

// ---------------------------------------------------------------------------
// IPC
// ---------------------------------------------------------------------------

/// What can be done from inside the app, as it is switched on now.
#[tauri::command]
pub fn agent_list_tools(app: AppHandle, switches: State<'_, ToolPolicy>) -> Vec<Tool> {
    studio_agent::surface(&policy(&app, &switches))
}

/// Every tool there is, and whether each is switched on.
#[tauri::command]
pub fn agent_tool_settings(app: AppHandle, switches: State<'_, ToolPolicy>) -> Vec<ToolSetting> {
    settings(&policy(&app, &switches))
}

/// Switch one tool, or one whole area, on or off, and remember it.
#[tauri::command]
pub fn agent_set_tool_enabled(
    name: String,
    enabled: bool,
    app: AppHandle,
    switches: State<'_, ToolPolicy>,
) -> Result<Vec<ToolSetting>, ToolError> {
    let mut next = policy(&app, &switches);
    next.set(&name, enabled);
    write_policy(&app, &next)
        .map_err(|e| ToolError::host(format!("the setting could not be saved: {e}"), 0))?;
    *switches.get() = Some(next.clone());
    Ok(settings(&next))
}

/// Do one of them.
///
/// `expected_revision` is how a caller says which state it was looking at. Left out, the
/// edit is applied to whatever the document is now, which is right for a caller that
/// has just read it and wrong for one acting on something it read a while ago.
#[tauri::command]
pub fn agent_call_tool(
    name: String,
    arguments: Option<Value>,
    expected_revision: Option<u64>,
    app: AppHandle,
    document: State<'_, Document>,
    jobs: State<'_, Jobs>,
    toolchain: State<'_, Toolchain>,
) -> Result<AgentReply, ToolError> {
    // Which tools are switched on is not something a caller passes: it is the person's
    // setting, read from the state the window manages.
    let switches = app.state::<ToolPolicy>();
    run(
        &name,
        arguments.unwrap_or(Value::Null),
        expected_revision,
        &app,
        &switches,
        Reach {
            document: &document,
            jobs: &jobs,
            toolchain: &toolchain,
        },
    )
}

/// Run one tool.
///
/// The command above is a thin wrapper, and the assistant calls this directly. One path
/// on purpose: a tool the model runs has to go through the same checks, the same undo
/// stack and the same change event as one a pane runs, or the window would end up
/// showing a document that had moved without it.
pub fn run(
    name: &str,
    arguments: Value,
    expected_revision: Option<u64>,
    app: &AppHandle,
    switches: &ToolPolicy,
    reach: Reach<'_>,
) -> Result<AgentReply, ToolError> {
    run_under(
        policy(app, switches),
        Source::Agent,
        name,
        arguments,
        expected_revision,
        app,
        reach,
    )
}

/// Do one of the things the catalogue can do, for the person at the window.
///
/// The switches under Assistant Tools say what the assistant may do. They are not a
/// lock on the application: somebody who chooses a thing from a menu or a dialog has
/// chosen it, and is not refused because the assistant was not allowed to. So a pane
/// runs a tool with every tool allowed, on the same path in every other respect.
#[tauri::command]
pub fn pane_call_tool(
    name: String,
    arguments: Option<Value>,
    app: AppHandle,
    document: State<'_, Document>,
    jobs: State<'_, Jobs>,
    toolchain: State<'_, Toolchain>,
) -> Result<AgentReply, ToolError> {
    let mut everything = Policy::new(Surface::InApp);
    everything.also = studio_agent::catalogue()
        .into_iter()
        .map(|tool| tool.name)
        .collect();
    run_under(
        everything,
        // The person's own doing, and said to be: the window already has the reply,
        // and "the assistant did this" would be untrue.
        Source::App,
        &name,
        arguments.unwrap_or(Value::Null),
        None,
        &app,
        Reach {
            document: &document,
            jobs: &jobs,
            toolchain: &toolchain,
        },
    )
}

fn run_under(
    policy: Policy,
    source: Source,
    name: &str,
    arguments: Value,
    expected_revision: Option<u64>,
    app: &AppHandle,
    reach: Reach<'_>,
) -> Result<AgentReply, ToolError> {
    let mut slot = reach.document.session();
    let session = slot.as_mut().ok_or_else(no_project)?;

    // The revision travels as an argument, which is where every carrier puts it. A
    // caller that passed it beside the arguments instead is the same request.
    let arguments = with_revision(name, arguments, expected_revision);

    let host = Shell {
        app,
        reach,
        offline: session
            .editor
            .project()
            .media
            .iter()
            .filter(|m| !Path::new(&m.path).is_file())
            .map(|m| m.id)
            .collect(),
    };
    // A tool that only looks, or only writes a file for somebody else, cannot change
    // the document, and several of them run FFmpeg for as long as the file is long.
    // Those run against a copy with the session released, so the window is not frozen
    // on the lock while a clip is being listened to. Everything that can edit runs on
    // the session itself, as it must.
    let detached = studio_agent::find(name).is_some_and(|tool| {
        tool.annotations.open_world
            && (tool.annotations.read_only
                || tool.area == studio_agent::Area::Export
                // Filed under media because they are about one clip's file, but they
                // write a file and leave the document alone, as an export does, and
                // run FFmpeg for as long as the stretch is long.
                || matches!(tool.name.as_str(), "media.contact_sheet" | "media.copy_range"))
    });
    if detached {
        let mut copy = session.editor.detached();
        drop(slot);
        let reply = studio_agent::call(&mut copy, &host, &policy, name, arguments)?;
        return Ok(AgentReply {
            result: reply.result,
            snapshot: None,
        });
    }

    let reply = studio_agent::call(&mut session.editor, &host, &policy, name, arguments)?;
    if !reply.changed {
        return Ok(AgentReply {
            result: reply.result,
            snapshot: None,
        });
    }

    // The webview can only read files it has been told about, and media brought in
    // this way has to be readable the same as media brought in by the dialog.
    allow_media(app, session.editor.project());
    // The same path every other edit takes: snapshot, release the lock, then bring the
    // menu up to date and tell the window the document moved.
    let snapshot = reply_as(app, slot, source)
        .map_err(|e| ToolError::new(ToolErrorCode::Host, e.message, 0))?;
    Ok(AgentReply {
        result: reply.result,
        snapshot: Some(snapshot),
    })
}

fn with_revision(name: &str, arguments: Value, expected: Option<u64>) -> Value {
    let Some(expected) = expected else {
        return arguments;
    };
    // Only a tool that writes takes one; a question given a revision would be refused
    // for an argument it does not have.
    if studio_agent::find(name).is_none_or(|tool| tool.annotations.read_only) {
        return arguments;
    }
    let mut object = match arguments {
        Value::Object(object) => object,
        Value::Null => serde_json::Map::new(),
        other => return other,
    };
    object
        .entry(studio_agent::EXPECTED_REVISION)
        .or_insert(Value::from(expected));
    Value::Object(object)
}
