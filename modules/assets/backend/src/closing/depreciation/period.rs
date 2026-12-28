//! The depreciation of all assets in use for a month, as the closing step accrues it and the
//! preview (`assets.depreciation.preview`) shows it: the amounts by the plans of the cards
//! ([`crate::domain::accrual::monthly_amounts`]), the diagnostics of the month (an invalid card, no
//! output for the production method, capital investments not commissioned yet) and the movements of
//! the step. The rules of the registry (`crate::rules::ledger_state`) cover the balances entered
//! without the module's documents and the costs of an improvement left on 15; the step asks for
//! them.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::year_frame::category;

use super::STEP_CODE;
use super::accrual::{depreciation_address, push_accrual, push_breach};
use super::warnings;
use crate::domain::accelerated::Breach;
use crate::domain::accrual::{Balances, monthly_amounts, opening_gap_of, tax_opening_gap_of};
use crate::domain::estimates::PlanBases;
use crate::domain::method::{Method, YearBasis};
use crate::model::accounts::DEPRECIATION_ROOT;
use crate::model::catalogs::fixed_asset::{residual_problem, tax_term_problem};
use crate::model::policy::AssetsPolicy;
use crate::model::{AssetCard, CATALOG, groups};
use crate::queries::acceleration::{BreachAt, breach_of};
use crate::queries::book::AssetBook;
use crate::queries::pending::Pending;
use crate::queries::plan_bases::plan_bases;
use crate::queries::state;
use crate::queries::surplus_income::{SurplusIncome, surplus_income};
use crate::registers::TaxRecord;

/// Depreciation of one asset for one month.
#[derive(Debug, Clone, PartialEq)]
pub struct Accrual {
    pub card: AssetCard,
    pub commissioned_on: Date,
    /// Months of depreciation including this one.
    pub months: u32,
    /// Cumulative output through the end of the month (production method).
    pub cumulative_output: Qty,
    /// Balances before this month's depreciation.
    pub before: Balances,
    pub accounting: Amount,
    pub tax: Amount,
    /// The breach of the conditions of п. 43-1 підрозд. 4 розд. XX ПКУ by the card in this month.
    pub breach: Option<Breach>,
}

/// Text of a depreciation entry.
pub fn accrual_content(card: &AssetCard, period: Period) -> String {
    let what = if card.is_intangible() {
        "Амортизація НМА"
    } else {
        "Амортизація"
    };
    format!("{what} {} за {}", card.title(), period.label_ua())
}

/// Result of the depreciation calculation for a period.
#[derive(Debug, Clone, Default)]
pub struct PeriodAccruals {
    pub rows: Vec<Accrual>,
    /// The income of the surpluses of inventory counts.
    pub income: Vec<SurplusIncome>,
    pub diagnostics: Vec<Diagnostic>,
}

impl PeriodAccruals {
    pub fn total_accounting(&self) -> Amount {
        self.rows.iter().map(|r| r.accounting).sum()
    }
    pub fn total_tax(&self) -> Amount {
        self.rows.iter().map(|r| r.tax).sum()
    }

    /// Movements of the closing step.
    pub fn movements(&self, ctx: &ReadCtx<'_>, period: Period) -> Result<MovementSet> {
        let mut set = MovementSet::new();
        let chart = ctx.chart()?;
        for r in &self.rows {
            let address = depreciation_address(ctx, &r.card, period)?;
            push_accrual(
                &mut set,
                &chart,
                &r.card,
                &address,
                r.accounting,
                r.tax,
                &accrual_content(&r.card, period),
            );
            if let Some(breach) = &r.breach {
                push_breach(&mut set, &r.card, breach);
            }
        }
        for i in &self.income {
            set.entry(
                GlEntry::between(
                    acc::DEFERRED_INCOME.account(),
                    acc::DONATED_ASSETS_INCOME.account(),
                    i.amount,
                )
                .content(format!(
                    "Дохід від лишка необоротних активів за {}: {}",
                    period.label_ua(),
                    i.card.title()
                )),
            );
        }
        Ok(set)
    }
}

