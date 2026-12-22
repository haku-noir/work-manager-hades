//! 今の状態の読み出し。

use alloc::{collections::BTreeMap, vec::Vec};

use crate::{
    audience::{Audience, Reader},
    change::{Change, NewText},
    ids::*,
    refs::*,
    reject::Stop,
    rows::*,
};

/// 今の状態。保存の側がDBの上に作る。
///
/// 一つの操作の間は、同じ時点の状態を返す。
pub trait View {
    /// 読み出しの失敗。
    type Error;

    /// 対象が一つもないか。
    fn is_empty(&self) -> Result<bool, Self::Error>;

    fn object(&self, obj: Obj) -> Result<Option<Object>, Self::Error>;

    /// 管理者の印があるActor。活動を終えた人が混ざっていてもよい。
    fn admins(&self) -> Result<Vec<ActorId>, Self::Error>;

    /// 文章が `body` と同じか。その文章がなければ `false`。
    fn same_text(&self, id: TextId, body: &str) -> Result<bool, Self::Error>;

    /// 文章だけの値。
    fn text_audience(&self, id: TextId) -> Result<TextAudience, Self::Error>;

    /// `of` を直接、内容の元にした対象。版は問わず、外した参照は除く。Actorと実行は、内容の元にならない。
    ///
    /// - `of` を `derived_from` か `made_from` で挙げたもの
    /// - `of` がTaskなら、その報告
    /// - `of` が報告なら、一緒に登録した成果物（その実行が作った版のあるもの）
    fn derived(&self, of: Obj) -> Result<Vec<Obj>, Self::Error>;
}

/// `texts` の行が持つ、文章だけの値。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextAudience {
    /// 行がない。保存の内容が壊れている。
    Missing,
    /// 行に値の指定がない。対象の値に従う。
    Follows,
    Own(Audience),
}

impl From<&NewText> for TextAudience {
    fn from(text: &NewText) -> Self {
        text.audience.clone().map_or(Self::Follows, Self::Own)
    }
}

/// 種類を決めて読む。違う種類のものが返れば、保存の内容が壊れている。
macro_rules! find {
    ($($name:ident: $id:ident => $kind:ident,)+) => {$(
        pub(crate) fn $name<V: View>(view: &V, id: $id) -> Result<Option<$kind>, Stop<V::Error>> {
            match view.object(id.into())? {
                None => Ok(None),
                Some(Object::$kind(own)) if own.id == id => Ok(Some(own)),
                Some(_) => Err(Stop::Broken("違う対象が返った")),
            }
        }
    )+};
}

find! {
    actor: ActorId => Actor,
    project: ProjectId => Project,
}

/// 対象を、読む相手に送ってよいか（WMH-17）。読む操作は、送れないものを `withheld` とする。
///
/// Actorは名前の文章の値、実行はTaskの値で決まる。
pub fn readable<V: View>(
    view: &V,
    object: &Object,
    reader: &Reader,
) -> Result<bool, Stop<V::Error>> {
    let own = match object {
        Object::Actor(own) => match view.text_audience(own.now.name)? {
            TextAudience::Missing => return Err(Stop::Broken("名前の文章がない")),
            TextAudience::Follows => None,
            TextAudience::Own(own) => Some(own),
        },
        Object::Run(run) => match view.object(run.task.into())? {
            Some(Object::Task(task)) => Some(task.now.held.audience),
            _ => return Err(Stop::Broken("実行のTaskがない")),
        },
        _ => object.audience().cloned(),
    };
    Ok(own.is_none_or(|own| own.readable(reader)))
}

/// 変更を重ねた状態。元の状態は変えない。
///
/// 一つの操作の中で、前の段の変更を次の段が読むために使う。
///
/// [`Change::End`]、[`Change::Unlink`] は、残すだけで読み出しに反映しない。参照を外す変更を
/// 重ねても、[`View::derived`] は外す前の答えを返し、同じ行を二度終わらせても断らない。
pub(crate) struct Overlay<'a, V> {
    base: &'a V,
    objects: BTreeMap<Obj, Object>,
    texts: BTreeMap<TextId, NewText>,
    changes: Vec<Change>,
}

impl<'a, V: View> Overlay<'a, V> {
    pub fn new(base: &'a V) -> Self {
        Self {
            base,
            objects: BTreeMap::new(),
            texts: BTreeMap::new(),
            changes: Vec::new(),
        }
    }

    /// 変更を一つ重ねる。同じIDのものをもう一度作る、ない対象を置き換える、は受けない。
    pub fn push(&mut self, change: Change) -> Result<(), Stop<V::Error>> {
        match &change {
            Change::Text(text) => {
                if self.texts.insert(text.id, text.clone()).is_some() {
                    return Err(Stop::Broken("同じIDの文章がある"));
                }
            }
            Change::Make(object) => {
                if self.object(object.obj())?.is_some() {
                    return Err(Stop::Broken("同じIDの対象がある"));
                }
                self.objects.insert(object.obj(), object.clone());
            }
            Change::Put(row) => {
                let mut object = self.object(row.obj())?;
                if !object
                    .as_mut()
                    .is_some_and(|object| object.set(row.clone()))
                {
                    return Err(Stop::Broken("置き換える対象がない"));
                }
                self.objects
                    .extend(object.map(|object| (row.obj(), object)));
            }
            _ => {}
        }
        self.changes.push(change);
        Ok(())
    }

    /// 重ねる前の状態。
    pub fn base(&self) -> &'a V {
        self.base
    }

    /// 重ねた変更を、順に返す。
    pub fn into_changes(self) -> Vec<Change> {
        self.changes
    }
}

impl<V: View> View for Overlay<'_, V> {
    type Error = V::Error;

    fn is_empty(&self) -> Result<bool, V::Error> {
        Ok(self.objects.is_empty() && self.base.is_empty()?)
    }

    fn object(&self, obj: Obj) -> Result<Option<Object>, V::Error> {
        match self.objects.get(&obj) {
            Some(object) => Ok(Some(object.clone())),
            None => self.base.object(obj),
        }
    }

    fn admins(&self) -> Result<Vec<ActorId>, V::Error> {
        let mut admins = self.base.admins()?;
        admins.retain(|id| !self.objects.contains_key(&(*id).into()));
        admins.extend(self.objects.values().filter_map(|object| match object {
            Object::Actor(actor) if actor.now.admin => Some(actor.id),
            _ => None,
        }));
        Ok(admins)
    }

    fn same_text(&self, id: TextId, body: &str) -> Result<bool, V::Error> {
        match self.texts.get(&id) {
            Some(text) => Ok(text.body == body),
            None => self.base.same_text(id, body),
        }
    }

    fn text_audience(&self, id: TextId) -> Result<TextAudience, V::Error> {
        match self.texts.get(&id) {
            Some(text) => Ok(text.into()),
            None => self.base.text_audience(id),
        }
    }

    fn derived(&self, of: Obj) -> Result<Vec<Obj>, V::Error> {
        let added = self.changes.iter().filter_map(|change| match change {
            Change::Add(Fixed::Ref {
                from,
                role,
                to: Ref::Wmh(to, ..),
                ..
            }) if *to == of && matches!(role, Role::DerivedFrom | Role::MadeFrom) => Some(*from),
            _ => None,
        });
        let mut derived = self.base.derived(of)?;
        derived.extend(added);
        Ok(derived)
    }
}

#[cfg(test)]
mod tests;
