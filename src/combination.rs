//! “历史组合”的签名与纯时间状态机。签名 = 布局 + 按槽位顺序的已加载文件路径。

use std::time::{Duration, Instant};

use crate::layout::Layout;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CombinationSignature {
    pub layout: Layout,
    pub files: Vec<String>,
}

impl CombinationSignature {
    // 不能把空组合或与布局路数不匹配的组合当作可记住的组合。
    pub fn new(layout: Layout, files: Vec<String>) -> Option<Self> {
        if files.is_empty()
            || files.len() > 4
            || !layout.valid_for(files.len())
            || files.iter().any(|path| path.is_empty())
        {
            return None;
        }
        Some(Self { layout, files })
    }
}

#[derive(Default)]
pub struct CombinationWatch {
    watched: Option<Watched>,
}

struct Watched {
    signature: CombinationSignature,
    since: Instant,
    recorded: bool,
}

impl CombinationWatch {
    pub fn new() -> Self { Self::default() }

    /// 观察当前组合；返回 Some 表示这一段稳定组合刚刚达到等待时间，需要写入历史。
    /// 同一段稳定组合只返回一次；签名变化、清空或等待时间为 0 时重新开始。
    pub fn observe(
        &mut self,
        signature: Option<CombinationSignature>,
        now: Instant,
        wait: Duration,
    ) -> Option<CombinationSignature> {
        if wait.is_zero() {
            self.watched = None;
            return None;
        }
        let Some(signature) = signature else {
            self.watched = None;
            return None;
        };
        if let Some(watched) = self.watched.as_mut() {
            if watched.signature == signature {
                if !watched.recorded && now.saturating_duration_since(watched.since) >= wait {
                    watched.recorded = true;
                    return Some(signature);
                }
                return None;
            }
        }
        self.watched = Some(Watched { signature, since: now, recorded: false });
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sig(layout: Layout, files: &[&str]) -> CombinationSignature {
        CombinationSignature::new(layout, files.iter().map(|s| s.to_string()).collect()).unwrap()
    }

    #[test]
    fn records_once_after_the_wait() {
        let t0 = Instant::now();
        let a = sig(Layout::TwoV, &["C:/v/a.mp4", "C:/v/b.mp4"]);
        let mut watch = CombinationWatch::new();
        assert_eq!(watch.observe(Some(a.clone()), t0, Duration::from_secs(10)), None);
        assert_eq!(watch.observe(Some(a.clone()), t0 + Duration::from_millis(9999), Duration::from_secs(10)), None);
        assert_eq!(watch.observe(Some(a.clone()), t0 + Duration::from_secs(10), Duration::from_secs(10)), Some(a.clone()));
        assert_eq!(watch.observe(Some(a), t0 + Duration::from_secs(30), Duration::from_secs(10)), None);
    }

    #[test]
    fn signature_change_restarts_the_clock() {
        let t0 = Instant::now();
        let a = sig(Layout::TwoV, &["C:/v/a.mp4", "C:/v/b.mp4"]);
        let b = sig(Layout::TwoV, &["C:/v/b.mp4", "C:/v/a.mp4"]);
        let mut watch = CombinationWatch::new();
        assert_eq!(watch.observe(Some(a.clone()), t0, Duration::from_secs(10)), None);
        assert_eq!(watch.observe(Some(b.clone()), t0 + Duration::from_secs(8), Duration::from_secs(10)), None);
        assert_eq!(watch.observe(Some(b.clone()), t0 + Duration::from_secs(17), Duration::from_secs(10)), None);
        assert_eq!(watch.observe(Some(b.clone()), t0 + Duration::from_secs(18), Duration::from_secs(10)), Some(b));
        assert_eq!(watch.observe(Some(a.clone()), t0 + Duration::from_secs(19), Duration::from_secs(10)), None);
        assert_eq!(watch.observe(Some(a.clone()), t0 + Duration::from_secs(29), Duration::from_secs(10)), Some(a));
    }

    #[test]
    fn empty_or_disabled_clears_the_watch() {
        let t0 = Instant::now();
        let a = sig(Layout::One, &["C:/v/a.mp4"]);
        let mut watch = CombinationWatch::new();
        assert_eq!(watch.observe(Some(a.clone()), t0, Duration::from_secs(10)), None);
        assert_eq!(watch.observe(None, t0 + Duration::from_secs(5), Duration::from_secs(10)), None);
        assert_eq!(watch.observe(Some(a.clone()), t0 + Duration::from_secs(6), Duration::from_secs(10)), None);
        assert_eq!(watch.observe(Some(a.clone()), t0 + Duration::from_secs(15), Duration::from_secs(10)), None);
        assert_eq!(watch.observe(Some(a.clone()), t0 + Duration::from_secs(16), Duration::from_secs(10)), Some(a.clone()));
        assert_eq!(watch.observe(Some(a.clone()), t0 + Duration::from_secs(100), Duration::from_secs(0)), None);
        assert_eq!(watch.observe(Some(a.clone()), t0 + Duration::from_secs(101), Duration::from_secs(10)), None);
        assert_eq!(watch.observe(Some(a.clone()), t0 + Duration::from_secs(111), Duration::from_secs(10)), Some(a));
    }

    #[test]
    fn shortened_wait_applies_to_the_current_stable_period() {
        let t0 = Instant::now();
        let a = sig(Layout::TwoH, &["C:/v/a.mp4", "C:/v/b.mp4"]);
        let mut watch = CombinationWatch::new();
        assert_eq!(watch.observe(Some(a.clone()), t0, Duration::from_secs(10)), None);
        assert_eq!(watch.observe(Some(a.clone()), t0 + Duration::from_secs(5), Duration::from_secs(3)), Some(a));
    }

    #[test]
    fn rejects_mismatched_or_incomplete_signatures() {
        assert!(CombinationSignature::new(Layout::One, vec![]).is_none());
        assert!(CombinationSignature::new(Layout::TwoV, vec!["a".into()]).is_none());
        assert!(CombinationSignature::new(Layout::Four, vec!["a".into(), "b".into(), "c".into(), "d".into()]).is_some());
        assert!(CombinationSignature::new(Layout::One, vec!["".into()]).is_none());
        let a = sig(Layout::One, &["a"]);
        let b = sig(Layout::Four, &["a", "a", "a", "a"]);
        assert_ne!(a, b);
    }
}
