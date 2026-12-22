//! AIに送ってよいかの値と、その計算（WMH-17、26、32、33の計算の部分）。
//!
//! どの計算も、二つの値の両方が許すものだけを残す形で書く。緩む向きの計算はない。

use alloc::{
    collections::{BTreeMap, BTreeSet},
    string::String,
    vec::Vec,
};

use crate::names::names;

/// AIのプロバイダの名前。英小文字、数字、`-`、`_` の、32文字まで。
///
/// `texts` の外に残るので、文章を書けない形に限る。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Provider(String);

impl Provider {
    pub fn parse(name: &str) -> Option<Self> {
        let plain = |b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_');
        let fits = (1..=32).contains(&name.len()) && name.bytes().all(plain);
        fits.then(|| Self(name.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

names! {
    /// 送ってよいか。並びは、厳しい方が小さい。
    Permission { Deny = "deny", Allow = "allow", }
    /// 外に出してよい範囲。並びは、厳しい方が小さい。
    External { None = "none", Limited = "limited", Public = "public", }
}

impl Permission {
    fn opposite(self) -> Self {
        match self {
            Self::Allow => Self::Deny,
            Self::Deny => Self::Allow,
        }
    }
}

/// AIに送ってよいか。一括の値と、プロバイダごとの例外。
///
/// 例外には、一括と違う値になるプロバイダだけを持つ。そのため、意味が同じ値は等しい。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ai {
    all: Permission,
    except: BTreeSet<Provider>,
}

impl Ai {
    /// 一括と同じ値の例外は、書かなかったものとして扱う。
    pub fn new(all: Permission, except: BTreeMap<Provider, Permission>) -> Self {
        let except = except.into_iter().filter(|(_, own)| *own != all);
        Self {
            all,
            except: except.map(|(provider, _)| provider).collect(),
        }
    }

    /// どこにでも送ってよい値。
    pub(crate) fn open() -> Self {
        Self::new(Permission::Allow, BTreeMap::new())
    }

    pub fn all(&self) -> Permission {
        self.all
    }

    /// 一括と違う値になるプロバイダと、その値。
    pub fn exceptions(&self) -> impl Iterator<Item = (&Provider, Permission)> {
        let own = self.all.opposite();
        self.except.iter().map(move |provider| (provider, own))
    }

    fn get(&self, provider: &Provider) -> Permission {
        if self.except.contains(provider) {
            self.all.opposite()
        } else {
            self.all
        }
    }

    /// プロバイダごとに二つの値から決める。例外に名前のないプロバイダは、一括の値から決める。
    fn merge(&self, other: &Self, pick: fn(Permission, Permission) -> Permission) -> Self {
        let names = self.except.union(&other.except);
        let except = names.map(|name| (name.clone(), pick(self.get(name), other.get(name))));
        Self::new(pick(self.all, other.all), except.collect())
    }
}

/// 対象か文章の、公開範囲。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Audience {
    pub ai: Ai,
    pub external: External,
}

impl Audience {
    /// 何も制限しない値。合わせても相手を変えない。
    fn unrestricted() -> Self {
        Self {
            ai: Ai::open(),
            external: External::Public,
        }
    }

    /// 何も指定しないときの値。AIにはすべて送れ、外には出せない。
    pub(crate) fn unspecified() -> Self {
        Self {
            ai: Ai::open(),
            external: External::None,
        }
    }

    /// どこにも送れない値。何を合わせても変わらない。
    pub(crate) fn closed() -> Self {
        Self {
            ai: Ai::new(Permission::Deny, BTreeMap::new()),
            external: External::None,
        }
    }

    /// 二つを合わせた、最も厳しい値（WMH-26）。
    pub(crate) fn strictest(&self, other: &Self) -> Self {
        Self {
            ai: self.ai.merge(&other.ai, Ord::min),
            external: self.external.min(other.external),
        }
    }

    /// `before` から `after` への変化で、新しく送れなくなった分だけを禁じる値。
    /// 元から送れなかった分と、緩んだ分は含まない。
    fn newly_closed(before: &Self, after: &Self) -> Self {
        Self {
            ai: before.ai.merge(&after.ai, |before, after| {
                closed(before, after, Permission::Allow)
            }),
            external: closed(before.external, after.external, External::Public),
        }
    }

    /// 読む相手に送ってよいか（WMH-17）。
    pub fn readable(&self, reader: &Reader) -> bool {
        let (all, mixed) = (self.ai.all == Permission::Allow, !self.ai.except.is_empty());
        match reader {
            Reader::Human => true,
            Reader::Index => all || mixed,
            Reader::AnyAi => all && !mixed,
            Reader::Ai(provider) => self.ai.get(provider) == Permission::Allow,
        }
    }
}

/// 厳しくなったなら、変わった後の値。そうでなければ、何も禁じない `open`。
fn closed<T: Ord>(before: T, after: T, open: T) -> T {
    if after < before { after } else { open }
}

/// 読む相手。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reader {
    Human,
    /// 索引を作る製品。どれかのプロバイダに送れるものを読める。
    Index,
    /// プロバイダの分からないAI。すべてに送れるものだけを読める。
    AnyAi,
    Ai(Provider),
}

/// 会話の値。渡されたファイルを読んだ結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Conversation {
    /// ファイルの指定がない。
    NotGiven,
    Value(Ai),
    /// 読めない、または形が違う。
    Unreadable,
}

