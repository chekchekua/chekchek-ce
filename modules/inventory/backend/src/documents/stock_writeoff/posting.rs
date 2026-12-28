//! Posting of «Списання товарів»: one costing request per row, Dt the account of the row (with its
//! subconto) Ct the stock account of the item; the VAT of a conditional supply as attributes of the
//! request (the calculator `inventory.conditional`); Dt 072 of the cost of a shortage or spoilage
//! without a culpable person (an attribute of the request, the calculator `inventory.off_balance`;
//! П(С)БО 9 п. 27); and Dt 375 Ct 716 of the amount a culpable person repays. The reason «Природний
//! убуток у межах норм» splits each row at the norm of the count ([`natural_loss`]): the natural
//! loss within the norm carries no VAT and no 072, and the rest is a shortage beyond the norms (the
//! expense item «Нестачі», the VAT by the mark, 072).

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::{Analytics, LineRef};
use module_sdk_ledger::core_catalogs::{Item, Term};
use module_sdk_ledger::document::cost_columns;
use module_sdk_ledger::kinds::{Counterparty, ExpenseItem};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, FieldSet, Kind, Ref, TableSet};
use module_sdk_ledger::vat::compensated::loss_mark;

use super::model::{
    AccountAnalytics, StockWriteoffHeader, StockWriteoffTables, WriteoffAccount, WriteoffLine,
    WriteoffReason,
};
use super::natural_loss::{self, RowSplit};
use super::reason_label;
use crate::model::accounts::StockAccounts;
use crate::model::items;

/// What part of a row a costing request writes off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    /// The whole row, by the reason of the document.
    Whole,
    /// The natural loss within the norms (the reason «Природний убуток у межах норм»): no VAT,
    /// no 072.
    Natural,
    /// The shortage beyond the norms in a natural loss write-off: the expense item «Нестачі», the
    /// VAT of the conditional supply by the mark, and 072 (Положення № 879, розд. IV п. 4).
    Beyond,
}

/// The cost address of a goods row.
const ADDRESS: &str = WriteoffLine::F.expense.name();

/// A part of a row written off by its own costing request.
struct RowPart<'a> {
    row: &'a WriteoffLine,
    /// The position of the row in the table and of the part in the row.
    at: (usize, usize),
    part: Part,
    qty: Qty,
}

/// The movements of the posted document.
pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let writeoff = Writeoff::read(ctx, doc)?;

    let mut set = MovementSet::new();
    for part in writeoff.parts() {
        set.cost(writeoff.request(ctx, &part)?);
    }
    if let Some(person) = writeoff.header.culpable_person {
        set.entry(writeoff.recovery(person)?);
    }
    Ok(set)
}

/// The document with what its rows are written off by.
struct Writeoff<'a> {
    header: StockWriteoffHeader,
    goods: Vec<WriteoffLine>,
    doc: &'a Document,
    stock: StockAccounts,
    chart: Chart,
    /// The rows split at the norms of natural loss; `None` for another reason.
    splits: Option<Vec<RowSplit>>,
    /// The expense item «Нестачі» of the part beyond the norms.
    shortage_item: Option<Ref<ExpenseItem>>,
}

impl<'a> Writeoff<'a> {
    fn read(ctx: &PostingCtx<'_>, doc: &'a Document) -> Result<Self> {
        let header = StockWriteoffHeader::read(&doc.header)?;
        let goods = StockWriteoffTables::read(&doc.tables)?.goods;
        let stock = StockAccounts::for_posting(ctx)?;
        let chart = ctx.chart()?;
        let splits = splits(ctx, doc, &header, &goods)?;
        let shortage_item = match splits {
            Some(_) => ExpenseItem::SHORTAGE.find(ctx)?,
            None => None,
        };
        Ok(Writeoff {
            header,
            goods,
            doc,
            stock,
            chart,
            splits,
            shortage_item,
        })
    }

    fn reason(&self) -> Option<WriteoffReason> {
        Some(self.header.reason)
    }

