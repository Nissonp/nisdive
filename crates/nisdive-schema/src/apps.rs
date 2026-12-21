//! Friendly app and website names for the "open" action.
//!
//! Every result still goes through the action schema and the policy engine.
//! Shells and script hosts are refused there; nothing here bypasses that.

/// Executable for a spoken app name, such as "calculator" -> "calc.exe".
pub fn app_target(name: &str) -> Option<&'static str> {
    let name = name.trim().trim_end_matches(".exe");
    let name = name.strip_prefix("the ").unwrap_or(name);
    let name = name.strip_suffix(" app").unwrap_or(name);
    Some(match name {
        "notepad" => "notepad.exe",
        "calculator" | "calc" => "calc.exe",
        "chrome" | "google chrome" => "chrome.exe",
        "edge" | "microsoft edge" | "msedge" => "msedge.exe",
        "firefox" | "mozilla firefox" => "firefox.exe",
        "explorer" | "file explorer" | "files" | "windows explorer" => "explorer.exe",
        "paint" | "mspaint" | "ms paint" => "mspaint.exe",
        "word" | "microsoft word" | "winword" => "winword.exe",
        "excel" | "microsoft excel" => "excel.exe",
        "powerpoint" | "microsoft powerpoint" => "powerpnt.exe",
        "outlook" | "microsoft outlook" => "outlook.exe",
        "snipping tool" | "snip" => "snippingtool.exe",
        "wordpad" => "wordpad.exe",
        "task manager" | "taskmgr" => "taskmgr.exe",
        "zoom" => "zoom.exe",
        "spotify" => "spotify.exe",
        _ => return None,
    })
}

/// https URL for a spoken website, such as "youtube" or "youtube.com".
pub fn site_target(name: &str) -> Option<String> {
    let name = name.trim().trim_end_matches(['.', '/']);
    let known = match name {
        "youtube" | "you tube" => Some("https://www.youtube.com"),
        "google" => Some("https://www.google.com"),
        "gmail" => Some("https://mail.google.com"),
        "google calendar" => Some("https://calendar.google.com"),
        "google drive" => Some("https://drive.google.com"),
        "amazon" => Some("https://www.amazon.com"),
        "netflix" => Some("https://www.netflix.com"),
        "chatgpt" | "chat gpt" => Some("https://chatgpt.com"),
        "claude" => Some("https://claude.ai"),
        "linkedin" => Some("https://www.linkedin.com"),
        "facebook" => Some("https://www.facebook.com"),
        "twitter" | "x.com" => Some("https://x.com"),
        _ => None,
    };
    if let Some(url) = known {
        return Some(url.to_string());
    }
    let host = name.strip_prefix("www.").unwrap_or(name);
    let looks_like_domain = host.contains('.')
        && !host.contains(' ')
        && !host.ends_with(".exe")
        && host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '/'))
        && host
            .rsplit('.')
            .next()
            .map(|tld| {
                tld.len() >= 2
                    && tld.chars().all(|ch| ch.is_ascii_alphabetic())
                    && !matches!(
                        tld,
                        "bat" | "cmd" | "vbs" | "scr" | "js" | "jse" | "wsf" | "exe" | "msi" | "lnk"
                            | "dll" | "sys" | "hta" | "reg"
                    )
            })
            .unwrap_or(false);
    if !looks_like_domain {
        return None;
    }
    if host == "youtube.com" {
        return Some("https://www.youtube.com".into());
    }
    Some(format!("https://{name}"))
}

/// Short display name for a confirmation, such as "Notepad" or "youtube.com".
pub fn friendly_name(target: &str) -> String {
    let lower = target.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    {
        let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
        return host.strip_prefix("www.").unwrap_or(host).to_string();
    }
    let base = lower.trim_end_matches(".exe");
    let pretty = match base {
        "notepad" => "Notepad",
        "calc" => "Calculator",
        "chrome" => "Chrome",
        "msedge" => "Edge",
        "firefox" => "Firefox",
        "explorer" => "File Explorer",
        "mspaint" => "Paint",
        "winword" => "Word",
        "excel" => "Excel",
        "powerpnt" => "PowerPoint",
        "outlook" => "Outlook",
        "snippingtool" => "Snipping Tool",
        "taskmgr" => "Task Manager",
        "zoom" => "Zoom",
        "spotify" => "Spotify",
        other => return other.to_string(),
    };
    pretty.to_string()
}

#[cfg(test)]
mod tests {
    use super::{app_target, friendly_name, site_target};

    #[test]
    fn names_map_to_safe_targets() {
        assert_eq!(app_target("calculator"), Some("calc.exe"));
        assert_eq!(app_target("the notepad app"), Some("notepad.exe"));
        assert_eq!(app_target("powershell"), None);
        assert_eq!(site_target("youtube.com").as_deref(), Some("https://www.youtube.com"));
        assert_eq!(site_target("news.ycombinator.com").as_deref(), Some("https://news.ycombinator.com"));
        assert_eq!(site_target("run.bat"), None);
        assert_eq!(site_target("hello there"), None);
        assert_eq!(friendly_name("calc.exe"), "Calculator");
        assert_eq!(friendly_name("https://www.youtube.com"), "youtube.com");
    }
}
