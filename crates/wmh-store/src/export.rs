//! すべての内容を、1行に1件のJSONで、一つのファイルに書き出す。形は `docs/export.md` にある。

use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, Row, TransactionBehavior};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use wmh_rules::change::Value as Moved;
use wmh_rules::ids::{OpId, RefId, TextId};
use wmh_rules::refs::{Kind, Obj};
use wmh_rules::{Request, Special, authorize};

use crate::backup::{Making, Met, count, new_id};
use crate::codec::{ai_value, broken, named, number, read_event_value, ulid};
use crate::lock::Lock;
use crate::request::{Key, Record};
use crate::store::sync_folder;
use crate::{ChangeError, DbView, Input, SCHEMA_VERSION, Store, StoreError, Trouble};

/// 書き出しの形の版
const FORMAT: u32 = 1;

/// 書き出す行の種類、元の表、項目。種類と項目の名前は `docs/export.md` に載せ、変えるときは [`FORMAT`] を
/// 上げる。
///
/// 項目は `列>項目の名前:読み方`。名前が列と同じなら省く。読み方は次のどれかで、なければ値のまま。
/// `-列` は、ほかの項目に含まれるか、いつも同じ値の列
///
/// - `flag`（真偽）、`time`（時刻）、`json`、対象の種類の名前（その対象への参照）
/// - `@列`（その列にある種類の対象への参照）、`^列`（履歴の値。文章なら、その列にある）、`ref`（参照の全体）
pub(crate) const KINDS: &[(&str, &str, &str)] = &[
    (
        "text",
        "texts",
        "id of_id>of:@of_kind field body>text ai:json external erasures op_id>op",
    ),
    (
        "ref",
        "refs",
        "id from_id>of:@from_kind role target>to:ref -version -unit -range_from -range_to
         path_text>path spot_text>spot whole_text>whole op_id>op ended_op",
    ),
    (
        "op",
        "acts",
        "seq>no op_id>op by_actor>by:actor decided_by:actor channel source at:time",
    ),
    (
        "event",
        "events",
        "seq>no kind obj_id>of:@obj_kind version field from_value>from:^from_text
         to_value>to:^to_text reason op_id>op",
    ),
    (
        "actor",
        "actors",
        "id>ref:actor kind name admin:flag state rev made_op updated_op",
    ),
    (
        "project",
        "projects",
        "id>ref:project title summary parent:project state rev ai:json external made_op updated_op",
    ),
    ("goal", "goals", "id>ref:goal state assignee:actor <held>"),
    (
        "goal_version",
        "goal_versions",
        "goal:goal version outcome scope out_of_scope op_id>op",
    ),
    (
        "goal_version_criterion",
        "goal_version_criteria",
        "goal:goal version no criterion revision",
    ),
    (
        "criterion",
        "criteria",
        "id revision goal:goal text -of_kind -field op_id>op",
    ),
    (
        "goal_requirement",
        "goal_requirements",
        "goal:goal criterion revision no child:goal",
    ),
    (
        "assessment",
        "assessments",
        "seq>no id goal:goal criterion revision result note op_id>op",
    ),
    (
        "assessment_evidence",
        "assessment_evidence",
        "assessment goal:goal no ref acceptance -from_kind -role",
    ),
    (
        "assessment_child",
        "assessment_children",
        "assessment criterion revision no child:goal achievement",
    ),
    (
        "achievement",
        "achievements",
        "id goal:goal version note op_id>op ended_op end_reason",
    ),
    ("question_group", "question_groups", "id title op_id>op"),
    (
        "question",
        "questions",
        "id>ref:question kind to_actor>to:actor group_id>group state person_only:flag
         deferred_until <held>",
    ),
    (
        "question_version",
        "question_versions",
        "question:question version text recommended recommended_reason op_id>op",
    ),
    (
        "question_option",
        "question_options",
        "question:question version no label text",
    ),
    (
        "question_target",
        "question_targets",
        "question:question version no ref -from_kind -role",
    ),
    (
        "question_link",
        "question_links",
        "question:question on_id>on:@on_kind op_id>op",
    ),
    (
        "answer",
        "answers",
        "seq>no id question:question version kind text op_id>op",
    ),
    (
        "answer_evidence",
        "answer_evidence",
        "answer question:question no ref -from_kind -role",
    ),
    (
        "conclusion",
        "conclusions",
        "id question:question version choice text scope for_old_target:flag on_behalf_of:actor
         op_id>op",
    ),
    (
        "conclusion_evidence",
        "conclusion_evidence",
        "conclusion question:question no ref -from_kind -role",
    ),
    (
        "task",
        "tasks",
        "id>ref:task state assignee:actor parent:task in_review:report <held>",
    ),
    (
        "task_version",
        "task_versions",
        "task:task version purpose scope out_of_scope integrate_into op_id>op",
    ),
    ("condition", "conditions", "id task:task"),
    (
        "task_version_condition",
        "acceptance_conditions",
        "task:task version no id>condition text -of_kind -field",
    ),
    (
        "task_input",
        "task_inputs",
        "task:task version no ref -from_kind -role",
    ),
    (
        "task_dependency",
        "task_dependencies",
        "task:task on_task>on:task into_text>into op_id>op",
    ),
    ("task_goal", "task_goals", "task:task goal:goal op_id>op"),
    (
        "task_wait",
        "task_waits",
        "id task:task question:question text blocks:flag op_id>op ended_op",
    ),
    (
        "run",
        "runs",
        "id>ref:run task:task task_version executor:actor state ended_at:time rev made_op
         updated_op",
    ),
    (
        "report",
        "reports",
        "id>ref:report task:task task_version run:run executor:actor result summary body checked
         unchecked corrects:report state corrected_by:report rev ai:json external returned_op
         return_kind return_reason made_op updated_op",
    ),
    (
        "report_artifact",
        "run_artifacts",
        "report:report no artifact:artifact version",
    ),
    (
        "report_check",
        "report_checks",
        "report:report task:task version>task_version condition result how -of_kind -field",
    ),
    (
        "acceptance",
        "acceptances",
        "id task:task task_version report:report report_version meets_current:flag own_result:flag
         by_entrusted:flag note op_id>op ended_op end_reason",
    ),
    (
        "doc",
        "documents",
        "id>ref:doc state replaced_by:doc <held>",
    ),
    (
        "doc_version",
        "document_versions",
        "doc:doc version body note op_id>op",
    ),
    ("artifact", "artifacts", "id>ref:artifact kind state <held>"),
    (
        "artifact_version",
        "artifact_versions",
        "artifact:artifact version place digest availability made_by:run op_id>op",
    ),
    (
        "artifact_made_from",
        "artifact_made_from",
        "artifact:artifact version no ref -from_kind -role",
    ),
    (
        "integration",
        "integrations",
        "seq>no artifact:artifact version into_text>into integrated -from_kind -role op_id>op",
    ),
    (
        "assignment",
        "assignments",
        "seq>no on_id>on:@on_kind to_actor>to:actor op_id>op",
    ),
    (
        "project_link",
        "project_links",
        "project:project obj_id>on:@obj_kind op_id>op",
    ),
    (
        "grant",
        "grants",
        "id on_id>on:@on_kind power to_actor>to:actor may_delegate:flag on_behalf_of:actor
         op_id>op ended_op end_reason",
    ),
    (
        "own_result_permit",
        "own_result_permits",
        "id task:task to_actor>to:actor op_id>op ended_op end_reason",
    ),
    (
        "entrustment",
        "entrustments",
        "seq>no from_actor>from:actor to_actor>to:actor reason op_id>op",
    ),
    (
        "proxy_review",
        "proxy_reviews",
        "id decision obj_id>of:@obj_kind version record own_result:flag op_id>op ended_op result
         end_reason",
    ),
];

