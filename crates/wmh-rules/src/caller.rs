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

/// 誰の操作で、誰に見せるかを決める。読む操作は、これだけを確かめてから読む。
pub fn caller<V: View>(view: &V, given: &Given) -> Result<Caller, Stop<V::Error>> {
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
    match (reader, kind) {
        (Reader::Human | Reader::Index, None) => Err(Reason::Missing(Input::As).stop()),
        (Reader::Human, Some(ActorKind::Agent | ActorKind::Automation))
        | (Reader::Index, Some(ActorKind::Agent | ActorKind::Person)) => {
            Err(Reason::ReaderNotAllowed.stop())
        }
        _ => Ok(Caller {
            actor: who,
            reader: reader.clone(),
        }),
    }
}
