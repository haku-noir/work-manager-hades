//! Projectの登録と変更（WMH-5）。

use super::{visibility::Basis, *};

impl<V: View> Desk<'_, V> {
    pub(super) fn add_project(&mut self, add: &ProjectAdd) -> Done<V> {
        let (parent, origins) = (add.parent, &add.derived_from);
        if let Some(parent) = parent {
            self.project(parent, &[parent])?;
        }
        let sources = self.sources(
            Kind::Project,
            Basis {
                derived_from: origins,
                ..Basis::default()
            },
        )?;
        self.needs_admin()?;

        let id = ProjectId(self.ids.next());
        let obj = Obj::from(id);
        self.open(obj)?;
        let audience = self.made_value(obj, (add.ai.clone(), add.external), &sources)?;
        for origin in origins {
            self.refer(obj, Role::DerivedFrom, &origin.to)?;
        }
        let title = self.write(obj, Field::Title, &add.title, None)?;
        let summary = self.write_summary(obj, add.summary.as_ref())?;
        let (state, rev) = (Life::Active, Rev(1));
        let now = ProjectNow {
            title,
            summary,
            parent,
            state,
            rev,
            audience,
        };
        self.make(Object::Project(Project {
            id,
            made: self.act,
            now,
        }))?;
        if let Some(parent) = parent {
            self.bump(parent.into())?;
        }
        Ok(([obj].into(), Decision::Register))
    }

    pub(super) fn edit_project(&mut self, edit: &ProjectEdit) -> Done<V> {
        let id = edit.project;
        let old = self.project(id, &[])?;
        // 親の子が変わるので、前の親も、新しい親と同じに確かめる
        let moved = edit.parent.is_some_and(|parent| parent != old.now.parent);
        let before = old.now.parent.filter(|_| moved);
        for parent in edit.parent.flatten().into_iter().chain(before) {
            self.project(parent, &[parent])?;
        }
        self.needs_admin()?;
        self.expect(edit.expect, Object::Project(old.clone()).item(false))?;
        let mut new = old.clone();
        new.now.parent = edit.parent.unwrap_or(old.now.parent);
        new.now.state = edit.state.unwrap_or(old.now.state);
        if let Some(parent) = new.now.parent.filter(|_| new.now.parent != old.now.parent)
            && self.is_under(parent, id)?
        {
            let above = |id| {
                let own = project(&self.now, id)?;
                Ok(Vec::from_iter(own.and_then(|own| own.now.parent)))
            };
            self.no_circle(parent, id, parent, above)?;
        }

        let obj = Obj::from(id);
        self.open(obj)?;
        let edited = |field, from: Option<TextId>, to: Option<TextId>| Event {
            field: Some(field),
            from: from.map(Value::Text),
            to: to.map(Value::Text),
            ..Event::new(EventKind::Edited, obj)
        };
        let mut wrote = false;
        if let Some(title) = &edit.title
            && !self.now.same_text(old.now.title, title)?
        {
            new.now.title = self.write(obj, Field::Title, title, None)?;
            self.event(edited(
                Field::Title,
                Some(old.now.title),
                Some(new.now.title),
            ))?;
            wrote = true;
        }
        if let Some(summary) = &edit.summary {
            let same = match old.now.summary {
                Some(old) => self.now.same_text(old, summary)?,
                None => summary.trim().is_empty(),
            };
            if !same {
                new.now.summary = self.write_summary(obj, Some(summary))?;
                self.event(edited(Field::Summary, old.now.summary, new.now.summary))?;
                wrote |= new.now.summary.is_some();
            }
        }
        if new.now.parent != old.now.parent {
            self.event(Event {
                from: old.now.parent.map(|id| Value::Obj(id.into())),
                to: new.now.parent.map(|id| Value::Obj(id.into())),
                ..Event::new(EventKind::Link, obj)
            })?;
        }
        if new.now.state != old.now.state {
            self.event(Event {
                from: Some(Value::State(State::Life(old.now.state))),
                to: Some(Value::State(State::Life(new.now.state))),
                ..Event::new(EventKind::State, obj)
            })?;
        }
        if new != old {
            self.put(Object::Project(new.clone()))?;
        }
        if new.now.parent != old.now.parent {
            for parent in [old.now.parent, new.now.parent].into_iter().flatten() {
                self.bump(parent.into())?;
            }
        }
        if wrote {
            let before = old.now.audience;
            let after = self.written(&before, [])?;
            self.tighten(obj, before, after)?;
        }
        Ok(([obj].into(), Decision::Edit))
    }

    fn write_summary(
        &mut self,
        obj: Obj,
        summary: Option<&String>,
    ) -> Result<Option<TextId>, Stop<V::Error>> {
        let summary = summary.filter(|text| !text.trim().is_empty());
        summary
            .map(|text| self.write(obj, Field::Summary, text, None))
            .transpose()
    }

    /// `id` が `top` そのものか、その下にあるか。
    fn is_under(&self, id: ProjectId, top: ProjectId) -> Result<bool, Stop<V::Error>> {
        let (mut at, mut seen) = (Some(id), Vec::new());
        while let Some(id) = at {
            if id == top {
                return Ok(true);
            }
            if seen.contains(&id) {
                return Err(Stop::Broken("Projectの親子が循環している"));
            }
            seen.push(id);
            at = project(&self.now, id)?.and_then(|own| own.now.parent);
        }
        Ok(false)
    }
}