/// 依頼者と決定権者を持つ対象に共通の項目。[`KINDS`] の `<held>` に入る
const HELD: &str = "title summary version used requester:actor owner:actor rev ai:json external
                    made_op updated_op";

/// 値の読み方
#[derive(Clone, Copy)]
pub(crate) enum How {
    /// そのまま
    Own,
    Flag,
    Time,
    Json,
    /// 対象のID
    Obj(Kind),
    /// 対象のID。種類は、その列にある
    Of(&'static str),
    /// 履歴の値。文章のIDは、その列にある
    Moved(&'static str),
    /// 参照の全体
    Ref,
    /// 書き出さない列
    Left,
}

pub(crate) struct Item {
    pub column: &'static str,
    pub name: &'static str,
    pub how: How,
}

/// [`KINDS`] の項目を読む
pub(crate) fn items(all: &'static str) -> Vec<Item> {
    let held = all.split_whitespace().flat_map(|own| match own {
        "<held>" => HELD.split_whitespace().collect(),
        own => vec![own],
    });
    let read = |own: &'static str| {
        if let Some(column) = own.strip_prefix('-') {
            let (name, how) = (column, How::Left);
            return Item { column, name, how };
        }
        let (own, how) = own.split_once(':').unwrap_or((own, ""));
        let (column, name) = own.split_once('>').unwrap_or((own, own));
        let how = match how {
            "" => How::Own,
            "flag" => How::Flag,
            "time" => How::Time,
            "json" => How::Json,
            "ref" => How::Ref,
            how => match (how.strip_prefix('@'), how.strip_prefix('^')) {
                (Some(column), _) => How::Of(column),
                (_, Some(column)) => How::Moved(column),
                _ => How::Obj(Kind::from_name(how).expect("種類の名前")),
            },
        };
        Item { column, name, how }
    };
    held.map(read).collect()
}

/// 書き出した結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exported {
    /// 書き出した内容の時刻。RFC 3339
    pub at: String,
    /// DBの形の版
    pub schema: u32,
    /// 対象の数
    pub objects: u64,
    pub bytes: u64,
    /// ファイルの照合値。16進
    pub sha256: String,
}

