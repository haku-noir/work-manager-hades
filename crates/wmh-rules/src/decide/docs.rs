//! 文書を足す、直す（WMH-5、8、11、13、17、26、33）。

use alloc::collections::BTreeSet;

use super::{accept::expected, links::leads, parts::*, visibility::Basis, *};
use crate::{rights::may, view::doc};

/// 文書を足す。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DocAdd {
    pub title: String,
    pub summary: Option<String>,
    pub body: String,
    /// 省くと、検討中。後の文書を示せないので、置き換え済みにはできない。
    pub state: Option<DocState>,
    pub projects: Vec<ProjectId>,
    pub ai: Option<Ai>,
    pub external: Option<External>,
    pub derived_from: Vec<Origin>,
}

/// 省いた項目は変えない。`expect` は、読んだときの更新番号で、必ず要る。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocRevise {
    pub doc: DocId,
    pub expect: Option<Rev>,
    pub title: Option<String>,
    /// 前と違えば、新しい版になる。
    pub body: Option<String>,
    /// 空なら、要点を消す。
    pub summary: Option<String>,
    /// 結ぶProjectのすべて。挙げなかったものは外す。
    pub projects: Option<Vec<ProjectId>>,
    pub state: Option<DocState>,
    /// 後の文書。渡せば、状態を省いても、置き換え済みにする。
    pub replaced_by: Option<DocId>,
    /// 新しい版の注記。版が増えなければ、履歴の理由にする。
    pub note: Option<String>,
    pub derived_from: Vec<Origin>,
}

impl DocAdd {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        filled(Some(&self.title), Input::Title)?;
        filled(Some(&self.body), Input::Body)?;
        match self.state {
            Some(DocState::Replaced) => Err(Reason::Unfit(Input::State).stop()),
            _ => Ok(()),
        }
    }
}

impl DocRevise {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        expected(self.expect)?;
        filled(self.title.as_ref(), Input::Title)?;
        filled(self.body.as_ref(), Input::Body)?;
        let stays = self.state.is_some_and(|to| to != DocState::Replaced);
        match stays && self.replaced_by.is_some() {
            true => Err(Reason::Unfit(Input::ReplacedBy).stop()),
            false => Ok(()),
        }
    }
}

