//! Data of the natural person behind an employee record (tenant-level card `person`): the name in
//! parts, citizenship, sex, children, dated social tax benefits and disability. Every employee has
//! this card. Without its dated benefits, the PSP comes from `psp` / `pspKind` / `pspChildren` of
//! the employee card, and the disability also from `disabled`. The sex is read in one place,
//! [`person_sex`].

use chrono::{Datelike, NaiveDate};
use module_sdk_ledger::core_catalogs::{
    CHILDREN, ChildRow, Citizenship, DISABILITIES, DisabilityRow, PSP_BENEFITS, PersonData,
    PspBenefitRow, PspKind, Sex,
};
use module_sdk_ledger::kernel::PersonName;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocFields, TypedRow};

use crate::domain::count::Tally;
use crate::domain::text::OrBlank;
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::catalogs::table_rows;
use crate::payroll::Rates;
use crate::payroll::{PspCoefs, PspSize, psp_right};

/// A child of the person (for the PSP per child and the age checks).
#[derive(Debug, Clone, PartialEq)]
pub struct Child {
    pub birth: NaiveDate,
    pub disabled: bool,
}

/// A dated social tax benefit of the person card.
#[derive(Debug, Clone, PartialEq)]
pub struct PspBenefit {
    pub kind: String,
    pub from: NaiveDate,
    pub to: Option<NaiveDate>,
}

/// A dated disability of the person card.
#[derive(Debug, Clone, PartialEq)]
pub struct Disability {
    pub from: NaiveDate,
    pub to: Option<NaiveDate>,
    /// Group `1`, `2` or `3` (ч. 7 ст. 6 Закону «Про відпустки»).
    pub group: String,
}

/// The loss of the status of a resident. Пп. 169.3.4 ПКУ: the social tax benefit is given «з
/// урахуванням останнього місячного податкового періоду, в якому платник податку … втрачає статус
/// резидента». The month of the loss is that of the first day of the row «Податковий нерезидент»
/// (the law does not name the day: перевірити).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResidenceLoss {
    /// From which day the person is a nonresident.
    pub on: NaiveDate,
    /// From which day the person is a resident again.
    pub back: Option<NaiveDate>,
}

/// What payroll needs to know about a person.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PersonInfo {
    pub last_name: String,
    pub first_name: String,
    pub middle_name: String,
    pub rnokpp: String,
    /// The passport of a person who refused the РНОКПП; blank for the others.
    pub passport: String,
    /// Citizen of Ukraine (Д1 графа 05, J3001005 графа 9).
    pub citizen_ua: bool,
    /// The sex ([`person_sex`]).
    pub sex: PersonSex,
    pub birth_date: Option<NaiveDate>,
    pub children: Vec<Child>,
    pub psp_benefits: Vec<PspBenefit>,
    pub disabilities: Vec<Disability>,
    /// The rows of «Податковий статус» by date: from which day the person is a nonresident (`true`)
    /// or a resident.
    pub nonresident_from: Vec<(NaiveDate, bool)>,
    /// The versions of the age of the social tax benefit for children (`payroll.psp_child_age`,
    /// пп. 169.1.2, 169.3.3 ПКУ), read with the card: the benefit of a month takes the version on
    /// its last day ([`Self::psp_children`]).
    pub psp_child_age: Vec<module_sdk_ledger::NormVersion>,
    /// The ages of [`Self::psp_child_age`], parsed when read (a version is a whole number of
    /// years, `norms.versions.set` checks it).
    pub psp_child_ages: Vec<(module_sdk_ledger::NormVersion, i32)>,
}

/// The codes in a row of a person card table that are kept as text (`PspBenefit::kind`,
/// `Disability::group`): they are read as the stored text, including a code the enum does not know.
#[derive(DocFields, Debug, Clone, PartialEq)]
struct RowCodes {
    #[field(label = "Вид пільги")]
    kind: Option<String>,
    #[field(label = "Група")]
    group: Option<String>,
}

