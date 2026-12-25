//! 今の状態の読み出し。

use alloc::{
    collections::{BTreeMap, BTreeSet},
    vec::Vec,
};

use crate::{
    audience::{Audience, Reader},
    change::{Change, Event, Field, NewText, State},
    ids::*,
    refs::*,
    reject::Stop,
    rows::*,
    shown::Needs,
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
    /// - `of` が報告なら、一緒に登録した成果物。報告に挙げた版のうち、報告と同じ操作で足した、その実行が
    ///   作ったもの。前からある版を挙げただけなら、含まない。訂正で挙げ直したものも同じ
    /// - `of` が報告なら、その訂正
    fn derived(&self, of: Obj) -> Result<Vec<Obj>, Self::Error>;

    /// `of` が直接、内容の元にしたもの。[`View::derived`] の逆に、ほかの製品の `derived_from` を足したもの。
    fn sources(&self, of: Obj) -> Result<Vec<Source>, Self::Error>;

    /// `of` に結んだ、下の対象。
    ///
    /// - Projectなら、その記録（Goal、問い、Task、成果物、文書）。子のProjectは含まない
    /// - Goalなら、結んだTaskと問い。子のGoalは含まない
    /// - Taskなら、子のTaskと、結んだ問い
    /// - ほかは、なし
    fn linked(&self, of: Obj) -> Result<Vec<Obj>, Self::Error>;

    /// `of` を結んだProject。
    fn projects(&self, of: Obj) -> Result<Vec<ProjectId>, Self::Error>;

    /// 成果物の版を作った実行の、Task。
    fn tasks_of(&self, artifact: ArtifactId) -> Result<Vec<TaskId>, Self::Error>;

    /// 成果物の、その版の行。
    fn artifact_version(
        &self,
        artifact: ArtifactId,
        version: Ver,
    ) -> Result<Option<ArtifactVersion>, Self::Error>;

    /// 取り消していない受入が、成果物のその版を挙げているか。
    fn is_accepted(&self, artifact: ArtifactId, version: Ver) -> Result<bool, Self::Error>;

    /// 文書の、その版の本文。
    fn doc_body(&self, doc: DocId, version: Ver) -> Result<Option<TextId>, Self::Error>;

    /// 文書のどれかの版を挙げている、まだ生きている相手と、その今の版。
    ///
    /// - 未解決か保留の問いの、今の版の対象
    /// - 終わっていないTaskの、今の定義の資料。まだ版になっていないものがあれば、それ
    /// - 取り組み中のGoalの、今の条件の、最後の評価が「満たした」で、その根拠
    fn citing(&self, doc: DocId) -> Result<Vec<(Obj, Option<Ver>)>, Self::Error>;

    /// `of` から、役割 `role` で結んだ参照。外したものは除く。
    fn related(&self, of: Obj, role: Role) -> Result<Vec<RefId>, Self::Error>;

    /// 対象と一緒に示すことのある文章。対象に書いたものと、対象の履歴が指すもの（理由と、操作の発端の中の
    /// 文字）。IDの順に、重ねずに返す。
    fn beside(&self, of: Obj) -> Result<Vec<TextId>, Self::Error>;

    /// 文章を書いた対象と、項目。
    fn written(&self, id: TextId) -> Result<Option<(Obj, Field)>, Self::Error>;

    /// 文章を指す行から求めた、一緒に読める必要のある対象。`needs` は、[`Needs::Target`]、
    /// [`Needs::Question`]、[`Needs::Integrated`] のどれか。外した参照と待つ理由の行も見る。
    fn needed(&self, id: TextId, needs: Needs) -> Result<Vec<Obj>, Self::Error>;

    /// 決まった版の定義。まだ版になっていないものは、[`TaskNow::draft`] にある。
    fn task_def(&self, task: TaskId, version: Ver) -> Result<Option<TaskDef>, Self::Error>;

    /// 決まった版の、Goalの定義。まだ版になっていないものは、[`GoalNow::draft`] にある。
    fn goal_def(&self, goal: GoalId, version: Ver) -> Result<Option<GoalDef>, Self::Error>;

    /// 問いの、その版の定義。
    fn question_def(
        &self,
        question: QuestionId,
        version: Ver,
    ) -> Result<Option<QuestionDef>, Self::Error>;

    /// 問いを結んだ、GoalとTask。
    fn asked_on(&self, question: QuestionId) -> Result<Vec<Node>, Self::Error>;

    /// 問いの、その版を確定した答え。
    fn conclusion(
        &self,
        question: QuestionId,
        version: Ver,
    ) -> Result<Option<Conclusion>, Self::Error>;

    /// 組の題と、組の問い。
    fn group(&self, id: GroupId) -> Result<Option<(TextId, Vec<QuestionId>)>, Self::Error>;

    /// 達成条件の、その改訂の文面と、必要な子。
    fn criterion(
        &self,
        id: CriterionId,
        revision: u32,
    ) -> Result<Option<(TextId, Vec<GoalId>)>, Self::Error>;

    /// 達成条件の、その改訂への最後の評価。
    fn assessment(
        &self,
        criterion: CriterionId,
        revision: u32,
    ) -> Result<Option<Assessment>, Self::Error>;

    /// 有効な達成。
    fn achievement(&self, goal: GoalId) -> Result<Option<AchievementId>, Self::Error>;

    /// 根拠に挙げたものの、本文か実体が失われたか。
    ///
    /// - 報告と、文書のその版では、本文が消された
    /// - 成果物のその版では、実体が失われた。次の版を足しても、前の版は失われたまま。足したときの値と、
    ///   その版を付けた最後の履歴（`lost` か `state`）で決まる
    /// - ほかは、失われない
    fn is_lost(&self, of: Obj, version: Option<Ver>) -> Result<bool, Self::Error>;

    /// 文章が、消されたか。
    fn is_erased(&self, id: TextId) -> Result<bool, Self::Error>;

    /// その番号の版が、実際にあるか。番号は飛ぶことがあるので、今の版との大小では決まらない。
    fn has_version(&self, of: Obj, version: Ver) -> Result<bool, Self::Error>;

    /// `refs` の行が指す先。
    fn reference(&self, id: RefId) -> Result<Option<Ref<TextId>>, Self::Error>;

    /// 外した参照の、役割と相手。
    fn removed(&self, id: RefId) -> Result<Option<(Role, Ref<TextId>)>, Self::Error>;

    /// `task` が待つ、先のTask。取り込みを待つものには、登録した時の取り込み先を付ける。IDの順。
    fn dependencies(&self, task: TaskId) -> Result<Vec<(TaskId, Option<TextId>)>, Self::Error>;

    /// 待つ理由。外したものは除く。
    fn waits(&self, task: TaskId) -> Result<Vec<Wait>, Self::Error>;

    /// 有効な受入。
    fn accepted(&self, task: TaskId) -> Result<Option<Acceptance>, Self::Error>;

    /// 成果物の版を取り込んだ、すべての取り込み先。
    fn integrated_into(&self, of: ArtifactId, version: Ver) -> Result<Vec<TextId>, Self::Error>;

    /// 二つの文章が同じか。
    fn same_words(&self, one: TextId, other: TextId) -> Result<bool, Self::Error>;

    /// `task` の最後の実行が、`on` の受入が有効な間に始まり、その受入が後で取り消されたか。
    fn used_corrected(&self, task: TaskId, on: TaskId) -> Result<bool, Self::Error>;

    /// 有効な受入 `of` を使っているもの。見直しが必要になる相手。
    ///
    /// - 受け入れたTaskに依存し、最後の実行が、受け入れた後に始まったTask。版は付けない
    /// - 今の条件の、最後の評価が「満たした」で、根拠にこの受入を挙げているGoalと、その今の版
    fn users(&self, of: AcceptanceId) -> Result<Vec<(Obj, Option<Ver>)>, Self::Error>;

    /// 動いている実行。
    fn running(&self, task: TaskId) -> Result<Option<RunId>, Self::Error>;

    /// 対象の状態が移った履歴。古い順で、作ったことも含む。
    fn turns(&self, of: Obj) -> Result<Vec<Turned>, Self::Error>;

    /// 操作 `op` が、その対象に残した履歴。残した順。
    fn told(&self, of: Obj, op: OpId) -> Result<Vec<Event>, Self::Error>;

    /// 操作 `op` の後に、ほかの操作が対象に残した履歴。残した順。
    fn since(&self, of: Obj, op: OpId) -> Result<Vec<Event>, Self::Error>;

    /// 問いに届いた答えと質問返し。届いた順。
    fn answers(&self, question: QuestionId) -> Result<Vec<Answer>, Self::Error>;

    /// 代理の記録と、判断した人が確かめた結果。
    fn proxy(&self, id: ProxyId) -> Result<Option<(Proxy, Option<Reviewed>)>, Self::Error>;

    /// `judge` の判断として残した代理の記録のうち、まだ確かめていないもの。残した順。
    fn unreviewed(&self, judge: ActorId) -> Result<Vec<Proxy>, Self::Error>;

    /// `on` について任せた権利。取り消したものは除く。
    fn grants(&self, on: Node) -> Result<Vec<Grant>, Self::Error>;

    /// `task` について「自分の結果を受け入れてよい」とした許可。取り消したものは除く。
    fn permits(&self, task: TaskId) -> Result<Vec<Permit>, Self::Error>;

    /// IDの権利か許可と、まだ取り消していないか。取り消したものも返す。
    fn handed(&self, id: Ulid) -> Result<Option<(Handed, bool)>, Self::Error>;

    /// `by` が一度でも直接任せた相手（`entrustments`）。
    fn entrusted(&self, by: ActorId) -> Result<Vec<ActorId>, Self::Error>;

    /// すぐ上にある対象。Taskなら、親と、結んだGoal。Goalなら、今の定義の条件に必要な子として
    /// 挙げているGoal。文書にはない。
    fn above(&self, of: Node) -> Result<Vec<Node>, Self::Error>;

    /// すぐ下にある対象。[`View::above`] の逆。
    fn below(&self, of: Node) -> Result<Vec<Node>, Self::Error>;
}

