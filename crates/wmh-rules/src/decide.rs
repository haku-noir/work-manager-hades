//! 操作の判断。今の状態と操作を受け取り、変更の一覧か、断る理由を返す。
//!
//! どの操作も、形、誰か、会話の値、あるか、送れるか、人だけか、権利、更新番号、状態の順に
//! 確かめる。送れない対象の状態や、権利のない相手への細かい理由を、先に返さないため。内容の元の形だけは、
//! 元を読む所でまとめて確かめる。

use alloc::{string::String, vec::Vec};

use crate::{
    audience::*,
    caller::{Given, caller},
    change::*,
    ids::*,
    refs::*,
    reject::{Input, Needed, Reason, Stop},
    rights::owner,
    rows::*,
    view::{Overlay, Source, View, actor, find, project, readable},
};

mod accept;
mod achieve;
mod actors;
mod artifacts;
mod cancel;
mod conclude;
mod docs;
mod goals;
mod grants;
mod init;
pub(crate) mod links;
mod parts;
mod projects;
mod questions;
mod relate;
mod review;
mod runs;
mod special;
mod tasks;
mod turns;
mod visibility;

pub use accept::{TaskAccept, TaskCorrect, TaskReturn};
pub use achieve::{
    CriterionStanding, GoalAchieve, GoalAssess, GoalTurn, Recheck, criteria_standing,
};
pub use artifacts::{
    ArtifactAdd, ArtifactContent, ArtifactIntegrated, ArtifactVersionAdd, ReportedArtifact,
};
pub use cancel::{TaskCancel, TaskReopen};
pub use conclude::{ConcludeItem, ConclusionInput, QuestionConclude, QuestionDefer};
pub use docs::{DocAdd, DocRevise};
pub use goals::{CriterionInput, GoalAdd, GoalEdit, GoalFields, GoalRequire, GoalStep};
pub use grants::{GrantGive, GrantRevoke, GrantTakeOver, Power};
pub use init::{Init, init};
pub use links::{
    DependKind, Review, ShownStanding, Standing, TaskDepend, TaskWait, WaitKind, WaitStep, Waiting,
    shown_standing, standing,
};
pub use questions::{
    OptionInput, QuestionAnswer, QuestionAsk, QuestionDraft, QuestionEdit, QuestionTurn,
};
pub use relate::{LinkRole, LinkStep};
pub use review::{ProxyReview, ReviewAction, ReviewItem, Unreviewed, remedy, unreviewed};
pub use runs::{CheckInput, Ending, Reported, RunReport, RunSettle, Settled};
pub use special::{Special, authorize};
pub use tasks::{TaskAdd, TaskCheck, TaskEdit, TaskFields, TaskNote, TaskStep, check_task};
pub use turns::{Turn, turn_of};
pub use visibility::Visibility;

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
    Visibility(Visibility),
    TaskAdd(TaskAdd),
    TaskEdit(TaskEdit),
    TaskReady(TaskStep),
    TaskTake(TaskStep),
    TaskDepend(TaskDepend),
    TaskWait(TaskWait),
    TaskCancel(TaskCancel),
    TaskReopen(TaskReopen),
    RunStart(TaskStep),
    RunReport(RunReport),
    RunSettle(RunSettle),
    TaskAccept(TaskAccept),
    TaskReturn(TaskReturn),
    TaskCorrect(TaskCorrect),
    GoalAdd(GoalAdd),
    GoalEdit(GoalEdit),
    GoalStart(GoalStep),
    GoalRequire(GoalRequire),
    GoalAssess(GoalAssess),
    GoalAchieve(GoalAchieve),
    GoalAbandon(GoalTurn),
    GoalReopen(GoalTurn),
    QuestionAsk(QuestionAsk),
    QuestionEdit(QuestionEdit),
    QuestionAnswer(QuestionAnswer),
    QuestionConclude(QuestionConclude),
    QuestionDefer(QuestionDefer),
    QuestionWithdraw(QuestionTurn),
    QuestionReopen(QuestionTurn),
    ArtifactAdd(ArtifactAdd),
    ArtifactVersion(ArtifactVersionAdd),
    ArtifactIntegrated(ArtifactIntegrated),
    DocAdd(DocAdd),
    DocRevise(DocRevise),
    LinkAdd(LinkStep),
    LinkRemove(LinkStep),
    Review(ProxyReview),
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
    // 操作する人の渡し方で断るときは、対象のせいではないので、示さない
    let on = |stop| match (stop, op.target()) {
        (Stop::Reject(own), Some(on)) => Stop::Reject(own.on(on)),
        (stop, _) => stop,
    };
    op.check().map_err(on)?;
    at_desk(view, ids, request, |desk| desk.work(op).map_err(on))
}

