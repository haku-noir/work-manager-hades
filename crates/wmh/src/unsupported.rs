//! まだ扱えない操作と指定の一覧。扱えるようにしたら、ここから外す。

use crate::refusal::Refusal;

/// 約束にあるが、まだ扱えない操作
pub const OPERATIONS: &[&str] = &["list", "find", "diff", "brief", "next", "links"];

/// 扱える操作の、まだ扱えない `--dry-run`
#[derive(Clone, Copy)]
pub enum DryRun {
    /// `init --dry-run`
    Init,
    /// `backup create --dry-run`
    Backup,
    /// `backup restore --dry-run`
    Restore,
    /// `export --dry-run`
    Export,
}

impl From<DryRun> for Refusal {
    fn from(own: DryRun) -> Self {
        let message = match own {
            DryRun::Init => "init の --dry-run は、この版では扱えない",
            DryRun::Backup => "backup create の --dry-run は、この版では扱えない",
            DryRun::Restore => "backup restore の --dry-run は、この版では扱えない",
            DryRun::Export => "export の --dry-run は、この版では扱えない",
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
