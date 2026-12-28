//! The links of the fields of a form: a changed field clears and fills those that depend on it.

use super::*;

/// Where a field lives: the header or a row of a table part.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Loc {
    Header,
    Row(String, usize),
}

/// The table of the row of a location (`None` for the header).
fn table_of(loc: &Loc) -> Option<&str> {
    match loc {
        Loc::Row(t, _) => Some(t),
        Loc::Header => None,
    }
}

/// The index of the row of a location (`None` for the header).
fn row_index_of(loc: &Loc) -> Option<usize> {
    match loc {
        Loc::Row(_, i) => Some(*i),
        Loc::Header => None,
    }
}

/// Parses `goods[2].item` → (`Row("goods", 2)`, `item`); `counterparty` → header.
pub(crate) fn parse_path(path: &str) -> Option<(Loc, String)> {
    // saturate: a path without «data.» is the field itself
    let path = path.strip_prefix("data.").unwrap_or(path);
    match path.split_once('[') {
        None => Some((Loc::Header, path.to_string())),
        Some((table, rest)) => {
            let (idx, field) = rest.split_once("].")?;
            Some((
                Loc::Row(table.to_string(), idx.parse().ok()?),
                field.to_string(),
            ))
        }
    }
}

fn path_of(loc: &Loc, field: &str) -> String {
    match loc {
        Loc::Header => field.to_string(),
        Loc::Row(t, i) => format!("{t}[{i}].{field}"),
    }
}

/// Whether field `f` depends on the form value named `name` (or on the context key `name`:
/// `org`, `date`, `period`).
fn depends_on(f: &FieldMeta, name: &str) -> bool {
    f.choice.iter().any(|p| {
        p.source.form_field() == Some(name)
            || p.when
                .as_ref()
                .is_some_and(|c| c.comparisons().iter().any(|(f, _)| *f == name))
            || matches!(
                (&p.source, name),
                (
                    ChoiceSource::Context {
                        context: ChoiceContextKey::Org
                    },
                    "org"
                ) | (
                    ChoiceSource::Context {
                        context: ChoiceContextKey::Date
                    },
                    "date"
                ) | (
                    ChoiceSource::Context {
                        context: ChoiceContextKey::Period
                    },
                    "date" | "period"
                )
            )
    }) || f.fill_from.iter().any(|r| r.field == name)
        || f.derive
            .as_ref()
            .is_some_and(|d| d.from.iter().any(|s| s == name))
        || f.subconto_of
            .as_ref()
            .is_some_and(|s| s.account_field == name)
        || f.ref_type_of.as_deref() == Some(name)
        || f.enum_values
            .iter()
            .flatten()
            .filter_map(|v| v.when.as_ref())
            .any(|c| c.comparisons().iter().any(|(f, _)| *f == name))
}

/// The values of a form being linked.
struct FormValues<'v> {
    header: &'v mut Row,
    tables: &'v mut IndexMap<String, Vec<Row>>,
}

impl FormValues<'_> {
    pub(super) fn get(&self, loc: &Loc, field: &str) -> Option<&Value> {
        match loc {
            Loc::Header => self.header.get(field),
            Loc::Row(t, i) => self.tables.get(t)?.get(*i)?.get(field),
        }
        .filter(|v| !blank(v))
    }
    /// Stamps a value that a rule derived (`derived::write_derived`): the value, its stamp and no
    /// manual mark (the presentation was set together with the value).
    fn stamp(&mut self, loc: &Loc, f: &FieldMeta, value: &Value) {
        let row = match loc {
            Loc::Header => Some(&mut *self.header),
            Loc::Row(t, i) => self.tables.get_mut(t).and_then(|rows| rows.get_mut(*i)),
        };
        if let Some(row) = row {
            let key = format!("{}$", f.name);
            let repr = row.remove(&key);
            let part = f.derive.as_ref().is_some_and(|d| d.part.is_some());
            derived::write_derived(row, f, value.clone());
            // The presentation of a whole value is kept. A derived part changes the value, so its
            // presentation is dropped.
            if let Some(r) = repr.filter(|_| !part) {
                row.insert(key, r);
            }
        }
    }

    /// The value of the whole field at `loc` (with a derived part set into it).
    fn whole(&self, loc: &Loc, field: &str) -> Option<Value> {
        self.get(loc, field).cloned()
    }

    /// Removes a derived value that its rule no longer gives.
    fn clear_derived(&mut self, loc: &Loc, f: &FieldMeta) {
        let row = match loc {
            Loc::Header => Some(&mut *self.header),
            Loc::Row(t, i) => self.tables.get_mut(t).and_then(|rows| rows.get_mut(*i)),
        };
        if let Some(row) = row {
            derived::clear_derived(row, f);
        }
    }

    /// Marks a derived field typed by hand: it keeps its value.
    fn mark_manual(&mut self, loc: &Loc, f: &FieldMeta) {
        let row = match loc {
            Loc::Header => Some(&mut *self.header),
            Loc::Row(t, i) => self.tables.get_mut(t).and_then(|rows| rows.get_mut(*i)),
        };
        if let Some(row) = row {
            derived::mark_typed(row, f);
        }
    }

    fn set(&mut self, loc: &Loc, field: &str, value: Option<Value>, repr: Option<String>) {
        let row = match loc {
            Loc::Header => Some(&mut *self.header),
            Loc::Row(t, i) => self.tables.get_mut(t).and_then(|rows| rows.get_mut(*i)),
        };
        let Some(row) = row else { return };
        let key = format!("{field}$");
        match value {
            None => {
                row.remove(field);
                row.remove(&key);
            }
            Some(v) => {
                row.insert(field.to_string(), v);
                match repr {
                    Some(r) => row.insert(key, Value::String(r)),
                    None => row.remove(&key),
                };
            }
        }
    }
}

