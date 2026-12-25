use crate::ConfigError;

pub const DEFAULT_HOTKEY: &str = "Ctrl+Alt+V";

pub fn normalize_hotkey(hotkey: &str) -> Result<String, ConfigError> {
    let mut control = false;
    let mut alt = false;
    let mut shift = false;
    let mut key = None;

    for part in hotkey.split('+') {
        let part = part.trim();
        if part.is_empty() {
            return Err(ConfigError::new("hotkey contains an empty component"));
        }
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => set_modifier(&mut control, "Ctrl")?,
            "alt" => set_modifier(&mut alt, "Alt")?,
            "shift" => set_modifier(&mut shift, "Shift")?,
            "win" | "windows" | "meta" | "cmd" | "command" => {
                return Err(ConfigError::new(
                    "Windows logo hotkeys are not supported for Clipboard",
                ))
            }
            _ => {
                if key.is_some() {
                    return Err(ConfigError::new("hotkey must contain exactly one key"));
                }
                key = Some(canonical_key(part)?);
            }
        }
    }

    if !control && !alt {
        return Err(ConfigError::new("hotkey requires Ctrl or Alt"));
    }
    let key = key.ok_or_else(|| ConfigError::new("hotkey is missing a key"))?;
    let mut normalized = Vec::new();
    if control {
        normalized.push("Ctrl");
    }
    if alt {
        normalized.push("Alt");
    }
    if shift {
        normalized.push("Shift");
    }
    normalized.push(&key);
    Ok(normalized.join("+"))
}

fn set_modifier(modifier: &mut bool, name: &str) -> Result<(), ConfigError> {
    if *modifier {
        return Err(ConfigError::new(format!("duplicate {name} modifier")));
    }
    *modifier = true;
    Ok(())
}

fn canonical_key(key: &str) -> Result<String, ConfigError> {
    if key.len() == 1 && key.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Ok(key.to_ascii_uppercase());
    }
    let lowercase = key.to_ascii_lowercase();
    if let Some(number) = lowercase.strip_prefix('f') {
        if let Ok(number) = number.parse::<u8>() {
            if (1..=24).contains(&number) {
                return Ok(format!("F{number}"));
            }
        }
    }
    let named = match lowercase.as_str() {
        "space" => "Space",
        "enter" => "Enter",
        "escape" | "esc" => "Escape",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "insert" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "arrowup" | "up" => "ArrowUp",
        "arrowdown" | "down" => "ArrowDown",
        "arrowleft" | "left" => "ArrowLeft",
        "arrowright" | "right" => "ArrowRight",
        _ => return Err(ConfigError::new(format!("unsupported hotkey key: {key}"))),
    };
    Ok(named.to_owned())
}