/// A person's sex as the program knows it, read in one place, [`person_sex`]. When a card is
/// written, it takes «Стать» from its valid РНОКПП as the default value
/// (`engine::people::person::rnokpp_facts`). So a card without «Стать» has no valid РНОКПП to
/// suggest one: the sex is a fact of the card, never a guess by the reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PersonSex {
    /// «Стать» of the person card.
    Card(Sex),
    /// Not on the card (there is no valid РНОКПП, or the person refused one): the reports cannot be
    /// filed without it (`payroll.person_sex_unknown`).
    #[default]
    Unknown,
}

impl PersonSex {
    /// The sex of the card.
    pub fn card(self) -> Option<Sex> {
        match self {
            PersonSex::Card(s) => Some(s),
            PersonSex::Unknown => None,
        }
    }

    /// The card says «Жіноча».
    pub fn is_female(self) -> bool {
        self.card() == Some(Sex::Female)
    }

    /// The sex is set on the card.
    pub fn is_known(self) -> bool {
        self.card().is_some()
    }
}

/// `hr::person_sex()`: the sex on a person card ([`PersonSex`]). The reports and the checks read
/// the sex only through it.
pub fn person_sex(person: &CatalogItem) -> Result<PersonSex> {
    Ok(person
        .data_draft::<PersonData>()
        .strict()?
        .sex
        // saturate: a blank sex is the explicit state `Unknown`: the reports reject it
        // (`payroll.person_sex_unknown`), and nothing is guessed
        .map_or(PersonSex::Unknown, PersonSex::Card))
}

impl PersonInfo {
    /// The number of the person in 4ДФ (графа 2): the РНОКПП, or the series and number of the
    /// passport of a person who refused it (Порядок № 4, розд. IV).
    pub fn tax_number(&self) -> &str {
        if self.rnokpp.is_empty() {
            &self.passport
        } else {
            &self.rnokpp
        }
    }

    /// The number of the insured person in Д1 (графа 07) and Д5 (графа 08). For a person who
    /// refused the РНОКПП it is «БК», the series and the number of a passport booklet, or «П» and
    /// the 9 digits of an ID card (Порядок № 4, розд. II, підрозд. 2, п. 5: «для ідентифікації
    /// застрахованої особи у Пенсійному фонді України»).
    pub fn insured_number(&self) -> String {
        if !self.rnokpp.is_empty() || self.passport.is_empty() {
            return self.rnokpp.clone();
        }
        let card = self.passport.chars().all(|c| c.is_ascii_digit());
        format!("{}{}", if card { "П" } else { "БК" }, self.passport)
    }

    /// The name in parts as a value object (`PersonName::full`, `short`).
    pub fn name(&self) -> PersonName {
        PersonName::new(&self.last_name, &self.first_name, &self.middle_name)
    }

    /// The card says «Жіноча» ([`PersonSex::is_female`]).
    pub fn female(&self) -> bool {
        self.sex.is_female()
    }

    /// The sex is set on the card.
    pub fn sex_known(&self) -> bool {
        self.sex.is_known()
    }

    /// Sex for the reports (Д1 графа 06, J0500110 рядки 106 / 107): the card; unknown counts as
    /// male, and the reports refuse the export (`payroll.person_sex_unknown`).
    pub fn female_for_reports(&self) -> bool {
        self.sex.is_female()
    }
}

