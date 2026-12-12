//! Device-local preferences and a single background Discord connection.
mod transport;

use crate::{
    app::AppDirs,
    workspace::{TabKind, Workspace},
};
use gpui::{App, Entity, Global};
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    thread::JoinHandle,
    time::{Duration, Instant},
};

const UPDATE_INTERVAL: Duration = Duration::from_secs(5);
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Preferences {
    pub enabled: bool,
    pub show_document_title: bool,
    pub show_participant_count: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: true,
            show_document_title: true,
            show_participant_count: true,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    document_title: Option<String>,
    others_count: u32,
}

#[derive(Debug, PartialEq)]
struct DisplayActivity {
    details: String,
    state: Option<String>,
}

// Discord fields are limited to 128 bytes. Never split a UTF-8 code point.
fn title(value: &str) -> String {
    let normalized: String = value.chars().filter(|c| !c.is_control()).collect();
    let value = normalized.trim();
    if value.is_empty() {
        return "Untitled document".into();
    }
    let mut end = value.len().min(128);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}

fn display(preferences: Preferences, activity: &Activity) -> DisplayActivity {
    let Some(document_title) = &activity.document_title else {
        return DisplayActivity {
            details: "No document open".into(),
            state: None,
        };
    };
    DisplayActivity {
        details: if preferences.show_document_title {
            title(&format!("Document: {}", title(document_title)))
        } else {
            "Editing a document".into()
        },
        state: preferences.show_participant_count.then(|| {
            match (preferences.show_document_title, activity.others_count) {
                (true, 0) => "Editing solo".into(),
                (true, 1) => "Editing with 1 other".into(),
                (true, count) => format!("Editing with {count} others"),
                (false, 0) => "Solo".into(),
                (false, 1) => "With 1 other".into(),
                (false, count) => format!("With {count} others"),
            }
        }),
    }
}

#[derive(Clone, Serialize)]
pub struct Snapshot {
    pub preferences: Preferences,
    pub warning: Option<String>,
}

struct Model {
    snapshot: Snapshot,
    activity: Activity,
    // The primary desktop flow activates publishing; legacy tools do not.
    active: bool,
    urgent: bool,
    stop: bool,
}

type Shared = Arc<(Mutex<Model>, Condvar)>;

pub struct Discord {
    shared: Shared,
    path: PathBuf,
    worker: Mutex<Option<JoinHandle<()>>>,
}

fn load(path: &Path) -> Result<Preferences, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|_| "Saved Discord preferences could not be read. Presence is paused until you save a setting.".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Preferences::default()),
        Err(_) => Err("Saved Discord preferences could not be read. Presence is paused until you save a setting.".into()),
    }
}

fn save(path: &Path, preferences: Preferences) -> Result<(), String> {
    let write = || -> Result<(), Box<dyn std::error::Error>> {
        let parent = path.parent().ok_or("Missing preferences directory")?;
        std::fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(&serde_json::to_vec_pretty(&preferences)?)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    };
    write().map_err(|_| "Discord preferences could not be saved. Your changes apply for this run; try again before restarting Veil.".into())
}