/// 状態が移ったこと。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Turned {
    pub op: OpId,
    /// 作ったときは、ない。
    pub from: Option<State>,
    pub to: State,
    /// 移った後の版。版を持たない対象と、まだ版のないときは、ない。
    pub version: Option<Ver>,
}

/// 内容の元。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Wmh(Obj),
    /// ほかの製品のもの。値は、挙げたときに渡されるだけで、残していない。
    Outside,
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

/// 対象を読む、ただ一つの所。頼んだ種類とIDのものが返ったかを確かめる。
///
/// 違うものが返ったまま進むと、その対象の権利や公開範囲で、別の対象への操作を通してしまう。
/// [`View::object`] を直接呼ぶことは、`clippy.toml` で禁じる。
#[expect(clippy::disallowed_methods, reason = "ここで確かめる")]
pub(crate) fn find<V: View>(view: &V, obj: Obj) -> Result<Option<Object>, Stop<V::Error>> {
    let found = view.object(obj)?;
    match found.as_ref().is_none_or(|own| own.obj() == obj) {
        true => Ok(found),
        false => Err(Stop::Broken("違う対象が返った")),
    }
}

/// 種類を決めて読む。
macro_rules! typed {
    ($($name:ident: $id:ident => $kind:ident,)+) => {$(
        pub(crate) fn $name<V: View>(view: &V, id: $id) -> Result<Option<$kind>, Stop<V::Error>> {
            match find(view, id.into())? {
                Some(Object::$kind(own)) => Ok(Some(own)),
                _ => Ok(None),
            }
        }
    )+};
}

