//! «Покупці» and «Постачальники» of the wizard: a row becomes a debt and an advance of the opening
//! document, Дт 361 / Кт 631 and Кт 681 / Дт 371, with the VAT of the advance on 643 / 644.

use chrono::NaiveDate;
use kernel::{Amount, CurAmount, Entered, Id, Percent};
use serde_json::json;

use super::{BalancesStep, RowCurrency, WizardRow, uah_of};
use crate::accounting::catalogs::{ContractData, ContractVatMode};
use crate::accounting::docs::{AccountLine, SettlementLine};
use crate::accounting::settlements::accounts::is_nonresident;
use crate::accounting::settlements::{Side, main_contract};
use crate::accounting::setup::model::{SettlementBalance, VatRegime};
use crate::accounting::setup::{cur_in, labels, remap};
use crate::accounting::vat::{Kind643, VatRate, VatRates, balance_kind};
use crate::catalog::CatalogItemInput;
use crate::ctx::WriteCtx;
use crate::error::{Error, Result};
use crate::fields::{Fields, Row};
use crate::kinds::{Contract, Counterparty};
use crate::notice::{EngineRecordNotice, Notice};
use crate::platform::setup::{SetupDraft, SetupState};
use crate::typed::{Kind, Ref, TypedRow};

/// One of the two tables, with what is the same for each of its rows.
pub(super) struct SettlementTable {
    pub org: Id,
    pub side: Side,
    /// The date of the opening document.
    pub opening: NaiveDate,
    /// Whether the organization is a VAT payer on that date.
    pub vat_payer: bool,
    /// The basic VAT rate on that date (the row «основна» of the list `vat_rates`).
    pub vat_rate: Percent,
}

impl SettlementTable {
    /// The table in the draft (`balances.customers`).
    pub(super) fn code(&self) -> &'static str {
        match self.side {
            Side::Customer => "customers",
            Side::Supplier => "suppliers",
        }
    }

    /// The table as the accountant sees it.
    fn label(&self) -> &'static str {
        match self.side {
            Side::Customer => "Покупці",
            Side::Supplier => "Постачальники",
        }
    }

    /// «Вид» of the contracts of the table.
    fn contract_kind(&self) -> &'static str {
        match self.side {
            Side::Customer => "SALE",
            Side::Supplier => "PURCHASE",
        }
    }
}

/// Who a row settles with and how: what its contract follows from.
#[derive(Clone, Copy)]
struct RowParty {
    counterparty: Ref<Counterparty>,
    currency: Option<RowCurrency>,
    regime: Option<VatRegime>,
}

/// The settlements of a row, before they are split into the debt and the advance.
struct SettlementDebt {
    side: Side,
    counterparty: Id,
    contract: Id,
    currency: Option<RowCurrency>,
    /// The debt in the currency of the row.
    cur_amount: Option<CurAmount>,
    regime: Option<VatRegime>,
    invoice: AdvanceInvoice,
}

/// The tax invoice on an advance that the previous program issued.
struct AdvanceInvoice {
    rate: Option<VatRate>,
    number: Option<String>,
    date: Option<NaiveDate>,
}

