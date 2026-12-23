//! まだ扱えない操作と指定の一覧。扱えるようにしたら、ここから外す。

use wmh_rules::refs::Kind;

use crate::refusal::Refusal;

/// 約束にあるが、まだ扱えない操作
pub const OPERATIONS: &[&str] = &[
    "resolve",
    "list",
    "find",
    "history",
    "diff",
    "brief",
    "inbox",
    "next",
    "task check",
    "links",
    "backup list",
    "backup verify",
    "changes",
    "project list",
    "grant list",
    "project add",
    "project edit",
    "visibility",
    "backup create",
    "backup restore",
    "export",
    "goal add",
    "goal edit",
    "goal start",
    "goal require",
    "goal assess",
    "goal achieve",
    "goal abandon",
    "goal reopen",
    "question ask",
    "question edit",
    "question answer",
    "question conclude",
    "question defer",
    "question withdraw",
    "question reopen",
    "task edit",
    "task ready",
    "task take",
    "task wait",
    "task depend",
    "task accept",
    "task return",
    "task correct",
    "task cancel",
    "task reopen",
    "run start",
    "run report",
    "run settle",
    "artifact add",
    "artifact version",
    "artifact integrated",
    "doc add",
    "doc revise",
    "grant give",
    "grant take-over",
    "grant revoke",
    "link add",
    "link remove",
    "review",
    "redact",
];

/// 扱える操作の、まだ扱えない指定
#[derive(Clone, Copy)]
pub enum Part {
    /// `init --dry-run`
    InitDryRun,
    /// `task add` の `start`
    TaskStart,
    /// Actor、Project、Taskのほかを `show` で開く
    ShowKind(Kind),
    /// 実行、依存、待つ理由のどれかがあるTaskを `show` で開く
    TaskWithRuns,
}

impl From<Part> for Refusal {
    fn from(part: Part) -> Self {
        let message = match part {
            Part::InitDryRun => "init の --dry-run は、この版では扱えない".into(),
            Part::TaskStart => "task add の start は、この版では扱えない".into(),
            Part::ShowKind(kind) => format!("{} を開くことは、この版では扱えない", kind.name()),
            Part::TaskWithRuns => {
                "実行、依存、待つ理由のあるTaskを開くことは、この版では扱えない".into()
            }
        };
        Self::new("unsupported", message)
    }
}

/// 知っているが、まだ扱えない操作か、知らない操作
pub fn operation(words: &[&str]) -> Refusal {
    let known = OPERATIONS.iter().find(|name| {
        let name: Vec<&str> = name.split(' ').collect();
        words.starts_with(&name)
    });
    // 知らない語は、渡された値なので、文に出さない
    let message = match known {
        Some(name) => format!("{name} は、この版では扱えない"),
        None => "知らない操作".into(),
    };
    Refusal::new("unsupported", message)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::ops;

    /// 約束の操作は、扱えるか、まだ扱えないかの、ちょうど一方にある
    #[test]
    fn every_operation_is_listed_once() {
        let all = include_str!("../../../contracts/wmh-io/ops.json");
        let all: serde_json::Value = serde_json::from_str(all).unwrap();
        let all = all["ops"].as_array().unwrap().iter();
        let all: BTreeSet<&str> = all.map(|own| own["op"].as_str().unwrap()).collect();
        let listed = ops::OPERATIONS.iter().map(|own| own.name);
        let listed: Vec<&str> = listed.chain(OPERATIONS.iter().copied()).collect();
        assert_eq!(listed.len(), all.len());
        assert_eq!(BTreeSet::from_iter(listed), all);
    }
}
