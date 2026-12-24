//! 成果物を登録する、版を足す、取り込みを記録する（WMH-1、13、16、17、26、33）。

use alloc::{boxed::Box, collections::BTreeSet};

use super::{parts::*, runs::NOT_JUDGED, visibility::Basis, *};
use crate::{
    rights::{may, reach},
    view::{artifact, run, task},
};

/// 成果物の版の内容。省いた項目は、今の版と同じかを見るときは問わず、新しい版では、なしとする。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArtifactContent {
    pub place: Option<String>,
    pub digest: Option<String>,
    /// 作った元。WMHのものは、操作の前からあるもの。
    pub made_from: Option<Vec<Ref>>,
    /// 省くと、新しい版では「取得できる」、内容が今の版と同じなら、今のまま。
    pub availability: Option<Availability>,
}

/// 成果物を登録する。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactAdd {
    pub title: String,
    pub summary: Option<String>,
    /// 種類。決まった一覧はない。
    pub kind: String,
    pub content: ArtifactContent,
    pub ai: Option<Ai>,
    pub external: Option<External>,
    pub derived_from: Vec<Origin>,
}

/// 新しい版を足す。内容が今の版と同じなら、版を増やさず、状態だけを変える。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactVersionAdd {
    pub artifact: ArtifactId,
    pub expect: Option<Rev>,
    /// `place` が要る。
    pub content: ArtifactContent,
}

/// 取り込んだことを記録する。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactIntegrated {
    pub artifact: ArtifactId,
    pub version: Ver,
    pub expect: Option<Rev>,
    /// 取り込み先。
    pub into: String,
    /// 取り込んだ後の版。
    pub integrated_as: Ref,
}

/// 報告に挙げる成果物。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReportedArtifact {
    /// 前からある版。
    Listed(ArtifactId, Ver),
    /// 前からある成果物の、実行が作った新しい版。内容が今の版と同じなら、今の版を挙げる。
    Version {
        artifact: ArtifactId,
        /// `place` が要る。
        content: ArtifactContent,
    },
    /// 実行が作った、新しい成果物。
    New {
        title: String,
        kind: String,
        /// `place` が要る。
        content: ArtifactContent,
    },
}

impl From<(ArtifactId, Ver)> for ReportedArtifact {
    fn from((artifact, version): (ArtifactId, Ver)) -> Self {
        Self::Listed(artifact, version)
    }
}

impl ArtifactContent {
    fn check<E>(&self, needs_place: bool) -> Result<(), Stop<E>> {
        match needs_place && self.place.is_none() {
            true => Err(Reason::Missing(Input::Place).stop()),
            false => filled(self.place.as_ref(), Input::Place),
        }
    }

    fn made_from(&self) -> &[Ref] {
        self.made_from.as_deref().unwrap_or_default()
    }

    /// 同じ操作で版を足す成果物を、版を付けずに元に挙げていないか。足す前の版と、足す版のどちらか決まらない。
    fn names_old<E>(&self, revised: &[ArtifactId]) -> Result<(), Stop<E>> {
        let vague = self.made_from().iter().find_map(|to| match to {
            Ref::Wmh(obj, None, _) if revised.iter().any(|id| Obj::from(*id) == *obj) => Some(*obj),
            _ => None,
        });
        match vague {
            Some(obj) => Err(Reason::Unfit(Input::MadeFrom).about([(obj, None)].into())),
            None => Ok(()),
        }
    }
}

impl ArtifactAdd {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        filled(Some(&self.title), Input::Title)?;
        filled(Some(&self.kind), Input::Kind)?;
        self.content.check(false)
    }
}

impl ArtifactVersionAdd {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        self.content.check(true)?;
        self.content.names_old(&[self.artifact])
    }
}

impl ArtifactIntegrated {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        filled(Some(&self.into), Input::Into)
    }
}