impl Store {
    /// すべての内容を `to` に書き出す。今あるファイルには書かない。
    ///
    /// 途中で止まると、書きかけにも本文が残るので、場所を先に記録し、番号の入った別の名前で書く。返事を残す前に
    /// 止まった操作を送り直すと、書き終えたファイルがあれば、それを確かめて返す
    pub fn export(
        &self,
        request: &Request,
        input: &Input,
        to: &str,
    ) -> Result<(Exported, Vec<Trouble>), ChangeError> {
        let (deadline, met) = (self.deadline(), Met::default());
        if !fs::exists(&self.folder).map_err(StoreError::from)? {
            return Err(StoreError::Missing.into());
        }
        let _lock = Lock::acquire(&self.folder.join("lock"), deadline)?;
        let mut conn = self.open_to_write(deadline)?;
        self.finish_erasing(&mut conn, deadline)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let (view, op) = (DbView(&tx), request.op);
        let key = Key::of(&view, request, input);
        if let Some(record) = Record::find(&tx, op)? {
            let own = serde_json::from_str(record.reply(&key?)?).ok();
            let own = own.and_then(|own: Value| read_reply(&own["export"]));
            return Ok((own.ok_or_else(broken)?, Vec::new()));
        }
        let by = authorize(&view, &request.given, request.decided_by, Special::Export)?.id;
        let key = key?;
        self.remove_unfinished_copies();
        let to = self.place_to_export(to)?;
        let own = match fs::symlink_metadata(&to) {
            Ok(_) => read_back(&to, op)?.ok_or(ChangeError::FileExists)?,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let making = Making {
                    tx: &tx,
                    at: request.at,
                    by: Some(by),
                    deadline,
                    met: &met,
                };
                self.write_export(&making, op, &to)?
            }
            Err(error) => return Err(StoreError::from(error).into()),
        };
        let reply = json!({"export": {
            "at": own.at, "schema": own.schema, "objects": own.objects, "bytes": own.bytes,
            "sha256": own.sha256,
        }});
        tx.execute(
            "INSERT INTO requests(op_id, who, input, reply) VALUES (?1, ?2, ?3, ?4)",
            (op.0.to_string(), key.who, key.input, reply.to_string()),
        )
        .map_err(StoreError::from)?;
        tx.commit().map_err(StoreError::from)?;
        Ok((own, met.all()))
    }

    /// 書き出すファイルの、絶対パス
    fn place_to_export(&self, to: &str) -> Result<PathBuf, StoreError> {
        let to = std::path::absolute(to)?;
        let folder = to.parent().filter(|own| own.is_dir());
        let (Some(folder), Some(_)) = (folder, to.file_name()) else {
            return Err(StoreError::Unavailable(
                "書き出すファイルを置くフォルダがない".into(),
            ));
        };
        if fs::canonicalize(folder)?.starts_with(fs::canonicalize(&self.folder)?) {
            return Err(StoreError::Unavailable(
                "DBのフォルダの中には、書き出せない".into(),
            ));
        }
        Ok(to)
    }

    fn write_export(&self, making: &Making, op: OpId, to: &Path) -> Result<Exported, ChangeError> {
        let id = new_id(making.at)?;
        let line = json!({"kind": "export", "id": id.to_string(), "at": number(making.at.0)?,
                          "by": making.by.map(|own| own.0.to_string()),
                          "place": to.to_string_lossy()});
        if !self.tell_elsewhere(making, &line)? {
            let why = "書き出すことを、控えの場所に記録できない";
            return Err(StoreError::Unavailable(why.into()).into());
        }
        #[cfg(test)]
        crate::stop::at("export:told");
        let part = part_of(to, &id.to_string());
        let own = write_file(making, op, &part).and_then(|()| {
            #[cfg(test)]
            crate::stop::at("export:written");
            let own = read_back(&part, op)?;
            let own = own.ok_or(StoreError::Unavailable("書いたものが、読み戻せない".into()))?;
            // 名前を取ってから入れ替える。ほかの道具が同時に作ったファイルを、上書きしない
            File::create_new(to).map_err(|error| match error.kind() {
                ErrorKind::AlreadyExists => ChangeError::FileExists,
                _ => StoreError::from(error).into(),
            })?;
            #[cfg(test)]
            crate::stop::at("export:reserved");
            fs::rename(&part, to).map_err(|error| {
                let _ = fs::remove_file(to);
                StoreError::from(error)
            })?;
            Ok(own)
        });
        if own.is_err() {
            let _ = fs::remove_file(&part);
        }
        let own = own?;
        #[cfg(test)]
        crate::stop::at("export:placed");
        if let Some(folder) = to.parent() {
            sync_folder(folder).map_err(StoreError::from)?;
        }
        // 書けなくても、書き出しは済んでいる。次に片付けるときに、もう一度見るだけ
        let line = json!({"kind": "exported", "id": id.to_string()});
        self.tell_elsewhere(making, &line)?;
        Ok(own)
    }
}

