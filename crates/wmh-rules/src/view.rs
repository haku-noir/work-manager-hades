//! 今の状態の読み出し。

use alloc::{collections::BTreeMap, string::String, vec::Vec};

use crate::{change::Change, ids::*, refs::Obj, rows::*};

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
}

/// 変更を重ねた状態。元の状態は変えない。
///
/// 一つの操作の中で、前の段の変更を次の段が読むために使う。
#[cfg_attr(not(test), expect(dead_code, reason = "使う操作がまだない"))]
pub(crate) struct Overlay<'a, V> {
    base: &'a V,
    objects: BTreeMap<Obj, Object>,
    texts: BTreeMap<TextId, String>,
    changes: Vec<Change>,
}

#[cfg_attr(not(test), expect(dead_code, reason = "使う操作がまだない"))]
impl<'a, V: View> Overlay<'a, V> {
    pub fn new(base: &'a V) -> Self {
        Self {
            base,
            objects: BTreeMap::new(),
            texts: BTreeMap::new(),
            changes: Vec::new(),
        }
    }

    /// 変更を一つ重ねる。
    ///
    /// # Panics
    ///
    /// ある対象をもう一度作るか、ない対象を置き換えようとしたとき。規則の誤りなので、続けない。
    pub fn push(&mut self, change: Change) -> Result<(), V::Error> {
        match &change {
            Change::Text(text) => {
                let old = self.texts.insert(text.id, text.body.clone());
                assert!(old.is_none(), "同じIDの文章がある: {:?}", text.id);
            }
            Change::Make(object) => {
                let obj = object.obj();
                assert!(self.object(obj)?.is_none(), "もうある対象を作った: {obj}");
                self.objects.insert(obj, object.clone());
            }
            Change::Put(row) => {
                let obj = row.obj();
                let mut object = self.object(obj)?;
                let set = object
                    .as_mut()
                    .is_some_and(|object| object.set(row.clone()));
                assert!(set, "ない対象を置き換えた: {obj}");
                self.objects.extend(object.map(|object| (obj, object)));
            }
            Change::Add(_)
            | Change::End(_)
            | Change::Link(_)
            | Change::Unlink(_)
            | Change::Event(_) => {}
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
}

#[cfg(test)]
mod tests;
