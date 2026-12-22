//! 決めた所に着いたときに、プロセスを待たせるか、割り込みを行う。試験のビルドだけにある。

use std::cell::RefCell;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};

type Action = Box<dyn FnOnce()>;

thread_local! {
    static INTERRUPT: RefCell<Option<(&'static str, Action)>> = const { RefCell::new(None) };
}

/// 止める所の名前を渡す環境変数
pub const STOP_AT: &str = "WMH_STORE_TEST_STOP_AT";
/// 止まる所に着いた合図
pub const REACHED: &str = "<<reached>>";

/// このスレッドが次に `point` に着いたときに、一度だけ `action` を行う
pub fn interrupt(point: &'static str, action: impl FnOnce() + 'static) {
    INTERRUPT.set(Some((point, Box::new(action))));
}

/// 頼まれた割り込みを行う。`point` で止めるように頼まれていれば、合図を出し、
/// 強制終了されるまで待つ
pub fn at(point: &str) {
    if INTERRUPT.with_borrow(|own| own.as_ref().is_some_and(|(at, _)| *at == point)) {
        let (_, action) = INTERRUPT.take().unwrap();
        action();
    }
    if std::env::var(STOP_AT).is_ok_and(|p| p == point) {
        println!("{REACHED}");
        std::io::stdout().flush().unwrap();
        loop {
            std::thread::park();
        }
    }
}

/// 繰り返しの中の所。`point:<0から数えた回数>` で止められる
pub fn each(point: &str) {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    at(&format!(
        "{point}:{}",
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
}
