//! 一回の呼び出し。引数と環境変数から、どの操作にも共通のものを読む（約束の3章）。

use std::ffi::OsString;
use std::io::Read;

use serde_json::{Value, json};
use wmh_rules::ids::{ActorId, OpId, Rev, Time, Ulid};
use wmh_rules::refs::{Kind, Ref};
use wmh_rules::reject::{Reason, Stop};
use wmh_rules::rows::Channel;
use wmh_rules::{Given, Op, Provider, Reader, Request, View, decide};
use wmh_store::{DataRoot, DbView, Done, Input, Settings, Store, StoreError, data_root, settings};

use crate::args::Args;
use crate::input::Fields;
use crate::ops::{self, Refs, Run, Target};
use crate::place::{bad_variable, places, variable};
use crate::refusal::{Refusal, trouble, warning};
use crate::reply::{Reply, SPACE, reference};
use crate::show::versions;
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
        self.args.read("expect", |own| own.parse().ok().map(Rev))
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
        let op = made(&targets)?;
        let (request, store) = (self.request()?, self.store()?);
        let (input, mut ids) = (
            Input::new(operation.name, &content),
            NewIds::new(request.at)?,
        );
        let work = |view: &DbView| {
            // 対象に付いた版が今の版と違えば、合わない更新番号を渡されたものとして規則に渡す。規則は、送れるか、
            // 権利があるかを先に確かめるので、版が違うことだけが先に知れることはない（WMH-11、17）
            let mut current = targets.clone();
            for (own, expect) in &mut current {
                if is_outdated(view, own)? {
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
            true => store.preview(&request, &input, work)?,
            false => store.change(&request, &input, work)?,
        };
        let mut reply = changed(done);
        if !self.args.has("dry-run") {
            reply.warnings.extend(self.troubles(&store, None));
        }
        Ok(reply)
    }

    /// この操作の間に、控えの場所で起きたこと。`at` は、起きたかもしれない時刻で、なければ、記録した操作の
    /// 時刻にする。
    ///
    /// DBは最後に起きたものだけを覚えているので、時刻の合うものだけを、この操作のものとする。操作はもう
    /// 確定しているので、読めなくても失敗にはしない。続いていることは `backup list` で分かる
    pub fn troubles(&self, store: &Store, at: Option<Time>) -> Vec<Value> {
        let found = store.read(|view| {
            let own = match (at, self.op) {
                (None, Some(op)) => view.acted_at(op)?,
                (at, _) => at,
            };
            let all = view.troubles()?.into_iter();
            Ok::<_, StoreError>(all.filter(|(_, at)| Some(*at) == own).collect::<Vec<_>>())
        });
        let all = found.unwrap_or_default().into_iter();
        all.map(|(own, _)| json!({"code": own.name(), "message": trouble(own)}))
            .collect()
    }
}

/// 参照に付いた版が、今の版と違うか。版がないか、対象がなければ偽
fn is_outdated(view: &DbView, own: &str) -> Result<bool, StoreError> {
    let Some(Ref::Wmh(obj, Some(version), _)) = Ref::parse(own) else {
        return Ok(false);
    };
    let object = view.object(obj)?;
    Ok(object.is_some_and(|own| versions(&own).now != Some(version)))
}

/// 変更の返事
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
    warnings.collect()
}

/// 読む相手だけを決める。操作する人のいない `init` で使う（WMH-40）
pub fn reader_only(arg: Option<Reader>) -> Result<Reader, Refusal> {
    match (reader_env()?, arg) {
        (Some(env), Some(own)) if own != env && own != Reader::AnyAi => {
            Err(Reason::OtherReader.into())
        }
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
