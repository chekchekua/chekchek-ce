//! The posting of «Введення залишків»: the entries of every balance through the account 00 and the
//! movements of the registers that keep it.

use kernel::{Amount, CurAmount, Id, Qty, Valued};

use super::{
    AccountLine, CashKind, CashLine, CashLineDraft, OpeningBalance, OpeningSide, SettlementLine,
    SettlementLineDraft, StockLine, StockLineDraft, required, tables,
};
use crate::acc;
use crate::accounting::cash::{BankAccountData, CashMove, HolderKind, HolderRef, MoneyNature};
use crate::accounting::docs::opening_contributor::{AccountRow, account_rows};
use crate::accounting::docs::{OPENING_ACCOUNT, currency_of_code};
use crate::accounting::fx;
use crate::accounting::policy::PolicyReadExt;
use crate::accounting::settlements::accounts::foreign_accounts;
use crate::accounting::settlements::{EntrySide, PositionPart, SettlementRecord};
use crate::accounting::stock::{StockAccounts, StockMove};
use crate::accounting::vat::attrs::VatEventAttrs;
use crate::accounting::vat::payment::opening_first_event;
use crate::accounting::vat::{VatEvent, VatRate, VatRates};
use crate::accounts::Chart;
use crate::document::{Document, MovementSet};
use crate::error::{Error, Result};
use crate::gl::GlEntry;
use crate::kinds::{BankAccount, Contract, Counterparty, Currency};
use crate::platform::integrity::SideCur;
use crate::posting::BoundedReads;
use crate::register_side::{OtherSide, RegisterAccounts, Side, register_movement};
use crate::registers::RegMovement;
use crate::tax_profile::TaxProfileReadExt;
use crate::typed::{Account, Currencies, FieldSet, Kind, Ref, RegisterRecord, TypedRow};

/// The entries and movements of the document. The totals of a draft are read from them too, so a row
/// may lack its required fields here; the posting reads those first (`OpeningBalanceType::post`).
pub(super) fn movements(ctx: &dyn BoundedReads, doc: &Document) -> Result<MovementSet> {
    let mut posting = OpeningPosting::open(ctx, doc)?;
    // «Залишки по рахунках» and the tabs of the modules (`opening_contributor`)
    for row in account_rows(ctx, doc)? {
        posting.account(&row)?;
    }

    let tables = tables(ctx, doc)?;
    // A row with a balance of zero posts nothing.
    for line in tables.stock.iter().filter(|l| !l.is_zero()) {
        posting.stock(line)?;
    }
    for line in tables.settlements.iter().filter(|l| !l.is_zero()) {
        posting.settlement(line)?;
    }
    for line in tables.cash.iter().filter(|l| !l.is_zero()) {
        posting.cash(line)?;
    }
    Ok(posting.set)
}

/// The document being posted, with what is read once for all its rows.
struct OpeningPosting<'a> {
    ctx: &'a dyn BoundedReads,
    doc: &'a Document,
    chart: Chart,
    registers: RegisterAccounts,
    org_vat_payer: bool,
    rates: VatRates,
    /// Read on the first item without an account in its row.
    stock_accounts: Option<StockAccounts>,
    set: MovementSet,
}

/// A row of «Розрахунки з контрагентами» with its required fields.
struct SettlementBalance {
    counterparty: Ref<Counterparty>,
    contract: Option<Ref<Contract>>,
    side: OpeningSide,
    /// Positive for a debt, negative for an advance.
    amount: Amount,
    vat: Amount,
}

impl SettlementBalance {
    fn of(line: &SettlementLineDraft) -> Result<Self> {
        let f = SettlementLine::F;
        Ok(SettlementBalance {
            counterparty: line
                .counterparty
                .ok_or_else(|| required(f.counterparty.name(), f.counterparty.label()))?,
            contract: line.contract,
            // saturate: the total of a draft counts a row without a side as a supplier's
            side: line.side.unwrap_or(OpeningSide::Supplier),
            // saturate: the total of a draft counts a row without an amount as zero
            amount: line.amount.unwrap_or(Amount::ZERO),
            // saturate: a blank VAT of the row means a balance without VAT
            vat: line.vat_amount.unwrap_or(Amount::ZERO),
        })
    }

    fn is_advance(&self) -> bool {
        self.amount.is_negative()
    }

