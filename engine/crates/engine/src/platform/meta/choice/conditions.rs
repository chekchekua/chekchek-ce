//! The conditions of a choice resolved against a form, and the check of one value.

use super::*;

#[derive(Debug, Clone)]
pub(super) enum CondKind {
    Org(Id),
    IsGroup(bool),
    Ids(Rc<HashSet<Id>>),
    /// A module predicate `@code` of the organization `org`. A filled value is checked by itself
    /// ([`ChoicePredicate::holds`], a bounded read); the candidates of a picker are the set of the
    /// predicate ([`ChoicePredicate::eval`]), computed only when a list is asked for.
    Pred {
        code: String,
        org: Id,
        arg: Value,
        date: Option<NaiveDate>,
    },
    Data {
        field: String,
        values: Vec<Value>,
        default: Option<Value>,
    },
    CurrencyCode(Vec<String>),
    Status(Vec<DocStatus>),
    DateBefore(NaiveDate),
    Prefix(Vec<String>),
    Leaf(bool),
    Quantitative(bool),
    CurrencyAccount(bool),
    Subconto1(Vec<String>),
    /// `$type`: the value must be of the subconto kind that the source field determines.
    Type(Target, String),
}

#[derive(Debug, Clone)]
pub(super) struct Cond<'m> {
    pub(super) param: &'m ChoiceParam,
    pub(super) kind: CondKind,
    pub(super) strict: bool,
    /// Chip / message label of the param.
    pub(super) label: String,
    /// Display text of the expected values.
    pub(super) expected: String,
    /// Shown as a chip above the picker.
    pub(super) chip: bool,
}

/// Label of a system attribute or predicate param.
fn param_label(app: &App, target: &Target, param: &str) -> String {
    match param {
        "$org" => "Організація".into(),
        "$isGroup" => "Група".into(),
        "$id" => "Елемент".into(),
        "$status" => "Стан".into(),
        "$dateBefore" => "Дата не пізніше".into(),
        "$currencyCode" => "Валюта".into(),
        "$account" => "Рахунок".into(),
        "$leaf" => "Лише субрахунки".into(),
        "$quantitative" => "Кількісний облік".into(),
        "$currency" => "Валютний облік".into(),
        "$subconto1" => "Аналітика 1".into(),
        "$type" => "Вид аналітики".into(),
        "$owner" => "Власник".into(),
        p => match p.strip_prefix('@') {
            Some(predicate) => app
                .choice_predicate(predicate)
                .map(|pr| pr.label.to_string())
                .unwrap_or_else(|| p.to_string()),
            None => target
                .field(app, p)
                .map(|f| f.label.clone())
                .unwrap_or_else(|| p.to_string()),
        },
    }
}

fn bool_text(b: bool) -> &'static str {
    if b { "так" } else { "ні" }
}

/// The display text of a blank value.
const NOT_FILLED: &str = "не заповнено";

/// Display text of one value of a target field.
fn display(cache: &Cache<'_>, meta: Option<&FieldMeta>, v: &Value) -> String {
    if blank(v) {
        return NOT_FILLED.into();
    }
    if let Value::Bool(b) = v {
        return bool_text(*b).into();
    }
    let t = text(v);
    let Some(meta) = meta else {
        return t;
    };
    match meta.kind {
        FieldKind::Ref => cache.repr(&t),
        FieldKind::Enum => meta.enum_label(&t).to_string(),
        FieldKind::Date => NaiveDate::parse_from_str(&t, "%Y-%m-%d")
            .map(kernel::format_date_ua)
            // saturate: a text that is not a date is shown as it is
            .unwrap_or(t),
        // Shown as stored: text, numbers, a month, an account code.
        FieldKind::String
        | FieldKind::Text
        | FieldKind::Int
        | FieldKind::Decimal
        | FieldKind::Amount
        | FieldKind::Qty
        | FieldKind::Price
        | FieldKind::Rate
        | FieldKind::Period
        | FieldKind::Bool
        | FieldKind::Account
        | FieldKind::Composite
        | FieldKind::Analytics
        | FieldKind::CostAddress
        | FieldKind::AnalyticsSplit => t,
    }
}

