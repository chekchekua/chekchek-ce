//! Posting of «Вибуття необоротних активів» (see the documentation of the document). For every
//! asset: the compensating VAT liabilities, the depreciation of the month and the rest of a
//! low-value asset, the write-off of the accumulated depreciation and of the residual value
//! (through 286 for a sale), and the tax register. The income, the debt and the VAT of a sale are
//! posted after the rows by [`super::sale`].

use module_sdk_ledger::analytics::Analytics;
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, AnyDocRef, FieldSet, Kind, Ref, RegisterRecord};
use module_sdk_ledger::vat::conditional::Use;
use module_sdk_ledger::vat::{VatRate, VatRates, benefits};

use super::min_base::{Floor, vat_floor};
use super::{
    DISPOSAL, DisposalHeader, DisposalLine, DisposalOp, DisposalTables, VatExemption,
    residual_account_of,
};
use super::{compensating, liquidation_vat, non_business, sale};
use crate::closing::depreciation::accrual::{
    FinalMonth, accrue_final_month, depreciation_address, end_acceleration, push_accrual,
};
use crate::documents::common::{VatLine, end_suspension, row_card, row_error};
use crate::domain::accrual::Balances;
use crate::model::AssetCard;
use crate::model::accounts::HELD_ACCOUNT;
use crate::queries::pending::{Pending, balances_due};
use crate::queries::state::{self, Usage};
use crate::registers::{HeldRecord, InUseRecord, TaxOp, TaxRecord};

/// The posting of the document (`DocumentType::post`).
pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let header = DisposalHeader::read(&doc.header)?;
    let lines = doc.table(DisposalTables::F.assets)?;
    let disposal = Disposal::read(ctx, doc, &header)?;

    let mut set = MovementSet::new();
    let mut floors: Vec<Floor> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        floors.extend(disposal.post_row(&mut set, i, line)?);
    }

    if disposal.sale.is_some() {
        sale::post(ctx, &mut set, doc, &header, &lines, floors)?;
    }
    Ok(set)
}

/// What every row of the document is posted with, read once.
struct Disposal<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    org: Id,
    doc: Id,
    date: Date,
    chart: Chart,
    /// The terms of a sale; `None` for a liquidation.
    sale: Option<SaleTerms>,
    /// The operation as the contents of the entries name it.
    what: &'static str,
    /// Whether the month of the disposal is depreciated.
    accrue: bool,
    payer: bool,
    exemption: VatExemption,
    residual: ResidualAddress,
}

struct SaleTerms {
    /// Whether the contract of an exempt sale takes it out of п. 198.5 ПКУ.
    outside_compensation: bool,
}

/// Where the residual value is written off to.
struct ResidualAddress {
    account: String,
    analytics: Analytics,
    item: Option<Ref<ExpenseItem>>,
}

/// A row of the document with its card.
#[derive(Clone, Copy)]
struct Leaving<'r> {
    index: usize,
    line: &'r DisposalLine,
    card: &'r AssetCard,
}

impl ResidualAddress {
    /// The address of the header. A blank one takes the account of the kind of the operation, and
    /// one without an expense item takes «Списання необоротних активів».
    fn read(ctx: &PostingCtx<'_>, header: &DisposalHeader) -> Result<Self> {
        let account = residual_account_of(header.expense.as_ref(), header.kind.kind());
        let mut analytics = match &header.expense {
            Some(address) => address.analytics.clone(),
            None => Analytics::default(),
        };
        if analytics.get(ExpenseItem::CODE).is_none()
            && let Some(item) = ExpenseItem::ASSET_DISPOSAL.find(ctx)?
        {
            analytics = Analytics::of([(ExpenseItem::CODE, item.id())])?.over(&analytics);
        }

        let item = analytics
            .get(ExpenseItem::CODE)
            .map(Ref::<ExpenseItem>::new);
        Ok(ResidualAddress {
            account,
            analytics,
            item,
        })
    }
}

