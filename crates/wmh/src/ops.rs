//! 扱える操作の一覧。操作を足すときは、[`OPERATIONS`] に1件を足し、変換を [`make`] に書く。

use serde_json::json;
use wmh_rules::ids::Rev;
use wmh_rules::reject::{Input as Item, Reason};
use wmh_rules::{Conversation, Ids, Init, Op, init as first_admin};
use wmh_store::{Done, Input, SCHEMA_VERSION, Store, claim_data_root, settings};

use crate::backup;
use crate::call::{Call, reader_only, warnings};
use crate::input::{Fields, TITLE};
use crate::place::{agree, places};
use crate::refusal::Refusal;
use crate::reply::{CONTRACT, Reply, reference};
use crate::show;
use crate::stamp::{NewIds, now};
use crate::unsupported::Part;
use crate::value_file::ValueFile;

mod make;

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
        name: "backup create",
        run: Run::Act(backup::create),
        refs: Refs::None,
        texts: &["to"],
        flags: &[],
    },
    Operation {
        name: "backup restore",
        run: Run::Act(backup::restore),
        refs: Refs::None,
        texts: &["backup", "place"],
        flags: &["accept_loss"],
    },
    Operation {
        name: "backup list",
        run: Run::Read(backup::list),
        refs: Refs::None,
        texts: &[],
        flags: &[],
    },
    Operation {
        name: "backup verify",
        run: Run::Read(backup::verify),
        refs: Refs::One,
        texts: &[],
        flags: &[],
    },
    Operation {
        name: "actor add",
        run: Run::Change(make::actor_add),
        refs: Refs::None,
        texts: &["name", "kind"],
        flags: &["admin"],
    },
    Operation {
        name: "actor edit",
        run: Run::Change(make::actor_edit),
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
        name: "project add",
        run: Run::Change(make::project_add),
        refs: Refs::None,
        texts: &["title", "summary", "parent", "external"],
        flags: &[],
    },
    Operation {
        name: "project edit",
        run: Run::Change(make::project_edit),
        refs: Refs::One,
        texts: &["title", "summary", "parent", "state"],
        flags: &[],
    },
    Operation {
        name: "project list",
        run: Run::Read(show::projects),
        refs: Refs::None,
        texts: &["limit", "after"],
        flags: &["show_restricted"],
    },
    Operation {
        name: "task accept",
        run: Run::Change(make::task_accept),
        refs: Refs::One,
        texts: &["report", "note"],
        flags: &["meets_current"],
    },
    Operation {
        name: "task return",
        run: Run::Change(make::task_return),
        refs: Refs::One,
        texts: &["reason"],
        flags: &[],
    },
    Operation {
        name: "task correct",
        run: Run::Change(make::task_correct),
        refs: Refs::One,
        texts: &["reason"],
        flags: &[],
    },
    Operation {
        name: "run start",
        run: Run::Change(make::run_start),
        refs: Refs::One,
        texts: &[],
        flags: &[],
    },
    Operation {
        name: "run report",
        run: Run::Change(make::run_report),
        refs: Refs::One,
        texts: &[
            "result",
            "summary",
            "body",
            "checked",
            "unchecked",
            "corrects",
            "executor",
            "external",
        ],
        flags: &[],
    },
    Operation {
        name: "run settle",
        run: Run::Change(make::run_settle),
        refs: Refs::One,
        texts: &["to", "reason"],
        flags: &[],
    },
    Operation {
        name: "visibility",
        run: Run::ChangeEach(make::visibility),
        refs: Refs::Many,
        texts: &["external", "reason"],
        flags: &["linked"],
    },
    Operation {
        name: "grant give",
        run: Run::Change(make::grant_give),
        refs: Refs::One,
        texts: &["right", "to", "on_behalf_of"],
        flags: &["may_delegate"],
    },
    Operation {
        name: "grant revoke",
        run: Run::Change(make::grant_revoke),
        refs: Refs::Inside,
        texts: &["grant", "reason"],
        flags: &[],
    },
    Operation {
        name: "grant take-over",
        run: Run::Change(make::grant_take_over),
        refs: Refs::One,
        texts: &[],
        flags: &[],
    },
    Operation {
        name: "grant list",
        run: Run::Read(show::grants),
        refs: Refs::None,
        texts: &["to", "limit", "after"],
        flags: &[],
    },
    Operation {
        name: "resolve",
        run: Run::Read(show::resolve),
        refs: Refs::Many,
        texts: &[],
        flags: &[],
    },
    Operation {
        name: "changes",
        run: Run::Read(show::changes),
        refs: Refs::None,
        texts: &["after", "type", "wait", "limit"],
        flags: &[],
    },
    Operation {
        name: "history",
        run: Run::Read(show::history),
        refs: Refs::One,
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
        run: Run::Change(make::task_add),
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
    Operation {
        name: "task edit",
        run: Run::Change(make::task_edit),
        refs: Refs::One,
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
            "reason",
        ],
        flags: &[],
    },
    Operation {
        name: "task ready",
        run: Run::Change(make::task_ready),
        refs: Refs::One,
        texts: &[],
        flags: &[],
    },
    Operation {
        name: "task take",
        run: Run::Change(make::task_take),
        refs: Refs::One,
        texts: &[],
        flags: &[],
    },
    Operation {
        name: "task check",
        run: Run::Read(show::check),
        refs: Refs::One,
        texts: &[],
        flags: &[],
    },
    Operation {
        name: "task wait",
        run: Run::Change(make::task_wait),
        refs: Refs::One,
        texts: &["kind", "on", "text", "clear"],
        flags: &["blocks"],
    },
    Operation {
        name: "task depend",
        run: Run::Change(make::task_depend),
        refs: Refs::One,
        texts: &["on", "kind", "reason"],
        flags: &["remove"],
    },
    Operation {
        name: "task cancel",
        run: Run::Change(make::task_cancel),
        refs: Refs::One,
        texts: &["reason"],
        flags: &["end_runs"],
    },
    Operation {
        name: "task reopen",
        run: Run::Change(make::task_reopen),
        refs: Refs::One,
        texts: &["reason"],
        flags: &["detach"],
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