/// Up to `limit` values satisfying the strict conditions of `f` (for `autoFill`).
fn candidates(
    cache: &Cache<'_>,
    f: &FieldMeta,
    scope: &Scope<'_>,
    limit: usize,
) -> Result<Vec<Value>> {
    let (target, conds, _) = resolve(cache, f, scope, false)?;
    let mut lc = ListConds::default();
    for c in &conds {
        lc.add(cache, &target, c)?;
    }
    if lc.nothing {
        return Ok(Vec::new());
    }
    let app = cache.app();
    let pool: Vec<Value> = match &target {
        Target::Catalog { catalog, subtype } => {
            let org = if target.org_scoped(app) { lc.org } else { None };
            if target.org_scoped(app) && org.is_none() {
                return Ok(Vec::new());
            }
            cache
                .ctx
                .catalog_items(catalog, org.as_ref())?
                .into_iter()
                .filter(|i| subtype.is_none() || i.subtype == *subtype)
                .filter(|i| lc.ids.as_ref().is_none_or(|ids| ids.contains(&i.id)))
                .map(|i| Value::String(i.id.to_string()))
                .collect()
        }
        Target::Document(Some(t)) => {
            let Some(org) = lc.org else {
                return Ok(Vec::new());
            };
            let filter = DocFilter {
                org: Some(org),
                types: Some(vec![t.clone()]),
                status: lc.status,
                to: lc.date_to,
                include_deleted: Some(false),
                ..DocFilter::default()
            };
            cache
                .ctx
                .all_documents(&filter)?
                .into_iter()
                .map(|d| Value::String(d.id.to_string()))
                .collect()
        }
        Target::Document(None) | Target::Account | Target::Unknown | Target::None => {
            return Ok(Vec::new());
        }
    };
    let mut out = Vec::new();
    'pool: for v in pool {
        for c in &conds {
            if !check(cache, c, &v)?.0 {
                continue 'pool;
            }
        }
        out.push(v);
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

/// Whether a strict condition of `f` reads a form field that is still blank (the contract before
/// the counterparty is chosen). `autoFill` waits for it, just as 1C takes the «основний договір»
/// only for a chosen owner. Otherwise the only contract of the organization would be filled in and
/// would then fill the counterparty through `fillFrom`.
fn owner_blank(f: &FieldMeta, scope: &Scope<'_>) -> bool {
    f.choice.iter().any(|p| {
        p.strict
            && p.when.as_ref().is_none_or(|w| scope.holds(w))
            && p.source
                .form_field()
                .is_some_and(|src| scope.get(src).is_none())
    })
}

/// One change made by the links (for `choice.links.calculate`).
struct Applied {
    loc: Loc,
    field: String,
    value: Option<Value>,
    repr: Option<String>,
}

/// The value of a field cleared because it broke a strict condition.
struct Cleared {
    /// The place of its notice, rewritten if the field is filled again in the same pass.
    notice: usize,
    message: String,
    value: Value,
}

/// A run of the links over a form: a change of a field reaches the fields that depend on it, their
/// changes reach further, and no field is changed twice.
struct LinkRun<'r, 'v, 'c, 'f> {
    cache: &'r Cache<'c>,
    form: FormMeta<'f>,
    values: &'r mut FormValues<'v>,
    context: &'r dyn Fn(&Row) -> Context,
    /// The header before the change.
    previous: &'r Row,
    row_label: &'r dyn Fn(&str, usize) -> String,
    queue: VecDeque<(Loc, String)>,
    touched: HashSet<(Loc, String)>,
    notices: Vec<FieldError>,
    applied: Vec<Applied>,
}

/// The algorithm of choice over a form. Returns notices and the changes made.
fn apply_links_form(
    cache: &Cache<'_>,
    form: &FormMeta<'_>,
    values: &mut FormValues<'_>,
    context: &dyn Fn(&Row) -> Context,
    changed: &[String],
    previous: &Row,
    row_label: &dyn Fn(&str, usize) -> String,
) -> Result<(Vec<FieldError>, Vec<Applied>)> {
    // A derived field that the accountant typed is manual from now on; one that they cleared is
    // derived again (`derived::mark_changed`).
    derived::mark_changed(
        form.header,
        form.tables,
        values.header,
        values.tables,
        changed,
    );
    derived::settle_taken(form.header, form.tables, values.header, values.tables);

    let queue: VecDeque<(Loc, String)> = changed.iter().filter_map(|p| parse_path(p)).collect();
    let mut run = LinkRun {
        cache,
        form: *form,
        values,
        context,
        previous,
        row_label,
        touched: queue.iter().cloned().collect(),
        queue,
        notices: Vec::new(),
        applied: Vec::new(),
    };
    run.follow_changes()?;
    Ok((run.notices, run.applied))
}

impl<'f> LinkRun<'_, '_, '_, 'f> {
    /// Fills every blank header field with the only candidate, and then what depends on it.
    fn fill_only_candidates(mut self) -> Result<()> {
        for f in self.form.header.iter().filter(|f| f.auto_fill) {
            if self.values.get(&Loc::Header, &f.name).is_some() {
                continue;
            }
            let header = self.values.header.clone();
            let scope = Scope {
                ctx: (self.context)(&header),
                header: &header,
                row: None,
                fields: self.form.header,
            };
            if scope.visible(f)
                && self.fill_by_link((&Loc::Header, ""), &Loc::Header, f, &scope, None)?
            {
                self.enqueue(&Loc::Header, &f.name);
            }
        }
        self.follow_changes()
    }

    fn follow_changes(&mut self) -> Result<()> {
        let mut steps = 0usize;
        while let Some((loc, name)) = self.queue.pop_front() {
            steps += 1;
            if steps > 10_000 {
                break;
            }
            self.set_by_option(&loc, &name);
            for (dependent, f, fields) in self.dependents(&loc, &name) {
                if !self.is_touched(&dependent, &f.name) {
                    self.relink((&loc, &name), &dependent, f, fields)?;
                }
            }
        }
        Ok(())
    }

    fn is_touched(&self, loc: &Loc, field: &str) -> bool {
        self.touched.contains(&(loc.clone(), field.to_string()))
    }

    /// Notes a change made by the links.
    fn note(&mut self, loc: &Loc, field: &str, value: Option<Value>, repr: Option<String>) {
        self.applied.push(Applied {
            loc: loc.clone(),
            field: field.to_string(),
            value,
            repr,
        });
    }

    /// The fields that depend on a field changed by the links follow it in their turn.
    fn enqueue(&mut self, loc: &Loc, field: &str) {
        let key = (loc.clone(), field.to_string());
        self.touched.insert(key.clone());
        self.queue.push_back(key);
    }

    /// Fills the fields that the option chosen in `name` sets, in the same list as `name`
    /// (`EnumValue::sets`: «Операційна оренда — орендар» → «Вид договору» = «З постачальником»).
    fn set_by_option(&mut self, loc: &Loc, name: &str) {
        let fields: &'f [FieldMeta] = match loc {
            Loc::Header => self.form.header,
            Loc::Row(t, _) => match self.form.table(t) {
                Some(table) => &table.fields,
                None => return,
            },
        };
        let field = |name: &str| fields.iter().find(|f| f.name == name);
        let option = field(name)
            .zip(self.values.get(loc, name))
            .and_then(|(f, v)| option_of(f, v));
        let Some(option) = option else {
            return;
        };

        for (target, value) in &option.sets {
            let Some(target) = field(target) else {
                continue;
            };
            let current = self.values.get(loc, &target.name);
            if self.is_touched(loc, &target.name) || current.is_some_and(|c| text(c) == text(value))
            {
                continue;
            }
            let repr = option_of(target, value).map(|e| e.label.clone());
            self.values
                .set(loc, &target.name, Some(value.clone()), repr.clone());
            self.note(loc, &target.name, Some(value.clone()), repr);
            self.enqueue(loc, &target.name);
        }
    }

    /// The dependents of a field with the list each lives in: for a header field, the header fields
    /// and every row; for a field of a row, the same row.
    fn dependents(&self, loc: &Loc, name: &str) -> Vec<(Loc, &'f FieldMeta, &'f [FieldMeta])> {
        let form = self.form;
        let mut found: Vec<(Loc, &FieldMeta, &[FieldMeta])> = Vec::new();
        match loc {
            Loc::Header => {
                for f in form.header.iter().filter(|f| depends_on(f, name)) {
                    found.push((Loc::Header, f, form.header));
                }
                for t in form.tables {
                    if t.fields.iter().any(|f| f.name == name) {
                        continue; // the row's own field shadows the header one
                    }
                    // saturate: a table missing from the values has no rows
                    let rows = self.values.tables.get(&t.name).map_or(0, Vec::len);
                    for i in 0..rows {
                        for f in t.fields.iter().filter(|f| depends_on(f, name)) {
                            found.push((Loc::Row(t.name.clone(), i), f, &t.fields));
                        }
                    }
                }
            }
            Loc::Row(table, i) => {
                if let Some(t) = form.table(table) {
                    for f in t.fields.iter().filter(|f| depends_on(f, name)) {
                        found.push((Loc::Row(table.clone(), *i), f, &t.fields));
                    }
                }
            }
        }
        found
    }

    /// Brings the field `f` in line with the field `changed`: a derived field follows its source,
    /// a value that breaks a strict condition is cleared, a blank one is filled.
    fn relink(
        &mut self,
        changed: (&Loc, &str),
        loc: &Loc,
        f: &FieldMeta,
        fields: &[FieldMeta],
    ) -> Result<()> {
        let misfit = self.clear_misfit(loc, f, fields)?;
        // Evaluate in the scope of the current values.
        let header = self.values.header.clone();
        let row = match loc {
            Loc::Row(t, i) => self.values.tables.get(t).and_then(|r| r.get(*i)).cloned(),
            Loc::Header => None,
        };
        let scope = Scope {
            ctx: (self.context)(&header),
            header: &header,
            row: row.as_ref().map(|r| (r, fields)),
            fields,
        };
        if !scope.visible(f) {
            return Ok(()); // hidden fields are left as they are
        }
        if f.derive.is_some() && self.follow_source(loc, f, &scope)? {
            if let Some(cleared) = misfit {
                self.tell_derived_instead(loc, f, &cleared);
            }
            return Ok(());
        }

        let cleared = match misfit {
            Some(cleared) => Some(cleared),
            None => self.clear_broken(loc, f, &scope)?,
        };
        let filled = self.fill_by_link(changed, loc, f, &scope, cleared.as_ref())?;
        if cleared.is_some() || filled {
            self.enqueue(loc, &f.name);
        }
        Ok(())
    }

    /// A derived field follows its source until it is set by hand. `false` if its rule gives no
    /// value now: the field is then filled like any other (the only contract of the counterparty,
    /// `autoFill`) until the rule gives one.
    fn follow_source(&mut self, loc: &Loc, f: &FieldMeta, scope: &Scope<'_>) -> Result<bool> {
        let map = match scope.row {
            Some((row, _)) => row,
            None => scope.header,
        };
        let source = DeriveScope {
            form: self.form.code,
            // The derive pass of the following recalculation knows the id.
            id: None,
            org: scope.ctx.org,
            based_on: scope.ctx.based_on,
            date: scope.ctx.date,
            header: scope.header,
            row: scope.row.map(|(row, _)| row),
            row_index: row_index_of(loc),
            table: table_of(loc),
            code: None,
            tables: Some(self.values.tables),
            field: &f.name,
        };
        let forced = derived::forced_value(&self.cache.ctx, f, &source)?;
        let is_forced = forced.is_some();
        if !is_forced && derived::is_kept_slot(map, f) {
            return Ok(true);
        }

        let given = match forced {
            Some(v) => Some(v),
            None => derived::derive_value(&self.cache.ctx, f, &source)?,
        };
        let Some(value) = given else {
            // A value that the rule gave before and nobody has touched since is removed (the same
            // rule as in the derive pass).
            if !derived::untouched(map, f) {
                return Ok(false);
            }
            self.values.clear_derived(loc, f);
            self.note(loc, &f.name, self.values.whole(loc, &f.name), None);
            self.enqueue(loc, &f.name);
            return Ok(true);
        };

        let judged = if is_forced {
            judge_forced(map, f, &value)
        } else if self.breaks_strict(loc, f, scope)? {
            Judgement::Follow
        } else {
            derived::judge(map, f, &value)
        };
        match judged {
            Judgement::Same => self.values.stamp(loc, f, &value),
            Judgement::Typed => self.values.mark_manual(loc, f),
            Judgement::Follow => self.write_derived(loc, f, &value),
        }
        Ok(true)
    }

    /// Whether the whole value of a derived field breaks a strict condition of the field (an account
    /// in a currency other than that of the contract): it is not a choice worth keeping, so the
    /// rule replaces it even if it was typed.
    fn breaks_strict(&self, loc: &Loc, f: &FieldMeta, scope: &Scope<'_>) -> Result<bool> {
        match self.values.get(loc, &f.name) {
            Some(current) if !is_derived_part(f) => {
                Ok(broken_strict(self.cache, f, scope, current)?.is_some())
            }
            _ => Ok(false),
        }
    }

    fn write_derived(&mut self, loc: &Loc, f: &FieldMeta, value: &Value) {
        // A derived part: the whole value with the part set, its presentation by the form.
        let repr = if is_derived_part(f) {
            None
        } else {
            let repr = derived_repr(self.cache, f, value);
            self.values
                .set(loc, &f.name, Some(value.clone()), repr.clone());
            repr
        };
        self.values.stamp(loc, f, value);
        self.note(loc, &f.name, self.values.whole(loc, &f.name), repr);
        self.enqueue(loc, &f.name);
    }

    /// Clears an option of a derived field that the accountant chose and the other fields of the
    /// form admit no more (the tax group of fixed assets on an account of intangible ones), with a
    /// notice: the rule then gives its own value. An option the rule gave itself follows it without
    /// a word.
    fn clear_misfit(
        &mut self,
        loc: &Loc,
        f: &FieldMeta,
        fields: &[FieldMeta],
    ) -> Result<Option<Cleared>> {
        if f.derive.is_none() {
            return Ok(None);
        }
        let Some(current) = self.values.get(loc, &f.name).cloned() else {
            return Ok(None);
        };
        let header = self.values.header.clone();
        let row = match loc {
            Loc::Row(t, i) => self.values.tables.get(t).and_then(|r| r.get(*i)).cloned(),
            Loc::Header => None,
        };
        let map = match &row {
            Some(row) => row,
            None => &header,
        };
        let scope = Scope {
            ctx: (self.context)(&header),
            header: &header,
            row: row.as_ref().map(|r| (r, fields)),
            fields,
        };
        let chosen = !derived::untouched(map, f);
        if !chosen || !scope.visible(f) || misfit(f, &scope, &current).is_none() {
            return Ok(None);
        }

        let cleared = self.clear_broken(loc, f, &scope)?;
        // The mark of a value typed by hand goes with the value.
        self.values.clear_derived(loc, f);
        Ok(cleared)
    }

    /// The notice of [`Self::clear_misfit`] says what the rule put instead, if it put anything.
    fn tell_derived_instead(&mut self, loc: &Loc, f: &FieldMeta, cleared: &Cleared) {
        let Some(value) = self.values.get(loc, &f.name) else {
            return;
        };
        let label = |v: &Value| match derived_repr(self.cache, f, v) {
            Some(label) => label,
            None => text(v),
        };
        let notice = replaced_notice(
            &f.label,
            &cleared.message,
            &label(&cleared.value),
            &label(value),
        );
        self.notices[cleared.notice].message = self.with_row(loc, notice);
    }

    /// Clears a value that breaks a strict condition of the field, with a notice.
    fn clear_broken(
        &mut self,
        loc: &Loc,
        f: &FieldMeta,
        scope: &Scope<'_>,
    ) -> Result<Option<Cleared>> {
        let Some(current) = self.values.get(loc, &f.name).cloned() else {
            return Ok(None);
        };
        let Some(message) = broken_strict(self.cache, f, scope, &current)? else {
            return Ok(None);
        };

        self.values.set(loc, &f.name, None, None);
        let own = format!("Поле «{}»: ", f.label);
        let reason = match message.strip_prefix(&own) {
            Some(rest) => rest.to_string(),
            None => lowercase_first(&message),
        };
        let text = format!("Поле «{}» очищено: {reason}", f.label);
        self.notices.push(
            crate::platform::notice::Notice::new(
                crate::platform::notices::PlatformNotice::FieldClearedByLink,
                self.with_row(loc, text),
            )
            .at(path_of(loc, &f.name))
            .into_field_error(),
        );
        self.note(loc, &f.name, None, None);
        Ok(Some(Cleared {
            notice: self.notices.len() - 1,
            message,
            value: current,
        }))
    }

    /// Fills a blank field from the object chosen in the field `changed`, or with the only fitting
    /// value (`autoFill`). Tells whether it was filled.
    fn fill_by_link(
        &mut self,
        changed: (&Loc, &str),
        loc: &Loc,
        f: &FieldMeta,
        scope: &Scope<'_>,
        cleared: Option<&Cleared>,
    ) -> Result<bool> {
        let current = self.values.get(loc, &f.name);
        // Nobody types into a read-only field, so it always follows the chosen object.
        if let Some(current) = current
            && !f.read_only
            && !self.is_of_previous(changed, loc, f, current)?
        {
            return Ok(false);
        }
        let Some(value) = self.fitting_value(changed.1, f, scope)? else {
            return Ok(false);
        };
        if current.is_some_and(|current| text(current) == text(&value)) {
            return Ok(false);
        }

        let repr = self.cache.repr(&text(&value));
        if let Some(cleared) = cleared {
            // Cleared and filled in the same pass (the only contract of the new counterparty): the
            // notice says what was put there instead of advising the accountant to choose what is
            // already chosen.
            let old = self.cache.repr(&text(&cleared.value));
            let notice = replaced_notice(&f.label, &cleared.message, &old, &repr);
            self.notices[cleared.notice].message = self.with_row(loc, notice);
        }
        self.values
            .set(loc, &f.name, Some(value.clone()), Some(repr.clone()));
        self.note(loc, &f.name, Some(value), Some(repr));
        Ok(true)
    }

    /// Whether the value `current` of a header field is still the one taken from the object chosen
    /// before the change of a header field: it follows the new object, like a blank field; a typed
    /// one stays.
    fn is_of_previous(
        &self,
        (changed_at, changed): (&Loc, &str),
        loc: &Loc,
        f: &FieldMeta,
        current: &Value,
    ) -> Result<bool> {
        if *loc != Loc::Header || *changed_at != Loc::Header {
            return Ok(false);
        }
        let Some(old) = self.previous.get(changed).filter(|v| !blank(v)) else {
            return Ok(false);
        };
        for r in f.fill_from.iter().filter(|r| r.field == changed) {
            if let Some(obj) = self.cache.obj(&text(old))?
                && obj.attr(&r.attr).is_some_and(|v| text(v) == text(current))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The value for a blank field: an attribute of the object chosen in the field `changed`
    /// (`fillFrom`), else the only candidate (`autoFill`).
    fn fitting_value(
        &self,
        changed: &str,
        f: &FieldMeta,
        scope: &Scope<'_>,
    ) -> Result<Option<Value>> {
        for r in f.fill_from.iter().filter(|r| r.field == changed) {
            let Some(source) = scope.get(changed) else {
                continue;
            };
            let Some(obj) = self.cache.obj(&text(source))? else {
                continue;
            };
            let Some(v) = obj.attr(&r.attr).filter(|v| !blank(v)) else {
                continue;
            };
            if broken_strict(self.cache, f, scope, v)?.is_none() {
                return Ok(Some(v.clone()));
            }
        }

        if !f.auto_fill || f.kind != FieldKind::Ref || owner_blank(f, scope) {
            return Ok(None);
        }
        let mut found = candidates(self.cache, f, scope, 2)?;
        Ok(if found.len() == 1 { found.pop() } else { None })
    }

    /// `Товари, рядок 2: ` + the notice with a lowercase first letter; header notices as they are.
    fn with_row(&self, loc: &Loc, notice: String) -> String {
        let table = match loc {
            Loc::Row(t, i) => self.form.table(t).map(|table| (table, *i)),
            Loc::Header => None,
        };
        match table {
            Some((table, i)) => format!(
                "{}: {}",
                (self.row_label)(&table.label, i),
                lowercase_first(&notice)
            ),
            None => notice,
        }
    }
}

/// Why `value` cannot stay in the field `f`: the strict condition it breaks, or the condition of the
/// option itself (`EnumValue::when`: the tax group of another class of accounts). `None` if it fits.
fn broken_strict(
    cache: &Cache<'_>,
    f: &FieldMeta,
    scope: &Scope<'_>,
    value: &Value,
) -> Result<Option<String>> {
    let broken = violations(cache, f, scope, value, false)?
        .into_iter()
        .find(|v| v.strict)
        .map(|v| v.message);
    Ok(broken.or_else(|| misfit(f, scope, value)))
}

/// The message about an option that the other fields of the form do not admit. As with any
/// condition of choice, a source that is still blank says nothing: the value waits for it.
fn misfit(f: &FieldMeta, scope: &Scope<'_>, value: &Value) -> Option<String> {
    let option = option_of(f, value)?;
    let when = option.when.as_ref()?;
    let chosen = when
        .comparisons()
        .iter()
        .any(|(source, _)| scope.get(source).is_some());
    (chosen && !scope.holds(when)).then(|| crate::field_states::misfit_text(f, option))
}

/// The option of the field `f` with the value `v`.
pub(super) fn option_of<'f>(f: &'f FieldMeta, v: &Value) -> Option<&'f EnumValue> {
    f.enum_values.iter().flatten().find(|e| e.value == text(v))
}

