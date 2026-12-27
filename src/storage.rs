//! 设置与播放历史的存取。JSON 结构和键与 Fyne 版兼容，文件放在用户配置目录的 mvPlayer 子目录。

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::layout::Layout;

pub const DEFAULT_COMBINATION_WAIT_SECS: u32 = 10;
pub const MAX_COMBINATION_WAIT_SECS: u32 = 600;
pub const MAX_COMBINATIONS: usize = 100;

pub fn default_combination_wait_secs() -> u32 {
    DEFAULT_COMBINATION_WAIT_SECS
}

pub fn default_rates() -> Vec<String> {
    ["0.5×", "0.75×", "1.0×", "1.25×", "1.5×", "2.0×", "3.0×", "4.0×", "6.0×", "8.0×"]
        .into_iter()
        .map(str::to_string)
        .collect()
}

pub fn default_steps() -> Vec<String> {
    ["10s", "30s", "60s", "120s"]
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// 设置面板字段；`combination_wait_secs` 是历史组合的自动记住等待秒数。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub rates: Vec<String>,
    pub steps: Vec<String>,
    pub history: bool,
    #[serde(default = "default_combination_wait_secs")]
    pub combination_wait_secs: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            rates: default_rates(),
            steps: default_steps(),
            history: true,
            combination_wait_secs: DEFAULT_COMBINATION_WAIT_SECS,
        }
    }
}

impl Settings {
    pub fn normalized(mut self) -> Self {
        if self.rates.is_empty() {
            self.rates = default_rates();
        }
        if self.steps.is_empty() {
            self.steps = default_steps();
        }
        self.combination_wait_secs = self.combination_wait_secs.min(MAX_COMBINATION_WAIT_SECS);
        self
    }

    pub fn rate_choices(&self) -> Vec<String> {
        self.rates.clone()
    }

    pub fn step_choices(&self) -> Vec<String> {
        self.steps.clone()
    }

    /// 与 Fyne `Settings.Save` 相同的 JSON 字段；`applySettings` 负责先 normalized。
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        atomic_write(path, &bytes)
    }
}

/// 读取设置；任何读取/解析错误均回落默认值（Fyne 行为）。
pub fn load_settings(path: &Path) -> Settings {
    let Ok(bytes) = fs::read(path) else {
        return Settings::default();
    };
    let Ok(settings) = serde_json::from_slice::<Settings>(&bytes) else {
        return Settings::default();
    };
    settings.normalized()
}

/// 一条播放历史。对应 Fyne `history.Entry` 的 JSON tag。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoryEntry {
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub updated_at: i64,
}

impl HistoryEntry {
    /// 文件版本键：绝对路径 + 大小 + mtime 秒。
    pub fn key(&self) -> String {
        format!("{}|{}|{}", self.path, self.size, self.mtime)
    }

    /// 仅当记录位置离结尾还有 5 秒以上时自动续播。
    pub fn resumable(&self) -> bool {
        if self.position_ms <= 0 {
            return false;
        }
        if self.duration_ms > 0 && self.position_ms >= self.duration_ms - 5000 {
            return false;
        }
        true
    }
}

fn version_one() -> i32 {
    1
}

/// 持久化的 `history.json` 文档。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryStore {
    #[serde(default = "version_one")]
    pub version: i32,
    #[serde(default)]
    pub entries: BTreeMap<String, HistoryEntry>,
}

impl Default for HistoryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl HistoryStore {
    pub fn new() -> Self {
        Self { version: 1, entries: BTreeMap::new() }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, path: &str, size: i64, mtime: i64) -> Option<&HistoryEntry> {
        let key = format!("{path}|{size}|{mtime}");
        self.entries.get(&key)
    }

    pub fn put(&mut self, entry: HistoryEntry) {
        self.entries.insert(entry.key(), entry);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn remove(&mut self, path: &str, size: i64, mtime: i64) {
        self.entries.remove(&format!("{path}|{size}|{mtime}"));
    }

    /// 只保留最近 `max` 条；0 表示不剪。
    pub fn prune(&mut self, max: usize) {
        if max == 0 || self.entries.len() <= max {
            return;
        }
        let mut all: Vec<(String, i64)> = self
            .entries
            .iter()
            .map(|(k, e)| (k.clone(), e.updated_at))
            .collect();
        all.sort_by(|a, b| b.1.cmp(&a.1));
        for (key, _) in all.into_iter().skip(max) {
            self.entries.remove(&key);
        }
    }

    /// 最近更新的排前面，供历史面板使用。
    pub fn sorted_entries(&self) -> Vec<HistoryEntry> {
        let mut entries: Vec<HistoryEntry> = self.entries.values().cloned().collect();
        entries.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        entries
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        atomic_write(path, &bytes)
    }
}

/// 读取历史。不存在返回空 store；损坏文件返回错误，由调用方决定是否使用空 store（Fyne 会忽略错误）。
pub fn load_history(path: &Path) -> io::Result<HistoryStore> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(HistoryStore::new()),
        Err(err) => Err(err),
    }
}

