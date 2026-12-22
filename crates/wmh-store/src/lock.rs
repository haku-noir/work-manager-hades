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
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self(file)),
                Err(TryLockError::Error(error)) => return Err(error.into()),
                Err(TryLockError::WouldBlock) => {}
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(StoreError::Busy);
            }
            sleep(left.min(INTERVAL));
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // 放せなくても、ファイルを閉じればOSが放す
        let _ = self.0.unlock();
    }
}
