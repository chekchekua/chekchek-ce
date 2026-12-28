//! The D05 and D06 checks of the `ACCESS` of methods. The permission a method names exists in the
//! build's catalog (an object, an action from its exact catalog, a processor, a report, a special
//! permission, an action of a kind) and belongs to the method's own module or to the core (D06).
//! The parameters that its target and subject name are in the method's input; for `Param`, `Id`,
//! `Body` and `Via` they are required. `Processor(_, Run)` ⇔ the method writes; a processor's
//! method has the processor's access; `drill_access` appears only on a report that opens by a
//! drill-down.

use serde_json::Value;

use super::{Check, Finding, Mode, finding};
use crate::app::AppBuilder;
use crate::platform::access::catalog::Built;
use crate::platform::access::perm::ObjectCodeKind;
use crate::platform::access::{AccessCatalog, Perm, PermCode, ProcAction};
use crate::platform::api::access::{Access, Rule, Subject, Target};
use crate::usecase::{AuditPolicy, Effect};

/// A permission that does not resolve, a foreign object: errors of `build`.
const MODE: Mode = Mode::Error;

fn d05(module: &str, method: &str, body: String) -> Finding {
    finding(
        Check::D05,
        MODE,
        module,
        format!("access:method:{method}"),
        format!("метод «{method}»: {body}"),
    )
}

/// Whether the LIVR rules of a field require it.
fn required(rules: &Value) -> bool {
    match rules {
        Value::Array(r) => r.iter().any(|x| x == "required"),
        Value::String(r) => r == "required",
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => false,
    }
}

/// The values of the `one_of` among the LIVR rules of a field.
fn one_of(rules: &Value) -> Option<Vec<String>> {
    let list = match rules {
        Value::Array(r) => r.iter().find_map(|x| x.get("one_of")),
        Value::Object(_) => rules.get("one_of"),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => None,
    }?;
    let values = list
        .as_array()
        .or_else(|| list.get(0).and_then(Value::as_array))?;
    Some(
        values
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
    )
}

/// Whether the method of a use case writes (`x-effect` other than `NONE`).
fn writes(info: &crate::usecase::MethodInfo) -> bool {
    match info.ext.effect {
        Some(e) => e != Effect::None,
        None => !info.ext.read_only && info.ext.audit != AuditPolicy::Skip,
    }
}

/// Whether `module` may name the object of `owner` (the module path of a marker), that is, whether
/// `owner` is in the module's own crate or in the core.
fn own_marker(b: &AppBuilder, module: &str, owner: &str) -> bool {
    let krate = crate::typed::origin::crate_of(owner);
    krate == "engine" || b.module_crates.get(module).is_some_and(|c| *c == krate)
}

fn core(module: &str) -> bool {
    module.is_empty() || module == super::ENGINE
}

/// Checks every method of the build against the catalog of permissions.
pub(crate) fn check(b: &AppBuilder, out: &mut Vec<Finding>) {
    let Some(catalog) = b.slot_ref::<Built>().map(|c| std::sync::Arc::clone(&c.0)) else {
        return;
    };
    for m in b.rpc.iter() {
        let mut method = Method {
            b,
            catalog: &catalog,
            info: m.info(),
            module: m.ext().module.as_str(),
            name: m.name(),
            problems: Vec::new(),
            foreign_report: None,
        };
        let access = m.ext().access;
        method.params(access);
        method.permissions(access);
        let Method {
            module,
            name,
            problems,
            foreign_report,
            ..
        } = method;
        out.extend(problems.into_iter().map(|body| d05(module, name, body)));
        out.extend(foreign_report);
    }

    processor_methods(b, out);
    drills(b, out);
}

/// A method whose declared access is checked.
struct Method<'a> {
    b: &'a AppBuilder,
    catalog: &'a AccessCatalog,
    info: &'a crate::usecase::MethodInfo,
    module: &'a str,
    name: &'a str,
    problems: Vec<String>,
    /// The method names a report of another module (D06).
    foreign_report: Option<Finding>,
}

impl<'a> Method<'a> {
    fn problem(&mut self, body: String) {
        self.problems.push(body);
    }

    fn has(&self, perm: &PermCode) -> bool {
        self.catalog.index(perm).is_some()
    }