impl<'a, 'c> Disposal<'a, 'c> {
    fn read(ctx: &'a PostingCtx<'c>, doc: &Document, header: &DisposalHeader) -> Result<Self> {
        let org = ctx.org();
        let residual = ResidualAddress::read(ctx, header)?;
        let payer = ctx.is_vat_payer(&org, doc.date)?;
        // saturate: a document saved before the field existed has no ground, the default of the
        // field
        let exemption = header.vat_exemption.unwrap_or_default();

        // п. 198.5 ПКУ does not apply to an exempt sale under a contract whose benefit the law takes
        // out of it on the date (by the code of the contract; пп. «б» п. 198.5: п. 197.11; підрозд. 2
        // розд. XX: п. 26, пп. 4 і 5 п. 32, …; the list `vat_benefit_exclusions` with its condition
        // of the state contract). An asset has no benefit code in its card, so only the contract
        // names it: the same code that графа 9 of its tax invoice and Д4 read.
        let sale = match &header.kind {
            DisposalOp::Sale { contract } => Some(SaleTerms {
                outside_compensation: match contract {
                    Some(contract) => {
                        benefits::compensation_excluded(ctx, doc.date, Some(*contract), None)?
                            .is_some()
                    }
                    None => false,
                },
            }),
            DisposalOp::Liquidation => None,
        };

        Ok(Disposal {
            ctx,
            org,
            doc: doc.id,
            date: doc.date,
            chart: ctx.chart()?,
            sale,
            what: match header.kind {
                DisposalOp::Sale { .. } => "Продаж",
                DisposalOp::Liquidation => "Ліквідація",
            },
            accrue: header.accrue_depreciation != Some(false),
            payer,
            exemption,
            residual,
        })
    }

    fn rates(&self) -> Result<VatRates> {
        VatRates::on(self.ctx, self.date)
    }

    /// Whether the document liquidates by a decision of a VAT payer, which is a supply (ПКУ
    /// п. 189.9). A shortage found by a count (the residual value on 947) is not one; its liabilities
    /// are those of пп. «г» п. 198.5 ([`non_business`]).
    fn liquidation_liable(&self) -> bool {
        self.sale.is_none()
            && !liquidation_vat::is_shortage(&self.residual.account)
            && liquidation_vat::liable(self.payer, self.exemption)
    }

    /// Posts the row `index`. Returns the minimum VAT base of a sale (п. 188.1 ПКУ).
    fn post_row(
        &self,
        set: &mut MovementSet,
        index: usize,
        line: &DisposalLine,
    ) -> Result<Option<Floor>> {
        let (ctx, org) = (self.ctx, &self.org);
        let card = row_card(ctx, org, index, line.asset)?;
        let usage = state::usage(ctx, org, card.id, ctx.at())?;
        let (mut balances, pending) =
            balances_due(ctx, org, &card, (Period::of(self.date), ctx.at()))?;
        let row = Leaving {
            index,
            line,
            card: &card,
        };

        let floor = if let Some(terms) = &self.sale {
            Some(self.sale_liabilities(set, row, terms)?)
        } else {
            // An asset that is no longer in the books is rejected below with its own text.
            if usage.on_balance() {
                self.non_business_liabilities(set, row)?;
            }
            None
        };

        if usage.held_for_sale.is_some() {
            self.leave_held_for_sale(set, row, &mut balances)?;
        } else {
            self.leave_use(set, row, &usage, (&mut balances, &pending))?;
        }
        // The tax residual value leaves with the asset, also with an asset held for sale: it has
        // stayed in the register since the reclassification. This is row 1.2.2.
        set.movement(
            TaxRecord::written_off(card.id, balances.tax_cost, balances.tax_accumulated).expense(),
        );
        Ok(floor)
    }

    /// п. 198.5 ПКУ: an asset bought with VAT and sold exempt or outside the object gives the
    /// compensating liabilities on the balance value that is also the minimum base of the sale
    /// (п. 188.1, 189.1 ПКУ), returned here.
    fn sale_liabilities(
        &self,
        set: &mut MovementSet,
        row: Leaving<'_>,
        terms: &SaleTerms,
    ) -> Result<Floor> {
        let floor = vat_floor(self.ctx, &self.org, row.card, self.date, self.ctx.at())?;
        if let Some(use_) = compensating::use_of(row.line)
            && !(use_ == Use::Exempt && terms.outside_compensation)
            && self.payer
            && let Some((rate, base)) =
                self.compensation(row, floor, compensating::INPUT_VAT_REQUIRED)?
        {
            compensating::post(
                self.ctx,
                &self.rates()?,
                set,
                (row.card, use_, rate),
                base,
                self.acquisition(row)?,
            )?;
        }

        Ok(Floor {
            asset: row.card.id,
            rate: row.line.vat_rate,
            floor,
            net: row.line.net(),
            title: row.card.title(),
            content: None,
        })
    }

