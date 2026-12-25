//! 入力のJSON。知らない項目、二度ある項目、形の違う値を断る。

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use wmh_rules::ids::{CriterionId, GoalId, Rev, Ulid, Ver};
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::{Ai, Audience, CriterionInput, External, Origin, Permission, Provider};

use crate::refusal::Refusal;

/// 題と名前の長さの上限
pub const TITLE: usize = 120;
/// 要点の長さの上限
pub const SUMMARY: usize = 240;

/// 同じ鍵が二度あるオブジェクトを断って読んだ値
struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        from.deserialize_any(StrictVisitor).map(Self)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSONの値")
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, own: bool) -> Result<Value, E> {
        Ok(own.into())
    }

    fn visit_i64<E>(self, own: i64) -> Result<Value, E> {
        Ok(own.into())
    }

    fn visit_u64<E>(self, own: u64) -> Result<Value, E> {
        Ok(own.into())
    }

    fn visit_f64<E>(self, own: f64) -> Result<Value, E> {
        Ok(own.into())
    }

    fn visit_str<E>(self, own: &str) -> Result<Value, E> {
        Ok(own.into())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut from: A) -> Result<Value, A::Error> {
        let mut all = Vec::new();
        while let Some(Strict(own)) = from.next_element()? {
            all.push(own);
        }
        Ok(all.into())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut from: A) -> Result<Value, A::Error> {
        let mut all = Map::new();
        while let Some((key, Strict(own))) = from.next_entry()? {
            if all.insert(key, own).is_some() {
                return Err(A::Error::custom("同じ鍵が二度ある"));
            }
        }
        Ok(all.into())
    }
}

/// 同じ鍵が二度あるもの、値の後ろに続きがあるものは `None`
pub fn json(text: &str) -> Option<Value> {
    let Strict(own) = serde_json::from_str(text).ok()?;
    Some(own)
}

/// 公開範囲の値。決まった形のほかは `None`
pub fn ai(value: &Value) -> Option<Ai> {
    let own = value.as_object()?;
    if own.keys().any(|key| key != "all" && key != "except") {
        return None;
    }
    let permission = |value: &Value| Permission::from_name(value.as_str()?);
    let mut except = BTreeMap::new();
    if let Some(all) = own.get("except") {
        for (name, value) in all.as_object()? {
            except.insert(Provider::parse(name)?, permission(value)?);
        }
    }
    Some(Ai::new(permission(own.get("all")?)?, except))
}

fn external(value: &Value) -> Option<External> {
    External::from_name(value.as_str()?)
}

/// 項目に付いていた版。今の版かを、規則の前に確かめる
type Named = Rc<RefCell<Vec<(Obj, Ver)>>>;

/// 種類の合うWMHの対象。対象の全体を指す項目なので、箇所と、版のない種類の版は認めない。版は `named` に残す
fn object(named: &Named, value: &Value, kinds: &[Kind]) -> Option<Obj> {
    let Ref::Wmh(obj, version, None) = Ref::parse(value.as_str()?)? else {
        return None;
    };
    let versioned = !matches!(
        obj.kind,
        Kind::Actor | Kind::Project | Kind::Run | Kind::Report
    );
    if !kinds.contains(&obj.kind) || (version.is_some() && !versioned) {
        return None;
    }
    named.borrow_mut().extend(version.map(|at| (obj, at)));
    Some(obj)
}

/// 達成条件。知らない項目があれば `None`
fn criterion(named: &Named, value: &Value) -> Option<CriterionInput> {
    let own = value.as_object()?;
    let known = |key: &String| matches!(key.as_str(), "id" | "text" | "requires");
    if !own.keys().all(known) {
        return None;
    }
    let id = own.get("id").map(|own| Ulid::parse(own.as_str()?));
    let children = own.get("requires").map(|own| {
        let all = own.as_array()?.iter();
        all.map(|own| Some(GoalId(object(named, own, &[Kind::Goal])?.id)))
            .collect::<Option<Vec<_>>>()
    });
    // `?` は、項目があるのに読めなかったとき
    Some(CriterionInput {
        id: match id {
            Some(own) => Some(CriterionId(own?)),
            None => None,
        },
        text: own.get("text")?.as_str()?.into(),
        requires: match children {
            Some(own) => Some(own?),
            None => None,
        },
    })
}

