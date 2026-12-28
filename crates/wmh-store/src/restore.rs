//! 控えから戻す（docs/detail.md 12章）。控えの写しの中で、番号、公開範囲、消した文章を直してから、SQLiteの
//! 控えの機能で、今のDBへ一度に書き戻す。書き戻すまで、今のDBは、控えを一つ作るほかは変わらない。
//!
//! 試すとき（`--dry-run`）も同じ道を通す。今のDB、控え、控えの後の記録をメモリに写し、直すのも書くのも、その
//! 写しだけにして、書き戻す手前で終わる。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::backup::{Backup as Copy, StepResult};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde_json::{Value, json};
use wmh_rules::change::{EventKind, Value as Told};
use wmh_rules::ids::{ActorId, OpId, Rev, TextId, Time, Ulid, Ver};
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::reject::Reason;
use wmh_rules::rows::Object;
use wmh_rules::{Audience, External, Request, Special, View, authorize};

use crate::apply::{facts, own_audience, version_of};
use crate::backup::{
    Backup, Local, Made, Making, Met, RESTORING, TAIL, describe, finish_with, from_note, in_memory,
    look, new_id, open, problems, tell, to_note,
};
use crate::codec::{ai_text, broken, event_value, named, number, read_ai_value, ulid};
use crate::erasures::{self, Erasure, Mark};
use crate::lock::Lock;
use crate::notes::{self, Book, FOLDER};
use crate::redact::{self, versions_with, whole};
use crate::request::{Key, Record};
use crate::store::Replacing;
use crate::{ChangeError, DbView, Input, Position, Store, StoreError, Trouble};

/// 対象の種類と表、使った版の番号の列があるか
const TABLES: [(Kind, &str, bool); 9] = [
    (Kind::Actor, "actors", false),
    (Kind::Project, "projects", false),
    (Kind::Goal, "goals", true),
    (Kind::Task, "tasks", true),
    (Kind::Doc, "documents", true),
    (Kind::Run, "runs", false),
    (Kind::Report, "reports", false),
    (Kind::Artifact, "artifacts", true),
    (Kind::Question, "questions", true),
];
/// 書き戻すときに、一度に写すページの数。鍵は、終わるまで放さない
const PAGES: i32 = 50;
/// 使った番号の分からない控えから戻すときに、番号を数え始める時刻（2026年1月1日0時、UTC）と、番号を一つ進める
/// ごとの時間（ミリ秒）
const START: u64 = 1_767_225_600_000;
const EACH: u64 = 100;
/// 読めなかったDBを、もう一度見るまでの間。試すときに、ほかの変更が落ち着くのを待つ間にも使う
const RETRY: Duration = Duration::from_millis(200);
/// 試すときに、記録がDBより先に進んで見えるのを、ほかの変更の途中ではないとみなすまでに見る回数
const LOOKS: u32 = 5;

/// 戻す控え
#[derive(Debug, Clone, Copy)]
pub enum Source<'a> {
    /// 決まった場所にある控えの番号
    Id(Ulid),
    /// ほかの場所に写した控えのファイル
    Place(&'a str),
}

/// 戻した結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    pub backup: Backup,
    /// 新しい世代での、今の位置
    pub position: Position,
    /// 番号を引き継げず、上限の次まで飛ばした対象があるか
    pub skipped: bool,
    /// 当て直した公開範囲と、消した文章の数
    pub visibility: u64,
    pub redacted: u64,
    /// 戻す前の内容の控え。今のDBが読めなければ、移したファイルのフォルダ。ファイルもなければ `None`
    pub previous: Option<String>,
    /// 当て直すのに要る記録が、そろっていたか。偽なら、緩んだものがあるかもしれない
    pub complete: bool,
    /// 今のDBが読めないまま戻したか。真なら、控えの後の記録に書けなかったことを、当て直せていないかもしれない
    /// （約束の知らせ `restore_may_miss`）
    pub may_miss: bool,
    /// 戻す間に、控えの場所で起きたこと。残さないので、再送では空
    pub troubles: Vec<Trouble>,
}

/// 今のDBと、控えの後の記録から分かったこと
struct Known<'a> {
    /// 今のDB。読めなければ `None` で、どの対象もないものとして扱う
    now: Option<DbView<'a>>,
    /// 記録がDBより先に進んでいる分。DBが古い写しに替わったか、確定する前に止まった操作の残り
    ahead: Vec<Value>,
    /// `ahead` が、途切れずにそろっているか
    sure: bool,
    /// 控えより後の記録
    after: Vec<Value>,
    /// `after` が、途切れずにそろっているか
    whole: bool,
    /// 今のDBにある、まだ直していない控えの文章の、消した回数と、消した後の本文
    left: BTreeMap<String, (i64, Option<String>)>,
    /// 使ったかもしれない番号の上限。決められなければ、そのわけ
    limit: Result<u64, StoreError>,
}

/// 直した結果
#[derive(Default)]
struct Fixed {
    skipped: bool,
    visibility: u64,
    redacted: u64,
    /// 使った番号の、最も大きいもの
    top: u64,
    /// 当て直すのに要る記録が、そろっていたか
    complete: bool,
    /// 元にした記録から伝えて、新しく送れなくした分。ほかの控えから戻すときのために、記録に書く
    shut: Vec<(Obj, Audience)>,
    /// 前の消去の変化を足した所
    again: BTreeSet<Mark>,
    /// この操作で消したと知らせた所
    told: BTreeSet<Mark>,
    /// 済んだ記録を失った消去のうち、この操作が代わりに知らせたもの
    covers: BTreeSet<String>,
}

/// 戻したら、どうなるか
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preview {
    /// まだ戻していない。`previous` と `troubles` は空で、`position` は、戻すたびに変わる
    Tried(Restored, Database),
    /// 同じ操作で、もう戻してある。その返事
    Done(Restored),
}