/// Whether the rule of the field derives only a part of its value.
fn is_derived_part(f: &FieldMeta) -> bool {
    f.derive.as_ref().is_some_and(|d| d.part.is_some())
}

/// A forced value overwrites a typed one.
fn judge_forced(map: &Row, f: &FieldMeta, value: &Value) -> Judgement {
    if derived::slot_value(map, f).is_some_and(|c| text(c) == text(value)) {
        Judgement::Same
    } else {
        Judgement::Follow
    }
}

/// The presentation of a derived value: the label of an option, the name of a chosen object.
fn derived_repr(cache: &Cache<'_>, f: &FieldMeta, v: &Value) -> Option<String> {
    if f.kind == FieldKind::Ref {
        Some(cache.repr(&text(v)))
    } else {
        option_of(f, v).map(|e| e.label.clone())
    }
}

/// `«name»`, unless the name already carries its own quotes (`ТОВ «Солодкий світ»`).
fn quoted(name: &str) -> String {
    let name = name.trim();
    if name.contains(['«', '»', '"', '“', '”', '„']) {
        name.to_string()
    } else {
        format!("«{name}»")
    }
}

/// The reason for a violation without the advice to choose another value: «Договір «О-1» укладено з
/// іншим контрагентом. Оберіть договір контрагента …» → «Договір «О-1» укладено з іншим
/// контрагентом». `None` if the advice cannot be separated from the reason.
fn reason_without_advice(message: &str) -> Option<String> {
    const SEPARATORS: &[&str] = &[". ", "; ", " — ", ": ", ", "];
    let advice = |rest: &str| rest.starts_with("Оберіть") || rest.starts_with("оберіть");
    let mut reason = message;
    for sep in SEPARATORS {
        // The first separator of this kind followed by the advice; `at` is a char boundary.
        let head = message.match_indices(sep).find_map(|(at, _)| {
            let (head, tail) = message.split_at_checked(at)?;
            advice(tail.strip_prefix(sep)?).then_some(head)
        });
        if let Some(head) = head
            && head.len() < reason.len()
        {
            reason = head;
        }
    }
    let reason = reason.trim().trim_end_matches('.').trim_end();
    (!reason.is_empty() && !reason.to_lowercase().contains("оберіть")).then(|| reason.to_string())
}