    /// The account of the balance. The sub-account follows the counterparty, not the currency
    /// (Інструкція № 291, рах. 36, 63): a nonresident goes to 362 / 632, a domestic party to 361 /
    /// 631 with the amount in the currency of its contract.
    fn account(&self, foreign_party: bool) -> &'static str {
        match (self.side, self.is_advance(), foreign_party) {
            (OpeningSide::Customer, false, false) => acc::DOMESTIC_CUSTOMERS.code(),
            (OpeningSide::Customer, false, true) => acc::FOREIGN_CUSTOMERS.code(),
            (OpeningSide::Customer, true, _) => acc::ADVANCES_RECEIVED.code(),
            (OpeningSide::Supplier, false, false) => acc::SUPPLIERS.code(),
            (OpeningSide::Supplier, false, true) => acc::FOREIGN_SUPPLIERS.code(),
            (OpeningSide::Supplier, true, _) => acc::ADVANCES_ISSUED.code(),
        }
    }

    /// The side of its account: a debt of a customer and an advance to a supplier are assets.
    fn entry_side(&self) -> EntrySide {
        match (self.side, self.is_advance()) {
            (OpeningSide::Customer, false) | (OpeningSide::Supplier, true) => EntrySide::Debit,
            (OpeningSide::Customer, true) | (OpeningSide::Supplier, false) => EntrySide::Credit,
        }
    }
}

impl<'a> OpeningPosting<'a> {
    fn open(ctx: &'a dyn BoundedReads, doc: &'a Document) -> Result<Self> {
        Ok(OpeningPosting {
            ctx,
            doc,
            chart: ctx.chart()?,
            registers: RegisterAccounts::load(ctx, &doc.org, doc.date)?,
            org_vat_payer: ctx.is_vat_payer(&doc.org, doc.date)?,
            rates: VatRates::on(ctx, doc.date)?,
            stock_accounts: None,
            set: MovementSet::new(),
        })
    }

    /// A row of «Залишки по рахунках» or of the tab of a module.
    fn account(&mut self, row: &AccountRow) -> Result<()> {
        let ctx = self.ctx;
        let line = AccountLine::read_draft_in(&row.row, &Currencies::of(ctx)).strict()?;
        if line.is_zero() {
            return Ok(());
        }
        let account = line.account_code();
        let subs = line.subs();
        // saturate: a row has either the debit or the credit, so the other one is blank
        let dr = line.dr.unwrap_or(Amount::ZERO);
        // saturate: a row has either the debit or the credit, so the other one is blank
        let cr = line.cr.unwrap_or(Amount::ZERO);
        // The currency is checked even if the row has no amount in it.
        let currency = match line.currency {
            Some(c) => Some(currency_of_code(
                &ctx.catalog_item_of(Currency::CODE, &c.id())?.code,
            )?),
            None => None,
        };

        // The row on an account kept in a shared register moves it by its subconto. The money
        // entered at the start is no movement of the period (nature «Вступний залишок», the other
        // side is 00).
        let side = Side {
            account,
            subs: &subs,
            row: Some(&row.row),
            net: dr - cr,
            qty: line.qty,
            cur: SideCur::of(line.cur_amount),
        };
        for movement in register_movement(
            ctx,
            &self.registers,
            side,
            OtherSide::account(OPENING_ACCOUNT),
            self.doc.id,
        )? {
            self.set.movement(movement);
        }

        // An off-balance account (class 0) does not correspond with the balance-sheet account 00:
        // its balance is a single-sided entry (Інструкція № 291, клас 0).
        let corr = if ctx.account(account)?.is_some_and(|a| a.off_balance) {
            ""
        } else {
            OPENING_ACCOUNT
        };
        // The block of the row goes to the side of the account (00 takes nothing); its path names
        // the field of a required type left empty.
        let block = format!(
            "{}[{}].{}",
            row.table,
            row.index,
            AccountLine::F.analytics.name()
        );
        // The balance in the row currency, when the row has both.
        let in_currency = line.cur_amount.filter(|_| currency.is_some());
        // saturate: a blank subconto is an empty value in the entry
        let subs = subs.map(|sub| sub.unwrap_or_default());
        if !dr.is_zero() {
            let mut e = GlEntry::between(Account::stored(account), Account::stored(corr), dr)
                .dr_subs(subs.clone());
            if let Some(analytics) = &line.analytics {
                e = e.dr_analytics(&self.chart, analytics);
            }
            e.hints.dr_block = Some(block.clone());
            if let Some(qty) = line.qty {
                e = e.dr_qty(qty);
            }
            if let Some(cur) = in_currency {
                e = e.dr_cur(cur);
            }
            self.set.entry(e.content("Введення залишків"));
        }
        if !cr.is_zero() {
            let mut e =
                GlEntry::between(Account::stored(corr), Account::stored(account), cr).cr_subs(subs);
            if let Some(analytics) = &line.analytics {
                e = e.cr_analytics(&self.chart, analytics);
            }
            e.hints.cr_block = Some(block);
            if let Some(qty) = line.qty {
                e = e.cr_qty(qty);
            }
            if let Some(cur) = in_currency {
                e = e.cr_cur(cur);
            }
            self.set.entry(e.content("Введення залишків"));
        }
        Ok(())
    }