fn inner(named: &Named, value: &Value) -> Option<Fields> {
    let own = value.as_object().cloned()?;
    Some(Fields(own, Rc::clone(named)))
}

fn origin(value: &Value) -> Option<Origin> {
    if let Some(text) = value.as_str() {
        let (to, audience) = (Ref::parse(text)?, None);
        return Some(Origin { to, audience });
    }
    let own = value.as_object().filter(|own| own.len() == 3)?;
    let (ai, external) = (ai(own.get("ai")?)?, external(own.get("external")?)?);
    Some(Origin {
        to: Ref::parse(own.get("ref")?.as_str()?)?,
        audience: Some(Audience { ai, external }),
    })
}

/// 操作の項目。読んだものから取り除き、残ったものを知らない項目として断る
#[derive(Clone, Default)]
pub struct Fields(Map<String, Value>, Named);

impl Fields {
    pub fn parse(text: &str) -> Result<Self, Refusal> {
        match json(text) {
            Some(Value::Object(own)) => Ok(Self(own, Named::default())),
            Some(_) => Err(Refusal::invalid("入力が、JSONのオブジェクトではない")),
            None => Err(Refusal::invalid(
                "入力がJSONとして読めないか、同じ項目が二度ある",
            )),
        }
    }

    /// 引数で渡された項目を足す
    pub fn put(&mut self, name: &'static str, value: Value) -> Result<(), Refusal> {
        match self.0.insert(name.into(), value) {
            None => Ok(()),
            Some(_) => Err(Refusal::invalid(format!(
                "同じ項目が、引数と --input の両方にある: {name}"
            ))),
        }
    }

    pub fn value(&self) -> Value {
        self.0.clone().into()
    }

    /// 読んだ項目に付いていた版。写しどうしで共有する
    pub fn named_versions(&self) -> Vec<(Obj, Ver)> {
        self.1.borrow().clone()
    }

    pub fn finish(self) -> Result<(), Refusal> {
        match self.0.is_empty() {
            true => Ok(()),
            false => Err(Refusal::invalid("知らない項目がある")),
        }
    }

    fn read<T>(
        &mut self,
        name: &'static str,
        read: impl FnOnce(&Value) -> Option<T>,
    ) -> Result<Option<T>, Refusal> {
        let bad = || Refusal::invalid(format!("項目の形が違う: {name}。書き方は --help で分かる"));
        let value = self.0.remove(name);
        value.map(|own| read(&own).ok_or_else(bad)).transpose()
    }

    /// 並び。一つでも読めなければ断る
    pub fn all<T>(
        &mut self,
        name: &'static str,
        read: impl Fn(&Value) -> Option<T>,
    ) -> Result<Option<Vec<T>>, Refusal> {
        self.read(name, |own| own.as_array()?.iter().map(read).collect())
    }

    /// 長さの上限がある、1行の文章
    pub fn line(&mut self, name: &'static str, most: usize) -> Result<Option<String>, Refusal> {
        self.read(name, |own| {
            let fits = |own: &&str| !own.contains(['\n', '\r']) && own.chars().count() <= most;
            own.as_str().filter(fits).map(Into::into)
        })
    }

    pub fn text(&mut self, name: &'static str) -> Result<Option<String>, Refusal> {
        self.read(name, |own| own.as_str().map(Into::into))
    }

    pub fn texts(&mut self, name: &'static str) -> Result<Option<Vec<String>>, Refusal> {
        self.all(name, |own| own.as_str().map(Into::into))
    }

