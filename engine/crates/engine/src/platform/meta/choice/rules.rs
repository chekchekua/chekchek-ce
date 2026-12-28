//! The implicit rules of the choice and the checks of its declarations (`App::build`).

use super::*;

/// What `App::build` knows about the registered types.
pub(crate) struct TypeInfo<'a> {
    pub org_scoped: &'a dyn Fn(&str) -> bool,
    pub hierarchical: &'a dyn Fn(&str) -> bool,
}

fn has_param(f: &FieldMeta, param: &str) -> bool {
    f.choice.iter().any(|p| p.param == param)
}

/// Adds the implicit rules I1–I4 and I6 to a field list (I5, the deletion mark, needs no
/// declaration: it is checked for every reference). A rule that the field declares itself (`$org`,
/// `$isGroup`) is not added a second time.
pub(crate) fn add_implicit_rules(fields: &mut [FieldMeta], types: &TypeInfo<'_>) {
    let subconto_siblings: Vec<(String, String, u8)> = fields
        .iter()
        .filter_map(|f| {
            f.subconto_of
                .as_ref()
                .map(|s| (f.name.clone(), s.account_field.clone(), s.index))
        })
        .collect();
    for f in fields.iter_mut() {
        // The parts of a cost address are fields of a separate form (the account first).
        if f.kind == FieldKind::CostAddress {
            add_implicit_rules(&mut f.parts, types);
            continue;
        }
        if f.kind != FieldKind::Ref {
            continue;
        }
        let dynamic = f.subconto_of.is_some() || f.ref_type_of.is_some();
        // saturate: a field without a reference type (a dynamic one) has an empty static type
        let ref_type = f.ref_type.clone().unwrap_or_default();
        let is_doc = f.ref_kind == Some(RefKind::Document);
        let mut add: Vec<ChoiceParam> = Vec::new();
        // I1 (catalogs of an organization), I6 (documents of the organization).
        if !has_param(f, "$org") && (dynamic || is_doc || (types.org_scoped)(&ref_type)) {
            add.push(ChoiceParam::context("$org", ChoiceContextKey::Org).implicit());
        }
        // I2: elements, not groups, of a hierarchical catalog.
        if !has_param(f, "$isGroup") && !is_doc && (dynamic || (types.hierarchical)(&ref_type)) {
            add.push(ChoiceParam::value("$isGroup", Value::Bool(false)).implicit());
        }
        // I3 а / I4: the value is of the subconto kind of the account (of the kind field).
        if !has_param(f, "$type") {
            if let Some(s) = &f.subconto_of {
                add.push(ChoiceParam::field("$type", &s.account_field).implicit());
            } else if let Some(k) = &f.ref_type_of {
                add.push(ChoiceParam::field("$type", k).implicit());
            }
        }
        // I3 б, в: contract ← counterparty, settlement document ← counterparty / contract of
        // the other subconto of the same account.
        if let Some(s) = &f.subconto_of {
            for (name, acc, idx) in &subconto_siblings {
                if acc == &s.account_field
                    && *idx != s.index
                    && !f.choice.iter().any(|p| {
                        p.param == "$owner" && p.source.form_field() == Some(name.as_str())
                    })
                {
                    add.push(ChoiceParam::field("$owner", name).implicit());
                }
            }
        }
        // Implicit rules go first: the organization chip leads the picker («Організація ·
        // Контрагент · Вид») and its message is the most precise one.
        let declared = std::mem::take(&mut f.choice);
        let (owners, first): (Vec<ChoiceParam>, Vec<ChoiceParam>) =
            add.into_iter().partition(|p| p.param == "$owner");
        f.choice = first.into_iter().chain(declared).chain(owners).collect();
    }
}

const ACCOUNT_PARAMS: &[&str] = &[
    "$account",
    "$leaf",
    "$quantitative",
    "$currency",
    "$subconto1",
];
const REF_PARAMS: &[&str] = &[
    "$org",
    "$isGroup",
    "$id",
    "$status",
    "$dateBefore",
    "$currencyCode",
    "$type",
    "$owner",
];

/// Metadata of the referenced type: catalog fields or document header fields.
pub(crate) struct TargetFields<'a> {
    pub catalog: &'a dyn Fn(&str) -> Option<&'a [FieldMeta]>,
    pub document: &'a dyn Fn(&str) -> Option<&'a [FieldMeta]>,
    pub predicate_target: &'a dyn Fn(&str) -> Option<&'a str>,
}