/// The notice for a value cleared and filled again by `fillFrom` / `autoFill` in the same pass:
/// «Договір «О-1» укладено з іншим контрагентом — замінено на «Договір № З-1»».
fn replaced_notice(label: &str, message: &str, old: &str, new: &str) -> String {
    match reason_without_advice(message) {
        Some(reason) => format!("{reason} — замінено на {}", quoted(new)),
        None => format!(
            "Поле «{label}»: {} не відповідає умовам вибору — замінено на {}",
            quoted(old),
            quoted(new)
        ),
    }
}

pub(super) fn row_label(table_label: &str, index: usize) -> String {
    format!("{table_label}, рядок {}", index + 1)
}

/// `doc.recalculate {changed}` / `doc.new`: clears and fills dependent fields and returns notices
/// («Поле «Договір» очищено: …»; if the only fitting value is filled in right away, «Договір «О-1»
/// укладено з іншим контрагентом — замінено на «З-1»»). Without `changed` nothing happens (saved
/// data is never changed silently).
pub fn apply_links_document(
    ctx: &ReadCtx<'_>,
    doc: &mut Document,
    changed: &[String],
) -> Result<Vec<FieldError>> {
    if changed.is_empty() {
        return Ok(Vec::new());
    }
    let app = ctx.app();
    let form = form_meta(app, &ChoiceForm::Document(doc.doc_type.clone()))?;
    let cache = Cache::new(ctx);
    let base = Context::of_document(doc);
    let context = |header: &Row| Context {
        // saturate(input): a damaged period of the header is no period (the field is checked when saved)
        period: header.get_period("period").ok().flatten().or(base.period),
        ..base
    };
    let mut values = FormValues {
        header: &mut doc.header,
        tables: &mut doc.tables,
    };
    let (notices, _) = apply_links_form(
        &cache,
        &form,
        &mut values,
        &context,
        changed,
        &Row::new(),
        &row_label,
    )?;
    Ok(notices)
}