impl PersonInfo {
    /// Person data of an employee record: its person card.
    pub fn of(ctx: &dyn module_sdk_ledger::BoundedReads, emp: &Employee) -> Result<Self> {
        let card = emp.person_card(ctx)?;
        let (d, p) = (&card.data, PersonData::F);

        // The card keeps the parts of the name (the last and first names are required). A card
        // without a РНОКПП takes the one of the employee record, which is filled from the card and
        // checked against it when both are given. A person who refused the РНОКПП is known by the
        // passport of the card (ПКУ п. 63.7 абз. 2): the record may still keep the number given
        // before the refusal.
        let refused = d.read(p.no_rnokpp)?.is_some_and(|refused| refused);
        let own = d.read(p.rnokpp)?;
        let (rnokpp, passport) = if refused {
            (own.or_blank(), d.read(p.passport)?.or_blank())
        } else {
            (own.unwrap_or_else(|| emp.rnokpp.clone()), String::new())
        };
        let mut info = PersonInfo {
            last_name: d.read_req(p.last_name)?,
            first_name: d.read_req(p.first_name)?,
            // saturate: «По батькові» is optional in the card (a person may have none)
            middle_name: d.read(p.middle_name)?.unwrap_or_default(),
            rnokpp,
            passport,
            citizen_ua: d.read(p.citizenship)? != Some(Citizenship::Foreign),
            sex: person_sex(&card)?,
            birth_date: d.read(p.birth_date)?,
            ..Default::default()
        };
        info.set_psp_child_age(crate::hr::model::norms::keys::PSP_CHILD_AGE.versions(ctx)?)?;
        let (c, b, g, codes) = (ChildRow::F, PspBenefitRow::F, DisabilityRow::F, RowCodes::F);
        for r in table_rows(d, CHILDREN) {
            if let Some(birth) = r.read(c.birth_date)? {
                info.children.push(Child {
                    birth,
                    disabled: r.read(c.disabled)? == Some(true),
                });
            }
        }
        for r in table_rows(d, PSP_BENEFITS) {
            if let Some(from) = r.read(b.from)? {
                info.psp_benefits.push(PspBenefit {
                    kind: r.read_req(codes.kind)?,
                    from,
                    to: r.read(b.to)?,
                });
            }
        }
        for r in table_rows(d, DISABILITIES) {
            if let Some(from) = r.read(g.from)? {
                info.disabilities.push(Disability {
                    from,
                    to: r.read(g.to)?,
                    group: r.read_req(codes.group)?,
                });
            }
        }
        info.nonresident_from = crate::payroll::tax_residence(d)?;

        Ok(info)
    }

    /// Keeps the versions of `payroll.psp_child_age` and their ages: a version that is not a whole
    /// number of years is an internal error, not a silent zero.
    pub fn set_psp_child_age(
        &mut self,
        versions: Vec<module_sdk_ledger::NormVersion>,
    ) -> Result<()> {
        let code = crate::hr::model::norms::keys::PSP_CHILD_AGE.code();
        self.psp_child_ages = versions
            .iter()
            .map(|v| {
                v.value
                    .trim()
                    .parse::<i32>()
                    .map(|a| (v.clone(), a))
                    .map_err(|_| {
                        Error::internal(format!(
                            "норма «{code}» має нечислове значення «{}»",
                            v.value
                        ))
                    })
            })
            .collect::<Result<_>>()?;
        self.psp_child_age = versions;
        Ok(())
    }

    /// The number of children who give the right to the social tax benefit for a month ending on
    /// `on` (all of them, or only those with a disability). The benefit for children (пп. 169.1.2,
    /// «а», «б» пп. 169.1.3 ПКУ) is granted until the end of the year in which the child turns 18
    /// (пп. 169.3.3 ПКУ), so a child counts while `on` is not later than that year. The age is the
    /// norm `payroll.psp_child_age` on `on`; with no version (before the ПКУ, «не діє»), no child
    /// gives the benefit.
    pub fn psp_children(&self, on: NaiveDate, disabled_only: bool) -> i64 {
        let Some(v) = module_sdk_ledger::norms::in_force_on(&self.psp_child_age, on) else {
            return 0;
        };
        let Some(&(_, age)) = self.psp_child_ages.iter().find(|(x, _)| {
            (x.valid_from, x.origin, x.status) == (v.valid_from, v.origin, v.status)
        }) else {
            return 0;
        };
        self.children
            .iter()
            .filter(|c| !disabled_only || c.disabled)
            .filter(|c| c.birth <= on && on.year() <= c.birth.year().saturating_add(age))
            .tally()
    }