impl Op {
    /// 対象を見る前に分かる、項目の誤りを断る。
    fn check<E>(&self) -> Result<(), Stop<E>> {
        match self {
            Self::ActorAdd(add) => filled(Some(&add.name), Input::Name)?,
            Self::ActorEdit(edit) => filled(edit.name.as_ref(), Input::Name)?,
            Self::ProjectAdd(add) => filled(Some(&add.title), Input::Title)?,
            Self::ProjectEdit(edit) => filled(edit.title.as_ref(), Input::Title)?,
            Self::GrantGive(give) => give.check()?,
            Self::GrantRevoke(_) | Self::GrantTakeOver(_) => {}
            Self::Visibility(change) => change.check()?,
            Self::TaskAdd(add) => {
                filled(Some(&add.title), Input::Title)?;
                add.fields.check()?;
            }
            Self::TaskEdit(edit) => {
                filled(edit.title.as_ref(), Input::Title)?;
                edit.check()?;
            }
            Self::TaskReady(_) | Self::TaskTake(_) | Self::TaskDepend(_) | Self::RunStart(_) => {}
            Self::TaskWait(wait) => wait.check()?,
            Self::TaskCancel(cancel) => filled(Some(&cancel.reason), Input::Reason)?,
            Self::TaskReopen(reopen) => filled(Some(&reopen.reason), Input::Reason)?,
            Self::RunReport(report) => report.check()?,
            Self::RunSettle(settle) => filled(Some(&settle.reason), Input::Reason)?,
            Self::TaskAccept(accept) => accept.check()?,
            Self::TaskReturn(back) => back.check()?,
            Self::TaskCorrect(correct) => filled(Some(&correct.reason), Input::Reason)?,
            Self::GoalAdd(add) => {
                filled(Some(&add.title), Input::Title)?;
                add.fields.check()?;
            }
            Self::GoalEdit(edit) => {
                filled(edit.title.as_ref(), Input::Title)?;
                edit.fields.check()?;
            }
            Self::GoalStart(_) | Self::GoalRequire(_) => {}
            Self::GoalAssess(assess) => citable(&assess.evidence, Input::Evidence)?,
            Self::GoalAchieve(achieve) => achieve.check()?,
            Self::QuestionAsk(ask) => ask.check()?,
            Self::QuestionEdit(edit) => edit.check()?,
            Self::QuestionAnswer(answer) => answer.check()?,
            Self::QuestionConclude(conclude) => conclude.check()?,
            Self::ArtifactAdd(add) => add.check()?,
            Self::ArtifactVersion(add) => add.check()?,
            Self::ArtifactIntegrated(step) => step.check()?,
            Self::DocAdd(add) => add.check()?,
            Self::DocRevise(revise) => revise.check()?,
            Self::LinkAdd(step) | Self::LinkRemove(step) => step.check()?,
            Self::Review(review) => review.check()?,
            Self::QuestionDefer(defer) => filled(Some(&defer.condition), Input::Condition)?,
            Self::QuestionWithdraw(turn) | Self::QuestionReopen(turn) => {
                filled(Some(&turn.reason), Input::Reason)?;
            }
            Self::GoalAbandon(turn) | Self::GoalReopen(turn) => {
                filled(Some(&turn.reason), Input::Reason)?;
            }
        }
        Ok(())
    }

