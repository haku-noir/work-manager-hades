//! AIに送ってよいかの値と、その計算（WMH-17、26、32、33の計算の部分）。
//!
//! どの計算も、二つの値の両方が許すものだけを残す形で書く。緩む向きの計算はない。

use alloc::{
    boxed::Box,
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

/// 公開範囲の、変わった所。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Changed {
    Ai(Option<Provider>),
    External,
}

/// 対象か文章の、公開範囲。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Audience {
    pub ai: Ai,
    pub external: External,
}

impl Audience {
    /// 何も制限しない値。合わせても相手を変えない。
    pub fn unrestricted() -> Self {
        Self {
            ai: Ai::open(),
            external: External::Public,
        }
    }

    /// 何も指定しないときの値。AIにはすべて送れ、外には出せない。
    pub fn unspecified() -> Self {
        Self {
            ai: Ai::open(),
            external: External::None,
        }
    }

    /// `after` と違う所。プロバイダごとの値、名前のないほかのプロバイダ（`None`）、`external`。
    pub(crate) fn changed(&self, after: &Self) -> Vec<Changed> {
        let names = self.ai.except.union(&after.ai.except);
        let names = names.filter(|name| self.ai.get(name) != after.ai.get(name));
        let mut all: Vec<_> = names.map(|name| Changed::Ai(Some(name.clone()))).collect();
        all.extend((self.ai.all != after.ai.all).then_some(Changed::Ai(None)));
        all.extend((self.external != after.external).then_some(Changed::External));
        all
    }

    /// 二つを合わせた、最も厳しい値（WMH-26）。保存の側は、控えの後の記録を当てるときに使う（WMH-37）。
    pub fn strictest(&self, other: &Self) -> Self {
        Self {
            ai: self.ai.merge(&other.ai, Ord::min),
            external: self.external.min(other.external),
        }
    }

    /// `before` から `after` への変化で、新しく送れなくなった分だけを禁じる値。
    /// 元から送れなかった分と、緩んだ分は含まない。保存の側は、この値を控えの後の記録に書く（WMH-37）。
    pub fn newly_closed(before: &Self, after: &Self) -> Self {
        Self {
            ai: before.ai.merge(&after.ai, |before, after| {
                closed(before, after, Permission::Allow)
            }),
            external: closed(before.external, after.external, External::Public),
        }
    }

    /// 二つのどちらかが許すものを、すべて許す値。人が緩めるときだけに使う。
    pub(crate) fn loosest(&self, other: &Self) -> Self {
        Self {
            ai: self.ai.merge(&other.ai, Ord::max),
            external: self.external.max(other.external),
        }
    }

    /// `before` から `after` への変化で、新しく送れるようになった分だけを許す値。
    pub(crate) fn newly_opened(before: &Self, after: &Self) -> Self {
        Self {
            ai: before.ai.merge(&after.ai, |before, after| {
                opened(before, after, Permission::Deny)
            }),
            external: opened(before.external, after.external, External::None),
        }
    }

    /// 一覧と検索で、題を出さずに `restricted` に分けるか（WMH-39）。返すと、会話の今の値より
    /// 厳しくなるものを分ける。
    ///
    /// - 会話の値を使うのは、AIが読むときだけ。`human` と `index` では分けない。
    /// - ファイルが読めなければ、制限のあるものをすべて分ける。指定がなければ分けない。
    pub fn set_apart(&self, reader: &Reader, conversation: &Conversation) -> bool {
        if matches!(reader, Reader::Human | Reader::Index | Reader::Within(_)) {
            return false;
        }
        match conversation {
            Conversation::NotGiven => false,
            Conversation::Value(now) => now.merge(&self.ai, Ord::min) != *now,
            Conversation::Unreadable => self.ai != Ai::open(),
        }
    }

    /// 読む相手に送ってよいか（WMH-17）。
    pub fn readable(&self, reader: &Reader) -> bool {
        let (all, mixed) = (self.ai.all == Permission::Allow, !self.ai.except.is_empty());
        match reader {
            Reader::Human => true,
            Reader::Index => all || mixed,
            Reader::Within(item) => (all || mixed) && item.strictest(self) == **item,
            Reader::AnyAi => all && !mixed,
            Reader::Ai(provider) => self.ai.get(provider) == Permission::Allow,
        }
    }
}

/// 厳しくなったなら、変わった後の値。そうでなければ、何も禁じない `open`。
fn closed<T: Ord>(before: T, after: T, open: T) -> T {
    if after < before { after } else { open }
}

/// 緩んだなら、変わった後の値。そうでなければ、何も許さない `shut`。
fn opened<T: Ord>(before: T, after: T, shut: T) -> T {
    if after > before { after } else { shut }
}

/// 読む相手。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reader {
    Human,
    /// 索引を作る製品。どれかのプロバイダに送れるものを読める。
    Index,
    /// 索引を作る製品に返す1件の、中に入れるものを決めるとき。受け取る側は、1件に付けた値だけを見て後から
    /// 絞るので、合わせてもその値が変わらないものだけを読める。操作する人の指定からは作らない。
    Within(Box<Audience>),
    /// プロバイダの分からないAI。すべてに送れるものだけを読める。
    AnyAi,
    Ai(Provider),
}

impl Reader {
    /// 値が `item` の1件の中に入れるものを決めるときの、読む相手。索引のほかでは変わらない（WMH-17）。
    pub fn within(&self, item: &Audience) -> Self {
        match self {
            Self::Index | Self::Within(_) => Self::Within(Box::new(item.clone())),
            Self::Human | Self::AnyAi | Self::Ai(_) => self.clone(),
        }
    }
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

/// `starts` と、そこから `next` で直接か間接にたどれる記録に `shift` を当てた値（WMH-32）。
///
/// 値が変わった記録だけを返す。間の記録の値が変わらなくても、その先まで当てる。`next` は、元に
/// した記録を返す。`value` は今の値で、値を持たない記録なら `None`。
pub(crate) fn spread<K: Ord + Clone, E>(
    starts: impl IntoIterator<Item = K>,
    shift: impl Fn(&Audience) -> Audience,
    mut next: impl FnMut(&K) -> Result<Vec<K>, E>,
    mut value: impl FnMut(&K) -> Result<Option<Audience>, E>,
) -> Result<BTreeMap<K, Audience>, E> {
    let (mut changed, mut seen) = (BTreeMap::new(), BTreeSet::new());
    let mut todo = Vec::from_iter(starts);
    while let Some(at) = todo.pop() {
        if !seen.insert(at.clone()) {
            continue;
        }
        todo.extend(next(&at)?);
        if let Some(old) = value(&at)? {
            let new = shift(&old);
            if new != old {
                changed.insert(at, new);
            }
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests;
