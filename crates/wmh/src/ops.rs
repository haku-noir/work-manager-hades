//! 扱える操作の一覧。操作を足すときは、[`OPERATIONS`] に1件を足し、変換を [`make`] に書く。

use std::path::Path;

use serde_json::json;
use wmh_rules::ids::Rev;
use wmh_rules::reject::{Input as Item, Reason};
use wmh_rules::{Conversation, Ids, Init, Op, init as first_admin};
use wmh_store::{CosmosFile, Done, Input, SCHEMA_VERSION, Store, claim_data_root, settings};

use crate::backup;
use crate::call::{Call, first_reader, warnings};
use crate::export;
use crate::input::{Fields, TITLE};
use crate::place::{agree, config_is_given, places};
use crate::redact;
use crate::refusal::Refusal;
use crate::reply::{CONTRACT, Reply, reference};
use crate::show;
use crate::stamp::{NewIds, now};
use crate::unsupported::DryRun;
use crate::value_file::ValueFile;

mod make;
pub use make::no_target;

/// 入力と、対象、読んだときの更新番号から、規則に渡す操作を作る
pub type Make = fn(&mut Fields, &str, Option<Rev>) -> Result<Op, Refusal>;

/// 同じく、対象と、そのそれぞれの更新番号から作る
pub type MakeEach = fn(&mut Fields, &[Target]) -> Result<Op, Refusal>;

/// 変える対象の参照と、読んだときの更新番号
pub type Target<'a> = (&'a str, Option<Rev>);

#[derive(Clone, Copy)]
pub enum Run {
    Version,
    Init,
    Read(fn(&Call) -> Result<Reply, Refusal>),
    /// 操作IDはあるが、対象を変えない操作
    Act(fn(&Call) -> Result<Reply, Refusal>),
    Change(Make),
    /// 対象をいくつでも取る変更
    ChangeEach(MakeEach),
}

/// 対象の引数
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Refs {
    None,
    /// 引数には取らず、入力の項目で示す
    Inside,
    /// 引数の一つか、入力の `items` の並び
    OneOrItems,
    One,
    Many,
}

/// 操作。使い方（`--help`）も、引数の解釈も、この表から作る
pub struct Operation {
    pub name: &'static str,
    /// 使い方に出す説明
    pub about: &'static str,
    /// 使い方にだけ足す説明。いつ使うか、省くとどうなるか。改行で分ける
    pub more: &'static str,
    pub run: Run,
    pub refs: Refs,
    /// `--input` でなく、引数でも渡せる項目。値は文字
    pub texts: &'static [&'static str],
    /// 同じく、値は番号
    pub numbers: &'static [&'static str],
    /// 同じく、値は真偽
    pub flags: &'static [&'static str],
    /// `--input` のJSONでだけ渡せる項目
    pub only_json: &'static [&'static str],
    /// 場面によらず、必ず要る項目。使い方と、断る文に出す。断ること自体は、規則か、入力から操作を作る所がする
    pub needs: &'static [&'static str],
    /// これを使うときは、[`Operation::needs`] と更新番号が要らない。並べて渡すときは、1件ごとに書く
    pub unless: Option<&'static str>,
    /// 読んだときの更新番号が、必ず要るか（WMH-11）
    pub needs_expect: bool,
    /// その操作にだけある、項目でない指定
    pub options: &'static [&'static str],
    /// 対象に付けた版が、どの版への操作かを示すか。ほかの操作では、今の版と違えば断る
    pub names_version: bool,
}

/// 項目のない操作
const fn op(name: &'static str, about: &'static str, run: Run, refs: Refs) -> Operation {
    Operation {
        name,
        about,
        more: "",
        run,
        refs,
        texts: &[],
        numbers: &[],
        flags: &[],
        only_json: &[],
        needs: &[],
        unless: None,
        needs_expect: false,
        options: &[],
        names_version: false,
    }
}

impl Operation {
    const fn more(mut self, text: &'static str) -> Self {
        self.more = text;
        self
    }

