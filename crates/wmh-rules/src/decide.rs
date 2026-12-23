//! 操作の判断。今の状態と操作を受け取り、変更の一覧か、断る理由を返す。
//!
//! どの操作も、形、誰か、会話の値、あるか、送れるか、人だけか、権利、更新番号、状態の順に
//! 確かめる。送れない対象の状態や、権利のない相手への細かい理由を、先に返さないため。

use alloc::{string::String, vec::Vec};

use crate::{
    audience::*,
    caller::{Given, caller},
    change::*,
    ids::*,
    refs::*,
    reject::{Input, Reason, Stop},
    rows::*,
    view::{Overlay, View, actor, project, readable},
};

mod actors;
mod grants;
mod init;
mod projects;
mod special;

pub use grants::{GrantGive, GrantRevoke, GrantTakeOver, Power};
pub use init::{Init, init};
pub use special::{Special, authorize};

/// 新しいID。使ったことのないものを返す。
pub trait Ids {
    fn next(&mut self) -> Ulid;
}

/// どの操作にも共通の指定。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub given: Given,
    /// 代わりに記録するときの、判断した人。
    pub decided_by: Option<ActorId>,
    pub channel: Channel,
    /// 発端。
    pub source: Option<Ref>,
    pub at: Time,
    pub op: OpId,
    pub conversation: Conversation,
}

/// 変更の操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    ActorAdd(ActorAdd),
    ActorEdit(ActorEdit),
    ProjectAdd(ProjectAdd),
    ProjectEdit(ProjectEdit),
    GrantGive(GrantGive),
    GrantRevoke(GrantRevoke),
    GrantTakeOver(GrantTakeOver),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActorAdd {
    pub name: String,
    pub kind: ActorKind,
    pub admin: bool,
}

/// 省いた項目は変えない。`expect` は、読んだときの更新番号。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActorEdit {
    pub actor: ActorId,
    pub expect: Option<Rev>,
    pub name: Option<String>,
    pub admin: Option<bool>,
    pub state: Option<Life>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectAdd {
    pub title: String,
    pub summary: Option<String>,
    pub parent: Option<ProjectId>,
    pub ai: Option<Ai>,
    pub external: Option<External>,
    pub derived_from: Vec<Origin>,
}

/// 省いた項目は変えない。`expect` は、読んだときの更新番号。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectEdit {
    pub project: ProjectId,
    pub expect: Option<Rev>,
    pub title: Option<String>,
    /// 空なら、要点を消す。
    pub summary: Option<String>,
    /// `Some(None)` は、親から外す。
    pub parent: Option<Option<ProjectId>>,
    pub state: Option<Life>,
}

/// 内容の元。ほかの製品のものには、その値が要る。Actorと実行は挙げられない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    pub to: Ref,
    pub audience: Option<Audience>,
}

/// 操作を判断する。`Err` のときは、何も変えない。
pub fn decide<V: View>(
    view: &V,
    ids: &mut dyn Ids,
    request: &Request,
    op: &Op,
) -> Result<Outcome, Stop<V::Error>> {
    match op {
        Op::ActorAdd(add) => filled(Some(&add.name), Input::Name)?,
        Op::ActorEdit(edit) => filled(edit.name.as_ref(), Input::Name)?,
        Op::ProjectAdd(add) => {
            filled(Some(&add.title), Input::Title)?;
            add.derived_from.iter().try_for_each(traceable)?;
        }
        Op::ProjectEdit(edit) => filled(edit.title.as_ref(), Input::Title)?,
        Op::GrantGive(give) => give.check()?,
        Op::GrantRevoke(_) | Op::GrantTakeOver(_) => {}
    }
    let caller = caller(view, &request.given)?;
    let by = caller
        .actor
        .ok_or_else(|| Reason::Missing(Input::As).stop())?;
    let judge = judge(view, &by, &caller.reader, request)?;
    if by.kind == ActorKind::Agent && request.conversation == Conversation::Unreadable {
        return Err(Reason::ConversationUnreadable.stop());
    }
    let act = Act {
        by: by.id,
        decided_by: judge.id,
        channel: request.channel,
        source: None,
        at: request.at,
        op: request.op,
    };
    let mut desk = Desk {
        now: Overlay::new(view),
        ids,
        request,
        reader: caller.reader,
        by,
        judge,
        act,
        touched: Vec::new(),
        grant: None,
        warnings: Vec::new(),
    };
    let (obj, decision) = match op {
        Op::ActorAdd(add) => desk.add_actor(add)?,
        Op::ActorEdit(edit) => desk.edit_actor(edit)?,
        Op::ProjectAdd(add) => desk.add_project(add)?,
        Op::ProjectEdit(edit) => desk.edit_project(edit)?,
        Op::GrantGive(give) => desk.give(give)?,
        Op::GrantRevoke(revoke) => desk.revoke(revoke)?,
        Op::GrantTakeOver(take) => desk.take_over(take)?,
    };
    desk.finish(obj, decision)
}

