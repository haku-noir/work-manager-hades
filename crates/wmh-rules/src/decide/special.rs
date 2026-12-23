//! 判断の結果を対象に残さない、人だけの操作（WMH-41）。

use super::*;

/// 保存の側が行う操作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Special<'a> {
    /// 決まった場所へ、控えを作る。登録済みなら、誰でもできる。
    Backup,
    /// 控えを、ほかの場所へ書く。
    BackupElsewhere,
    /// すべての本文を書き出す。
    Export,
    /// 控えから戻す。
    Restore,
    /// 本文を消す。`authors` は、消す文章を書いた人のすべて。空なら、消すものがないので断る。
    Redact { authors: &'a [ActorId] },
}

/// 操作してよいかを確かめ、操作する人を返す。
///
/// 控えから戻すときに今のDBが読めなければ、控えの方を `view` に渡す。
pub fn authorize<V: View>(
    view: &V,
    given: &Given,
    decided_by: Option<ActorId>,
    special: Special,
) -> Result<Actor, Stop<V::Error>> {
    let by = caller(view, given)?.actor;
    let by = by.ok_or_else(|| Reason::Missing(Input::As).stop())?;
    let own = decided_by.is_none_or(|id| id == by.id);
    if special == Special::Backup {
        return match own {
            true => Ok(by),
            false => Err(Reason::ProxyNotAllowed.stop()),
        };
    }
    if by.kind != ActorKind::Person || !own {
        return Err(match special {
            Special::Redact { .. } => Reason::NeedsPerson,
            Special::BackupElsewhere => Reason::NeedsPersonToCopy,
            _ => Reason::NeedsPersonForAll,
        }
        .stop());
    }
    if matches!(special, Special::Redact { authors: [] }) {
        return Err(Reason::NothingToErase.stop());
    }
    let allowed = match special {
        Special::Restore => by.is_admin(),
        Special::Redact { authors } => by.is_admin() || authors.iter().all(|own| *own == by.id),
        _ => true,
    };
    match allowed {
        true => Ok(by),
        false => Err(Reason::NotAdmin.stop()),
    }
}