    /// The children the program knows of for the benefit of the record `emp` in a month ending on
    /// `on`, whatever the ground: those on the person card, or else the number on the employee card
    /// (the same source a granted benefit uses, [`Self::psp_decision`]). It is used for the highest
    /// limit when no ground is applied for (`rules::taxes::psp_highest_limit_t`).
    pub fn psp_children_known(&self, emp: &Employee, on: NaiveDate) -> (i64, bool) {
        if !self.children.is_empty() {
            (self.psp_children(on, false), true)
        } else {
            (emp.psp_children.max(0), false)
        }
    }

    /// Whether the person has a disability on a date (from the card data or the employee flag).
    pub fn disabled_on(&self, emp: &Employee, on: NaiveDate) -> bool {
        emp.disabled
            || self
                .disabilities
                .iter()
                .any(|d| d.from <= on && d.to.is_none_or(|t| on <= t))
    }

    /// The last loss of the status of a resident known in month `p`; `None` for a person who has
    /// lost nothing: a resident, or a nonresident since before the hiring without a resident row
    /// earlier (whether such a person has the benefit, the law does not say; it is given for now).
    pub fn residence_loss(&self, p: Period, hired: Option<NaiveDate>) -> Option<ResidenceLoss> {
        let mut was_nonresident = false;
        let mut first = true;
        let mut last: Option<ResidenceLoss> = None;
        for &(from, nonresident) in &self.nonresident_from {
            if from > p.last_day() {
                break;
            }
            // A card without rows says «резидент», so does the time before the first row — if the
            // person already worked here.
            let was_resident = !first || hired.is_none_or(|h| h < from);
            if nonresident && !was_nonresident && was_resident {
                last = Some(ResidenceLoss {
                    on: from,
                    back: None,
                });
            }
            if !nonresident
                && was_nonresident
                && let Some(loss) = last.as_mut()
            {
                loss.back = Some(from);
            }
            was_nonresident = nonresident;
            first = false;
        }
        last
    }

    /// The last loss of the status of a resident in a month before `p` ([`Self::residence_loss`]):
    /// it ends the benefit of пп. 169.3.4 ПКУ.
    pub fn residence_loss_before(&self, emp: &Employee, p: Period) -> Option<ResidenceLoss> {
        self.residence_loss(p, emp.hire_date)
            .filter(|l| Period::of(l.on) < p)
    }

    /// The right to the social tax benefit in a month: `(benefit, income limit, kind)`, or `None`
    /// when no benefit applies. The dated benefits on the person card take precedence; without
    /// them, the application on the employee card applies. The largest benefit is taken; only the
    /// one for a child with a disability is added to the one for the other children (пп. 169.3.1).
    pub fn psp_right(
        &self,
        emp: &Employee,
        p: Period,
        rates: &Rates,
    ) -> Option<(Amount, Amount, String)> {
        match self.psp_decision(emp, p, &rates.psp_coefs, true) {
            PspDecision::Granted(g) => {
                let (benefit, limit) = psp_right(
                    g.size,
                    g.children,
                    g.disabled_children,
                    rates.psp_amount,
                    rates.psp_limit,
                    &rates.psp_coefs,
                );
                Some((benefit, limit, g.kind))
            }
            PspDecision::Refused(_) => None,
        }
    }

    /// Whether the card has the benefits both for the children and for a child with a disability.
    pub fn has_both_children_grounds(&self) -> bool {
        let has = |kind: PspKind| self.psp_benefits.iter().any(|b| b.kind == kind.code());
        has(PspKind::Children) && has(PspKind::DisabledChild)
    }