fn filled<E>(text: Option<&String>, input: Input) -> Result<(), Stop<E>> {
    match text.is_some_and(|text| text.trim().is_empty()) {
        true => Err(Reason::Missing(input).stop()),
        false => Ok(()),
    }
}

/// 公開範囲をたどれる元か（WMH-26、32）。形の分からない `wmh:` の参照を外のものとして通すと、
/// 元の対象の値を確かめられない。
fn traceable<E>(origin: &Origin) -> Result<(), Stop<E>> {
    match &origin.to {
        Ref::Wmh(obj, version, _) if matches!(obj.kind, Kind::Actor | Kind::Run) => {
            Err(Reason::OriginNotAllowed.about([(*obj, *version)].into()))
        }
        Ref::Wmh(..) => Ok(()),
        Ref::Unknown(text) if text.starts_with("wmh:") => Err(Reason::MalformedOrigin.stop()),
        _ if origin.audience.is_none() => Err(Reason::Missing(Input::DerivedFrom).stop()),
        _ => Ok(()),
    }
}

/// 判断した人。代理で記録できるのは、エージェントが、活動中の人の判断を、発端を付けて
/// 記録するときだけ（WMH-25）。
fn judge<V: View>(
    view: &V,
    by: &Actor,
    reader: &Reader,
    request: &Request,
) -> Result<Actor, Stop<V::Error>> {
    let Some(id) = request.decided_by.filter(|id| *id != by.id) else {
        return Ok(by.clone());
    };
    if by.kind != ActorKind::Agent {
        return Err(Reason::ProxyNotAllowed.stop());
    }
    if request.source.is_none() {
        return Err(Reason::Missing(Input::Source).stop());
    }
    let judge =
        actor(view, id)?.ok_or_else(|| Reason::NotFound.about([(id.into(), None)].into()))?;
    if !readable(view, &Object::Actor(judge.clone()), reader)? {
        return Err(Reason::Withheld.about([(id.into(), None)].into()));
    }
    match (judge.kind, judge.now.state) {
        (ActorKind::Person, Life::Active) => Ok(judge),
        (ActorKind::Person, Life::Retired) => {
            Err(Reason::Retired.about([(id.into(), None)].into()))
        }
        _ => Err(Reason::ProxyNotAllowed.stop()),
    }
}

/// 一つの操作を判断する間の、途中の状態。
struct Desk<'a, V> {
    now: Overlay<'a, V>,
    ids: &'a mut dyn Ids,
    request: &'a Request,
    reader: Reader,
    by: Actor,
    judge: Actor,
    act: Act,
    /// 変わった対象。
    touched: Vec<Obj>,
    /// 任せた権利か許可のID。
    grant: Option<Ulid>,
    warnings: Vec<Warning>,
}

