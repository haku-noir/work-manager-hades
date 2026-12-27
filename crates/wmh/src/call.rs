//! 一回の呼び出し。引数と環境変数から、どの操作にも共通のものを読む（約束の3章）。

use std::cell::Cell;
use std::ffi::OsString;
use std::io::Read;

use serde_json::{Value, json};
use wmh_rules::ids::{ActorId, OpId, Rev, Ulid, Ver};
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::reject::{Reason, Reject, Stop};
use wmh_rules::rows::Channel;
use wmh_rules::{
    Conversation, Given, Op, Provider, Reader, Request, View, changer, decide, is_own_terminal,
    readable,
};
use wmh_store::{
    DataRoot, DbView, Done, Input, Settings, Store, StoreError, Trouble, data_root, settings,
};

use crate::args::Args;
use crate::input::Fields;
use crate::ops::{self, Refs, Run, Target};
use crate::place::{bad_variable, places, variable};
use crate::refusal::{Refusal, refused, trouble, warning};
use crate::reply::{Reply, SPACE, reference};
use crate::secret;
use crate::show::{self, head, versions};
use crate::stamp::{NewIds, now};
use crate::value_file::ValueFile;

pub struct Call {
    pub args: Args,
    /// 変更の操作だけにある
    pub op: Option<OpId>,
}

impl Call {
    /// 引数を解釈し、領域と操作IDを決める
    pub fn new(args: &[OsString]) -> Result<Self, Refusal> {
        let args = Args::parse(args)?;
        let space = args.value("space").map(Into::into);
        space
            .map_or_else(|| variable("WMH_SPACE"), |own| Ok(Some(own)))
            .and_then(|own| check_space(own.as_deref().unwrap_or(SPACE)))?;
        let op = match args.operation.run {
            Run::Version | Run::Read(_) => None,
            Run::Init | Run::Act(_) | Run::Change(_) | Run::ChangeEach(_) => {
                Some(match args.read("op", Ulid::parse)? {
                    Some(own) => OpId(own),
                    None => OpId(wmh_rules::Ids::next(&mut NewIds::new(now())?)),
                })
            }
        };
        Ok(Self { args, op })
    }

    pub fn run(&self) -> Result<Reply, Refusal> {
        let changes = matches!(self.args.operation.run, Run::Change(_) | Run::ChangeEach(_));
        // 起票と依頼のように、二つを一度にする操作でも、片方だけが残ることはない（WMH-12）。混んでいたときや
        // 失敗したときは、保存したかを言い切れないので示さない
        let refused = |own: &Refusal| own.code != "op_mismatch" && own.exit_code() <= 2;
        self.work()
            .map(|own| Reply {
                tried: self.args.has("dry-run"),
                ..own
            })
            .map_err(|own| Refusal {
                kept: changes && refused(&own),
                ..own
            })
    }

    fn work(&self) -> Result<Reply, Refusal> {
        match self.args.operation.run {
            Run::Version => Ok(ops::version()),
            Run::Init => ops::init(self),
            Run::Read(run) | Run::Act(run) => run(self),
            Run::Change(make) => self.change(|fields, targets| match targets {
                [(own, expect), ..] => make(fields, own, *expect),
                [] => make(fields, "", self.expect()?),
            }),
            Run::ChangeEach(make) => self.change(make),
        }
    }

    /// 操作IDのある操作だけで呼ぶ
    pub fn op(&self) -> Result<OpId, Refusal> {
        self.op
            .ok_or_else(|| Refusal::new("internal", "操作IDがない"))
    }

    pub fn reader_arg(&self) -> Result<Option<Reader>, Refusal> {
        self.args.read("for", reader)
    }

    /// 環境変数と引数を分けて渡す。替えたかは、規則が確かめる（WMH-40）
    pub fn given(&self) -> Result<Given, Refusal> {
        Ok(Given {
            actor_env: from_variable("WMH_ACTOR", actor)?,
            actor_arg: self.args.read("as", actor)?,
            reader_env: reader_env()?,
            reader_arg: self.reader_arg()?,
        })
    }

    pub fn channel(&self) -> Result<Channel, Refusal> {
        let own = self.args.read("channel", Channel::from_name)?;
        Ok(own.unwrap_or(Channel::Cli))
    }