    /// A row of «Товари»: a batch of this document.
    fn stock(&mut self, line: &StockLineDraft) -> Result<()> {
        let f = StockLine::F;
        let warehouse = line
            .warehouse
            .ok_or_else(|| required(f.warehouse.name(), f.warehouse.label()))?
            .id();
        let item = line
            .item
            .ok_or_else(|| required(f.item.name(), f.item.label()))?
            .id();
        // saturate: the total of a draft counts a row without a quantity as zero
        let qty = line.qty.unwrap_or(Qty::ZERO);
        // saturate: the total of a draft counts a row without an amount as zero
        let amount = line.amount.unwrap_or(Amount::ZERO);
        let account = self.stock_account(line, &item)?;

        self.set.movement(
            StockMove::receipt(warehouse, item)
                .batch(self.doc.id)
                .qty(qty)
                .amount(amount)
                .movement(),
        );
        self.set.entry(
            GlEntry::between(
                Account::stored(&account),
                acc::OPENING_BALANCES.account(),
                amount,
            )
            .dr_subs([item.to_string(), warehouse.to_string()])
            .dr_qty(qty)
            .content("Введення залишків товарів"),
        );
        Ok(())
    }

    /// The account of a stock row. A row without one gets the stock account of the item by the rule
    /// of the core (its kind, its own `stockAccount`; Інструкція № 291: 201, 22, 25, 26, 281…), not
    /// a «typical» 281 that bypasses the rule.
    fn stock_account(&mut self, line: &StockLineDraft, item: &Id) -> Result<String> {
        if let Some(account) = &line.account {
            return Ok(account.code().to_string());
        }
        let rule = match &self.stock_accounts {
            Some(rule) => rule,
            None => {
                let policy = PolicyReadExt::policy(self.ctx, &self.doc.org, self.doc.date)?;
                self.stock_accounts.insert(StockAccounts::new(policy))
            }
        };
        Ok(rule.of(self.ctx, item)?.to_string())
    }

    /// A row of «Розрахунки з контрагентами».
    fn settlement(&mut self, line: &SettlementLineDraft) -> Result<()> {
        let ctx = self.ctx;
        let balance = SettlementBalance::of(line)?;
        let counterparty = balance.counterparty.id();
        let contract = balance.contract.map(|c| c.id());
        let amount = balance.amount;
        // The currency of the settlement is the currency of its contract (the register reads
        // `curAmount` in it, `settlements::register`). A hryvnia row keeps `curAmount` = amount, a
        // currency row the amount typed, never the hryvnias (otherwise 41 000,00 грн would be read
        // as 41 000,00 USD); `validate` rejects a currency row without it (НП(С)БО 21 п. 7 «а», 8).
        let code = line.currency_code(ctx)?;
        let cur = in_currency_of(&code, line.cur_amount, amount)?.abs();

        let sign = if balance.is_advance() { -1 } else { 1 };
        self.set.movement(
            SettlementRecord {
                amount: amount.abs(),
                cur_amount: cur,
                vat_amount: balance.vat.abs(),
                ..SettlementRecord::of(
                    balance.side.side(),
                    Some(balance.counterparty),
                    balance.contract,
                )
            }
            .movement(sign),
        );

        let by_party = balance.account(foreign_accounts(ctx, &counterparty)?);
        // saturate: a row without an account takes the account of its party
        let account = line.account.as_ref().map_or(by_party, Account::code);
        let with_currency =
            fx::is_foreign(&code) && ctx.account(account)?.is_some_and(|a| a.currency);
        let subs = [
            counterparty.to_string(),
            // saturate: a row without a contract has a blank contract subconto
            contract.map(|c| c.to_string()).unwrap_or_default(),
        ];
        let own = Account::stored(account);
        let opening = acc::OPENING_BALANCES.account();
        let mut e = match balance.entry_side() {
            EntrySide::Debit => GlEntry::between(own, opening, amount.abs()).dr_subs(subs),
            EntrySide::Credit => GlEntry::between(opening, own, amount.abs()).cr_subs(subs),
        };
        if with_currency {
            e = match balance.entry_side() {
                EntrySide::Debit => e.dr_cur(cur),
                EntrySide::Credit => e.cr_cur(cur),
            };
        }
        self.set.entry(e.content("Введення залишків розрахунків"));

        if self.had_first_event(&balance)? {
            self.set.movement(opening_vat_event(
                &self.rates,
                &balance,
                line.advance_vat_rate,
            ));
        }
        Ok(())
    }