typed! {
    artifact: ArtifactId => Artifact,
    actor: ActorId => Actor,
    doc: DocId => Doc,
    project: ProjectId => Project,
    task: TaskId => Task,
    question: QuestionId => Question,
    run: RunId => Run,
    report: ReportId => Report,
    goal: GoalId => Goal,
}

/// 今の問いの定義。問いには、初めから版がある。
pub(crate) fn question_definition<V: View>(
    view: &V,
    own: &Question,
) -> Result<QuestionDef, Stop<V::Error>> {
    let def = match own.now.version.now {
        Some(version) => view.question_def(own.id, version)?,
        None => None,
    };
    def.ok_or(Stop::Broken("問いの定義がない"))
}

/// 今のGoalの定義。まだ版になっていないものがあれば、それ。
pub(crate) fn goal_definition<V: View>(view: &V, own: &Goal) -> Result<GoalDef, Stop<V::Error>> {
    current(view, own)?.ok_or(Stop::Broken("Goalの定義がない"))
}

fn current<V: View>(view: &V, own: &Goal) -> Result<Option<GoalDef>, V::Error> {
    match (&own.now.draft, own.now.version.now) {
        (Some(def), _) => Ok(Some(def.clone())),
        (None, Some(version)) => view.goal_def(own.id, version),
        (None, None) => Ok(None),
    }
}

