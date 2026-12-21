use nisdive_schema::{contains_bounded, ActionContext, DesktopAction};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Low,
    Standard,
    Hard,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classification {
    pub class: Class,
    pub reasons: Vec<String>,
}

/// Blocks that a confirmation token cannot override.
pub fn permanent_block(action: &DesktopAction, ctx: &ActionContext) -> Option<&'static str> {
    if let DesktopAction::Open { target } = action {
        if is_shell_target(target) {
            return Some("shell_denied");
        }
    }
    if is_security_sequence(action) {
        return Some("security_sequence_denied");
    }
    if is_terminal(ctx) {
        return Some("terminal_denied");
    }
    None
}

pub fn classify(action: &DesktopAction, ctx: &ActionContext) -> Classification {
    let mut reasons = Vec::new();
    let typed = match action {
        DesktopAction::Type { text } => text.as_str(),
        _ => "",
    };
    let control = ctx.control_name.as_str();
    let title = ctx.window_title.as_str();

    if payment(control, title, typed) {
        reasons.push("risk_payment".into());
    }
    if send(action, ctx, typed) {
        reasons.push("risk_send".into());
    }
    if delete(action, control, title) {
        reasons.push("risk_delete".into());
    }
    if settings(control, title) {
        reasons.push("risk_settings".into());
    }
    if action.is_click_like() && !ctx.target_named {
        reasons.push("risk_unreadable".into());
    }

    if !reasons.is_empty() {
        return Classification {
            class: Class::Hard,
            reasons,
        };
    }
    let class = match action {
        DesktopAction::Label { .. }
        | DesktopAction::Box { .. }
        | DesktopAction::Line { .. }
        | DesktopAction::Wait { .. } => Class::Low,
        _ => Class::Standard,
    };
    Classification {
        class,
        reasons: Vec::new(),
    }
}

fn payment(control: &str, title: &str, typed: &str) -> bool {
    const PHRASES: &[&str] = &[
        "pay now",
        "place order",
        "complete purchase",
        "confirm payment",
        "submit payment",
        "wire transfer",
        "send money",
        "transfer funds",
        "add payment",
        "payment method",
        "complete order",
    ];
    const WORDS: &[&str] = &["pay", "purchase", "donate", "checkout"];
    if PHRASES.iter().any(|phrase| {
        [control, title, typed]
            .iter()
            .any(|field| contains_bounded(field, phrase))
    }) {
        return true;
    }
    if WORDS
        .iter()
        .any(|word| contains_bounded(control, word) || contains_bounded(typed, word))
    {
        return true;
    }
    contains_bounded(title, "checkout")
}

fn send(action: &DesktopAction, ctx: &ActionContext, typed: &str) -> bool {
    const WORDS: &[&str] = &["send", "reply", "forward", "post", "publish"];
    const PHRASES: &[&str] = &[
        "send email",
        "send message",
        "send mail",
        "reply all",
        "post comment",
        "submit comment",
    ];
    let _ = typed;
    if WORDS
        .iter()
        .any(|word| contains_bounded(&ctx.control_name, word))
    {
        return true;
    }
    if PHRASES.iter().any(|phrase| {
        contains_bounded(&ctx.control_name, phrase) || contains_bounded(&ctx.window_title, phrase)
    }) {
        return true;
    }
    press_has(action, "enter") && is_messenger(&ctx.foreground_process)
}

fn delete(action: &DesktopAction, control: &str, title: &str) -> bool {
    const WORDS: &[&str] = &["delete", "trash", "erase", "shred"];
    const PHRASES: &[&str] = &[
        "move to trash",
        "empty trash",
        "permanently delete",
        "delete file",
        "delete item",
        "remove item",
        "delete permanently",
    ];
    if press_has(action, "delete") {
        return true;
    }
    if WORDS.iter().any(|word| contains_bounded(control, word)) {
        return true;
    }
    PHRASES
        .iter()
        .any(|phrase| contains_bounded(control, phrase) || contains_bounded(title, phrase))
}

fn settings(control: &str, title: &str) -> bool {
    const PHRASES: &[&str] = &[
        "security settings",
        "change password",
        "reset password",
        "privacy settings",
        "user account control",
        "enable macro",
        "disable defender",
        "windows security",
    ];
    PHRASES
        .iter()
        .any(|phrase| contains_bounded(control, phrase) || contains_bounded(title, phrase))
}

fn press_has(action: &DesktopAction, key: &str) -> bool {
    match action {
        DesktopAction::Press { keys } => keys.iter().any(|item| item.eq_ignore_ascii_case(key)),
        _ => false,
    }
}

fn is_security_sequence(action: &DesktopAction) -> bool {
    let DesktopAction::Press { keys } = action else {
        return false;
    };
    let has = |name: &str| keys.iter().any(|item| item.eq_ignore_ascii_case(name));
    has("ctrl") && has("alt") && has("delete")
}

fn is_shell_target(target: &str) -> bool {
    const NAMES: &[&str] = &[
        "cmd",
        "powershell",
        "pwsh",
        "wt",
        "windowsterminal",
        "bash",
        "wsl",
        "conhost",
        "mintty",
        "wscript",
        "cscript",
        "mshta",
        "regsvr32",
        "rundll32",
        "sh",
    ];
    let bare = basename(target);
    if NAMES.contains(&bare.as_str()) {
        return true;
    }
    matches!(
        bare.rsplit('.').next().unwrap_or(""),
        "bat" | "cmd" | "ps1" | "vbs" | "scr" | "js" | "jse" | "wsf"
    )
}

fn is_terminal(ctx: &ActionContext) -> bool {
    const NAMES: &[&str] = &[
        "cmd",
        "powershell",
        "pwsh",
        "wt",
        "windowsterminal",
        "bash",
        "wsl",
        "conhost",
        "mintty",
        "wezterm",
        "alacritty",
        "kitty",
    ];
    if NAMES.contains(&basename(&ctx.foreground_process).as_str()) {
        return true;
    }
    contains_bounded(&ctx.window_title, "command prompt")
        || contains_bounded(&ctx.window_title, "windows powershell")
        || contains_bounded(&ctx.window_title, "windows terminal")
}

fn is_messenger(process: &str) -> bool {
    const NAMES: &[&str] = &[
        "outlook",
        "hxoutlook",
        "thunderbird",
        "slack",
        "teams",
        "msteams",
        "whatsapp",
        "discord",
        "telegram",
        "signal",
        "messenger",
    ];
    NAMES.contains(&basename(process).as_str())
}

fn basename(value: &str) -> String {
    let lowered = value.trim().to_ascii_lowercase();
    let base = lowered.rsplit(['\\', '/']).next().unwrap_or(&lowered);
    base.strip_suffix(".exe").unwrap_or(base).to_string()
}
