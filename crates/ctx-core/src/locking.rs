//! 跨行程 file lock（P10 三件套之二；範圍含 registry.yaml）。對應 Python `repo_context/locking.py`。
//!
//! 單一 lock 檔守全 spine repo 的寫入（spine events ＋ registry.yaml），
//! O_CREAT|O_EXCL 原子建檔（檔內寫持鎖者 pid）；持鎖行程異常死亡以 stale 秒數回收。
//! 這是與 Python 版共用的合約：兩邊同時寫同一個 spine 時靠它互斥。
//! 鎖不可重入：持鎖期間別再呼叫會拿同一把鎖的函式（會等到 timeout）。

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::{Error, Result};

/// 等鎖時多久看一次。Python 版是 50 ms；一次持鎖只有幾毫秒，隔那麼久才看，同時寫的人會白等。
const POLL: Duration = Duration::from_millis(5);

/// 對應 `locking.FileLock`（設定；`acquire` 拿到 [`LockGuard`]）。
#[derive(Debug, Clone)]
pub struct FileLock {
    pub lock_path: PathBuf,
    pub timeout: Duration,
    pub stale: Duration,
}

/// 持鎖期間的守衛；drop＝釋放（關檔＋刪鎖檔）。
#[derive(Debug)]
pub struct LockGuard {
    path: PathBuf,
    file: Option<File>,
}

impl FileLock {
    /// 對應 `FileLock(lock_path)`：timeout 10 秒、stale 120 秒。
    pub fn new(lock_path: impl Into<PathBuf>) -> Self {
        FileLock {
            lock_path: lock_path.into(),
            timeout: Duration::from_secs(10),
            stale: Duration::from_secs(120),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_stale(mut self, stale: Duration) -> Self {
        self.stale = stale;
        self
    }

    /// 對應 `FileLock.acquire`。逾時回 `Error::LockTimeout`。
    pub fn acquire(&self) -> Result<LockGuard> {
        let deadline = Instant::now() + self.timeout;
        loop {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&self.lock_path)
            {
                Ok(mut f) => {
                    f.write_all(std::process::id().to_string().as_bytes())?;
                    return Ok(LockGuard {
                        path: self.lock_path.clone(),
                        file: Some(f),
                    });
                }
                Err(e) if held_by_other(&e) => {
                    if self.is_stale() && std::fs::remove_file(&self.lock_path).is_ok() {
                        continue; // 持鎖者死了，回收
                    }
                    if Instant::now() > deadline {
                        // 等到底還是「存取被拒」＝真的沒權限，照實回報，不說成有人佔著
                        return Err(if e.kind() == ErrorKind::AlreadyExists {
                            Error::LockTimeout(self.lock_path.display().to_string())
                        } else {
                            e.into()
                        });
                    }
                    std::thread::sleep(POLL);
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn is_stale(&self) -> bool {
        // 讀不到 mtime＝對手行程剛好釋放了
        std::fs::metadata(&self.lock_path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age > self.stale)
    }
}

/// 建不了鎖檔是因為別人佔著嗎。Windows 上前一個持鎖者剛刪、系統還沒收完的那一瞬間，回的是「存取被拒」而不是
/// 「已存在」：一樣是等一下再試，不是失敗（2026-12-23 CI：好幾個行程同時寫，偶爾有一個直接寫入失敗）。
fn held_by_other(e: &std::io::Error) -> bool {
    e.kind() == ErrorKind::AlreadyExists
        || (cfg!(windows) && e.kind() == ErrorKind::PermissionDenied)
}

impl LockGuard {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for LockGuard {
    /// 對應 `FileLock.release`。
    fn drop(&mut self) {
        if self.file.take().is_some() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// 便利函式：拿 `<spine>/.engine.lock` 跑 `f`。
pub fn with_spine_lock<T>(spine_dir: &Path, f: impl FnOnce() -> Result<T>) -> Result<T> {
    let _g = FileLock::new(spine_dir.join(crate::spine::LOCK_NAME)).acquire()?;
    f()
}

/// Rust 才有（N-05）：`.state` 底下 JSON 檔的讀→改→寫，持 `<spine>/.engine.lock`，寫入用暫存檔改名。
/// 好幾支 `ctx mcp`、桌面 App、timer、hook 會同時寫同一個 spine：沒鎖的讀改寫會互相蓋掉（丟掉人按下的選擇），
/// 直接寫檔被讀到一半會壞。檔不存在或壞掉＝從 `T::default()` 開始。鎖不可重入：呼叫端不能已經持鎖。
pub fn update_json_locked<T, R>(
    spine_dir: &Path,
    path: &Path,
    f: impl FnOnce(&mut T) -> R,
) -> Result<R>
where
    T: serde::Serialize + serde::de::DeserializeOwned + Default,
{
    with_spine_lock(spine_dir, || {
        let mut v: T = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let r = f(&mut v);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        crate::fsutil::write_atomic(path, serde_json::to_string(&v)?.as_bytes())?;
        Ok(r)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusive_then_timeout_then_released() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join(".engine.lock");
        let g = FileLock::new(&p).acquire().unwrap();
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            std::process::id().to_string()
        );
        let r = FileLock::new(&p)
            .with_timeout(Duration::from_millis(120))
            .acquire();
        assert!(matches!(r, Err(Error::LockTimeout(_))));
        drop(g);
        assert!(!p.exists());
        FileLock::new(&p).acquire().unwrap();
    }

    /// 搶同一把鎖：沒有人該拿到錯誤，也不能有兩個人同時在裡面。
    #[test]
    fn contended_lock_is_exclusive_and_never_errors() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join(".engine.lock");
        let (inside, total) = (AtomicUsize::new(0), AtomicUsize::new(0));
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..40 {
                        let _g = FileLock::new(&p).acquire().unwrap();
                        assert_eq!(inside.fetch_add(1, SeqCst), 0);
                        total.fetch_add(1, SeqCst);
                        inside.fetch_sub(1, SeqCst);
                    }
                });
            }
        });
        assert_eq!(total.load(SeqCst), 320);
        assert!(!p.exists());
    }

    #[test]
    fn stale_lock_is_reclaimed() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join(".engine.lock");
        std::fs::write(&p, "99999").unwrap();
        let old = SystemTime::now() - Duration::from_secs(300);
        File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let _g = FileLock::new(&p)
            .with_timeout(Duration::from_millis(200))
            .acquire()
            .unwrap();
    }
}