fn display_all(cache: &Cache<'_>, meta: Option<&FieldMeta>, values: &[Value]) -> String {
    values
        .iter()
        .map(|v| display(cache, meta, v))
        .collect::<Vec<_>>()
        .join(" або ")
}

/// The expected values of a source; `None` if the condition is not applied (blank source, unmapped
/// key).
fn expected_values(
    cache: &Cache<'_>,
    p: &ChoiceParam,
    scope: &Scope<'_>,
) -> Result<Option<Vec<Value>>> {
    let as_list = |v: &Value| match v {
        Value::Array(a) => a.clone(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Object(_) => {
            vec![v.clone()]
        }
    };
    Ok(match &p.source {
        ChoiceSource::Value { value } => Some(as_list(value)),
        ChoiceSource::Field { field } => scope.get(field).map(|v| vec![v.clone()]),
        ChoiceSource::Context { context } => scope.ctx.value(*context).map(|v| vec![v]),
        ChoiceSource::Map { field, map } => scope
            .get(field)
            .and_then(|k| map.get(&text(k)))
            .map(as_list),
        ChoiceSource::Attr { field, attr } => {
            let Some(id) = scope.get(field) else {
                return Ok(None);
            };
            let Some(obj) = cache.obj(&text(id))? else {
                return Ok(None);
            };
            if attr == "$currencyCode" {
                Some(vec![Value::String(cache.currency_code(&obj)?)])
            } else {
                obj.attr(attr)
                    .filter(|v| !blank(v))
                    .map(|v| vec![v.clone()])
            }
        }
    })
}

fn bool_of(values: &[Value]) -> bool {
    values
        .first()
        .is_none_or(|v| matches!(v, Value::Bool(true)) || text(v) == "true")
}

fn strings_of(values: &[Value]) -> Vec<String> {
    values.iter().map(text).filter(|s| !s.is_empty()).collect()
}

/// Resolves one param of `f` (whose values are `target`) in `scope`; `None` if it is not applied.
fn resolve_param<'m>(
    cache: &Cache<'_>,
    f: &FieldMeta,
    target: &Target,
    p: &'m ChoiceParam,
    scope: &Scope<'_>,
) -> Result<Option<Cond<'m>>> {
    if p.when.as_ref().is_some_and(|w| !scope.holds(w)) {
        return Ok(None);
    }
    let app = cache.app();
    // A predicate of the core without its provider in the build: not applied ([`CorePredicate`]).
    if p.provider_optional
        && p.param
            .strip_prefix('@')
            .is_some_and(|code| app.choice_predicate(code).is_none())
    {
        return Ok(None);
    }
    match p.param.as_str() {
        "$type" => return subconto_type_cond(cache, f, target, p, scope),
        "$owner" => return subconto_owner_cond(cache, f, target, p, scope),
        _ => {}
    }

    let Some(values) = expected_values(cache, p, scope)? else {
        return Ok(None);
    };
    let label = param_label(app, target, &p.param);
    let Some(kind) = cond_kind(app, target, p, &values, scope) else {
        return Ok(None);
    };
    let chip = !matches!(kind, CondKind::IsGroup(_) | CondKind::Leaf(_));
    let expected = expected_text(cache, target, p, &kind, &values);
    Ok(Some(Cond {
        param: p,
        kind,
        strict: p.strict,
        label,
        expected,
        chip,
    }))
}

