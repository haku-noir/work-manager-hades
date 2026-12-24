//! 規則の型と、表の値との変換。どの値にも、人が書いた文章は入らない。

use std::collections::BTreeMap;

use rusqlite::Row;
use serde_json::{Value as Json, json};
use wmh_rules::change::{Item, State, Value, Warning, WarningCode};
use wmh_rules::ids::{Rev, TextId, Ulid, Ver};
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::rows::{
    Availability, DocState, GoalState, Life, QuestionState, ReportState, RunState, TaskState,
};
use wmh_rules::{Ai, Audience, External, Permission, Provider};

use crate::{CosmosFile, Reply, StoreError};

/// 保存の値が、決まった形でない
pub(crate) fn broken() -> StoreError {
    StoreError::Internal("保存の値の形が違う".into())
}

pub(crate) fn number(value: u64) -> Result<i64, StoreError> {
    let too_big = |_| StoreError::Internal("大きすぎる数".into());
    i64::try_from(value).map_err(too_big)
}

pub(crate) fn ulid(row: &Row, column: &str) -> Result<Ulid, StoreError> {
    optional_ulid(row, column)?.ok_or_else(broken)
}

pub(crate) fn optional_ulid(row: &Row, column: &str) -> Result<Option<Ulid>, StoreError> {
    let text: Option<String> = row.get(column)?;
    text.map(|text| Ulid::parse(&text).ok_or_else(broken))
        .transpose()
}

/// 決まった名前の列
pub(crate) fn named<T>(
    row: &Row,
    column: &str,
    parse: fn(&str) -> Option<T>,
) -> Result<T, StoreError> {
    let name: String = row.get(column)?;
    parse(&name).ok_or_else(broken)
}

pub(crate) fn ai_text(ai: &Ai) -> String {
    ai_value(ai).to_string()
}

pub(crate) fn ai_value(ai: &Ai) -> Json {
    let except = ai
        .exceptions()
        .map(|(name, own)| (name.as_str(), own.name()));
    json!({"all": ai.all().name(), "except": except.collect::<BTreeMap<_, _>>()})
}

fn read_ai(text: &str) -> Option<Ai> {
    read_ai_value(&serde_json::from_str(text).ok()?)
}

pub(crate) fn read_ai_value(value: &Json) -> Option<Ai> {
    let own = |value: &Json| Permission::from_name(value.as_str()?);
    let mut except = BTreeMap::new();
    for (name, value) in value["except"].as_object()? {
        except.insert(Provider::parse(name)?, own(value)?);
    }
    Some(Ai::new(own(&value["all"])?, except))
}

/// `ai` と `external` の列。どちらもなければ `None`
pub(crate) fn audience(row: &Row) -> Result<Option<Audience>, StoreError> {
    let columns: (Option<String>, Option<String>) = (row.get("ai")?, row.get("external")?);
    match columns {
        (None, None) => Ok(None),
        (Some(ai), Some(external)) => {
            let ai = read_ai(&ai).ok_or_else(broken)?;
            let external = External::from_name(&external).ok_or_else(broken)?;
            Ok(Some(Audience { ai, external }))
        }
        _ => Err(broken()),
    }
}

/// 履歴の前か後の値を、種類を付けた値と、`texts` のIDに分ける
pub(crate) fn event_value(value: Option<&Value>) -> (Option<String>, Option<String>) {
    let own = match value {
        None => return (None, None),
        Some(Value::Text(id)) => return (None, Some(id.0.to_string())),
        Some(Value::State(state)) => format!("state:{}", state.name()),
        Some(Value::Version(version)) => format!("version:{}", version.number()),
        Some(Value::Obj(obj)) => format!("obj:{obj}"),
        Some(Value::Audience(own)) => {
            format!("audience:{}:{}", own.external.name(), ai_text(&own.ai))
        }
        Some(Value::Flag(own)) => format!("flag:{own}"),
        Some(Value::Record(id)) => format!("record:{id}"),
    };
    (Some(own), None)
}