/// 今のDBの様子
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Database {
    Readable,
    Broken,
    /// ファイルがない
    Missing,
}

impl Database {
    pub fn name(self) -> &'static str {
        match self {
            Self::Readable => "readable",
            Self::Broken => "broken",
            Self::Missing => "missing",
        }
    }
}

/// 今のDBの様子と、読めた分だけの行
enum Now {
    Sound,
    /// 開けないか、中が壊れている。読めた分だけの、まだ記録に書けていない行を持つ
    Broken(Vec<Value>),
    Missing,
}

/// 控えと、控えの後の記録のつながり
struct Linked {
    /// 控えより後の行。つながらなければ、あるだけの行
    after: Vec<Value>,
    whole: bool,
}

impl Store {
    /// 控えから戻す。管理者が、本人として行う。その控えがなければ `None`。
    ///
    /// 同じ操作の再送には、最初の返事を返す。返事は、戻した内容と一緒に確定する。今のDBが読めなければ、
    /// 戻す人は控えの中だけで確かめ、読めないファイルを `backups/` に移してから、新しく作る
    pub fn restore(
        &self,
        request: &Request,
        input: &Input,
        from: Source,
        accept_loss: bool,
    ) -> Result<Option<Restored>, ChangeError> {
        let done = self.restore_or_try(request, input, from, accept_loss, false)?;
        Ok(done.map(|(own, _)| own))
    }

    /// 戻したらどうなるかを、[`Store::restore`] と同じ道で確かめる。同じ理由で断る。
    ///
    /// 鍵を取らず、ほかの操作を待たせない。DB、控え、控えの後の記録を、何も変えない。控えの場所に書けないことの
    /// ような、書いてみるまで分からないことは、確かめない
    pub fn preview_restore(
        &self,
        request: &Request,
        input: &Input,
        from: Source,
        accept_loss: bool,
    ) -> Result<Option<Preview>, ChangeError> {
        let done = self.restore_or_try(request, input, from, accept_loss, true)?;
        Ok(done.map(|(own, now)| match now {
            Some(now) => Preview::Tried(own, now),
            None => Preview::Done(own),
        }))
    }