/// The condition on the type of a subconto (I3 а, I4): it depends on the resolved kind.
fn subconto_type_cond<'m>(
    cache: &Cache<'_>,
    f: &FieldMeta,
    target: &Target,
    p: &'m ChoiceParam,
    scope: &Scope<'_>,
) -> Result<Option<Cond<'m>>> {
    let app = cache.app();
    let Some(src) = p.source.form_field() else {
        return Ok(None);
    };
    if scope.get(src).is_none() {
        return Ok(None);
    }
    let kind_label = match (&f.subconto_of, scope.get(src)) {
        (Some(_), _) => match subconto_kind(cache, f, scope)? {
            Some(Some(k)) => app
                .subconto_kind(&k)
                .map(|sk| sk.label.clone())
                // saturate: a kind of subconto without a label is shown by its code
                .unwrap_or(k),
            _ => String::new(),
        },
        // A subconto kind or an analytic type of R («Вид аналітики» of a report).
        (None, Some(k)) => cache.kind_label(&text(k))?,
        (None, None) => String::new(),
    };
    Ok(Some(Cond {
        param: p,
        kind: CondKind::Type(target.clone(), kind_label.clone()),
        strict: p.strict,
        label: param_label(app, target, "$type"),
        expected: kind_label,
        chip: false,
    }))
}

/// A subconto link (I3 б, в): the value belongs to the object chosen in another subconto, by the
/// resolved kinds of both.
fn subconto_owner_cond<'m>(
    cache: &Cache<'_>,
    f: &FieldMeta,
    target: &Target,
    p: &'m ChoiceParam,
    scope: &Scope<'_>,
) -> Result<Option<Cond<'m>>> {
    let app = cache.app();
    let mut strict = p.strict;
    let Some(sibling_name) = p.source.form_field() else {
        return Ok(None);
    };
    let Some(sibling) = scope.fields.iter().find(|s| s.name == sibling_name) else {
        return Ok(None);
    };
    let Some(value) = scope.get(sibling_name) else {
        return Ok(None);
    };
    let (Some(Some(mine)), Some(Some(theirs))) = (
        subconto_kind(cache, f, scope)?,
        subconto_kind(cache, sibling, scope)?,
    ) else {
        return Ok(None);
    };
    let field = match (mine.as_str(), theirs.as_str()) {
        ("contract", "counterparty") => "counterparty",
        ("settlement_document", "counterparty") => {
            strict = false;
            "counterparty"
        }
        ("settlement_document", "contract") => {
            strict = false;
            "contract"
        }
        _ => return Ok(None),
    };
    let label = match target {
        Target::Catalog { .. } => param_label(app, target, field),
        Target::Document(_) | Target::Account | Target::Unknown | Target::None => app
            .subconto_kind(&theirs)
            .map(|k| k.label.clone())
            .unwrap_or_else(|| field.to_string()),
    };
    let meta = target.field(app, field);
    Ok(Some(Cond {
        param: p,
        kind: CondKind::Data {
            field: field.to_string(),
            values: vec![value.clone()],
            default: None,
        },
        strict,
        label,
        expected: display(cache, meta.or(Some(sibling)), value),
        chip: true,
    }))
}