impl SettlementDebt {
    /// The row of the opening document for `amount` (a debt, or an advance with a minus).
    fn push(&self, state: &mut SetupState, given: &WizardRow, amount: Amount, vat: Amount) {
        let s = SettlementLine::F;
        let mut row = Row::new();
        row.insert(s.counterparty.name().into(), json!(self.counterparty));
        row.insert(s.contract.name().into(), json!(self.contract));
        row.insert(s.side.name().into(), json!(self.side.code()));
        row.insert(s.amount.name().into(), json!(amount));
        row.insert(s.vat_amount.name().into(), json!(vat));
        // The tax invoice on a buyer's advance of the previous program.
        if amount.is_negative() && self.side == Side::Customer {
            if let Some(rate) = self.invoice.rate {
                row.insert(s.advance_vat_rate.name().into(), json!(rate.code()));
            }
            if let Some(number) = &self.invoice.number {
                row.insert(s.advance_invoice_number.name().into(), json!(number));
            }
            if let Some(date) = self.invoice.date {
                row.insert(s.advance_invoice_date.name().into(), json!(date));
            }
        }
        if let Some(currency) = self.currency {
            row.insert(s.currency.name().into(), json!(currency.id));
            // The draft's `curAmount` is the debt in the currency, never the advance; otherwise one
            // amount would go to both. A currency advance is rejected by the draft
            // (`draft::parse_draft`) and, without its amount, by the document.
            if !amount.is_negative()
                && let Some(cur_amount) = self.cur_amount
            {
                row.insert(s.cur_amount.name().into(), json!(cur_amount));
            }
        }
        let fields: &[(&str, &str)] = if amount.is_negative() {
            &[("amount", "advance"), ("vatAmount", "advanceVat")]
        } else {
            &[("amount", "debt"), ("vatAmount", "debtVat")]
        };
        state.opening.settlements.push(given.opening(row, fields));
    }
}

impl BalancesStep {
    /// A row of the table: its counterparty and contract, then its debt and its advance.
    pub(super) fn settlement_row(
        ctx: &mut WriteCtx<'_>,
        draft: &SetupDraft,
        state: &mut SetupState,
        table: &SettlementTable,
        row: &WizardRow,
    ) -> Result<()> {
        let f = SettlementBalance::F;
        let fields = &row.fields;
        let currency = Self::row_currency(&ctx.read(), fields.read(f.currency)?, &row.path)?;
        let counterparty = Self::counterparty(
            ctx,
            state,
            row.value("counterparty"),
            &row.at("counterparty"),
            currency.is_some(),
            table.side,
        )?;
        let regime = fields.read(f.vat_regime)?;
        let party = RowParty {
            counterparty: Ref::new(counterparty),
            currency,
            regime,
        };
        let contract = Self::contract(ctx, state, table, row, party)?;

        let cur_amount = match currency {
            Some(c) => cur_in(fields, f.cur_amount, c.code)?,
            None => None,
        };
        // A currency debt without a hryvnia amount is converted at the НБУ rate on the opening
        // date, like the money of «Гроші»; otherwise the row would be rejected with «вкажіть суму
        // боргу або авансу» although the debt in the currency is given.
        let debt_amount = match (fields.read(f.debt)?, cur_amount) {
            (Some(debt), _) => debt,
            (None, Some(c)) if !c.amount().is_zero() => {
                let field = row.at(f.debt.name());
                let (uah, note) = uah_of(ctx, c, draft.opening, &field)?;
                state.derive(field, uah, note);
                uah
            }
            (None, _) => Amount::ZERO,
        };
        // saturate: a row without an advance has none
        let advance = fields.read(f.advance)?.unwrap_or(Amount::ZERO);
        let debt = SettlementDebt {
            side: table.side,
            counterparty,
            contract,
            currency,
            cur_amount,
            regime,
            invoice: AdvanceInvoice {
                // The choice «Звільнено від ПДВ» of the row is the rate of its advance: the tax
                // invoices of the shipments that take the advance ask for it.
                rate: fields.read(f.advance_vat_rate)?.or_else(|| {
                    (table.vat_payer && regime == Some(VatRegime::Exempt))
                        .then_some(VatRate::Exempt)
                }),
                number: fields.read(f.advance_invoice_number)?,
                date: fields.read(f.advance_invoice_date)?,
            },
        };

        if !debt_amount.is_zero() {
            let vat = Self::debt_vat(ctx, table, row, &debt, debt_amount)?;
            debt.push(state, row, debt_amount, vat);
        }
        if !advance.is_zero() {
            let vat = Self::advance_vat(ctx, state, table, row, &debt, advance)?;
            debt.push(state, row, -advance, vat);
            if !vat.is_zero() {
                Self::push_advance_vat(ctx, state, row, &debt, vat)?;
            }
        }
        Ok(())
    }

