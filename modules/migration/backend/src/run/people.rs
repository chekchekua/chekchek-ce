//! The rows of persons and employees with their divisions and positions: matching, creation and the
//! report of what is not transferred.

use module_sdk_ledger::core_catalogs::{
    Citizenship, DivisionData, DivisionKind, Person, PersonData,
};
use module_sdk_ledger::kernel::{Address, Rnokpp};
use module_sdk_ledger::kinds::{Division, Employee};
use module_sdk_ledger::people::EmployeeData;
use module_sdk_ledger::people::position::Position;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref, TypedRow};

use super::Run;
use super::catalog::{Desired, Found, UpsertAt};
use super::lists::{DEFAULT_EXPENSE_ACCOUNT, Seen, place, ref_of, text_of};
use crate::contract::{EmploymentTerms, MAIN_EMPLOYMENT};
use crate::dict::{dict, normalize_name};
use crate::read::values;
use crate::report::{ItemRecord, MigrationNotice as N, Noticed, Place};
use crate::sheet::fields::{employees as ef, persons as pf};
use crate::sheet::{DataRow, Sheet};

/// The parts of a person's name: the columns of the file, or its full name split by words.
struct PersonParts {
    last: String,
    first: String,
    middle: Option<String>,
}

impl PersonParts {
    fn of(r: &DataRow) -> Option<Self> {
        if let (Some(last), Some(first)) = (r.text(pf::LAST_NAME), r.text(pf::FIRST_NAME)) {
            return Some(PersonParts {
                last,
                first,
                middle: r.text(pf::MIDDLE_NAME),
            });
        }
        let full = r.text(pf::NAME)?;
        let parts: Vec<&str> = full.split_whitespace().collect();
        // saturate: a name of one word has no first name
        let part = |i: usize| parts.get(i).map(|s| s.to_string()).unwrap_or_default();
        Some(PersonParts {
            last: part(0),
            first: part(1),
            middle: (parts.len() > 2).then(|| parts[2..].join(" ")),
        })
    }