impl<V: View> Desk<'_, V> {
    pub(super) fn add_doc(&mut self, add: &DocAdd) -> Done<V> {
        let projects: BTreeSet<ProjectId> = add.projects.iter().copied().collect();
        let ties: Vec<Obj> = projects.iter().map(|id| (*id).into()).collect();
        let sources = self.sources(
            Kind::Doc,
            Basis {
                derived_from: &add.derived_from,
                ties: &ties,
                ..Basis::default()
            },
        )?;
        self.needs_judgement()?;

        let id = DocId(self.ids.next());
        let obj = Obj::from(id);
        self.open(obj)?;
        let audience = self.made_value(obj, (add.ai.clone(), add.external), &sources)?;
        self.derive(obj, &add.derived_from)?;
        let title = self.write(obj, Field::Title, &add.title, None)?;
        let summary = add.summary.as_deref().unwrap_or("");
        let summary = self.rewrite(obj, Field::Summary, None, summary)?;
        let body = self.write(obj, Field::Body, &add.body, None)?;
        let mut version = Version::default();
        let (first, _) = next_version(&mut version, obj)?;
        let made = self.act;
        self.make(Object::Doc(Doc {
            id,
            made,
            now: DocNow {
                held: Held {
                    requester: Some(self.by.id),
                    owner: self.by.id,
                    rev: Rev(1),
                    audience,
                },
                title,
                summary,
                state: add.state.unwrap_or(DocState::Draft),
                version,
                replaced_by: None,
            },
        }))?;
        self.fix_doc(id, first, body, None)?;
        for project in projects {
            self.now
                .push(Change::Link(Edge::Project { project, obj }))?;
        }
        Ok(([obj].into(), Decision::Register))
    }

    pub(super) fn revise_doc(&mut self, revise: &DocRevise) -> Done<V> {
        let Object::Doc(old) = self.target(Node::Doc(revise.doc))? else {
            return Err(Stop::Broken("違う対象が返った"));
        };
        let (id, obj) = (old.id, Obj::from(old.id));
        if let Some(next) = revise.replaced_by {
            self.seen(next.into(), || [(next.into(), None)].into())?;
        }
        let projects = Turned::new(self.now.projects(obj)?, revise.projects.as_ref());
        for project in revise.projects.iter().flatten().chain(&projects.removed) {
            self.seen((*project).into(), || [((*project).into(), None)].into())?;
        }
        let ties: Vec<Obj> = projects.added.iter().map(|id| (*id).into()).collect();
        let sources = self.sources(
            Kind::Doc,
            Basis {
                derived_from: &revise.derived_from,
                ties: &ties,
                ..Basis::default()
            },
        )?;
        self.needs_judgement()?;
        if !may(&self.now, self.judge.id, Right::Manage, Node::Doc(id))? {
            return Err(self.lacks(Node::Doc(id), &[Right::Manage]));
        }
        self.expect(revise.expect, Object::Doc(old.clone()).item(false))?;
        let (state, replaced_by) = self.succeeded(&old, revise)?;
        let body = match &revise.body {
            Some(text) if !self.has_body(&old, text)? => Some(text),
            _ => None,
        };

        self.open(obj)?;
        let (mut own, mut events) = (old.clone(), Vec::new());
        if let Some(title) = &revise.title {
            let title = self.rewrite(obj, Field::Title, Some(old.now.title), title)?;
            own.now.title = title.unwrap_or(old.now.title);
        }
        if let Some(summary) = &revise.summary {
            own.now.summary = self.rewrite(obj, Field::Summary, old.now.summary, summary)?;
        }
        let texts = |now: &DocNow| {
            [
                (Field::Title, Some(now.title)),
                (Field::Summary, now.summary),
            ]
        };
        edited(obj, texts(&old.now), texts(&own.now), &mut events);
        let reason = match body {
            Some(text) => {
                let (version, event) = next_version(&mut own.now.version, obj)?;
                let text = self.write(obj, Field::Body, text, None)?;
                let note = self.write_apart(obj, Field::Note, revise.note.as_ref())?;
                self.fix_doc(id, version, text, note)?;
                events.push(event);
                self.warn_citing(id)?;
                None
            }
            None => self.write_reason(obj, revise.note.as_ref())?,
        };
        events.extend(turn_doc(&mut own, state, replaced_by));
        for (project, added) in projects.all() {
            let edge = Edge::Project { project, obj };
            events.push(self.retie(obj, edge, project.into(), added)?);
        }
        events.extend(self.derive(obj, &revise.derived_from)?);
        if !events.is_empty() {
            self.put(Object::Doc(own.clone()))?;
        }
        self.tell_at(own.now.version.now, events, reason)?;
        self.revalue(obj, old.now.held.audience, &sources)?;
        Ok(([obj].into(), Decision::Edit))
    }

    // ---- 部品 ----

    /// 直した後の状態と、後の文書。後の文書をたどって、元の文書に戻るなら断る（WMH-5）。
    fn succeeded(
        &self,
        old: &Doc,
        revise: &DocRevise,
    ) -> Result<(DocState, Option<DocId>), Stop<V::Error>> {
        let given = revise.replaced_by;
        let kept = revise.state.unwrap_or(old.now.state);
        let to = given.map_or(kept, |_| DocState::Replaced);
        if to != DocState::Replaced {
            return Ok((to, None));
        }
        let next = given.or(old.now.replaced_by);
        let next = next.ok_or_else(|| Reason::Missing(Input::ReplacedBy).stop())?;
        let after = |id| match doc(&self.now, id)? {
            Some(own) => Ok(Vec::from_iter(own.now.replaced_by)),
            None => Err(Stop::Broken("後の文書がない")),
        };
        match leads(next, old.id, after)? {
            true => Err(Reason::Cycle.about([(next.into(), None)].into())),
            false => Ok((to, Some(next))),
        }
    }

    /// 前の版を挙げている、まだ生きている相手を知らせる。
    fn warn_citing(&mut self, id: DocId) -> Result<(), Stop<V::Error>> {
        let users: BTreeSet<_> = self.now.citing(id)?.into_iter().collect();
        self.warnings.extend(users.into_iter().map(|used| Warning {
            code: WarningCode::UsedBy,
            obj: Some(used),
        }));
        Ok(())
    }

    /// 今の版の本文と同じか。
    fn has_body(&self, own: &Doc, text: &str) -> Result<bool, Stop<V::Error>> {
        let body = match own.now.version.now {
            Some(version) => self.now.doc_body(own.id, version)?,
            None => None,
        };
        let body = body.ok_or(Stop::Broken("文書の版がない"))?;
        Ok(self.now.same_text(body, text)?)
    }

    /// 本文を、その版として決める。
    fn fix_doc(
        &mut self,
        doc: DocId,
        version: Ver,
        body: TextId,
        note: Option<TextId>,
    ) -> Result<(), Stop<V::Error>> {
        let act = self.act;
        self.now.push(Change::Add(Fixed::DocVersion {
            doc,
            version,
            body,
            note,
            act,
        }))
    }
}

/// 状態と後の文書を移す。置き換えられたことと、後の文書が変わったことは、分けて残す。
fn turn_doc(own: &mut Doc, to: DocState, next: Option<DocId>) -> Vec<Event> {
    let obj = Obj::from(own.id);
    let from = core::mem::replace(&mut own.now.state, to);
    let before = core::mem::replace(&mut own.now.replaced_by, next);
    let mut events = Vec::new();
    if from != to {
        let kind = match to {
            DocState::Replaced => EventKind::Replaced,
            _ => EventKind::State,
        };
        let [from, to] = [from, to].map(|own| Some(Value::State(State::Doc(own))));
        events.push(Event {
            from,
            to,
            ..Event::new(kind, obj)
        });
    }
    if before != next {
        let [from, to] = [before, next].map(|own| own.map(|id| Value::Obj(id.into())));
        events.push(Event {
            from,
            to,
            ..Event::new(EventKind::Replaced, obj)
        });
    }
    events
}