/// `doc.new`: fills the blank header fields that take the only candidate (`autoFill`) and depend on
/// nothing the form has yet: the only store or the only cash desk of the organization. A field that
/// waits for its owner (the contract for the counterparty) stays blank. What depends on the filled
/// fields follows them.
pub(crate) fn fill_only_candidates(ctx: &ReadCtx<'_>, doc: &mut Document) -> Result<()> {
    let app = ctx.app();
    let form = form_meta(app, &ChoiceForm::Document(doc.doc_type.clone()))?;
    let cache = Cache::new(ctx);
    let base = Context::of_document(doc);
    let context = |_: &Row| base;
    let mut values = FormValues {
        header: &mut doc.header,
        tables: &mut doc.tables,
    };
    LinkRun {
        cache: &cache,
        form,
        values: &mut values,
        context: &context,
        previous: &Row::new(),
        row_label: &row_label,
        queue: VecDeque::new(),
        touched: HashSet::new(),
        notices: Vec::new(),
        applied: Vec::new(),
    }
    .fill_only_candidates()
}

/// Splits the table parts of a catalog item out of `data` (they live in `data.<table>`).
pub(super) fn take_tables(form: &FormMeta<'_>, data: &mut Row) -> IndexMap<String, Vec<Row>> {
    let mut tables = IndexMap::new();
    for t in form.tables {
        if let Some(Value::Array(rows)) = data.remove(&t.name) {
            tables.insert(
                t.name.clone(),
                rows.into_iter()
                    // saturate: a row that is not an object is an empty row
                    .map(|r| r.as_object().cloned().unwrap_or_default())
                    .collect(),
            );
        }
    }
    tables
}

