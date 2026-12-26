//! 参照を使っている記録を引く。

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj, Ref, Spot};
use wmh_rules::reject::Reason;
use wmh_rules::{Audience, Reader, View, audience_of, caller};
use wmh_store::{DbView, Used};

use super::list::Paging;
use super::page::{Item, Page, broken, given, head, versions};
use super::parse;
use crate::call::Call;
use crate::refusal::Refusal;
use crate::reply::{Reply, reference};
use crate::value_file::{ValueFile, ai_json};

/// 引いた箇所との合い方。小さいものを先に並べる
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Match {
    /// 範囲が重なる。端が触れるものを含む
    Overlap,
    /// 箇所を付けずに、全体へ結んだ
    Whole,
    /// 箇所を指定せずに引いた
    Object,
    /// 書き方が違って、比べられない
    Unclear,
}

impl Match {
    fn name(self) -> &'static str {
        match self {
            Self::Overlap => "overlap",
            Self::Whole => "whole",
            Self::Object => "object",
            Self::Unclear => "unclear",
        }
    }
}

/// 結んだ先の版。小さいものを先に並べる
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Age {
    /// 引いた版。版を付けずに引いたときは、今の版
    Same,
    /// 版を付けずに結んだ
    Unnamed,
    Other,
}

/// 使い方の名前を、並べる順に挙げたもの
const ROLES: [&str; 10] = [
    "input",
    "target",
    "evidence",
    "made_from",
    "derived_from",
    "reflected_in",
    "integrated_as",
    "related",
    "replaced_by",
    "source",
];

/// 見つけた使い方
struct Found {
    by: Obj,
    used: Used,
    role: &'static str,
    to: Ref,
    how: Match,
    age: Age,
    updated: Time,
    /// 同じ記録の、何番目か
    turn: usize,
    /// 結んだ先を示すので、返す中身に入れる値
    value: Audience,
}

impl Found {
    /// 続きの位置。記録のIDに、二つ目からは番号を付ける
    fn place(&self) -> String {
        match self.turn {
            1 => self.by.id.to_string(),
            turn => format!("{}:{turn}", self.by.id),
        }
    }
}

pub fn links(call: &Call) -> Result<Reply, Refusal> {
    let text = call.args.refs().first().copied().unwrap_or_default();
    let asked = parse(text)?;
    let only_same = call.args.value("same_version") == Some("yes");
    if only_same && version_of(&asked).is_none() {
        return Err(Refusal::invalid("--same-version は、版の付いた参照で使う"));
    }
    if let Ref::Git {
        path: None,
        spot: Some(_),
        ..
    } = asked
    {
        return Err(Refusal::invalid(
            "コミットの全体には、箇所がない。箇所は、パスの後に付ける",
        ));
    }
    let paging = Paging::read(call)?;
    let (given, file, store) = (call.given()?, ValueFile::read(), call.store()?);
    let mut reply = Reply::new(Value::Null);
    // 形の分からない参照は、文字を比べて探すので、件数を示さない
    reply.untold = matches!(asked, Ref::Unknown(_));
    let (reader, items) = store.read(|view| {
        let reader = caller(view, &given)?.reader;
        let (mut found, withheld) = search(view, &reader, &asked)?;
        reply.withheld = withheld;
        found.retain(|own| !only_same || own.age != Age::Other);
        let mut turns: BTreeMap<Obj, usize> = BTreeMap::new();
        for own in &mut found {
            let turn = turns.entry(own.by).or_default();
            *turn += 1;
            own.turn = *turn;
        }
        paging.skip(&mut found, Found::place)?;
        paging.cut(&mut found, Found::place, &mut reply);
        let items = found.iter().map(|own| item(view, &reader, &asked, own));
        let items: Vec<Item> = items.collect::<Result<_, Refusal>>()?;
        Ok::<_, Refusal>((reader, items))
    })?;
    let mut reply = paging.deliver(reply, items, &reader, &file);
    if let Some(items) = reply.data["items"].as_array_mut() {
        // 会話の値のファイルに書けず、返せなかったもの
        items.retain(|own| own["status"] != "unavailable");
    }
    reply.data["ref"] = text.into();
    Ok(reply)
}