/// 挙げた成果物の、形が合うか。同じ成果物に、二つの新しい版は足せない。
pub(super) fn check_reported<E>(all: &[ReportedArtifact]) -> Result<(), Stop<E>> {
    let mut revised = Vec::new();
    all.iter().try_for_each(|own| match own {
        ReportedArtifact::Listed(..) => Ok(()),
        ReportedArtifact::Version { artifact, content } => {
            if revised.contains(artifact) {
                return Err(
                    Reason::Unfit(Input::Artifacts).about([((*artifact).into(), None)].into())
                );
            }
            revised.push(*artifact);
            content.check(true)
        }
        ReportedArtifact::New {
            title,
            kind,
            content,
        } => {
            filled(Some(title), Input::Title)?;
            filled(Some(kind), Input::Kind)?;
            content.check(true)
        }
    })?;
    all.iter().try_for_each(|own| match own {
        ReportedArtifact::Listed(..) => Ok(()),
        ReportedArtifact::Version { content, .. } | ReportedArtifact::New { content, .. } => {
            content.names_old(&revised)
        }
    })
}

/// 登録する前に確かめた、報告の成果物。
pub(super) enum Prepared<'a> {
    Listed(ArtifactId, Ver),
    Version(Box<Revised>, &'a ArtifactContent),
    New {
        title: &'a str,
        kind: &'a str,
        content: &'a ArtifactContent,
        sources: Vec<Audience>,
    },
}

/// 版を足す前に確かめたこと。
pub(super) struct Revised {
    own: Artifact,
    /// 内容が、今の版と同じか。
    same: bool,
    sources: Vec<Audience>,
}

/// 報告に挙げる版と、報告と一緒に変わったか、登録した成果物。
#[derive(Default)]
pub(super) struct Filed {
    pub listed: Vec<(ArtifactId, Ver)>,
    pub changed: Vec<Obj>,
}

/// 作った実行と、そのTaskの依頼者と決定権者。
#[derive(Clone, Copy)]
pub(super) struct Maker {
    pub run: RunId,
    pub requester: Option<ActorId>,
    pub owner: ActorId,
}