    /// 渡された対象が一つに決まる操作の、その対象。
    fn target(&self) -> Option<Obj> {
        Some(match self {
            Self::ActorEdit(own) => own.actor.into(),
            Self::ProjectEdit(own) => own.project.into(),
            Self::GrantGive(own) => own.on.into(),
            Self::GrantTakeOver(own) => own.on.into(),
            Self::Visibility(own) => match own.targets[..] {
                [(obj, _)] => obj,
                _ => return None,
            },
            Self::TaskEdit(own) => own.task.into(),
            Self::TaskReady(own) | Self::TaskTake(own) | Self::RunStart(own) => own.task.into(),
            Self::TaskDepend(own) => own.task.into(),
            Self::TaskWait(own) => own.task.into(),
            Self::TaskCancel(own) => own.task.into(),
            Self::TaskReopen(own) => own.task.into(),
            Self::RunReport(own) => match own.on {
                Reported::Run(id) => id.into(),
                Reported::Task(id, _) => id.into(),
            },
            Self::RunSettle(own) => own.run.into(),
            Self::TaskAccept(own) => own.task.into(),
            Self::TaskReturn(own) => own.task.into(),
            Self::TaskCorrect(own) => own.task.into(),
            Self::GoalEdit(own) => own.goal.into(),
            Self::GoalStart(own) => own.goal.into(),
            Self::GoalRequire(own) => own.goal.into(),
            Self::GoalAssess(own) => own.goal.into(),
            Self::GoalAchieve(own) => own.goal.into(),
            Self::GoalAbandon(own) | Self::GoalReopen(own) => own.goal.into(),
            Self::QuestionEdit(own) => own.question.into(),
            Self::QuestionAnswer(own) => own.question.into(),
            Self::QuestionConclude(own) => match &own.items[..] {
                [item] => item.question.into(),
                _ => return None,
            },
            Self::QuestionDefer(own) => own.question.into(),
            Self::QuestionWithdraw(own) | Self::QuestionReopen(own) => own.question.into(),
            Self::ArtifactVersion(own) => own.artifact.into(),
            Self::ArtifactIntegrated(own) => own.artifact.into(),
            Self::DocRevise(own) => own.doc.into(),
            Self::LinkAdd(own) | Self::LinkRemove(own) => own.from,
            // まだない対象を作るか、記録のIDを渡す。取り消す権利の対象は、断る所で示す
            Self::ActorAdd(_)
            | Self::ProjectAdd(_)
            | Self::GrantRevoke(_)
            | Self::TaskAdd(_)
            | Self::GoalAdd(_)
            | Self::QuestionAsk(_)
            | Self::ArtifactAdd(_)
            | Self::DocAdd(_)
            | Self::Review(_) => return None,
        })
    }
}