    /// Whether the balance is recorded as a first event of the previous period.
    ///
    /// A debt always comes from a shipment before the opening date, so the first event took place
    /// whatever the VAT inside it (also an exempt supply, ст. 197 ПКУ), and its later payment is
    /// not a first event (п. 187.1, 198.2 ПКУ). An advance was a first event too, even without VAT
    /// (an exempt supply). Without VAT, contracts whose payments are never a first event (export,
    /// «без ПДВ», a nonresident) need no record. The first-event slice at the start of the books is
    /// a debt and an advance, with or without VAT; see `engine::vat::payment`.
    fn had_first_event(&self, balance: &SettlementBalance) -> Result<bool> {
        if !self.org_vat_payer {
            return Ok(false);
        }
        let part = if balance.amount.is_positive() {
            PositionPart::Debt
        } else {
            PositionPart::Advance
        };
        opening_first_event(
            self.ctx,
            balance.counterparty,
            balance.contract,
            balance.vat,
            part,
            balance.side.side(),
        )
    }

    /// A row of «Грошові кошти». Money entered at the start is not a movement of the period (nature
    /// «Вступний залишок»).
    fn cash(&mut self, line: &CashLineDraft) -> Result<()> {
        let ctx = self.ctx;
        let f = CashLine::F;
        // saturate: a row without a kind of holder is a cash desk (the default of the column)
        let kind = line.kind.map_or(HolderKind::Cash, CashKind::holder);
        let holder = match kind {
            HolderKind::Bank => line
                .bank_account
                .ok_or_else(|| required(f.bank_account.name(), f.bank_account.label()))?
                .id(),
            HolderKind::Cash => line
                .cash_desk
                .ok_or_else(|| required(f.cash_desk.name(), f.cash_desk.label()))?
                .id(),
        };
        let code = fx::currency_code(ctx, line.currency.map(|c| c.id()))?;
        let foreign = fx::is_foreign(&code);
        // saturate: the total of a draft counts a row without an amount as zero
        let amount = line.amount.unwrap_or(Amount::ZERO);
        let cur = in_currency_of(&code, line.cur_amount, amount)?;
        let of_holder = holder_account(ctx, kind, &holder, foreign)?;
        let account = match &line.account {
            Some(a) => a.code().to_string(),
            None => of_holder,
        };

        let valued = Valued::new(cur, amount)
            .ok_or_else(|| Error::internal("вступний залишок у гривнях: дві різні суми"))?;
        self.set.regs.extend(
            CashMove::of_code(
                kind,
                Some(HolderRef::new(holder)),
                &code,
                MoneyNature::Opening,
            )?
            .valued(valued)?
            .movements(),
        );
        let mut e = GlEntry::between(
            Account::stored(&account),
            acc::OPENING_BALANCES.account(),
            amount,
        )
        .dr_subs([holder.to_string()]);
        if foreign && ctx.account(&account)?.is_some_and(|a| a.currency) {
            e = e.dr_cur(cur);
        }
        self.set
            .entry(e.content("Введення залишків грошових коштів"));
        Ok(())
    }
}