/// 返す順に並べた、使い方と、送れないものの件数。箇所と版が合わないものも、送れなければ数える。範囲を
/// 変えて引いて、送れないもののある所を探れないようにするため（WMH-17）
fn search(view: &DbView, reader: &Reader, asked: &Ref) -> Result<(Vec<Found>, usize), Refusal> {
    let mut now = None;
    let mut uses = Vec::new();
    if let Ref::Wmh(obj, version, _) = asked {
        let object = given(view, reader, *obj)?;
        let own = versions(&object);
        if version.is_some_and(|version| version.number() > own.used) {
            return Err(Refusal::on(Reason::NotFound, *obj, *version));
        }
        now = own.now;
        if obj.kind == Kind::Doc {
            let all = view.replaced_with(DocId(obj.id))?.into_iter();
            uses.extend(all.map(|by| {
                (
                    by.into(),
                    Used::Now,
                    "replaced_by",
                    Ref::Wmh(*obj, None, None),
                )
            }));
        }
    }
    let all = view.uses(asked)?.into_iter();
    uses.extend(all.map(|own| (own.by, own.used, own.role.name(), own.to)));

    let mut kinds: BTreeMap<Kind, BTreeSet<Ulid>> = BTreeMap::new();
    for own in &uses {
        kinds.entry(own.0.kind).or_default().insert(own.0.id);
    }
    let mut known = BTreeMap::new();
    for (kind, ids) in kinds {
        let ids: Vec<Ulid> = ids.into_iter().collect();
        let all = view.overview_of(kind, &ids)?.into_iter();
        known.extend(all.map(|own| (own.obj, own)));
    }

    let mut closed = BTreeSet::new();
    let mut found: BTreeMap<(Obj, &str, String), Found> = BTreeMap::new();
    for (by, used, role, to) in uses {
        let own = known.get(&by).ok_or_else(broken)?;
        let mut page = Page::new(view, reader, &own.audience);
        let to = match own.audience.readable(reader) {
            true => page.words("to", to)?,
            false => None,
        };
        // 相手は引いた対象そのものなので、送れることを確かめてある
        let Some(to) = to else {
            closed.insert((by, role));
            continue;
        };
        let Some(how) = compare(asked, &to) else {
            continue;
        };
        let age = match (version_of(asked).or(now), version_of(&to)) {
            (Some(asked), Some(to)) if asked != to => Age::Other,
            (Some(_), None) => Age::Unnamed,
            _ => Age::Same,
        };
        let key = (by, role, to.to_string());
        let own = Found {
            by,
            used,
            role,
            to,
            how,
            age,
            updated: own.updated,
            turn: 1,
            value: page.whole,
        };
        // 同じ参照を、版ごとに挙げ直していることがある。最後のものだけを示す
        match found.get(&key) {
            Some(old) if old.used >= own.used => {}
            _ => _ = found.insert(key, own),
        }
    }
    let mut found: Vec<Found> = found.into_values().collect();
    // 参照の文字は、比べるたびに作らない
    found.sort_by_cached_key(|own| {
        let role = ROLES.iter().position(|role| *role == own.role);
        let new = Reverse((own.updated, own.by.id));
        (own.age, own.how, role, new, own.to.to_string())
    });
    Ok((found, closed.len()))
}

fn item(view: &DbView, reader: &Reader, asked: &Ref, own: &Found) -> Result<Item, Refusal> {
    let object = view.object(own.by)?.ok_or_else(broken)?;
    let audience = audience_of(view, &object)?;
    let mut page = Page::new(view, reader, &audience);
    let title = page.title(&object)?.ok_or_else(broken)?;
    let version = match own.used {
        Used::Unversioned => None,
        Used::Version(version) => Some(version),
        Used::Now => versions(&object).now,
    };
    let at = reference(own.by, version);
    page.add(&audience);
    page.add(&own.value);
    let (asked, to) = (version_of(asked), version_of(&own.to));
    let other = asked.is_some() && to.is_some() && asked != to;
    let mut json = json!({
        "ref": at, "role": own.role, "title": title, "state": head(&object).state,
        "to": own.to.to_string(), "match": own.how.name(), "other_version": other,
        "ai": ai_json(&audience.ai), "external": audience.external.name(),
    });
    if !page.hidden.is_empty() {
        json["hidden"] = page.hidden.into();
    }
    Ok(Item {
        json,
        own: at,
        values: page.values,
    })
}

fn version_of(own: &Ref) -> Option<Ver> {
    match own {
        Ref::Wmh(_, version, _) | Ref::Foreign(_, _, version, _) => *version,
        Ref::Git { .. } | Ref::Unknown(_) => None,
    }
}

