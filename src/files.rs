//! 文件面板的目录读取与选择状态（与界面框架无关）。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::model;

/// 文件面板中一行：目录或受支持的视频文件。
#[derive(Clone, Debug, Default)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size_label: String,
    pub modified_label: String,
}

/// 文件面板状态：当前目录、列出的条目与已勾选路径。
pub struct FilesPanelState {
    pub dir: PathBuf,
    pub entries: Vec<FileEntry>,
    pub selected: BTreeSet<PathBuf>,
}

impl FilesPanelState {
    /// 从用户主目录打开面板，初始勾选为空。
    pub fn new_home() -> Self {
        let dir = home_dir();
        let entries = read_file_entries(&dir).unwrap_or_default();
        Self { dir, entries, selected: BTreeSet::new() }
    }

    /// 切换到 `dir`；读取成功时替换目录与条目并保留勾选，失败时状态不变。
    pub fn navigate(&mut self, dir: &Path) -> bool {
        match read_file_entries(dir) {
            Ok(entries) => {
                self.dir = dir.to_path_buf();
                self.entries = entries;
                true
            }
            Err(_) => false,
        }
    }

    /// 进入父目录；已在根目录或读取失败时返回 false。
    pub fn up(&mut self) -> bool {
        match self.dir.parent() {
            Some(parent) => {
                let parent = parent.to_path_buf();
                self.navigate(&parent)
            }
            None => false,
        }
    }

    /// 切换单个路径的勾选状态。
    pub fn toggle(&mut self, path: &Path) {
        if !self.selected.remove(path) {
            self.selected.insert(path.to_path_buf());
        }
    }

    /// 按路径字典序返回已勾选的路径。
    pub fn chosen(&self) -> Vec<PathBuf> {
        self.selected.iter().cloned().collect()
    }
}

/// 用户主目录：Windows 优先 USERPROFILE，其余读 HOME，缺失时退回当前目录。
pub fn home_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(p) = std::env::var_os("USERPROFILE") {
            return PathBuf::from(p);
        }
    }
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// 是否属于面板列出的视频扩展名。
pub fn is_video_name(name: &str) -> bool {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).map(|s| s.to_ascii_lowercase());
    matches!(ext.as_deref(), Some("mkv" | "mp4" | "webm" | "mov" | "avi"))
}

/// 读取目录：跳过以 '.' 开头的隐藏项，目录在前、视频文件在后，各自按名称排序。
/// 各处 `metadata` 或修改时间读取失败时以占位符代替，不使整个读取失败。
pub fn read_file_entries(dir: &Path) -> std::io::Result<Vec<FileEntry>> {
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for item in std::fs::read_dir(dir)? {
        let Ok(item) = item else { continue; };
        let name = item.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') { continue; }
        let path = item.path();
        let meta = std::fs::metadata(&path).ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        if is_dir {
            dirs.push(FileEntry {
                name,
                path,
                is_dir: true,
                size_label: "—".into(),
                modified_label: file_mtime_label(meta.as_ref()),
            });
        } else if is_video_name(&name) {
            let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            files.push(FileEntry {
                name,
                path,
                is_dir: false,
                size_label: file_size_label(size),
                modified_label: file_mtime_label(meta.as_ref()),
            });
        }
    }
    dirs.sort_by(|a, b| a.name.cmp(&b.name));
    files.sort_by(|a, b| a.name.cmp(&b.name));
    dirs.extend(files);
    Ok(dirs)
}

/// 列表中的大小文案；0 字节显示占位符。
fn file_size_label(size: u64) -> String {
    if size == 0 { "—".to_string() } else { model::human_size(size as i64) }
}

/// 列表中的修改时间文案；元数据或时间不可得时显示占位符。
fn file_mtime_label(meta: Option<&std::fs::Metadata>) -> String {
    let Some(meta) = meta else { return "—".to_string(); };
    let Some(modified) = meta.modified().ok() else { return "—".to_string(); };
    let Ok(since) = modified.duration_since(std::time::UNIX_EPOCH) else { return "—".to_string(); };
    model::mtime_label(since.as_secs() as i64)
}

/// 路径面包屑文案：统一用 '/' 并用 ' › ' 连接各级；盘符 `C:` 也按一级显示。
pub fn breadcrumb(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let rooted = text.starts_with('/');
    let parts: Vec<&str> = text.split('/').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return if rooted { "/".to_string() } else { String::new() };
    }
    let mut out = if rooted { "/".to_string() } else { String::new() };
    for part in parts {
        if !out.is_empty() {
            out.push_str(" › ");
        }
        out.push_str(part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// 每个测试使用独立临时目录，避免并行互相干扰。
    fn temp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".dsh-tmp")
            .join(format!("files-test-{}-{}-{}", std::process::id(), tag, n));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 扩展名过滤不分区大小写() {
        assert!(is_video_name("A.MKV"));
        assert!(is_video_name("b.mp4"));
        assert!(is_video_name("c.WebM"));
        assert!(!is_video_name("d.txt"));
        assert!(!is_video_name("noext"));
    }

    #[test]
    fn 读取目录时目录在前文件在后并跳过隐藏项() {
        let dir = temp_dir("order");
        std::fs::create_dir_all(dir.join("zdir")).unwrap();
        std::fs::create_dir_all(dir.join("adir")).unwrap();
        std::fs::write(dir.join("b.mp4"), b"x").unwrap();
        std::fs::write(dir.join("a.mp4"), b"x").unwrap();
        std::fs::write(dir.join("c.txt"), b"x").unwrap();
        std::fs::write(dir.join(".hidden.mp4"), b"x").unwrap();
        let entries = read_file_entries(&dir).unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["adir", "zdir", "a.mp4", "b.mp4"]);
        assert!(entries[0].is_dir);
        assert!(!entries[2].is_dir);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn 选择切换与导航状态() {
        let dir = temp_dir("nav");
        let child = dir.join("child");
        std::fs::create_dir_all(&child).unwrap();
        let mut state = FilesPanelState { dir: dir.clone(), entries: Vec::new(), selected: BTreeSet::new() };
        assert!(state.navigate(&child));
        assert_eq!(state.dir, child);
        state.toggle(&child.join("x.mp4"));
        assert_eq!(state.selected.len(), 1);
        state.toggle(&child.join("x.mp4"));
        assert!(state.selected.is_empty());
        assert!(state.up());
        assert_eq!(state.dir, dir);
        assert!(!state.navigate(&dir.join("missing")));
        assert_eq!(state.dir, dir);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn 面包屑与主目录() {
        assert_eq!(breadcrumb(Path::new("/a/b/c")), "/ › a › b › c");
        assert_eq!(breadcrumb(Path::new("C:\\Users\\me")), "C: › Users › me");
        assert!(!home_dir().as_os_str().is_empty());
    }
}