impl Global for Discord {}
impl Discord {
    pub fn start(workspace: &Entity<Workspace>, cx: &mut App) {
        let path = cx.global::<AppDirs>().config.join("discord.json");
        let Ok(state) = Self::open(path) else { return };
        state.sync(workspace.read(cx));
        cx.set_global(state);
        cx.observe(workspace, |w, cx| cx.global::<Discord>().sync(w.read(cx)))
            .detach();
    }
    fn open(path: PathBuf) -> std::io::Result<Self> {
        let (preferences, warning) = match load(&path) {
            Ok(preferences) => (preferences, None),
            // Never restore public sharing over an unreadable saved opt-out.
            Err(warning) => (
                Preferences {
                    enabled: false,
                    ..Preferences::default()
                },
                Some(warning),
            ),
        };
        let shared = Arc::new((
            Mutex::new(Model {
                snapshot: Snapshot {
                    preferences,
                    warning,
                },
                activity: Activity::default(),
                active: false,
                urgent: true,
                stop: false,
            }),
            Condvar::new(),
        ));
        let worker_shared = shared.clone();
        let worker = std::thread::Builder::new()
            .name("veil-discord".into())
            .spawn(move || run(worker_shared))?;
        Ok(Discord {
            shared,
            path,
            worker: Mutex::new(Some(worker)),
        })
    }
    pub fn snapshot(&self) -> Snapshot {
        self.shared.0.lock().unwrap().snapshot.clone()
    }
    pub fn configure(&self, change: impl FnOnce(&mut Preferences)) {
        let (lock, wake) = &*self.shared;
        let mut model = lock.lock().unwrap();
        change(&mut model.snapshot.preferences);
        model.snapshot.warning = save(&self.path, model.snapshot.preferences).err();
        model.urgent = true;
        wake.notify_one();
    }
    fn sync(&self, workspace: &Workspace) {
        let activity = workspace
            .selected()
            .filter(|t| t.kind == TabKind::Document)
            .map(|tab| Activity {
                document_title: Some(title(&tab.doc.title())),
                others_count: tab
                    .participants
                    .iter()
                    .filter(|p| p.peer_id != tab.doc.peer_id())
                    .count() as u32,
            })
            .unwrap_or_default();
        let (lock, wake) = &*self.shared;
        let mut model = lock.lock().unwrap();
        if model.active && model.activity == activity {
            return;
        }
        model.urgent |=
            model.activity.document_title.is_some() != activity.document_title.is_some();
        model.activity = activity;
        model.active = true;
        wake.notify_one();
    }
}
impl Drop for Discord {
    fn drop(&mut self) {
        let (lock, wake) = &*self.shared;
        lock.lock().unwrap().stop = true;
        wake.notify_one();
        if let Some(worker) = self.worker.lock().unwrap().take() {
            let _ = worker.join();
        }
    }
}