/// What the param `p` with the expected `values` requires of an object of `target`; `None` if it is
/// not applied.
fn cond_kind(
    app: &App,
    target: &Target,
    p: &ChoiceParam,
    values: &[Value],
    scope: &Scope<'_>,
) -> Option<CondKind> {
    Some(match p.param.as_str() {
        "$org" => {
            if !target.org_scoped(app) {
                return None;
            }
            // saturate(input): choice context: an organization that is not an id does not narrow
            // the choice (it is a filter, not a right; the save checks the field)
            let org = values.first().and_then(|v| Id::parse(&text(v)).ok())?;
            CondKind::Org(org)
        }
        "$isGroup" => {
            // `$isGroup ∈ {true, false}`: groups and items alike (1С «Выбор групп и элементов»):
            // declared, it only keeps the implicit I2 away
            let group = |v: &Value| bool_of(std::slice::from_ref(v));
            let both = values.iter().any(group) && !values.iter().all(group);
            if !target.hierarchical(app) || both {
                return None;
            }
            CondKind::IsGroup(bool_of(values))
        }
        "$id" => CondKind::Ids(Rc::new(
            values
                .iter()
                // saturate(input): choice context: a condition value that is not an id matches none
                // of the list's ids (a filter of the choice; the save checks the field)
                .filter_map(|v| Id::parse(&text(v)).ok())
                .collect(),
        )),
        "$status" => CondKind::Status(
            strings_of(values)
                .iter()
                .map(|s| {
                    if s == "POSTED" {
                        DocStatus::Posted
                    } else {
                        DocStatus::Draft
                    }
                })
                .collect(),
        ),
        "$dateBefore" => {
            let d = values
                .first()
                // saturate: a value of a condition that is not a date is no date
                .and_then(|v| NaiveDate::parse_from_str(&text(v), "%Y-%m-%d").ok())?;
            CondKind::DateBefore(d)
        }
        "$currencyCode" => CondKind::CurrencyCode(strings_of(values)),
        "$account" => CondKind::Prefix(strings_of(values)),
        "$leaf" => CondKind::Leaf(bool_of(values)),
        "$quantitative" => CondKind::Quantitative(bool_of(values)),
        "$currency" => CondKind::CurrencyAccount(bool_of(values)),
        "$subconto1" => CondKind::Subconto1(strings_of(values)),
        name => match name.strip_prefix('@') {
            Some(pred) => {
                let org = scope.ctx.org?;
                let arg = if values.len() == 1 {
                    values[0].clone()
                } else {
                    Value::Array(values.to_vec())
                };
                CondKind::Pred {
                    code: pred.to_string(),
                    org,
                    arg,
                    date: scope.ctx.date,
                }
            }
            None => {
                let field = name;
                // A data field of a target known only at run time (subconto) may be missing.
                let meta = target.field(app, field);
                if meta.is_none() && matches!(target, Target::Unknown | Target::None) {
                    return None;
                }
                CondKind::Data {
                    field: field.to_string(),
                    values: values.to_vec(),
                    default: meta.and_then(|m| m.default.clone()),
                }
            }
        },
    })
}

fn expected_text(
    cache: &Cache<'_>,
    target: &Target,
    p: &ChoiceParam,
    kind: &CondKind,
    values: &[Value],
) -> String {
    let app = cache.app();
    match kind {
        CondKind::Org(o) => cache.repr(&o.to_string()),
        CondKind::IsGroup(b)
        | CondKind::Leaf(b)
        | CondKind::Quantitative(b)
        | CondKind::CurrencyAccount(b) => bool_text(*b).into(),
        CondKind::Status(st) => st
            .iter()
            .map(|s| match s {
                DocStatus::Posted => "проведено",
                DocStatus::Draft => "не проведено",
            })
            .collect::<Vec<_>>()
            .join(" або "),
        CondKind::DateBefore(d) => kernel::format_date_ua(*d),
        CondKind::Data { field, .. } => display_all(cache, target.field(app, field), values),
        CondKind::Ids(_) | CondKind::Pred { .. } => match p.param.strip_prefix('@') {
            Some(pred) => values
                .iter()
                .map(|v| predicate_value_text(cache, pred, v))
                .collect::<Vec<_>>()
                .join(", "),
            None => display_all(cache, Some(&FieldMeta::reference("", "", "")), values),
        },
        CondKind::Subconto1(kinds) => kinds
            .iter()
            .map(|k| {
                app.subconto_kind(k)
                    .map(|sk| sk.label.clone())
                    .unwrap_or_else(|| k.clone())
            })
            .collect::<Vec<_>>()
            .join(" або "),
        CondKind::CurrencyCode(v) | CondKind::Prefix(v) => v.join(" або "),
        CondKind::Type(_, label) => label.clone(),
    }
}

