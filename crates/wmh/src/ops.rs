//! 扱える操作の一覧と、入力から規則の操作への変換。操作を足すときは、[`OPERATIONS`] に1件を足す。

use serde_json::json;
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj};
use wmh_rules::reject::{Input as Item, Reason};
use wmh_rules::rows::{ActorKind, Life};
use wmh_rules::{
    ActorAdd, ActorEdit, Conversation, Ids, Init, Op, TaskAdd, TaskFields, init as first_admin,
};
use wmh_store::{Done, Input, SCHEMA_VERSION, Store, claim_data_root, settings};

use crate::call::{Call, reader_only, target, warnings};
use crate::input::{Fields, SUMMARY, TITLE};
use crate::place::{agree, places};
use crate::refusal::Refusal;
use crate::reply::{CONTRACT, Reply, reference};
use crate::show;
use crate::stamp::{NewIds, now};
use crate::unsupported::Part;
use crate::value_file::ValueFile;

/// 入力と、対象、読んだときの更新番号から、規則に渡す操作を作る
pub type Make = fn(&mut Fields, &str, Option<Rev>) -> Result<Op, Refusal>;

#[derive(Clone, Copy)]
pub enum Run {
    Version,
    Init,
    Read(fn(&Call) -> Result<Reply, Refusal>),
    Change(Make),
}

/// 対象の引数
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Refs {
    None,
    One,
    Many,
}

pub struct Operation {
    pub name: &'static str,
    pub run: Run,
    pub refs: Refs,
    /// `--input` でなく、引数でも渡せる項目。値は文字
    pub texts: &'static [&'static str],
    /// 同じく、値は真偽
    pub flags: &'static [&'static str],
}

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "version",
        run: Run::Version,
        refs: Refs::None,
        texts: &[],
        flags: &[],
    },
    Operation {
        name: "init",
        run: Run::Init,
        refs: Refs::None,
        texts: &["admin_name"],
        flags: &[],
    },
    Operation {
        name: "actor add",
        run: Run::Change(actor_add),
        refs: Refs::None,
        texts: &["name", "kind"],
        flags: &["admin"],
    },
    Operation {
        name: "actor edit",
        run: Run::Change(actor_edit),
        refs: Refs::One,
        texts: &["name", "state"],
        flags: &["admin"],
    },
    Operation {
        name: "actor list",
        run: Run::Read(show::actors),
        refs: Refs::None,
        texts: &["limit", "after"],
        flags: &[],
    },
    Operation {
        name: "show",
        run: Run::Read(show::show),
        refs: Refs::Many,
        texts: &[],
        flags: &[],
    },
    Operation {
        name: "task add",
        run: Run::Change(task_add),
        refs: Refs::None,
        texts: &[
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
        ],
        flags: &["ready", "start"],
    },
];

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
        return Err(Part::InitDryRun.into());
    }
    let mut fields = call.fields()?;
    let content = json!({"fields": fields.value()});
    let admin_name = fields.line("admin_name", TITLE)?.unwrap_or_default();
    fields.finish()?;
    if admin_name.trim().is_empty() {
        return Err(Reason::Missing(Item::AdminName).into());
    }
    let reader = reader_only(call.reader_arg()?)?;
    let conversation = ValueFile::read().conversation;
    if conversation == Conversation::Unreadable {
        return Err(Reason::ConversationUnreadable.into());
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
    let generation = ids.next();
    let input = Input::new("init", &content);
    let store = Store::new(&root, &settings);
    let done = store.init(generation, op, &reader, &input, file, |view| {
        first_admin(view, &mut ids, &first)
    })?;
    let (Done::Applied(own) | Done::Replayed(own)) = done;
    // 再送では、`cosmos.toml` の今の様子でなく、最初にしたことを返す（WMH-10）
    let settings = own.settings.map(|own| own.name());
    let admin = own.items.first().map(|item| reference(item.obj, None));
    let root = root.path().to_string_lossy();
    Ok(Reply {
        warnings: warnings(&own),
        ..Reply::new(json!({"data_root": root, "settings": settings, "admin": admin}))
    })
}

fn actor_add(fields: &mut Fields, _: &str, _: Option<Rev>) -> Result<Op, Refusal> {
    let kind = fields.named("kind", ActorKind::from_name)?;
    Ok(Op::ActorAdd(ActorAdd {
        name: fields.line("name", TITLE)?.unwrap_or_default(),
        kind: kind.ok_or_else(|| {
            let hint = "person、agent、automation のどれかが要る";
            Refusal::lacking("kind", "種別がない", hint)
        })?,
        admin: fields.flag("admin")?.unwrap_or(false),
    }))
}

fn actor_edit(fields: &mut Fields, on: &str, expect: Option<Rev>) -> Result<Op, Refusal> {
    let actor = target(on, Kind::Actor);
    Ok(Op::ActorEdit(ActorEdit {
        actor: ActorId(actor.ok_or_else(|| wrong_target(Kind::Actor))?.id),
        expect,
        name: fields.line("name", TITLE)?,
        admin: fields.flag("admin")?,
        state: fields.named("state", Life::from_name)?,
    }))
}

fn wrong_target(kind: Kind) -> Refusal {
    let kind = kind.name();
    Refusal::invalid(format!("対象は、wmh:{kind}/<ID> の形で渡す"))
}

fn task_add(fields: &mut Fields, _: &str, _: Option<Rev>) -> Result<Op, Refusal> {
    if fields.flag("start")? == Some(true) {
        return Err(Part::TaskStart.into());
    }
    let actor = |own: Option<Obj>| own.map(|own| ActorId(own.id));
    Ok(Op::TaskAdd(TaskAdd {
        title: fields.line("title", TITLE)?.unwrap_or_default(),
        summary: fields.line("summary", SUMMARY)?,
        fields: TaskFields {
            purpose: fields.text("purpose")?,
            scope: fields.text("scope")?,
            out_of_scope: fields.text("out_of_scope")?,
            conditions: fields.texts("conditions")?,
            inputs: fields.refs("inputs")?,
            integrate_into: fields.skip_null("integrate_into").text("integrate_into")?,
        },
        requester: actor(fields.object("requester", Kind::Actor)?),
        assignee: actor(
            fields
                .skip_null("assignee")
                .object("assignee", Kind::Actor)?,
        ),
        parent: fields
            .skip_null("parent")
            .object("parent", Kind::Task)?
            .map(|own| TaskId(own.id)),
        goals: ids(fields.objects("goals", Kind::Goal)?, GoalId),
        projects: ids(fields.objects("projects", Kind::Project)?, ProjectId),
        ready: fields.flag("ready")?.unwrap_or(false),
        ai: fields.ai()?,
        external: fields.external()?,
        derived_from: fields.derived_from()?,
    }))
}

fn ids<T>(all: Vec<Obj>, id: fn(Ulid) -> T) -> Vec<T> {
    all.into_iter().map(|own| id(own.id)).collect()
}
