//! 履歴を、位置の後から順に読む。

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fmt;

use rusqlite::{Params, Row};
use wmh_rules::View;
use wmh_rules::change::{Event, EventKind, Field};
use wmh_rules::ids::{OpId, RefId, TextId, Ulid, Ver};
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::rows::Act;

use crate::codec::{broken, named, number, optional_ulid, read_event_value, ulid};
use crate::view::{act, made};
use crate::{DbView, StoreError};

/// 読んだ所までの位置。DBの世代と、履歴の通し番号
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub generation: Ulid,
    pub seq: u64,
}

impl Position {
    /// `<世代>:<通し番号>` でなければ `None`
    pub fn parse(text: &str) -> Option<Self> {
        let (generation, seq) = text.split_once(':')?;
        let digits = seq.bytes().all(|b| b.is_ascii_digit());
        Some(Self {
            generation: Ulid::parse(generation)?,
            seq: digits.then(|| seq.parse().ok())??,
        })
    }
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.generation, self.seq)
    }
}

/// ある対象の、ある種類の変化のうち、返すもの
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    All,
    Nothing,
    /// この操作のものだけを返さない
    Except(OpId),
}

impl Shown {
    /// 操作 `op` の変化を返すか
    pub fn includes(self, op: OpId) -> bool {
        match self {
            Self::All => true,
            Self::Nothing => false,
            Self::Except(own) => own != op,
        }
    }
}

/// 履歴の1件
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    pub seq: u64,
    pub event: Event,
    /// した人、判断した人、時刻、操作ID。`source` は、その操作の発端
    pub act: Act,
    /// 対象の発端。対象を作った操作のもの
    pub origin: Option<Ref<TextId>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changes {
    pub items: Vec<Recorded>,
    /// 続きを読むときに渡す位置
    pub position: Position,
    /// 上限のために返さなかった件数
    pub remaining: u64,
}