/// 一条历史组合：布局 + 按已加载槽位顺序排列的文件路径。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CombinationEntry {
    pub layout: Layout,
    pub files: Vec<String>,
    pub remembered_at: i64,
}

impl CombinationEntry {
    pub fn is_valid(&self) -> bool {
        !self.files.is_empty()
            && self.files.len() <= 4
            && self.layout.valid_for(self.files.len())
            && self.files.iter().all(|path| !path.is_empty())
    }
}

/// 持久化的 `combinations.json` 文档。与 Fyne 兼容的 history.json 分开，避免被 Fyne 保存时丢掉。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CombinationStore {
    #[serde(default = "version_one")]
    pub version: i32,
    #[serde(default)]
    pub combinations: Vec<CombinationEntry>,
}

impl Default for CombinationStore {
    fn default() -> Self { Self::new() }
}

impl CombinationStore {
    pub fn new() -> Self { Self { version: 1, combinations: Vec::new() } }
    pub fn len(&self) -> usize { self.combinations.len() }
    pub fn is_empty(&self) -> bool { self.combinations.is_empty() }
    pub fn entries(&self) -> &[CombinationEntry] { &self.combinations }

    /// 同一个（布局，有序文件列表）只保留一条；重复记住只更新时间，不产生重复行。
    pub fn put(&mut self, entry: CombinationEntry) {
        if !entry.is_valid() { return; }
        if let Some(existing) = self.combinations.iter_mut().find(|it|
            it.layout == entry.layout && it.files == entry.files
        ) {
            if entry.remembered_at >= existing.remembered_at {
                existing.remembered_at = entry.remembered_at;
            }
        } else {
            self.combinations.push(entry);
        }
    }

    pub fn clear(&mut self) { self.combinations.clear(); }

    /// 只保留最近 `max` 条；0 表示不剪（沿用 HistoryStore::prune 的约定）。
    pub fn prune(&mut self, max: usize) {
        if max == 0 || self.combinations.len() <= max { return; }
        self.combinations.sort_by(|a, b| b.remembered_at.cmp(&a.remembered_at));
        self.combinations.truncate(max);
    }

    /// 最近记住的排前面，供“历史组合”面板使用。
    pub fn sorted_entries(&self) -> Vec<CombinationEntry> {
        let mut entries = self.combinations.clone();
        entries.sort_by(|a, b| b.remembered_at.cmp(&a.remembered_at));
        entries
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        atomic_write(path, &bytes)
    }
}

/// 读取组合历史；不存在返回空 store；损坏文件返回错误，由调用方决定回落空 store。
pub fn load_combinations(path: &Path) -> io::Result<CombinationStore> {
    match fs::read(path) {
        Ok(bytes) => {
            let parsed: CombinationStore = serde_json::from_slice(&bytes)
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
            let mut normalized = CombinationStore::new();
            for entry in parsed.combinations { normalized.put(entry); }
            Ok(normalized)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(CombinationStore::new()),
        Err(err) => Err(err),
    }
}

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 读取路径的大小与 mtime 秒（以 Unix 秒计）。
pub fn file_stat(path: &Path) -> Option<(i64, i64)> {
    let meta = fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    Some((meta.len() as i64, mtime))
}

/// 与 Go `os.UserConfigDir()` 相同的目录选择（只承诺 Windows 口径被本轮实测）。
pub fn user_config_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata);
        }
        return home_dir().join("AppData").join("Roaming");
    }
    #[cfg(target_os = "macos")]
    {
        return home_dir().join("Library").join("Application Support");
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            return PathBuf::from(xdg);
        }
        return home_dir().join(".config");
    }
}

fn home_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            return PathBuf::from(profile);
        }
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// history.json 与 settings.json 的共同目录。
pub fn app_data_dir() -> PathBuf {
    user_config_dir().join("mvPlayer")
}

fn temp_path(path: &Path) -> PathBuf {
    let mut tmp: OsString = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    PathBuf::from(tmp)
}