impl<V: View> Desk<'_, V> {
    // ---- 確かめる ----

    /// 人が本人として行う操作か。
    fn needs_person(&self) -> Result<(), Stop<V::Error>> {
        match self.by.kind == ActorKind::Person && self.act.by == self.act.decided_by {
            true => Ok(()),
            false => Err(Reason::NeedsPerson.stop()),
        }
    }

    /// 判断した人が、管理者か（WMH-8、23）。
    fn needs_admin(&self) -> Result<(), Stop<V::Error>> {
        match self.judge.kind {
            ActorKind::Automation => Err(Reason::AutomationCannotDecide.stop()),
            ActorKind::Person if self.judge.now.admin => Ok(()),
            _ => Err(Reason::NotAdmin.stop()),
        }
    }

    /// 読んだ後に変わっていないか（WMH-11）。
    fn expect(&self, expect: Option<Rev>, item: Item) -> Result<(), Stop<V::Error>> {
        match expect {
            Some(rev) if rev != item.rev => {
                let refs = [(item.obj, item.version)];
                Err(Reason::Changed { now: item.rev }.about(refs.into()))
            }
            _ => Ok(()),
        }
    }

    /// 操作の相手か、添えて渡されたProject。ないか、読む相手に送れなければ断る（WMH-17）。
    fn project(&self, id: ProjectId, refs: &[ProjectId]) -> Result<Project, Stop<V::Error>> {
        let refs = || refs.iter().map(|id| ((*id).into(), None)).collect();
        let found = project(&self.now, id)?.ok_or_else(|| Reason::NotFound.about(refs()))?;
        match found.now.audience.readable(&self.reader) {
            true => Ok(found),
            false => Err(Reason::Withheld.about(refs())),
        }
    }

    // ---- 変える ----

    /// 対象の値とは別に、文章だけに付ける値。エージェントが書いたものだけに付ける（WMH-33）。
    fn own_audience(&self) -> Result<Option<Audience>, Stop<V::Error>> {
        match self.by.kind {
            ActorKind::Agent => self.written(&Audience::unspecified(), []).map(Some),
            _ => Ok(None),
        }
    }

    /// 発端を、操作の相手に結ぶ。
    fn open(&mut self, obj: Obj) -> Result<(), Stop<V::Error>> {
        if let Some(source) = &self.request.source {
            self.act.source = Some(self.refer(obj, Role::Source, source)?);
        }
        Ok(())
    }

    fn write(
        &mut self,
        of: Obj,
        field: Field,
        body: &str,
        audience: Option<Audience>,
    ) -> Result<TextId, Stop<V::Error>> {
        let (id, body) = (TextId(self.ids.next()), body.into());
        self.now.push(Change::Text(NewText {
            id,
            of,
            field,
            body,
            audience,
        }))?;
        Ok(id)
    }

    fn refer(&mut self, from: Obj, role: Role, to: &Ref) -> Result<RefId, Stop<V::Error>> {
        let id = RefId(self.ids.next());
        let mut texts = Vec::new();
        let to = to.clone().map(|body| {
            let id = TextId(self.ids.next());
            texts.push((id, body));
            id
        });
        let (of, field, audience) = (from, Field::Reference, self.own_audience()?);
        for (id, body) in texts {
            let audience = audience.clone();
            self.now.push(Change::Text(NewText {
                id,
                of,
                field,
                body,
                audience,
            }))?;
        }
        self.now
            .push(Change::Add(Fixed::Ref { id, from, role, to }))?;
        Ok(id)
    }

    fn event(&mut self, event: Event) -> Result<(), Stop<V::Error>> {
        self.now.push(Change::Event(event))
    }

    fn make(&mut self, object: Object) -> Result<(), Stop<V::Error>> {
        let item = object.item(true);
        self.touched.push(item.obj);
        self.now.push(Change::Make(object))?;
        self.event(Event {
            to: Some(Value::State(item.state)),
            version: item.version,
            ..Event::new(EventKind::Created, item.obj)
        })
    }

    /// 今の状態を置き換える。更新番号は、一つの操作で1だけ増える。
    fn put(&mut self, mut object: Object) -> Result<(), Stop<V::Error>> {
        let obj = object.obj();
        if !self.touched.contains(&obj) {
            self.touched.push(obj);
            let rev = object.rev_mut();
            rev.0 = rev
                .0
                .checked_add(1)
                .ok_or(Stop::Broken("更新番号が尽きた"))?;
        }
        self.now.push(Change::Put(object.row()))
    }

    /// 子が増えたか減った親の、更新番号を増やす。
    fn bump(&mut self, obj: Obj) -> Result<(), Stop<V::Error>> {
        match self.now.object(obj)? {
            Some(object) => self.put(object),
            None => Ok(()),
        }
    }

    /// 書いた文章の値。エージェントが書いたものには、会話の値も合わせる（WMH-33）。
    fn written<'s>(
        &self,
        own: &Audience,
        sources: impl IntoIterator<Item = &'s Audience>,
    ) -> Result<Audience, Stop<V::Error>> {
        let conversation = match self.by.kind {
            ActorKind::Agent => &self.request.conversation,
            _ => &Conversation::NotGiven,
        };
        written(own, sources, conversation).ok_or_else(|| Reason::ConversationUnreadable.stop())
    }

    /// 書いた文章に合わせて、対象を厳しくする。元にした記録にも伝える（WMH-32）。
    fn tighten(
        &mut self,
        obj: Obj,
        before: &Audience,
        after: Audience,
    ) -> Result<(), Stop<V::Error>> {
        if after == *before {
            return Ok(());
        }
        self.warn(WarningCode::StricterApplied, obj);
        let now = &self.now;
        let changed = spread(
            &obj,
            before,
            &after,
            |of| Ok(now.derived(*of)?),
            |of| {
                let object = now.object(*of)?;
                let own = object.as_ref().and_then(Object::audience).cloned();
                // 値を持たないものは、何も変わらない値として扱う
                Ok::<_, Stop<V::Error>>(own.unwrap_or_else(Audience::closed))
            },
        )?;
        for (obj, after) in core::iter::once((obj, after)).chain(changed) {
            let Some(mut object) = self.now.object(obj)? else {
                continue;
            };
            let Some(own) = object.audience_mut() else {
                continue;
            };
            let before = core::mem::replace(own, after.clone());
            let version = object.item(false).version;
            self.put(object)?;
            self.event(Event {
                version,
                from: Some(Value::Audience(before)),
                to: Some(Value::Audience(after)),
                ..Event::new(EventKind::Visibility, obj)
            })?;
        }
        Ok(())
    }

    fn warn(&mut self, code: WarningCode, obj: Obj) {
        self.warnings.push(Warning {
            code,
            obj: Some((obj, None)),
        });
    }

    /// 結果にする。代理なら、確かめを待つ記録を足す（WMH-25）。何も変わらなければ、変更を残さない。
    fn finish(mut self, obj: Obj, decision: Decision) -> Result<Outcome, Stop<V::Error>> {
        if self.touched.is_empty() {
            self.act.source = None;
            let object = self
                .now
                .object(obj)?
                .ok_or(Stop::Broken("操作の相手がない"))?;

            let items = [object.item(false)].into();
            let (act, warnings) = (self.act, self.warnings);
            return Ok(Outcome {
                act,
                changes: Vec::new(),
                items,
                grant: None,
                warnings,
            });
        }
        // 前から読めなかった対象が変わったことは、返事に示さない（WMH-17）
        let mut items = Vec::new();
        for obj in &self.touched {
            let old = self.now.base().object(*obj)?;
            let shown = match &old {
                Some(old) => readable(self.now.base(), old, &self.reader)?,
                None => true,
            };
            let new = self
                .now
                .object(*obj)?
                .ok_or(Stop::Broken("変えた対象がない"))?;
            items.extend(shown.then(|| new.item(old.is_none())));
        }
        if self.act.by != self.act.decided_by {
            let version = self
                .now
                .object(obj)?
                .and_then(|own| own.item(false).version);
            self.now.push(Change::Add(Fixed::Proxy(Proxy {
                id: ProxyId(self.ids.next()),
                decision,
                obj,
                version,
                record: self.grant,
                own_result: false,
                act: self.act,
            })))?;
        }
        Ok(Outcome {
            act: self.act,
            changes: self.now.into_changes(),
            items,
            grant: self.grant,
            warnings: self.warnings,
        })
    }
}
