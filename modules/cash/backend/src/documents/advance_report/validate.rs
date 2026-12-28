//! The checks of «Авансовий звіт»: the expenses or the per diem, the trip dates, the rates and
//! the norm of a trip abroad, the accounts of the rows (no money accounts, 372 or off-balance
//! ones; a supplier and a contract for the supplier settlement accounts; the item, the warehouse
//! and the quantity for the stock accounts).

use module_sdk_ledger::analytics::DraftAddress;
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::FxRate;
use module_sdk_ledger::prelude::*;

use module_sdk_ledger::acc;
use module_sdk_ledger::typed::{DocDraft, DocInvariants, TypedRow};

use super::model::{AdvanceReportHeader, AdvanceReportKind, ExpenseLine};
use super::per_diem::{Abroad, AbroadNorm, NORM_CURRENCY, PER_DIEM_ABROAD_NORM, per_diem};
use super::{TABLE, is_supplier_settlement, row_msg, row_path};

/// The invariants of the report on its structure, reporting every error at once (the pipeline runs
/// them on posting with the generic checks). The fields are read from the stored body the way
/// posting reads them: a malformed trip date, rate or amount stops the checks (`read(…)?`), and a
/// malformed account of a row counts as no account. The per diem comes from its calculation
/// ([`per_diem`]).
impl DocInvariants for AdvanceReportKind {
    type Reading = DocDraft<AdvanceReportKind>;

    fn check_reads(
        draft: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        // A malformed value read with `?` stops the checks with its error alone: the messages found
        // before it are dropped, as they were.
        let mut own = Vec::new();
        check(ctx, &draft.doc, &mut own)?;
        errors.extend(own);
        Ok(())
    }
}

/// The checks of the report ([`AdvanceReportKind`]'s invariants).
fn check(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let chart = ctx.chart()?;
    let rows = doc.rows(TABLE);
    let per_diem = per_diem(ctx, doc)?;
    super::currency::check(ctx, doc, &per_diem, errors)?;
    if rows.is_empty() && per_diem.amount.is_zero() {
        errors.push(FieldError::new(
            TABLE,
            "Додайте хоча б одну витрату або добові",
        ));
    }

    check_trip(doc, errors)?;
    if let Some(abroad) = &per_diem.abroad {
        check_abroad(abroad, errors);
    }

    // В7: the extended term of a trip paid with a card (пп. 170.9.3 «б» ПКУ в ред. до 01.04.2023)
    let mut paid_by_card = false;
    for row in rows {
        paid_by_card |= row.read(ExpenseLine::F.by_card)? == Some(true);
    }
    super::card_terms::check(ctx, doc, paid_by_card, errors)?;

    for (index, row) in rows.iter().enumerate() {
        let row = ExpenseRow { index, row, errors };
        row.check(&chart)?;
    }
    Ok(())
}

/// The dates of the trip, the days and the rate of the per diem.
fn check_trip(doc: &Document, errors: &mut Vec<FieldError>) -> Result<()> {
    let h = AdvanceReportHeader::F;
    if let (Some(from), Some(to)) = (doc.header.read(h.trip_from)?, doc.header.read(h.trip_to)?)
        && to < from
    {
        errors.push(FieldError::new(
            h.trip_to.name(),
            "Дата завершення відрядження раніша за дату початку",
        ));
    }
    let days = doc.header.read(h.per_diem_days)?;
    if days.is_some_and(|d| d.get() < 0) {
        errors.push(FieldError::new(
            h.per_diem_days.name(),
            "Кількість днів не може бути від'ємною",
        ));
    }
    let rate = doc.header.read(h.per_diem_rate)?;
    if rate.is_some_and(|r| r.is_negative()) {
        errors.push(FieldError::new(
            h.per_diem_rate.name(),
            "Добові не можуть бути від'ємними",
        ));
    }
    Ok(())
}

/// A day whose per diem abroad is valued: the rate date of the books or a day of the trip.
struct ValuedDay {
    date: Date,
    /// The НБУ rate of the currency of the per diem.
    fx_rate: Option<FxRate>,
    eur_rate: Option<FxRate>,
    norm: AbroadNorm,
}

impl ValuedDay {
    /// Whether the norm cannot be valued: it is in euro (from 01.01.2017) and the euro has no rate
    /// on the day. The hryvnia norm before needs none.
    fn lacks_euro_rate(&self) -> bool {
        self.norm.eur().is_some() && self.eur_rate.is_none()
    }

    fn lacks_norm(&self) -> bool {
        match self.norm {
            AbroadNorm::Eur(eur) => eur.is_zero(),
            AbroadNorm::Uah(uah) => uah.is_zero(),
        }
    }
}

