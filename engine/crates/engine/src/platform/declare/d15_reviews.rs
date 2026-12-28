//! D15 and the parts of D02, D03, D05 and D06 about «Перевірка обліку»: the declaration of a review
//! is complete, its codes are unique and in the namespace of its module, and what it names exists
//! and does not belong to another module.
//!
//! * **D15**: `looks_for` is not empty and does not just repeat the label; `subjects` is not empty;
//!   [`MarkRule::Dates`] has its basis. `mark` and `identity` have no default: a review without
//!   them does not compile (`ReviewMeta::new`).
//! * **D02**: the code of a review is unique among the reviews **and the rules of the books**, the
//!   code of a source of deadlines among the sources; the versions of a threshold are for a
//!   declared key.
//! * **D03**: the code of a review, of a source of deadlines and of a threshold is in the namespace
//!   of the module (the core's codes are in the space `engine`).
//! * **D05**: a declared threshold has versions; the switch `in_force` and the norms are declared
//!   norms; the permissions of `subjects` are in the catalog of permissions; a version of a
//!   threshold is well formed (a value in its unit, a basis other than `NORM`, a reference, no
//!   overlap), see `threshold.rs`.
//! * **D06**: a threshold or a norm of another module other than the core is a finding.
//!
//! Every finding is an error of `build`: the kind is new and has no old declarations.

use std::collections::{BTreeMap, BTreeSet};

use super::spaces::{Spaces, list};
use super::{CORE_MODULES, Check, Finding, Mode, finding};
use crate::app::AppBuilder;
use crate::platform::review::{MarkRule, ReviewMeta, ReviewRegistry};

/// A finding about the declaration of a review fails `build`.
pub(crate) const MODE: Mode = Mode::Error;

pub(crate) fn check(b: &AppBuilder, spaces: &Spaces, out: &mut Vec<Finding>) {
    let Some(registry) = b.slot_ref::<ReviewRegistry>() else {
        return;
    };
    let mut run = Run {
        b,
        spaces,
        registry,
        out,
    };
    let rules: BTreeSet<&str> = b.invariants.iter().map(|(r, _)| r.code()).collect();
    let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
    for e in &registry.reviews {
        let m = &e.meta;
        run.review_described(m);
        run.shown_rule(m);
        run.review_code(m, &rules, &mut seen);
        run.review_thresholds(m);
        run.review_norms(m);
        run.review_subjects(m);
    }

    run.deadline_sources();
    run.threshold_versions();
}

/// The findings of one check of the reviews.
struct Run<'a> {
    b: &'a AppBuilder,
    spaces: &'a Spaces,
    registry: &'a ReviewRegistry,
    out: &'a mut Vec<Finding>,
}

/// A review or a source of deadlines in a finding: its module and its code.
#[derive(Clone, Copy)]
struct Of<'m> {
    module: &'m str,
    code: &'m str,
}

impl<'m> Of<'m> {
    fn review(m: &'m ReviewMeta) -> Self {
        Of {
            module: &m.owner,
            code: &m.code,
        }
    }
}

impl<'a> Run<'a> {
    /// Adds a finding with the text `D15 [m] перевірка обліку «code»: …`.
    fn report(&mut self, check: Check, of: Of<'_>, what: &str, body: impl std::fmt::Display) {
        self.out.push(finding(
            check,
            MODE,
            of.module,
            format!("review:{}:{what}", of.code),
            format!("перевірка обліку «{}»: {body}", of.code),
        ));
    }

