//! 語で探す。

use std::cmp::Reverse;
use std::collections::BTreeMap;

use serde_json::{Value, json};
use wmh_rules::change::State;
use wmh_rules::ids::TextId;
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::rows::*;
use wmh_rules::{Audience, Reader, caller, text_value};
use wmh_store::{DbView, Listed};

use super::list::Paging;
use super::page::{Item, broken, merge, open};
use super::words::Words;
use crate::call::Call;
use crate::refusal::Refusal;
use crate::reply::{Reply, reference};
use crate::value_file::ValueFile;

/// 探す種類の名前と、対象の種類。決定は、終結した問い
const KINDS: [(&str, Kind); 6] = [
    ("decision", Kind::Question),
    ("report", Kind::Report),
    ("doc", Kind::Doc),
    ("goal", Kind::Goal),
    ("task", Kind::Task),
    ("question", Kind::Question),
];
/// `--kind` を省いたとき
const USUAL: [&str; 3] = ["decision", "report", "doc"];

/// 一つの対象の、当たった所
struct Hit {
    /// 語ごとに、どれかの文章に当たったか
    words: Vec<bool>,
    /// 初めに当たった文章。題、要点、ほかの順
    rank: usize,
    field: String,
    text: TextId,
    value: Audience,
}

pub fn find(call: &Call) -> Result<Reply, Refusal> {
    let words = Words::parse(&call.args.refs().join(" "))?;
    let kinds = call.args.read("kind", |own| {
        let known = |own: &str| KINDS.iter().map(|kind| kind.0).find(|kind| *kind == own);
        own.split(',').map(known).collect::<Option<Vec<_>>>()
    })?;
    let kinds = kinds.unwrap_or(USUAL.into());
    let old = call.args.value("all") == Some("yes");
    let paging = Paging::read(call)?;
    let (given, file, store) = (call.given()?, ValueFile::read(), call.store()?);
    let mut reply = Reply::new(Value::Null);
    // 語を変えて件数を見れば、送れないものの中身を探れるので、あることも示さない（WMH-17）
    reply.untold = true;
    let (reader, items) = store.read(|view| {
        let reader = caller(view, &given)?.reader;
        let mut all = Vec::new();
        for kind in [
            Kind::Question,
            Kind::Report,
            Kind::Doc,
            Kind::Goal,
            Kind::Task,
        ] {
            let mut names = KINDS.iter().filter(|own| own.1 == kind);
            if !names.any(|own| kinds.contains(&own.0)) {
                continue;
            }
            let any = kind != Kind::Question || kinds.contains(&"question");
            let mut known = view.overview(kind)?;
            known.retain(|own| {
                let wanted = any || own.state == State::Question(QuestionState::Resolved);
                wanted && (old || !is_old(own.state)) && own.audience.readable(&reader)
            });
            all.extend(search(view, &reader, kind, known, &words)?);
        }
        all.sort_by_key(|(own, hit)| (hit.rank, Reverse((own.updated, own.obj.id))));
        let place = |own: &(Listed, Hit)| own.0.obj.id.to_string();
        paging.skip(&mut all, place)?;
        paging.cut(&mut all, place, &mut reply);
        let items = all.iter().map(|(own, hit)| {
            let asked = Ref::Wmh(own.obj, None, None);
            let mut item = open(view, &reader, &reference(own.obj, None), &asked, false)?;
            if item.values.is_empty() {
                return Err(broken());
            }
            // 前後の文は、返すものの分だけ作る
            let body = view.text(hit.text)?.ok_or_else(broken)?.body;
            let hit_at = json!({"field": hit.field, "excerpt": words.excerpt(&body)});
            merge(&mut item.json, json!({"hit": hit_at}));
            if !item.values.contains(&hit.value.ai) {
                item.values.push(hit.value.ai.clone());
            }
            Ok(item)
        });
        let items: Vec<Item> = items.collect::<Result<_, Refusal>>()?;
        Ok::<_, Refusal>((reader, items))
    })?;
    Ok(paging.deliver(reply, items, &reader, &file))
}

/// 置き換え済みと却下の文書、差し戻された報告。頼まれたときだけ返す
fn is_old(state: State) -> bool {
    matches!(
        state,
        State::Doc(DocState::Replaced | DocState::Rejected) | State::Report(ReportState::Returned)
    )
}

/// `known` のうち、すべての語を、送れる文章だけで含むもの。送れない文章に当たったことは、当たらなかったのと
/// 同じに扱う（WMH-17）
fn search(
    view: &DbView,
    reader: &Reader,
    kind: Kind,
    known: Vec<Listed>,
    words: &Words,
) -> Result<Vec<(Listed, Hit)>, Refusal> {
    let mut known: BTreeMap<Obj, Listed> = known.into_iter().map(|own| (own.obj, own)).collect();
    let mut hits: BTreeMap<Obj, Hit> = BTreeMap::new();
    let mut stopped = None;
    let hit = |body: &str| words.within(body).next().is_some();
    // 当たった所は、対象の値を付けて返すので、それより厳しい文章は使わない
    let inside = known
        .iter()
        .map(|(obj, own)| (*obj, reader.within(&own.audience)));
    let inside: BTreeMap<Obj, Reader> = inside.collect();
    view.search(kind, hit, |obj, field, id, body| {
        let Some(reader) = inside.get(&obj).filter(|_| stopped.is_none()) else {
            return;
        };
        let value = match text_value(view, id) {
            Ok(value) if value.readable(reader) => value,
            Ok(_) => return,
            Err(error) => {
                stopped = Some(error);
                return;
            }
        };
        let rank = match field {
            "title" => 0,
            "summary" => 1,
            _ => 2,
        };
        let new = || Hit {
            words: vec![false; words.count()],
            rank,
            field: field.into(),
            text: id,
            value: value.clone(),
        };
        let hit = hits.entry(obj).or_insert_with(new);
        words.within(body).for_each(|at| hit.words[at] = true);
        if rank < hit.rank {
            let words = std::mem::take(&mut hit.words);
            *hit = Hit { words, ..new() };
        }
    })?;
    if let Some(error) = stopped {
        return Err(error.into());
    }
    hits.retain(|_, own| own.words.iter().all(|own| *own));
    let found = hits.into_iter();
    let found = found.map(|(obj, hit)| Ok((known.remove(&obj).ok_or_else(broken)?, hit)));
    found.collect()
}