/// Computes the depreciation of all assets in use for a period, as of the end of the period.
/// Amounts already written by a previous run of the closing step for the same period do not count
/// as accumulated, because the step replaces them.
pub fn compute_period(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<PeriodAccruals> {
    let at = MomentBound::end_of_day(period.last_day());
    let month = Month {
        ctx,
        org,
        period,
        at,
        own: step_amounts(ctx, org, period)?,
        basis: AssetsPolicy::for_org(ctx, org, period.last_day())?.year_basis,
    };

    let mut out = PeriodAccruals::default();
    for asset in state::assets_in_use(ctx, org, at)? {
        month.accrue(asset, &mut out)?;
    }
    out.rows.sort_by_cached_key(|r| {
        (
            r.card.inventory_number.clone(),
            module_sdk_ledger::catalog::uk_sort_key(&r.card.name),
            r.card.id,
        )
    });

    let accrued = out.rows.iter().map(|r| (r.card.id, r.accounting)).collect();
    out.income = surplus_income(ctx, org, period, &accrued)?;

    if is_balance_date(ctx, org, period)? {
        out.diagnostics
            .extend(not_valued(ctx, org, period.last_day())?);
    }
    // Capital investments waiting for the commissioning: a reminder, not a rule.
    out.diagnostics
        .extend(crate::rules::ledger_state::not_commissioned(ctx, org, at)?);
    Ok(out)
}

/// The month being depreciated.
struct Month<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    org: &'a Id,
    period: Period,
    at: MomentBound,
    /// What a previous run of the step wrote for the month ([`step_amounts`]).
    own: BTreeMap<Ref<FixedAsset>, (Amount, Amount)>,
    basis: YearBasis,
}

impl Month<'_, '_> {
    /// Adds the depreciation of `asset`, or the reason why there is none, to `out`.
    fn accrue(&self, asset: Ref<FixedAsset>, out: &mut PeriodAccruals) -> Result<()> {
        let item = self.ctx.catalog_item_of(CATALOG, &asset.id())?;
        let card = match AssetCard::parse(&item) {
            Ok(card) => card,
            Err(e) => {
                out.diagnostics.push(warnings::invalid_card(&item, &e));
                return Ok(());
            }
        };
        if card.fully_one_off() {
            return Ok(());
        }
        // Natural resources (114) are not depreciated (НП(С)БО 7 п. 22). This is kept for a new
        // database on purpose: opening balances or a manual entry give the same state, so the
        // closing warns about accumulated depreciation on 114.
        if groups::not_depreciated(card.account.code()) {
            let accumulated = self
                .without_own(&card, state::balances(self.ctx, self.org, &card, self.at)?)
                .accumulated;
            if accumulated > Amount::ZERO {
                out.diagnostics
                    .push(warnings::not_depreciable(&card, accumulated));
            }
            return Ok(());
        }

        let Some((accrual, bases)) = self.accrual(card)? else {
            return Ok(());
        };
        if let Some(refusal) = self.refusal(&accrual, &bases)? {
            out.diagnostics.push(refusal);
            return Ok(());
        }
        // A paused month has only its breach here.
        if !bases.paused {
            self.warn(&accrual, &bases, &mut out.diagnostics)?;
        }
        if let Some(breach) = &accrual.breach {
            out.diagnostics.push(warnings::acceleration_ended(
                &accrual.card,
                self.period,
                breach,
            ));
        }
        if !(accrual.accounting.is_zero() && accrual.tax.is_zero() && accrual.breach.is_none()) {
            out.rows.push(accrual);
        }
        Ok(())
    }

    /// `before` without what the step has already written for the month.
    fn without_own(&self, card: &AssetCard, mut before: Balances) -> Balances {
        if let Some((accounting, tax)) = self.own.get(&card.id) {
            before.accumulated -= *accounting;
            before.tax_accumulated -= *tax;
        }
        before
    }

    /// The amounts of the month by the plans of the card, with the base points they start from.
    /// `None` for a month that is not one of depreciation.
    fn accrual(&self, card: AssetCard) -> Result<Option<(Accrual, PlanBases)>> {
        let (ctx, org, period, at) = (self.ctx, self.org, self.period, self.at);
        let book = AssetBook::of(ctx, org, &card)?;
        let Some(commissioned_on) = book.usage(at)?.commissioned_on else {
            return Ok(None);
        };
        let before = self.without_own(&card, book.balances(at));
        let cumulative_output = book.output(at)?;
        let bases = plan_bases(
            ctx,
            &book,
            &card,
            commissioned_on,
            period,
            at,
            &Pending::NONE,
        )?;
        // Put to a reconstruction or a conservation before the month: no depreciation and no
        // warnings of it (НП(С)БО 7 п. 29 абз. 4). A breach of п. 43-1 is still of this month: the
        // adjustment belongs to the period of the fact, with no exception for a pause.
        let broken = card.acceleration_broken_in() == Some(period);
        if bases.paused && !broken {
            return Ok(None);
        }

        let (months, accounting, tax) = monthly_amounts(
            &card,
            commissioned_on,
            period,
            &before,
            cumulative_output,
            self.basis,
            &bases,
        );
        // The month of the commissioning has zero months of use: only the production method
        // depreciates it, by the output after the commissioning (НП(С)БО 7 п. 29 абз. 3).
        if months == 0 && !bases.paused && accounting.is_zero() && tax.is_zero() {
            return Ok(None);
        }
        let breach = if broken {
            let leaving = BreachAt {
                book: &book,
                card: &card,
                commissioned_on,
                period,
                at,
            };
            breach_of(ctx, leaving, (period, before.tax_accumulated + tax))?
        } else {
            None
        };
        let accrual = Accrual {
            card,
            commissioned_on,
            months,
            cumulative_output,
            before,
            accounting,
            tax,
            breach,
        };
        Ok(Some((accrual, bases)))
    }