/// Readable argument of a predicate for chips and messages: the label the module registered
/// (`in_use` → «в експлуатації»), «так» / «ні», a date «20.03.2025», a month «березень 2025»,
/// the name of a document or catalog item, otherwise the value itself.
fn predicate_value_text(cache: &Cache<'_>, code: &str, v: &Value) -> String {
    if let Value::Bool(b) = v {
        return bool_text(*b).into();
    }
    let t = text(v);
    if let Some(label) = cache.app().choice_predicate_value_label(code, &t) {
        return label.to_string();
    }
    if let Ok(d) = NaiveDate::parse_from_str(&t, "%Y-%m-%d") {
        return kernel::format_date_ua(d);
    }
    if t.len() == 7
        && let Ok(p) = t.parse::<Period>()
    {
        return p.label_ua();
    }
    if Id::parse(&t).is_ok() {
        return cache.repr(&t);
    }
    t
}

/// All conditions of `f` in `scope` (`include_soft = false` drops the soft ones; the second
/// value tells whether any was dropped).
pub(super) fn resolve<'m>(
    cache: &Cache<'_>,
    f: &'m FieldMeta,
    scope: &Scope<'_>,
    include_soft: bool,
) -> Result<(Target, Vec<Cond<'m>>, bool)> {
    let target = target_of(cache, f, scope)?;
    let mut out = Vec::new();
    let mut relaxed = false;
    for p in &f.choice {
        if let Some(c) = resolve_param(cache, f, &target, p, scope)? {
            if !c.strict && !include_soft {
                relaxed = true;
                continue;
            }
            out.push(c);
        }
    }
    Ok((target, out, relaxed))
}

fn data_matches(
    obj: &Obj,
    field: &str,
    values: &[Value],
    default: Option<&Value>,
) -> (bool, Value) {
    let actual = obj
        .attr(field)
        .filter(|v| !blank(v))
        .or(default)
        .cloned()
        // saturate: a parameter without a value is null
        .unwrap_or(Value::Null);
    let t = text(&actual);
    (values.iter().any(|v| text(v) == t), actual)
}

