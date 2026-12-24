//! 参照。`<製品>:<種類>/<ID>[@<版>][#<箇所>]` の形を、文字と、それ以外に分けて持つ。
//!
//! 文字は `T` で持つ。入出力では `String`、`refs` の表では `texts` を指す `TextId` になる。

use alloc::string::String;
use core::fmt;

use crate::{ids::*, names::names};

names! {
    /// WMHの対象の種類。
    Kind {
        Project = "project",
        Actor = "actor",
        Goal = "goal",
        Question = "question",
        Task = "task",
        Run = "run",
        Report = "report",
        Artifact = "artifact",
        Doc = "doc",
    }
    /// ほかの製品の対象の種類。
    Foreign {
        KbpSource = "kbp:source",
        KbpKnowledge = "kbp:knowledge",
        KbpProposal = "kbp:proposal",
        KbpEntry = "kbp:entry",
        AczThread = "acz:thread",
        AczMessage = "acz:message",
        AczProfile = "acz:profile",
        AczWorkspace = "acz:workspace",
    }
    /// 数だけで書ける箇所。
    Unit {
        Turn = "turn",
        Line = "line",
        Page = "page",
        /// 秒。数はミリ秒で持つ。
        Time = "t",
    }
}

/// WMHの対象。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Obj {
    pub kind: Kind,
    pub id: Ulid,
}

macro_rules! objects {
    ($($id:ident => $kind:ident,)+) => {$(
        impl From<$id> for Obj {
            fn from(id: $id) -> Self {
                Self { kind: Kind::$kind, id: id.0 }
            }
        }
    )+};
}

objects! {
    ProjectId => Project,
    ActorId => Actor,
    GoalId => Goal,
    QuestionId => Question,
    TaskId => Task,
    RunId => Run,
    ReportId => Report,
    ArtifactId => Artifact,
    DocId => Doc,
}

impl fmt::Display for Obj {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "wmh:{}/{}", self.kind.name(), self.id)
    }
}

/// Gitの番号。小文字の16進で、7文字から64文字。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hex(String);

