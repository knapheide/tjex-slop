//! XDG base directories, used on every platform (including macOS).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Resolve an XDG base directory from the value of its variable (e.g.
/// `XDG_CONFIG_HOME`) and of `HOME`: the variable if it is an absolute path
/// (the spec says relative values are to be ignored), else `$HOME/<fallback>`,
/// else `None`.
pub fn base_dir(var: Option<OsString>, home: Option<OsString>, fallback: &str) -> Option<PathBuf> {
    var.map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home_dir(home).map(|h| h.join(fallback)))
}

/// [`base_dir`] for the variable `var`, read from the environment.
pub fn xdg_dir(var: &str, fallback: &str) -> Option<PathBuf> {
    base_dir(std::env::var_os(var), std::env::var_os("HOME"), fallback)
}

fn home_dir(home: Option<OsString>) -> Option<PathBuf> {
    home.filter(|h| !h.is_empty()).map(PathBuf::from)
}

fn config_file_in(dir: &Path) -> PathBuf {
    dir.join("tjex").join("config.toml")
}

/// Resolve the config file from the values of `XDG_CONFIG_HOME` and `HOME`:
/// `$XDG_CONFIG_HOME/tjex/config.toml`, defaulting to
/// `~/.config/tjex/config.toml`. If the former does not exist but the latter
/// does (`exists` decides), the latter is used, so that setting
/// `XDG_CONFIG_HOME` does not hide an existing config.
pub fn config_path(
    xdg_config_home: Option<OsString>,
    home: Option<OsString>,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let path = config_file_in(&base_dir(xdg_config_home, home.clone(), ".config")?);
    if !exists(&path) {
        if let Some(legacy) = home_dir(home).map(|h| config_file_in(&h.join(".config"))) {
            if legacy != path && exists(&legacy) {
                return Some(legacy);
            }
        }
    }
    Some(path)
}

/// [`config_path`] for the current environment and file system.
pub fn default_config_path() -> Option<PathBuf> {
    config_path(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
        Path::exists,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(s: &str) -> Option<OsString> {
        Some(s.into())
    }

    #[test]
    fn base_dir_absolute_var() {
        assert_eq!(
            base_dir(os("/xdg"), os("/home/u"), ".config"),
            Some(PathBuf::from("/xdg"))
        );
    }

    #[test]
    fn base_dir_unset_var() {
        assert_eq!(
            base_dir(None, os("/home/u"), ".local/share"),
            Some(PathBuf::from("/home/u/.local/share"))
        );
    }

    #[test]
    fn base_dir_ignores_relative_and_empty_var() {
        for var in ["rel/xdg", ""] {
            assert_eq!(
                base_dir(os(var), os("/home/u"), ".config"),
                Some(PathBuf::from("/home/u/.config"))
            );
        }
    }

    #[test]
    fn base_dir_no_home() {
        assert_eq!(base_dir(None, None, ".config"), None);
        assert_eq!(base_dir(None, os(""), ".config"), None);
        assert_eq!(base_dir(os("rel"), None, ".config"), None);
        assert_eq!(
            base_dir(os("/xdg"), None, ".config"),
            Some(PathBuf::from("/xdg"))
        );
    }

    #[test]
    fn config_path_xdg() {
        assert_eq!(
            config_path(os("/xdg"), os("/home/u"), |_| false),
            Some(PathBuf::from("/xdg/tjex/config.toml"))
        );
        assert_eq!(
            config_path(os("/xdg"), os("/home/u"), |_| true),
            Some(PathBuf::from("/xdg/tjex/config.toml"))
        );
    }

    #[test]
    fn config_path_default() {
        assert_eq!(
            config_path(None, os("/home/u"), |_| false),
            Some(PathBuf::from("/home/u/.config/tjex/config.toml"))
        );
        assert_eq!(
            config_path(os("relative"), os("/home/u"), |_| false),
            Some(PathBuf::from("/home/u/.config/tjex/config.toml"))
        );
    }

    #[test]
    fn config_path_legacy_fallback() {
        let legacy = Path::new("/home/u/.config/tjex/config.toml");
        assert_eq!(
            config_path(os("/xdg"), os("/home/u"), |p| p == legacy),
            Some(legacy.to_path_buf())
        );
    }

    #[test]
    fn config_path_no_home() {
        assert_eq!(config_path(None, None, |_| true), None);
        assert_eq!(
            config_path(os("/xdg"), None, |_| false),
            Some(PathBuf::from("/xdg/tjex/config.toml"))
        );
    }
}