/// Whether `value` (an id or an account code) satisfies `cond`; the second value is the
/// display text of the actual attribute for the message.
pub(super) fn check(cache: &Cache<'_>, cond: &Cond<'_>, value: &Value) -> Result<(bool, String)> {
    let app = cache.app();
    let negate = cond.param.negate;
    let flip = |ok: bool| ok != negate;
    let code = text(value);
    // Accounts.
    let account =
        |pred: &dyn Fn(&crate::platform::ledger::accounts::Account, &Chart) -> bool| -> Result<(bool, String)> {
            let chart = cache.chart()?;
            Ok(match chart.get(code.trim()) {
                None => (true, code.clone()),
                Some(a) => (flip(pred(a, chart)), code.clone()),
            })
        };
    match &cond.kind {
        CondKind::Prefix(ps) => {
            return account(&|a, _| ps.iter().any(|p| a.code.starts_with(p.as_str())));
        }
        CondKind::Leaf(b) => return account(&|a, c| c.is_leaf(&a.code) == *b),
        CondKind::Quantitative(b) => return account(&|a, _| a.quantitative == *b),
        CondKind::CurrencyAccount(b) => return account(&|a, _| a.currency == *b),
        CondKind::Subconto1(kinds) => {
            return account(&|a, _| a.subconto.first().is_some_and(|k| kinds.contains(k)));
        }
        // The conditions on an object: below.
        CondKind::Org(_)
        | CondKind::IsGroup(_)
        | CondKind::Ids(_)
        | CondKind::Pred { .. }
        | CondKind::Data { .. }
        | CondKind::CurrencyCode(_)
        | CondKind::Status(_)
        | CondKind::DateBefore(_)
        | CondKind::Type(..) => {}
    }
    let Some(obj) = cache.obj(&code)? else {
        // A missing object is reported by the generic validation of references.
        return Ok((true, String::new()));
    };
    Ok(match &cond.kind {
        CondKind::Org(o) => {
            let actual = match obj.as_ref() {
                Obj::Item(i) => i.org,
                Obj::Doc(d) => Some(d.org),
            };
            let shown = actual
                .map(|a| cache.repr(&a.to_string()))
                // saturate: no account means no name
                .unwrap_or_default();
            (flip(actual.is_none_or(|a| a == *o)), shown)
        }
        CondKind::IsGroup(b) => match obj.as_ref() {
            Obj::Item(i) => (flip(i.is_group == *b), bool_text(i.is_group).into()),
            Obj::Doc(_) => (true, String::new()),
        },
        CondKind::Ids(ids) => {
            let ok = Id::parse(&code).is_ok_and(|id| ids.contains(&id));
            (flip(ok), String::new())
        }
        CondKind::Pred {
            code: pred,
            org,
            arg,
            date,
        } => {
            let ok = match Id::parse(&code) {
                Ok(id) => cache.holds(
                    pred,
                    &ChoiceHolds {
                        org,
                        arg,
                        on: *date,
                        id: &id,
                    },
                )?,
                // saturate: a value that is not an id is no value of the target (as `$id`); the
                // generic validation of the references reports it
                Err(_) => false,
            };
            (flip(ok), String::new())
        }
        CondKind::Data {
            field,
            values,
            default,
        } => {
            let (ok, actual) = data_matches(&obj, field, values, default.as_ref());
            (
                flip(ok),
                display(cache, field_meta(app, &obj, field), &actual),
            )
        }
        CondKind::CurrencyCode(codes) => {
            let c = cache.currency_code(&obj)?;
            (flip(codes.contains(&c)), c)
        }
        CondKind::Status(st) => match obj.as_ref() {
            Obj::Doc(d) => (
                flip(st.contains(&d.status)),
                if d.is_posted() {
                    "проведено"
                } else {
                    "не проведено"
                }
                .into(),
            ),
            Obj::Item(_) => (true, String::new()),
        },
        CondKind::DateBefore(limit) => match obj.as_ref() {
            Obj::Doc(d) => (flip(d.date <= *limit), kernel::format_date_ua(d.date)),
            Obj::Item(_) => (true, String::new()),
        },
        CondKind::Type(target, _) => (
            flip(is_of_type(app, target, &obj)),
            type_label(cache, &obj)?,
        ),
        // The conditions on an account: checked above against the chart.
        CondKind::Prefix(_)
        | CondKind::Leaf(_)
        | CondKind::Quantitative(_)
        | CondKind::CurrencyAccount(_)
        | CondKind::Subconto1(_) => (true, String::new()),
    })
}

/// The metadata of a field of the object.
fn field_meta<'a>(app: &'a App, obj: &Obj, field: &str) -> Option<&'a FieldMeta> {
    match obj {
        Obj::Item(i) => app
            .catalog_meta(&i.catalog_type)
            .and_then(|m| m.fields.iter().find(|f| f.name == field)),
        Obj::Doc(d) => app
            .document_meta(&d.doc_type)
            .and_then(|m| m.header_field(field)),
    }
}

fn is_of_type(app: &App, target: &Target, obj: &Obj) -> bool {
    match (target, obj) {
        // The kind's catalog belongs to a module that is not part of the application.
        (Target::Catalog { catalog, .. }, _) if app.catalog_meta(catalog).is_none() => true,
        // A value of an own list belongs to its type, given by the subtype of the item (an
        // object of «Канал продажу» is not a value of «Проєкт», as `resolve::value_problem`
        // says).
        (Target::Catalog { catalog, subtype }, Obj::Item(i)) => {
            &i.catalog_type == catalog
                && subtype
                    .as_ref()
                    .is_none_or(|s| i.subtype.as_ref() == Some(s))
        }
        (Target::Document(None), Obj::Doc(_)) => true,
        (Target::Document(Some(t)), Obj::Doc(d)) => &d.doc_type == t,
        (Target::Unknown, _) => true,
        (Target::Catalog { .. }, Obj::Doc(_))
        | (Target::Document(_), Obj::Item(_))
        | (Target::Account | Target::None, _) => false,
    }
}