impl<'a> TargetFields<'a> {
    pub(super) fn of(&self, f: &FieldMeta) -> Option<&'a [FieldMeta]> {
        let t = f.ref_type.as_deref()?;
        if f.ref_kind == Some(RefKind::Document) {
            (self.document)(t)
        } else {
            (self.catalog)(t)
        }
    }
}

/// Checks the choice declarations of a field list: fields named by sources, `when` and `fillFrom`
/// exist in the same form (row, then header); params are known (a field of the target, a system
/// attribute that fits the field kind, or a registered predicate of the target type); attributes
/// exist on the type of the source; enum values are allowed; and `autoFill` is used only on
/// references.
pub(crate) fn choice_errors(
    what: &str,
    fields: &[FieldMeta],
    header: Option<&[FieldMeta]>,
    targets: &TargetFields<'_>,
    errors: &mut Vec<String>,
) {
    for f in fields {
        if f.kind == FieldKind::CostAddress && !f.parts.is_empty() {
            // The parts read the account of the address, then the fields around it.
            choice_errors(
                &format!("{what}, address `{}`", f.name),
                &f.parts,
                Some(fields),
                targets,
                errors,
            );
        }
        ChoiceCheck {
            what,
            fields,
            header,
            targets,
            f,
            errors,
        }
        .run();
    }
}

/// The check of the choice of one field ([`choice_errors`]).
struct ChoiceCheck<'a, 't> {
    what: &'a str,
    fields: &'a [FieldMeta],
    header: Option<&'a [FieldMeta]>,
    targets: &'a TargetFields<'t>,
    f: &'a FieldMeta,
    errors: &'a mut Vec<String>,
}

