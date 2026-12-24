//! 同じ対象の、二つの版の違い。

use serde_json::{Value, json};
use wmh_rules::ids::*;
use wmh_rules::refs::Ref;
use wmh_rules::reject::Reason;
use wmh_rules::rows::*;
use wmh_rules::{View, audience_of, caller, readable};
use wmh_store::DbView;

use super::page::{Item, Page, broken};
use super::unified::unified;
use super::{deliver, parse};
use crate::call::Call;
use crate::refusal::Refusal;
use crate::reply::{Reply, reference};
use crate::value_file::ValueFile;

/// 違いだけを、項目ごとに返す。文書の本文は、行ごとの差分にする
pub fn diff(call: &Call) -> Result<Reply, Refusal> {
    let bad = || Refusal::invalid("同じ対象の、版の付いた参照を二つ渡す");
    let refs = call.args.refs();
    let [from, to] = refs[..] else {
        return Err(bad());
    };
    let versioned = |text| match parse(text)? {
        Ref::Wmh(obj, Some(version), None) => Ok((obj, version)),
        _ => Err(bad()),
    };
    let ((on, from), (other, to)) = (versioned(from)?, versioned(to)?);
    if on != other {
        return Err(bad());
    }
    let (given, file, store) = (call.given()?, ValueFile::read(), call.store()?);
    let (reader, items) = store.read(|view| {
        let reader = caller(view, &given)?.reader;
        let object = view.object(on)?.ok_or(Reason::NotFound)?;
        if !readable(view, &object, &reader)? {
            return Err(Reason::Withheld.into());
        }
        for version in [from, to] {
            if !view.has_version(on, version)? {
                return Err(Reason::NotFound.into());
            }
        }
        let mut page = Page::new(view, &reader);
        page.add(&audience_of(view, &object)?);
        let before = fields(&mut page, &object, from)?;
        let after = fields(&mut page, &object, to)?;
        let pairs = before.into_iter().zip(after);
        let changes = pairs.filter(|(before, after)| before != after);
        let changes = changes.map(
            |((name, before), (_, after))| match (name, &before, &after) {
                ("body", Value::String(before), Value::String(after)) => json!({
                    "field": name, "before": null, "after": null,
                    "unified": unified(before, after),
                }),
                _ => json!({"field": name, "before": before, "after": after}),
            },
        );
        let changes: Vec<Value> = changes.collect();
        let [from, to] = [from, to].map(|own| reference(on, Some(own)));
        let mut json = json!({"from": from, "to": to, "changes": changes});
        if !page.hidden.is_empty() {
            json["hidden"] = page.hidden.into();
        }
        // 両方の版の中身を返すので、値も両方について書き足す
        let items = [to, from].map(|own| Item {
            json: json.clone(),
            own,
            values: page.values.clone(),
        });
        Ok::<_, Refusal>((reader, items))
    })?;
    let (mut all, warnings) = deliver(items.into(), &reader, &file);
    let data = all.pop().ok_or_else(broken)?;
    if data["status"] == "unavailable" {
        return Err(Refusal::new(
            "unavailable",
            "会話の値のファイルに書けないので、制限のあるものを返せない",
        ));
    }
    Ok(Reply {
        warnings,
        ..Reply::new(data)
    })
}

type Fields = Vec<(&'static str, Value)>;

/// その版の定義。どちらの版でも、同じ項目を同じ順に返す。送れない文章は、版が違うかを示さずに伏せる
fn fields(page: &mut Page, object: &Object, at: Ver) -> Result<Fields, Refusal> {
    let mut all = Fields::new();
    match object {
        Object::Task(own) => {
            let def = page.task_shown(own, Some(at))?;
            texts(
                page,
                &mut all,
                &[
                    ("purpose", def.purpose),
                    ("scope", def.scope),
                    ("out_of_scope", def.out_of_scope),
                ],
            )?;
            let conditions = page.conditions(&def)?.into_iter();
            let conditions = conditions.map(|mut own| own["text"].take());
            all.push(("conditions", conditions.collect()));
            all.push(("inputs", cited(page, "inputs", &def.inputs)?));
            texts(page, &mut all, &[("integrate_into", def.integrate_into)])?;
        }
        Object::Goal(own) => {
            let def = page.goal_shown(own, Some(at))?;
            texts(
                page,
                &mut all,
                &[
                    ("outcome", def.outcome),
                    ("scope", def.scope),
                    ("out_of_scope", def.out_of_scope),
                ],
            )?;
            all.push(("criteria", criteria(page, page.view, &def)?));
        }
        Object::Question(own) => {
            let def = page.view.question_definition(own.id, at)?;
            let def = def.ok_or_else(broken)?;
            texts(page, &mut all, &[("text", Some(def.text))])?;
            let mut options = Vec::new();
            for own in &def.options {
                let label = page.text("options", Some(own.label))?;
                let text = page.text("options", own.text)?;
                options.push(json!({"label": label, "text": text}));
            }
            all.push(("options", options.into()));
            all.push(("recommended", json!(def.recommended)));
            let reason = ("recommended_reason", def.recommended_reason);
            texts(page, &mut all, &[reason])?;
            all.push(("targets", cited(page, "targets", &def.targets)?));
        }
        Object::Artifact(own) => {
            let row = page.view.artifact_version(own.id, at)?.ok_or_else(broken)?;
            texts(
                page,
                &mut all,
                &[("place", row.place), ("digest", row.digest)],
            )?;
            all.push(("made_from", cited(page, "made_from", &row.made_from)?));
        }
        Object::Doc(own) => {
            let row = page.view.doc_text(own.id, at)?.ok_or_else(broken)?;
            texts(
                page,
                &mut all,
                &[("body", Some(row.body)), ("note", row.note)],
            )?;
        }
        Object::Actor(_) | Object::Project(_) | Object::Run(_) | Object::Report(_) => {
            return Err(broken());
        }
    }
    Ok(all)
}

fn texts(
    page: &mut Page,
    all: &mut Fields,
    own: &[(&'static str, Option<TextId>)],
) -> Result<(), Refusal> {
    for (name, id) in own {
        all.push((name, json!(page.text(name, *id)?)));
    }
    Ok(())
}

fn cited(page: &mut Page, name: &'static str, ids: &[RefId]) -> Result<Value, Refusal> {
    let mut all = Vec::new();
    for id in ids {
        all.extend(page.cited(name, *id)?.map(|own| own.to_string()));
    }
    Ok(all.into())
}

/// 達成条件。同じ条件の直しが分かるように、IDを付ける
fn criteria(page: &mut Page, view: &DbView, def: &GoalDef) -> Result<Value, Refusal> {
    let mut all = Vec::new();
    for (id, revision) in &def.criteria {
        let (text, children) = view.criterion(*id, *revision)?.ok_or_else(broken)?;
        let Some(text) = page.text("criteria", Some(text))? else {
            continue;
        };
        let mut requires = Vec::new();
        for child in children {
            requires.extend(page.link("requires", Some(child))?);
        }
        all.push(json!({"id": id.0.to_string(), "text": text, "requires": requires}));
    }
    Ok(all.into())
}
