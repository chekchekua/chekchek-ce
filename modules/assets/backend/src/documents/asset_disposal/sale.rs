//! The deal of a sale of non-current assets: the income and the buyer's debt with the advance offset,
//! the VAT liabilities, the events of the supply and the minimum VAT base. The rows of the document
//! are posted before it ([`super::posting`]).

use module_sdk_ledger::core_catalogs::IncomeItem;
use module_sdk_ledger::fx::{DocumentValuation, RowCur, RowUah};
use module_sdk_ledger::kinds::Contract;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, Kind, Ref, TypedRow};
use module_sdk_ledger::vat::math::LinesBase;
use module_sdk_ledger::vat::{
    Kind643, VAT_NOT_OBJECT, VatEvent, VatRates, balance_kind, liability,
};
use module_sdk_ledger::{acc, acc::OTHER_DEBTORS};
use module_sdk_ledger::{
    settlements,
    settlements::{Balance, Deal, SettlementAccounts, SettlementMove, Side, with_cur},
};

use super::min_base::{Floor, min_base_applies, post_min_base};
use super::{DISPOSAL, DebtAccount, DisposalHeader, DisposalLine, DisposalOp};
use crate::documents::common::{UahLine, VatLine, line_vats, supply_events_by_rate, valuation_of};

/// Posts the deal of the sale `lines` of `doc`; `floors` holds the minimum VAT base of each row.
pub(super) fn post(
    ctx: &PostingCtx<'_>,
    set: &mut MovementSet,
    doc: &Document,
    header: &DisposalHeader,
    lines: &[DisposalLine],
    floors: Vec<Floor>,
) -> Result<()> {
    let sale = Sale::read(ctx, doc, header, lines)?;

    let accounts = SettlementAccounts::for_org(ctx, &ctx.org(), doc.date)?;
    let debt = sale.debt_account(header, &accounts);
    sale.post_income(set, debt)?;
    let covered_vat = sale.vat_of_advance()?;
    match debt {
        Debt::Customers(_) => sale.post_customer_debt(set, &accounts),
        Debt::OtherDebtors => sale.offset_other_debt(set, &accounts)?,
    }

    sale.post_vat(set, covered_vat)?;
    sale.post_events(set);
    sale.post_min_base(set, floors)
}

/// The account of the buyer's debt.
#[derive(Clone, Copy)]
enum Debt<'s> {
    /// The customer debt account of the core service of settlements (361 or the policy section
    /// `settlement_accounts`), the one the cash module closes with the payment.
    Customers(&'s str),
    /// 377 «Розрахунки з іншими дебіторами» (Наказ 291), outside the register `settlements`.
    OtherDebtors,
}

impl<'s> Debt<'s> {
    fn code(self) -> &'s str {
        match self {
            Debt::Customers(account) => account,
            Debt::OtherDebtors => OTHER_DEBTORS.code(),
        }
    }
}

/// The deal valued in hryvnias.
struct Sale<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    date: Date,
    income_subs: Vec<String>,
    /// An organization that is not a VAT payer charges no VAT (ПКУ ст. 180).
    payer: bool,
    rates: VatRates,
    /// The prices and the VAT of the rows in the currency of the contract.
    rows: Vec<RowCur>,
    /// The same rows in hryvnias.
    uah: Vec<RowUah>,
    deal: Deal,
    balance: Balance,
    valuation: DocumentValuation,
}