    /// Why the month must not be closed for the asset: its tax estimates are not the lawful ones,
    /// so tax depreciation by them would be wrong until the card is corrected.
    ///
    /// The current card is checked, not the revision of the month: saving the card corrects its
    /// tax estimates from the first month not depreciated yet and keeps the old ones in its
    /// history for the months closed before. Those months reclose by the old ones (a backdated
    /// correction, the dry run of `integrity.start`) and must not be rejected again.
    fn refusal(&self, a: &Accrual, bases: &PlanBases) -> Result<Option<Diagnostic>> {
        if bases.tax_follows_accounting {
            return Ok(None);
        }
        // The card and the commissioning reject a tax useful life that is not the lawful one of
        // пп. 138.3.3 (below the minimum of its group, or other than the accounting one when that
        // one is not shorter). One can still be left by a value of the minimum entered backdated
        // after the commissioning, or by a card stored before this rule (the same state can arise
        // in a new database).
        let depreciates = a.before.tax_book_value() > a.card.for_period(self.period).tax_residual;
        if depreciates
            && let Some(problem) = tax_term_problem(self.ctx, &a.card, a.commissioned_on)?
        {
            return Ok(Some(warnings::tax_term(a, self.period, &problem)));
        }
        // The tax residual value is the accounting one (ПКУ пп. 138.3.1), but a card stored before
        // this rule may keep another.
        Ok(residual_problem(&a.card)
            .map(|problem| warnings::tax_residual(&a.card, self.period, &problem)))
    }