impl<V: View> Desk<'_, V> {
    fn work(&mut self, op: &Op) -> Done<V> {
        match op {
            Op::ActorAdd(add) => self.add_actor(add),
            Op::ActorEdit(edit) => self.edit_actor(edit),
            Op::ProjectAdd(add) => self.add_project(add),
            Op::ProjectEdit(edit) => self.edit_project(edit),
            Op::GrantGive(give) => self.give(give),
            Op::GrantRevoke(revoke) => self.revoke(revoke),
            Op::GrantTakeOver(take) => self.take_over(take),
            Op::Visibility(change) => self.change_visibility(change),
            Op::TaskAdd(add) => self.add_task(add),
            Op::TaskEdit(edit) => self.edit_task(edit),
            Op::TaskReady(step) => self.ready_task(step),
            Op::TaskTake(step) => self.take_task(step),
            Op::TaskDepend(depend) => self.depend_task(depend),
            Op::TaskWait(wait) => self.wait_task(wait),
            Op::TaskCancel(cancel) => self.cancel_task(cancel),
            Op::TaskReopen(reopen) => self.reopen_task(reopen),
            Op::RunStart(step) => self.start_run(step),
            Op::RunReport(report) => self.report_run(report),
            Op::RunSettle(settle) => self.settle_run(settle),
            Op::TaskAccept(accept) => self.accept_task(accept),
            Op::TaskReturn(back) => self.return_task(back),
            Op::TaskCorrect(correct) => self.correct_task(correct),
            Op::GoalAdd(add) => self.add_goal(add),
            Op::GoalEdit(edit) => self.edit_goal(edit),
            Op::GoalStart(step) => self.start_goal(step),
            Op::GoalRequire(require) => self.require_goal(require),
            Op::GoalAssess(assess) => self.assess_goal(assess),
            Op::GoalAchieve(achieve) => self.achieve_goal(achieve),
            Op::GoalAbandon(turn) => self.abandon_goal(turn),
            Op::GoalReopen(turn) => self.reopen_goal(turn),
            Op::QuestionAsk(ask) => self.ask(ask),
            Op::QuestionEdit(edit) => self.edit_question(edit),
            Op::QuestionAnswer(answer) => self.answer_question(answer),
            Op::QuestionConclude(conclude) => self.conclude(conclude),
            Op::QuestionDefer(defer) => self.defer_question(defer),
            Op::QuestionWithdraw(turn) => self.withdraw_question(turn),
            Op::QuestionReopen(turn) => self.reopen_question(turn),
            Op::ArtifactAdd(add) => self.add_artifact(add),
            Op::ArtifactVersion(add) => self.add_version(add),
            Op::ArtifactIntegrated(step) => self.integrate(step),
            Op::DocAdd(add) => self.add_doc(add),
            Op::DocRevise(revise) => self.revise_doc(revise),
            Op::LinkAdd(step) => self.relate(step, true),
            Op::LinkRemove(step) => self.relate(step, false),
            Op::Review(review) => self.review(review),
        }
    }
}

/// 操作の相手と、判断の種類。相手は、最初のものに発端を結ぶ。
type Done<V> = Result<(Vec<Obj>, Decision), Stop<<V as View>::Error>>;

/// 誰の操作かを確かめてから `work` を行い、結果にする。
fn at_desk<V: View>(
    view: &V,
    ids: &mut dyn Ids,
    request: &Request,
    work: impl FnOnce(&mut Desk<V>) -> Done<V>,
) -> Result<Outcome, Stop<V::Error>> {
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
        record: None,
        concluded: Vec::new(),
        own_result: false,
        warnings: Vec::new(),
        wrote: false,
    };
    let (targets, decision) = work(&mut desk)?;
    desk.finish(&targets, decision)
}

fn filled<E>(text: Option<&String>, input: Input) -> Result<(), Stop<E>> {
    match text.is_some_and(|text| text.trim().is_empty()) {
        true => Err(Reason::Missing(input).stop()),
        false => Ok(()),
    }
}