/// 同じ対象を指す二つの参照の、箇所の合い方。重ならなければ `None`
fn compare(asked: &Ref, to: &Ref) -> Option<Match> {
    match (asked, to) {
        (Ref::Wmh(_, _, asked), Ref::Wmh(_, _, to))
        | (Ref::Foreign(_, _, _, asked), Ref::Foreign(_, _, _, to)) => {
            spots(asked.as_ref(), to.as_ref())
        }
        (
            Ref::Git {
                path: asked,
                spot: at,
                ..
            },
            Ref::Git { path, spot, .. },
        ) => match (asked, path) {
            (None, _) => Some(Match::Object),
            (Some(_), None) => Some(Match::Whole),
            (Some(asked), Some(path)) if decoded(asked) == decoded(path) => {
                spots(at.as_ref(), spot.as_ref())
            }
            _ => None,
        },
        (Ref::Unknown(asked), Ref::Unknown(to)) => {
            let split = |own: &str| match own.split_once('#') {
                Some((head, spot)) if !spot.is_empty() => (decoded(head), Some(Spot::parse(spot))),
                _ => (decoded(own), None),
            };
            let ((asked, at), (to, spot)) = (split(asked), split(to));
            (asked == to)
                .then(|| spots(at.as_ref(), spot.as_ref()))
                .flatten()
        }
        _ => None,
    }
}

fn spots(asked: Option<&Spot<String>>, to: Option<&Spot<String>>) -> Option<Match> {
    let heading = |own: &str| own.starts_with("sec=");
    match (asked, to) {
        (None, _) => Some(Match::Object),
        (Some(_), None) => Some(Match::Whole),
        (Some(Spot::Range(one, from, to)), Some(Spot::Range(other, start, end)))
            if one == other =>
        {
            (from <= end && start <= to).then_some(Match::Overlap)
        }
        (Some(Spot::Text(one)), Some(Spot::Text(other))) => match decoded(one) == decoded(other) {
            true => Some(Match::Overlap),
            // 見出しどうしは、同じ見出しだけを重なるとみなす
            false if heading(one) && heading(other) => None,
            false => Some(Match::Unclear),
        },
        _ => Some(Match::Unclear),
    }
}

/// パーセント符号化した文字を戻す。戻せない形は、そのままにする
fn decoded(text: &str) -> String {
    let (mut bytes, mut rest) = (Vec::new(), text.as_bytes());
    while let [first, more @ ..] = rest {
        let code = match (first, more) {
            (b'%', [high, low, ..]) if high.is_ascii_hexdigit() && low.is_ascii_hexdigit() => {
                let digits = std::str::from_utf8(&more[..2]).ok();
                digits.and_then(|own| u8::from_str_radix(own, 16).ok())
            }
            _ => None,
        };
        bytes.push(code.unwrap_or(*first));
        rest = &more[if code.is_some() { 2 } else { 0 }..];
    }
    String::from_utf8(bytes).unwrap_or_else(|_| text.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 箇所の合い方の、すべての組。端が触れるものも、重なるとする
    #[test]
    fn spots_are_compared_by_their_form() {
        let doc = "wmh:doc/01QAP5DRJ0PYFMEZVD8D8HC5AV";
        let (git, file) = ("git:abcdef0@abcdef1:docs/a.md", "file:docs/a.md");
        for (asked, to, how) in [
            ("", "#line=3-5", Some(Match::Object)),
            ("#line=5", "", Some(Match::Whole)),
            ("#line=5-9", "#line=3-5", Some(Match::Overlap)),
            ("#line=1-3", "#line=3-5", Some(Match::Overlap)),
            ("#line=6-9", "#line=3-5", None),
            ("#line=1-2", "#line=3-5", None),
            ("#t=509.5", "#t=500-520", Some(Match::Overlap)),
            ("#t=520.001", "#t=500-520", None),
            ("#page=3", "#line=3", Some(Match::Unclear)),
            ("#sec=A", "#line=3", Some(Match::Unclear)),
            ("#sec=A", "#sec=A", Some(Match::Overlap)),
            ("#sec=%E9%A0%86", "#sec=順", Some(Match::Overlap)),
            ("#sec=A", "#sec=B", None),
            ("#sec=A", "#箇所", Some(Match::Unclear)),
        ] {
            for head in [doc, git, file] {
                let [asked, to] = [asked, to].map(|spot| parse(&format!("{head}{spot}")).unwrap());
                assert_eq!(compare(&asked, &to), how, "{asked} {to}");
            }
        }
        let of = |text: &str| parse(text).unwrap();
        let commit = of("git:abcdef0@abcdef1");
        assert_eq!(compare(&commit, &of(git)), Some(Match::Object));
        assert_eq!(compare(&of(git), &commit), Some(Match::Whole));
        assert_eq!(
            compare(&of(git), &of("git:abcdef0@abcdef1:docs/b.md")),
            None
        );
        assert_eq!(compare(&of(file), &of("file:docs/b.md")), None);
        assert_eq!(decoded("%E9%A0%86%"), "順%");
        assert_eq!(decoded("%FF"), "%FF");
    }
}