    /// пп. «г» п. 198.5 ПКУ: a shortage or a written-off low-value asset gives the liabilities on
    /// the balance (residual) value at the start of the month (п. 189.1 ПКУ, [`non_business`]).
    fn non_business_liabilities(&self, set: &mut MovementSet, row: Leaving<'_>) -> Result<()> {
        let account = &self.residual.account;
        let Some(ground) = non_business::ground(row.card, self.payer, account, self.exemption)
        else {
            return Ok(());
        };
        let floor = vat_floor(self.ctx, &self.org, row.card, self.date, self.ctx.at())?;
        if !floor.is_positive() {
            return Ok(());
        }
        let Some((rate, base)) = self.compensation(row, floor, non_business::INPUT_VAT_REQUIRED)?
        else {
            return Ok(());
        };

        compensating::post_on(
            self.ctx,
            &self.rates()?,
            set,
            (row.card, non_business::USE, rate),
            (base, self.acquisition(row)?),
            (
                DISPOSAL,
                &format!("пп. «г» п. 198.5 ПКУ: {}", ground.what()),
            ),
            (account, self.residual.item.map(|i| i.to_string())),
        )
    }

    /// The rate and the base of the compensating liabilities of a row whose balance value is
    /// `floor`; `None` when there is nothing to compensate. The choice of the row covers an asset
    /// bought before the registration as a VAT payer (and improved after it with the credit) and
    /// liabilities already charged by an earlier start of the use in untaxed supplies (`fill`
    /// proposes the same). A row without a choice is refused with `input_vat_required`.
    fn compensation(
        &self,
        row: Leaving<'_>,
        floor: Amount,
        input_vat_required: &str,
    ) -> Result<Option<(VatRate, Amount)>> {
        let f = DisposalLine::F;
        let choice = compensating::resolve(
            self.ctx,
            &self.org,
            row.card,
            self.date,
            Some(AnyDocRef(self.doc)),
            (row.line.input_vat, row.line.credit_share),
        )?
        .ok_or_else(|| row_error(row.index, f.input_vat.name(), input_vat_required))?;

        let Some(rate) = choice.input.rate() else {
            return Ok(None);
        };
        let base = choice.base(floor).ok_or_else(|| {
            row_error(
                row.index,
                f.credit_share.name(),
                compensating::SHARE_REQUIRED,
            )
        })?;
        Ok(Some((rate, base)))
    }

    fn acquisition(&self, row: Leaving<'_>) -> Result<compensating::Acquisition> {
        compensating::Acquisition::of(
            self.ctx,
            &self.org,
            row.card.id,
            row.line.acquisition_invoice.as_deref(),
        )
    }

    /// An asset held for sale leaves the balance from 286.
    fn leave_held_for_sale(
        &self,
        set: &mut MovementSet,
        row: Leaving<'_>,
        balances: &mut Balances,
    ) -> Result<()> {
        let card = row.card;
        if card.tax_one_off() {
            // 50/50 in tax accounting: the second half at the removal from the balance.
            let tax_rest = balances.tax_book_value().max_of(Amount::ZERO);
            if !tax_rest.is_zero() {
                set.movement(TaxRecord::accrual(card.id, TaxOp::Accrual, tax_rest).receipt());
            }
            balances.tax_accumulated += tax_rest;
        }

        self.write_off(set, card, HELD_ACCOUNT.account(), balances.held_for_sale)?;
        set.movement(HeldRecord::one(card.id).expense());
        // The book residual value moved to 286 leaves with the asset. Row 1.1.2 of this month is
        // this value, not the balance of 286 written off above (the valuation of 286 gave no
        // differences). The operation marks the disposal from 286 even at zero.
        set.movement(TaxRecord::held(card.id, balances.held_book).expense());
        self.liquidation_vat(set, row, balances.held_for_sale)
    }

