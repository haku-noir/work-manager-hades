//! 文章を、誰に示してよいか。示すときも、元にして書くものの値を決めるときも、[`text_value`] だけで決める
//! （WMH-17、26）。

use alloc::vec::Vec;

use crate::{
    audience::Audience,
    change::Field,
    ids::TextId,
    refs::Kind,
    reject::Stop,
    view::{TextAudience, View, audience_of, find, question},
};

/// 文章を示すときに、それを書いた対象のほかに、読める必要のある対象。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Needs {
    Nothing,
    /// 文字を含む参照の、相手。WMHの対象でなければ、ない。発端は、相手を開けなくても示すので、ない。
    Target,
    /// 待つ問い。外部の都合なら、ない。
    Question,
    /// 取り込んだ後の版の、対象。
    Integrated,
    /// 組の問いのすべて。
    Group,
}

/// 文章を指す、保存の列。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextColumn {
    /// `表.列`。
    pub column: &'static str,
    /// 指す文章を書いてある対象の種類。
    pub of: &'static [Kind],
    pub fields: &'static [Field],
    /// なければ、履歴のように、ほかの列と同じ文章を指す。その文章の決め方は、ほかの列の行に従う。
    pub needs: Option<Needs>,
}

const ANY: &[Kind] = Kind::ALL;

const fn row(
    column: &'static str,
    of: &'static [Kind],
    fields: &'static [Field],
    needs: Needs,
) -> TextColumn {
    TextColumn {
        column,
        of,
        fields,
        needs: Some(needs),
    }
}

/// 書いた対象だけを読めればよい列。
const fn own(column: &'static str, of: &'static [Kind], fields: &'static [Field]) -> TextColumn {
    row(column, of, fields, Needs::Nothing)
}

const fn same(column: &'static str) -> TextColumn {
    TextColumn {
        column,
        of: ANY,
        fields: Field::ALL,
        needs: None,
    }
}

/// 文章を指す列のすべて。保存の側の試験が、表の作りと照らす。
pub const TEXT_COLUMNS: &[TextColumn] = &[
    row("refs.path_text", ANY, &[Field::Reference], Needs::Target),
    row("refs.spot_text", ANY, &[Field::Reference], Needs::Target),
    row("refs.whole_text", ANY, &[Field::Reference], Needs::Target),
    row(
        "task_waits.text",
        &[Kind::Task],
        &[Field::Wait],
        Needs::Question,
    ),
    row(
        "integrations.into_text",
        &[Kind::Artifact],
        &[Field::IntegrateInto],
        Needs::Integrated,
    ),
    row(
        "question_groups.title",
        &[Kind::Question],
        &[Field::GroupTitle],
        Needs::Group,
    ),
    same("events.from_text"),
    same("events.to_text"),
    own("events.reason", ANY, &[Field::Reason]),
    own("actors.name", &[Kind::Actor], &[Field::Name]),
    own("projects.title", &[Kind::Project], &[Field::Title]),
    own("projects.summary", &[Kind::Project], &[Field::Summary]),
    own("proxy_reviews.end_reason", ANY, &[Field::Reason]),
    own("goals.title", &[Kind::Goal], &[Field::Title]),
    own("goals.summary", &[Kind::Goal], &[Field::Summary]),
    own("goal_versions.outcome", &[Kind::Goal], &[Field::Outcome]),
    own("goal_versions.scope", &[Kind::Goal], &[Field::Scope]),
    own(
        "goal_versions.out_of_scope",
        &[Kind::Goal],
        &[Field::OutOfScope],
    ),
    own("criteria.text", &[Kind::Goal], &[Field::Criterion]),
    own("assessments.note", &[Kind::Goal], &[Field::Note]),
    own("achievements.note", &[Kind::Goal], &[Field::Note]),
    own("achievements.end_reason", &[Kind::Goal], &[Field::Reason]),
    own("questions.title", &[Kind::Question], &[Field::Title]),
    own("questions.summary", &[Kind::Question], &[Field::Summary]),
    own(
        "questions.deferred_until",
        &[Kind::Question],
        &[Field::DeferredUntil],
    ),
    own(
        "question_versions.text",
        &[Kind::Question],
        &[Field::QuestionText],
    ),
    own(
        "question_versions.recommended_reason",
        &[Kind::Question],
        &[Field::RecommendedReason],
    ),
    own(
        "question_options.label",
        &[Kind::Question],
        &[Field::OptionLabel],
    ),
    own(
        "question_options.text",
        &[Kind::Question],
        &[Field::OptionText],
    ),
    own("answers.text", &[Kind::Question], &[Field::Answer]),
    own("conclusions.text", &[Kind::Question], &[Field::Conclusion]),
    own(
        "conclusions.scope",
        &[Kind::Question],
        &[Field::ConclusionScope],
    ),
    own("tasks.title", &[Kind::Task], &[Field::Title]),
    own("tasks.summary", &[Kind::Task], &[Field::Summary]),
    own("task_versions.purpose", &[Kind::Task], &[Field::Purpose]),
    own("task_versions.scope", &[Kind::Task], &[Field::Scope]),
    own(
        "task_versions.out_of_scope",
        &[Kind::Task],
        &[Field::OutOfScope],
    ),
    own(
        "task_versions.integrate_into",
        &[Kind::Task],
        &[Field::IntegrateInto],
    ),
    own(
        "acceptance_conditions.text",
        &[Kind::Task],
        &[Field::Condition],
    ),
    own(
        "task_dependencies.into_text",
        &[Kind::Task],
        &[Field::IntegrateInto],
    ),
    own("reports.summary", &[Kind::Report], &[Field::Summary]),
    own("reports.body", &[Kind::Report], &[Field::Body]),
    own("reports.checked", &[Kind::Report], &[Field::Checked]),
    own("reports.unchecked", &[Kind::Report], &[Field::Unchecked]),
    own("report_checks.how", &[Kind::Report], &[Field::How]),
    own("reports.return_reason", &[Kind::Report], &[Field::Reason]),
    own("acceptances.note", &[Kind::Report], &[Field::Note]),
    own("acceptances.end_reason", &[Kind::Report], &[Field::Reason]),
    own("documents.title", &[Kind::Doc], &[Field::Title]),
    own("documents.summary", &[Kind::Doc], &[Field::Summary]),
    own("document_versions.body", &[Kind::Doc], &[Field::Body]),
    own("document_versions.note", &[Kind::Doc], &[Field::Note]),
    own("artifacts.title", &[Kind::Artifact], &[Field::Title]),
    own("artifacts.summary", &[Kind::Artifact], &[Field::Summary]),
    own("artifacts.kind", &[Kind::Artifact], &[Field::ArtifactKind]),
    own(
        "artifact_versions.place",
        &[Kind::Artifact],
        &[Field::Place],
    ),
    own(
        "artifact_versions.digest",
        &[Kind::Artifact],
        &[Field::Digest],
    ),
    own(
        "grants.end_reason",
        &[Kind::Goal, Kind::Task, Kind::Doc],
        &[Field::Reason],
    ),
    own(
        "own_result_permits.end_reason",
        &[Kind::Task],
        &[Field::Reason],
    ),
];

