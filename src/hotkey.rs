//! 快捷鍵字串解析與產生，例如 "F7"、"Shift+F9"。
//! 沿用 QuickExit 的格式，但只開放「工具自己不會送出、打字也用不到」的按鍵。

use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12; // Alt
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_LWIN: u16 = 0x5B;
pub const VK_RWIN: u16 = 0x5C;

/// (ctrl, alt, shift, win)
pub type Mods = (bool, bool, bool, bool);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub mods: Mods,
    pub vk: u16,
    pub text: String,
}

const NAMED_KEYS: &[(&str, u16)] = &[
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("Home", 0x24),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Pause", 0x13),
    ("ScrollLock", 0x91),
];

pub fn parse_key(name: &str) -> Option<u16> {
    let n = name.trim().to_ascii_lowercase();
    if let Some(i) = n.strip_prefix('f').and_then(|s| s.parse::<u16>().ok()) {
        return (1..=24).contains(&i).then(|| 0x70 + i - 1);
    }
    if let Some(i) = n.strip_prefix("numpad").and_then(|s| s.parse::<u16>().ok()) {
        return (i <= 9).then_some(0x60 + i);
    }
    NAMED_KEYS.iter().find(|(k, _)| k.eq_ignore_ascii_case(&n)).map(|&(_, vk)| vk)
}

/// 按鍵名稱（parse_key 的反向）；不開放的按鍵回傳 None
pub fn key_name(vk: u16) -> Option<String> {
    match vk {
        0x70..=0x87 => Some(format!("F{}", vk - 0x70 + 1)),
        0x60..=0x69 => Some(format!("Numpad{}", vk - 0x60)),
        _ => NAMED_KEYS.iter().find(|(_, v)| *v == vk).map(|(n, _)| n.to_string()),
    }
}

pub fn parse_hotkey(s: &str) -> Result<Hotkey, String> {
    let text = s.trim().to_string();
    let parts: Vec<&str> = text.split('+').map(str::trim).collect();
    let (last, names) = parts.split_last().unwrap();
    let vk = parse_key(last).ok_or_else(|| {
        format!("不能用 \"{last}\" 當快捷鍵（可用 F1–F24、Numpad0–9、Insert、Delete、Home、PageUp、PageDown、Pause、ScrollLock）")
    })?;
    let mut mods = (false, false, false, false);
    for m in names {
        match m.to_ascii_lowercase().as_str() {
            "ctrl" => mods.0 = true,
            "alt" => mods.1 = true,
            "shift" => mods.2 = true,
            "win" => mods.3 = true,
            other => return Err(format!("\"{other}\" 不是修飾鍵（只能用 Ctrl / Alt / Shift / Win）")),
        }
    }
    Ok(Hotkey { mods, vk, text })
}

pub fn is_down(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

/// 目前按住的修飾鍵
pub fn current_modifiers() -> Mods {
    (is_down(VK_CONTROL), is_down(VK_MENU), is_down(VK_SHIFT), is_down(VK_LWIN) || is_down(VK_RWIN))
}

/// 依修飾鍵＋觸發鍵組出快捷鍵字串（錄製快捷鍵用）
pub fn format_combo(mods: Mods, vk: u16) -> Option<String> {
    let mut s = String::new();
    for (on, name) in [(mods.0, "Ctrl+"), (mods.1, "Alt+"), (mods.2, "Shift+"), (mods.3, "Win+")] {
        if on {
            s.push_str(name);
        }
    }
    s.push_str(&key_name(vk)?);
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_format() {
        assert_eq!(parse_hotkey("F8").unwrap().vk, 0x77);
        let h = parse_hotkey(" ctrl + Shift+f9 ").unwrap();
        assert_eq!((h.mods, h.vk), ((true, false, true, false), 0x78));
        assert_eq!(format_combo(h.mods, h.vk).unwrap(), "Ctrl+Shift+F9");
    }

    #[test]
    fn rejects_keys_used_by_typing() {
        for s in ["", "A", "V", "Space", "Enter", "End", "Backspace", "Ctrl+", "F25", "Q+F9"] {
            assert!(parse_hotkey(s).is_err(), "{s}");
        }
    }

    #[test]
    fn key_name_roundtrip() {
        for vk in 0u16..=0xFF {
            if let Some(name) = key_name(vk) {
                assert_eq!(parse_key(&name), Some(vk));
            }
        }
    }
}