    fn norm_owner(&self, code: &str) -> Option<&'a str> {
        let hooks = &self.b.hooks;
        let at = hooks.norm_defs.iter().position(|d| d.code == code)?;
        hooks.norm_owners.get(at).map(String::as_str)
    }

    /// D03: the code is in the namespace of the module (the modules of tests are free of it).
    fn namespace(&mut self, of: Of<'_>, kind: &str) {
        let module = of.module;
        if self
            .b
            .manifests
            .iter()
            .any(|m| m.code == module && m.of_tests)
        {
            return;
        }
        let own: BTreeSet<String> = if module.is_empty() || CORE_MODULES.contains(&module) {
            [module.to_string()].into_iter().collect()
        } else {
            match self.spaces.own_of(module) {
                Some(own) => own.clone(),
                None => return,
            }
        };
        if !super::d03_objects::inside(of.code, &own) {
            self.report(
                Check::D03,
                of,
                "namespace",
                format!(
                    "{kind} поза простором модуля ({}): код — «<простір>.<назва>»",
                    list(Some(&own))
                ),
            );
        }
    }

    /// D15: the review says what it looks for and who sees its remarks.
    fn review_described(&mut self, m: &ReviewMeta) {
        let of = Of::review(m);
        if m.label.trim().is_empty() {
            self.report(Check::D15, of, "label", "немає назви");
        }
        if m.looks_for.trim().is_empty() {
            self.report(
                Check::D15,
                of,
                "looks_for",
                "не сказано, що вона шукає (looks_for)",
            );
        } else if m.looks_for.trim() == m.label.trim() {
            self.report(
                Check::D15,
                of,
                "looks_for",
                "опис того, що вона шукає, повторює назву",
            );
        }
        if m.subjects.is_empty() {
            self.report(
                Check::D15,
                of,
                "subjects",
                "не названо, хто бачить її зауваження (subjects)",
            );
        }
    }

    /// D15: a rule that a review shows instead of `engine.rules` (`ReviewMeta::shows_rule`) must be
    /// a rule of the books that belongs to the same module; the mark «лише дати» has its basis.
    fn shown_rule(&mut self, m: &ReviewMeta) {
        let of = Of::review(m);
        if let Some(rule) = &m.shows {
            let owner = self
                .b
                .invariants
                .iter()
                .find(|(r, _)| r.code() == rule.as_str())
                .map(|(_, o)| o.as_str());
            if owner != Some(of.module) {
                self.report(
                    Check::D15,
                    of,
                    "shows_rule",
                    format!(
                        "показує правило «{rule}», а такого правила цілісності модуля «{}» немає",
                        of.module
                    ),
                );
            }
        }
        if let MarkRule::Dates { basis } = m.mark_rule()
            && basis.trim().is_empty()
        {
            self.report(Check::D15, of, "mark", "позначка «лише дати» без підстави");
        }
    }

    /// D02, D03: the code is unique among the reviews and the rules of the books, and in the
    /// namespace of the module.
    fn review_code(
        &mut self,
        m: &'a ReviewMeta,
        rules: &BTreeSet<&str>,
        seen: &mut BTreeMap<&'a str, &'a str>,
    ) {
        let of = Of::review(m);
        if let Some(first) = seen.insert(of.code, of.module) {
            self.report(
                Check::D02,
                of,
                "twice",
                format!("код оголошено двічі: модулями «{first}» і «{}»", of.module),
            );
        }
        if rules.contains(of.code) {
            self.report(
                Check::D02,
                of,
                "rule",
                "код уже має правило цілісності обліку: огляд і правила — один простір кодів",
            );
        }
        self.namespace(of, "код перевірки");
    }

    /// D05, D06: a threshold has versions and belongs to the module or to the core.
    fn review_thresholds(&mut self, m: &ReviewMeta) {
        let of = Of::review(m);
        for t in m.thresholds {
            self.namespace(
                Of {
                    module: of.module,
                    code: t.code,
                },
                "код порога",
            );
            match self.registry.thresholds.get(t.code) {
                None => self.report(
                    Check::D05,
                    of,
                    "threshold",
                    format!("поріг «{}» не має жодної версії у файлі порогів", t.code),
                ),
                Some(v) if is_foreign(&v.module, of.module) => self.report(
                    Check::D06,
                    of,
                    "threshold",
                    format!(
                        "поріг «{}» — модуля «{}»: спільне число — норма ядра",
                        t.code, v.module
                    ),
                ),
                Some(_) => {}
            }
        }
    }

    /// D05, D06: the norms and the switch `in_force` are declared by the module or by the core.
    fn review_norms(&mut self, m: &ReviewMeta) {
        let of = Of::review(m);
        for n in m.norms.iter().chain(m.in_force.iter()) {
            match self.norm_owner(n.code) {
                None => self.undeclared_norm(of, n.code),
                Some(owner) if is_foreign(owner, of.module) => self.report(
                    Check::D06,
                    of,
                    "norm",
                    format!(
                        "норма «{}» — модуля «{owner}»: спільне число — норма ядра",
                        n.code
                    ),
                ),
                Some(_) => {}
            }
        }
    }

    fn undeclared_norm(&mut self, of: Of<'_>, norm: &str) {
        self.report(
            Check::D05,
            of,
            "norm",
            format!("норму «{norm}» не оголошує жоден модуль"),
        );
    }

    /// D05: the permissions of the subjects are in the catalog of permissions.
    fn review_subjects(&mut self, m: &ReviewMeta) {
        let Some(built) = self.b.slot_ref::<crate::platform::access::catalog::Built>() else {
            return;
        };
        for p in m.subjects.perms() {
            let code = p.code();
            if built.0.index(&code).is_none() {
                self.report(
                    Check::D05,
                    Of::review(m),
                    "subjects",
                    format!("права «{code}» немає в каталозі прав"),
                );
            }
        }
    }

    fn deadline_sources(&mut self) {
        let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
        for d in &self.registry.deadlines {
            let m = &d.meta;
            let of = Of {
                module: &m.owner,
                code: &m.code,
            };
            if let Some(first) = seen.insert(of.code, of.module) {
                self.report(
                    Check::D02,
                    of,
                    "twice",
                    format!(
                        "джерело строків оголошено двічі: модулями «{first}» і «{}»",
                        of.module
                    ),
                );
            }
            self.namespace(of, "код джерела строків");
            if m.subjects.is_empty() {
                self.report(
                    Check::D15,
                    of,
                    "subjects",
                    "не названо, хто бачить строки джерела (subjects)",
                );
            }
            for n in m.norms.iter().chain(m.in_force.iter()) {
                if self.norm_owner(n.code).is_none() {
                    self.undeclared_norm(of, n.code);
                }
            }
        }
    }

    /// The versions of the thresholds: for a declared key, well formed, read by a review.
    fn threshold_versions(&mut self) {
        let read: BTreeSet<&str> = self
            .registry
            .reviews
            .iter()
            .flat_map(|e| e.meta.thresholds.iter().map(|t| t.code))
            .collect();
        for (code, v) in &self.registry.thresholds {
            let of = Of {
                module: &v.module,
                code,
            };
            let Some(def) = &v.def else {
                self.report(
                    Check::D02,
                    of,
                    "threshold",
                    format!(
                        "файл `{}` дає версії порога, якого не оголошує жодна перевірка",
                        v.file
                    ),
                );
                continue;
            };
            for p in crate::platform::review::threshold_problems(def, &v.versions) {
                self.report(
                    Check::D05,
                    of,
                    "version",
                    format!("поріг «{code}» у файлі `{}`: {p}", v.file),
                );
            }
            if !read.contains(code.as_str()) {
                self.report(
                    Check::D05,
                    of,
                    "unread",
                    format!("поріг «{code}» не читає жодна перевірка"),
                );
            }
        }
    }
}

/// Whether what `owner` declares is another module's, not the core's.
fn is_foreign(owner: &str, module: &str) -> bool {
    owner != module && !CORE_MODULES.contains(&owner)
}