    const fn texts(mut self, all: &'static [&'static str]) -> Self {
        self.texts = all;
        self
    }

    const fn numbers(mut self, all: &'static [&'static str]) -> Self {
        self.numbers = all;
        self
    }

    const fn flags(mut self, all: &'static [&'static str]) -> Self {
        self.flags = all;
        self
    }

    const fn needs(mut self, all: &'static [&'static str]) -> Self {
        self.needs = all;
        self
    }

    const fn unless(mut self, name: &'static str) -> Self {
        self.unless = Some(name);
        self
    }

    const fn needs_expect(mut self) -> Self {
        self.needs_expect = true;
        self
    }

    const fn options(mut self, all: &'static [&'static str]) -> Self {
        self.options = all;
        self
    }

    const fn names_version(mut self) -> Self {
        self.names_version = true;
        self
    }

    const fn only_json(mut self, all: &'static [&'static str]) -> Self {
        self.only_json = all;
        self
    }
}

pub const OPERATIONS: &[Operation] = &[
    op(
        "version",
        "製品、約束、DBの形の版を示す",
        Run::Version,
        Refs::None,
    ),
    op("init", "領域と、最初の管理者を作る", Run::Init, Refs::None)
        .texts(&["admin_name"])
        .needs(&["admin_name"]),
    op(
        "backup create",
        "控えを作る。to があれば、ほかの場所に書く",
        Run::Act(backup::create),
        Refs::None,
    )
    .texts(&["to"]),
    op(
        "backup restore",
        "控えから戻す",
        Run::Act(backup::restore),
        Refs::None,
    )
    .texts(&["backup", "place"])
    .flags(&["accept_loss"]),
    op(
        "backup list",
        "控えの一覧",
        Run::Read(backup::list),
        Refs::None,
    ),
    op(
        "backup verify",
        "控えが壊れていないかを確かめる",
        Run::Read(backup::verify),
        Refs::One,
    ),
    op(
        "list",
        "種類ごとの一覧。goal、question、task、run、report、artifact、doc、project、actor",
        Run::Read(show::list),
        Refs::One,
    )
    .texts(&[
        "state", "project", "goal", "depth", "assignee", "limit", "after",
    ])
    .flags(&["show_restricted"]),
    op(
        "find",
        "語で探す。空白で区切ると、すべてを含むものを返す",
        Run::Read(show::find),
        Refs::Many,
    )
    .texts(&["kind", "limit", "after"])
    .flags(&["all", "show_restricted"]),
    op(
        "links",
        "その参照を使っているものを引く。箇所を付けると、重なるものだけを返す",
        Run::Read(show::links),
        Refs::One,
    )
    .texts(&["limit", "after"])
    .flags(&["same_version", "show_restricted"]),
    op(
        "diff",
        "同じ対象の、二つの版の違い",
        Run::Read(show::diff),
        Refs::Many,
    ),
    op(
        "brief",
        "GoalかTaskの、今の仕事。資料の今の状態と、確定した問いも示す",
        Run::Read(show::brief),
        Refs::One,
    ),
    op(
        "next",
        "担当のTaskと、始められない理由",
        Run::Read(show::next),
        Refs::None,
    )
    .needs(&["as"]),
    op(
        "redact",
        "誤って書いた本文を消す。消す文字列は、標準入力から渡す",
        Run::Act(redact::run),
        Refs::None,
    )
    .texts(&["reason", "target"])
    .options(&["match", "count"])
    .needs(&["reason"])
    .unless("dry-run"),
    op(
        "export",
        "すべての内容を、1行に1件のJSONで、ファイルに書き出す",
        Run::Act(export::run),
        Refs::None,
    )
    .texts(&["to"])
    .needs(&["to"]),
    op(
        "actor add",
        "人、エージェント、自動処理を登録する",
        Run::Change(make::actor_add),
        Refs::None,
    )
    .texts(&["name", "kind"])
    .flags(&["admin"])
    .needs(&["name", "kind"]),
    op(
        "actor edit",
        "Actorの名前、管理者の印、状態を変える",
        Run::Change(make::actor_edit),
        Refs::One,
    )
    .texts(&["name", "state"])
    .flags(&["admin"]),
    op(
        "actor list",
        "Actorの一覧",
        Run::Read(show::actors),
        Refs::None,
    )
    .texts(&["limit", "after"]),
    op(
        "project add",
        "Projectを登録する",
        Run::Change(make::project_add),
        Refs::None,
    )
    .texts(&["title", "summary", "parent", "external"])
    .only_json(&["ai", "derived_from"])
    .needs(&["title"]),
    op(
        "project edit",
        "Projectの題、要点、親、状態を変える",
        Run::Change(make::project_edit),
        Refs::One,
    )
    .texts(&["title", "summary", "parent", "state"]),
    op(
        "project list",
        "Projectの一覧",
        Run::Read(show::projects),
        Refs::None,
    )
    .texts(&["limit", "after"])
    .flags(&["show_restricted"]),
    op(
        "goal add",
        "目標を、候補として作る",
        Run::Change(make::goal_add),
        Refs::None,
    )
    .texts(&[
        "title",
        "summary",
        "outcome",
        "scope",
        "out_of_scope",
        "requester",
        "assignee",
        "external",
    ])
    .only_json(&["criteria", "projects", "ai", "derived_from"])
    .needs(&["title"]),
    op(
        "goal edit",
        "目標の内容、達成条件、担当、結び付きを変える",
        Run::Change(make::goal_edit),
        Refs::One,
    )
    .texts(&[
        "title",
        "summary",
        "outcome",
        "scope",
        "out_of_scope",
        "requester",
        "assignee",
        "reason",
    ])
    .only_json(&["criteria", "projects", "derived_from"]),
    op(
        "goal start",
        "候補の目標に取り組む",
        Run::Change(make::goal_start),
        Refs::One,
    ),
    op(
        "goal require",
        "条件に、必要な子の目標を結ぶ。remove で外す",
        Run::Change(make::goal_require),
        Refs::One,
    )
    .texts(&["criterion", "child"])
    .flags(&["remove"])
    .needs(&["criterion", "child"]),
    op(
        "goal assess",
        "条件を満たしたかを、根拠を付けて評価する",
        Run::Change(make::goal_assess),
        Refs::One,
    )
    .texts(&["criterion", "result", "note"])
    .only_json(&["evidence"])
    .needs(&["criterion", "result"]),
    op(
        "goal achieve",
        "目標の達成を確定する",
        Run::Change(make::goal_achieve),
        Refs::One,
    )
    .texts(&["note"])
    .needs_expect(),
    op(
        "goal abandon",
        "目標を中止する",
        Run::Change(make::goal_abandon),
        Refs::One,
    )
    .texts(&["reason"])
    .needs(&["reason"]),
    op(
        "goal reopen",
        "達成を取り消すか、中止した目標を戻す",
        Run::Change(make::goal_reopen),
        Refs::One,
    )
    .texts(&["reason"])
    .needs(&["reason"]),
    op(
        "task add",
        "作業を起票する",
        Run::Change(make::task_add),
        Refs::None,
    )
    .texts(&[
        "title",
        "summary",
        "purpose",
        "scope",
        "out_of_scope",
        "integrate_into",
        "parent",
        "requester",
        "assignee",
        "external",
    ])
    .flags(&["ready", "start"])
    .only_json(&[
        "conditions",
        "inputs",
        "goals",
        "projects",
        "ai",
        "derived_from",
    ])
    .needs(&["title"]),
    op(
        "task edit",
        "作業の内容、担当、結び付きを変える",
        Run::Change(make::task_edit),
        Refs::One,
    )
    .texts(&[
        "title",
        "summary",
        "purpose",
        "scope",
        "out_of_scope",
        "integrate_into",
        "parent",
        "requester",
        "assignee",
        "reason",
    ])
    .only_json(&["conditions", "inputs", "goals", "projects", "derived_from"]),
    op(
        "task ready",
        "下書きを、依頼できる状態にする",
        Run::Change(make::task_ready),
        Refs::One,
    ),
    op(
        "task take",
        "作業を引き受ける",
        Run::Change(make::task_take),
        Refs::One,
    ),
    op(
        "task check",
        "依頼に足りないものと、気を付けること（適用中でない資料など）を示す",
        Run::Read(show::check),
        Refs::One,
    ),
    op(
        "task wait",
        "待つ理由を足す。clear で外す",
        Run::Change(make::task_wait),
        Refs::One,
    )
    .texts(&["kind", "on", "text", "clear"])
    .flags(&["blocks"])
    .more(
        "問いの links に作業を入れただけでは、作業の brief に出るだけで、実行は始められる。答えが出るまで\n\
         始めさせないときと、待っていることを brief の waits に残したいときに使う。\n\
         問いの答えが確定すると、待つ理由は自動で外れる。外部の都合は、済んだら --clear で外す。",
    )
    .needs(&["kind", "blocks"])
    .unless("clear"),
    op(
        "task depend",
        "先の作業への依存を足す。remove で外す",
        Run::Change(make::task_depend),
        Refs::One,
    )
    .texts(&["on", "kind", "reason"])
    .flags(&["remove"])
    .needs(&["on", "kind"]),
    op(
        "task accept",
        "受入待ちの報告を受け入れ、作業を完了する",
        Run::Change(make::task_accept),
        Refs::One,
    )
    .texts(&["report", "note"])
    .flags(&["meets_current"])
    .needs_expect()
    .needs(&["report"]),
    op(
        "task return",
        "受入待ちの報告を差し戻す",
        Run::Change(make::task_return),
        Refs::One,
    )
    .texts(&["reason"])
    .needs_expect()
    .needs(&["reason"]),
    op(
        "task correct",
        "受入を取り消し、作業中に戻す",
        Run::Change(make::task_correct),
        Refs::One,
    )
    .texts(&["reason"])
    .needs(&["reason"]),
    op(
        "task cancel",
        "作業を中止する",
        Run::Change(make::task_cancel),
        Refs::One,
    )
    .texts(&["reason"])
    .flags(&["end_runs"])
    .only_json(&["keep"])
    .needs(&["reason"]),
    op(
        "task reopen",
        "中止した作業を、下書きに戻す",
        Run::Change(make::task_reopen),
        Refs::One,
    )
    .texts(&["reason"])
    .flags(&["detach"])
    .needs(&["reason"]),
    op(
        "question ask",
        "問いを尋ねる。questions に並べると、一つの組にする",
        Run::Change(make::question_ask),
        Refs::None,
    )
    .more(
        "作業を links に入れると、その作業の brief に出る。答えが出るまで作業を始めさせないなら、task wait も\n\
         使う（--kind question --on <問い> --blocks yes）。答えが確定すると、待つ理由は自動で外れる。",
    )
    .texts(&[
        "kind",
        "title",
        "text",
        "summary",
        "to",
        "recommended_reason",
        "requester",
        "external",
        "group_title",
    ])
    .numbers(&["recommended"])
    .flags(&["person_only"])
    .only_json(&[
        "options",
        "targets",
        "links",
        "conclusion",
        "questions",
        "ai",
        "derived_from",
    ])
    .needs(&["kind", "title", "text"])
    .unless("questions"),
    op(
        "question edit",
        "問いの内容、選択肢、結び付きを変える",
        Run::Change(make::question_edit),
        Refs::One,
    )
    .texts(&["title", "summary", "text", "recommended_reason"])
    .numbers(&["recommended"])
    .flags(&["person_only"])
    .only_json(&["options", "targets", "links", "derived_from"]),
    op(
        "question answer",
        "問いに答えるか、質問を返す。問いは未解決のまま残る",
        Run::Change(make::question_answer),
        Refs::One,
    )
    .texts(&["kind", "text"])
    .only_json(&["evidence"])
    .needs(&["kind", "text"]),
    op(
        "question conclude",
        "問いの答えを確定する。items に並べると、まとめて確定する",
        Run::ChangeEach(make::question_conclude),
        Refs::OneOrItems,
    )
    .texts(&["text", "scope"])
    .numbers(&["choice"])
    .flags(&["for_old_target"])
    .only_json(&["evidence", "items"])
    .needs_expect()
    .unless("items"),
    op(
        "question defer",
        "問いを保留にする",
        Run::Change(make::question_defer),
        Refs::One,
    )
    .texts(&["condition", "reason"])
    .needs(&["condition"]),
    op(
        "question withdraw",
        "問いを取り下げる",
        Run::Change(make::question_withdraw),
        Refs::One,
    )
    .texts(&["reason"])
    .needs(&["reason"]),
    op(
        "question reopen",
        "終わったか保留の問いを、未解決に戻す",
        Run::Change(make::question_reopen),
        Refs::One,
    )
    .texts(&["reason"])
    .needs(&["reason"]),
    op(
        "run start",
        "実行を始める",
        Run::Change(make::run_start),
        Refs::One,
    ),
    op(
        "run report",
        "実行の結果を報告する。Taskを渡すと、動いている実行か、新しい実行の報告になる",
        Run::Change(make::run_report),
        Refs::One,
    )
    .more(
        "run start を打たずに作業を渡すと、報告と同時に始めて終えた実行として残る。始めた時刻は残らず、それまで\n\
         作業中とも見えないので、先に run start を打つ。",
    )
    .texts(&[
        "result",
        "summary",
        "body",
        "checked",
        "unchecked",
        "corrects",
        "executor",
        "external",
    ])
    .only_json(&["checks", "artifacts", "ai", "derived_from"])
    .names_version()
    .needs(&["result", "summary", "body"]),
    op(
        "run settle",
        "報告の届かない実行の結果を決める",
        Run::Change(make::run_settle),
        Refs::One,
    )
    .texts(&["to", "reason"])
    .needs(&["to", "reason"]),
    op(
        "artifact add",
        "成果物を登録する",
        Run::Change(make::artifact_add),
        Refs::None,
    )
    .texts(&[
        "title",
        "kind",
        "summary",
        "place",
        "digest",
        "availability",
        "external",
    ])
    .only_json(&["made_from", "ai", "derived_from"])
    .needs(&["title", "kind"]),
    op(
        "artifact version",
        "成果物に新しい版を足す。内容が今の版と同じなら、状態だけを変える",
        Run::Change(make::artifact_version),
        Refs::One,
    )
    .texts(&["place", "digest", "availability"])
    .only_json(&["made_from"])
    .needs(&["place"]),
    // 項目の `as` は、操作する人の `--as` と重なるので、JSONでだけ渡せる
    op(
        "artifact integrated",
        "成果物の版を取り込んだことを記録する。対象には版を付ける",
        Run::Change(make::artifact_integrated),
        Refs::One,
    )
    .texts(&["into"])
    .only_json(&["as"])
    .names_version()
    .needs(&["into", "as"]),
    op(
        "doc add",
        "文書を足す",
        Run::Change(make::doc_add),
        Refs::None,
    )
    .texts(&["title", "body", "summary", "state", "external"])
    .only_json(&["projects", "ai", "derived_from"])
    .needs(&["title", "body"]),
    op(
        "doc revise",
        "文書を直す。本文を変えると、新しい版になる",
        Run::Change(make::doc_revise),
        Refs::One,
    )
    .texts(&["title", "body", "summary", "state", "replaced_by", "note"])
    .only_json(&["projects", "derived_from"])
    .needs_expect(),
    op(
        "link add",
        "決定を反映した場所か、関係するものを結ぶ",
        Run::Change(make::link_add),
        Refs::One,
    )
    .texts(&["to", "role"])
    .needs(&["to", "role"]),
    op(
        "link remove",
        "結び付きを外す",
        Run::Change(make::link_remove),
        Refs::One,
    )
    .texts(&["to", "role"])
    .needs(&["to", "role"]),
    op(
        "review",
        "自分の判断として代わりに記録されたものを、認めるか、取り消す",
        Run::Change(make::review),
        Refs::None,
    )
    .only_json(&["items"])
    .needs(&["items"]),
    op(
        "visibility",
        "公開範囲を変える",
        Run::ChangeEach(make::visibility),
        Refs::Many,
    )
    .texts(&["external", "reason"])
    .flags(&["linked"])
    .only_json(&["ai"]),
    op(
        "grant give",
        "権利か、自分の結果を受け入れてよいという許可を任せる",
        Run::Change(make::grant_give),
        Refs::One,
    )
    .texts(&["right", "to", "on_behalf_of"])
    .flags(&["may_delegate"])
    .needs(&["right", "to"]),
    op(
        "grant revoke",
        "任せた権利を取り消すか、返す",
        Run::Change(make::grant_revoke),
        Refs::Inside,
    )
    .texts(&["grant", "reason"])
    .needs(&["grant"]),
    op(
        "grant take-over",
        "管理者が、対象の権利を引き取る",
        Run::Change(make::grant_take_over),
        Refs::One,
    ),
    op(
        "grant list",
        "任せた権利の一覧",
        Run::Read(show::grants),
        Refs::None,
    )
    .texts(&["to", "limit", "after"]),
    op(
        "resolve",
        "参照の、題と今の状態を確かめる",
        Run::Read(show::resolve),
        Refs::Many,
    ),
    op(
        "show",
        "参照を開き、全体を読む",
        Run::Read(show::show),
        Refs::Many,
    ),
    op(
        "inbox",
        "自分の番のもの。答える問い、受入と達成の判断、確かめる代理の記録。--as が要る",
        Run::Read(show::inbox),
        Refs::None,
    )
    .needs(&["as"]),
    op(
        "changes",
        "位置の後に変わったものを読む。--after がなければ、今の位置だけを示す",
        Run::Read(show::changes),
        Refs::None,
    )
    .texts(&["after", "type", "wait", "limit"]),
    op(
        "history",
        "一つの対象の履歴",
        Run::Read(show::history),
        Refs::One,
    )
    .texts(&["limit", "after"]),
];