    /// 発端。`@<ファイル>` なら、操作のたびにファイルを読む
    fn source(&self) -> Result<Option<Ref>, Refusal> {
        let given = match self.args.value("source") {
            Some(own) => Some(own.to_owned()),
            None => variable("WMH_SOURCE")?,
        };
        let Some(own) = given else { return Ok(None) };
        let own = match own.strip_prefix('@') {
            None => own,
            Some(path) => std::fs::read_to_string(path)
                .map_err(|_| Refusal::new("unavailable", "発端のファイルが読めない"))?,
        };
        let own = Ref::parse(own.trim());
        own.map(Some)
            .ok_or_else(|| Refusal::invalid("発端が、参照の形ではない"))
    }

    pub fn request(&self) -> Result<Request, Refusal> {
        Ok(Request {
            given: self.given()?,
            decided_by: self.args.read("decided-by", actor)?,
            channel: self.channel()?,
            source: self.source()?,
            at: now(),
            op: self.op()?,
            conversation: ValueFile::read().conversation,
        })
    }

    /// 引数と `--input` の項目を合わせる
    pub fn fields(&self) -> Result<Fields, Refusal> {
        let mut fields = match self.args.value("input") {
            None => Fields::default(),
            Some(from) => Fields::parse(read_input(from)?.trim_start_matches('\u{feff}'))?,
        };
        for name in self.args.operation.texts {
            if let Some(own) = self.args.value(name) {
                fields.put(name, own.into())?;
            }
        }
        for name in self.args.operation.numbers {
            if let Some(own) = self.args.read(name, |own| own.parse::<u32>().ok())? {
                fields.put(name, own.into())?;
            }
        }
        for name in self.args.operation.flags {
            if let Some(own) = self.args.value(name) {
                fields.put(name, (own == "yes").into())?;
            }
        }
        Ok(fields)
    }

    /// 秘密らしい文字列があれば、断る理由。確かめた印があれば、見ない（WMH-28）
    pub fn secret(
        &self,
        fields: &Value,
        source: Option<&Ref>,
        conversation: &Conversation,
    ) -> Option<Refusal> {
        if self.args.has("secret-checked") {
            return None;
        }
        secret::check(self.args.operation.name, fields, source, conversation)
    }

    /// 今ある領域
    pub fn store(&self) -> Result<Store, Refusal> {
        Ok(self.store_and_settings()?.0)
    }

    pub fn store_and_settings(&self) -> Result<(Store, Settings), Refusal> {
        let places = places(self.args.value("data"))?;
        let root: DataRoot = data_root(&places)?;
        let settings = settings(&places.config_dir)?;
        Ok((Store::new(&root, &settings), settings))
    }

    /// 読んだときの更新番号
    fn expect(&self) -> Result<Option<Rev>, Refusal> {
        self.args
            .read("expect", |own| own.parse().ok().and_then(Rev::new))
    }

