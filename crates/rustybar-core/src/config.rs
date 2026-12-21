//! Locating the config file and the IPC socket, and watching the config for changes.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const CONFIG_FILE: &str = "init.lua";

/// Finds the config: an explicit path, `$XDG_CONFIG_HOME/<name>/init.lua`, or
/// `~/.config/<name>/init.lua`. `name` is the binary's name, so a renamed copy is a separate bar.
pub fn find_config(name: &str, explicit: Option<&Path>, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return Some(p.to_path_buf());
    }
    let xdg = env("XDG_CONFIG_HOME").map(PathBuf::from);
    let home = env("HOME").map(|h| PathBuf::from(h).join(".config"));
    [xdg, home].into_iter().flatten().map(|base| base.join(name).join(CONFIG_FILE)).find(|p| p.is_file())
}

/// `$TMPDIR/<name>_<user>.sock`.
pub fn socket_path(name: &str, env: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    let dir = env("TMPDIR").unwrap_or_else(|| "/tmp".to_owned());
    let user = env("USER").unwrap_or_else(|| "user".to_owned());
    PathBuf::from(dir).join(format!("{name}_{user}.sock"))
}

/// The binary name from `argv[0]`.
pub fn bar_name(argv0: Option<&str>) -> String {
    argv0
        .and_then(|a| Path::new(a).file_name())
        .map_or_else(|| "rustybar".to_owned(), |n| n.to_string_lossy().into_owned())
}

/// The file's modification time, used to detect edits.
pub fn stamp(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
        let map: HashMap<String, String> = vars.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn config_lookup_order() {
        let root = std::env::temp_dir().join(format!("rb-config-{}", std::process::id()));
        let xdg = root.join("xdg");
        let home = root.join("home");
        std::fs::create_dir_all(xdg.join("bar")).unwrap();
        std::fs::create_dir_all(home.join(".config/bar")).unwrap();
        let e = env(&[("XDG_CONFIG_HOME", xdg.to_str().unwrap()), ("HOME", home.to_str().unwrap())]);
        assert_eq!(find_config("bar", None, &e), None);
        std::fs::write(home.join(".config/bar/init.lua"), "").unwrap();
        assert_eq!(find_config("bar", None, &e), Some(home.join(".config/bar/init.lua")));
        std::fs::write(xdg.join("bar/init.lua"), "").unwrap();
        assert_eq!(find_config("bar", None, &e), Some(xdg.join("bar/init.lua")));
        assert_eq!(find_config("bar", Some(Path::new("/x.lua")), &e), Some(PathBuf::from("/x.lua")));
        assert_eq!(find_config("bar", None, &env(&[])), None);
        assert!(stamp(&xdg.join("bar/init.lua")).is_some());
        assert!(stamp(&root.join("missing")).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn socket_and_name() {
        assert_eq!(socket_path("rb", &env(&[("TMPDIR", "/t/"), ("USER", "me")])), PathBuf::from("/t/rb_me.sock"));
        assert_eq!(socket_path("rb", &env(&[])), PathBuf::from("/tmp/rb_user.sock"));
        assert_eq!(bar_name(Some("/usr/local/bin/mybar")), "mybar");
        assert_eq!(bar_name(Some("/")), "rustybar");
        assert_eq!(bar_name(None), "rustybar");
    }
}