impl Hex {
    pub fn parse(text: &str) -> Option<Self> {
        let hex = text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        (hex && (7..=64).contains(&text.len())).then(|| Self(text.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 参照の中の箇所。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spot<T> {
    /// 端を含む範囲。一点なら、二つの数は同じ。
    Range(Unit, u64, u64),
    /// 見出しなど、数だけでは書けないもの。`#` の後のすべて。
    Text(T),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ref<T = String> {
    Wmh(Obj, Option<Ver>, Option<Spot<T>>),
    Foreign(Foreign, Ulid, Option<Ver>, Option<Spot<T>>),
    /// `git:<リポジトリID>@<コミット>:<パス>`
    Git {
        repo: Hex,
        commit: Hex,
        path: Option<T>,
        spot: Option<Spot<T>>,
    },
    /// 形の分からない参照の全体。
    Unknown(T),
}

impl Ref {
    /// `<英小文字>:<1文字以上>` でなければ `None`。形の分からないものは `Unknown` にする。
    pub fn parse(text: &str) -> Option<Self> {
        let (head, rest) = text.split_once(':')?;
        let named = !head.is_empty() && head.bytes().all(|b| b.is_ascii_lowercase());
        let one_line = !rest.is_empty() && !rest.contains(['\n', '\r']);
        (named && one_line).then(|| known(text).unwrap_or_else(|| Self::Unknown(text.into())))
    }
}

impl Spot<String> {
    /// `#` の後の文字から作る。数だけで書けないものは、文字のまま持つ。
    pub fn parse(text: &str) -> Self {
        range(text).unwrap_or_else(|| Self::Text(text.into()))
    }
}

fn known(text: &str) -> Option<Ref> {
    let (body, spot) = match text.split_once('#') {
        Some((_, "")) => return None,
        Some((body, spot)) => (body, Some(Spot::parse(spot))),
        None => (text, None),
    };
    if let Some(git) = body.strip_prefix("git:") {
        let (repo, place) = git.split_once('@')?;
        let (commit, path) = match place.split_once(':') {
            Some((_, "")) => return None,
            Some((commit, path)) => (commit, Some(path.into())),
            None => (place, None),
        };
        let (repo, commit) = (Hex::parse(repo)?, Hex::parse(commit)?);
        return Some(Ref::Git {
            repo,
            commit,
            path,
            spot,
        });
    }
    let (kind, id) = body.split_once('/')?;
    let (id, version) = match id.split_once('@') {
        Some((_, version)) if version.starts_with('0') => return None,
        Some((id, version)) => (id, Some(Ver::new(digits(version)?)?)),
        None => (id, None),
    };
    let id = Ulid::parse(id)?;
    if let Some(kind) = kind.strip_prefix("wmh:") {
        let kind = Kind::from_name(kind)?;
        return Some(Ref::Wmh(Obj { kind, id }, version, spot));
    }
    Some(Ref::Foreign(Foreign::from_name(kind)?, id, version, spot))
}

fn digits(text: &str) -> Option<u64> {
    let digits = text.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| text.parse().ok())?
}

fn number(text: &str) -> Option<u32> {
    digits(text)?.try_into().ok()
}

/// `509.5` のような秒を、ミリ秒にする。
fn seconds(text: &str) -> Option<u64> {
    let (whole, part) = text.split_once('.').unwrap_or((text, "0"));
    let scale = 10_u64.pow(3_u32.checked_sub(part.len() as u32)?);
    Some(u64::from(number(whole)?) * 1000 + u64::from(number(part)?) * scale)
}

fn range<T>(text: &str) -> Option<Spot<T>> {
    let (unit, range) = text.split_once('=')?;
    let unit = Unit::from_name(unit)?;
    let read = |text| match unit {
        Unit::Time => seconds(text),
        _ => number(text).map(u64::from),
    };
    let (from, to) = range.split_once('-').unwrap_or((range, range));
    let (from, to) = (read(from)?, read(to)?);
    (from <= to).then_some(Spot::Range(unit, from, to))
}

impl Ref {
    /// 根拠、資料、問いの対象に使えるか（約束の2章）。指す内容が、後から変わらない形に限る。
    ///
    /// 版のある種類には版が、`acz:thread` には箇所が、Gitにはコミットが要る。版のない種類に版を付けた
    /// ものと、知っている製品の、形の正しくないものは使えない。知らない製品のものは、確かめずに認める。
    pub fn is_pinned(&self) -> bool {
        let (version, versioned) = match self {
            Self::Wmh(obj, version, _) => match obj.kind {
                Kind::Report => (version, false),
                Kind::Project | Kind::Actor | Kind::Run => return false,
                Kind::Goal | Kind::Question | Kind::Task | Kind::Artifact | Kind::Doc => {
                    (version, true)
                }
            },
            Self::Foreign(kind, _, version, spot) => match kind {
                Foreign::KbpSource | Foreign::KbpKnowledge | Foreign::KbpProposal => {
                    (version, true)
                }
                Foreign::KbpEntry | Foreign::AczMessage => (version, false),
                Foreign::AczThread if matches!(spot, Some(Spot::Range(Unit::Turn, ..))) => {
                    (version, false)
                }
                Foreign::AczThread | Foreign::AczProfile | Foreign::AczWorkspace => return false,
            },
            Self::Git { .. } => return true,
            Self::Unknown(text) => {
                let known = ["wmh:", "kbp:", "acz:"];
                return match text.strip_prefix("git:") {
                    Some(git) => has_commit(git),
                    None => !known.iter().any(|head| text.starts_with(head)),
                };
            }
        };
        version.is_some() == versioned
    }
}

/// リポジトリIDは、設定で割り当てた名前のことがあるので、番号でなくてもよい。
fn has_commit(git: &str) -> bool {
    let (body, spot) = git.split_once('#').unwrap_or((git, "-"));
    let Some((repo, place)) = body.split_once('@') else {
        return false;
    };
    let (commit, path) = place.split_once(':').unwrap_or((place, "-"));
    let filled = [repo, path, spot].iter().all(|part| !part.is_empty());
    filled && Hex::parse(commit).is_some()
}

impl<T> Ref<T> {
    /// 文字だけを置き換える。
    pub fn map<U>(self, mut text: impl FnMut(T) -> U) -> Ref<U> {
        let path = |path: Option<T>, text: &mut dyn FnMut(T) -> U| path.map(text);
        let spot = |spot: Option<Spot<T>>, text: &mut dyn FnMut(T) -> U| {
            spot.map(|spot| match spot {
                Spot::Range(unit, from, to) => Spot::Range(unit, from, to),
                Spot::Text(own) => Spot::Text(text(own)),
            })
        };
        match self {
            Self::Wmh(obj, version, at) => Ref::Wmh(obj, version, spot(at, &mut text)),
            Self::Foreign(kind, id, version, at) => {
                Ref::Foreign(kind, id, version, spot(at, &mut text))
            }
            Self::Git {
                repo,
                commit,
                path: own,
                spot: at,
            } => Ref::Git {
                repo,
                commit,
                path: path(own, &mut text),
                spot: spot(at, &mut text),
            },
            Self::Unknown(all) => Ref::Unknown(text(all)),
        }
    }
}

impl fmt::Display for Ref {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (version, spot) = match self {
            Self::Wmh(obj, version, spot) => {
                write!(f, "{obj}")?;
                (version, spot)
            }
            Self::Foreign(kind, id, version, spot) => {
                write!(f, "{}/{id}", kind.name())?;
                (version, spot)
            }
            Self::Git {
                repo,
                commit,
                path,
                spot,
            } => {
                write!(f, "git:{}@{}", repo.0, commit.0)?;
                if let Some(path) = path {
                    write!(f, ":{path}")?;
                }
                (&None, spot)
            }
            Self::Unknown(all) => return f.write_str(all),
        };
        if let Some(version) = version {
            write!(f, "@{}", version.number())?;
        }
        match spot {
            Some(Spot::Range(unit, from, to)) => {
                write!(f, "#{}=", unit.name())?;
                write_number(f, *unit, *from)?;
                if from != to {
                    f.write_str("-")?;
                    write_number(f, *unit, *to)?;
                }
                Ok(())
            }
            Some(Spot::Text(text)) => write!(f, "#{text}"),
            None => Ok(()),
        }
    }
}

fn write_number(f: &mut fmt::Formatter<'_>, unit: Unit, number: u64) -> fmt::Result {
    match (unit, number / 1000, number % 1000) {
        (Unit::Time, whole, 0) => write!(f, "{whole}"),
        (Unit::Time, whole, part) if part % 100 == 0 => write!(f, "{whole}.{}", part / 100),
        (Unit::Time, whole, part) if part % 10 == 0 => write!(f, "{whole}.{:02}", part / 10),
        (Unit::Time, whole, part) => write!(f, "{whole}.{part:03}"),
        _ => write!(f, "{number}"),
    }
}

#[cfg(test)]
mod tests;