impl<'a, 'c> Sale<'a, 'c> {
    fn read(
        ctx: &'a PostingCtx<'c>,
        doc: &Document,
        header: &DisposalHeader,
        lines: &[DisposalLine],
    ) -> Result<Self> {
        let counterparty = doc.header.read_req(DisposalHeader::F.counterparty)?.id();
        let contract = doc.header.read_req(DisposalOp::F.contract)?.id();
        let income_item = match header.income_item {
            Some(item) => Some(item),
            None => IncomeItem::ASSET_SALE.find(ctx)?,
        };

        let payer = ctx.is_vat_payer(&ctx.org(), doc.date)?;
        let rates = VatRates::on(ctx, doc.date)?;
        let rows: Vec<RowCur> = lines
            .iter()
            .zip(line_vats(&rates, lines, payer))
            .map(|(line, vat)| RowCur {
                total: line.net() + vat,
                vat,
                rate: line.vat_rate,
            })
            .collect();
        let total: Amount = rows.iter().map(|r| r.total).sum();

        // The buyer's debt in hryvnias: the part that an advance received covers is at the hryvnias
        // of the advance (681, a non-monetary item), the rest at the NBU rate of the date (НП(С)БО
        // 21 п. 5, 6). The VAT of every row is that of its base in hryvnias.
        let deal = settlements::deal::deal_of(
            ctx,
            counterparty,
            &ctx.catalog_item_of(Contract::CODE, &contract)?,
        )?;
        let balance = settlements::balance(
            ctx,
            Ref::new(counterparty),
            Ref::new(contract),
            Side::Customer,
        )?;
        let valuation = valuation_of(ctx, (&deal, Side::Customer), balance, total)?;
        let uah = valuation.rows(&rates, &rows, payer.then_some(LinesBase::Net))?;

        Ok(Sale {
            ctx,
            date: doc.date,
            income_subs: income_item.iter().map(Ref::to_string).collect(),
            payer,
            rates,
            rows,
            uah,
            deal,
            balance,
            valuation,
        })
    }

    fn parties(&self) -> [Id; 2] {
        [self.deal.counterparty, self.deal.contract]
    }

    fn vat_total(&self) -> Amount {
        self.uah.iter().map(|u| u.vat).sum()
    }