/// `event_value` で分けたものを戻す。`kind` は、履歴の対象の種類
pub(crate) fn read_event_value(
    row: &Row,
    kind: Kind,
    value: &str,
    text: &str,
) -> Result<Option<Value>, StoreError> {
    if let Some(id) = optional_ulid(row, text)? {
        return Ok(Some(Value::Text(TextId(id))));
    }
    let own: Option<String> = row.get(value)?;
    own.map(|own| read_tagged(kind, &own).ok_or_else(broken))
        .transpose()
}

pub(crate) fn read_tagged(kind: Kind, own: &str) -> Option<Value> {
    let (tag, own) = own.split_once(':')?;
    Some(match tag {
        "state" => Value::State(read_state(kind, own)?),
        "version" => Value::Version(Ver::new(own.parse().ok()?)?),
        "obj" => Value::Obj(read_about(&own.into())?.0),
        "audience" => {
            let (external, ai) = own.split_once(':')?;
            let (external, ai) = (External::from_name(external)?, read_ai(ai)?);
            Value::Audience(Audience { ai, external })
        }
        "flag" => Value::Flag(own.parse().ok()?),
        "record" => Value::Record(Ulid::parse(own)?),
        _ => return None,
    })
}

fn read_state(kind: Kind, name: &str) -> Option<State> {
    Some(match kind {
        Kind::Project | Kind::Actor => State::Life(Life::from_name(name)?),
        Kind::Goal => State::Goal(GoalState::from_name(name)?),
        Kind::Question => State::Question(QuestionState::from_name(name)?),
        Kind::Task => State::Task(TaskState::from_name(name)?),
        Kind::Run => State::Run(RunState::from_name(name)?),
        Kind::Report => State::Report(ReportState::from_name(name)?),
        Kind::Artifact => State::Artifact(Availability::from_name(name)?),
        Kind::Doc => State::Doc(DocState::from_name(name)?),
    })
}

fn about(obj: Obj, version: Option<Ver>) -> String {
    Ref::<String>::Wmh(obj, version, None).to_string()
}

fn read_about(value: &Json) -> Option<(Obj, Option<Ver>)> {
    match Ref::parse(value.as_str()?)? {
        Ref::Wmh(obj, version, None) => Some((obj, version)),
        _ => None,
    }
}

/// `requests` に残す返事
pub(crate) fn reply_text(reply: &Reply) -> String {
    let item = |own: &Item| {
        json!({"ref": about(own.obj, own.version), "state": own.state.name(),
               "rev": own.rev.0, "made": own.made})
    };
    let warning = |own: &Warning| json!({"code": own.code.name(), "ref": own.obj.map(|(obj, version)| about(obj, version))});
    let mut text = json!({
        "items": reply.items.iter().map(item).collect::<Vec<_>>(),
        "grant": reply.grant.map(|id| id.to_string()),
        "warnings": reply.warnings.iter().map(warning).collect::<Vec<_>>(),
    });
    if let Some(settings) = reply.settings {
        text["settings"] = settings.name().into();
    }
    text.to_string()
}

pub(crate) fn read_reply(text: &str) -> Option<Reply> {
    let small = |value: &Json| u32::try_from(value.as_u64()?).ok();
    let item = |own: &Json| {
        let (obj, version) = read_about(&own["ref"])?;
        Some(Item {
            obj,
            state: read_state(obj.kind, own["state"].as_str()?)?,
            version,
            rev: Rev(small(&own["rev"])?),
            made: own["made"].as_bool()?,
        })
    };
    let warning = |own: &Json| {
        let obj = match &own["ref"] {
            Json::Null => None,
            value => Some(read_about(value)?),
        };
        let code = WarningCode::from_name(own["code"].as_str()?)?;
        Some(Warning { code, obj })
    };
    let value: Json = serde_json::from_str(text).ok()?;
    Some(Reply {
        items: value["items"]
            .as_array()?
            .iter()
            .map(item)
            .collect::<Option<_>>()?,
        grant: match &value["grant"] {
            Json::Null => None,
            id => Some(Ulid::parse(id.as_str()?)?),
        },
        troubles: Vec::new(),
        warnings: value["warnings"]
            .as_array()?
            .iter()
            .map(warning)
            .collect::<Option<_>>()?,
        settings: match value.get("settings") {
            None => None,
            Some(own) => Some(CosmosFile::from_name(own.as_str()?)?),
        },
    })
}