    /// 変更の操作。`--dry-run` でも、同じ規則で判断する
    fn change(
        &self,
        make: impl Fn(&mut Fields, &[Target]) -> Result<Op, Refusal>,
    ) -> Result<Reply, Refusal> {
        let operation = self.args.operation;
        let (refs, expect) = (self.args.refs(), self.expect()?);
        if refs.len() > 1 && expect.is_some() {
            return Err(Refusal::invalid("--expect は、対象が一つのときだけ使える"));
        }
        let fields = self.fields()?;
        let content = json!({
            "targets": refs, "fields": fields.value(), "expect": expect.map(|rev| rev.0),
        });
        let made = |targets: &[Target]| {
            let mut fields = fields.clone();
            let op = make(&mut fields, targets)?;
            fields.finish()?;
            Ok::<_, Refusal>(op)
        };
        let listed = match operation.refs {
            Refs::OneOrItems => ops::items(&fields)?,
            _ => None,
        };
        let targets: Vec<Target> = match &listed {
            None => refs.iter().map(|own| (*own, expect)).collect(),
            Some(_) if !refs.is_empty() || expect.is_some() => {
                return Err(Refusal::invalid(
                    "対象と更新番号は、引数か items の、どちらか一方で示す",
                ));
            }
            Some(all) => all.iter().map(|(own, rev)| (own.as_str(), *rev)).collect(),
        };
        let has = |name: &str| fields.has(name);
        let op = made(&targets).map_err(|own| own.with_ways(operation, has))?;
        let named = fields.named_versions();
        let (request, store) = (self.request()?, self.store()?);
        let (input, mut ids) = (
            Input::new(operation.name, &content),
            NewIds::new(request.at)?,
        );
        let (source, conversation) = (request.source.as_ref(), &request.conversation);
        let secret = self.secret(&fields.value(), source, conversation);
        let stopped = Cell::new(false);
        let work = |view: &DbView| {
            // 規則の前に断る。保存した操作の送り直しは、ここに来る前に、最初の返事が返る。印を付け忘れて
            // 送り直しても、何も書かないので断らない
            if secret.is_some() {
                stopped.set(true);
                return Err(Stop::Broken("秘密らしい文字列がある"));
            }
            is_current(view, &request, &named)?;
            // 対象に付いた版が今の版と違えば、合わない更新番号を渡されたものとして規則に渡す。規則は、送れるか、
            // 権利があるかを先に確かめるので、版が違うことだけが先に知れることはない（WMH-11、17）
            let mut current = targets.clone();
            for (own, expect) in &mut current {
                // 必ず要る番号がなければ、版の違いより先に、規則がそれを示す
                let lacks = operation.needs_expect && expect.is_none();
                if !lacks && !operation.names_version && is_outdated(view, own)? {
                    *expect = Some(Rev(0));
                }
            }
            if current == targets {
                return decide(view, &mut ids, &request, &op);
            }
            let op = made(&current).map_err(|_| Stop::Broken("同じ入力から、操作を作れない"))?;
            decide(view, &mut ids, &request, &op)
        };
        let done = match self.args.has("dry-run") {
            true => store.preview(&request, &input, work),
            false => store.change(&request, &input, work),
        };
        match secret.filter(|_| stopped.get()) {
            Some(refusal) => Err(refusal),
            None => {
                let done = done.map_err(|error| refused(operation, &op, error, has))?;
                let (Done::Applied(own) | Done::Replayed(own)) = &done;
                let all: Vec<Obj> = own.items.iter().map(|own| own.obj).collect();
                let notes = match self.args.has("dry-run") {
                    true => Vec::new(),
                    false => show::after(&op, &all),
                };
                let mut reply = Reply {
                    notes,
                    ..changed(done)
                };
                if let (Op::Review(review), false) = (&op, self.args.has("dry-run")) {
                    let told = show::remedies(&store, &request.given, review);
                    reply.warnings.extend(told);
                }
                Ok(reply)
            }
        }
    }
}

/// 項目に挙げた相手に付いた版が、今の版か。違えば、読み直しを求める（WMH-11）。相手がないか、読む相手に
/// 送れなければ、版のことは示さず、規則に断らせる（WMH-17）
fn is_current(
    view: &DbView,
    request: &Request,
    named: &[(Obj, Ver)],
) -> Result<(), Stop<StoreError>> {
    if named.is_empty() {
        return Ok(());
    }
    let reader = changer(view, &request.given)?.reader;
    for (obj, version) in named {
        let Some(object) = view.object(*obj)? else {
            continue;
        };
        let now = versions(&object).now;
        if now != Some(*version) && readable(view, &object, &reader)? {
            let reason = Reason::Changed {
                now: head(&object).rev,
            };
            return Err(Stop::Reject(Reject {
                reason,
                refs: vec![(*obj, now)],
                criteria: Vec::new(),
            }));
        }
    }
    Ok(())
}

/// 参照に付いた版が、今の版と違うか。版がないか、対象がなければ偽
fn is_outdated(view: &DbView, own: &str) -> Result<bool, StoreError> {
    let Some(Ref::Wmh(obj, Some(version), _)) = Ref::parse(own) else {
        return Ok(false);
    };
    let object = view.object(obj)?;
    Ok(object.is_some_and(|own| versions(&own).now != Some(version)))
}

