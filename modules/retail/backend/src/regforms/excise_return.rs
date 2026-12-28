//! J0209514 / F0209514 «Декларація з акцизного податку» of a retail seller of beer and alcoholic
//! drinks (ПКУ п. 223.2; наказ Мінфіну від 23.01.2015 № 14).
//!
//! A payer under пп. 212.1.11 ПКУ «заповнює та подає лише розділ Д та додаток 5» (примітка 3 to the
//! form): one додаток 5 for every territory (КАТОТТГ) where the shops are, its total in row Д1.n.
//! The return goes monthly to the tax office of the payer's registration (п. 223.2); the tax is
//! paid at the place of sale (пп. 222.3.2) within 10 days after the last day of filing (пп. 222.3.1).
//!
//! The base is kept to the kopeck, the tax of a row is graph 3 × graph 4 / 100 with three decimals,
//! the total of a додаток is in whole hryvnias, so the return may differ from 641 by the rounding.

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::{Exact, Katottg, Percent};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::forms::{
    Dec0, Dec2, Fixed, FormCode, J0209514, J0209514Code, J0209514Required, J0295614, J0295614Code,
    J0295614Required,
};
use module_sdk_ledger::xml::registry;
use module_sdk_ledger::xml::{
    Check, DocState, FillRequest, Filled, FormPackage, InYear, PayTerm, PayerKind, ReportPeriod,
};

use super::cells;
use crate::model::catalogs::Store;
use crate::model::excise::{EXCISE_RATE, ExciseGroup, TAX};
use crate::registers::{RETAIL_EXCISE, RetailExciseRecord};
use crate::reports::retail_excise::RETAIL_EXCISE_REPORT;

/// The return and its додаток 5 for one kind of payer.
struct Codes {
    form: J0209514Code,
    annex: J0295614Code,
}

const LEGAL: Codes = Codes {
    form: J0209514Code::J0209514,
    annex: J0295614Code::J0295614,
};
const FOP: Codes = Codes {
    form: J0209514Code::F0209514,
    annex: J0295614Code::F0295614,
};

pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<module_sdk_ledger::xml::RegForms>(registry::form(
        package(&LEGAL),
        |ctx, req| fill(ctx, req, &LEGAL),
    ));
    m.contribute::<module_sdk_ledger::xml::RegForms>(registry::form(package(&FOP), |ctx, req| {
        fill(ctx, req, &FOP)
    }));
}

fn package(codes: &Codes) -> FormPackage {
    let (form, annex) = (codes.form.as_str(), codes.annex.as_str());
    let package = FormPackage::new(form)
        .title("Декларація з акцизного податку (роздрібна торгівля)")
        .norm("ПКУ пп. 212.1.11, 213.1.9, п. 223.2; наказ Мінфіну від 23.01.2015 № 14 у ред. наказу від 26.09.2016 № 841, зі змінами № 567, № 291, № 319")
        .periods(&[InYear::Month])
        // The edition of the order № 319 of 24.06.2025 (unverified: the first period of the form).
        .valid_from(module_sdk_ledger::kernel::period!(2025, 8))
        .for_payer(PayerKind::of_code(form))
        .filed_when(
            module_sdk_ledger::Visibility::flag(module_sdk_ledger::ProfileFlag::HasRetail),
            "Організація не веде роздрібної торгівлі",
        )
        .filed_for(files_period)
        .pays_as_declared(TAX, PayTerm::AfterFiling, declared)
        .annex(annex)
        .source(RETAIL_EXCISE_REPORT, serde_json::Map::new().into())
        .check(Check::new(
            "R500100G4 = sum(T1RXXXXG4)",
            "Рядок Д1 = сума рядків Д1.1 – Д1.n",
        ))
        .check(Check::new(
            &format!("R500100G4 = sum({annex}.R01G5)"),
            "Рядок Д1 = сума підсумків додатків 5",
        ));
    cells::describe(package, form, annex)
}

/// The month is filed once the organization has the excise: from the first month of its events on,
/// also a month without sales («подають щомісяця», п. 223.2 ПКУ).
fn files_period(ctx: &ReadCtx<'_>, org: &Id, period: &ReportPeriod) -> Result<bool> {
    let first = ctx.first_movement_date(RETAIL_EXCISE, org)?;
    Ok(first.is_some_and(|first| first <= period.last_day()))
}

/// The tax the return declares: the sum of the totals of its додатки 5.
fn declared(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: &ReportPeriod,
    books: Amount,
) -> Result<Option<Amount>> {
    let (places, _) = places(ctx, org, period)?;
    let rate = rate_on(ctx, period)?;
    let total: Amount = places.values().map(|place| place.total(rate)).sum();
    // A manual entry of the books the return does not know: the accrual of the books stays. The
    // rounding moves a total by half a hryvnia at most.
    let bound: Amount = places
        .keys()
        .map(|_| Amount::from_int(1))
        .sum::<Amount>()
        .max_of(Amount::from_int(1));
    Ok(((total - books).abs() <= bound).then_some(total))
}

fn rate_on(ctx: &ReadCtx<'_>, period: &ReportPeriod) -> Result<Percent> {
    EXCISE_RATE.on(ctx, period.last_day())?.ok_or_else(|| {
        Error::business("Ставки акцизного податку з роздрібного продажу на цей період немає")
    })
}

/// The bases of a territory by the row of додаток 5.
#[derive(Default)]
struct Place {
    bases: BTreeMap<ExciseGroup, Amount>,
}

impl Place {
    /// Graph 5: graph 3 × graph 4 / 100, three decimals.
    fn tax(base: Amount, rate: Percent) -> Fixed<3> {
        Fixed::round((Exact::from(base) * rate).decimal())
    }