/// `choice.links.calculate` for catalog items and report params: the field links of `values` after
/// the user changed `changed` (paths relative to `values`). `previous` holds the values of the
/// changed header fields before the change: a field still filled from the previously chosen object
/// follows the new one. The values of a catalog item form may carry its standard `code` and `name`.
///
/// A catalog item form also gets what saving would write, without saving:
/// * the read-only fields that the type and its extensions compute (`fill`, `card_preview`), such
///   as «Рахунок зносу» of a fixed asset after «Рахунок обліку», or «МФО банку» after the IBAN;
///   `id` is the stored item being edited (its own `fill` may read it), `None` for a new one;
/// * the name that a filling link of the type gives (`nameFillFrom`: the full name of an employee
///   from the chosen person, change path `name`) and the state of `name` (`fieldStates.name`:
///   read-only while the link gives it, editable again once its field is cleared) when `changed`
///   touches the field of a link.
pub fn links(
    ctx: &dyn crate::InteractiveReads,
    req: &ChoiceRequest,
    id: Option<Id>,
    changed: &[String],
    previous: &Row,
) -> Result<LinksResult> {
    let ctx = crate::platform::api::interactive::platform_reads(ctx);
    let app = ctx.app();
    let form = form_meta(app, &req.form)?;
    if matches!(form.kind, FormKind::Document | FormKind::Policy) {
        return Err(Error::field(
            "form",
            "Зв'язки полів документа застосовує «doc.recalculate» з параметром «changed»; для облікової політики зв'язків немає",
        ));
    }
    let cache = Cache::new(ctx);
    let mut header = req.values.clone();
    let mut tables = take_tables(&form, &mut header);
    let today = app.today();
    let (org, date) = (req.org, req.date);
    let kind = form.kind;
    let context = |h: &Row| match kind {
        FormKind::Catalog => {
            let mut c = Context::of_catalog(&form, h, org, today);
            if c.org.is_none() {
                c.org = org;
            }
            c
        }
        // A document and the policy are refused above.
        FormKind::Report | FormKind::Register | FormKind::Document | FormKind::Policy => {
            Context::of_report(h, org, date)
        }
    };
    let mut values = FormValues {
        header: &mut header,
        tables: &mut tables,
    };
    let (notices, applied) = apply_links_form(
        &cache,
        &form,
        &mut values,
        &context,
        changed,
        previous,
        &row_label,
    )?;
    // The derived fields of a card that are not manual: a source outside the changed field (the
    // card it reads) may have changed too.
    let derived = if kind == FormKind::Catalog {
        let c = context(values.header);
        derived_values(ctx, &form, id, &c, &mut values)?
    } else {
        Vec::new()
    };
    let mut changes = Changes::default();
    for a in applied {
        changes.push(LinkChange {
            path: path_of(&a.loc, &a.field),
            // saturate: an assignment without a value clears the field (null)
            value: a.value.unwrap_or(Value::Null),
            repr: a.repr,
        });
    }
    for d in derived {
        let meta = match parse_path(&d.path) {
            Some((Loc::Header, f)) => form.field(None, &f),
            Some((Loc::Row(t, _), f)) => form.field(Some(t.as_str()), &f),
            None => None,
        };
        changes.push(LinkChange {
            repr: meta.and_then(|m| derived_repr(&cache, m, &d.value)),
            path: d.path,
            value: d.value,
        });
    }
    if derived::has_derived(form.header, form.tables) {
        push_changed_marks(&form, &req.values, &header, &tables, &mut changes);
    }
    let mut field_states = crate::field_states::FieldStates::new();
    if let ChoiceForm::Catalog(t) = &req.form
        && let Some(meta) = app.catalog_meta(t)
    {
        for c in card_preview(ctx, meta, id, &header, &tables)? {
            changes.push(c);
        }
        let item = form_item(ctx, meta, id, &header, &tables)?;
        field_states.extend(crate::field_states::linked_card_states(ctx, meta, &item)?);
        if meta
            .name_fill_from
            .iter()
            .any(|l| changed.iter().any(|c| c == &l.field))
        {
            link_name(ctx, meta, &header, &mut changes, &mut field_states)?;
        }
    }
    Ok(LinksResult {
        changes: changes.0,
        // Every link notice is from the platform notice catalogue (`apply_links_form`:
        // `FieldClearedByLink`; a filled value changes only its text).
        notices: crate::notice::Notices::made(notices),
        field_states,
    })
}

