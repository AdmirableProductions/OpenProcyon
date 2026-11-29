//! Not retail: live-reload `data/render/look.json` from the source mods, without rebuilding the overlay as a whole.
//! Off unless the profile sets `reload`. A key re-reads on demand; `watch` (the default once `reload` is set) also re-reads when
//! a source look file's mtime changes. The running game's overlay is updated only at that one path; it is never deleted.
use bevy::prelude::*;
use serde_json::Value;
use std::path::PathBuf;
use std::time::SystemTime;

use super::{Look, profile_json};
use crate::bindings::{self, Bindings};

/// Not retail: how the profile asked to live-reload (`reload`).
#[derive(Clone, Debug, PartialEq)]
pub struct LookReload {
    pub key: Option<KeyCode>,
    pub watch: bool,
}

/// Not retail: `reload` from the profile. Off when absent or false.
pub fn parse(v: &Value) -> Option<LookReload> {
    let r = &v["reload"];
    if r.is_null() || r.as_bool() == Some(false) {
        return None;
    }
    if r.as_bool() == Some(true) {
        return Some(LookReload { key: None, watch: true });
    }
    if let Some(name) = r.as_str() {
        return parse_key(name).map(|key| LookReload { key: Some(key), watch: true });
    }
    if r.is_object() {
        let key = match r["key"].as_str() {
            Some(name) => Some(parse_key(name)?),
            None => None,
        };
        let watch = r["watch"].as_bool().unwrap_or(true);
        if key.is_none() && !watch {
            return None;
        }
        return Some(LookReload { key, watch });
    }
    warn!("render profile: `reload` must be a key name, true, or {{key, watch}}; left off");
    None
}

fn parse_key(name: &str) -> Option<KeyCode> {
    let key = bindings::parse_key(name);
    if key.is_none() {
        warn!("render profile: `reload` key `{name}` is not a key name; left off");
    }
    if key == Some(KeyCode::F12) {
        warn!("render profile: `reload` on F12 also opens the developer console; pick another key");
    }
    key
}

/// Source look.json files this launch's mods would layer, plus the base, for mtime watching.
fn source_looks() -> Vec<PathBuf> {
    let mut paths = vec![crate::base_assets().join(super::PROFILE)];
    paths.push(crate::content_dir().join(super::PROFILE));
    paths.extend(crate::modding::active().iter().map(|m| m.join(super::PROFILE)));
    paths
}

fn mtimes(paths: &[PathBuf]) -> Vec<(PathBuf, Option<SystemTime>)> {
    paths.iter().map(|p| (p.clone(), std::fs::metadata(p).and_then(|m| m.modified()).ok())).collect()
}

fn sources_changed(last: &[(PathBuf, Option<SystemTime>)], now: &[(PathBuf, Option<SystemTime>)]) -> bool {
    now.iter().any(|(p, t)| last.iter().find(|(q, _)| q == p).is_none_or(|(_, was)| was != t))
}

/// Re-merge the look from the source mods into the overlay file and apply it to the running `Look`.
pub fn apply() -> Result<Look, String> {
    let base = crate::base_assets();
    let mut layers = vec![crate::content_dir()];
    layers.extend(crate::modding::active().iter().cloned());
    let Some(doc) = crate::modding::merged_look(&base, &layers) else {
        return Err("no look.json in the base or the active mods".into());
    };
    // `profile_json` adds sky and nebula accents from the overlay; write the merged look first so it reads this pass.
    let root = crate::assets_dir();
    let path = root.join(super::PROFILE);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string(&doc).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    let Some(v) = profile_json(root, &base) else {
        return Err("the remade look.json did not parse".into());
    };
    Ok(Look::parse(&v).with_shaders(root))
}

/// Not retail: re-read the look on the reload key, or when a watched source file changes.
pub fn tick(
    mut look: ResMut<Look>,
    pressed: Res<ButtonInput<KeyCode>>,
    screen: Option<Res<State<crate::menu::Screen>>>,
    console: Option<Res<crate::rules::console::Console>>,
    mission: Option<Res<crate::campaign::Mission>>,
    bindings: Option<Res<Bindings>>,
    mut last: Local<Vec<(PathBuf, Option<SystemTime>)>>,
) {
    let Some(cfg) = look.reload.clone() else { return };
    if last.is_empty() {
        *last = mtimes(&source_looks());
    }
    let in_battle = screen.is_some_and(|s| *s.get() == crate::menu::Screen::Battle);
    let blocked = console.is_some_and(|c| c.open) || crate::panels::cinematic(mission.as_deref());
    let bound = |k: KeyCode| bindings.as_ref().is_some_and(|b| b.rows.iter().any(|r| r.2 == k));
    let key_hit = in_battle && !blocked && cfg.key.is_some_and(|k| pressed.just_pressed(k) && !bound(k));
    let file_hit = cfg.watch && {
        let now = mtimes(&source_looks());
        let changed = !last.is_empty() && sources_changed(&last, &now);
        *last = now;
        changed
    };
    if !key_hit && !file_hit {
        return;
    }
    match apply() {
        Ok(next) => {
            info!("render profile: reloaded {}", super::PROFILE);
            *look = next;
            *last = mtimes(&source_looks());
        }
        Err(e) => warn!("render profile: reload failed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reload_is_off_unless_set_and_accepts_a_key_or_watch() {
        assert!(parse(&json!({})).is_none());
        assert!(parse(&json!({"reload": false})).is_none());
        let watch = parse(&json!({"reload": true})).unwrap();
        assert!(watch.key.is_none() && watch.watch);
        let key = parse(&json!({"reload": "L"})).unwrap();
        assert_eq!(key.key, Some(KeyCode::KeyL));
        assert!(key.watch);
        let both = parse(&json!({"reload": {"key": "L", "watch": false}})).unwrap();
        assert_eq!(both.key, Some(KeyCode::KeyL));
        assert!(!both.watch);
        assert!(parse(&json!({"reload": "NotAKey"})).is_none());
    }
}
