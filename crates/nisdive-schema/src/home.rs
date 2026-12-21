use std::path::PathBuf;

use crate::HOME_DIR_NAME;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostOs {
    Windows,
    Unix,
}

/// Resolve the NisDive config and audit root.
///
/// Windows: `%APPDATA%\nisdive`
/// Unix: `$XDG_CONFIG_HOME/nisdive` or `~/.config/nisdive`
pub fn home_from_env(
    os: HostOs,
    appdata: Option<&str>,
    userprofile: Option<&str>,
    xdg: Option<&str>,
    home: Option<&str>,
) -> PathBuf {
    match os {
        HostOs::Windows => {
            if let Some(dir) = nonempty(appdata) {
                return PathBuf::from(dir).join(HOME_DIR_NAME);
            }
            if let Some(dir) = nonempty(userprofile) {
                return PathBuf::from(dir)
                    .join("AppData")
                    .join("Roaming")
                    .join(HOME_DIR_NAME);
            }
            PathBuf::from(HOME_DIR_NAME)
        }
        HostOs::Unix => {
            if let Some(dir) = nonempty(xdg) {
                return PathBuf::from(dir).join(HOME_DIR_NAME);
            }
            if let Some(dir) = nonempty(home) {
                return PathBuf::from(dir).join(".config").join(HOME_DIR_NAME);
            }
            PathBuf::from(HOME_DIR_NAME)
        }
    }
}

fn nonempty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

pub fn default_home() -> PathBuf {
    #[cfg(windows)]
    {
        home_from_env(
            HostOs::Windows,
            std::env::var("APPDATA").ok().as_deref(),
            std::env::var("USERPROFILE").ok().as_deref(),
            None,
            None,
        )
    }
    #[cfg(not(windows))]
    {
        home_from_env(
            HostOs::Unix,
            None,
            None,
            std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
            std::env::var("HOME").ok().as_deref(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{home_from_env, HostOs};

    #[test]
    fn windows_prefers_appdata() {
        let path = home_from_env(
            HostOs::Windows,
            Some(r"C:\Users\Alex\AppData\Roaming"),
            Some(r"C:\Users\Alex"),
            None,
            None,
        );
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("nisdive")
        );
        let parent = path.parent().unwrap().to_string_lossy().replace('\\', "/");
        assert!(parent.contains("AppData/Roaming") || parent.contains("AppData\\Roaming"));
    }

    #[test]
    fn windows_falls_back_to_userprofile() {
        let path = home_from_env(
            HostOs::Windows,
            Some("  "),
            Some(r"C:\Users\Alex"),
            None,
            None,
        );
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("nisdive")
        );
        let text = path.to_string_lossy().replace('\\', "/");
        assert!(text.contains("AppData/Roaming/nisdive"));
    }

    #[test]
    fn unix_prefers_xdg_then_home() {
        let xdg = home_from_env(
            HostOs::Unix,
            None,
            None,
            Some("/tmp/cfg"),
            Some("/home/alex"),
        );
        assert_eq!(xdg, std::path::PathBuf::from("/tmp/cfg/nisdive"));
        let home = home_from_env(HostOs::Unix, None, None, Some(" "), Some("/home/alex"));
        assert_eq!(home, std::path::PathBuf::from("/home/alex/.config/nisdive"));
    }

    #[test]
    fn live_default_uses_nisdive_directory() {
        let home = super::default_home();
        assert_eq!(home.file_name().and_then(|n| n.to_str()), Some("nisdive"));
    }
}