/// The changes of a form, the last one of every path.
#[derive(Default)]
struct Changes(Vec<LinkChange>);

impl Changes {
    pub(super) fn push(&mut self, change: LinkChange) {
        self.0.retain(|c| c.path != change.path);
        self.0.push(change);
    }
}

/// Derives the derived fields of a card that are not manual.
fn derived_values(
    ctx: &ReadCtx<'_>,
    form: &FormMeta<'_>,
    id: Option<Id>,
    c: &Context,
    values: &mut FormValues<'_>,
) -> Result<Vec<derived::DerivedChange>> {
    let stored = match id {
        Some(id) => ctx.catalog_item_opt(&id)?,
        None => None,
    };
    let stored_tables = stored.as_ref().map(|s| {
        let mut data = s.data.clone();
        take_tables(form, &mut data)
    });
    // The code in the form, or else that of the stored card.
    let card_code = values
        .header
        .get("code")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| stored.as_ref().map(|s| s.code.clone()))
        .filter(|c| !c.is_empty());
    derived::derive_form(
        ctx,
        derived::FormOf {
            form: form.code,
            id,
            based_on: c.based_on,
            org: c.org,
            date: c.date,
            code: card_code.as_deref(),
        },
        form.header,
        form.tables,
        values.header,
        values.tables,
        derived::StoredForm::of_card(stored.as_ref().map(|s| &s.data), stored_tables.as_ref()),
    )
}

/// Adds the manual marks and stamps of the card and of its rows, as the form must send them back:
/// only those that differ from what the form sent (`values`).
fn push_changed_marks(
    form: &FormMeta<'_>,
    values: &Row,
    header: &Row,
    tables: &IndexMap<String, Vec<Row>>,
    changes: &mut Changes,
) {
    let mut sent = values.clone();
    let sent_tables = take_tables(form, &mut sent);
    for key in [derived::MANUAL, derived::DERIVED, derived::BASIS] {
        if header.get(key) != sent.get(key) {
            changes.push(LinkChange {
                path: key.into(),
                // saturate: a key the card no longer has is cleared (null)
                value: header.get(key).cloned().unwrap_or(Value::Null),
                repr: None,
            });
        }
        for t in form.tables {
            if !t.fields.iter().any(|f| f.derive.is_some()) {
                continue;
            }
            for (i, row) in tables.get(&t.name).into_iter().flatten().enumerate() {
                let before = sent_tables.get(&t.name).and_then(|r| r.get(i));
                if row.get(key) != before.and_then(|r| r.get(key)) {
                    changes.push(LinkChange {
                        path: format!("{}[{i}].{key}", t.name),
                        // saturate: a key the row no longer has is cleared (null)
                        value: row.get(key).cloned().unwrap_or(Value::Null),
                        repr: None,
                    });
                }
            }
        }
    }
}

/// Fills the name of a card from the object of its filling link (`nameFillFrom`) and tells the form
/// whether the name can be typed.
fn link_name(
    ctx: &ReadCtx<'_>,
    meta: &CatalogTypeMeta,
    header: &Row,
    changes: &mut Changes,
    field_states: &mut crate::field_states::FieldStates,
) -> Result<()> {
    let current = text_of(header, "name");
    match crate::catalog::linked_name(ctx, meta, header)? {
        Some((link, name)) => {
            if name != current.trim() {
                changes.push(LinkChange {
                    path: "name".into(),
                    value: Value::String(name),
                    repr: None,
                });
            }
            field_states.insert("name".into(), crate::catalog::name_link_state(meta, link));
        }
        // The field of the link is cleared: the name stays and can be typed again.
        None => {
            field_states.insert(
                "name".into(),
                crate::field_states::FieldState {
                    read_only: Some(false),
                    ..crate::field_states::FieldState::default()
                },
            );
        }
    }
    Ok(())
}

/// The text of `key` in a form row; empty if the form does not send the key.
fn text_of(row: &Row, key: &str) -> String {
    match row.get(key) {
        Some(v) => text(v),
        None => String::new(),
    }
}

