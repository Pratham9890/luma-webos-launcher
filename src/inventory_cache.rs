//! Remembers the last app and input inventory, so the launcher paints its grid
//! before the platform answers; a saved list is validated like a network reply.

use crate::app_artwork::Source;
use crate::model::{App, Input, Inventory};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const VERSION: u32 = 1;
const MAX_BYTES: usize = 1024 * 1024;
const MAX_APPS: usize = 1000;
const MAX_ID: usize = 256;

#[derive(Deserialize, Serialize)]
struct Cached {
    version: u32,
    apps: Vec<CachedApp>,
    #[serde(default)]
    inputs: Vec<CachedInput>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CachedApp {
    #[serde(default)]
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    folder_path: Option<String>,
    #[serde(default)]
    large_icon: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    icon_version: Option<String>,
    /// False when the app never had an icon source, so the cache does not
    /// invent an empty one whose path checks would search every root.
    #[serde(default)]
    has_icon: bool,
}

impl CachedApp {
    fn metadata(&self) -> Value {
        let mut metadata = Map::new();
        for (key, value) in [
            ("folderPath", self.folder_path.as_deref()),
            ("largeIcon", self.large_icon.as_deref()),
            ("icon", self.icon.as_deref()),
            ("version", self.icon_version.as_deref()),
        ] {
            metadata.insert(key.into(), text(value));
        }
        Value::Object(metadata)
    }
}

#[derive(Deserialize, Serialize)]
struct CachedInput {
    #[serde(default)]
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    port: String,
    #[serde(default)]
    connected: Option<bool>,
}

pub fn path(preferences: &Path) -> PathBuf {
    preferences.with_file_name("apps-cache.json")
}

pub fn load(path: &Path) -> Option<Inventory> {
    let bytes = read_bounded(path)?;
    let cached: Cached = serde_json::from_slice(&bytes).ok()?;
    if cached.version != VERSION || cached.apps.is_empty() || cached.apps.len() > MAX_APPS {
        return None;
    }
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for saved in &cached.apps {
        if !valid_id(&saved.id) || saved.title.is_empty() || !seen.insert(saved.id.as_str()) {
            continue;
        }
        // Brand and category are derived again: the cache only keeps identity.
        let mut app = App::new(&saved.id, &saved.title);
        if saved.has_icon {
            app.icon = Some(Source::new(&saved.id, &saved.metadata()));
        }
        apps.push(app);
    }
    if apps.is_empty() {
        return None;
    }
    let inputs = cached
        .inputs
        .iter()
        .map(|saved| Input {
            id: saved.id.clone(),
            title: saved.title.clone(),
            port: saved.port.clone(),
            connected: saved.connected,
            signal: None,
        })
        .collect();
    Some(Inventory { apps, inputs })
}

pub fn save(path: &Path, inventory: &Inventory) -> Result<(), String> {
    if inventory.apps.is_empty() {
        return Ok(());
    }
    let cached = Cached {
        version: VERSION,
        apps: inventory.apps.iter().map(cached_app).collect(),
        inputs: inventory
            .inputs
            .iter()
            .map(|input| CachedInput {
                id: input.id.clone(),
                title: input.title.clone(),
                port: input.port.clone(),
                connected: input.connected,
            })
            .collect(),
    };
    let bytes =
        serde_json::to_vec(&cached).map_err(|e| format!("Could not encode app cache: {e}"))?;
    // Flash writes wear out; an unchanged inventory keeps the file untouched.
    if fs::read(path).is_ok_and(|existing| existing == bytes) {
        return Ok(());
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| {
            format!(
                "Could not prepare app cache directory {}: {e}",
                parent.display()
            )
        })?;
    }
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes).map_err(|e| {
        format!(
            "Could not write app cache temporary file {}: {e}",
            temporary.display()
        )
    })?;
    fs::rename(&temporary, path)
        .map_err(|e| format!("Could not replace app cache file {}: {e}", path.display()))
}

fn cached_app(app: &App) -> CachedApp {
    // The source fields are private, so its own JSON is the only reader.
    let source = app
        .icon
        .as_ref()
        .and_then(|source| serde_json::to_value(source).ok());
    let field = |key: &str| {
        source
            .as_ref()
            .and_then(|value| value.get(key))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    CachedApp {
        id: app.id.clone(),
        title: app.title.clone(),
        folder_path: field("directory"),
        large_icon: field("large_icon"),
        icon: field("icon"),
        icon_version: field("version"),
        has_icon: app.icon.is_some(),
    }
}

fn read_bounded(path: &Path) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_BYTES).then_some(bytes)
}

