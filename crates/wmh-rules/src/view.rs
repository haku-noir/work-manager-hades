//! 今の状態の読み出し。

use alloc::{collections::BTreeMap, string::String, vec::Vec};

use crate::{change::Change, ids::*, refs::*, reject::Stop, rows::*};

/// 今の状態。保存の側がDBの上に作る。
///
/// 一つの操作の間は、同じ時点の状態を返す。
pub trait View {
    /// 読み出しの失敗。
    type Error;

    fn object(&self, obj: Obj) -> Result<Option<Object>, Self::Error>;

    /// 管理者の印があるActor。活動を終えた人が混ざっていてもよい。
    fn admins(&self) -> Result<Vec<ActorId>, Self::Error>;

    /// 文章が `body` と同じか。その文章がなければ `false`。
    fn same_text(&self, id: TextId, body: &str) -> Result<bool, Self::Error>;

    /// `of` を直接、内容の元にした対象。版は問わず、外した参照は除く。
    ///
    /// - `of` を `derived_from` か `made_from` で挙げたもの
    /// - `of` がTaskなら、その報告
    /// - `of` が報告なら、一緒に登録した成果物（その実行が作った版のあるもの）
    fn derived(&self, of: Obj) -> Result<Vec<Obj>, Self::Error>;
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

/// 変更を重ねた状態。元の状態は変えない。
///
/// 一つの操作の中で、前の段の変更を次の段が読むために使う。
pub(crate) struct Overlay<'a, V> {
    base: &'a V,
    objects: BTreeMap<Obj, Object>,
    texts: BTreeMap<TextId, String>,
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
                if self.texts.insert(text.id, text.body.clone()).is_some() {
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

    /// 重ねた変更を、順に返す。
    pub fn into_changes(self) -> Vec<Change> {
        self.changes
    }
}

impl<V: View> View for Overlay<'_, V> {
    type Error = V::Error;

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
            Some(text) => Ok(text == body),
            None => self.base.same_text(id, body),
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