    /// The warnings of a month that is depreciated.
    fn warn(
        &self,
        a: &Accrual,
        bases: &PlanBases,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<()> {
        let (card, period) = (&a.card, self.period);
        // The first month after the opening balances: what their accumulated depreciation differs
        // from the accounting plan by is a historical fact, not caught up.
        if let Some(o) = bases.opening
            && a.months == o.months + 1
        {
            let gap = opening_gap_of(
                card,
                a.commissioned_on,
                period,
                &a.before,
                self.basis,
                bases,
            );
            if !gap.is_zero() {
                let planned = o.accumulated + o.corrections + gap;
                diagnostics.push(warnings::opening_gap(
                    card,
                    period,
                    (o.accumulated, planned),
                    gap,
                ));
            }
        }
        // In the first month after the opening balances, the difference between their accumulated
        // tax depreciation and the tax plan stays in the tax carrying amount.
        if let Some((covered, entered)) = bases.tax_opening
            && a.months == covered + 1
        {
            let gap = tax_opening_gap_of(
                card,
                a.commissioned_on,
                period,
                &a.before,
                self.basis,
                bases,
            );
            if !gap.is_zero() {
                diagnostics.push(warnings::tax_opening_gap(card, period, entered, gap));
            }
        }

        for remark in bases.remarks.into_iter().flatten() {
            diagnostics.push(warnings::value_changed(card, period, remark));
        }
        let effective = card.for_period(period);
        // A card on 113–117 with a method that НП(С)БО 7 п. 27 does not allow. Saving rejects a new
        // one; this guard stays for a card that reaches the database another way (an import, a
        // direct change). Depreciation continues by its method, with a warning.
        if let Some(problem) = groups::method_problem(card.account.code(), effective.method) {
            diagnostics.push(warnings::method_not_allowed(card, &problem));
        }
        if effective.method == Method::Production
            && a.before.book_value() > effective.residual
            && state::period_output(self.ctx, self.org, card.id, period)?.is_zero()
        {
            diagnostics.push(warnings::no_output(card, period));
        }
        Ok(())
    }
}

/// Whether the assets held for sale are valued at the end of `period`: under НП(С)БО 27 розд. II
/// п. 9 they are at the balance sheet date, which is the end of the year (the date of the annual
/// statements, НП(С)БО 1) and, for an enterprise that compiles the interim statements, the end of a
/// quarter. This gives a reminder, not a rule.
fn is_balance_date(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<bool> {
    Ok(period.next().year() != period.year()
        || (period.month().is_multiple_of(3) && interim_statements(ctx, org, period.last_day())?))
}

/// Whether the organization compiles the interim (quarterly) financial statements: «Проміжна
/// фінансова звітність складається за результатами першого кварталу, першого півріччя, дев’яти
/// місяців» (Закон № 996-XIV ст. 13 ч. 1, ред. Закону № 2164-VIII від 05.10.2017), but a micro
/// enterprise files the annual statements only (Порядок № 419 п. 2 абз. 16) and an individual
/// entrepreneur compiles none (ст. 2 Закону № 996-XIV). The category is that of the year
/// (`module_sdk_ledger::year_frame::category`); if it is unknown, the statements take the small
/// enterprise by default, so the quarter ends remind.
fn interim_statements(ctx: &ReadCtx<'_>, org: &Id, date: chrono::NaiveDate) -> Result<bool> {
    use module_sdk_ledger::core_catalogs::OrgKind;
    use module_sdk_ledger::typed::Kind;
    let item = ctx.catalog_item_of(Organization::CODE, org)?;
    if OrgKind::of(&item)? != OrgKind::Legal {
        return Ok(false);
    }
    // The category of the year comes from its single provider.
    Ok(!category::of_year(ctx, org, Year::of(date))?.micro())
}

/// The assets held for sale at the balance sheet date `date` without «Оцінка утримуваних для
/// продажу» on it (НП(С)БО 27 розд. II п. 9).
fn not_valued(ctx: &ReadCtx<'_>, org: &Id, date: Date) -> Result<Vec<Diagnostic>> {
    let at = MomentBound::end_of_day(date);
    let held = state::assets_held_for_sale(ctx, org, at)?;
    if held.is_empty() {
        return Ok(Vec::new());
    }
    let valued = crate::documents::asset_held_for_sale_valuation::valued_on(ctx, org, date)?;
    let mut out = Vec::new();
    for asset in held {
        if valued.contains(&asset) {
            continue;
        }
        let card = AssetCard::load(ctx, org, asset)?;
        let b = state::balances(ctx, org, &card, at)?;
        out.push(warnings::held_not_valued(&card, b.held_for_sale, date));
    }
    Ok(out)
}

/// Amounts that the closing step `assets.depreciation` has already written within a period, per
/// asset: `(accounting, tax)`. A repeated closing replaces them, so they are left out of the
/// accumulated depreciation that the step starts from.
///
/// Only the step's movements *of this period* are subtracted: excluding the source from the balance
/// altogether (`AccountQuery::exclude_source`) would also drop the depreciation of the previous
/// months, which the same step writes on behalf of their closing documents.
pub fn step_amounts(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
) -> Result<BTreeMap<Ref<FixedAsset>, (Amount, Amount)>> {
    let mut out: BTreeMap<Ref<FixedAsset>, (Amount, Amount)> = BTreeMap::new();
    let entries = ctx.gl_entries(&EntryQuery {
        org: Some(*org),
        from: Some(period.first_day()),
        to: Some(period.last_day()),
        cr: Some(DEPRECIATION_ROOT.to_string()),
        source: Some(STEP_CODE.into()),
        ..Default::default()
    })?;
    for e in &entries {
        // The step writes each of its entries on the card of the asset (the first subconto of the
        // credit), so an entry without one means a damaged database and must not be skipped.
        let sub = e.entry.cr_sub[0].as_deref();
        let asset = match sub.map(Id::parse) {
            Some(Ok(id)) => id,
            _ => {
                return Err(Error::internal(format!(
                    "проводка кроку амортизації Дт {} Кт {} на {} за {} без картки необоротного активу в першій аналітиці кредиту ({})",
                    e.entry.dr,
                    e.entry.cr,
                    e.entry.amount,
                    period.label_ua(),
                    sub.map_or_else(|| "порожньо".to_string(), |s| format!("«{s}»"))
                )));
            }
        };
        out.entry(Ref::new(asset)).or_default().0 += e.entry.amount;
    }
    let moves = ctx.movements(
        &MovementQuery::new(TaxRecord::CODE, *org)
            .after(MomentBound::start_of_day(period.first_day()))
            .through(MomentBound::end_of_day(period.last_day()))
            .source(STEP_CODE),
    )?;
    for m in moves {
        let r = TaxRecord::of(&m)?;
        let a = r.amount;
        out.entry(r.asset).or_default().1 += if m.sign < 0 { -a } else { a };
    }
    Ok(out)
}
