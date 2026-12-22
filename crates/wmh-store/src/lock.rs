//! 変更、控え、戻す操作が一つずつ取る鍵。DBの隣の `lock` を、OSのファイルの鍵で取る。

use std::fs::{File, TryLockError};
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::StoreError;

/// 空いたかを見る間隔
const INTERVAL: Duration = Duration::from_millis(10);

/// 取った鍵。捨てると放す。持ったままプロセスが落ちれば、OSが放す
pub(crate) struct Lock(File);

impl Lock {
    /// `deadline` まで待って取る。取れなければ `Busy`。フォルダは作らない
    pub(crate) fn acquire(path: &Path, deadline: Instant) -> Result<Self, StoreError> {
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        let taken = wait_until(deadline, Instant::now, sleep, || match file.try_lock() {
            Ok(()) => Ok(true),
            Err(TryLockError::WouldBlock) => Ok(false),
            Err(TryLockError::Error(error)) => Err(error),
        })?;
        if taken {
            Ok(Self(file))
        } else {
            Err(StoreError::Busy)
        }
    }
}

/// `attempt` が真を返すまで、間を置いて繰り返す。一度は必ず試し、`deadline` を過ぎたら試さずに
/// 偽を返す
pub(crate) fn wait_until<E>(
    deadline: Instant,
    now: impl Fn() -> Instant,
    sleep: impl Fn(Duration),
    mut attempt: impl FnMut() -> Result<bool, E>,
) -> Result<bool, E> {
    loop {
        if attempt()? {
            return Ok(true);
        }
        let left = deadline.saturating_duration_since(now());
        if left.is_zero() {
            return Ok(false);
        }
        sleep(left.min(INTERVAL));
        if now() >= deadline {
            return Ok(false);
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // 放せなくても、ファイルを閉じればOSが放す
        let _ = self.0.unlock();
    }
}