/// [`Target`] と同じ。入力から読んだもの
type Listed = (String, Option<Rev>);

/// 入力の `items` に並べた対象と、そのそれぞれの更新番号。`items` がなければ `None`
pub fn items(fields: &Fields) -> Result<Option<Vec<Listed>>, Refusal> {
    let all = fields.clone().inners("items")?;
    let all = all.map(|all| {
        let each = all.into_iter().map(|mut own| {
            let on = own.text("question")?;
            let lacking = || Refusal::lacking("question", "問いがない", "確定する問いの参照が要る");
            Ok((on.ok_or_else(lacking)?, own.rev("expect")?))
        });
        each.collect::<Result<_, Refusal>>()
    });
    all.transpose()
}

pub fn version() -> Reply {
    let product = env!("CARGO_PKG_VERSION");
    Reply {
        text: Some(format!(
            "wmh {product}（約束 {CONTRACT}、DBの形 {SCHEMA_VERSION}）"
        )),
        ..Reply::new(json!({"product": product, "contract": CONTRACT, "schema": SCHEMA_VERSION}))
    }
}

/// 領域と最初の管理者を作る。断るものは、`cosmos.toml` を書く前に、できるだけ確かめる
pub fn init(call: &Call) -> Result<Reply, Refusal> {
    if call.args.has("dry-run") {
        return Err(DryRun::Init.into());
    }
    let mut fields = call.fields()?;
    let content = json!({"fields": fields.value()});
    let admin_name = fields.line("admin_name", TITLE)?.unwrap_or_default();
    fields.finish()?;
    if admin_name.trim().is_empty() {
        let own = Refusal::from(Reason::Missing(Item::AdminName));
        return Err(own.with_ways(call.args.operation, |_| false));
    }
    let reader = first_reader(call.reader_arg()?)?;
    let conversation = ValueFile::read().conversation;
    if conversation == Conversation::Unreadable {
        return Err(Reason::ConversationUnreadable.into());
    }
    if let Some(refusal) = call.secret(&content["fields"], None, &conversation) {
        return Err(refusal);
    }
    let (op, at) = (call.op()?, now());
    let first = Init {
        admin_name,
        channel: call.channel()?,
        at,
        op,
        conversation,
    };
    agree(call.args.value("data"))?;
    let places = places(call.args.value("data"))?;
    let settings = settings(&places.config_dir)?;
    let mut ids = NewIds::new(at)?;
    let (root, file) = claim_data_root(&places)?;
    let made = file == CosmosFile::Created;
    let generation = ids.next();
    let input = Input::new("init", &content);
    let store = Store::new(&root, &settings);
    let done = store.init(generation, op, &reader, &input, file, |view| {
        first_admin(view, &mut ids, &first)
    });
    let told = settings_place(&places.config_dir, made)?;
    let done = done.map_err(|error| {
        let mut own = Refusal::from(error);
        if made {
            // 断っても、作った設定ファイルは残る
            own.message += &format!("。{}", told[0]);
        }
        own
    })?;
    let (Done::Applied(own) | Done::Replayed(own)) = done;
    // 再送では、`cosmos.toml` の今の様子でなく、最初にしたことを返す（WMH-10）
    let settings = own.settings.map(|own| own.name());
    let admin = own.items.first().map(|item| reference(item.obj, None));
    let root = root.path().to_string_lossy();
    Ok(Reply {
        warnings: warnings(&own),
        notes: told,
        ..Reply::new(json!({"data_root": root, "settings": settings, "admin": admin}))
    })
}