    fn full(&self) -> String {
        [Some(&self.last), Some(&self.first), self.middle.as_ref()]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The card of a person as the row gives it.
fn person_card(
    r: &DataRow,
    name: PersonParts,
    rnokpp: Option<String>,
    birth: Option<chrono::NaiveDate>,
) -> Desired {
    let f = PersonData::F;
    let ukrainian = r.text(pf::CITIZENSHIP).is_none_or(|c| {
        matches!(
            crate::dict::normalize_value(&c).as_str(),
            "україна" | "украина" | "ua" | "громадянин україни"
        )
    });
    let mut d = Desired::named(name.full());
    d.set(f.last_name, name.last);
    d.set(f.first_name, name.first);
    d.set_opt(f.middle_name, name.middle);
    d.set_opt(f.rnokpp, rnokpp);
    d.set_opt(f.birth_date, birth);
    d.set_opt(f.sex, r.text(pf::SEX).and_then(|t| dict().sexes.get(&t)));
    d.by_default(
        f.citizenship,
        if ukrainian {
            Citizenship::Ukraine
        } else {
            Citizenship::Foreign
        },
    );
    d.set_opt(f.address, r.text(pf::ADDRESS).map(Address::Text));
    d.set_opt(f.phone, r.text(pf::PHONE));
    d
}

impl Run<'_> {
    /// The person of a row of the persons or employees sheet: matched (link, РНОКПП, ПІБ with
    /// the date of birth, a unique ПІБ) or created. A person of the employees sheet that is
    /// already in the base is only matched: the personal card is not changed from a list of
    /// employees (Закон № 2297-VI ст. 6 — no more personal data than the list gives).
    pub(super) fn person_of(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        s: &Sheet,
        r: &DataRow,
        seen: &mut Seen,
        own_sheet: bool,
    ) -> Result<Option<Id>> {
        let p = place(s, r);
        let Some(name) = PersonParts::of(r) else {
            self.report.error(p.at(
                "name_missing",
                "не заповнено прізвище, ім'я — рядок не переноситься",
            ));
            return Ok(None);
        };
        let pib = name.full();
        let rnokpp = values::code(r.cell(pf::RNOKPP), &[Rnokpp::LEN]);
        let Some(birth) = self.date_field(&p, r, s, pf::BIRTH_DATE) else {
            return Ok(None);
        };
        let d = person_card(r, name, rnokpp.clone(), birth);

        let key = rnokpp
            .as_ref()
            .map(|c| format!("rnokpp:{c}"))
            .unwrap_or_else(|| format!("name:{}", normalize_name(&pib)));
        if own_sheet && let Some(first) = seen.get(&key).cloned() {
            self.duplicate(Person::CODE, &p, &pib, &d, &first);
            return Ok(first.2);
        }

        let found = self.find_person(&ctx.read(), &key, rnokpp.as_deref(), &pib, birth)?;
        if found.is_none() && rnokpp.is_none() {
            self.skip_person_without_code(&p, &pib, own_sheet);
            return Ok(None);
        }
        let (id, rec) = match found {
            Some(found) if !own_sheet => {
                let person = found.id;
                let rec = self.matched_person(&p, &pib, found);
                self.set_link(ctx, Person::CODE, &key, person)?;
                (Some(person), rec)
            }
            found => self.upsert(
                ctx,
                UpsertAt {
                    ty: Person::CODE,
                    place: &p,
                    text: &pib,
                },
                d.clone(),
                found,
                Some(&key),
            ),
        };
        self.report.item(rec);
        if own_sheet {
            seen.insert(key, (r.num, d, id));
        }
        Ok(id)
    }

    /// A person by link, РНОКПП or name. Several of one name are told apart by the date of birth.
    fn find_person(
        &mut self,
        ctx: &ReadCtx<'_>,
        key: &str,
        rnokpp: Option<&str>,
        name: &str,
        birth: Option<chrono::NaiveDate>,
    ) -> Result<Option<Found>> {
        let f = PersonData::F;
        if let Some(id) = self.linked(ctx, Person::CODE, key)? {
            return Ok(Some(Found::by(id, "link")));
        }
        if let Some(code) = rnokpp {
            let found = self.find_by(ctx, Person::CODE, |i| {
                Ok(text_of(&i.data, f.rnokpp)? == code)
            })?;
            if let Some(id) = found.first() {
                return Ok(Some(Found::by(*id, "rnokpp")));
            }
        }

        let mut by_name = self.by_name(ctx, Person::CODE, name)?;
        if let Some(birth) = birth {
            let mut with_birth: Vec<Id> = Vec::new();
            for id in &by_name {
                if let Some(person) = self.get(Person::CODE, id)
                    && person.data.read(f.birth_date)? == Some(birth)
                {
                    with_birth.push(*id);
                }
            }
            if !with_birth.is_empty() {
                by_name = with_birth;
            }
        }
        Ok(match by_name.as_slice() {
            [one] => Some(Found::by(*one, "name")),
            _ => None,
        })
    }

    /// A new person without a РНОКПП is not created. The card needs the code (or a refusal of it with
    /// the passport, which is not transferred, Закон № 2297-VI ст. 6), so the row waits for the code
    /// in the file.
    fn skip_person_without_code(&mut self, p: &Place, pib: &str, own_sheet: bool) {
        self.report.notice(p.notice_at(N::RnokppMissing,
            format!(
                "у «{pib}» немає РНОКПП — фізичну особу{} не перенесено; допишіть РНОКПП у файл і перенесіть його ще раз",
                if own_sheet { "" } else { " і працівника" }
            ),
        ));
        self.report.item(ItemRecord {
            message: Some("немає РНОКПП".into()),
            ..ItemRecord::of(p, Person::CODE, "skip", pib, pib)
        });
    }

    /// The report of a person matched from the employees sheet: linked, not changed.
    fn matched_person(&self, p: &Place, pib: &str, found: Found) -> ItemRecord {
        let name = self
            .get(Person::CODE, &found.id)
            // saturate: a card that is not in the base yet is named by the file
            .map_or(pib, |card| card.name.as_str());
        ItemRecord {
            matched_by: Some(found.by.to_string()),
            id: self.shown(Some(found.id)),
            ..ItemRecord::of(p, Person::CODE, "match", pib, name)
        }
    }

    /// A division or a position by name, created when absent.
    pub(super) fn named(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        ty: &str,
        p: &Place,
        name: &str,
    ) -> Option<Id> {
        let key = format!("name:{}", normalize_name(name));
        match self.find_by_name_or_link(&ctx.read(), ty, name, &key) {
            Ok(Some(found)) => return Some(found.id),
            Ok(None) => {}
            Err(e) => {
                self.report.error(p.at("catalog_error", e.to_string()));
                return None;
            }
        }
        let mut d = Desired::named(name);
        if ty == Division::CODE {
            d.by_default(DivisionData::F.kind, DivisionKind::Other);
        }
        match self.create_ref(ctx, ty, p, name, d) {
            Ok(id) => {
                // The link is what a repeated import finds the item by: a failure to save it is an
                // error of the row, not a silent duplicate next time.
                if let Err(e) = self.set_link(ctx, ty, &key, id) {
                    self.report.error(p.at("catalog_error", e.to_string()));
                }
                Some(id)
            }
            Err(e) => {
                self.report.error(e);
                None
            }
        }
    }

    pub(super) fn employee_row(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        s: &Sheet,
        r: &DataRow,
        seen: &mut Seen,
    ) -> Result<()> {
        let p = place(s, r);
        let code = values::code(r.cell(ef::CODE), &[]);
        let dedup = code.as_ref().map(|c| format!("tab:{c}"));
        if let Some(k) = &dedup
            && let Some(first) = seen.get(k).cloned()
        {
            // saturate: a blank name in the file stays blank: the line is reported
            let d = Desired::named(r.text(ef::NAME).unwrap_or_default());
            self.duplicate(Employee::CODE, &p, &d.name.clone(), &d, &first);
            return Ok(());
        }
        let Some(hire) = self.date_field(&p, r, s, ef::HIRE_DATE) else {
            return Ok(());
        };
        let Some(dismissal) = self.date_field(&p, r, s, ef::DISMISSAL_DATE) else {
            return Ok(());
        };
        let Some(salary) = self.amount_field(&p, r, s, ef::SALARY) else {
            return Ok(());
        };
        let Some(person) = self.person_of(ctx, s, r, &mut Seen::new(), false)? else {
            return Ok(());
        };

        let f = EmployeeData::F;
        let name = self
            .get(Person::CODE, &person)
            .map(|i| i.name.clone())
            // saturate: a person without a name shows blank
            .unwrap_or_default();
        let mut d = Desired {
            code: code.clone(),
            ..Desired::named(name.clone())
        };
        d.set(f.person, Ref::new(person));
        let employment = r
            .text(ef::EMPLOYMENT_TYPE)
            .and_then(|t| dict().employment_types.get(&t));
        let terms = EmploymentTerms::F;
        match employment.clone() {
            Some(employment) => d.set(terms.employment_type, employment),
            None => d.by_default(terms.employment_type, MAIN_EMPLOYMENT.to_string()),
        }
        d.set_opt(f.hire_date, hire);
        d.set_opt(f.dismissal_date, dismissal);
        d.set_opt(terms.salary, salary);
        if let Some(rate) = r.text(ef::WORK_RATE) {
            // The text of the file: the card checks that it is a number and names the field.
            d.set_json(terms.work_rate, json!(rate.replace(',', ".")));
        }
        // The division and the position created for this row are reported after the employee.
        let before = self.report.items.len();
        self.workplace(ctx, &p, r, &mut d);
        let deferred: Vec<ItemRecord> = self.report.items.drain(before..).collect();
        let expense = self.wage_account(s, r);
        d.set_json(
            terms.expense,
            module_sdk_ledger::meta::address_default(&expense),
        );

        let key = dedup
            .clone()
            .unwrap_or_else(|| format!("name:{}", normalize_name(&name)));
        let found = self.find_employee(
            &ctx.read(),
            &key,
            code.as_deref(),
            person,
            employment.as_deref(),
        )?;
        let (id, rec) = self.upsert(
            ctx,
            UpsertAt {
                ty: Employee::CODE,
                place: &p,
                text: &name,
            },
            d.clone(),
            found,
            Some(&key),
        );
        self.report.item(rec);
        self.report.items.extend(deferred);
        if let Some(k) = dedup {
            seen.insert(k, (r.num, d, id));
        }
        Ok(())
    }

    /// The expense account of the wages: the one of the file, otherwise 92, with one warning per run.
    fn wage_account(&mut self, s: &Sheet, r: &DataRow) -> String {
        if let Some(account) = r
            .text(ef::EXPENSE_ACCOUNT)
            .and_then(|t| values::account_code(&t))
        {
            return account;
        }
        if !self.expense_default_warned {
            self.expense_default_warned = true;
            self.report.notice(Noticed::of(N::ExpenseAccountDefault, crate::report::Issue {
                file: Some(s.file_name.clone()),
                message: format!(
                    "{}: рахунку витрат на оплату праці у файлі немає — для всіх працівників указано 92 «Адміністративні витрати»; змініть його в картках, де потрібно",
                    s.file_name
                ),
                ..Default::default()
            }));
        }
        DEFAULT_EXPENSE_ACCOUNT.code().to_string()
    }

    /// The division and the position of an employee, found by name or created.
    fn workplace(&mut self, ctx: &mut WriteCtx<'_>, p: &Place, r: &DataRow, d: &mut Desired) {
        let f = EmployeeData::F;
        if let Some(division) = r.text(ef::DIVISION)
            && let Some(id) = self.named(ctx, Division::CODE, p, &division)
        {
            d.set(f.division, Ref::new(id));
        }
        if let Some(position) = r.text(ef::POSITION)
            && let Some(id) = self.named(ctx, Position::CODE, p, &position)
        {
            d.set(f.position, Ref::new(id));
        }
    }

    /// An employee record by link, by the personnel number, or by the person and the kind of
    /// employment (a blank kind of a record is the main job).
    fn find_employee(
        &mut self,
        ctx: &ReadCtx<'_>,
        key: &str,
        code: Option<&str>,
        person: Id,
        employment: Option<&str>,
    ) -> Result<Option<Found>> {
        if let Some(id) = self.linked(ctx, Employee::CODE, key)? {
            return Ok(Some(Found::by(id, "link")));
        }
        if let Some(code) = code {
            let found = self.find(ctx, Employee::CODE, |e| e.code == code)?;
            if let Some(id) = found.first() {
                return Ok(Some(Found::by(*id, "tab")));
            }
        }

        // saturate: a row without a kind of employment is the main job
        let wanted = employment.unwrap_or(MAIN_EMPLOYMENT);
        let found = self.find_by(ctx, Employee::CODE, |e| {
            let own = text_of(&e.data, EmploymentTerms::F.employment_type)?;
            Ok(ref_of(&e.data, EmployeeData::F.person)? == Some(person)
                && (own == wanted || (own.is_empty() && wanted == MAIN_EMPLOYMENT)))
        })?;
        Ok(found.first().map(|id| Found::by(*id, "person")))
    }
}