    /// The VAT inside the debt of a row.
    ///
    /// The debt comes from a shipment made before the start of accounting: the first event has
    /// already happened (ПКУ п. 187.1 for sales, п. 198.2 for purchases) and its VAT was charged or
    /// credited in the previous accounting system, so no VAT entry is posted here. The row's
    /// `vatAmount` only describes the VAT inside the debt (the opening document records the first
    /// event from it). An entered VAT amount, 0 included (an exempt supply, ст. 197 ПКУ, or another
    /// rate), is taken as entered; if none is entered, it follows the VAT of the row.
    fn debt_vat(
        ctx: &WriteCtx<'_>,
        table: &SettlementTable,
        row: &WizardRow,
        debt: &SettlementDebt,
        amount: Amount,
    ) -> Result<Amount> {
        let given: Entered<Amount> = row.fields.read(SettlementBalance::F.debt_vat)?.into();
        if !table.vat_payer {
            return Ok(Amount::ZERO);
        }
        if let Entered::Value(given) = given {
            return Ok(given);
        }
        if !VatRegime::taxed(debt.regime) {
            return Ok(Amount::ZERO);
        }
        crate::opening::debt_vat_default(
            &ctx.read(),
            &crate::opening::OpeningDebt {
                org_vat_payer: table.vat_payer,
                counterparty: &debt.counterparty,
                contract: Some(&debt.contract),
                side: debt.side.code(),
                currency: debt.currency.as_ref().map(|c| &c.id),
                amount,
                on: table.opening,
            },
        )
    }

    /// The VAT of the advance of a row.
    fn advance_vat(
        ctx: &mut WriteCtx<'_>,
        state: &mut SetupState,
        table: &SettlementTable,
        row: &WizardRow,
        debt: &SettlementDebt,
        advance: Amount,
    ) -> Result<Amount> {
        // «не введено» is not 0: a typed 0 is kept as typed.
        let given: Entered<Amount> = row.fields.read(SettlementBalance::F.advance_vat)?.into();
        // Exempt or without VAT: no VAT of the advance (the draft refuses one entered).
        if !table.vat_payer || !VatRegime::taxed(debt.regime) {
            return Ok(Amount::ZERO);
        }
        match table.side {
            Side::Customer => {
                Self::customer_advance_vat(ctx, state, table, row, debt, advance, given)
            }
            Side::Supplier => {
                Self::supplier_advance_vat(ctx, state, table, row, debt, advance, given)
            }
        }
    }

    /// The tax liability of an advance received before the start of accounting.
    ///
    /// ПКУ п. 187.1: an advance received is the first event, so the tax liability arises on it: VAT
    /// = advance × 20/120 (п. 193.1), or at the rate of its tax invoice if the row gives one. A rate
    /// without VAT (ст. 195, 197) means there is no VAT inside the advance.
    fn customer_advance_vat(
        ctx: &WriteCtx<'_>,
        state: &mut SetupState,
        table: &SettlementTable,
        row: &WizardRow,
        debt: &SettlementDebt,
        advance: Amount,
        given: Entered<Amount>,
    ) -> Result<Amount> {
        let percent = match debt.invoice.rate {
            Some(rate) if rate.is_taxed() => Some(
                VatRates::on(&ctx.read(), table.opening)?
                    .percent(rate)
                    .ok_or_else(|| {
                        Error::field(
                            row.at("advanceVatRate"),
                            format!(
                                "Ставка «{}» на {} не діє",
                                rate.label(),
                                kernel::format_date_ua(table.opening)
                            ),
                        )
                    })?,
            ),
            Some(_) => None,
            None => Some(table.vat_rate),
        };
        let (expected, fraction) = match percent {
            Some(p) => (vat_of_advance(advance, p), rate_fraction(p)),
            None => (Amount::ZERO, "0".to_string()),
        };

        let vat = match given {
            Entered::Value(v) => v,
            Entered::NotEntered => {
                state.derive(
                    row.at(SettlementBalance::F.advance_vat.name()),
                    expected,
                    format!("{fraction} від авансу (ПКУ п. 187.1, 193.1)"),
                );
                expected
            }
        };
        if vat != expected {
            state.notice(
                Notice::new(
                    EngineRecordNotice::SetupAdvanceReceivedVatDiffers,
                    format!(
                        "{}, рядок {}: ПДВ з авансу {} не дорівнює {} × {} = {} (ПКУ п. 187.1)",
                        table.label(),
                        row.number(),
                        kernel::format_amount_ua(vat),
                        kernel::format_amount_ua(advance),
                        fraction,
                        kernel::format_amount_ua(expected)
                    ),
                )
                .at(row.at("advanceVat")),
            );
        }
        Ok(vat)
    }