    /// The parts of the rows, in the order of the rows.
    fn parts(&self) -> Vec<RowPart<'_>> {
        let mut parts = Vec::with_capacity(self.goods.len());
        for (i, row) in self.goods.iter().enumerate() {
            let of_row = match self.splits.as_ref().and_then(|s| s.get(i)) {
                None => vec![(Part::Whole, row.qty)],
                Some(split) => vec![(Part::Natural, split.natural), (Part::Beyond, split.beyond)],
            };
            let moved = of_row
                .into_iter()
                .filter(|(part, qty)| *part == Part::Whole || qty.is_positive());
            parts.extend(moved.enumerate().map(|(n, (part, qty))| RowPart {
                row,
                at: (i, n),
                part,
                qty,
            }));
        }
        parts
    }

    /// The costing request of a part. It has the line of the part in the cost table: the cost column
    /// of the row is the sum of its parts (`cost_columns::cost_line`).
    fn request(&self, ctx: &PostingCtx<'_>, p: &RowPart<'_>) -> Result<CostingRequest> {
        let line = LineRef::new(StockWriteoffTables::F.goods.name(), p.at.0);
        let account = p.row.account().ok_or_else(|| {
            Error::field(
                line.path(ADDRESS),
                format!(
                    "Рахунок {} не підходить для списання запасів",
                    p.row.expense.account.code()
                ),
            )
        })?;
        let analytics = self.cost_address(ctx, p, account, line)?;
        let line_no = cost_columns::cost_line(self.goods.len(), p.at.0, p.at.1)?;
        let mut request = CostingRequest::of_stock(
            self.header.warehouse,
            p.row.item,
            p.qty,
            Account::parse(account.code(), &self.chart)?,
        )
        .dr_analytics(&self.chart, &analytics)
        .from_line(line)
        .cr_account(&self.stock.of(ctx, &p.row.item.id())?)
        .content(self.content(p.part))
        .line(line_no);

        if self.bears_vat(p.part) {
            // The VAT of the conditional supply follows the final cost (the calculator
            // `inventory.conditional`); part of a row takes its share of the base.
            let base = match (p.part, p.row.vat_base) {
                (Part::Beyond, Some(base)) if p.qty != p.row.qty => {
                    Some(share(base, p.qty, p.row.qty)?)
                }
                (Part::Whole | Part::Natural | Part::Beyond, base) => base,
            };
            request = request.with(&loss_mark(ctx, self.doc, p.row.item, p.qty, base)?);
        }
        if self.goes_off_balance(p.part) {
            request.attrs = Some(module_sdk_ledger::stock::with_off_balance(
                request.attrs.take(),
            ));
        }
        Ok(request)
    }

    /// The cost address of the row (23 = [expense item, division, product], 24 = [division,
    /// product], 91 = [expense item, division], 92 / 93 / 947 / 949 / 80x / 84 = [expense item],
    /// 15x = [object], 47x = [term of the provision]). The part of a natural loss beyond the norms
    /// takes the item «Нестачі».
    fn cost_address(
        &self,
        ctx: &PostingCtx<'_>,
        p: &RowPart<'_>,
        account: WriteoffAccount,
        line: LineRef,
    ) -> Result<Analytics> {
        let mut analytics = p.row.expense.analytics.clone();
        if account.needs_expense_item() {
            let expense = match p.part {
                Part::Beyond => self.shortage_item.map(|s| s.id()),
                Part::Whole | Part::Natural => analytics.get(ExpenseItem::CODE),
            }
            .ok_or_else(|| {
                let part_name = module_sdk_ledger::meta::address_part_name(ExpenseItem::CODE);
                Error::field(
                    line.path(&format!("{ADDRESS}.{part_name}")),
                    "Не заповнено поле «Стаття витрат»",
                )
            })?;
            analytics = Analytics::of([(ExpenseItem::CODE, expense)])?.over(&analytics);
        }
        if account.analytics() == AccountAnalytics::Provision
            && analytics.get(Term::CODE).is_none()
            && let Some(term) = items::CURRENT_TERM.find(ctx)?
        {
            analytics = Analytics::of([(Term::CODE, term.id())])?.over(&analytics);
        }
        Ok(analytics)
    }

    fn content(&self, part: Part) -> String {
        match part {
            Part::Beyond => format!(
                "Списання {}: нестача понад норми природного убутку",
                self.doc.number
            ),
            Part::Whole | Part::Natural => {
                format!(
                    "Списання {}: {}",
                    self.doc.number,
                    reason_label(self.reason())
                )
            }
        }
    }

    /// Whether the part is a conditional supply that bears VAT.
    fn bears_vat(&self, part: Part) -> bool {
        // A blank mark means no conditional supply: on save, a VAT payer is warned about it
        // (`vat_warnings`).
        part != Part::Natural
            && self.header.conditional_supply == Some(true)
            && WriteoffReason::conditional_supply(self.reason())
    }

    /// П(С)БО 9 п. 27; Положення № 879 розд. IV п. 4 абз. 5; МР № 2 п. 5.7 абз. 3; Інструкція № 291,
    /// субрах. 072: until a decision on the culprits, shortages beyond the norms of natural loss and
    /// losses from spoilage are kept off-balance on 072. With a culpable person, the amount to
    /// recover is booked Dt 375 Ct 716 instead. The natural loss within the norms is not a loss
    /// awaiting culprits and never goes to 072.
    fn goes_off_balance(&self, part: Part) -> bool {
        self.header.culpable_person.is_none()
            && match part {
                Part::Whole => WriteoffReason::chargeable(self.reason()),
                Part::Natural => false,
                Part::Beyond => true,
            }
    }

    /// The amount the culpable person repays.
    fn recovery(&self, person: Ref<Counterparty>) -> Result<GlEntry> {
        let f = StockWriteoffHeader::F;
        let income_item = self.header.recovery_income_item.ok_or_else(|| {
            Error::field(
                f.recovery_income_item.name(),
                format!("Не заповнено поле «{}»", f.recovery_income_item.label()),
            )
        })?;
        let amount = self.header.recovery_amount.ok_or_else(|| {
            Error::field(
                f.recovery_amount.name(),
                format!("Не заповнено поле «{}»", f.recovery_amount.label()),
            )
        })?;
        Ok(acc::entry(
            acc::DAMAGES_RECEIVABLE.with(person),
            acc::WRITTEN_OFF_ASSETS_RECOVERED.with(Some(income_item)),
            amount,
        )
        .content(format!(
            "Відшкодування збитку винною особою: {} {}",
            reason_label(self.reason()).to_lowercase(),
            self.doc.number
        )))
    }
}