fn text(value: Option<&str>) -> Value {
    value.map_or(Value::Null, |text| Value::String(text.into()))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::SystemTime,
    };

    const ROOT: &str = "/media/developer/apps/usr/palm/applications";

    fn folder() -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let directory = std::env::temp_dir().join(format!(
            "luma-inventory-cache-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn sample_inventory() -> Inventory {
        let mut played = App::new("com.webos.app.music", "Music");
        played.icon = Some(Source::new(
            "com.webos.app.music",
            &json!({
                "folderPath": format!("{ROOT}/com.webos.app.music"),
                "largeIcon": "large.png",
                "icon": "icon.png",
                "version": "2.0.0",
            }),
        ));
        let bare = App::new("com.sample.app", "Sample");
        Inventory {
            apps: vec![played, bare],
            inputs: vec![
                Input {
                    id: "com.webos.app.hdmi2".into(),
                    title: "Console".into(),
                    port: "HDMI 2".into(),
                    connected: Some(true),
                    signal: Some(true),
                },
                Input {
                    id: "com.webos.app.hdmi3".into(),
                    title: "HDMI 3".into(),
                    port: "HDMI 3".into(),
                    connected: None,
                    signal: None,
                },
            ],
        }
    }

    #[test]
    fn round_trip_keeps_order_icons_and_inputs() {
        let directory = folder();
        let file = path(&directory.join("preferences.json"));
        assert_eq!(file, directory.join("apps-cache.json"));
        let saved = sample_inventory();
        save(&file, &saved).unwrap();
        let loaded = load(&file).unwrap();
        let ids: Vec<_> = loaded.apps.iter().map(|app| app.id.as_str()).collect();
        assert_eq!(ids, ["com.webos.app.music", "com.sample.app"]);
        let titles: Vec<_> = loaded.apps.iter().map(|app| app.title.as_str()).collect();
        assert_eq!(titles, ["Music", "Sample"]);
        assert_eq!(loaded.apps[0].icon, saved.apps[0].icon);
        assert!(loaded.apps[1].icon.is_none());
        // Brand and category are derived again, never read back.
        assert_eq!(loaded.apps[0].category, saved.apps[0].category);
        let inputs: Vec<_> = loaded
            .inputs
            .iter()
            .map(|input| (input.id.as_str(), input.title.as_str(), input.connected))
            .collect();
        assert_eq!(
            inputs,
            [
                ("com.webos.app.hdmi2", "Console", Some(true)),
                ("com.webos.app.hdmi3", "HDMI 3", None),
            ]
        );
        assert!(loaded.inputs.iter().all(|input| input.signal.is_none()));
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn broken_versionless_and_missing_files_load_nothing() {
        let directory = folder();
        let file = directory.join("apps-cache.json");
        assert!(load(&file).is_none());
        fs::write(&file, b"{not json").unwrap();
        assert!(load(&file).is_none());
        let wrong_version = json!({"version": 2, "apps": [{"id": "sample", "title": "Sample"}]});
        fs::write(&file, wrong_version.to_string()).unwrap();
        assert!(load(&file).is_none());
        fs::write(&file, json!({"version": 1, "apps": []}).to_string()).unwrap();
        assert!(load(&file).is_none());
        let rejected = json!({"version": 1, "apps": [{"id": "../../etc", "title": "Bad"}]});
        fs::write(&file, rejected.to_string()).unwrap();
        assert!(load(&file).is_none());
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn empty_inventory_writes_no_file() {
        let directory = folder();
        let file = directory.join("apps-cache.json");
        let empty = Inventory {
            apps: Vec::new(),
            inputs: Vec::new(),
        };
        save(&file, &empty).unwrap();
        assert!(!file.exists());
        assert!(!directory.join("apps-cache.json.tmp").exists());
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn repeated_save_leaves_the_file_alone() {
        let directory = folder();
        let file = directory.join("apps-cache.json");
        let inventory = sample_inventory();
        save(&file, &inventory).unwrap();
        let first = fs::read(&file).unwrap();
        let modified = fs::metadata(&file).unwrap().modified().unwrap();
        save(&file, &inventory).unwrap();
        assert_eq!(fs::read(&file).unwrap(), first);
        assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), modified);
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn app_outside_the_icon_roots_loses_its_icon_source() {
        let directory = folder();
        let file = directory.join("apps-cache.json");
        let mut app = App::new("com.sample.app", "Sample");
        app.icon = Some(Source::new(
            "com.sample.app",
            &json!({"folderPath": "/etc", "icon": "icon.png"}),
        ));
        let inventory = Inventory {
            apps: vec![app],
            inputs: Vec::new(),
        };
        save(&file, &inventory).unwrap();
        let loaded = load(&file).unwrap();
        // Source::new drops /etc, so the reloaded source has no directory and
        // did not quietly fall back to an installed app's folder.
        let stripped = Source::new("com.sample.app", &json!({"icon": "icon.png"}));
        let rooted = Source::new(
            "com.sample.app",
            &json!({"folderPath": format!("{ROOT}/com.sample.app"), "icon": "icon.png"}),
        );
        assert_eq!(loaded.apps[0].icon, Some(stripped));
        assert_ne!(loaded.apps[0].icon, Some(rooted));
        fs::remove_dir_all(&directory).unwrap();
    }
}