fn run(shared: Shared) {
    run_with(shared, |client| client.connect())
}
fn run_with(shared: Shared, mut connect: impl FnMut(&mut transport::Client) -> Result<(), ()>) {
    let mut client = transport::Client::new();
    let mut connected = false;
    let mut published = None;
    let mut last_sent = Instant::now() - HEARTBEAT_INTERVAL;
    let mut retry_at = Instant::now();
    let mut retry_delay = 1;
    loop {
        let (lock, wake) = &*shared;
        let mut model = lock.lock().unwrap();
        if model.stop || !model.active || !model.snapshot.preferences.enabled {
            if connected {
                drop(model);
                let _ = client.clear();
                model = lock.lock().unwrap();
                client.disconnect();
                connected = false;
            }
            published = None;
            if model.stop {
                return;
            }
            retry_at = Instant::now();
            retry_delay = 1;
        } else {
            let desired = display(model.snapshot.preferences, &model.activity);
            let now = Instant::now();
            let due = model.urgent || last_sent.elapsed() >= UPDATE_INTERVAL;
            let changed = published.as_ref() != Some(&desired);
            if now >= retry_at && due && (changed || last_sent.elapsed() >= HEARTBEAT_INTERVAL) {
                // Do not block the UI during IPC.
                model.urgent = false;
                drop(model);
                let result = (|| {
                    if !connected {
                        connect(&mut client)?;
                        connected = true;
                    }
                    // Preferences may have changed during the handshake. Do not
                    // publish an obsolete title after the user hid it.
                    let latest = lock.lock().unwrap();
                    if latest.stop
                        || !latest.snapshot.preferences.enabled
                        || display(latest.snapshot.preferences, &latest.activity) != desired
                    {
                        return Ok(false);
                    }
                    client.publish(&desired).map(|_| true)
                })();
                model = lock.lock().unwrap();
                match result {
                    Ok(false) => continue,
                    Ok(true) => {
                        published = Some(desired);
                        last_sent = Instant::now();

                        retry_delay = 1;
                    }
                    Err(()) => {
                        client.disconnect();
                        connected = false;
                        published = None;
                        retry_at = Instant::now() + Duration::from_secs(retry_delay);
                        retry_delay = (retry_delay * 2).min(30);
                    }
                }
            }
        }
        if model.stop {
            continue;
        }
        // A bounded wait also probes an unchanged connection after Discord restarts.
        let _guard = wake
            .wait_timeout(model, Duration::from_millis(250))
            .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discord_absent_is_silent() {
        let shared = Arc::new((
            Mutex::new(Model {
                snapshot: Snapshot {
                    preferences: Preferences::default(),
                    warning: None,
                },
                activity: Activity::default(),
                active: true,
                urgent: true,
                stop: false,
            }),
            Condvar::new(),
        ));
        let mut attempted = false;
        run_with(shared.clone(), |_| {
            attempted = true;
            shared.0.lock().unwrap().stop = true;
            Err(())
        });
        assert!(attempted);
        assert!(shared.0.lock().unwrap().snapshot.warning.is_none());
    }
    #[test]
    fn privacy_matrix_never_leaks_hidden_fields() {
        for enabled in [false, true] {
            for show_document_title in [false, true] {
                for show_participant_count in [false, true] {
                    let preferences = Preferences {
                        enabled,
                        show_document_title,
                        show_participant_count,
                    };
                    let activity = Activity {
                        document_title: Some("Private project".into()),
                        others_count: 7,
                    };
                    let rendered = display(preferences, &activity);
                    assert_eq!(
                        rendered.details.contains("Private project"),
                        show_document_title
                    );
                    assert_eq!(rendered.state.is_some(), show_participant_count);
                    if show_participant_count {
                        assert_eq!(
                            rendered.state.as_deref(),
                            Some(if show_document_title {
                                "Editing with 7 others"
                            } else {
                                "With 7 others"
                            })
                        );
                    }
                    let idle = display(preferences, &Activity::default());
                    assert_eq!(idle.details, "No document open");
                    assert!(idle.state.is_none());
                }
            }
        }
    }

    #[test]
    fn participant_wording_and_title_limits() {
        for (count, expected) in [
            (0, "Editing solo"),
            (1, "Editing with 1 other"),
            (2, "Editing with 2 others"),
        ] {
            let rendered = display(
                Preferences::default(),
                &Activity {
                    document_title: Some(" \n ".into()),
                    others_count: count,
                },
            );
            assert_eq!(rendered.details, "Document: Untitled document");
            assert_eq!(rendered.state.as_deref(), Some(expected));
        }
        let long = format!("a{}", "📝".repeat(100));
        let shortened = title(&long);
        assert!(shortened.len() <= 128);
        assert!(long.starts_with(&shortened));
        assert_eq!(title("\n Meeting\t notes \r"), "Meeting notes");
        let labeled = display(
            Preferences::default(),
            &Activity {
                document_title: Some(long),
                others_count: 2,
            },
        );
        assert!(labeled.details.starts_with("Document: a"));
        assert!(labeled.details.len() <= 128);
        let named = display(
            Preferences::default(),
            &Activity {
                document_title: Some("My notes".into()),
                others_count: 1,
            },
        );
        assert_eq!(named.details, "Document: My notes");
        assert_eq!(named.state.as_deref(), Some("Editing with 1 other"));
    }

    #[test]
    fn hidden_titles_do_not_repeat_the_editing_message() {
        let preferences = Preferences {
            show_document_title: false,
            ..Preferences::default()
        };
        for (others_count, expected) in [(0, "Solo"), (1, "With 1 other"), (2, "With 2 others")] {
            let rendered = display(
                preferences,
                &Activity {
                    document_title: Some("Private project".into()),
                    others_count,
                },
            );
            assert_eq!(rendered.details, "Editing a document");
            assert_eq!(rendered.state.as_deref(), Some(expected));
        }
    }

    #[test]
    fn preferences_default_migrate_and_preserve_privacy_when_disabled() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("discord.json");
        assert_eq!(load(&path).unwrap(), Preferences::default());
        let older: Preferences = serde_json::from_str(r#"{"enabled":false}"#).unwrap();
        assert!(!older.enabled);
        assert!(older.show_document_title && older.show_participant_count);
        let private = Preferences {
            enabled: false,
            show_document_title: false,
            show_participant_count: false,
        };
        save(&path, private).unwrap();
        assert_eq!(load(&path).unwrap(), private);
        save(
            &path,
            Preferences {
                enabled: true,
                ..private
            },
        )
        .unwrap();
        let reenabled = load(&path).unwrap();
        assert!(reenabled.enabled);
        assert!(!reenabled.show_document_title && !reenabled.show_participant_count);
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("showDocumentTitle"));
        assert!(!saved.contains("documentTitle"));
        std::fs::write(&path, b"invalid").unwrap();
        assert!(load(&path).is_err());
    }

    #[test]
    fn save_failure_preserves_the_existing_file() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("not-a-directory");
        std::fs::write(&file, b"original").unwrap();
        assert!(save(&file.join("discord.json"), Preferences::default()).is_err());
        assert_eq!(std::fs::read(file).unwrap(), b"original");
    }
}
