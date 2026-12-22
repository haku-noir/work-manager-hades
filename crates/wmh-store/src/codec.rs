//! 規則の型と、表の値との変換。どの値にも、人が書いた文章は入らない。

use std::collections::BTreeMap;

use rusqlite::Row;
use serde_json::{Value as Json, json};
use wmh_rules::change::{Item, State, Value, Warning, WarningCode};
use wmh_rules::ids::{Rev, Ulid, Ver};
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::rows::{
    Availability, DocState, GoalState, Life, QuestionState, ReportState, RunState, TaskState,
};
use wmh_rules::{Ai, Audience, External, Permission, Provider};

use crate::{Reply, StoreError};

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

pub(crate) fn ai_text(ai: &Ai) -> Result<String, StoreError> {
    let mut except = BTreeMap::new();
    for (provider, own) in ai.exceptions() {
        let name = provider.as_str();
        let known = |b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_');
        if !(1..=32).contains(&name.len()) || !name.bytes().all(known) {
            return Err(StoreError::Internal("使えないプロバイダの名前".into()));
        }
        except.insert(name, own.name());
    }
    Ok(json!({"all": ai.all().name(), "except": except}).to_string())
}

fn read_ai(text: &str) -> Option<Ai> {
    let value: Json = serde_json::from_str(text).ok()?;
    let own = |value: &Json| Permission::from_name(value.as_str()?);
    let mut except = BTreeMap::new();
    for (name, value) in value["except"].as_object()? {
        except.insert(Provider::new(name), own(value)?);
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
pub(crate) fn event_value(
    value: Option<&Value>,
) -> Result<(Option<String>, Option<String>), StoreError> {
    let own = match value {
        None => return Ok((None, None)),
        Some(Value::Text(id)) => return Ok((None, Some(id.0.to_string()))),
        Some(Value::State(state)) => format!("state:{}", state.name()),
        Some(Value::Version(version)) => format!("version:{}", version.number()),
        Some(Value::Obj(obj)) => format!("obj:{obj}"),
        Some(Value::Audience(own)) => {
            format!("audience:{}:{}", own.external.name(), ai_text(&own.ai)?)
        }
        Some(Value::Flag(own)) => format!("flag:{own}"),
    };
    Ok((Some(own), None))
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
    json!({
        "items": reply.items.iter().map(item).collect::<Vec<_>>(),
        "withheld": reply.withheld,
        "grant": reply.grant.map(|id| id.to_string()),
        "warnings": reply.warnings.iter().map(warning).collect::<Vec<_>>(),
    })
    .to_string()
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
        withheld: small(&value["withheld"])?,
        grant: match &value["grant"] {
            Json::Null => None,
            id => Some(Ulid::parse(id.as_str()?)?),
        },
        warnings: value["warnings"]
            .as_array()?
            .iter()
            .map(warning)
            .collect::<Option<_>>()?,
    })
}