    /// 今のDBの様子も返す。同じ操作の再送なら、最初の返事だけを返す
    fn restore_or_try(
        &self,
        request: &Request,
        input: &Input,
        from: Source,
        accept_loss: bool,
        trial: bool,
    ) -> Result<Option<(Restored, Option<Database>)>, ChangeError> {
        let (deadline, met) = (self.deadline(), Met::default());
        // PCごと失った後は、写した控えだけがあり、フォルダもない
        match from {
            Source::Place(place) if Path::new(place).is_file() && trial => Ok(()),
            Source::Place(place) if Path::new(place).is_file() => fs::create_dir_all(&self.folder),
            _ if self.folder.is_dir() => Ok(()),
            _ => return Err(StoreError::Missing.into()),
        }
        .map_err(StoreError::from)?;
        let lock = || Lock::acquire(&self.folder.join("lock"), deadline);
        let _lock = (!trial).then(lock).transpose()?;
        let judge = |view: &DbView| {
            let own = authorize(view, &request.given, request.decided_by, Special::Restore)?;
            Ok::<_, ChangeError>(own.id)
        };
        let (book, now, mut live) = match trial {
            true => self.now_in_memory()?,
            false => {
                let now = self.look_at_now()?;
                let live = matches!(now, Now::Sound).then(|| self.open_to_write(deadline));
                (Book::new(&self.folder), now, live.transpose()?)
            }
        };
        let database = match now {
            Now::Sound => Database::Readable,
            Now::Broken(_) => Database::Broken,
            Now::Missing => Database::Missing,
        };
        if let Some(conn) = &mut live {
            if !trial {
                // 控えが直っていれば、戻すときに、消した分を探さなくてよい
                self.finish_erasing(conn, deadline)?;
            }
            let tx = conn.transaction().map_err(StoreError::from)?;
            let key = Key::of(&DbView(&tx), request, input);
            if let Some(record) = Record::find(&tx, request.op)? {
                let own = serde_json::from_str(record.reply(&key?)?).ok();
                let own = own.and_then(|own: Value| read_reply(&own["restored"]));
                let own = placed(own.ok_or_else(broken)?, from);
                return Ok(Some((own, None)));
            }
            judge(&DbView(&tx))?;
            key?;
        }
        let Some((path, place)) = self.place_of(from)? else {
            return Ok(None);
        };

        // 控えを写して、壊れていないかを確かめる
        let mut made = Made::default();
        let mut own = if trial {
            in_memory(&open(&path)?)?
        } else {
            self.remove_unfinished_backups()?;
            self.remove_unfinished()?;
            let part = self.folder.join(FOLDER);
            fs::create_dir_all(&part).map_err(StoreError::from)?;
            let part = part.join(format!("{RESTORING}{}{TAIL}", new_id(request.at)?));
            made.create(&part)?;
            self.copy(&path, &part, deadline)?
        };
        if let Some(conn) = live.as_ref().filter(|_| trial) {
            redact::finish_in(conn, self.is_here(&path).then_some(&own))?;
        }
        let (backup, seen) = describe(&own, place)?;
        if !problems(&own, &backup)?.is_empty() {
            return Err(unavailable("控えが壊れている").into());
        }
        let view = DbView(&own);
        let by = match judge(&view) {
            Err(ChangeError::Refused(reject)) if is_stranger(reject.reason) => {
                return Err(StoreError::NotAdminThen(view.admins()?).into());
            }
            by => by?,
        };
        let key = Key::of(&view, request, input)?;
        let erasures = {
            let mut lines = book.whole()?.bodies();
            if let Now::Broken(own) = &now {
                lines.extend(own.iter().cloned());
            }
            erasures::known(live.as_ref(), &lines)?
        };
        // 控えの中に、もうある操作。今のDBになくても、その返事は、今の戻す操作のものではない。済んだ消去の操作も同じ
        let op = request.op.0.to_string();
        let taken = erasures
            .iter()
            .any(|own| own.op == op && own.is_redaction());
        if taken || Record::find(&own, request.op)?.is_some() {
            return Err(ChangeError::OpMismatch);
        }
        #[cfg(test)]
        if !trial {
            crate::stop::at("restore:copied");
        }

        let local = Local::of(&own, request.at)?;
        let (mut ahead, mut sure, mut top) = (Vec::new(), true, 0);
        let (mut unsaid, mut previous) = (Vec::new(), None);
        match (&mut live, now) {
            // 今の内容の控えを作る。まだ記録に書けていない分も、ここで書く
            (Some(conn), _) => {
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(StoreError::from)?;
                (ahead, sure) = book.whole()?.ahead(&tx)?;
                let making = Making {
                    tx: &tx,
                    at: request.at,
                    by: Some(by),
                    deadline,
                    met: &met,
                };
                match trial {
                    // 作るはずの控えのことを、記録の写しに書く。始め直すことになるかも、これで決まる
                    true => _ = tell(&making, &book, &json!({"kind": "backup"}))?,
                    false => previous = Some(self.make_here(&making, &local)?.place),
                }
                // まだ当てていない行があるのに、覚えている行を進めて確定すると、ここで止まったときに、次に戻す
                // ときには見落とす
                match sure && ahead.is_empty() {
                    true => tx.commit().map_err(StoreError::from)?,
                    false => drop(tx),
                }
                unsaid = notes::unsaid(conn)?;
                top = notes::Record::default().limit(conn)?;
                #[cfg(test)]
                if !trial {
                    crate::stop::at("restore:backed_up");
                }
            }
            (None, Now::Broken(own)) => unsaid = own,
            (None, _) => {}
        }

        let linked = self.link(&book, seen)?;
        let record = book.whole()?;
        let limit = record.limit(&own)?.max(top);
        let limit = match linked.whole && sure {
            true => Ok(limit),
            false => skipped(limit, request.at, backup.at),
        };
        let mut after = linked.after;
        after.extend(unsaid.iter().cloned());
        // 今のDBが読めないか古ければ、片付けの続きを、表でなく記録から決める
        let behind = live.is_none() || !(sure && ahead.is_empty());
        let known = Known {
            now: live.as_ref().map(DbView),
            ahead,
            sure,
            after,
            whole: linked.whole,
            left: match &live {
                Some(conn) => redact::left(conn)?,
                None => BTreeMap::new(),
            },
            limit,
        };
        let tx = own
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let act = Acting {
            op: request.op,
            by,
            at: request.at,
        };
        // 控えの後に消したことは、控えに残っていなくても、変化として続きに出す
        let again = erasures::tell(&tx, live.as_ref(), &erasures, (request.op, by))?;
        act.write(&tx, request.channel.name())?;
        let mut fixed = known.fix(&tx, &act, accept_loss, again)?;
        // DBが読めずに記録を失った、この操作の前の回で消した所も、続けて覚える
        for own in erasures.iter().filter(|own| own.op == op) {
            fixed.told.extend(own.marks()?);
            fixed.covers.extend(own.covers().map(Into::into));
        }
        known.retell(&tx, &act, &erasures, &mut fixed)?;
        known.tell_lost(&tx, &act)?;
        match &live {
            Some(conn) => carry(conn, &tx)?,
            None => notes::adopt(&tx, known.limit.clone()?)?,
        }
        erasures::remember(&tx, &erasures, request.op)?;
        // 控えの中と空き領域に、消したものが残っていることがある
        if behind || fixed.redacted > 0 {
            let lines = match behind {
                true => book.whole()?.bodies(),
                false => Vec::new(),
            };
            redact::after_restore(&tx, &[lines, unsaid.clone()].concat())?;
        }
        let generation = new_id(request.at)?.to_string();
        tx.execute("DELETE FROM backup_info", [])
            .and_then(|_| tx.execute("UPDATE meta SET generation = ?1", [&generation]))
            .map_err(StoreError::from)?;
        #[cfg(test)]
        if !trial {
            crate::stop::at("restore:fixed");
        }
        // まだ記録に書けていなかった分と、元にした記録から伝えた分は、書き戻す前に記録する。読めないファイルを
        // 移すと、もう拾えない。移す先も、後で消せるよう、先に記録する
        let time = number(request.at.0)?;
        let mut lines: Vec<String> = unsaid.iter().map(Value::to_string).collect();
        lines.extend(
            fixed
                .shut
                .iter()
                .map(|(obj, own)| notes::shut(*obj, own, time)),
        );
        let mut folder = None;
        if live.is_none() && !trial {
            folder = self.aside(&local)?;
            previous = folder.as_ref().map(|own| format!("{FOLDER}/{own}"));
            let line = |own| json!({"kind": "broken", "folder": own, "at": time}).to_string();
            lines.extend(folder.iter().map(line));
        }
        // 上限の次から始める番号があれば、書き戻す前に、先の上限を書く
        if !notes::write_in(&tx, &book, request.at, fixed.top, &lines, &met)? {
            return Err(unavailable("戻す前に要ることを、控えの場所に記録できない").into());
        }
        tx.execute("DELETE FROM unsaid", [])
            .map_err(StoreError::from)?;
        let mut done = Restored {
            backup,
            position: DbView(&tx).position()?,
            skipped: fixed.skipped,
            visibility: fixed.visibility,
            redacted: fixed.redacted,
            previous,
            complete: fixed.complete,
            may_miss: live.is_none(),
            troubles: Vec::new(),
        };
        let mut reply = json!({"restored": reply(&done)});
        if !(fixed.told.is_empty() && fixed.covers.is_empty()) {
            // 当て直して消した所も、次に戻すときに分かるようにする。記録には、書き戻した後に足す
            reply["told"] = fixed.told.iter().map(Mark::json).collect();
            reply["covers"] = fixed.covers.iter().cloned().collect();
            reply["act"] = erasures::act(request, Some(by))?;
            let line = erasures::line(request.op, &key.who, &reply);
            tx.execute("INSERT INTO unsaid(body) VALUES (?1)", [line])
                .map_err(StoreError::from)?;
        }
        tx.execute(
            "INSERT INTO requests(op_id, who, input, reply) VALUES (?1, ?2, ?3, ?4)",
            (
                request.op.0.to_string(),
                key.who,
                key.input,
                reply.to_string(),
            ),
        )
        .map_err(StoreError::from)?;
        tx.commit().map_err(StoreError::from)?;
        finish_with(&own)?;
        if trial {
            return Ok(Some((placed(done, from), Some(database))));
        }
        #[cfg(test)]
        crate::stop::at("restore:noted");

        match live {
            Some(mut conn) => {
                write_back(&own, &mut conn)?;
                #[cfg(test)]
                crate::stop::at("restore:written");
                // 戻す前に消すと、途中で止まったときに、戻す控えがなくなることがある。消せなくても、次に
                // 控えを作るときに消す
                if let Ok(tx) = conn.transaction()
                    && self.prune(&tx, &local, request.at, &met).is_ok()
                {
                    let _ = tx.commit();
                }
            }
            None => {
                let generation = generation.clone();
                let replacing = Replacing { folder, generation };
                self.rebuild(&own, &replacing, deadline)?;
            }
        }
        drop(own);
        drop(made);
        // もう戻したので、片付けられなくても、次の操作に任せる
        if let Ok(mut conn) = self.open_to_write(deadline) {
            let _ = self.say_unsaid(&mut conn, request.at, &met);
            let _ = self.finish_erasing(&mut conn, deadline);
        }
        done.troubles = met.all();
        // もう書き戻したので、確かめられないだけの失敗も、途中で止まったのと同じに扱い、送り直してもらう
        match self.generation() {
            Ok(own) if own == generation => Ok(Some((placed(done, from), Some(database)))),
            _ => Err(unavailable("戻したDBを確かめられない。もう戻っているかもしれない").into()),
        }
    }