/// The amount of a row in the currency `code`: the one typed, or, in hryvnias, the hryvnias.
fn in_currency_of(code: &str, typed: Option<CurAmount>, uah: Amount) -> Result<CurAmount> {
    if !fx::is_foreign(code) {
        return Ok(CurAmount::uah(uah));
    }
    // saturate: the row check names a currency row without its amount in the currency
    let number = typed.map_or(Amount::ZERO, CurAmount::amount);
    Ok(CurAmount::new(number, currency_of_code(code)?))
}

/// The account of a holder follows from its kind (the СЕА account is 315, a deposit 313 / 314,
/// `cash::default_bank_gl`) unless the card names another.
fn holder_account(
    ctx: &dyn BoundedReads,
    kind: HolderKind,
    holder: &Id,
    foreign: bool,
) -> Result<String> {
    let account = match kind {
        HolderKind::Bank => {
            let card = ctx.catalog_item_of(BankAccount::CODE, holder)?.data;
            let f = BankAccountData::F;
            let kind = card.read_code(f.kind)?;
            match card.read(f.account)? {
                Some(account) => account.code().trim().to_string(),
                None => crate::accounting::cash::default_bank_gl(&kind, foreign).to_string(),
            }
        }
        HolderKind::Cash if foreign => acc::CASH_FOREIGN.code().to_string(),
        HolderKind::Cash => acc::CASH_UAH.code().to_string(),
    };
    Ok(account)
}

/// First-event state of an opening settlement balance that includes VAT (ПКУ п. 187.1): the VAT of
/// a debt was charged on the shipment of the previous period, the VAT of an advance on its payment.
/// The event (dated with the opening document, before the first open period) raises the first-event
/// cover of the contract, so a later payment of the debt, or shipment against the advance, does not
/// produce a second tax invoice (`vat_events`: customer → `out`, supplier → `in`; a debt →
/// `shipment`, an advance → `payment`). The rate is the one in the list `vat_rates`, in force on
/// the opening date, whose VAT share of the amount matches `vatAmount`; otherwise the VAT module
/// infers it from the amounts. A debt is recorded even with zero VAT (an exempt supply, a supplier
/// that is not a VAT payer): the shipment happened before the opening date, so the payment of the
/// debt is not a first event. Such an event has no rate code, because the row does not say whether
/// the supply was exempt, at a zero rate or from a seller who is not a VAT payer; the VAT module
/// reads it as a supply without VAT (`VatRates::undeclared_code`). It needs no tax invoice from the
/// program and is in no line of the return (the shipment was before the books), so this reading
/// changes no amount.
///
/// An advance rate that the accountant gave (`advanceVatRate`: the rate of its tax invoice in the
/// previous program, also «Звільнено» or 0 %) goes with the event as given: the lots of the advance
/// use it to tell an unknown rate from an exemption (`crate::vat::advance_lots::AdvanceRate`).
fn opening_vat_event(
    rates: &VatRates,
    balance: &SettlementBalance,
    given: Option<VatRate>,
) -> RegMovement {
    let (gross, vat) = (balance.amount.abs(), balance.vat.abs());
    let rate = match given {
        Some(r) => Some((r, rates.bp(r))),
        None => VatRate::ALL
            .iter()
            .filter(|r| r.is_taxed() && rates.in_force(r.code()))
            .find(|r| {
                rates
                    .in_gross(**r, kernel::GrossAmount::from_amount(gross))
                    .vat()
                    == vat
            })
            .map(|r| (*r, rates.bp(*r))),
    };
    let direction = match balance.side {
        OpeningSide::Supplier => "IN",
        OpeningSide::Customer => "OUT",
    };
    let event = if balance.is_advance() {
        "PAYMENT"
    } else {
        "SHIPMENT"
    };
    let attrs = VatEventAttrs {
        vat_rate: rate.map(|(r, _)| r),
        doc_type: Some(OpeningBalance::CODE.to_string()),
        ..Default::default()
    };
    VatEvent::new(direction, event)
        .party(balance.counterparty.id(), balance.contract.map(|c| c.id()))
        .amounts(gross, vat)
        // saturate: an amount whose VAT matches no rate goes without a rate, 0 basis points
        .rate_bp(rate.map_or(0, |(_, bp)| bp))
        .attrs(attrs)
        .movement()
}