impl DbView<'_> {
    /// 今の位置。全体を読む前に取っておくと、読んでいる間の変化を落とさない
    pub fn position(&self) -> Result<Position, StoreError> {
        let sql = "SELECT generation, (SELECT coalesce(max(seq), 0) FROM events) AS seq FROM meta";
        let read = |row: &Row| {
            Ok(Position {
                generation: ulid(row, "generation")?,
                seq: unsigned(row, "seq")?,
            })
        };
        self.all(sql, [], read)?.pop().ok_or_else(broken)
    }

    /// `after` の後の履歴を、古い順に `limit` 件まで返す。`kinds` があれば、その種類だけにする。
    ///
    /// 世代が違うか、今より先の位置なら、`Resync` で断る。空を返すと、変化を見落とすため。
    /// 残りがなければ、位置は、種類が合わずに飛ばした分も含めて、調べ終えた所まで進む
    pub fn changes(
        &self,
        after: Position,
        kinds: Option<&[EventKind]>,
        limit: u32,
    ) -> Result<Changes, StoreError> {
        self.events(after, None, kinds, limit)
    }

    /// `after` の後の、`kinds` の履歴のうち、`shows` が返すとしたものだけを、古い順に `limit` 件まで返す。
    ///
    /// 残りも、返すものだけを数える。残りがあれば、位置は最後に返したものまで、なければ、調べ終えた所
    /// まで進む。返さないものがあったことは、返すもの、残り、位置のどれにも表れない。位置は、返したものの番号か、
    /// 今の位置だけになる
    pub fn changes_shown<E: From<StoreError>>(
        &self,
        after: Position,
        kinds: &[EventKind],
        limit: u32,
        mut shows: impl FnMut(EventKind, Obj) -> Result<Shown, E>,
    ) -> Result<Changes, E> {
        let now = self.reached(after)?;
        let sql = "SELECT seq, kind, obj_kind, obj_id, op_id FROM events
                   WHERE seq > ?1 AND kind IN (SELECT value FROM json_each(?2)) ORDER BY seq";
        let found = self.all(sql, (number(after.seq)?, names(kinds)), |row| {
            let obj = Obj {
                kind: named(row, "obj_kind", Kind::from_name)?,
                id: ulid(row, "obj_id")?,
            };
            Ok((
                unsigned(row, "seq")?,
                named(row, "kind", EventKind::from_name)?,
                obj,
                OpId(ulid(row, "op_id")?),
            ))
        })?;
        // 同じ対象の変化が続くことが多いので、一度確かめたものは覚えておく
        let mut known = BTreeMap::new();
        let mut shown = Vec::new();
        for (seq, kind, obj, op) in found {
            let own = match known.entry((kind.name(), obj)) {
                Entry::Occupied(own) => *own.get(),
                Entry::Vacant(own) => *own.insert(shows(kind, obj)?),
            };
            shown.extend(own.includes(op).then_some(seq));
        }
        let remaining = shown.len().saturating_sub(limit as usize);
        shown.truncate(limit as usize);
        let sql = "SELECT events.seq AS place, * FROM events LEFT JOIN acts USING (op_id)
                   WHERE events.seq IN (SELECT value FROM json_each(?1)) ORDER BY place";
        let items = self.recorded(sql, [serde_json::json!(shown).to_string()])?;
        let last = items.last().filter(|_| remaining > 0);
        let seq = last.map_or(now.seq, |own| own.seq);
        Ok(Changes {
            items,
            position: Position { seq, ..now },
            remaining: remaining as u64,
        })
    }

    /// 今の位置。世代が違うか、今より先の位置を渡されたら断る
    fn reached(&self, after: Position) -> Result<Position, StoreError> {
        let now = self.position()?;
        match after.generation != now.generation || after.seq > now.seq {
            true => Err(StoreError::Resync),
            false => Ok(now),
        }
    }

    /// 履歴の行に、対象の発端を付けて読む
    fn recorded(&self, sql: &str, given: impl Params) -> Result<Vec<Recorded>, StoreError> {
        let mut items = self.all(sql, given, recorded)?;
        for item in &mut items {
            // 消したことと、厳しくしたことの変化は、戻した内容にない対象のものもある。発端は分からない
            let kinds = [EventKind::Redacted, EventKind::Visibility];
            if !kinds.contains(&item.event.kind) || self.object(item.event.obj)?.is_some() {
                item.origin = self.origin(item.event.obj)?;
            }
        }
        Ok(items)
    }

    /// 一つの対象の履歴。位置と残りの扱いは、[`DbView::changes`] と同じ
    pub fn history(
        &self,
        of: Obj,
        after: Option<Position>,
        limit: u32,
    ) -> Result<Changes, StoreError> {
        let first = Position {
            seq: 0,
            ..self.position()?
        };
        self.events(after.unwrap_or(first), Some(of), None, limit)
    }

    fn events(
        &self,
        after: Position,
        of: Option<Obj>,
        kinds: Option<&[EventKind]>,
        limit: u32,
    ) -> Result<Changes, StoreError> {
        let now = self.reached(after)?;
        let from = number(after.seq)?;
        let kinds = kinds.map(names);
        // 対応する `acts` がない履歴も選び、読むときに壊れているものとして止める
        let chosen = "FROM events LEFT JOIN acts USING (op_id)
             WHERE events.seq > ?1 AND (?2 IS NULL OR kind IN (SELECT value FROM json_each(?2)))
             AND (?3 IS NULL OR (obj_kind = ?3 AND obj_id = ?4))";
        let (kind, id) = (of.map(|of| of.kind.name()), of.map(|of| of.id.to_string()));
        let items = self.recorded(
            &format!("SELECT events.seq AS place, * {chosen} ORDER BY place LIMIT ?5"),
            (from, &kinds, kind, &id, limit),
        )?;
        let sql = format!("SELECT count(*) AS count {chosen}");
        let total = self.all(&sql, (from, &kinds, kind, &id), |row| {
            unsigned(row, "count")
        })?;
        let remaining = total.iter().sum::<u64>() - items.len() as u64;
        let seq = match (remaining, items.last()) {
            (0, _) => now.seq,
            (_, Some(last)) => last.seq,
            (_, None) => after.seq,
        };
        Ok(Changes {
            items,
            position: Position { seq, ..now },
            remaining,
        })
    }

    /// 対象を作った操作の発端
    fn origin(&self, obj: Obj) -> Result<Option<Ref<TextId>>, StoreError> {
        let made = made(&self.object(obj)?.ok_or_else(broken)?);
        let read = |id: RefId| self.reference(id)?.ok_or_else(broken);
        Ok(made.source.map(read).transpose()?.map(|(.., to)| to))
    }
}

/// 種類の名前の並び
fn names(kinds: &[EventKind]) -> String {
    let names = kinds.iter().map(|kind| kind.name());
    serde_json::Value::from_iter(names).to_string()
}

fn unsigned(row: &Row, column: &str) -> Result<u64, StoreError> {
    let value: i64 = row.get(column)?;
    value.try_into().map_err(|_| broken())
}

/// 履歴の1件
pub(crate) fn event(row: &Row) -> Result<Event, StoreError> {
    let obj = Obj {
        kind: named(row, "obj_kind", Kind::from_name)?,
        id: ulid(row, "obj_id")?,
    };
    let version: Option<u64> = row.get("version")?;
    let field: Option<String> = row.get("field")?;
    Ok(Event {
        kind: named(row, "kind", EventKind::from_name)?,
        obj,
        version: version.and_then(Ver::new),
        field: field
            .map(|name| Field::from_name(&name).ok_or_else(broken))
            .transpose()?,
        from: read_event_value(row, obj.kind, "from_value", "from_text")?,
        to: read_event_value(row, obj.kind, "to_value", "to_text")?,
        reason: optional_ulid(row, "reason")?.map(TextId),
    })
}

/// 対象の発端は、まだ入れない
fn recorded(row: &Row) -> Result<Recorded, StoreError> {
    Ok(Recorded {
        seq: unsigned(row, "place")?,
        event: event(row)?,
        act: act(row)?,
        origin: None,
    })
}