/// 変更の返事。一緒に変わった、送れないものは、公開範囲を変えたときだけ、件数を示す（WMH-17）
fn changed(done: Done) -> Reply {
    let (Done::Applied(own) | Done::Replayed(own)) = done;
    let items = own.items.iter().map(|item| {
        json!({
            "ref": reference(item.obj, item.version), "state": item.state.name(),
            "version": item.version.map(|own| own.number()), "rev": item.rev.0, "made": item.made,
        })
    });
    let mut data = json!({"items": items.collect::<Vec<_>>()});
    if let Some(grant) = own.grant {
        data["grant"] = grant.to_string().into();
    }
    Reply {
        withheld: own.withheld,
        warnings: warnings(&own),
        ..Reply::new(data)
    }
}

pub fn warnings(reply: &wmh_store::Reply) -> Vec<Value> {
    let warnings = reply.warnings.iter().map(|own| {
        let mut value = json!({"code": own.code.name(), "message": warning(own.code)});
        if let Some((obj, version)) = own.obj {
            value["ref"] = reference(obj, version).into();
        }
        value
    });
    warnings.chain(troubles(&reply.troubles)).collect()
}

/// 控えの場所で起きたことの知らせ
pub fn troubles(all: &[Trouble]) -> impl Iterator<Item = Value> {
    all.iter()
        .map(|own| json!({"code": own.name(), "message": trouble(*own)}))
}

/// 最初の管理者を作る `init` の、読む相手。操作する人はまだいないが、作る管理者は人なので、AIか自動処理に渡す
/// 環境からは作れない（WMH-40）
pub fn first_reader(arg: Option<Reader>) -> Result<Reader, Refusal> {
    match (reader_env()?, arg) {
        (Some(env), Some(own)) if own != env && own != Reader::AnyAi => {
            Err(Reason::OtherReader.into())
        }
        (env, _) if !is_own_terminal(env.as_ref()) => Err(Reason::AdminInAiEnv.into()),
        (env, own) => Ok(own.or(env).unwrap_or(Reader::AnyAi)),
    }
}

fn reader_env() -> Result<Option<Reader>, Refusal> {
    from_variable("WMH_FOR", reader)
}

fn from_variable<T>(name: &'static str, read: fn(&str) -> Option<T>) -> Result<Option<T>, Refusal> {
    let value = variable(name)?;
    value
        .map(|own| read(&own).ok_or_else(|| bad_variable(name)))
        .transpose()
}

fn reader(text: &str) -> Option<Reader> {
    Some(match text {
        "human" => Reader::Human,
        "index" => Reader::Index,
        "ai" => Reader::AnyAi,
        _ => Reader::Ai(Provider::parse(text.strip_prefix("ai:")?)?),
    })
}

fn actor(text: &str) -> Option<ActorId> {
    match Ref::parse(text)? {
        Ref::Wmh(obj, None, None) if obj.kind == Kind::Actor => Some(ActorId(obj.id)),
        _ => None,
    }
}

fn read_input(from: &str) -> Result<String, Refusal> {
    let mut text = String::new();
    let read = match from {
        "-" => std::io::stdin().read_to_string(&mut text).map(|_| text),
        path => std::fs::read_to_string(path),
    };
    read.map_err(|_| Refusal::invalid("--input を、UTF-8の文章として読めない"))
}

/// 扱える領域は `main` だけ。名前に使えない文字があれば、分けて断る（約束の1章）
fn check_space(name: &str) -> Result<(), Refusal> {
    if name == SPACE {
        return Ok(());
    }
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    let numbered = |head: &str| {
        let rest = name.strip_prefix(head).unwrap_or_default();
        rest.len() == 1 && matches!(rest.as_bytes()[0], b'1'..=b'9')
    };
    let usable = (1..=32).contains(&name.len())
        && name.bytes().all(plain)
        && !name.starts_with('-')
        && !["con", "nul", "prn", "aux"].contains(&name)
        && !numbered("com")
        && !numbered("lpt");
    Err(Refusal {
        before_space: true,
        ..match usable {
            true => Refusal::new("unsupported", "この版で扱える領域は main だけ"),
            false => Refusal::invalid("領域の名前に使えない値"),
        }
    })
}