    /// The tax credit of an advance paid to a supplier before the start of accounting.
    ///
    /// ПКУ п. 198.6: an advance gives a tax credit only with a tax invoice registered in ЄРПН; its
    /// date is that of the first event, the payment (п. 198.2). The flag «Вхідну ПН зареєстровано»
    /// (`vatRegistered: true`) records that fact: the server computes the amount that follows from
    /// the law, advance × 20/120 (п. 193.1), as it does for the VAT of an advance received and
    /// inside a debt. An explicit `advanceVat` (another rate, a partial invoice) is kept, with a
    /// warning if it differs. Without the flag, an explicit `advanceVat` is taken as entered (API
    /// calls from before the flag existed); with the flag explicitly off there is no tax credit.
    fn supplier_advance_vat(
        ctx: &mut WriteCtx<'_>,
        state: &mut SetupState,
        table: &SettlementTable,
        row: &WizardRow,
        debt: &SettlementDebt,
        advance: Amount,
        given: Entered<Amount>,
    ) -> Result<Amount> {
        let Some(registered) = row
            .fields
            .opt_flag_of("vatRegistered", labels::VAT_REGISTERED)?
        else {
            // Without the flag, only an entered tax credit counts (API calls from before the flag
            // existed).
            return Ok(match given {
                Entered::Value(v) => v,
                Entered::NotEntered => Amount::ZERO,
            });
        };
        if !registered {
            // The contradiction «not registered, but a tax credit» is rejected by the draft
            // validation (`draft.rs`); here only the zero is left.
            return Ok(Amount::ZERO);
        }

        let rate = table.vat_rate;
        let expected = vat_of_advance(advance, rate);
        let vat = match given {
            Entered::Value(v) => v,
            Entered::NotEntered => {
                state.derive(
                    row.at("advanceVat"),
                    expected,
                    format!("{} від авансу (ПКУ п. 198.6, 193.1)", rate_fraction(rate)),
                );
                expected
            }
        };
        if vat != expected {
            state.notice(
                Notice::new(
                    EngineRecordNotice::SetupAdvancePaidVatDiffers,
                    format!(
                        "Постачальники, рядок {}: ПК з авансу {} не дорівнює {} × {} = {} (ПКУ п. 198.6, 193.1)",
                        row.number(),
                        kernel::format_amount_ua(vat),
                        kernel::format_amount_ua(advance),
                        rate_fraction(rate),
                        kernel::format_amount_ua(expected)
                    ),
                )
                .at(row.at("advanceVat")),
            );
        }

        // A non-payer issues no tax invoice (ПКУ п. 201.1), so the card contradicts the flag.
        let supplier = ctx
            .catalog_item_of(Counterparty::CODE, &debt.counterparty)?
            .data;
        if !crate::accounting::vat::counterparty_vat_payer_on(&supplier, table.opening)? {
            state.notice(
                Notice::new(
                    EngineRecordNotice::SetupInvoiceOfNonPayer,
                    format!(
                        "Постачальники, рядок {}: позначено «Вхідну ПН зареєстровано», але в картці контрагента на {} він не платник ПДВ — ПН складає лише платник (ПКУ п. 201.1); перевірте статус у картці",
                        row.number(),
                        kernel::format_date_ua(table.opening)
                    ),
                )
                .at(row.at("vatRegistered")),
            );
        }
        Ok(vat)
    }

