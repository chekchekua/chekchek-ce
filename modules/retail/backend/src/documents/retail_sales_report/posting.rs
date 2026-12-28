//! Posting of a Z-report (the table of entries is in the document type's documentation): revenue by
//! forms of payment, the VAT of «Неплатник», the goods written off at the accounting sale value (or
//! by a costing request for a store at cost), the returns of the same and of earlier days, `cash`,
//! `retail.stock`, `retail.sales`, `vat_events`. A shift that crosses midnight and is split by the
//! days of its checks (the table «Розбивка за днями чеків») books each day's checks on that day
//! (ПКУ п. 187.1 «б»): at the document's moment on its date, and with the same sequence on the
//! earlier day.
//!
//! - [`accounts`]: the accounts and parties that the entries name;
//! - [`lines`]: what one line of the report books;
//! - [`costs`]: the goods of a store kept at cost;
//! - [`money`]: the cash and card money of each day;
//! - [`shares`]: the money of each line by the forms of payment;
//! - [`untaxed`]: the compensating liabilities of a store at sale prices (п. 198.5 ПКУ);
//! - [`vat`]: the first events of VAT.

mod accounts;
mod costs;
mod lines;
mod money;
mod shares;
mod untaxed;
mod vat;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::FieldSet;

use self::accounts::Accounts;
pub(super) use self::accounts::contract_of;
use self::costs::GoodsAtCost;
use self::shares::money_of_lines;
use super::lines::compute;
use super::meta::ZReportHeader;
use crate::documents::common::store_of;
use crate::model::catalogs::Store;
use crate::model::policy::RetailPolicy;

/// A Z-report being posted: the document with what every step of the posting needs of it.
struct Posting<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    store: Store,
    policy: RetailPolicy,
    /// Whether the organization pays VAT on the date of the report.
    vat_payer: bool,
    /// Whether the report was saved by the current rules (`checkedByStoreCard`). Without the mark, it
    /// keeps the entries of the release that booked it.
    current: bool,
    accounts: Accounts,
    /// «Z-звіт № … ПРРО …», the end of the content of every entry.
    title: String,
}

/// The movements of a Z-report.
pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let posting = Posting::read(ctx, doc)?;
    let lines = compute(ctx, doc, Some(&posting.store), posting.vat_payer)?;
    let money = money_of_lines(doc, &lines)?;

    let mut set = MovementSet::new();
    let mut at_cost = GoodsAtCost::default();
    for (line, money) in lines.iter().zip(&money) {
        let booked = posting.line(line, money, &mut at_cost)?;
        set.extend(posting.on_day(booked, line.day));
    }

    if !posting.store.at_sale_prices {
        posting.goods_at_cost(at_cost, &mut set)?;
    }
    posting.money(&lines, &mut set)?;
    if posting.vat_payer {
        posting.vat_events(&lines, &mut set)?;
        if posting.store.at_sale_prices && posting.current {
            posting.untaxed_sales(&lines, &mut set)?;
        }
    }
    Ok(set)
}

impl<'a, 'c> Posting<'a, 'c> {
    fn read(ctx: &'a PostingCtx<'c>, doc: &'a Document) -> Result<Self> {
        let header = ZReportHeader::read(&doc.header)?;
        let store = store_of(ctx, doc, header.store.store)?;
        let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
        let vat_payer = ctx.is_vat_payer(&doc.org, doc.date)?;
        let accounts = Accounts::read(ctx, doc, &header, &store)?;

        Ok(Posting {
            ctx,
            doc,
            store,
            policy,
            vat_payer,
            current: header.checked_by_store_card,
            accounts,
            title: format!(
                "Z-звіт № {} ПРРО {}",
                header.z_fiscal_number, header.prro_fiscal_number
            ),
        })
    }

    /// The moment at which the report books the checks of `day` (a shift that crosses midnight is
    /// booked by the days of its checks, ПКУ п. 187.1 «б»): the same sequence on an earlier day,
    /// `None` (the document's own moment) on its date.
    fn moment_of(&self, day: Date) -> Option<Moment> {
        (day != self.doc.date).then(|| Moment::new(day, self.doc.seq))
    }

    /// `set` booked on the day of its checks.
    fn on_day(&self, mut set: MovementSet, day: Date) -> MovementSet {
        if let Some(moment) = self.moment_of(day) {
            for entry in &mut set.gl {
                entry.moment = Some(moment);
            }
            for movement in &mut set.regs {
                movement.moment = Some(moment);
            }
        }
        set
    }
}