/// 対象の公開範囲。Actorは名前の文章の値、実行はTaskの値で決まる。
pub fn audience_of<V: View>(view: &V, object: &Object) -> Result<Audience, Stop<V::Error>> {
    match object {
        Object::Actor(own) => match view.text_audience(own.now.name)? {
            TextAudience::Missing => Err(Stop::Broken("名前の文章がない")),
            TextAudience::Follows => Ok(Audience::unspecified()),
            TextAudience::Own(own) => Ok(own),
        },
        Object::Run(run) => match find(view, run.task.into())? {
            Some(Object::Task(task)) => Ok(task.now.held.audience),
            _ => Err(Stop::Broken("実行のTaskがない")),
        },
        _ => object
            .audience()
            .cloned()
            .ok_or(Stop::Broken("公開範囲がない")),
    }
}

/// 対象を、読む相手に送ってよいか（WMH-17）。読む操作は、送れないものを `withheld` とする。
pub fn readable<V: View>(
    view: &V,
    object: &Object,
    reader: &Reader,
) -> Result<bool, Stop<V::Error>> {
    Ok(audience_of(view, object)?.readable(reader))
}

/// 変更を重ねた状態。元の状態は変えない。
///
/// 一つの操作の中で、前の段の変更を次の段が読むために使う。
///
/// 権利と許可の終わりのほかの [`Change::End`] と、[`Change::Link`]、[`Change::Unlink`] は、残すだけで
/// 読み出しに反映しない。参照を外す変更を重ねても、[`View::derived`] は外す前の答えを返す。
/// [`View::above`] と [`View::below`] は、Taskの親子、TaskとGoalの結び付き、Goalに必要な子を反映する。
/// [`View::linked`]、[`View::sources`]、[`View::projects`]、
/// [`View::tasks_of`]、[`View::running`]、[`View::dependencies`]、[`View::waits`]、[`View::accepted`]、
/// [`View::integrated_into`]、[`View::used_corrected`]、[`View::users`]、
/// [`View::assessment`]、[`View::achievement`]、[`View::is_lost`]、[`View::is_erased`]、
/// [`View::artifact_version`]、[`View::is_accepted`]、[`View::doc_body`]、[`View::citing`]、[`View::related`]、
/// [`View::turns`]、[`View::told`]、[`View::proxy`]、[`View::unreviewed`]、
/// [`View::beside`]、[`View::needed`]、[`View::removed`]、[`View::asked_on`]、[`View::conclusion`]、[`View::group`] は、重ねる前の答えを返す。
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
                if find(self, object.obj())?.is_some() {
                    return Err(Stop::Broken("同じIDの対象がある"));
                }
                self.objects.insert(object.obj(), object.clone());
            }
            Change::Put(row) => {
                let mut object = find(self, row.obj())?;
                if !object
                    .as_mut()
                    .is_some_and(|object| object.set(row.clone()))
                {
                    return Err(Stop::Broken("置き換える対象がない"));
                }
                self.objects
                    .extend(object.map(|object| (row.obj(), object)));
            }
            Change::Bump(obj, rev) => {
                let mut object = find(self, *obj)?;
                object
                    .as_mut()
                    .ok_or(Stop::Broken("置き換える対象がない"))?
                    .renumber(*rev);
                self.objects.extend(object.map(|object| (*obj, object)));
            }
            Change::End(
                End::Grant {
                    id: GrantId(id), ..
                }
                | End::Permit {
                    id: PermitId(id), ..
                },
            ) if !self.handed(*id)?.is_some_and(|(_, live)| live) => {
                return Err(Stop::Broken("終わらせる権利がない"));
            }
            _ => {}
        }
        self.changes.push(change);
        Ok(())
    }

    /// 重ねた、足すだけの行から選ぶ。
    fn added<T>(&self, pick: impl Fn(&Fixed) -> Option<T>) -> impl Iterator<Item = T> {
        self.changes.iter().filter_map(move |change| match change {
            Change::Add(own) => pick(own),
            _ => None,
        })
    }

    /// 重ねた変更で、結んだか外した、TaskとGoalの組。
    fn task_goals(&self) -> impl Iterator<Item = (TaskId, GoalId, bool)> {
        self.changes.iter().filter_map(|change| match change {
            Change::Link(Edge::TaskGoal { task, goal }) => Some((*task, *goal, true)),
            Change::Unlink(Edge::TaskGoal { task, goal }) => Some((*task, *goal, false)),
            _ => None,
        })
    }

    /// 重ねたGoalと、その今の条件に必要な子。
    fn needs(&self) -> Result<Vec<(GoalId, BTreeSet<GoalId>)>, V::Error> {
        let mut all = Vec::new();
        for object in self.objects.values() {
            let Object::Goal(own) = object else { continue };
            let def = current(self, own)?;
            let mut children = BTreeSet::new();
            for (id, revision) in def.into_iter().flat_map(|def| def.criteria) {
                children.extend(
                    self.criterion(id, revision)?
                        .into_iter()
                        .flat_map(|own| own.1),
                );
            }
            all.push((own.id, children));
        }
        Ok(all)
    }

    /// 権利か許可を、重ねた変更で終わらせたか。
    fn ended(&self, handed: Ulid) -> bool {
        self.changes.iter().any(|change| match change {
            Change::End(End::Grant { id, .. }) => id.0 == handed,
            Change::End(End::Permit { id, .. }) => id.0 == handed,
            _ => false,
        })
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

fn retie(nodes: &mut Vec<Node>, on: Node, added: bool) {
    match added {
        true => nodes.push(on),
        false => nodes.retain(|own| *own != on),
    }
}

impl<V: View> View for Overlay<'_, V> {
    type Error = V::Error;

    fn is_empty(&self) -> Result<bool, V::Error> {
        Ok(self.objects.is_empty() && self.base.is_empty()?)
    }

    #[expect(clippy::disallowed_methods, reason = "読む側が確かめる")]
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
        let mut derived = self.base.derived(of)?;
        derived.extend(self.added::<Obj>(|own| match own {
            Fixed::Ref {
                from,
                role: Role::DerivedFrom | Role::MadeFrom,
                to: Ref::Wmh(to, ..),
                ..
            } if *to == of => Some(*from),
            _ => None,
        }));
        for object in self.objects.values() {
            let Object::Report(report) = object else {
                continue;
            };
            if of == report.task.into() && !derived.contains(&report.id.into()) {
                derived.push(report.id.into());
            }
            if report.corrects.is_some_and(|old| of == old.into())
                && !derived.contains(&report.id.into())
            {
                derived.push(report.id.into());
            }
            if of == report.id.into() {
                derived.extend(self.added::<Obj>(|own| match own {
                    Fixed::ArtifactVersion(own)
                        if own.made_by == Some(report.run) && own.act.op == report.made.op =>
                    {
                        let listed = report.artifacts.contains(&(own.artifact, own.version));
                        listed.then(|| own.artifact.into())
                    }
                    _ => None,
                }));
            }
        }
        Ok(derived)
    }

    fn sources(&self, of: Obj) -> Result<Vec<Source>, V::Error> {
        self.base.sources(of)
    }

    fn linked(&self, of: Obj) -> Result<Vec<Obj>, V::Error> {
        self.base.linked(of)
    }

    fn projects(&self, of: Obj) -> Result<Vec<ProjectId>, V::Error> {
        self.base.projects(of)
    }

    fn tasks_of(&self, artifact: ArtifactId) -> Result<Vec<TaskId>, V::Error> {
        self.base.tasks_of(artifact)
    }

    fn artifact_version(
        &self,
        of: ArtifactId,
        at: Ver,
    ) -> Result<Option<ArtifactVersion>, V::Error> {
        self.base.artifact_version(of, at)
    }

    fn is_accepted(&self, of: ArtifactId, at: Ver) -> Result<bool, V::Error> {
        self.base.is_accepted(of, at)
    }

    fn doc_body(&self, of: DocId, at: Ver) -> Result<Option<TextId>, V::Error> {
        self.base.doc_body(of, at)
    }

    fn citing(&self, doc: DocId) -> Result<Vec<(Obj, Option<Ver>)>, V::Error> {
        self.base.citing(doc)
    }

    fn related(&self, of: Obj, role: Role) -> Result<Vec<RefId>, V::Error> {
        self.base.related(of, role)
    }

    fn beside(&self, of: Obj) -> Result<Vec<TextId>, V::Error> {
        self.base.beside(of)
    }

    fn written(&self, id: TextId) -> Result<Option<(Obj, Field)>, V::Error> {
        match self.texts.get(&id) {
            Some(own) => Ok(Some((own.of, own.field))),
            None => self.base.written(id),
        }
    }

    fn needed(&self, id: TextId, needs: Needs) -> Result<Vec<Obj>, V::Error> {
        self.base.needed(id, needs)
    }

    fn removed(&self, id: RefId) -> Result<Option<(Role, Ref<TextId>)>, V::Error> {
        self.base.removed(id)
    }

    fn task_def(&self, of: TaskId, at: Ver) -> Result<Option<TaskDef>, V::Error> {
        let mut added = self.added(|own| match own {
            Fixed::TaskVersion {
                task, version, def, ..
            } if (*task, *version) == (of, at) => Some(def.clone()),
            _ => None,
        });
        match added.next() {
            Some(def) => Ok(Some(def)),
            None => self.base.task_def(of, at),
        }
    }

    fn goal_def(&self, of: GoalId, at: Ver) -> Result<Option<GoalDef>, V::Error> {
        let mut added = self.added(|own| match own {
            Fixed::GoalVersion {
                goal, version, def, ..
            } if (*goal, *version) == (of, at) => Some(def.clone()),
            _ => None,
        });
        match added.next() {
            Some(def) => Ok(Some(def)),
            None => self.base.goal_def(of, at),
        }
    }

    fn question_def(&self, of: QuestionId, at: Ver) -> Result<Option<QuestionDef>, V::Error> {
        let mut added = self.added(|own| match own {
            Fixed::QuestionVersion {
                question,
                version,
                def,
                ..
            } if (*question, *version) == (of, at) => Some(def.clone()),
            _ => None,
        });
        match added.next() {
            Some(def) => Ok(Some(def)),
            None => self.base.question_def(of, at),
        }
    }

    fn asked_on(&self, question: QuestionId) -> Result<Vec<Node>, V::Error> {
        self.base.asked_on(question)
    }

    fn conclusion(&self, of: QuestionId, at: Ver) -> Result<Option<Conclusion>, V::Error> {
        self.base.conclusion(of, at)
    }

    fn group(&self, id: GroupId) -> Result<Option<(TextId, Vec<QuestionId>)>, V::Error> {
        self.base.group(id)
    }

    fn criterion(
        &self,
        of: CriterionId,
        at: u32,
    ) -> Result<Option<(TextId, Vec<GoalId>)>, V::Error> {
        let mut added = self.added(|own| match own {
            Fixed::Criterion {
                id,
                revision,
                text,
                requires,
                ..
            } if (*id, *revision) == (of, at) => Some((*text, requires.clone())),
            _ => None,
        });
        match added.next() {
            Some(own) => Ok(Some(own)),
            None => self.base.criterion(of, at),
        }
    }

    fn assessment(&self, of: CriterionId, at: u32) -> Result<Option<Assessment>, V::Error> {
        self.base.assessment(of, at)
    }

    fn achievement(&self, goal: GoalId) -> Result<Option<AchievementId>, V::Error> {
        self.base.achievement(goal)
    }

    fn is_lost(&self, of: Obj, at: Option<Ver>) -> Result<bool, V::Error> {
        self.base.is_lost(of, at)
    }

    fn is_erased(&self, id: TextId) -> Result<bool, V::Error> {
        self.base.is_erased(id)
    }

    fn has_version(&self, of: Obj, at: Ver) -> Result<bool, V::Error> {
        let mut added = self.added(Fixed::version);
        Ok(added.any(|own| own == (of, at)) || self.base.has_version(of, at)?)
    }

    fn reference(&self, of: RefId) -> Result<Option<Ref<TextId>>, V::Error> {
        let mut added = self.added(|own| match own {
            Fixed::Ref { id, to, .. } if *id == of => Some(to.clone()),
            _ => None,
        });
        match added.next() {
            Some(to) => Ok(Some(to)),
            None => self.base.reference(of),
        }
    }

    fn dependencies(&self, task: TaskId) -> Result<Vec<(TaskId, Option<TextId>)>, V::Error> {
        self.base.dependencies(task)
    }

    fn waits(&self, task: TaskId) -> Result<Vec<Wait>, V::Error> {
        self.base.waits(task)
    }

    fn accepted(&self, task: TaskId) -> Result<Option<Acceptance>, V::Error> {
        self.base.accepted(task)
    }

    fn integrated_into(&self, of: ArtifactId, version: Ver) -> Result<Vec<TextId>, V::Error> {
        self.base.integrated_into(of, version)
    }

    fn same_words(&self, one: TextId, other: TextId) -> Result<bool, V::Error> {
        match (self.texts.get(&one), self.texts.get(&other)) {
            (Some(one), Some(other)) => Ok(one.body == other.body),
            (Some(own), None) => self.base.same_text(other, &own.body),
            (None, Some(own)) => self.base.same_text(one, &own.body),
            (None, None) => self.base.same_words(one, other),
        }
    }

    fn used_corrected(&self, task: TaskId, on: TaskId) -> Result<bool, V::Error> {
        self.base.used_corrected(task, on)
    }

    fn users(&self, of: AcceptanceId) -> Result<Vec<(Obj, Option<Ver>)>, V::Error> {
        self.base.users(of)
    }

    fn running(&self, task: TaskId) -> Result<Option<RunId>, V::Error> {
        self.base.running(task)
    }

    fn turns(&self, of: Obj) -> Result<Vec<Turned>, V::Error> {
        self.base.turns(of)
    }

    fn told(&self, of: Obj, op: OpId) -> Result<Vec<Event>, V::Error> {
        self.base.told(of, op)
    }

    fn since(&self, of: Obj, op: OpId) -> Result<Vec<Event>, V::Error> {
        self.base.since(of, op)
    }

    fn answers(&self, question: QuestionId) -> Result<Vec<Answer>, V::Error> {
        self.base.answers(question)
    }

    fn proxy(&self, id: ProxyId) -> Result<Option<(Proxy, Option<Reviewed>)>, V::Error> {
        self.base.proxy(id)
    }

    fn unreviewed(&self, judge: ActorId) -> Result<Vec<Proxy>, V::Error> {
        self.base.unreviewed(judge)
    }

    fn grants(&self, on: Node) -> Result<Vec<Grant>, V::Error> {
        let added = self.added(|own| match own {
            Fixed::Grant(own) if own.on == on => Some(own.clone()),
            _ => None,
        });
        let grants = self.base.grants(on)?.into_iter().chain(added);
        Ok(grants.filter(|own| !self.ended(own.id.0)).collect())
    }

    fn permits(&self, task: TaskId) -> Result<Vec<Permit>, V::Error> {
        let added = self.added(|own| match own {
            Fixed::Permit(own) if own.task == task => Some(own.clone()),
            _ => None,
        });
        let permits = self.base.permits(task)?.into_iter().chain(added);
        Ok(permits.filter(|own| !self.ended(own.id.0)).collect())
    }

    fn handed(&self, id: Ulid) -> Result<Option<(Handed, bool)>, V::Error> {
        let mut added = self.added(|own| match own {
            Fixed::Grant(own) if own.id.0 == id => Some((Handed::Grant(own.clone()), true)),
            Fixed::Permit(own) if own.id.0 == id => Some((Handed::Permit(own.clone()), true)),
            _ => None,
        });
        let found = match added.next() {
            Some(own) => Some(own),
            None => self.base.handed(id)?,
        };
        Ok(found.map(|(own, live)| (own, live && !self.ended(id))))
    }

    fn entrusted(&self, by: ActorId) -> Result<Vec<ActorId>, V::Error> {
        let added = self.added(|own| match own {
            Fixed::Entrustment { from, to, .. } if *from == by => Some(*to),
            _ => None,
        });
        Ok(self.base.entrusted(by)?.into_iter().chain(added).collect())
    }

    fn above(&self, of: Node) -> Result<Vec<Node>, V::Error> {
        let mut above = self.base.above(of)?;
        if let Some(Object::Task(own)) = self.objects.get(&of.into()) {
            above.retain(|on| !matches!(on, Node::Task(_)));
            above.extend(own.now.parent.map(Node::Task));
        }
        for (task, goal, added) in self.task_goals() {
            if of == Node::Task(task) {
                retie(&mut above, Node::Goal(goal), added);
            }
        }
        if let Node::Goal(child) = of {
            for (goal, children) in self.needs()? {
                above.retain(|on| *on != Node::Goal(goal));
                above.extend(children.contains(&child).then_some(Node::Goal(goal)));
            }
        }
        Ok(above)
    }

    fn below(&self, of: Node) -> Result<Vec<Node>, V::Error> {
        let mut below = self.base.below(of)?;
        for (task, goal, added) in self.task_goals() {
            if of == Node::Goal(goal) {
                retie(&mut below, Node::Task(task), added);
            }
        }
        if let Node::Goal(goal) = of {
            let own = self.needs()?.into_iter().find(|own| own.0 == goal);
            if let Some((_, children)) = own {
                below.retain(|on| !matches!(on, Node::Goal(_)));
                below.extend(children.into_iter().map(Node::Goal));
            }
        }
        let Node::Task(parent) = of else {
            return Ok(below);
        };
        below.retain(|on| !self.objects.contains_key(&(*on).into()));
        below.extend(self.objects.values().filter_map(|object| match object {
            Object::Task(own) if own.now.parent == Some(parent) => Some(Node::Task(own.id)),
            _ => None,
        }));
        Ok(below)
    }
}

#[cfg(test)]
mod tests;
