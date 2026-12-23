//! Locating the config file and the IPC socket, and watching the config for changes.

use std::collections::{BTreeMap, HashSet};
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
        .map_or_else(|| "oxybar".to_owned(), |n| n.to_string_lossy().into_owned())
}

/// The directory a config is in. Joining onto "." makes the empty parent of a bare file name readable.
fn directory(config: &Path) -> PathBuf {
    Path::new(".").join(config.parent().unwrap_or(config))
}

/// The watched files and their modification times. Two stamps differ if a file was edited, added
/// or removed in between.
pub type Stamp = BTreeMap<PathBuf, SystemTime>;

/// Stamps the config and every Lua file in its directory, whether or not the config uses it.
///
/// Subdirectories are included only for an `init.lua`, which has a directory of its own: with
/// `--config ~/bar.lua` that would mean searching the whole home directory. Hidden files and
/// directories (`.git`, editor lock files) are skipped, and symlinks are followed.
pub fn stamp(config: &Path) -> Stamp {
    let recurse = config.file_name().is_some_and(|n| n == CONFIG_FILE);
    let mut files = vec![config.to_path_buf()];
    let mut dirs = vec![directory(config)];
    // Real paths of the directories already read, since symlinks can form a cycle.
    let mut seen = HashSet::new();
    while let Some(dir) = dirs.pop() {
        if !dir.canonicalize().is_ok_and(|real| seen.insert(real)) {
            continue;
        }
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            if path.is_dir() {
                dirs.extend(recurse.then_some(path));
            } else if path.extension().is_some_and(|e| e == "lua") {
                files.push(path);
            }
        }
    }
    let modified = |path: PathBuf| Some((std::fs::metadata(&path).and_then(|m| m.modified()).ok()?, path));
    files.into_iter().filter_map(modified).map(|(time, path)| (path, time)).collect()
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
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stamp_covers_every_lua_file() {
        let root = std::env::temp_dir().join(format!("rb-stamp-{}", std::process::id()));
        std::fs::create_dir_all(root.join("plugins/deep")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        let files = [
            "init.lua",
            "bar.conf",
            "theme.lua",
            "notes.md",
            ".hidden.lua",
            ".git/x.lua",
            "plugins/a.lua",
            "plugins/deep/b.lua",
        ];
        for file in files {
            std::fs::write(root.join(file), "").unwrap();
        }
        // A cycle, a dangling link, and a link to a file elsewhere in the tree.
        std::os::unix::fs::symlink(&root, root.join("plugins/cycle")).unwrap();
        std::os::unix::fs::symlink(root.join("nowhere"), root.join("dangling.lua")).unwrap();
        std::os::unix::fs::symlink(root.join("notes.md"), root.join("linked.lua")).unwrap();
        let watched = |config: &str| -> Vec<String> {
            let stamp = stamp(&root.join(config));
            stamp.keys().map(|p| p.strip_prefix(&root).unwrap().to_string_lossy().into_owned()).collect()
        };

        assert_eq!(watched("init.lua"), ["init.lua", "linked.lua", "plugins/a.lua", "plugins/deep/b.lua", "theme.lua"]);
        // Any other config: itself, whatever its extension, and its siblings only.
        assert_eq!(watched("bar.conf"), ["bar.conf", "init.lua", "linked.lua", "theme.lua"]);
        assert!(watched("missing/init.lua").is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn config_directory() {
        assert_eq!(directory(Path::new("init.lua")), Path::new("."));
        assert_eq!(directory(Path::new("cfg/init.lua")), Path::new("./cfg"));
        assert_eq!(directory(Path::new("/cfg/init.lua")), Path::new("/cfg"));
    }

    #[test]
    fn socket_and_name() {
        assert_eq!(socket_path("rb", &env(&[("TMPDIR", "/t/"), ("USER", "me")])), PathBuf::from("/t/rb_me.sock"));
        assert_eq!(socket_path("rb", &env(&[])), PathBuf::from("/tmp/rb_user.sock"));
        assert_eq!(bar_name(Some("/usr/local/bin/mybar")), "mybar");
        assert_eq!(bar_name(Some("/")), "oxybar");
        assert_eq!(bar_name(None), "oxybar");
    }
}