    /// 記録と今のDBを、同じ時点のものとして、メモリに写す。
    ///
    /// 鍵を取らないので、ほかの変更の途中を見ることがある。変更は、記録を書いてからDBに確定するので、途中では、
    /// 記録の方が進んで見える。間を置いて読み直し、それでも進んでいれば、本当に進んでいるとみなす
    fn now_in_memory(&self) -> Result<(Book<'_>, Now, Option<Connection>), StoreError> {
        let deadline = self.deadline();
        let mut looks = 0;
        loop {
            let book = Book::trial(&self.folder)?;
            let now = self.look_at_now()?;
            let mut live = match now {
                Now::Sound => Some(self.read_until(deadline, |tx| in_memory(tx))?),
                _ => None,
            };
            let record = book.whole()?;
            let still = notes::whole(&self.folder)? == record;
            let settled = match &mut live {
                Some(conn) => {
                    let (ahead, sure) = record.ahead(&conn.transaction()?)?;
                    sure && ahead.is_empty()
                }
                None => true,
            };
            looks += 1;
            if still && (settled || looks >= LOOKS) {
                return Ok((book, now, live));
            }
            if Instant::now() >= deadline && looks >= LOOKS {
                return Err(StoreError::Busy);
            }
            std::thread::sleep(RETRY);
        }
    }

    /// 決まった場所にある控えか。消した後の片付けは、ここにあるものだけに届く
    fn is_here(&self, path: &Path) -> bool {
        let folder = fs::canonicalize(self.folder.join(FOLDER));
        let own = path.parent().map(fs::canonicalize);
        own.is_some_and(|own| own.is_ok() && own.ok() == folder.ok())
    }

    /// 今のDBを、変えずに、中まで調べる。待てば済むものと、新しい形のDBは、壊れているとは見ない
    fn look_at_now(&self) -> Result<Now, StoreError> {
        let mut tried = false;
        loop {
            let found = self.read_until(self.deadline(), |tx| {
                // 途中で読めなくなっても、読めた行は使う
                let unsaid = notes::unsaid(tx).unwrap_or_default();
                let sound = look(tx).is_ok_and(|own| own.is_empty());
                Ok((sound, unsaid))
            });
            return match found {
                Ok((true, _)) => Ok(Now::Sound),
                Ok((false, unsaid)) => Ok(Now::Broken(unsaid)),
                Err(StoreError::Missing) => Ok(Now::Missing),
                Err(own @ (StoreError::Busy | StoreError::NewerSchema { .. })) => Err(own),
                // ほかの道具が一時だけ開いていることもあるので、もう一度だけ見る
                Err(_) if !tried => {
                    tried = true;
                    std::thread::sleep(RETRY);
                    continue;
                }
                Err(_) => Ok(Now::Broken(Vec::new())),
            };
        }
    }

    /// 控えより後の記録。そろっているのは、この場所で使い続けた記録に、控えが覚えている行があり、その後に途切れ
    /// がないときだけ。控えと組の記録は、控えが覚えている分より後のことを持たないので、読まない
    fn link(&self, book: &Book, seen: Option<String>) -> Result<Linked, StoreError> {
        let home = book.whole()?;
        let here = home.is_kept_at(&self.folder)? && home.ends_whole();
        let seen = seen.unwrap_or_default();
        // 写したものを置いて使い続けた記録には、写した後の、元の場所の分がない
        let after = home
            .after(&seen)
            .filter(|_| here && !home.is_carried_after(&seen));
        let whole = after.is_some();
        // つながらなければ、あるだけの行を当てる。緩むより、厳しすぎる方を選ぶ
        let after = after.unwrap_or_else(|| home.bodies());
        Ok(Linked { after, whole })
    }