/// 写同目录 .tmp 再 rename（Fyne 的两个存储都是这样做的）。
fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = temp_path(path);
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_DIR: AtomicU64 = AtomicU64::new(0);

    fn test_dir(name: &str) -> PathBuf {
        let n = NEXT_TEST_DIR.fetch_add(1, Ordering::SeqCst);
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".dsh-tmp")
            .join(format!("unit-{name}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn settings_roundtrip_and_defaults() {
        let dir = test_dir("settings");
        let path = dir.join("settings.json");
        assert_eq!(load_settings(&path), Settings::default());
        let mut s = Settings::default();
        s.rates = vec!["1×".into(), "2×".into()];
        s.steps = vec!["5s".into()];
        s.history = false;
        s.combination_wait_secs = 25;
        s.save(&path).unwrap();
        assert_eq!(load_settings(&path), s);
        fs::write(&path, "{broken").unwrap();
        assert_eq!(load_settings(&path), Settings::default());
        fs::write(&path, r#"{"rates":[],"history":false}"#).unwrap();
        let loaded = load_settings(&path);
        assert_eq!(loaded.rates, default_rates());
        assert_eq!(loaded.steps, default_steps());
        assert!(!loaded.history);
        assert_eq!(loaded.combination_wait_secs, DEFAULT_COMBINATION_WAIT_SECS);
        fs::write(&path, r#"{"combination_wait_secs":999}"#).unwrap();
        let loaded = load_settings(&path);
        assert_eq!(loaded.combination_wait_secs, MAX_COMBINATION_WAIT_SECS);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn combination_store_roundtrip_dedupe_and_prune() {
        let dir = test_dir("combinations");
        let path = dir.join("combinations.json");
        assert_eq!(load_combinations(&path).unwrap().len(), 0);
        let mut store = CombinationStore::new();
        let two = CombinationEntry { layout: Layout::TwoV, files: vec!["C:/v/a.mp4".into(), "C:/v/b.mp4".into()], remembered_at: 10 };
        store.put(two.clone());
        store.put(CombinationEntry { layout: Layout::TwoH, files: two.files.clone(), remembered_at: 20 });
        let mut repeat = two.clone(); repeat.remembered_at = 30;
        store.put(repeat);
        assert_eq!(store.len(), 2);
        assert_eq!(store.sorted_entries()[0].layout, Layout::TwoV);
        assert_eq!(store.sorted_entries()[0].remembered_at, 30);
        assert_eq!(store.sorted_entries()[1].layout, Layout::TwoH);
        // Same layout and files but a different slot order is a different combination.
        store.put(CombinationEntry { layout: Layout::TwoV, files: vec!["C:/v/b.mp4".into(), "C:/v/a.mp4".into()], remembered_at: 15 });
        assert_eq!(store.len(), 3);
        store.save(&path).unwrap();
        let loaded = load_combinations(&path).unwrap();
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded.sorted_entries()[0].remembered_at, 30);
        fs::write(&path, r#"{"version":1,"combinations":[{"layout":"one","files":["a","b"],"remembered_at":1},{"layout":"two_v","files":["a","b"],"remembered_at":2}]}"#).unwrap();
        assert_eq!(load_combinations(&path).unwrap().len(), 1);
        let mut store = CombinationStore::new();
        for i in 0..5 { store.put(CombinationEntry { layout: Layout::One, files: vec![format!("C:/v/{i}.mp4")], remembered_at: i }); }
        store.prune(3);
        assert_eq!(store.len(), 3);
        assert_eq!(store.sorted_entries().first().unwrap().remembered_at, 4);
        assert!(!store.sorted_entries().iter().any(|e| e.remembered_at == 0));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_roundtrip_prune_and_file_key() {
        let dir = test_dir("history");
        let path = dir.join("history.json");
        assert_eq!(load_history(&path).unwrap().len(), 0);
        let mut h = HistoryStore::new();
        for i in 0..205 {
            let p = format!("C:/v/{i}.mkv");
            h.put(HistoryEntry {
                path: p,
                size: 1,
                mtime: 2,
                position_ms: i,
                duration_ms: 0,
                updated_at: i,
            });
        }
        h.save(&path).unwrap();
        let mut loaded = load_history(&path).unwrap();
        assert_eq!(loaded.len(), 205);
        assert_eq!(loaded.get("C:/v/42.mkv", 1, 2).unwrap().position_ms, 42);
        assert!(loaded.get("C:/v/42.mkv", 1, 3).is_none());
        loaded.prune(200);
        assert_eq!(loaded.len(), 200);
        assert!(loaded.get("C:/v/4.mkv", 1, 2).is_none());
        assert!(loaded.get("C:/v/5.mkv", 1, 2).is_some());
        let sorted = loaded.sorted_entries();
        assert_eq!(sorted.first().unwrap().updated_at, 204);
        fs::write(&path, "not json").unwrap();
        assert!(load_history(&path).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resumable_has_the_five_second_end_guard() {
        let mut e = HistoryEntry {
            path: "p".into(), size: 0, mtime: 0,
            position_ms: 1, duration_ms: 10_000, updated_at: 0,
        };
        assert!(e.resumable());
        e.position_ms = 5000;
        assert!(!e.resumable());
        e.position_ms = 4999;
        assert!(e.resumable());
        e.position_ms = 0;
        assert!(!e.resumable());
        e.position_ms = 100; e.duration_ms = 0;
        assert!(e.resumable());
    }
}
