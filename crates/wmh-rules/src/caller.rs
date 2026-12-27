//! 操作する人と、読む相手（WMH-40）。

use crate::{
    audience::Reader,
    ids::*,
    reject::{Input, Reason, Stop},
    rows::*,
    view::{View, actor},
};

/// 渡された値。環境変数と引数を、別々に渡す。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Given {
    pub actor_env: Option<ActorId>,
    pub actor_arg: Option<ActorId>,
    pub reader_env: Option<Reader>,
    pub reader_arg: Option<Reader>,
}

/// 確かめた、操作する人と読む相手。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    /// 読むだけなら、なくてもよい。
    pub actor: Option<Actor>,
    pub reader: Reader,
}

/// 人が本人として行うことの種類。断る理由が、これで決まる。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InPerson {
    /// 管理者の指名、権利の引き取り、代理の記録の確かめ、本文の消去。
    Act,
    /// 公開範囲を緩める。
    Loosen,
    /// 控えをほかの場所へ書く。
    Copy,
    /// すべての本文の書き出しと、控えから戻すこと。
    All,
    /// 「本人が答える」問いに答え、その印を外す。エージェントも、自分が宛先なら、本人として答えられる。
    Answer,
}

impl InPerson {
    /// エージェントが行おうとしたときの、断る理由。
    pub fn reason(self) -> Reason {
        match self {
            Self::Act => Reason::NeedsPerson,
            Self::Loosen => Reason::NeedsPersonToLoosen,
            Self::Copy => Reason::NeedsPersonToCopy,
            Self::All => Reason::NeedsPersonForAll,
            Self::Answer => Reason::AskedOnly,
        }
    }
}

impl Caller {
    /// 操作する人が、本人として行っているか。「本人が行う」と決めている操作は、どれもこれで確かめる
    /// （WMH-25、26、41）。
    ///
    /// 代理の記録と、読む相手にプロバイダを挙げたものは、本人とみなさない。環境変数で読む相手を渡されたものは、
    /// `changer` が先に断っている。`decided_by` は、代わりに記録するときの、判断した人。
    pub fn in_person<E>(&self, decided_by: Option<ActorId>, what: InPerson) -> Result<(), Stop<E>> {
        let by = self.actor.as_ref();
        let by = by.ok_or_else(|| Reason::Missing(Input::As).stop())?;
        let person = by.kind == ActorKind::Person;
        let proxied = decided_by.is_some_and(|id| id != by.id);
        if proxied || !(person || what == InPerson::Answer) {
            return Err(what.reason().stop());
        }
        match person && matches!(self.reader, Reader::Ai(_)) {
            true => Err(Reason::ForProvider(what).stop()),
            false => Ok(()),
        }
    }
}

/// 人が、自分の端末で動かしているとみなせるか。環境変数の読む相手がないか、`human` のとき。
///
/// ほかの相手は、エージェントか自動処理に渡す環境にだけある。
pub fn is_own_terminal(reader_env: Option<&Reader>) -> bool {
    reader_env.is_none_or(|own| *own == Reader::Human)
}

/// 変更する人と、読む相手を決める。変更の操作は、初めてのものも送り直しも、必ずこれを通る。
///
/// エージェントか自動処理に渡す環境で、人を名乗っていれば断る。通せば、エージェントのしたことが、代理の印なしで、
/// 人の判断として残る（WMH-40）。引数で相手を `ai` に狭めても、環境変数の相手で決めるので、同じに断る。
pub fn changer<V: View>(view: &V, given: &Given) -> Result<Caller, Stop<V::Error>> {
    let own = named(view, given)?;
    let person = own.actor.as_ref();
    let person = person.is_some_and(|own| own.kind == ActorKind::Person);
    if person && !is_own_terminal(given.reader_env.as_ref()) {
        return Err(Reason::PersonInAiEnv.stop());
    }
    fitting(own)
}

/// 誰の操作で、誰に見せるかを決める。読む操作は、これだけを確かめてから読む。
pub fn caller<V: View>(view: &V, given: &Given) -> Result<Caller, Stop<V::Error>> {
    fitting(named(view, given)?)
}

/// 渡し方の決まりに合う、操作する人と読む相手。
fn named<V: View>(view: &V, given: &Given) -> Result<Caller, Stop<V::Error>> {
    if given.actor_env.is_some()
        && given
            .actor_arg
            .is_some_and(|own| Some(own) != given.actor_env)
    {
        return Err(Reason::OtherActor.stop());
    }
    let reader = match (&given.reader_env, &given.reader_arg) {
        (Some(env), Some(own)) if own != env && *own != Reader::AnyAi => {
            return Err(Reason::OtherReader.stop());
        }
        (env, own) => own.as_ref().or(env.as_ref()).unwrap_or(&Reader::AnyAi),
    };
    let who = match given.actor_env.or(given.actor_arg) {
        Some(id) => Some(
            actor(view, id)?.ok_or_else(|| Reason::NotFound.about([(id.into(), None)].into()))?,
        ),
        None => None,
    };
    let kind = who.as_ref().map(|who| who.kind);
    if given.actor_env.is_some() && kind == Some(ActorKind::Person) {
        return Err(Reason::PersonByEnvironment.stop());
    }
    if who
        .as_ref()
        .is_some_and(|who| who.now.state == Life::Retired)
    {
        return Err(Reason::Retired.stop());
    }
    Ok(Caller {
        actor: who,
        reader: reader.clone(),
    })
}

/// 読む相手を、その種類の担当が選べるか。
fn fitting<E>(own: Caller) -> Result<Caller, Stop<E>> {
    match (&own.reader, own.actor.as_ref().map(|who| who.kind)) {
        (Reader::Human | Reader::Index, None) => Err(Reason::Missing(Input::As).stop()),
        (Reader::Human, Some(ActorKind::Agent | ActorKind::Automation))
        | (Reader::Index, Some(ActorKind::Agent | ActorKind::Person)) => {
            Err(Reason::ReaderNotAllowed.stop())
        }
        _ => Ok(own),
    }
}