/// The catalog item a card form holds, as `catalog.save` would read it: the stored item being edited
/// (`id`) or a new one, with the values of the form.
fn form_item(
    ctx: &ReadCtx<'_>,
    meta: &CatalogTypeMeta,
    id: Option<Id>,
    header: &Row,
    tables: &IndexMap<String, Vec<Row>>,
) -> Result<CatalogItem> {
    let mut data = header.clone();
    let (name, code) = (text_of(&data, "name"), text_of(&data, "code"));
    data.remove("name");
    data.remove("code");
    crate::catalog::strip_display(&mut data);
    for (t, rows) in tables {
        data.insert(
            t.clone(),
            Value::Array(rows.iter().cloned().map(Value::Object).collect()),
        );
    }
    // The stored item being edited: its own `fill` may compare with it (the history of the
    // estimates of a fixed asset), so the form is that item with the changes applied.
    let mut item = match id {
        Some(id) => ctx
            .catalog_item_opt(&id)?
            .filter(|i| i.catalog_type == meta.code && !i.is_group),
        None => None,
    }
    .unwrap_or_else(|| {
        let mut i = CatalogItem::new(&meta.code, "");
        if let Some(id) = id {
            i.id = id;
        }
        i
    });
    item.name = name.trim().to_string();
    item.code = code.trim().to_string();
    item.data = data;
    // The organization of an org-scoped card mirrors `data.org`, as on a save
    // (`Catalogs::validate_item`): the steps of `fill` and the computed values read it.
    item.org = if meta.org_scoped {
        // saturate(input): a damaged organization of a half-typed form is the error of the save
        item.data.get_id("org").ok().flatten()
    } else {
        None
    };
    Ok(item)
}

/// The read-only fields of a catalog item form that saving computes (`fill` of the type and of its
/// extensions, [`crate::catalog::fill_card`] in [`crate::catalog::FillRun::Preview`]) and that
/// differ from `header` now, compared as `catalog.get` shows them (with the computed values,
/// [`crate::catalog::shown_data`]). The form shows them before saving, after a change
/// (`choice.links.calculate`) and in the template of a new item (`catalog.new`: the account of a
/// new fixed asset is 104 from the start, and its «Рахунок зносу» is filled in just as early). Only
/// the fields that are read-only in the metadata count: the user cannot type there, so nothing
/// typed is ever replaced. A field the user can type into, including a `computed` one without
/// `readOnly` (a `skipOnTab` column), is left to saving, as are the table parts.
pub(crate) fn card_preview(
    ctx: &dyn crate::InteractiveReads,
    meta: &CatalogTypeMeta,
    id: Option<Id>,
    header: &Row,
    tables: &IndexMap<String, Vec<Row>>,
) -> Result<Vec<LinkChange>> {
    let ctx = crate::platform::api::interactive::platform_reads(ctx);
    let shown: Vec<&FieldMeta> = meta
        .fields
        .iter()
        .filter(|f| f.read_only && !f.hidden && !f.service)
        .collect();
    if shown.is_empty() {
        return Ok(Vec::new());
    }
    let ty = ctx.app().catalog_type(&meta.code)?;
    let mut item = form_item(ctx, meta, id, header, tables)?;
    let mut before = header.clone();
    before.remove("name");
    before.remove("code");
    crate::catalog::strip_display(&mut before);
    crate::catalog::fill_card(ctx, ty, &mut item, crate::catalog::FillRun::Preview)?;
    // What `catalog.get` would show after saving: the data with the computed values (the method of
    // the accounting policy for a card that has become 112). The form compares a value that the
    // card does not store with what it shows, so the value is not taken away.
    let after = match crate::catalog::shown_data(ctx, &item) {
        Ok(d) => d,
        Err(e) if crate::catalog::refuses_card(&e) => item.data.clone(),
        Err(e) => return Err(e),
    };
    let mut reprs = after.clone();
    ctx.enrich_row(&meta.fields, &mut reprs)?;
    let mut out = Vec::new();
    for f in shown {
        let (old, new) = (before.get(&f.name), after.get(&f.name));
        let same = match (old, new) {
            (None, None) => true,
            (Some(v), None) | (None, Some(v)) => blank(v),
            (Some(a), Some(b)) => a == b || (blank(a) && blank(b)),
        };
        if same {
            continue;
        }
        out.push(LinkChange {
            path: f.name.clone(),
            value: match new {
                Some(v) if !blank(v) => v.clone(),
                Some(_) | None => Value::Null,
            },
            repr: reprs
                .get(&format!("{}$", f.name))
                .and_then(Value::as_str)
                .map(str::to_string),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_advice_to_choose_is_cut_off_the_reason() {
        // The texts of mod-trade (`deal_contract`) and of the core `contract_ref`.
        assert_eq!(
            reason_without_advice(
                "Договір «О-1» укладено з іншим контрагентом. Оберіть договір контрагента ТОВ «Солодкий світ»."
            )
            .as_deref(),
            Some("Договір «О-1» укладено з іншим контрагентом")
        );
        assert_eq!(
            reason_without_advice("Договір «О-1» укладено з іншим контрагентом").as_deref(),
            Some("Договір «О-1» укладено з іншим контрагентом")
        );
        assert_eq!(
            reason_without_advice("Рахунок 36 має субрахунки — оберіть субрахунок").as_deref(),
            Some("Рахунок 36 має субрахунки")
        );
        assert_eq!(
            reason_without_advice("Рахунок «26» гривневий; оберіть валютний рахунок").as_deref(),
            Some("Рахунок «26» гривневий")
        );
        // The advice is the whole sentence: there is nothing to keep.
        assert_eq!(
            reason_without_advice("Для ПН типу 14 оберіть договір з постачальником-нерезидентом"),
            None
        );
    }

    #[test]
    fn a_replaced_value_names_the_new_one() {
        assert_eq!(
            replaced_notice(
                "Договір",
                "Договір «О-1» укладено з іншим контрагентом. Оберіть договір контрагента ТОВ «Солодкий світ».",
                "О-1",
                "Договір закупівлі № З-1",
            ),
            "Договір «О-1» укладено з іншим контрагентом — замінено на «Договір закупівлі № З-1»"
        );
        // A name with its own quotes is not quoted twice; if the advice cannot be separated, the
        // generic text with both values is used.
        assert_eq!(
            replaced_notice(
                "Постачальник",
                "Для ПН типу 14 оберіть постачальника-нерезидента",
                "ТОВ «Альфа»",
                "Saigon Coffee",
            ),
            "Поле «Постачальник»: ТОВ «Альфа» не відповідає умовам вибору — замінено на «Saigon Coffee»"
        );
    }
}