/// The name of the type of the object, for a message.
fn type_label(cache: &Cache<'_>, obj: &Obj) -> Result<String> {
    let app = cache.app();
    Ok(match obj {
        // An analytics object is named by its type («Канал продажу»), not by the catalog
        // shared by all own lists («Об'єкти аналітики»).
        Obj::Item(i) => match &i.subtype {
            Some(ty) => cache.kind_label(ty)?,
            None => app
                .catalog_meta(&i.catalog_type)
                .map(|m| m.label.clone())
                // saturate: a type without metadata shows no label
                .unwrap_or_default(),
        },
        Obj::Doc(_) => "документ".into(),
    })
}

pub(super) fn lowercase_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_lowercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// A broken condition of a field value.
#[derive(Debug, Clone)]
pub(super) struct Violation {
    pub(super) strict: bool,
    /// Text without the row label.
    pub(super) message: String,
}

/// Fills `{name}` with `value`. A value with its own quotes (`ТОВ «Альфа»`, `ТОВ "Альфа"`) replaces
/// `«{name}»` without the outer «», so the text has no doubled quotes («ТОВ «Альфа»»). Module texts
/// that must equal these messages quote the same way (`mod-vat::control::quoted`,
/// `mod-trade::common::load_deal`).
pub fn fill_placeholder(text: &str, name: &str, value: &str) -> String {
    let placeholder = format!("{{{name}}}");
    let text = if value.contains(['«', '»', '"', '“', '”', '„']) {
        text.replace(&format!("«{placeholder}»"), value)
    } else {
        text.to_string()
    };
    text.replace(&placeholder, value)
}