    /// The VAT of an advance stays on 643 / 644 until the shipment (Інструкція до Плану рахунків,
    /// наказ МФУ № 291; the scheme of `mod-vat`):
    ///
    /// * received (customer): the tax invoice booked the liability Дт 643 Кт 641, and the shipment
    ///   closes it with Дт 70x Кт 643 → debit balance;
    /// * paid (supplier, ПН registered): the tax credit was taken with Дт 641 Кт 644 (п. 198.2,
    ///   198.6 ПКУ), and the receipt closes it with Дт 644 Кт 631 → credit balance.
    fn push_advance_vat(
        ctx: &mut WriteCtx<'_>,
        state: &mut SetupState,
        row: &WizardRow,
        debt: &SettlementDebt,
        vat: Amount,
    ) -> Result<()> {
        let l = AccountLine::F;
        let (account, balance) = match debt.side {
            Side::Customer => (crate::acc::TAX_LIABILITIES.code(), l.dr.name()),
            Side::Supplier => (crate::acc::TAX_CREDIT.code(), l.cr.name()),
        };
        let mut line = Row::new();
        line.insert(l.account.name().into(), json!(account));
        line.insert(balance.into(), json!(vat));
        line.insert(l.sub1.name().into(), json!(debt.counterparty));
        line.insert(l.sub2.name().into(), json!(debt.contract));
        // Marks the VAT of an advance received as «ПДВ авансу».
        if debt.side == Side::Customer {
            let advance = balance_kind::kind_id(ctx, Kind643::Advance)?;
            line.insert(l.sub3.name().into(), json!(advance));
        }
        state.opening.accounts.push(row.opening(
            line,
            &[
                ("dr", "advanceVat"),
                ("cr", "advanceVat"),
                ("sub1", "counterparty"),
                ("sub2", "contract"),
            ],
        ));
        Ok(())
    }

    /// The contract chosen in the row (`None` if the row leaves it blank).
    fn chosen_contract(
        ctx: &WriteCtx<'_>,
        row: &WizardRow,
        counterparty: Ref<Counterparty>,
    ) -> Result<Option<Id>> {
        let refused = |text: &str| Error::field(row.at("contract"), text);
        let Some(contract) = row
            .fields
            .read(SettlementBalance::F.contract)
            .map_err(|_| refused("Некоректне посилання на договір"))?
        else {
            return Ok(None);
        };

        let card = ctx
            .catalog_item_of(Contract::CODE, &contract.id())
            .map_err(|_| refused("Договір не знайдено"))?;
        if card.data.read(ContractData::F.counterparty)? != Some(counterparty) {
            return Err(refused("Договір укладено з іншим контрагентом"));
        }
        Ok(Some(contract.id()))
    }