    /// The input rules of the param `path` (of its first key).
    fn field(&self, path: &str) -> Option<&'a Value> {
        let first = match path.split_once('.') {
            Some((first, _)) => first,
            None => path,
        };
        self.info.input.get(first)
    }

    /// The params that the target, the subject, the switch and the rule read are in the input, and
    /// those that name an object are required.
    fn params(&mut self, access: Access) {
        let named: Option<(&str, bool)> = match access.target() {
            Some(Target::Param(p) | Target::Id(p) | Target::Body(p) | Target::Via(p, _)) => {
                Some((p, true))
            }
            Some(Target::Codes(p)) => Some((p, false)),
            Some(Target::Fixed(_)) | None => None,
        };
        let subject = match access {
            Access::SelfOr(_, Subject::User(p) | Subject::Service(p)) => Some((p, false)),
            Access::SelfOr(_, Subject::Via(p, _)) => Some((p, true)),
            Access::Switch(p, _) => Some((p, false)),
            Access::Anonymous
            | Access::Public
            | Access::Document(..)
            | Access::Catalog(..)
            | Access::Owner(..)
            | Access::Report(_)
            | Access::Object(..)
            | Access::Processor(..)
            | Access::Special(_)
            | Access::Resolve(_) => None,
        };
        let rule_param = match access.rule_of() {
            Some(Rule::New(p) | Rule::Choice(p)) => Some((p, false)),
            Some(Rule::Save { body, post }) => {
                if let Some(post) = post
                    && self.field(post).is_none()
                {
                    self.problem(format!(
                        "параметра «{post}» правила Save немає у вхідній схемі"
                    ));
                }
                Some((body, false))
            }
            Some(Rule::Repost | Rule::MarkPosted) | None => None,
        };
        if !self.info.input.is_object() {
            return;
        }

        for (p, must) in [named, subject, rule_param].into_iter().flatten() {
            match self.field(p) {
                None => self.problem(format!(
                    "параметра «{p}», який називає доступ, немає у вхідній схемі"
                )),
                Some(rules) if must && !p.contains('.') && !required(rules) => {
                    self.problem(format!(
                        "параметр «{p}», який називає об'єкт доступу, не обов'язковий: без нього ціль порожня"
                    ))
                }
                Some(_) => {}
            }
        }
    }

    /// The permissions that the access names are in the catalog.
    fn permissions(&mut self, access: Access) {
        match access {
            Access::Processor(code, a) => self.processor(code, a),
            Access::Special(s) | Access::SelfOr(s, _) => {
                if !self.has(&PermCode::special(s.code())) {
                    self.problem(format!(
                        "спеціального права «{}» не оголошено (внесок у access::Specials)",
                        s.code()
                    ));
                }
            }
            Access::Document(a, Target::Fixed(o), _) => {
                let perm = match o.kind {
                    ObjectCodeKind::Document => Some(PermCode::document(o.code(), a)),
                    ObjectCodeKind::Report => Some(PermCode::report(o.code())),
                    ObjectCodeKind::Catalog => None,
                };
                self.fixed(o.code(), o.owner, perm);
            }
            Access::Catalog(a, Target::Fixed(o), _) => {
                let perm = match o.kind {
                    ObjectCodeKind::Catalog => Some(PermCode::catalog(o.code(), a)),
                    ObjectCodeKind::Report => Some(PermCode::report(o.code())),
                    ObjectCodeKind::Document => None,
                };
                self.fixed(o.code(), o.owner, perm);
            }
            Access::Report(Target::Fixed(o)) => self.report(o.code()),
            Access::Object(k, action, _) => {
                if k.action(action).is_none() {
                    self.problem(format!("у виду «{}» немає дії «{action}»", k.code()));
                }
            }
            Access::Switch(p, cases) => self.switch(p, cases),
            Access::Anonymous
            | Access::Public
            | Access::Document(..)
            | Access::Catalog(..)
            | Access::Owner(..)
            | Access::Report(_)
            | Access::Resolve(_) => {}
        }
    }

    fn processor(&mut self, code: &str, a: ProcAction) {
        if !self.has(&PermCode::processor(code, ProcAction::View)) {
            self.problem(format!("обробку «{code}» не зареєстровано"));
        }
        match (a, writes(self.info)) {
            (ProcAction::Run, false) => self.problem(format!(
                "дія «RUN» обробки «{code}» — лише для методу, що записує (x-effect не NONE)"
            )),
            (ProcAction::View, true) => self.problem(format!(
                "метод записує, а доступ — «VIEW» обробки «{code}»: запис — «RUN»"
            )),
            _ => {}
        }
    }

    fn report(&mut self, code: &str) {
        let module = self.module;
        match self.b.reports.get(code) {
            None => self.problem(format!("звіту «{code}» не зареєстровано")),
            Some(r) if !core(module) && !core(&r.meta.module) && r.meta.module != module => {
                self.foreign_report = Some(finding(
                    Check::D06,
                    MODE,
                    module,
                    format!("access:method:{}", self.name),
                    format!(
                        "метод «{}» називає звіт «{code}» модуля «{}»: лише свій або ядровий",
                        self.name, r.meta.module
                    ),
                ));
            }
            Some(_) => {}
        }
    }

    fn switch(&mut self, p: &str, cases: &[(Option<&str>, &[Perm])]) {
        let values = self.field(p).and_then(one_of);
        for (v, perms) in cases {
            if let (Some(v), Some(values)) = (v, &values)
                && !values.iter().any(|x| x == v)
            {
                self.problem(format!(
                    "значення «{v}» таблиці Switch не входить до допустимих значень параметра «{p}»"
                ));
            }
            for perm in *perms {
                if !self.has(&perm.code()) {
                    self.problem(format!(
                        "права «{}» таблиці Switch немає в каталозі",
                        perm.code()
                    ));
                }
            }
        }
    }

    /// A fixed document or catalog type that the method names: the catalog has it with the action
    /// (`perm`; `None` if the type is of another kind), and it is the module's own or the core's
    /// (D06).
    fn fixed(&mut self, code: &str, owner: &str, perm: Option<PermCode>) {
        let Some(perm) = perm else {
            self.problem(format!("«{code}» — не той вид об'єкта для доступу"));
            return;
        };
        if !self.has(&perm) {
            self.problem(format!(
                "права «{}» немає в каталозі: такого об'єкта чи дії немає (точний каталог)",
                perm.as_str()
            ));
        }
        if !core(self.module) && !own_marker(self.b, self.module, owner) {
            self.problem(format!(
                "«{code}» — об'єкт іншого модуля (D06): метод називає лише свій чи ядровий об'єкт"
            ));
        }
    }
}

