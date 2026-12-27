//! 兌換碼清單與進度檔（progress.json，放在 exe 同一個資料夾）

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// 還沒送出
    Pending,
    /// 已按確認，但沒看到結果（中途停止或當掉）
    Unknown,
    LikelyOk,
    LikelyFail,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Pending => "未處理",
            Status::Unknown => "結果不明",
            Status::LikelyOk => "可能成功",
            Status::LikelyFail => "可能失敗",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Item {
    pub code: String,
    pub status: Status,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub shot: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Pending,
    /// 可能失敗與結果不明
    Failed,
}

impl Which {
    pub fn matches(self, s: Status) -> bool {
        match self {
            Which::Pending => s == Status::Pending,
            Which::Failed => matches!(s, Status::LikelyFail | Status::Unknown),
        }
    }
}

/// 拆解貼上的文字：換行、空白、逗號（含全形）、頓號、分號都可分隔；轉大寫、去重。
/// 回傳 (兌換碼, 略過的過短項目數)
pub fn parse_codes(text: &str) -> (Vec<String>, usize) {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut short = 0;
    for part in text.split(|c: char| c.is_whitespace() || c.is_control() || ",，、;；\u{feff}\u{200b}".contains(c)) {
        let code = part.trim_matches(|c| "\"'[]".contains(c)).to_uppercase();
        if code.is_empty() {
            continue;
        }
        if code.chars().count() < 4 {
            short += 1;
        } else if seen.insert(code.clone()) {
            out.push(code);
        }
    }
    (out, short)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Added {
    pub added: usize,
    pub existing: usize,
    pub short: usize,
}

#[derive(Serialize, Deserialize)]
struct FileFormat {
    version: u32,
    items: Vec<Item>,
}

/// 清單。每次修改都立即寫檔；寫檔失敗時記憶體內容也不變。
pub struct Store {
    path: PathBuf,
    items: Vec<Item>,
}

impl Store {
    /// 讀取進度。檔案壞掉時改名保留，回傳空清單與警告
    pub fn load(path: PathBuf) -> Result<(Self, Option<String>), String> {
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Self { path, items: Vec::new() }, None));
            }
            Err(e) => return Err(format!("無法讀取進度檔 {}：{e}", path.display())),
        };
        match serde_json::from_str::<FileFormat>(&text) {
            Ok(f) => Ok((Self { path, items: f.items }, None)),
            Err(e) => {
                let mut n = 1;
                let backup = loop {
                    let p = path.with_file_name(format!("progress.broken-{n}.json"));
                    if !p.exists() {
                        break p;
                    }
                    n += 1;
                };
                std::fs::rename(&path, &backup).map_err(|e| format!("進度檔損壞，且無法改名備份：{e}"))?;
                let msg = format!("進度檔格式錯誤（{e}），原檔已保留為 {}", backup.display());
                Ok((Self { path, items: Vec::new() }, Some(msg)))
            }
        }
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn codes(&self, which: Which) -> Vec<String> {
        self.items.iter().filter(|i| which.matches(i.status)).map(|i| i.code.clone()).collect()
    }

    fn commit(&mut self, items: Vec<Item>) -> Result<(), String> {
        let file = FileFormat { version: 1, items };
        let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
        write_atomic(&self.path, text.as_bytes())
            .map_err(|e| format!("無法寫入進度檔 {}：{e}", self.path.display()))?;
        self.items = file.items;
        Ok(())
    }

    pub fn add_text(&mut self, text: &str) -> Result<Added, String> {
        let (codes, short) = parse_codes(text);
        let have: HashSet<&str> = self.items.iter().map(|i| i.code.as_str()).collect();
        let total = codes.len();
        let new: Vec<Item> = codes
            .into_iter()
            .filter(|c| !have.contains(c.as_str()))
            .map(|code| Item {
                code,
                status: Status::Pending,
                note: String::new(),
                time: String::new(),
                shot: String::new(),
            })
            .collect();
        let added = new.len();
        if added > 0 {
            let mut items = self.items.clone();
            items.extend(new);
            self.commit(items)?;
        }
        Ok(Added { added, existing: total - added, short })
    }

    pub fn update(&mut self, code: &str, f: impl FnOnce(&mut Item)) -> Result<(), String> {
        let mut items = self.items.clone();
        if let Some(i) = items.iter_mut().find(|i| i.code == code) {
            f(i);
        }
        self.commit(items)
    }

    pub fn retain(&mut self, keep: impl FnMut(&Item) -> bool) -> Result<(), String> {
        let mut items = self.items.clone();
        items.retain(keep);
        self.commit(items)
    }

    /// 網頁「匯入已兌換」吃的格式：JSON 字串陣列
    pub fn export_json(&self, only_ok: bool) -> (String, usize) {
        let codes: Vec<&str> = self
            .items
            .iter()
            .filter(|i| if only_ok { i.status == Status::LikelyOk } else { i.status != Status::Pending })
            .map(|i| i.code.as_str())
            .collect();
        (serde_json::to_string_pretty(&codes).unwrap(), codes.len())
    }
}

/// 先寫暫存檔再改名取代，寫到一半當掉也不會弄壞原檔
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("redeem-helper-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("progress.json")
    }

    #[test]
    fn parses_separators_case_and_duplicates() {
        let (codes, short) = parse_codes("abc123\nDEF456\r\n def456 ,GH12，jk\t  燕雲十六聲\u{feff}");
        assert_eq!(codes, ["ABC123", "DEF456", "GH12", "燕雲十六聲"]);
        assert_eq!(short, 1);
        // 匯出的 JSON 直接貼回來也看得懂
        assert_eq!(parse_codes("[\"ABC123\", \"DEF456\"]").0, ["ABC123", "DEF456"]);
    }

    #[test]
    fn survives_restart_and_exports() {
        let path = temp_path("restart");
        let (mut s, _) = Store::load(path.clone()).unwrap();
        assert_eq!(s.add_text("aaaa bbbb cccc dddd").unwrap().added, 4);
        s.update("AAAA", |i| i.status = Status::LikelyOk).unwrap();
        s.update("BBBB", |i| i.status = Status::LikelyFail).unwrap();
        s.update("CCCC", |i| i.status = Status::Unknown).unwrap();

        let (mut s, warn) = Store::load(path.clone()).unwrap();
        assert!(warn.is_none());
        assert_eq!(s.codes(Which::Pending), ["DDDD"]);
        assert_eq!(s.codes(Which::Failed), ["BBBB", "CCCC"]);
        let all: Vec<String> = serde_json::from_str(&s.export_json(false).0).unwrap();
        assert_eq!(all, ["AAAA", "BBBB", "CCCC"]);
        let ok: Vec<String> = serde_json::from_str(&s.export_json(true).0).unwrap();
        assert_eq!(ok, ["AAAA"]);
        // 再貼一次不會重置已處理的項目
        assert_eq!(s.add_text("AAAA eeee").unwrap(), Added { added: 1, existing: 1, short: 0 });
        assert_eq!(s.items()[0].status, Status::LikelyOk);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn broken_file_is_kept() {
        let path = temp_path("broken");
        std::fs::write(&path, "{oops").unwrap();
        let (s, warn) = Store::load(path.clone()).unwrap();
        assert!(s.items().is_empty() && warn.is_some());
        let backup = path.with_file_name("progress.broken-1.json");
        assert_eq!(std::fs::read_to_string(backup).unwrap(), "{oops");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