/// 書いている途中のファイル
pub(crate) fn part_of(to: &Path, id: &str) -> PathBuf {
    let mut own = to.as_os_str().to_owned();
    own.push(format!(".{id}.part"));
    own.into()
}

fn read_reply(own: &Value) -> Option<Exported> {
    Some(Exported {
        at: own["at"].as_str()?.into(),
        schema: own["schema"].as_u64()?.try_into().ok()?,
        objects: own["objects"].as_u64()?,
        bytes: own["bytes"].as_u64()?,
        sha256: own["sha256"].as_str()?.into(),
    })
}

/// 見出し、内容、終わりの行を書き、記憶装置に届ける
fn write_file(making: &Making, op: OpId, part: &Path) -> Result<(), ChangeError> {
    let mut file = BufWriter::new(File::create_new(part).map_err(StoreError::from)?);
    #[cfg(test)]
    crate::stop::at("export:created");
    let view = DbView(making.tx);
    let time = number(making.at.0)?;
    let sql = format!("SELECT {}", time_text("?1"));
    let at: String = making
        .tx
        .query_row(&sql, [time], |row| row.get(0))
        .map_err(StoreError::from)?;
    let by = making.by.map(|own| Obj::from(own).to_string());
    let head = [
        ("format", json!(FORMAT)),
        ("schema", json!(SCHEMA_VERSION)),
        ("position", json!(view.position()?.to_string())),
        ("objects", json!(count(making.tx)?)),
        ("at", json!(at)),
        ("by", json!(by)),
        ("op", json!(op.0.to_string())),
    ];
    let mut lines = 2_u64;
    let mut put = |own: String| file.write_all(own.as_bytes()).map_err(StoreError::from);
    put(line("export", head))?;
    for (kind, table, all) in KINDS {
        lines += each_row(making.tx, table, &items(all), |own| put(line(kind, own)))?;
    }
    put(line("end", [("lines", json!(lines))]))?;
    let file = file
        .into_inner()
        .map_err(|error| StoreError::from(error.into_error()))?;
    file.sync_all().map_err(StoreError::from)?;
    Ok(())
}

/// 1行。項目は、渡した順に並べる
fn line<'a>(kind: &str, all: impl IntoIterator<Item = (&'a str, Value)>) -> String {
    let mut own = format!("{{\"type\":{}", json!(kind));
    for (name, value) in all {
        own += &format!(",{}:{value}", json!(name));
    }
    own + "}\n"
}