/// A processor's method has its processor's access.
fn processor_methods(b: &AppBuilder, out: &mut Vec<Finding>) {
    for p in b.processors.values() {
        let Some(method) = p.method.as_deref() else {
            continue;
        };
        let Some(m) = b.rpc.get(method) else {
            continue;
        };
        let fits = match m.ext().access {
            Access::Processor(code, _) => code == p.code,
            Access::Public => true,
            Access::Document(_, Target::Codes(_), _)
            | Access::Catalog(_, Target::Codes(_), _)
            | Access::Report(Target::Codes(_))
            | Access::Object(_, _, Target::Codes(_)) => true,
            Access::Anonymous
            | Access::SelfOr(..)
            | Access::Document(..)
            | Access::Catalog(..)
            | Access::Owner(..)
            | Access::Report(_)
            | Access::Object(..)
            | Access::Special(_)
            | Access::Switch(..)
            | Access::Resolve(_) => false,
        };
        if !fits {
            out.push(d05(
                &p.module,
                method,
                format!(
                    "метод обробки «{}» має доступ «{}»: лише доступ своєї обробки (Processor) або фільтр без власного права",
                    p.code,
                    m.ext().access.x_access()
                ),
            ));
        }
    }
}

/// `drill_access` is only on a report that opens by a drill-down.
fn drills(b: &AppBuilder, out: &mut Vec<Finding>) {
    if let Some(drills) = b.slot_ref::<crate::platform::api::access::DrillAccess>() {
        for (code, (module, _)) in &drills.0 {
            if !b.reports.get(code).is_some_and(|r| r.meta.drill_only) {
                out.push(finding(
                    Check::D05,
                    MODE,
                    module,
                    format!("access:drill:{code}"),
                    format!(
                        "звіт «{code}»: доступ розшифровки оголошують лише для звіту, що відкривається тільки розшифровкою"
                    ),
                ));
            }
        }
    }
}