    pub fn flag(&mut self, name: &'static str) -> Result<Option<bool>, Refusal> {
        let own = self.0.remove(name);
        let bad = || {
            let option = name.replace('_', "-");
            Refusal::invalid(format!(
                "項目の形が違う: {name}。引数なら --{option} yes か --{option} no、JSONなら true か false"
            ))
        };
        own.map(|own| own.as_bool().ok_or_else(bad)).transpose()
    }

    /// 選択肢などの番号
    pub fn number(&mut self, name: &'static str) -> Result<Option<u32>, Refusal> {
        self.read(name, |own| own.as_u64()?.try_into().ok())
    }

    /// 更新番号
    pub fn rev(&mut self, name: &'static str) -> Result<Option<Rev>, Refusal> {
        self.read(name, |own| Rev::new(own.as_u64()?))
    }

    /// 中に項目を持つもの。読み終えたら、[`Fields::finish`] で、知らない項目を断る
    pub fn inner(&mut self, name: &'static str) -> Result<Option<Fields>, Refusal> {
        let named = Rc::clone(&self.1);
        self.read(name, |own| inner(&named, own))
    }

    /// [`Fields::inner`] の並び
    pub fn inners(&mut self, name: &'static str) -> Result<Option<Vec<Fields>>, Refusal> {
        let named = Rc::clone(&self.1);
        self.all(name, |own| inner(&named, own))
    }

    /// 決まった名前のどれか
    pub fn named<T>(
        &mut self,
        name: &'static str,
        parse: fn(&str) -> Option<T>,
    ) -> Result<Option<T>, Refusal> {
        self.read(name, |own| parse(own.as_str()?))
    }

    pub fn object(&mut self, name: &'static str, kind: Kind) -> Result<Option<Obj>, Refusal> {
        let named = Rc::clone(&self.1);
        self.read(name, |own| object(&named, own, &[kind]))
    }

    pub fn objects(&mut self, name: &'static str, kind: Kind) -> Result<Option<Vec<Obj>>, Refusal> {
        self.objects_of(name, &[kind])
    }

    /// いくつかの種類のどれかの、対象の並び
    pub fn objects_of(
        &mut self,
        name: &'static str,
        kinds: &[Kind],
    ) -> Result<Option<Vec<Obj>>, Refusal> {
        let named = Rc::clone(&self.1);
        self.all(name, |own| object(&named, own, kinds))
    }

    pub fn criteria(&mut self) -> Result<Option<Vec<CriterionInput>>, Refusal> {
        let named = Rc::clone(&self.1);
        self.all("criteria", |own| criterion(&named, own))
    }

    /// 外すことを `null` で示せる対象。省けば `None`、`null` なら `Some(None)`
    pub fn unset_or_object(
        &mut self,
        name: &'static str,
        kind: Kind,
    ) -> Result<Option<Option<Obj>>, Refusal> {
        let named = Rc::clone(&self.1);
        self.read(name, |own| match own {
            Value::Null => Some(None),
            own => object(&named, own, &[kind]).map(Some),
        })
    }

    /// 消すことを `null` で示せる文章。`null` は、空の文章と同じにする
    pub fn unset_or_text(&mut self, name: &'static str) -> Result<Option<String>, Refusal> {
        self.read(name, |own| match own {
            Value::Null => Some(String::new()),
            own => own.as_str().map(Into::into),
        })
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    /// どの製品のものでもよい参照
    pub fn reference(&mut self, name: &'static str) -> Result<Option<Ref>, Refusal> {
        self.read(name, |own| Ref::parse(own.as_str()?))
    }

    /// 参照する資料
    pub fn refs(&mut self, name: &'static str) -> Result<Option<Vec<Ref>>, Refusal> {
        self.all(name, |own| Ref::parse(own.as_str()?))
    }

    pub fn ai(&mut self) -> Result<Option<Ai>, Refusal> {
        self.read("ai", ai)
    }

    pub fn external(&mut self) -> Result<Option<External>, Refusal> {
        self.read("external", external)
    }

    pub fn derived_from(&mut self) -> Result<Vec<Origin>, Refusal> {
        Ok(self.all("derived_from", origin)?.unwrap_or_default())
    }
}