/// 設定ファイルの場所を示す文。`--data` は記録の場所だけを決めるので、決まった場所に作ったときは、そのことも
/// 知らせる
fn settings_place(folder: &Path, made: bool) -> Result<Vec<String>, Refusal> {
    let file = folder.join("cosmos.toml");
    let new = if made { "（新しく作った）" } else { "" };
    let mut all = vec![format!("設定ファイル: {}{new}", file.display())];
    if made && !config_is_given()? {
        all.push(
            "  WMH_CONFIG がないので、OSごとの決まった場所に作った。--data で変わるのは、記録の場所だけ"
                .into(),
        );
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::Value;

    use super::*;

    /// 表の項目は、約束の入力の形にある項目と、過不足なく同じ
    #[test]
    fn items_are_the_ones_in_the_contract() {
        let read = |text: &str| serde_json::from_str::<Value>(text).unwrap();
        let ops = read(include_str!("../../../contracts/wmh-io/ops.json"));
        let schema = read(include_str!("../../../contracts/wmh-io/wmh.schema.json"));
        for own in ops["ops"].as_array().unwrap() {
            let name = own["op"].as_str().unwrap();
            let Some(input) = own["input"].as_str() else {
                continue;
            };
            let Some(operation) = OPERATIONS.iter().find(|own| own.name == name) else {
                continue;
            };
            assert_eq!(operation.needs_expect, own["expect"] == true, "{name}");
            let shape = &schema["$defs"][input];
            let each = shape["anyOf"].as_array();
            let shapes = each.map_or(vec![shape], |all| all.iter().collect());
            let wanted = shapes
                .iter()
                .flat_map(|own| own["properties"].as_object().unwrap());
            let wanted: BTreeSet<&str> = wanted.map(|(name, _)| name.as_str()).collect();
            let all = [
                operation.texts,
                operation.numbers,
                operation.flags,
                operation.only_json,
            ]
            .concat();
            assert_eq!(BTreeSet::from_iter(all.iter().copied()), wanted, "{name}");
            assert_eq!(all.len(), wanted.len(), "{name}");
        }
    }
}