/// The rate, the НБУ rates and the norm of a trip abroad.
fn check_abroad(abroad: &Abroad, errors: &mut Vec<FieldError>) {
    let h = AdvanceReportHeader::F;
    if abroad.rate_cur.is_negative() {
        errors.push(FieldError::new(
            h.per_diem_rate_cur.name(),
            "Добові не можуть бути від'ємними",
        ));
    }
    if !abroad.rate_cur.is_positive() {
        return;
    }

    // First the rate date of the per diem in the books, then the days of the trip: the norm of
    // every day is at the rates of that day (пп. 170.9.1 ПКУ).
    let mut days = vec![ValuedDay {
        date: abroad.rate_date,
        fx_rate: abroad.fx_rate,
        eur_rate: abroad.eur_rate,
        norm: abroad.norm,
    }];
    days.extend(abroad.days.iter().map(|d| ValuedDay {
        date: d.date,
        fx_rate: d.fx_rate,
        eur_rate: d.eur_rate,
        norm: d.norm,
    }));

    let without_rate = [
        (abroad.currency, days.iter().find(|d| d.fx_rate.is_none())),
        (NORM_CURRENCY, days.iter().find(|d| d.lacks_euro_rate())),
    ];
    for (currency, day) in without_rate {
        if let Some(day) = day {
            errors.push(FieldError::new(
                h.per_diem_rate_date.name(),
                format!(
                    "Курс НБУ {currency} на {} не встановлено; задайте курс у розділі «Курси валют» — без нього не визначити добові та їх норму",
                    kernel::format_date_ua(day.date)
                ),
            ));
        }
    }
    if let Some(day) = days.iter().find(|d| d.lacks_norm()) {
        errors.push(FieldError::new(
            h.per_diem_rate_date.name(),
            format!(
                "Норма законодавства «{PER_DIEM_ABROAD_NORM}» (добові за кордоном) на {} не задано",
                kernel::format_date_ua(day.date)
            ),
        ));
    }
}

/// The checks of one row of the expenses; the errors go to `errors` under the path of the row.
struct ExpenseRow<'a> {
    index: usize,
    row: &'a Row,
    errors: &'a mut Vec<FieldError>,
}

impl ExpenseRow<'_> {
    fn error(&mut self, field: &str, text: &str) {
        self.errors.push(FieldError::new(
            row_path(self.index, field),
            row_msg(self.index, text),
        ));
    }

    fn check(mut self, chart: &Chart) -> Result<()> {
        self.check_amounts()?;
        // A blank account is reported by the check of the field itself.
        let Some(account) = self.row.address_account(ExpenseLine::F.expense) else {
            return Ok(());
        };
        let account = account.to_string();
        let Some(card) = chart.get(&account) else {
            return Ok(());
        };
        self.check_account(chart, &account, card.off_balance);
        if card.quantitative {
            self.check_stock(&account)?;
        }
        Ok(())
    }

    fn check_amounts(&mut self) -> Result<()> {
        let l = ExpenseLine::F;
        let amount = self.row.read(l.amount)?;
        let vat = self.row.read(l.vat_amount)?;
        let entered = amount.filter(|a| a.is_positive());
        if entered.is_none() {
            self.error(l.amount.name(), "сума має бути більшою за нуль");
        }
        let Some(vat) = vat else {
            return Ok(());
        };
        if vat.is_negative() || entered.is_some_and(|amount| vat >= amount) {
            self.error(
                l.vat_amount.name(),
                "ПДВ має бути невід'ємним і меншим за суму з ПДВ",
            );
        }
        if vat.is_positive() && self.row.blank_at(l.counterparty) {
            self.error(
                l.counterparty.name(),
                "для податкового кредиту вкажіть постачальника",
            );
        }
        Ok(())
    }

    /// The account chosen in the address: not a money account, 372, 00 or an off-balance one; a
    /// payment to a supplier names the supplier and the contract.
    fn check_account(&mut self, chart: &Chart, account: &str, off_balance: bool) {
        let l = ExpenseLine::F;
        if chart.is_under(account, acc::CASH.code())
            || chart.is_under(account, acc::BANK_ACCOUNTS.code())
            || acc::ACCOUNTABLE_PERSONS.is(account)
            || off_balance
            || account == acc::OPENING_BALANCES.code()
        {
            self.error(
                &format!(
                    "{}.{}",
                    l.expense.name(),
                    module_sdk_ledger::meta::ADDRESS_ACCOUNT
                ),
                &format!("рахунок {account} не може бути рахунком витрат авансового звіту"),
            );
        }
        if is_supplier_settlement(account)
            && (self.row.blank_at(l.counterparty) || self.row.blank_at(l.contract))
        {
            self.error(
                l.contract.name(),
                &format!(
                    "для рахунку {account} (оплата постачальнику) вкажіть постачальника і договір"
                ),
            );
        }
    }

    /// The item, the warehouse and the quantity of a stock account.
    fn check_stock(&mut self, account: &str) -> Result<()> {
        let l = ExpenseLine::F;
        if self.row.blank_at(l.item) || self.row.blank_at(l.warehouse) {
            self.error(
                l.item.name(),
                &format!("для рахунку {account} вкажіть номенклатуру і склад"),
            );
        }
        if !self.row.read(l.qty)?.is_some_and(|q| q.is_positive()) {
            self.error(l.qty.name(), "кількість має бути більшою за нуль");
        }
        Ok(())
    }
}
