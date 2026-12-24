//! 決めた所に着いたときに、プロセスを待たせるか、割り込みを行う。試験のビルドだけにある。

use std::cell::RefCell;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};

type Action = Box<dyn FnOnce()>;

thread_local! {
    static INTERRUPT: RefCell<Option<(&'static str, Action)>> = const { RefCell::new(None) };
}

/// 止める所の名前。着く順に並べる。ここにない名前では止められない。停止の試験は、この一覧を順に
/// 回すので、足した所は必ず試される
pub const INIT: [&str; 7] = [
    "init:locked",
    "init:created",
    "init:written",
    "init:committed",
    "init:ready",
    "init:checked",
    "init:placed",
];
/// `part` は、変更を何件書いた後か。4件で、大きな題まで書いている
pub const CHANGE: [&str; 7] = [
    "change:locked",
    "change:begun",
    "change:decided",
    "change:part:1",
    "change:part:4",
    "change:applied",
    "change:committed",
];
/// 控えの後の記録を書くとき。`change:applied` と `init:written` より前に着く
pub const NOTE: [&str; 3] = ["note:opened", "note:written", "note:synced"];
/// 決まった場所に控えを作るとき
pub const BACKUP: [&str; 4] = [
    "backup:created",
    "backup:copied",
    "backup:checked",
    "backup:placed",
];
/// 控えをほかの場所へ書くとき
pub const COPY: [&str; 5] = [
    "copy:told",
    "copy:created",
    "copy:checked",
    "copy:half",
    "copy:placed",
];
/// 控えから戻すとき。控えを作る所は [`BACKUP`] にある
pub const RESTORE: [&str; 6] = [
    "restore:copied",
    "restore:backed_up",
    "restore:fixed",
    "restore:noted",
    "restore:writing",
    "restore:written",
];
/// 今のDBが読めずに、移して作り直すとき。[`RESTORE`] の `restore:noted` の後に着く
pub const REBUILD: [&str; 5] = [
    "rebuild:built",
    "rebuild:marked",
    "rebuild:saved",
    "rebuild:moved",
    "rebuild:cleared",
];
/// 本文を消すとき。控えの分は、直す控えごとに着く。記録に書く所は [`NOTE`] にある
pub const REDACT: [&str; 8] = [
    "redact:noted",
    "redact:written",
    "redact:committed",
    "redact:copied",
    "redact:checked",
    "redact:placed",
    "redact:packed",
    "redact:truncated",
];
/// 内容を書き出すとき
pub const EXPORT: [&str; 5] = [
    "export:told",
    "export:created",
    "export:written",
    "export:reserved",
    "export:placed",
];
pub const CLAIM: [&str; 2] = ["claim:written", "claim:placed"];
/// 止める試験はなく、割り込みだけに使う
pub const READ: [&str; 1] = ["read:files"];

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
    let known = [
        &INIT[..],
        &RESTORE,
        &REBUILD,
        &CHANGE,
        &NOTE,
        &BACKUP,
        &COPY,
        &REDACT,
        &EXPORT,
        &CLAIM,
        &READ,
    ]
    .concat();
    assert!(known.contains(&point), "一覧にない所: {point}");
    reach(point);
}

fn reach(point: &str) {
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
    reach(&format!(
        "{point}:{}",
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
}