fn violation_text(
    cond: &Cond<'_>,
    field_label: &str,
    value_repr: &str,
    actual: &str,
    org_repr: &str,
    in_card: bool,
) -> String {
    let fill = |t: &str| {
        [
            ("field", field_label),
            ("value", value_repr),
            ("actual", actual),
            ("expected", cond.expected.as_str()),
            ("org", org_repr),
        ]
        .iter()
        .fold(t.to_string(), |t, (name, v)| fill_placeholder(&t, name, v))
    };

    // A field of the chosen card that nobody filled: the fix is in the card, not in the choice. A
    // text of the module that quotes the value would read «належить до рахунку не заповнено»; one
    // that does not quote it already says what a blank means («не отриманий кредит чи позика») and
    // stays.
    let quotes_actual = |m: &String| m.contains("{actual}");
    if in_card
        && matches!(cond.kind, CondKind::Data { .. })
        && !cond.param.negate
        && actual == NOT_FILLED
        && cond.param.message.as_ref().is_none_or(quotes_actual)
    {
        return fill(&format!(
            "Поле «{{field}}»: у картці «{{value}}» не заповнено «{}» — відкрийте картку й заповніть його (тут потрібно: {{expected}}).",
            cond.label
        ));
    }

    if let Some(m) = &cond.param.message {
        return fill(m);
    }

    let text = match (&cond.kind, cond.param.negate) {
        (CondKind::Org(_), _) => {
            "Поле «{field}»: «{value}» належить іншій організації. Оберіть елемент організації «{org}»."
                .to_string()
        }
        (CondKind::IsGroup(false), false) => "Поле «{field}»: «{value}» — група, оберіть елемент".into(),
        (CondKind::IsGroup(_), _) => "Поле «{field}»: «{value}» — не група, оберіть групу".into(),
        // A subconto of an account that has no subconto at that position (no kind is named).
        (CondKind::Type(Target::None, _), _) if cond.expected.is_empty() => {
            "Поле «{field}»: рахунок не має аналітики на цій позиції, значення «{value}» зайве".into()
        }
        // A value of a kind chosen in a field («Вид аналітики» of a report) that has no values.
        (CondKind::Type(Target::None, _), _) => {
            "Поле «{field}»: вид аналітики «{expected}» не має значень, «{value}» зайве".into()
        }
        (CondKind::Type(..), _) => {
            "Поле «{field}»: «{value}» не є значенням аналітики «{expected}» ({actual})".into()
        }
        (CondKind::Ids(_) | CondKind::Pred { .. }, false) if cond.param.param.starts_with('@') => format!(
            "Поле «{{field}}»: «{{value}}» не підходить — умова «{}» не виконується ({{expected}}).",
            cond.label
        ),
        (CondKind::Ids(_) | CondKind::Pred { .. }, true) if cond.param.param.starts_with('@') => format!(
            "Поле «{{field}}»: «{{value}}» не підходить — не повинна виконуватися умова «{}» ({{expected}}).",
            cond.label
        ),
        (CondKind::Ids(_), false) => "Поле «{field}»: «{value}» не підходить, оберіть «{expected}»".into(),
        (CondKind::Ids(_), true) => "Поле «{field}»: «{value}» не може бути вибрано тут".into(),
        (CondKind::Leaf(true), _) => {
            "Поле «{field}»: рахунок «{value}» має субрахунки, оберіть субрахунок".into()
        }
        (_, false) => format!(
            "Поле «{{field}}»: «{{value}}» не підходить — {}: «{{actual}}», потрібно «{{expected}}».",
            lowercase_first(&cond.label)
        ),
        (_, true) => format!(
            "Поле «{{field}}»: «{{value}}» не підходить — {}: «{{actual}}», не може бути «{{expected}}».",
            lowercase_first(&cond.label)
        ),
    };
    fill(&text)
}

/// The violations of the conditions of `f` by `value` (strict ones and, with `soft`, soft ones),
/// plus the deletion mark of the chosen object (I5: a warning; I6: strict for documents).
pub(super) fn violations(
    cache: &Cache<'_>,
    f: &FieldMeta,
    scope: &Scope<'_>,
    value: &Value,
    soft: bool,
) -> Result<Vec<Violation>> {
    let (_, conds, _) = resolve(cache, f, scope, soft)?;
    let code = text(value);
    let value_repr = if f.kind == FieldKind::Account {
        code.clone()
    } else {
        cache.repr(&code)
    };
    let org_repr = scope
        .ctx
        .org
        .map(|o| cache.repr(&o.to_string()))
        // saturate: no organization means no name
        .unwrap_or_default();
    let chosen = if f.kind == FieldKind::Ref {
        cache.obj(&code)?
    } else {
        None
    };
    let in_card = matches!(chosen.as_deref(), Some(Obj::Item(_)));
    let mut out = Vec::new();
    for c in &conds {
        let (ok, actual) = check(cache, c, value)?;
        if !ok {
            out.push(Violation {
                strict: c.strict,
                message: violation_text(c, &f.label, &value_repr, &actual, &org_repr, in_card),
            });
        }
    }
    if let Some(obj) = &chosen {
        out.extend(marked_for_deletion(obj, &f.label, &value_repr, soft));
    }
    Ok(out)
}

/// The deletion mark of the chosen object: a document is refused, a card is only warned about.
fn marked_for_deletion(obj: &Obj, label: &str, value_repr: &str, soft: bool) -> Option<Violation> {
    let is_doc = matches!(obj, Obj::Doc(_));
    (obj.deleted() && (is_doc || soft)).then(|| Violation {
        strict: is_doc,
        message: format!("Поле «{label}»: «{value_repr}» позначено на вилучення"),
    })
}