    fn debt_account<'s>(
        &self,
        header: &DisposalHeader,
        accounts: &'s SettlementAccounts,
    ) -> Debt<'s> {
        match header.debt_account {
            // 362 for a nonresident buyer, 361 for a domestic one (also in a currency).
            Some(DebtAccount::Customers) => {
                Debt::Customers(accounts.customer_account(self.deal.foreign_accounts()))
            }
            Some(DebtAccount::OtherDebtors) | None => Debt::OtherDebtors,
        }
    }

    /// The income of the sale. The debt of a contract in a foreign currency carries the currency
    /// amount (362 and 377 keep the currency, Інструкція № 291 вступ до класу 3).
    fn post_income(&self, set: &mut MovementSet, debt: Debt<'_>) -> Result<()> {
        set.entry(with_cur(
            GlEntry::between(
                Account::parse(debt.code(), &self.ctx.chart()?)?,
                acc::OTHER_CURRENT_ASSET_SALES_INCOME.account(),
                self.valuation.total_uah,
            )
            .dr_subs(self.parties())
            .cr_subs(self.income_subs.clone())
            .content("Дохід від продажу необоротних активів"),
            true,
            self.valuation.total,
        ));
        Ok(())
    }

    /// The VAT that an advance received earlier under the contract covers; the rest is at the
    /// hryvnias of the valuation (the rest of a currency at the rate of the date). It follows the
    /// money received, so it is counted by the register only: an overpayment on the credit of 361 is
    /// settled by 361 itself. This is the shared rule of the sales.
    fn vat_of_advance(&self) -> Result<Amount> {
        let first_event =
            settlements::advance_offset_in(self.balance.register_only(), self.valuation.total)?;
        let lines: Vec<(&str, Amount, Amount)> = self
            .rows
            .iter()
            .zip(&self.uah)
            .map(|(r, u)| {
                let code = match r.rate {
                    Some(rate) => rate.code(),
                    // A row without a rate bears no VAT, so there is nothing to cover.
                    None => "",
                };
                (code, u.total, u.vat)
            })
            .collect();
        Ok(liability::covered_by_advance_valued(
            &self.rates,
            &lines,
            &self.valuation,
            first_event.cur(),
        )?
        .into_iter()
        .sum())
    }

    /// The debt on the customer account: the whole of it is a `settlements` movement, and the
    /// advance received (a negative customer balance) is offset against it, Dt 681 Ct 361 (362), up
    /// to min(advance, total).
    fn post_customer_debt(&self, set: &mut MovementSet, accounts: &SettlementAccounts) {
        if let Some(offset) = settlements::offset_advance_valued(
            Side::Customer,
            accounts,
            &self.deal,
            self.valuation.offset,
            ADVANCE_OFFSET,
        ) {
            set.entry(offset);
        }
        set.movement(
            SettlementMove::of(&self.deal, Side::Customer)
                .valued(self.valuation.valued())
                .vat(self.vat_total())
                .movement(),
        );
    }

    /// The debt on 377 stays outside the register. The advance is offset Dt 681 Ct 377, and only
    /// this offset moves `settlements` (it closes the advance and the VAT inside it). The VAT of the
    /// first event of the sale is reported in the attributes (`settles`), as the shipment of the
    /// document says.
    fn offset_other_debt(
        &self,
        set: &mut MovementSet,
        accounts: &SettlementAccounts,
    ) -> Result<()> {
        let offset = self.valuation.offset;
        if offset.is_zero() {
            return Ok(());
        }
        set.entry(with_cur(
            GlEntry::between(
                Account::parse(accounts.advance(Side::Customer), &self.ctx.chart()?)?,
                OTHER_DEBTORS.account(),
                offset.uah(),
            )
            .dr_subs(self.parties())
            .cr_subs(self.parties())
            .content(ADVANCE_OFFSET),
            false,
            offset.cur(),
        ));
        let vat_of_offset = self.balance.register_only().advance_vat_share(offset.uah());
        set.movement(
            SettlementMove::of(&self.deal, Side::Customer)
                .valued(offset)
                .vat(vat_of_offset)
                .settles(self.vat_total())
                .movement(),
        );
        Ok(())
    }

    /// The VAT of the advance offset is closed against the income (Дт 712 Кт 643), the rest is the
    /// liability of the sale (Дт 712 Кт 641).
    fn post_vat(&self, set: &mut MovementSet, covered_vat: Amount) -> Result<()> {
        // The part closed on 643 is «ПДВ авансу».
        let advance_vat = balance_kind::kind_id(self.ctx, Kind643::Advance)?;
        let charge = GlEntry::between(
            acc::OTHER_CURRENT_ASSET_SALES_INCOME.account(),
            acc::TAX_LIABILITIES.account(),
            self.vat_total(),
        )
        .dr_subs(self.income_subs.clone())
        .cr_subs(balance_kind::subs(
            self.deal.counterparty,
            self.deal.contract,
            &advance_vat,
        ))
        .content("Податкові зобов'язання з ПДВ від продажу необоротних активів");

        let tax = liability::vat_tax_id(self.ctx)?;
        for entry in liability::supply(charge, covered_vat, tax.as_deref()) {
            set.entry(entry);
        }
        Ok(())
    }

    /// The VAT events of the shipment by rate. An asset sold as «Не є об'єктом оподаткування» is a
    /// good that lies outside the customs territory (пп. «а» п. 185.1, пп. «а» п. 186.1 ПКУ) and is
    /// not shown in the VAT return: no event for line 5, Д4 or the share of ст. 199 (ЗІР 101.24
    /// № 42881, № 43591). Its compensating liabilities of пп. «а» п. 198.5 stay
    /// ([`super::compensating`]).
    fn post_events(&self, set: &mut MovementSet) {
        if !self.payer {
            return;
        }
        let bases: Vec<UahLine> = self
            .rows
            .iter()
            .zip(&self.uah)
            .map(|(r, u)| UahLine {
                net: u.base,
                rate: r.rate,
            })
            .collect();
        for (rate, gross, vat) in supply_events_by_rate(&self.rates, &bases) {
            if rate == VAT_NOT_OBJECT {
                continue;
            }
            set.movement(
                VatEvent::out("SHIPMENT")
                    .party(self.deal.counterparty, self.deal.contract)
                    .amounts(gross, vat)
                    .rate(&self.rates, &rate)
                    .movement(),
            );
        }
    }

    /// The VAT on the difference up to the minimum base, which compares the base in hryvnias with
    /// the balance value (п. 188.1 ПКУ).
    fn post_min_base(&self, set: &mut MovementSet, mut floors: Vec<Floor>) -> Result<()> {
        if !min_base_applies(self.ctx, &self.ctx.org(), self.date)? {
            return Ok(());
        }
        for (floor, row) in floors.iter_mut().zip(&self.uah) {
            floor.net = row.base;
        }
        // The entries already hold this VAT; only the return of a lease needs its total.
        let _vat: Amount = post_min_base(
            self.ctx,
            &self.rates,
            set,
            (self.parties(), DISPOSAL),
            floors,
        )?;
        Ok(())
    }
}

const ADVANCE_OFFSET: &str = "Залік авансу, одержаного від покупця";