/// 根拠、資料、問いの対象に使えない形の参照を断る。あるかは [`Desk::cited`] で確かめる。
fn citable<E>(refs: &[Ref], input: Input) -> Result<(), Stop<E>> {
    match refs.iter().all(Ref::is_pinned) {
        true => Ok(()),
        false => Err(Reason::Unfit(input).stop()),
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
    /// 新しく渡した権利か許可のID。返事に出す。
    grant: Option<Ulid>,
    /// 判断の記録がある行のID。代理の記録が指す。
    record: Option<Ulid>,
    /// 確定した問いと、その答えの行のID。代理の記録は、問いごとに自分の答えを指す。
    concluded: Vec<(Obj, Ulid)>,
    /// 実行した本人、報告を記録した人、本人が任せた相手のどれかが、その結果の受入を記録したか。代理の記録に
    /// 付ける。
    own_result: bool,
    warnings: Vec<Warning>,
    /// 対象の値に従う文章か、定義の資料を書いたか。書いたら、対象の値に会話の値を合わせる（WMH-33）。
    wrote: bool,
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

    /// 根拠、資料、問いの対象、結ぶ相手に挙げた、WMHの対象と版が、あって、読む相手に送れるか（WMH-17）。版が
    /// あるかは、送れることを確かめた後に見る。
    fn cited(&self, refs: &[Ref]) -> Result<(), Stop<V::Error>> {
        for to in refs {
            let Ref::Wmh(obj, version, _) = *to else {
                continue;
            };
            let refs = || Vec::from([(obj, version)]);
            self.seen(obj, refs)?;
            if let Some(version) = version
                && !self.now.has_version(obj, version)?
            {
                return Err(Reason::NotFound.about(refs()));
            }
        }
        Ok(())
    }

    /// `on` に要る権利と、任せてもらう相手。
    fn needed(&self, on: Node, rights: &'static [Right]) -> Result<Needed, Stop<V::Error>> {
        Ok(Needed {
            on: Obj::from(on).kind,
            rights,
            to_pass: false,
            root: self.sent_actor(owner(&self.now, on)?)?,
        })
    }

    /// `on` の、`rights` のどれも任されていない。
    fn lacks(&self, on: Node, rights: &'static [Right]) -> Stop<V::Error> {
        match self.needed(on, rights) {
            Ok(needed) => Reason::NotEntrusted(needed).about([(on.into(), None)].into()),
            Err(stop) => stop,
        }
    }

    /// 公開範囲か結び付きを、変えてよい人ではない。権利で決まるのは、Goal、Task、文書だけ。
    fn not_in_charge(&self, object: &Object) -> Stop<V::Error> {
        let on = match object {
            Object::Goal(own) => Node::Goal(own.id),
            Object::Task(own) => Node::Task(own.id),
            Object::Doc(own) => Node::Doc(own.id),
            _ => {
                let needed = Needed {
                    on: object.obj().kind,
                    rights: &[],
                    to_pass: false,
                    root: None,
                };
                return Reason::NotEntrusted(needed).about([(object.obj(), None)].into());
            }
        };
        self.lacks(on, &[Right::Manage])
    }

    /// 読む相手に送れるActorだけを示す（WMH-17）。
    fn sent_actor(&self, id: Option<ActorId>) -> Result<Option<ActorId>, Stop<V::Error>> {
        match id {
            Some(own) if self.shown(own.into())? => Ok(id),
            _ => Ok(None),
        }
    }

    /// 依頼者を初めて決めると、決定権者が替わる。決められるのは、今の決定権者だけ（WMH-8）。
    fn names_requester(&self, held: &Held) -> Result<(), Stop<V::Error>> {
        match held.requester.is_some() || held.owner == self.judge.id {
            true => Ok(()),
            false => Err(Reason::NotOwner.stop()),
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
        self.wrote |= audience.is_none();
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
            *rev = rev.next().ok_or(Stop::Broken("更新番号が尽きた"))?;
        }
        self.now.push(Change::Put(object.row()))
    }

    /// 内容は同じまま、更新したことにする。確かめた結果のように、自分の記録が別の行に残るとき。
    fn touch(&mut self, obj: Obj) -> Result<(), Stop<V::Error>> {
        match find(&self.now, obj)? {
            Some(object) => self.put(object),
            None => Ok(()),
        }
    }

    /// 子が増えたか減った親や、報告が訂正されただけのTaskの、更新番号だけを増やす。結んだのは相手の側なので、相手を
    /// 送れなくても分からないよう、更新日時は変えない（WMH-17）。同じ操作で親自身も変われば、[`Desk::put`] が日時も進める。
    fn bump(&mut self, obj: Obj) -> Result<(), Stop<V::Error>> {
        if self.touched.contains(&obj) {
            return Ok(());
        }
        let Some(object) = find(&self.now, obj)? else {
            return Ok(());
        };
        self.touched.push(obj);
        let rev = object.rev().next();
        let rev = rev.ok_or(Stop::Broken("更新番号が尽きた"))?;
        self.now.push(Change::Bump(obj, rev))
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

    fn warn(&mut self, code: WarningCode, obj: Obj) {
        self.warnings.push(Warning {
            code,
            obj: Some((obj, None)),
        });
    }

    /// 理由を書く。空なら、書かない。
    fn write_reason(
        &mut self,
        of: Obj,
        reason: Option<&String>,
    ) -> Result<Option<TextId>, Stop<V::Error>> {
        self.write_apart(of, Field::Reason, reason)
    }

    /// 後から添える文章を書く。空なら、書かない。読めるのは、`of` を読める相手のうち、書いた人が
    /// 読んだものも送れる相手だけになる（WMH-33）。
    fn write_apart(
        &mut self,
        of: Obj,
        field: Field,
        text: Option<&String>,
    ) -> Result<Option<TextId>, Stop<V::Error>> {
        let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
            return Ok(None);
        };
        let audience = self.own_audience()?;
        self.write(of, field, text, audience).map(Some)
    }

    /// 自動処理の判断は、記録しない（WMH-23）。
    fn needs_judgement(&self) -> Result<(), Stop<V::Error>> {
        match self.judge.kind {
            ActorKind::Automation => Err(Reason::AutomationCannotDecide.stop()),
            _ => Ok(()),
        }
    }

    /// 返事に示してよい対象か。この操作で作ったものか、操作の前に読めたもの（WMH-17）。前から
    /// 読めなかった対象が変わったことは、示さない。
    fn shown(&self, obj: Obj) -> Result<bool, Stop<V::Error>> {
        let base = self.now.base();
        match find(base, obj)? {
            Some(old) => Ok(readable(base, &old, &self.reader)?),
            None => Ok(true),
        }
    }

    /// 結果にする。代理なら、変わった相手ごとに、確かめを待つ記録を足す（WMH-25）。相手が変わらず、
    /// ほかに伝わっただけなら、最初の相手に足す。何も変わらなければ、変更を残さない。
    fn finish(mut self, targets: &[Obj], decision: Decision) -> Result<Outcome, Stop<V::Error>> {
        let changed = !self.touched.is_empty();
        // 相手は、変わらなくても返す
        let others = self.touched.iter().filter(|obj| !targets.contains(obj));
        let (mut items, mut unseen) = (Vec::new(), 0);
        for obj in targets.iter().chain(others) {
            let new = find(&self.now, *obj)?.ok_or(Stop::Broken("変えた対象がない"))?;
            match self.shown(*obj)? {
                true => items.push(new.item(find(self.now.base(), *obj)?.is_none())),
                false => unseen += 1,
            }
        }
        let mut warnings = Vec::new();
        for warning in &self.warnings {
            let shown = match warning.obj {
                Some((obj, _)) => self.shown(obj)?,
                None => true,
            };
            warnings.extend(shown.then_some(*warning));
        }
        if !changed {
            self.act.source = None;
        } else if self.act.by != self.act.decided_by {
            let changed = targets.iter().filter(|obj| self.touched.contains(obj));
            let mut noted: Vec<Obj> = changed.copied().collect();
            if noted.is_empty() {
                noted.extend(targets.first());
            }
            for obj in &noted {
                let version = find(&self.now, *obj)?.and_then(|own| own.item(false).version);
                let concluded = self.concluded.iter().find(|own| own.0 == *obj);
                let (decision, record) = match concluded {
                    Some((_, id)) => (Decision::Conclude, Some(*id)),
                    None => (decision, self.record),
                };
                self.now.push(Change::Add(Fixed::Proxy(Proxy {
                    id: ProxyId(self.ids.next()),
                    decision,
                    obj: *obj,
                    version,
                    record,
                    own_result: self.own_result,
                    act: self.act,
                })))?;
                // 記録を残すのは、操作する人が読めることを確かめた相手だけなので、いつも示せる
                warnings.push(Warning {
                    code: WarningCode::ProxyUnreviewed,
                    obj: Some((*obj, version)),
                });
            }
        }
        Ok(Outcome {
            act: self.act,
            changes: match changed {
                true => self.now.into_changes(),
                false => Vec::new(),
            },
            items,
            withheld: match decision {
                Decision::Audience => unseen,
                _ => 0,
            },
            grant: self.grant,
            warnings,
        })
    }
}