    /// Whether the social tax benefit applies to the record `emp` in month `p`, and which kind, or
    /// why not (the reason of the trace, `rules::taxes::reasons`). ПКУ (ред. 01.11.2026): the
    /// benefit reduces the wage income «від одного роботодавця» (п. 169.1), «тільки за одним місцем
    /// його нарахування» (пп. 169.2.1), and the payer chooses that place by an application to the
    /// employer (пп. 169.2.2). The exceptions of пп. 169.2.3 are exhaustive and do not name a
    /// part-time job. So:
    ///
    /// * at the main place of work, the application is that of the person card (dated benefits) or
    ///   of the employee card;
    /// * at an external part-time job, it is the application on this very record (`emp.psp`): the
    ///   person card is shared by all organizations of the database and names no place, so its
    ///   benefits would give the benefit at two places (пп. 169.2.1);
    /// * at an internal part-time job, the benefit from the same employer goes through the main
    ///   record ([`crate::payroll::PSP_OTHER_RECORD`]);
    /// * income under a civil-law or gig contract is not a wage (абз. 2 пп. 169.2.3).
    ///
    /// A person who lost the status of a resident has the benefit through the month of the loss
    /// (пп. 169.3.4, [`Self::residence_loss`]). After the return of the status a dated benefit counts
    /// from a new application (пп. 169.2.2); the mark on the employee card has no date, so it counts
    /// from the month of the return, with a warning of the payroll.
    ///
    /// If no application is in force in the month, the reason is
    /// [`crate::payroll::PSP_NO_APPLICATION`] (пп. 169.2.2). Of several grounds, the one with the
    /// largest benefit is taken (пп. 169.3.1); [`psp_right`] gives the sizes.
    ///
    /// With `sum_children` the benefit for the children with a disability is added to that for the
    /// other children when both grounds apply (пп. 169.3.1; the rule
    /// [`crate::model::changed_rules::PSP_CHILDREN_SUM`]). The person card tells how many children
    /// have a disability; the number on the employee card does not.
    pub fn psp_decision(
        &self,
        emp: &Employee,
        p: Period,
        coefs: &PspCoefs,
        sum_children: bool,
    ) -> PspDecision {
        use crate::hr::model::catalogs::employee::EmploymentType;
        use crate::payroll::{
            PSP_NO_APPLICATION, PSP_NOT_WAGE, PSP_OTHER_RECORD, PSP_RESIDENCE_LOST,
        };
        match emp.employment {
            EmploymentType::Main | EmploymentType::ExternalCombo => {}
            EmploymentType::InternalCombo => {
                return PspDecision::Refused(PSP_OTHER_RECORD);
            }
            EmploymentType::Gph | EmploymentType::Gig => {
                return PspDecision::Refused(PSP_NOT_WAGE);
            }
        }
        // The benefit ends with the month of the loss; after the return it takes a new application.
        let loss = self.residence_loss_before(emp, p);
        let applied_since = match loss {
            Some(ResidenceLoss { back: None, .. }) => {
                return PspDecision::Refused(PSP_RESIDENCE_LOST);
            }
            Some(ResidenceLoss { back, .. }) => back,
            None => None,
        };
        let on = p.last_day();

        // The dated benefits of the person card apply at the main place only (see above).
        let kinds: Vec<String> = if self.psp_benefits.is_empty() || !emp.is_main() {
            if !emp.psp {
                return PspDecision::Refused(PSP_NO_APPLICATION);
            }
            vec![if emp.psp_kind.is_empty() {
                PspKind::Basic.code().to_string()
            } else {
                emp.psp_kind.clone()
            }]
        } else {
            self.psp_benefits
                .iter()
                .filter(|b| b.from <= on && b.to.is_none_or(|t| p.first_day() <= t))
                .filter(|b| applied_since.is_none_or(|back| back <= b.from))
                .map(|b| b.kind.clone())
                .collect()
        };

        // Picks the largest benefit by comparing the sizes for a unit basic amount: the sizes are
        // monotone in the basic amount, so the choice is the same as comparing the amounts.
        let unit = Amount::from_int(100);
        let from_card = !self.children.is_empty();
        let both = |a: PspKind, b: PspKind| {
            kinds.iter().any(|k| k == a.code()) && kinds.iter().any(|k| k == b.code())
        };
        let disabled =
            if sum_children && from_card && both(PspKind::Children, PspKind::DisabledChild) {
                self.psp_children(on, true)
            } else {
                0
            };
        kinds
            .into_iter()
            .map(|kind| {
                let size = PspSize::of_code(&kind);
                let children = if from_card {
                    self.psp_children(on, kind == PspKind::DisabledChild.code())
                } else {
                    emp.psp_children
                };
                // When every child has a disability, the ground of 150 % covers them all.
                let summed = size == PspSize::Children && disabled < children;
                PspGrant {
                    kind,
                    size,
                    children,
                    disabled_children: if summed { disabled } else { 0 },
                    children_from_card: from_card,
                }
            })
            .max_by_key(|g| psp_right(g.size, g.children, g.disabled_children, unit, unit, coefs).0)
            // saturate: no application for the benefit is a refusal with its reason, a decision of
            // its own
            .map_or(
                PspDecision::Refused(PSP_NO_APPLICATION),
                PspDecision::Granted,
            )
    }
}