impl Conversation {
    /// ファイルのすべての行の値を合わせる。形の違う行は `None` で渡す。
    ///
    /// 1行目には必ず値があるので、1行もないか、形の違う行があれば、読めなかったものとする。
    pub fn from_lines(lines: impl IntoIterator<Item = Option<Ai>>) -> Self {
        let strictest = |a: Ai, b: Ai| a.merge(&b, Ord::min);
        let lines: Option<Vec<Ai>> = lines.into_iter().collect();
        let value = lines.and_then(|lines| lines.into_iter().reduce(strictest));
        value.map_or(Self::Unreadable, Self::Value)
    }
}

/// エージェントが書いたものの値（WMH-26、33）。`own` は指定した値、`sources` は内容の元と結ぶ先の値。
/// 会話の値が読めなければ決められず、`None` を返す。
pub(crate) fn written<'a>(
    own: &Audience,
    sources: impl IntoIterator<Item = &'a Audience>,
    conversation: &Conversation,
) -> Option<Audience> {
    let mut value = own.clone();
    match conversation {
        Conversation::NotGiven => {}
        Conversation::Value(ai) => value.ai = value.ai.merge(ai, Ord::min),
        Conversation::Unreadable => return None,
    }
    let sources = sources.into_iter();
    Some(sources.fold(value, |value, source| value.strictest(source)))
}

/// `root` を `before` から `after` に変えたときの、それを直接か間接に元にした記録の新しい値（WMH-32）。
///
/// 変わった記録だけを返す。間の記録が先に厳しくなっていても、その先まで伝える。
/// `derived` は直接元にした記録を、`value` は今の値を返す。
pub(crate) fn spread<K: Ord + Clone, E>(
    root: &K,
    before: &Audience,
    after: &Audience,
    mut derived: impl FnMut(&K) -> Result<Vec<K>, E>,
    mut value: impl FnMut(&K) -> Result<Audience, E>,
) -> Result<BTreeMap<K, Audience>, E> {
    let mut changed = BTreeMap::new();
    let closed = Audience::newly_closed(before, after);
    if closed == Audience::unrestricted() {
        return Ok(changed);
    }
    let mut seen = BTreeSet::from([root.clone()]);
    let mut todo = Vec::from([root.clone()]);
    while let Some(source) = todo.pop() {
        for user in derived(&source)? {
            if !seen.insert(user.clone()) {
                continue;
            }
            let old = value(&user)?;
            let new = old.strictest(&closed);
            if new != old {
                changed.insert(user.clone(), new);
            }
            todo.push(user);
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests;