/// 表の行を、決まった順に渡し、数を返す
fn each_row(
    conn: &Connection,
    table: &str,
    items: &[Item],
    mut put: impl FnMut(Vec<(&'static str, Value)>) -> Result<(), StoreError>,
) -> Result<u64, StoreError> {
    let sql = "SELECT group_concat(name, ', ') FROM
               (SELECT name FROM pragma_table_info(?1) WHERE pk > 0 ORDER BY pk)";
    let order: String = conn.query_row(sql, [table], |row| row.get(0))?;
    let times = items.iter().filter(|own| matches!(own.how, How::Time));
    let times: String = times
        .map(|own| format!(", {} AS {}_time", time_text(own.column), own.column))
        .collect();
    let mut query = conn.prepare(&format!("SELECT *{times} FROM {table} ORDER BY {order}"))?;
    let (mut rows, mut count) = (query.query([])?, 0);
    while let Some(row) = rows.next()? {
        let all = items.iter().filter(|own| !matches!(own.how, How::Left));
        let all = all.map(|own| Ok::<_, StoreError>((own.name, value(conn, row, own)?)));
        put(all.collect::<Result<_, _>>()?)?;
        count += 1;
    }
    Ok(count)
}

fn value(conn: &Connection, row: &Row, item: &Item) -> Result<Value, StoreError> {
    let raw = |column: &str| match row.get_ref(column)? {
        ValueRef::Null => Ok(Value::Null),
        ValueRef::Integer(own) => Ok(own.into()),
        ValueRef::Text(own) => Ok(std::str::from_utf8(own).map_err(|_| broken())?.into()),
        _ => Err(broken()),
    };
    let own = raw(item.column)?;
    let obj = |kind| -> Result<Value, StoreError> {
        let id = ulid(row, item.column)?;
        Ok(Obj { kind, id }.to_string().into())
    };
    Ok(match item.how {
        How::Ref => {
            let view = DbView(conn);
            let own = view.ever_reference(RefId(ulid(row, "id")?))?;
            let (.., own) = own.ok_or_else(broken)?;
            let mut lost = Ok(());
            let own = own.map(|id| {
                let own = view.text(id).and_then(|own| own.ok_or_else(broken));
                own.map(|own| own.body).unwrap_or_else(|error| {
                    lost = Err(error);
                    String::new()
                })
            });
            lost?;
            own.to_string().into()
        }
        How::Moved(text) => {
            let kind = named(row, "obj_kind", Kind::from_name)?;
            moved(read_event_value(row, kind, item.column, text)?)
        }
        _ if own.is_null() => own,
        How::Own | How::Left => own,
        How::Flag => (own.as_i64().ok_or_else(broken)? != 0).into(),
        How::Time => match raw(&format!("{}_time", item.column))? {
            Value::Null => return Err(broken()),
            own => own,
        },
        How::Json => {
            serde_json::from_str(own.as_str().ok_or_else(broken)?).map_err(|_| broken())?
        }
        How::Obj(kind) => obj(kind)?,
        How::Of(column) => obj(named(row, column, Kind::from_name)?)?,
    })
}

/// 履歴の前か後の値。項目の名前が、値の種類を示す
fn moved(own: Option<Moved>) -> Value {
    match own {
        None => Value::Null,
        Some(Moved::State(own)) => json!({"state": own.name()}),
        Some(Moved::Version(own)) => json!({"version": own.number()}),
        Some(Moved::Text(TextId(own))) => json!({"text": own.to_string()}),
        Some(Moved::Obj(own)) => json!({"ref": own.to_string()}),
        Some(Moved::Audience(own)) => {
            json!({"ai": ai_value(&own.ai), "external": own.external.name()})
        }
        Some(Moved::Flag(own)) => json!({"flag": own}),
        Some(Moved::Record(own)) => json!({"record": own.to_string()}),
    }
}

/// ミリ秒の時刻を、UTCのRFC 3339にする式
fn time_text(own: &str) -> String {
    format!(
        "replace(datetime({own} / 1000, 'unixepoch'), ' ', 'T') || printf('.%03dZ', {own} % 1000)"
    )
}

/// この操作が書き終えたファイルなら、中身を確かめて、返事を作る。ほかのファイルなら `None`
fn read_back(path: &Path, op: OpId) -> Result<Option<Exported>, StoreError> {
    if !path.is_file() {
        return Ok(None);
    }
    let mut file = BufReader::new(File::open(path)?);
    let (mut sum, mut bytes, mut lines) = (Sha256::new(), 0, 0);
    let (mut own, mut head, mut last) = (Vec::new(), None, Value::Null);
    while file.read_until(b'\n', &mut own)? > 0 {
        sum.update(&own);
        (bytes, lines) = (bytes + own.len() as u64, lines + 1);
        if head.is_none() {
            let value: Value = serde_json::from_slice(&own).unwrap_or_default();
            if value["type"] != "export" || value["op"] != op.0.to_string() {
                return Ok(None);
            }
            head = Some(value);
        }
        if own.starts_with(b"{\"type\":\"end\"") && own.ends_with(b"\n") {
            last = serde_json::from_slice(&own).unwrap_or_default();
        }
        own.clear();
    }
    let head = head.filter(|_| last["lines"] == lines);
    let sha256 = sum.finalize().into_iter().map(|own| format!("{own:02x}"));
    let sha256: String = sha256.collect();
    Ok(head.and_then(|mut own| {
        (own["bytes"], own["sha256"]) = (bytes.into(), sha256.into());
        read_reply(&own)
    }))
}