impl<'a> ChoiceCheck<'a, '_> {
    fn err(&mut self, text: String) {
        self.errors
            .push(format!("{}, field `{}`: {text}", self.what, self.f.name));
    }

    /// A field of the same form: of the row, then of the header.
    pub(super) fn find(&self, name: &str) -> Option<&'a FieldMeta> {
        self.fields
            .iter()
            .find(|o| o.name == name)
            .or_else(|| self.header.and_then(|h| h.iter().find(|o| o.name == name)))
    }

    /// The type the field refers to. A message names an empty type for a field that is not a
    /// reference.
    fn type_of(f: &'a FieldMeta) -> &'a str {
        // saturate: the empty name is shown in a message only
        f.ref_type.as_deref().unwrap_or_default()
    }

    fn run(&mut self) {
        let f = self.f;
        if f.auto_fill && f.kind != FieldKind::Ref {
            self.err("autoFill is allowed only for ref fields".into());
        }
        if !f.choice.is_empty() && !matches!(f.kind, FieldKind::Ref | FieldKind::Account) {
            self.err("choice parameters are allowed only for ref and account fields".into());
        }
        self.fill_from();
        let target_fields = if f.subconto_of.is_some() || f.ref_type_of.is_some() {
            None
        } else {
            self.targets.of(f)
        };
        for p in &f.choice {
            self.source(p);
            let param = p.param.as_str();
            if let Some(code) = param.strip_prefix('@') {
                self.predicate(p, code);
            } else if param.starts_with('$') {
                self.system_param(param);
            } else if f.kind == FieldKind::Account {
                self.err(format!(
                    "choice param `{param}` is not an account attribute"
                ));
            } else if let Some(tf) = target_fields {
                self.target_field(p, tf);
            }
        }
    }

    pub(super) fn fill_from(&mut self) {
        let f = self.f;
        for r in &f.fill_from {
            match self.find(&r.field) {
                None => self.err(format!("fillFrom reads unknown field `{}`", r.field)),
                Some(src) => {
                    if let Some(tf) = self.targets.of(src)
                        && !tf.iter().any(|t| t.name == r.attr)
                    {
                        self.err(format!(
                            "fillFrom attribute `{}` is not a field of `{}`",
                            r.attr,
                            Self::type_of(src)
                        ));
                    }
                }
            }
        }
    }

    /// The fields that the source of the parameter and its `when` read.
    pub(super) fn source(&mut self, p: &ChoiceParam) {
        let f = self.f;
        let param = p.param.as_str();
        if let Some(src) = p.source.form_field()
            && self.find(src).is_none()
            && src != f.name
        {
            self.err(format!(
                "choice param `{param}` reads unknown field `{src}`"
            ));
        }
        if let Some(c) = &p.when {
            if let Some(problem) = c.shape_problem() {
                self.err(format!("choice param `{param}`, `when`: {problem}"));
            }
            for (name, _) in c.comparisons() {
                if self.find(name).is_none() {
                    self.err(format!(
                        "choice param `{param}` applies when unknown field `{name}`"
                    ));
                }
            }
        }
        if let ChoiceSource::Attr { field, attr } = &p.source
            && attr != "$currencyCode"
            && let Some(src) = self.find(field)
            && let Some(tf) = self.targets.of(src)
            && !tf.iter().any(|t| &t.name == attr)
        {
            self.err(format!(
                "choice param `{param}`: attribute `{attr}` is not a field of `{}`",
                Self::type_of(src)
            ));
        }
    }

    pub(super) fn predicate(&mut self, p: &ChoiceParam, code: &str) {
        let f = self.f;
        let param = p.param.as_str();
        match (self.targets.predicate_target)(code) {
            // A core predicate whose provider is not in the build is inactive.
            None if p.provider_optional => {}
            None => self.err(format!("choice predicate `{param}` is not registered")),
            Some(t) => {
                // A predicate of any document holds for a field of one document type too: a
                // link by a capability names the single type that has it.
                let any_document =
                    t == "document" && f.ref_kind == Some(crate::meta::RefKind::Document);
                if !any_document && f.ref_type.as_deref().is_some_and(|rt| rt != t) {
                    self.err(format!(
                        "choice predicate `{param}` is for `{t}`, the field refers to `{}`",
                        Self::type_of(f)
                    ));
                }
            }
        }
    }

    fn system_param(&mut self, param: &str) {
        let f = self.f;
        let ok = if f.kind == FieldKind::Account {
            ACCOUNT_PARAMS.contains(&param)
        } else {
            REF_PARAMS.contains(&param)
        };
        if !ok {
            self.err(format!(
                "system choice param `{param}` does not fit a {:?} field",
                f.kind
            ));
        }
    }

    /// The parameter names a field of the target type: `tf` are its fields.
    fn target_field(&mut self, p: &ChoiceParam, tf: &[FieldMeta]) {
        let f = self.f;
        let param = p.param.as_str();
        // A picker filters documents and cards only by their search keys: a condition on a
        // non-key field would read the body of every document, or the data of every card of the
        // type.
        if tf.iter().any(|t| t.name == param && !t.key) {
            self.err(format!(
                "choice param `{param}`: the field of the {} is no key of search — declare it `#[field(key)]`",
                if f.ref_kind == Some(RefKind::Document) {
                    "document"
                } else {
                    "card"
                }
            ));
        }
        match tf.iter().find(|t| t.name == param) {
            None => self.err(format!(
                "choice param `{param}` is not a field of `{}`",
                Self::type_of(f)
            )),
            Some(tm) if tm.kind == FieldKind::Enum => self.enum_values(p, tm),
            Some(_) => {}
        }
    }

    pub(super) fn enum_values(&mut self, p: &ChoiceParam, tm: &FieldMeta) {
        let allowed: Vec<&str> = tm
            .enum_values
            .iter()
            .flatten()
            .map(|e| e.value.as_str())
            .collect();
        let mut check_value = |v: &Value| {
            let value = text(v);
            if !allowed.is_empty() && !allowed.contains(&value.as_str()) {
                self.err(format!(
                    "choice param `{}`: value `{value}` is not allowed",
                    p.param
                ));
            }
        };
        match &p.source {
            ChoiceSource::Value { value } => match value.as_array() {
                Some(a) => a.iter().for_each(&mut check_value),
                None => check_value(value),
            },
            ChoiceSource::Map { map, .. } => {
                for v in map.values() {
                    match v.as_array() {
                        Some(a) => a.iter().for_each(&mut check_value),
                        None => check_value(v),
                    }
                }
            }
            // The value is known only on the form.
            ChoiceSource::Attr { .. }
            | ChoiceSource::Field { .. }
            | ChoiceSource::Context { .. } => {}
        }
    }
}