    /// 控えのファイルと、返事に示す場所
    fn place_of(&self, from: Source) -> Result<Option<(PathBuf, String)>, StoreError> {
        match from {
            Source::Id(id) => {
                let lines = notes::read(&self.folder).unwrap_or_default().bodies();
                let mut all = self.found(&lines)?.into_iter();
                let own = all.find(|own| own.backup.id == id);
                Ok(own.map(|own| (own.path, own.backup.place)))
            }
            Source::Place(place) => {
                let path = std::path::absolute(Path::new(place))?;
                Ok(path.is_file().then(|| (path, place.to_owned())))
            }
        }
    }
}

/// 対象の種類の表
pub(crate) fn table_of(kind: Kind) -> Result<&'static str, StoreError> {
    let own = TABLES.iter().find(|own| own.0 == kind);
    Ok(own.ok_or_else(broken)?.1)
}

impl Known<'_> {
    /// 今のDBが、記録より古くないと言えるか
    fn is_current(&self) -> bool {
        self.sure && self.ahead.is_empty()
    }

    /// 今のDBにある対象
    fn present(&self, obj: Obj) -> Result<Option<Object>, StoreError> {
        let found = self.now.as_ref().map(|now| now.object(obj));
        Ok(found.transpose()?.flatten())
    }

    /// 控えの中の対象と文章を一つずつ見て、直す
    fn fix(
        &self,
        tx: &Transaction,
        act: &Acting,
        accept_loss: bool,
        again: BTreeSet<Mark>,
    ) -> Result<Fixed, StoreError> {
        let view = DbView(tx);
        let mut objects = Vec::new();
        for (kind, table, _) in TABLES {
            let sql = format!("SELECT id FROM {table} ORDER BY id");
            let ids = view.all(&sql, [], |row| ulid(row, "id"))?;
            objects.extend(ids.into_iter().map(|id| Obj { kind, id }));
        }
        let texts = self.texts(tx)?;
        let mut missing = BTreeSet::new();
        for obj in &objects {
            if self.present(*obj)?.is_none() {
                missing.insert(*obj);
            }
        }
        let lacking = missing.len() + texts.iter().filter(|own| own.now.is_none()).count();
        let complete = self.sure && (lacking == 0 || self.whole);
        if !complete && !accept_loss {
            return Err(StoreError::CannotReapply);
        }
        let (turned, shut) = self.audiences(&view, &objects)?;
        let mut fixed = Fixed {
            complete,
            shut,
            again,
            ..Fixed::default()
        };
        for obj in objects {
            self.number(tx, act, obj, turned.get(&obj), &mut fixed)?;
        }
        for own in texts {
            self.erase(tx, act, &own, &mut fixed)?;
        }
        Ok(fixed)
    }

    /// 対象ごとの、控えの値と、当て直した値。変わるものだけ。後の方は、そのうち、元にした記録から伝えた分
    fn audiences(&self, view: &DbView, objects: &[Obj]) -> Result<(Turned, Shut), StoreError> {
        let mut turned = BTreeMap::new();
        for obj in objects {
            let Some(old) = view.object(*obj)?.as_ref().and_then(own_audience).cloned() else {
                continue;
            };
            let now = self.present(*obj)?;
            // 今のDBにあれば、その値を信じる。人が緩めた分を、記録から厳しくしない
            let (now, lines) = match now.as_ref().and_then(own_audience) {
                Some(now) => (old.strictest(now), &self.ahead),
                None => (old.clone(), &self.after),
            };
            let new = shut_in(lines, *obj)?
                .iter()
                .fold(now, |now, own| now.strictest(own));
            if new != old {
                turned.insert(*obj, (old, new));
            }
        }
        // 控えの後に厳しくなった記録を元にした、控えの中の記録のうち、今のDBでは元の関係のないものは、厳しく
        // なったことを知らない。対象がなかったときも、関係だけがなかったときも同じ（WMH-26、32）
        let mut spread = Vec::new();
        for (obj, (old, new)) in &turned {
            let mut users = users(view, *obj)?;
            // 記録がDBより先に進んでいれば、今のDBの関係は、厳しくなった時のものと限らない
            if let Some(now) = self.now.as_ref().filter(|_| self.is_current()) {
                for known in self::users(now, *obj)? {
                    users.remove(&known);
                }
            }
            spread.push((Audience::newly_closed(old, new), users));
        }
        let mut told: BTreeMap<Obj, Audience> = BTreeMap::new();
        for (closed, users) in spread {
            for user in users {
                let object = view.object(user)?;
                let Some(own) = object.as_ref().and_then(own_audience) else {
                    continue;
                };
                let (old, now) = turned.remove(&user).unwrap_or((own.clone(), own.clone()));
                let new = now.strictest(&closed);
                if new != now {
                    let more = Audience::newly_closed(&now, &new);
                    let more = told
                        .get(&user)
                        .map_or(more.clone(), |own| own.strictest(&more));
                    told.insert(user, more);
                }
                if new != old {
                    turned.insert(user, (old, new));
                }
            }
        }
        Ok((turned, told.into_iter().collect()))
    }

    /// 最後に内容を変えた操作が、控えと今のDBで同じか。更新番号だけが違えば、相手の側から結ばれただけ
    fn is_same_since(&self, view: &DbView, obj: Obj) -> Result<bool, StoreError> {
        let Some(now) = self.now.as_ref().filter(|_| self.is_current()) else {
            return Ok(false);
        };
        let table = table_of(obj.kind)?;
        let last = |view: &DbView| {
            let sql = format!("SELECT updated_op FROM {table} WHERE id = ?1");
            view.all(&sql, [obj.id.to_string()], |row| ulid(row, "updated_op"))
        };
        Ok(last(view)? == last(now)?)
    }

    /// 番号と公開範囲を書く。内容が今と違う対象の更新番号は、使ったことのない番号にする（WMH-36）。子が増えた
    /// だけの親などは、更新番号だけを新しくし、更新日時は控えのままにする（WMH-17）
    fn number(
        &self,
        tx: &Transaction,
        act: &Acting,
        obj: Obj,
        turned: Option<&(Audience, Audience)>,
        fixed: &mut Fixed,
    ) -> Result<(), StoreError> {
        let read = |object: Option<&_>| {
            let rev = object.and_then(facts).map_or(0, |own| own.2.0);
            (rev, version_of(object).used)
        };
        let old = DbView(tx).object(obj)?.ok_or_else(broken)?;
        let ((_, version, _), (rev, used)) = (facts(&old).ok_or_else(broken)?, read(Some(&old)));
        let now = self.present(obj)?;
        let (now_rev, now_used) = read(now.as_ref());
        let known = now.is_some() && self.is_current();
        // 上限までの番号は、どれも使ったかもしれない
        let least = if known { 0 } else { self.limit.clone()? };
        let kept = known && now_rev == rev && turned.is_none();
        let next = Rev(rev.max(now_rev).max(least)).next();
        let next = next.ok_or_else(|| unavailable("更新番号が尽きた"))?;
        let rev = if kept { rev } else { next.0 };
        let used = used.max(now_used).max(least);
        fixed.skipped |= !known;
        fixed.top = fixed.top.max(rev);

        let (_, table, versioned) = *TABLES
            .iter()
            .find(|own| own.0 == obj.kind)
            .ok_or_else(broken)?;
        let id = obj.id.to_string();
        if versioned {
            fixed.top = fixed.top.max(used);
            let sql = format!("UPDATE {table} SET used = ?2 WHERE id = ?1");
            tx.execute(&sql, (&id, used))?;
        }
        if kept {
            return Ok(());
        }
        let op = match turned.is_none() && self.is_same_since(&DbView(tx), obj)? {
            true => None,
            false => Some(act.op.0.to_string()),
        };
        let sql = "SET rev = ?2, updated_op = coalesce(?3, updated_op) WHERE id = ?1";
        tx.execute(&format!("UPDATE {table} {sql}"), (&id, rev, &op))?;
        if let Some((old, new)) = turned {
            let sql = format!("UPDATE {table} SET ai = ?2, external = ?3 WHERE id = ?1");
            tx.execute(&sql, (&id, ai_text(&new.ai), new.external.name()))?;
            let values = [old, new].map(|own| Told::Audience(own.clone()));
            act.tell(tx, EventKind::Visibility, obj, version, None, Some(&values))?;
            fixed.visibility += 1;
        }
        Ok(())
    }

    /// 消した跡があるか、今のDBにない文章
    fn texts(&self, tx: &Transaction) -> Result<Vec<Text>, StoreError> {
        let read = |view: &DbView, id: Option<&str>| {
            let sql = "SELECT id, of_kind, of_id, field, erasures FROM texts
                       WHERE ?1 IS NULL OR id = ?1";
            view.all(sql, [id], |row| {
                Ok(Text {
                    id: TextId(ulid(row, "id")?),
                    of: Obj {
                        kind: named(row, "of_kind", Kind::from_name)?,
                        id: ulid(row, "of_id")?,
                    },
                    field: row.get("field")?,
                    erasures: row.get("erasures")?,
                    now: None,
                })
            })
        };
        let mut all = read(&DbView(tx), None)?;
        let known: BTreeMap<_, _> = {
            let all = self.now.as_ref().map(|now| read(now, None));
            let all = all.transpose()?.into_iter().flatten();
            all.map(|own| (own.id, own.erasures)).collect()
        };
        for own in &mut all {
            own.now = known.get(&own.id).copied();
        }
        Ok(all)
    }

    /// 消した文章を、今の内容に替える。今のDBになければ、記録にある分の全体を消す。控えのファイルも直して
    /// あれば、もう一度は消さない。一部だけを消した文章の、残りまで消さないため
    fn erase(
        &self,
        tx: &Transaction,
        act: &Acting,
        own: &Text,
        fixed: &mut Fixed,
    ) -> Result<(), StoreError> {
        let id = own.id.0.to_string();
        let lines = if own.now.is_some() {
            &self.ahead
        } else {
            &self.after
        };
        // 行の `erasures` は、その消去で何回目になったか。回数も引き継がないと、次に戻すときに、もう消してある
        // かを取り違える
        let gone = lines
            .iter()
            .filter(|line| line["kind"] == "gone" && line["text"] == *id);
        let gone = gone.filter_map(|line| line["erasures"].as_i64()).max();
        let now = own.now.filter(|now| *now > own.erasures);
        let left = self
            .left
            .get(&id)
            .filter(|(count, _)| *count > own.erasures);
        let (body, count) = match (gone, now) {
            (_, None) if let Some((count, body)) = left => match body {
                Some(body) => (body.clone(), *count),
                None => (whole(tx, &id)?, *count),
            },
            (Some(gone), now) if gone > own.erasures.max(now.unwrap_or_default()) => {
                (whole(tx, &id)?, gone)
            }
            (_, Some(count)) => {
                let sql = "SELECT body FROM texts WHERE id = ?1";
                let now = self.now.as_ref().ok_or_else(broken)?;
                (now.0.query_row(sql, [&id], |row| row.get(0))?, count)
            }
            _ => return Ok(()),
        };
        let sql = "SELECT body FROM texts WHERE id = ?1";
        let old: String = tx.query_row(sql, [&id], |row| row.get(0))?;
        redact::erase(tx, &id, own.of, &body, count)?;
        if body == old {
            return Ok(());
        }
        for version in versions_with(tx, &id, own.of, &own.field)? {
            let mark = Mark {
                obj: own.of,
                version,
                field: own.field.clone(),
            };
            // 元の操作のものを足してあれば、重ねない
            if !fixed.again.contains(&mark) && fixed.told.insert(mark) {
                let op = act.op.0.to_string();
                redact::tell(tx, &op, own.of, version, &own.field, &None)?;
            }
        }
        fixed.redacted += 1;
        Ok(())
    }

    /// 済んだ記録を失った消去を、消し始めた行から知らせる。対象ごと失われたものと、控えのファイルがもう直して
    /// あるものは、戻した内容を見ても、消したことが分からない。一度知らせた操作は、もう知らせない
    fn retell(
        &self,
        tx: &Transaction,
        act: &Acting,
        erasures: &[Erasure],
        fixed: &mut Fixed,
    ) -> Result<(), StoreError> {
        let known = erasures.iter().flat_map(|own| {
            let own_op = std::iter::once(own.op.as_str());
            own_op.chain(own.covers())
        });
        let known: BTreeSet<&str> = known.collect();
        let op = act.op.0.to_string();
        for (lines, live) in [(&self.ahead, true), (&self.after, false)] {
            for line in lines.iter().filter(|own| own["kind"] == "gone") {
                let (Some(from), Some(text)) = (line["op"].as_str(), line["text"].as_str()) else {
                    continue;
                };
                // 今のDBにある文章には、DBより先に進んだ行だけを当てる（[`Known::erase`] と同じ）
                if known.contains(from) || self.has_text(text)? != live {
                    continue;
                }
                fixed.covers.insert(from.into());
                for own in line["marks"].as_array().into_iter().flatten() {
                    let mark = Mark::read(own).ok_or_else(broken)?;
                    if !fixed.again.contains(&mark) && fixed.told.insert(mark.clone()) {
                        redact::tell(tx, &op, mark.obj, mark.version, &mark.field, &None)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// 控えの後に厳しくしたのに、戻した内容にない対象を、参照だけの変化で知らせる。緩い値のまま写しを持つ相手は、
    /// 対象がなくなったことからは、送れなくなったことが分からない（WMH-17、37）。
    ///
    /// 前の値は分からないので、前後の値は付けない
    fn tell_lost(&self, tx: &Transaction, act: &Acting) -> Result<(), StoreError> {
        let mut lines: BTreeMap<Obj, Vec<&Value>> = BTreeMap::new();
        for line in self.after.iter().filter(|own| own["kind"] == "shut") {
            let obj = match Ref::parse(line["obj"].as_str().ok_or_else(broken)?) {
                Some(Ref::Wmh(obj, None, None)) => obj,
                _ => return Err(broken()),
            };
            lines.entry(obj).or_default().push(line);
        }
        for (obj, own) in lines {
            if DbView(tx).object(obj)?.is_some() {
                continue;
            }
            let closed = own.into_iter().map(closed_in);
            if self.is_loosened(obj, &closed.collect::<Result<Vec<_>, _>>()?)? {
                continue;
            }
            // 記録がそろわずに、読める行をすべて当てるときは、控えの前の行も混ざる。戻した内容にない対象の変化は、
            // 前に戻したときに足したものだけなので、それがあれば重ねない
            let sql = "SELECT EXISTS (SELECT 1 FROM events
                       WHERE kind = ?1 AND obj_kind = ?2 AND obj_id = ?3)";
            let kind = EventKind::Visibility;
            let own = (kind.name(), obj.kind.name(), obj.id.to_string());
            if self.whole || !tx.query_row(sql, own, |row| row.get(0))? {
                act.tell(tx, kind, obj, None, None, None)?;
            }
        }
        Ok(())
    }

    /// 信じられる今のDBで、`closed` の不可が、もう一つも残っていないか。後から人が緩めたもの
    fn is_loosened(&self, obj: Obj, closed: &[Audience]) -> Result<bool, StoreError> {
        let now = self.present(obj)?.filter(|_| self.is_current());
        let Some(now) = now.as_ref().and_then(own_audience) else {
            return Ok(false);
        };
        let open = |own: &Audience| {
            own.external.max(now.external) == External::Public
                && Audience::newly_closed(now, own).ai == own.ai
        };
        Ok(closed.iter().all(open))
    }

    fn has_text(&self, id: &str) -> Result<bool, StoreError> {
        let sql = "SELECT EXISTS (SELECT 1 FROM texts WHERE id = ?1)";
        match &self.now {
            Some(now) => Ok(now.0.query_row(sql, [id], |row| row.get(0))?),
            None => Ok(false),
        }
    }
}

struct Text {
    id: TextId,
    of: Obj,
    field: String,
    /// 消した回数。控えの中と、今のDBのもの
    erasures: i64,
    now: Option<i64>,
}

/// 対象ごとの、控えの値と、当て直した値
type Turned = BTreeMap<Obj, (Audience, Audience)>;
/// 新しく送れなくなった分
type Shut = Vec<(Obj, Audience)>;

/// 直接か間接に、`from` を元にした記録
fn users(view: &DbView, from: Obj) -> Result<BTreeSet<Obj>, StoreError> {
    let (mut todo, mut seen) = (vec![from], BTreeSet::new());
    while let Some(at) = todo.pop() {
        for user in view.derived(at)? {
            if seen.insert(user) {
                todo.push(user);
            }
        }
    }
    Ok(seen)
}

/// 使った番号が分からないときの上限。引き継いだ `limit` と、決まった時刻からの経過秒の10倍の、大きい方。
///
/// 控えを作った時刻から数えるだけだと、古い控えで大きく飛んだ後に、新しい控えから戻したとき、番号が戻る。
/// 決まった時刻から数えれば、どの控えから戻しても、後の方が先へ進む
fn skipped(limit: u64, now: Time, made: Time) -> Result<u64, StoreError> {
    let since = |from: u64, what: &str| {
        let past = now.0.checked_sub(from);
        past.ok_or_else(|| {
            unavailable(&format!(
                "PCの時計が、{what}より前になっている。番号を決められない"
            ))
        })
    };
    since(made.0, "控えを作ったとき")?;
    Ok(since(START, "2026年")?.div_ceil(EACH).max(limit))
}

/// 記録の行のうち、その対象が新しく送れなくなった分
fn shut_in(lines: &[Value], obj: Obj) -> Result<Vec<Audience>, StoreError> {
    let own = Ref::<String>::Wmh(obj, None, None).to_string();
    let all = lines
        .iter()
        .filter(|line| line["kind"] == "shut" && line["obj"] == *own);
    all.map(closed_in).collect()
}

/// `shut` の行の、新しく送れなくなった分
fn closed_in(line: &Value) -> Result<Audience, StoreError> {
    let external = line["external"].as_str().and_then(External::from_name);
    let (ai, external) = read_ai_value(&line["ai"])
        .zip(external)
        .ok_or_else(broken)?;
    Ok(Audience { ai, external })
}

/// 戻す操作
struct Acting {
    op: OpId,
    by: ActorId,
    at: Time,
}

impl Acting {
    fn write(&self, tx: &Transaction, channel: &str) -> Result<(), StoreError> {
        let (op, by) = (self.op.0.to_string(), self.by.0.to_string());
        tx.execute(
            "INSERT INTO acts(op_id, by_actor, decided_by, channel, at)
             VALUES (?1, ?2, ?2, ?3, ?4)",
            (op, by, channel, number(self.at.0)?),
        )?;
        Ok(())
    }

    /// 当て直したことを、続きの変化として残す
    fn tell(
        &self,
        tx: &Transaction,
        kind: EventKind,
        obj: Obj,
        version: Option<Ver>,
        field: Option<&str>,
        values: Option<&[Told; 2]>,
    ) -> Result<(), StoreError> {
        let [from, to] = [0, 1].map(|at| event_value(values.map(|own| &own[at])).0);
        tx.execute(
            "INSERT INTO events(kind, obj_kind, obj_id, version, field, from_value, to_value, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            (
                kind.name(),
                obj.kind.name(),
                obj.id.to_string(),
                version.map(|own| own.number()),
                field,
                from,
                to,
                self.op.0.to_string(),
            ),
        )?;
        Ok(())
    }
}

/// 控えの後の記録についてDBが覚えていることと、戻す操作と消す操作の成功の記録は、戻さずに引き継ぐ。成功の
/// 記録まで戻すと、送り直しで、もう一度戻すか、後から書いた文章まで消してしまう
fn carry(now: &Connection, tx: &Transaction) -> Result<(), StoreError> {
    tx.execute_batch(
        "DELETE FROM notes; DELETE FROM troubles;
         DELETE FROM erasing; DELETE FROM unpacked;",
    )?;
    for all in [
        "notes",
        "troubles",
        "erasing",
        "unpacked",
        "requests WHERE coalesce(json_extract(reply, '$.restored'),
                                 json_extract(reply, '$.erased')) IS NOT NULL",
    ] {
        let table = all.split(' ').next().unwrap_or_default();
        let mut rows = now.prepare(&format!("SELECT * FROM {all}"))?;
        let count = rows.column_count();
        let marks = vec!["?"; count].join(", ");
        let mut rows = rows.query([])?;
        while let Some(row) = rows.next()? {
            let cells = (0..count).map(|at| row.get::<_, rusqlite::types::Value>(at));
            let cells = cells.collect::<Result<Vec<_>, _>>()?;
            // 同じ操作の記録が、控えの中にもあることがある
            let sql = format!("INSERT OR IGNORE INTO {table} VALUES ({marks})");
            tx.execute(&sql, rusqlite::params_from_iter(cells))?;
        }
    }
    Ok(())
}

/// 控えの中に、戻す人がいないか、管理者でないための断りか
fn is_stranger(reason: Reason) -> bool {
    matches!(
        reason,
        Reason::NotFound | Reason::NotAdmin | Reason::Retired
    )
}

/// 今のDBへ、一度に書き戻す。途中で止まれば、前の内容のまま
fn write_back(from: &Connection, to: &mut Connection) -> Result<(), StoreError> {
    let copy = Copy::new(from, to)?;
    loop {
        match copy.step(PAGES)? {
            StepResult::Done => return Ok(()),
            StepResult::More => {
                #[cfg(test)]
                crate::stop::at("restore:writing");
            }
            _ => return Err(StoreError::Busy),
        }
    }
}

fn unavailable(why: &str) -> StoreError {
    StoreError::Unavailable(why.into())
}

/// 頼まれた場所の書き方で、控えの場所を示す
fn placed(own: Restored, from: Source) -> Restored {
    let Source::Place(place) = from else {
        return own;
    };
    let backup = Backup {
        place: place.into(),
        ..own.backup
    };
    Restored { backup, ..own }
}

/// 操作IDの記録に残す返事。場所は、名前だけを残す
fn reply(own: &Restored) -> Value {
    json!({
        "backup": to_note(&own.backup), "position": own.position.to_string(),
        "skipped": own.skipped, "visibility": own.visibility, "redacted": own.redacted,
        "previous": own.previous, "complete": own.complete,
        "may_miss": own.may_miss,
    })
}

fn read_reply(own: &Value) -> Option<Restored> {
    Some(Restored {
        backup: from_note(&own["backup"])?,
        position: Position::parse(own["position"].as_str()?)?,
        skipped: own["skipped"].as_bool()?,
        visibility: own["visibility"].as_u64()?,
        redacted: own["redacted"].as_u64()?,
        previous: own["previous"].as_str().map(Into::into),
        complete: own["complete"].as_bool()?,
        may_miss: own["may_miss"].as_bool()?,
        troubles: Vec::new(),
    })
}