    /// The contract of a row of «Покупці» / «Постачальники»: the one chosen in the row, or else the
    /// main contract that the wizard creates once per (counterparty, kind, currency). A hryvnia one
    /// gets the flag «Основний договір»; a foreign-currency one does not, because the main contract
    /// is in hryvnias only.
    ///
    /// The settlements are in the currency of the contract: the register `settlements` keeps the
    /// amount in the currency of its dimension «Договір» without storing the currency itself (Закон
    /// № 996-XIV ст. 9 ч. 3, НП(С)БО 21 п. 5, 7 «а»), so rows of one counterparty in hryvnia and in
    /// USD need two contracts. The key therefore includes the currency; without it the second row
    /// would get the contract of the first one, and the opening document would reject it. A
    /// contract in a foreign currency carries its code in the name («Основний договір з покупцем
    /// (USD)»), so the accountant can tell them apart in a choice list; the hryvnia contract keeps
    /// the plain name.
    fn contract(
        ctx: &mut WriteCtx<'_>,
        state: &mut SetupState,
        table: &SettlementTable,
        row: &WizardRow,
        party: RowParty,
    ) -> Result<Id> {
        if let Some(chosen) = Self::chosen_contract(ctx, row, party.counterparty)? {
            return Ok(chosen);
        }

        let RowParty {
            counterparty,
            currency,
            regime,
        } = party;
        let cp = counterparty.id();
        let (org, side) = (table.org, table.side);
        let kind = table.contract_kind();

        // A row «Без ПДВ» gets a separate contract (`vatMode: NONE`, its payments are not a first
        // event); «з ПДВ» and «звільнено» rows share the contract whose prices follow the rates of
        // the items (VatRegime).
        let without_vat = regime == Some(VatRegime::WithoutVat);
        let mut key = match currency {
            Some(cur) => format!("contract:{cp}:{kind}:{}", cur.id),
            None => format!("contract:{cp}:{kind}"),
        };
        if without_vat {
            key.push_str(":without_vat");
        }
        if let Some(id) = state.refs.get(&key) {
            return Ok(*id);
        }

        let c = ContractData::F;
        let mut data = Row::new();
        data.insert(c.org.name().into(), json!(org));
        data.insert(c.counterparty.name().into(), json!(cp));
        data.insert(c.kind.name().into(), json!(kind));
        // A contract with a nonresident buyer has no default mode «Ціни», and the wizard row names
        // none, so it gets «Експорт», the program's usual treatment of such a debt, flagged for
        // confirmation: the card shows a warning and «Перевірка обліку» lists it
        // (`engine.nonresident_contract_mode_confirmed`) until the accountant decides. An
        // organization that is not a VAT payer has the default mode of the card
        // (`contract_defaults`).
        if side == Side::Customer && table.vat_payer && is_nonresident(&ctx.read(), &cp)? {
            data.insert(
                c.vat_mode.name().into(),
                json!(ContractVatMode::Export.code()),
            );
            data.insert(c.vat_mode_confirmed.name().into(), json!(false));
        }

        let base = main_contract::name_of(side);
        let mut name = match currency {
            Some(cur) => {
                data.insert(c.currency.name().into(), json!(cur.id));
                format!("{base} ({})", cur.code)
            }
            None => {
                // The hryvnia contract is the «Основний договір» of the counterparty, the flag by
                // which documents without a contract find it. A contract that already has the flag
                // is reused if its VAT matches the VAT of the row.
                if let Some(main) = main_contract::find(&ctx.read(), &org, counterparty, side)? {
                    let none =
                        main.data.read(ContractData::F.vat_mode)? == Some(ContractVatMode::None);
                    if none == without_vat {
                        state.refs.insert(key, main.id);
                        return Ok(main.id);
                    }
                } else {
                    data.insert(c.main.name().into(), json!(true));
                }
                base.to_string()
            }
        };
        if without_vat {
            data.insert(
                c.vat_mode.name().into(),
                json!(ContractVatMode::None.code()),
            );
            name.push_str(" (без ПДВ)");
        }

        let item = ctx
            .save_catalog_item(
                Contract::CODE,
                CatalogItemInput {
                    name: Some(name),
                    data: Some(data),
                    ..Default::default()
                },
            )
            .map_err(|e| remap(e, &row.path))?;
        state.refs.insert(key, item.id);
        state.record("catalog", Contract::CODE, item.id, &item.name);
        Ok(item.id)
    }
}

/// The fraction of the VAT inside an amount with VAT, as the accountant reads it: `20/120`.
fn rate_fraction(rate: Percent) -> String {
    let p = rate.value().normalize();
    format!("{p}/{}", p + Percent::HUNDRED.value())
}

/// The VAT inside an advance (an amount with VAT, ПКУ п. 187.1 / 198.6: the first event is the
/// payment), at `rate`, to the kopeck (`advance × 20/120`, п. 193.1).
fn vat_of_advance(advance: Amount, rate: Percent) -> Amount {
    kernel::GrossAmount::from_amount(advance)
        .split_vat(rate, kernel::Rounding::Kopeck)
        .vat()
}