/// The reason «Природний убуток у межах норм» writes off as natural loss only what the norms of the
/// count allow; the rest of each row is a shortage beyond the norms (Положення № 879, розд. IV
/// п. 4: «За відсутності норм природного убутку втрата розглядається як нестача понад норму»).
fn splits(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    header: &StockWriteoffHeader,
    goods: &[WriteoffLine],
) -> Result<Option<Vec<RowSplit>>> {
    match header.reason {
        WriteoffReason::NaturalLoss => {}
        WriteoffReason::Shortage
        | WriteoffReason::Spoilage
        | WriteoffReason::Admin
        | WriteoffReason::Selling
        | WriteoffReason::Production
        | WriteoffReason::Overhead
        | WriteoffReason::MartialDestruction
        | WriteoffReason::DefenseTransfer
        | WriteoffReason::WarrantyRepair
        | WriteoffReason::Capital => return Ok(None),
    }
    let rows: Vec<(Ref<Item>, Qty)> = goods.iter().map(|r| (r.item, r.qty)).collect();
    let calc = natural_loss::calculate(ctx, doc, header.warehouse, &rows)?.ok_or_else(|| {
        Error::field(StockWriteoffHeader::F.reason.name(), natural_loss::NO_COUNT)
    })?;
    Ok(Some(calc.split(&rows)))
}

/// The share `part / whole` of `amount` (the VAT base of the part of a row beyond the norms), to
/// kopecks.
fn share(amount: Amount, part: Qty, whole: Qty) -> Result<Amount> {
    let k = part
        .decimal()
        .checked_div(whole.decimal())
        .ok_or_else(|| Error::internal("частка рядка з нульовою кількістю"))?;
    Ok(amount.mul_dec(k))
}