impl<V: View> Desk<'_, V> {
    pub(super) fn add_artifact(&mut self, add: &ArtifactAdd) -> Done<V> {
        let sources = self.made_values(&add.derived_from, &add.content)?;
        self.works()?;

        let id = ArtifactId(self.ids.next());
        self.open(id.into())?;
        self.derive(id.into(), &add.derived_from)?;
        let given = (add.ai.clone(), add.external);
        let names = (&add.title[..], add.summary.as_deref(), &add.kind[..]);
        self.make_artifact(id, names, &add.content, given, &sources, None)?;
        Ok(([id.into()].into(), NOT_JUDGED))
    }

    pub(super) fn add_version(&mut self, add: &ArtifactVersionAdd) -> Done<V> {
        let own = self.artifact(add.artifact)?;
        let item = Object::Artifact(own.clone()).item(false);
        let revised = self.read_version(own, &add.content)?;
        self.works()?;
        self.expect(add.expect, item)?;

        self.open(item.obj)?;
        self.revise(revised, &add.content, None)?;
        Ok(([item.obj].into(), NOT_JUDGED))
    }

    pub(super) fn integrate(&mut self, step: &ArtifactIntegrated) -> Done<V> {
        let own = self.artifact(step.artifact)?;
        let (obj, version) = (Obj::from(own.id), step.version);
        self.cited(&[Ref::Wmh(obj, Some(version), None)])?;
        self.traced(&step.integrated_as)?;
        let by = self.works()?;
        self.may_integrate(&own, by)?;
        self.expect(step.expect, Object::Artifact(own.clone()).item(false))?;

        self.open(obj)?;
        let into = self.write_apart(obj, Field::IntegrateInto, Some(&step.into))?;
        let integrated = self.refer(obj, Role::IntegratedAs, &step.integrated_as)?;
        self.now.push(Change::Add(Fixed::Integration {
            artifact: own.id,
            version,
            into: into.ok_or(Stop::Broken("取り込み先がない"))?,
            integrated,
            act: self.act,
        }))?;
        // 受け入れていない版でも、事実として残す
        if !self.now.is_accepted(own.id, version)? {
            let maker = self.maker(own.id, version)?;
            self.warn(WarningCode::NotAccepted, maker.map_or(obj, Obj::from));
        }
        self.put(Object::Artifact(own))?;
        self.event(Event {
            version: Some(version),
            ..Event::new(EventKind::Integration, obj)
        })?;
        Ok(([obj].into(), NOT_JUDGED))
    }

    // ---- 報告と一緒に登録する ----

    /// 報告に挙げる成果物を読む。
    pub(super) fn read_reported<'a>(
        &self,
        all: &'a [ReportedArtifact],
    ) -> Result<Vec<Prepared<'a>>, Stop<V::Error>> {
        let mut prepared = Vec::new();
        for own in all {
            prepared.push(match own {
                ReportedArtifact::Listed(id, version) => {
                    self.cited(&[Ref::Wmh((*id).into(), Some(*version), None)])?;
                    Prepared::Listed(*id, *version)
                }
                ReportedArtifact::Version { artifact, content } => {
                    let refs = || [((*artifact).into(), None)].into();
                    let Object::Artifact(own) = self.seen((*artifact).into(), refs)? else {
                        return Err(Stop::Broken("違う対象が返った"));
                    };
                    Prepared::Version(Box::new(self.read_version(own, content)?), content)
                }
                ReportedArtifact::New {
                    title,
                    kind,
                    content,
                } => Prepared::New {
                    title,
                    kind,
                    content,
                    sources: self.made_values(&[], content)?,
                },
            });
        }
        Ok(prepared)
    }

    /// 版を足す成果物を、同じ報告が、ほかのものを通してでも元にしているときに、報告にも合わせる値。
    ///
    /// 版を足した成果物が厳しくなると、それを元にしたものにも伝わる。報告と一緒に登録するものは、まだ
    /// その先にないので、先に合わせておく。`named` は、報告が元にするもの。
    pub(super) fn entangled(
        &self,
        all: &[Prepared],
        named: &[Obj],
    ) -> Result<Vec<Audience>, Stop<V::Error>> {
        let mut values = Vec::new();
        for (at, own) in all.iter().enumerate() {
            let Prepared::Version(own, _) = own else {
                continue;
            };
            let others = all.iter().enumerate().filter(|own| own.0 != at);
            let made_from = others.flat_map(|(_, own)| match own {
                Prepared::Listed(..) => &[],
                Prepared::Version(_, content) | Prepared::New { content, .. } => {
                    content.made_from()
                }
            });
            let made_from = made_from.filter_map(|to| match to {
                Ref::Wmh(obj, ..) => Some(*obj),
                _ => None,
            });
            let used: BTreeSet<Obj> = named.iter().copied().chain(made_from).collect();
            let below = reach(&[Obj::from(own.own.id)], |of| self.now.derived(of))?;
            if !own.same && !below.is_disjoint(&used) {
                values.extend(own.sources.iter().cloned());
            }
        }
        Ok(values)
    }

    /// 報告と一緒に登録し、挙げる版と、変わった成果物を返す。値は、報告の値に合わせる。
    pub(super) fn file_artifacts(
        &mut self,
        all: Vec<Prepared>,
        maker: Maker,
        report: &Audience,
    ) -> Result<Filed, Stop<V::Error>> {
        let Filed {
            mut listed,
            mut changed,
        } = Filed::default();
        for own in all {
            let one = match own {
                Prepared::Listed(id, version) => (id, version),
                Prepared::Version(mut own, content) => {
                    let id = own.own.id;
                    own.sources.push(report.clone());
                    let version = self.revise(*own, content, Some(maker.run))?;
                    changed.push(id.into());
                    (id, version)
                }
                Prepared::New {
                    title,
                    kind,
                    content,
                    mut sources,
                } => {
                    let id = ArtifactId(self.ids.next());
                    sources.push(report.clone());
                    let names = (title, None, kind);
                    let given = (None, None);
                    let version =
                        self.make_artifact(id, names, content, given, &sources, Some(maker))?;
                    changed.push(id.into());
                    (id, version)
                }
            };
            if !listed.contains(&one) {
                listed.push(one);
            }
        }
        // 変わらなかったものは、返さない
        changed.retain(|obj| self.touched.contains(obj));
        Ok(Filed { listed, changed })
    }

    // ---- 部品 ----

    /// 操作の相手。
    fn artifact(&self, id: ArtifactId) -> Result<Artifact, Stop<V::Error>> {
        let own = artifact(&self.now, id)?.ok_or_else(|| Reason::NotFound.stop())?;
        match readable(&self.now, &Object::Artifact(own.clone()), &self.reader)? {
            true => Ok(own),
            false => Err(Reason::Withheld.stop()),
        }
    }

    /// 内容の元と、作った元の値。どちらも、あって、読む相手に送れるもの（WMH-17）。
    fn made_values(
        &self,
        derived_from: &[Origin],
        content: &ArtifactContent,
    ) -> Result<Vec<Audience>, Stop<V::Error>> {
        let made_from = content.made_from();
        let basis = Basis {
            derived_from,
            made_from,
            ..Basis::default()
        };
        let values = self.sources(Kind::Artifact, basis)?;
        self.cited(made_from)?;
        Ok(values)
    }

    /// 新しい版の内容を、今の版と比べる。同じかどうかが、版と更新番号に表れるので、今の版に、読む相手に
    /// 送れない文章があれば断る（WMH-17）。
    fn read_version(
        &self,
        own: Artifact,
        content: &ArtifactContent,
    ) -> Result<Revised, Stop<V::Error>> {
        let obj = Obj::from(own.id);
        let sources = self.made_values(&[], content)?;
        let current = match own.now.version.now {
            Some(version) => self.now.artifact_version(own.id, version)?,
            None => None,
        };
        let current = current.ok_or(Stop::Broken("成果物の版がない"))?;
        self.reads(obj, &current.made_from)?;
        for id in current.place.iter().chain(&current.digest) {
            self.reads_text(obj, *id)?;
        }
        let same = self.same_content(&current, content)?;
        Ok(Revised { own, same, sources })
    }

    /// 書かれた項目が、どれも今の版と同じか。
    fn same_content(
        &self,
        current: &ArtifactVersion,
        content: &ArtifactContent,
    ) -> Result<bool, Stop<V::Error>> {
        for (now, given) in [
            (current.place, &content.place),
            (current.digest, &content.digest),
        ] {
            let same = match (now, given) {
                (_, None) => true,
                (Some(now), Some(given)) => self.now.same_text(now, given)?,
                (None, Some(given)) => given.trim().is_empty(),
            };
            if !same {
                return Ok(false);
            }
        }
        let Some(given) = &content.made_from else {
            return Ok(true);
        };
        if given.len() != current.made_from.len() {
            return Ok(false);
        }
        for (now, to) in current.made_from.iter().zip(given) {
            if !self.is_same_ref(*now, to)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// 版を足すか、状態だけを変える。今の版を返す。
    fn revise(
        &mut self,
        revised: Revised,
        content: &ArtifactContent,
        made_by: Option<RunId>,
    ) -> Result<Ver, Stop<V::Error>> {
        let Revised {
            mut own,
            same,
            sources,
        } = revised;
        let obj = Obj::from(own.id);
        // 同じ操作で、ほかの成果物から値が伝わっていることがある
        own.now = artifact(&self.now, own.id)?
            .ok_or(Stop::Broken("成果物がない"))?
            .now;
        let before = own.now.held.audience.clone();
        let from = own.now.availability;
        let mut events = Vec::new();
        self.wrote = false;
        let to = match same {
            true => content.availability.unwrap_or(from),
            false => {
                let to = content.availability.unwrap_or(Availability::Available);
                let (version, event) = next_version(&mut own.now.version, obj)?;
                events.push(event);
                self.fix_version(own.id, version, content, to, made_by)?;
                to
            }
        };
        if from != to {
            own.now.availability = to;
            let kind = match to {
                Availability::Lost => EventKind::Lost,
                _ => EventKind::State,
            };
            let [from, to] = [from, to].map(|own| Some(Value::State(State::Artifact(own))));
            events.push(Event {
                from,
                to,
                ..Event::new(kind, obj)
            });
        }
        let version = own
            .now
            .version
            .now
            .ok_or(Stop::Broken("成果物の版がない"))?;
        if !events.is_empty() {
            self.put(Object::Artifact(own))?;
        }
        self.tell_at(Some(version), events, None)?;
        // 版を足さなければ、元も増えない
        let sources = if same { &[][..] } else { &sources };
        self.revalue(obj, before, sources)?;
        Ok(version)
    }

    fn make_artifact(
        &mut self,
        id: ArtifactId,
        (title, summary, kind): (&str, Option<&str>, &str),
        content: &ArtifactContent,
        given: (Option<Ai>, Option<External>),
        sources: &[Audience],
        maker: Option<Maker>,
    ) -> Result<Ver, Stop<V::Error>> {
        let obj = Obj::from(id);
        let audience = self.made_value(obj, given, sources)?;
        let title = self.write(obj, Field::Title, title, None)?;
        let summary = self.rewrite(obj, Field::Summary, None, summary.unwrap_or(""))?;
        let kind = self.write(obj, Field::ArtifactKind, kind, None)?;
        let availability = content.availability.unwrap_or(Availability::Available);
        let mut version = Version::default();
        let (first, _) = next_version(&mut version, obj)?;
        // 報告と一緒に登録したものは、Taskと同じ依頼者と決定権者を持つ
        let own = (Some(self.by.id), self.by.id);
        let (requester, owner) = maker.map_or(own, |own| (own.requester, own.owner));
        let made = self.act;
        self.make(Object::Artifact(Artifact {
            id,
            kind,
            made,
            now: ArtifactNow {
                held: Held {
                    requester,
                    owner,
                    rev: Rev(1),
                    audience,
                },
                title,
                summary,
                version,
                availability,
            },
        }))?;
        let made_by = maker.map(|own| own.run);
        self.fix_version(id, first, content, availability, made_by)?;
        Ok(first)
    }

    /// 内容を、その版として決める。
    fn fix_version(
        &mut self,
        artifact: ArtifactId,
        version: Ver,
        content: &ArtifactContent,
        availability: Availability,
        made_by: Option<RunId>,
    ) -> Result<(), Stop<V::Error>> {
        let obj = Obj::from(artifact);
        let [place, digest] = [
            (Field::Place, &content.place),
            (Field::Digest, &content.digest),
        ]
        .map(|(field, text)| self.rewrite(obj, field, None, text.as_deref().unwrap_or("")));
        // 元の参照は、版ごとに新しく作る
        let made_from = content.made_from().iter();
        let made_from = made_from.map(|to| self.refer(obj, Role::MadeFrom, to));
        let made_from = made_from.collect::<Result<Vec<_>, _>>()?;
        let act = self.act;
        self.now
            .push(Change::Add(Fixed::ArtifactVersion(ArtifactVersion {
                artifact,
                version,
                place: place?,
                digest: digest?,
                availability,
                made_from,
                made_by,
                act,
            })))
    }

    /// その版を作った実行の、Task。
    fn maker(&self, id: ArtifactId, version: Ver) -> Result<Option<TaskId>, Stop<V::Error>> {
        let made = self.now.artifact_version(id, version)?;
        let made = made.ok_or(Stop::Broken("成果物の版がない"))?;
        let Some(by) = made.made_by else {
            return Ok(None);
        };
        let run = run(&self.now, by)?.ok_or(Stop::Broken("実行がない"))?;
        Ok(Some(run.task))
    }

    /// 取り込みを記録できるのは、作ったTaskの担当か、`plan` か `accept` を持つ人。Taskのない成果物では、
    /// 登録した人。
    fn may_integrate(&self, own: &Artifact, by: ActorId) -> Result<(), Stop<V::Error>> {
        let tasks = self.now.tasks_of(own.id)?;
        if tasks.is_empty() {
            return match own.made.by == by {
                true => Ok(()),
                false => Err(Reason::NotRegistrant.stop()),
            };
        }
        for &id in &tasks {
            let own = task(&self.now, id)?.ok_or(Stop::Broken("実行のTaskがない"))?;
            let on = Node::Task(id);
            if own.now.assignee == Some(by)
                || may(&self.now, by, Right::Plan, on)?
                || may(&self.now, by, Right::Accept, on)?
            {
                return Ok(());
            }
        }
        // 作ったTaskは、読めるものだけを示す（WMH-17）
        let (mut refs, mut root) = (Vec::from([(own.id.into(), None)]), None);
        let rights = &[Right::Plan, Right::Accept];
        for id in tasks {
            if self.shown(id.into())? {
                refs.push((id.into(), None));
                root = self.needed(Node::Task(id), rights)?.root;
                break;
            }
        }
        let needed = Needed {
            on: Kind::Task,
            rights,
            to_pass: false,
            root,
        };
        Err(Reason::NotEntrusted(needed).about(refs))
    }
}
