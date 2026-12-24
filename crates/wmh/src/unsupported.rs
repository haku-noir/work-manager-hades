//! 扱えない操作と指定。

use crate::refusal::Refusal;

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

/// 知らない操作。渡された語は、文に出さない
pub fn operation() -> Refusal {
    Refusal::new("unsupported", "知らない操作")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use crate::ops;

    /// 約束の操作は、どれも一つずつある
    #[test]
    fn every_operation_is_listed_once() {
        let all = include_str!("../../../contracts/wmh-io/ops.json");
        let all: serde_json::Value = serde_json::from_str(all).unwrap();
        let all = all["ops"].as_array().unwrap().iter();
        let all: BTreeSet<&str> = all.map(|own| own["op"].as_str().unwrap()).collect();
        let listed = ops::OPERATIONS.iter().map(|own| own.name);
        let listed: Vec<&str> = listed.collect();
        assert_eq!(listed.len(), all.len());
        assert_eq!(BTreeSet::from_iter(listed), all);
    }
}