    /// «Усього» in whole hryvnias.
    fn total(&self, rate: Percent) -> Amount {
        let exact: Exact = self
            .bases
            .values()
            .map(|base| Exact::new(Self::tax(*base, rate).decimal()))
            .sum();
        Amount::new(Dec0::round_uah(exact.decimal()).decimal())
    }
}

/// The bases of the period by territory, and the shops whose card names none.
fn places(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: &ReportPeriod,
) -> Result<(BTreeMap<Katottg, Place>, Vec<String>)> {
    let f = RetailExciseRecord::F;
    let rows = ctx.turnovers(
        RETAIL_EXCISE,
        org,
        period.first_day(),
        period.last_day(),
        &DimFilter::new(),
        &[f.warehouse.name(), f.group.name()],
        Periodicity::None,
    )?;

    let stores = Store::of_org(ctx, org)?;
    let (mut places, mut unknown) = (BTreeMap::<Katottg, Place>::new(), Vec::new());
    for row in rows {
        let base = row.net_amount(f.base.name())?;
        let (Some(warehouse), Some(group)) = (
            row.dim(f.warehouse.name()),
            row.dim(f.group.name()).and_then(ExciseGroup::parse),
        ) else {
            continue;
        };
        if base.is_zero() {
            continue;
        }
        let store = stores
            .iter()
            .find(|store| store.warehouse.to_string() == warehouse);
        match store
            .map(|store| store.territory(ctx))
            .transpose()?
            .flatten()
        {
            Some(territory) => {
                *places
                    .entry(territory)
                    .or_default()
                    .bases
                    .entry(group)
                    .or_default() += base;
            }
            None => {
                let name = match store {
                    Some(store) => store.name.clone(),
                    None => ctx.repr(warehouse)?,
                };
                if !unknown.contains(&name) {
                    unknown.push(name);
                }
            }
        }
    }
    Ok((places, unknown))
}

fn fill(ctx: &ReadCtx<'_>, req: &FillRequest, codes: &Codes) -> Result<Filled> {
    if req.state == DocState::Clarifying {
        return Err(Error::business(
            "Уточнюючу декларацію з акцизного податку (з додатком 7) програма не складає: подайте її в кабінеті платника",
        ));
    }
    let rate = rate_on(ctx, &req.period)?;
    let (places, unknown) = places(ctx, &req.org, &req.period)?;

    let mut form = J0209514::new(J0209514Required { HDATE1: req.today });
    let accountant = accountant_signs(req);
    form.HDATE2 = accountant;
    // The payer of пп. 212.1.11 ПКУ: «суб'єкт господарювання роздрібної торгівлі».
    form.H00G8 = true;
    form.HFILL = Some(req.today);
    let mut annexes = Vec::new();
    let mut negative = Vec::new();
    let mut total = Amount::ZERO;
    for (row, (territory, place)) in (1u32..).zip(&places) {
        let sum = place.total(rate);
        form.T1RXXXXG2S.set(row, territory.as_str());
        form.T1RXXXXG4.set(row, Dec0::round_uah(sum));
        total += sum;
        if place.bases.values().any(|base| base.is_negative()) {
            negative.push(territory.as_str().to_string());
        }
        annexes.push(annex(territory, place, rate, row, (req.today, accountant)));
    }
    form.R500100G4 = Some(Dec0::round_uah(total));
    form.R010G1 = !annexes.is_empty();

    let mut filled = Filled::new(form.into_data(codes.form));
    for annex in annexes {
        filled = filled.annex(annex.into_data(codes.annex));
    }
    for store in unknown {
        filled = filled.error(
            "store.katottg",
            format!("У картці магазину «{store}» не вказано код території за КАТОТТГ: без нього продажі магазину не потрапили в додаток 5"),
        );
    }
    for territory in negative {
        filled = filled.error(
            "R01G5",
            format!("За кодом території {territory} повернень більше, ніж продажів: від'ємного зобов'язання декларація не має — перенесіть коригування на наступний період і заповніть додаток 5 вручну"),
        );
    }
    Ok(filled)
}

/// The date next to the signature of the chief accountant; blank while the card of the organization
/// names none.
fn accountant_signs(req: &FillRequest) -> Option<Date> {
    (!req.taxpayer.accountant_name.is_empty()).then_some(req.today)
}

/// Додаток 5 of a territory: `row` is the number of its row Д1.n, `signed` the dates next to the
/// signatures of the head and of the chief accountant.
fn annex(
    territory: &Katottg,
    place: &Place,
    rate: Percent,
    row: u32,
    signed: (Date, Option<Date>),
) -> J0295614 {
    let mut form = J0295614::new(J0295614Required {
        H02G2S: format!("Д1.{row}"),
        HDATE1: signed.0,
    });
    form.HDATE2 = signed.1;
    form.HKATOTTG = Some(territory.as_str().to_string());
    for (group, base) in &place.bases {
        let (value, percent, tax) = match group {
            ExciseGroup::Spirits => (&mut form.R011G3, &mut form.R011G4, &mut form.R011G5),
            ExciseGroup::Wine => (&mut form.R012G3, &mut form.R012G4, &mut form.R012G5),
            ExciseGroup::Beer => (&mut form.R013G3, &mut form.R013G4, &mut form.R013G5),
            ExciseGroup::Lost => (&mut form.R015G3, &mut form.R015G4, &mut form.R015G5),
        };
        *value = Some(Dec2::from(*base));
        *percent = Some(Dec0::round_uah(rate.value()));
        *tax = Some(Place::tax(*base, rate));
    }
    form.R01G5 = Some(Dec0::round_uah(place.total(rate)));
    form
}