    /// An asset in use leaves its account with its accumulated depreciation, for a sale through
    /// 286.
    fn leave_use(
        &self,
        set: &mut MovementSet,
        row: Leaving<'_>,
        usage: &Usage,
        (balances, pending): (&mut Balances, &Pending),
    ) -> Result<()> {
        let card = row.card;
        let (true, Some(commissioned_on)) = (usage.in_use, usage.commissioned_on) else {
            return Err(row_error(
                row.index,
                DisposalLine::F.asset.name(),
                format!(
                    "{} не перебуває в експлуатації і не утримується для продажу (не введений або вже вибув)",
                    card.title()
                ),
            ));
        };
        depreciate_last_month(
            self.ctx,
            set,
            card,
            commissioned_on,
            Period::of(self.date),
            self.accrue,
            (balances, pending),
        )?;

        set.entry(
            GlEntry::between(
                card.class.depreciation_account.account(),
                card.account.clone(),
                balances.accumulated,
            )
            .dr_subs([card.id])
            .cr_subs([card.id])
            .content(format!("Списання зносу: {} {}", self.what, card.title())),
        );
        let book_value = balances.book_value();
        if self.sale.is_some() {
            set.entry(
                GlEntry::between(HELD_ACCOUNT.account(), card.account.clone(), book_value)
                    .dr_subs([card.id])
                    .cr_subs([card.id])
                    .content(format!(
                        "Переведення до утримуваних для продажу {}",
                        card.title()
                    )),
            );
            self.write_off(set, card, HELD_ACCOUNT.account(), book_value)?;
        } else {
            self.write_off(set, card, card.account.clone(), book_value)?;
            self.liquidation_vat(set, row, book_value)?;
        }

        end_suspension(self.ctx, &self.org, card.id, self.ctx.at(), set)?;
        set.movement(InUseRecord::one(card.id).expense());
        Ok(())
    }

    /// The residual value of the asset to the expenses from the account `credit`.
    fn write_off(
        &self,
        set: &mut MovementSet,
        card: &AssetCard,
        credit: Account,
        amount: Amount,
    ) -> Result<()> {
        let residual = Account::parse(&self.residual.account, &self.chart)?;
        set.entry(
            GlEntry::between(residual, credit, amount)
                .dr_analytics(&self.chart, &self.residual.analytics)
                .cr_subs([card.id])
                .content(format!(
                    "Списання залишкової вартості: {} {}",
                    self.what,
                    card.title()
                )),
        );
        Ok(())
    }

    /// The VAT of a liquidation that is a supply (п. 189.9 ПКУ), at the carrying amount written off.
    fn liquidation_vat(
        &self,
        set: &mut MovementSet,
        row: Leaving<'_>,
        carrying: Amount,
    ) -> Result<()> {
        if !self.liquidation_liable() || !liquidation_vat::is_fixed_asset(row.card) {
            return Ok(());
        }
        liquidation_vat::post(
            self.ctx,
            &self.rates()?,
            set,
            (row.card, row.line),
            carrying,
            (&self.residual.account, self.residual.item),
        )
    }
}

/// Depreciation of an asset in use for the month of its disposal: the rest of the cost (the second
/// half of 50/50) for low-value assets, otherwise the month's depreciation when `accrue` is set.
pub(crate) fn depreciate_last_month(
    ctx: &PostingCtx<'_>,
    set: &mut MovementSet,
    card: &AssetCard,
    commissioned_on: Date,
    period: Period,
    accrue: bool,
    (b, pending): (&mut Balances, &Pending),
) -> Result<()> {
    if accrue && !card.fully_one_off() {
        // The month's depreciation of the parts depreciated monthly.
        accrue_final_month(
            ctx,
            (&ctx.org(), ctx.at()),
            set,
            card,
            FinalMonth {
                period,
                commissioned_on,
                note: "місяць вибуття",
            },
            (b, pending),
        )?;
    }
    end_acceleration(
        ctx,
        (&ctx.org(), ctx.at()),
        set,
        card,
        (period, commissioned_on),
        accrue,
        b,
    )?;
    // Accrues the rest of the cost of the one-off parts (the second half of 50/50, ПКУ пп. 138.3.3,
    // П(С)БО 7 п. 27).
    let rest = if card.accounting_one_off() {
        b.book_value().max_of(Amount::ZERO)
    } else {
        Amount::ZERO
    };
    let tax_rest = if card.tax_one_off() {
        b.tax_book_value().max_of(Amount::ZERO)
    } else {
        Amount::ZERO
    };
    if !(rest.is_zero() && tax_rest.is_zero()) {
        push_accrual(
            set,
            &ctx.chart()?,
            card,
            &depreciation_address(ctx, card, period)?,
            rest,
            tax_rest,
            &format!("Амортизація {} (решта вартості при вибутті)", card.title()),
        );
        b.accumulated += rest;
        b.tax_accumulated += tax_rest;
    }
    Ok(())
}