/// A ground of the social tax benefit in a month: the kind
/// (`module_sdk_ledger::core_catalogs::PSP_KINDS`), its size and the children it counts.
#[derive(Debug, Clone, PartialEq)]
pub struct PspGrant {
    pub kind: String,
    pub size: PspSize,
    pub children: i64,
    /// Those of `children` whose benefit of 150 % is added to that for the others (zero when only
    /// one ground applies).
    pub disabled_children: i64,
    /// Whether the children are those on the person card (otherwise it is the number on the
    /// employee card).
    pub children_from_card: bool,
}

/// [`PersonInfo::psp_decision`]: the benefit applies by a ground, or the code of the reason why
/// it does not.
#[derive(Debug, Clone, PartialEq)]
pub enum PspDecision {
    Granted(PspGrant),
    Refused(&'static str),
}

/// Full years of age on a date.
pub fn age_on(birth: NaiveDate, on: NaiveDate) -> i32 {
    let mut age = on.year() - birth.year();
    if (on.month(), on.day()) < (birth.month(), birth.day()) {
        age -= 1;
    }
    age
}

/// Whether the person born on `birth` has not reached `years` full years on `on` (an age set by a
/// norm of the law: «до 18 років», «не досягли 14 років»).
pub fn younger_than(birth: NaiveDate, on: NaiveDate, years: u32) -> bool {
    i64::from(age_on(birth, on)) < i64::from(years)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn d(s: &str) -> NaiveDate {
        module_sdk_ledger::kernel::parse_date(s).unwrap()
    }

    #[test]
    fn ages_and_children() {
        assert_eq!(age_on(d("2008-10-31"), d("2026-10-30")), 17);
        assert_eq!(age_on(d("2008-10-31"), d("2026-10-31")), 18);
        let p = PersonInfo {
            children: vec![
                Child {
                    birth: d("2016-05-01"),
                    disabled: false,
                },
                Child {
                    birth: d("2012-01-01"),
                    disabled: true,
                },
                Child {
                    birth: d("2000-01-01"),
                    disabled: false,
                },
            ],
            ..Default::default()
        };
        let _ = p;

        // пп. 169.3.3 ПКУ: a child who turns 18 in 2026 counts for the benefit until 31.12.2026.
        let q = PersonInfo {
            children: vec![Child {
                birth: d("2008-05-10"),
                disabled: false,
            }],
            ..Default::default()
        };
        let mut q = q;
        q.set_psp_child_age(vec![module_sdk_ledger::NormVersion::new(
            "payroll.psp_child_age",
            d("2011-01-01"),
            None,
            "18",
            module_sdk_ledger::BasisKind::Enacted,
            "пп. 169.3.3 ПКУ",
        )])
        .unwrap();
        assert_eq!(q.psp_children(d("2026-10-31"), false), 1);
        assert_eq!(q.psp_children(d("2027-01-31"), false), 0);
    }
}