/// `of` に書いた、項目 `field` の文章の決め方。一覧になければ `None`。
pub(crate) fn needs(of: Kind, field: Field) -> Option<Needs> {
    let mut rows = TEXT_COLUMNS.iter().filter(|own| own.needs.is_some());
    let own = rows.find(|own| own.of.contains(&of) && own.fields.contains(&field));
    own.and_then(|own| own.needs)
}

/// 文章を示してよい相手。文章だけの値と、書いた対象、一緒に読める必要のある対象の値の、すべてを合わせる。
pub fn text_value<V: View>(view: &V, id: TextId) -> Result<Audience, Stop<V::Error>> {
    let mut value = match view.text_audience(id)? {
        TextAudience::Missing => return Err(Stop::Broken("示す文章がない")),
        TextAudience::Follows => Audience::unrestricted(),
        TextAudience::Own(own) => own,
    };
    let (of, field) = view.written(id)?.ok_or(Stop::Broken("示す文章がない"))?;
    let needs = needs(of.kind, field).ok_or(Stop::Broken("一覧にない種類の文章"))?;
    let mut all = Vec::from([of]);
    match needs {
        Needs::Nothing => {}
        Needs::Target | Needs::Question | Needs::Integrated => all.extend(view.needed(id, needs)?),
        Needs::Group => {
            let own = question(view, crate::ids::QuestionId(of.id))?;
            let group = own.and_then(|own| own.group);
            let group = group.ok_or(Stop::Broken("組の題に、組がない"))?;
            let (_, questions) = view.group(group)?.ok_or(Stop::Broken("組がない"))?;
            all.extend(questions.into_iter().map(crate::refs::Obj::from));
        }
    }
    for obj in all {
        let own = find(view, obj)?.ok_or(Stop::Broken("文章と一緒に読む対象がない"))?;
        value = value.strictest(&audience_of(view, &own)?);
    }
    Ok(value)
}

#[cfg(test)]
mod tests;
