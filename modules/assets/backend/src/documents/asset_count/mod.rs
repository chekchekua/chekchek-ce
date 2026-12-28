//! «Інвентаризація необоротних активів» (`assets.count`): the assets on the books against what the
//! commission found (Положення про інвентаризацію активів та зобов'язань, наказ Мінфіну від
//! 02.09.2014 № 879, розд. I п. 7: before the annual financial statements; розд. III п. 1, 2: what
//! the list says of a fixed and of an intangible asset). One document is one list: the assets of one
//! materially responsible person (розд. III п. 1.2), of one division if named.
//!
//! The document has no movements. A shortage is written off by «Вибуття необоротних активів»
//! entered «на підставі» it (Дт 947, the VAT of пп. «г» п. 198.5 ПКУ or a ground without it). An
//! asset found that is not on the books is recorded with its fair value (розд. III п. 2.3) and its
//! origin; «Оприбуткування лишків необоротних активів» entered «на підставі» the count receives the
//! ones of an unknown origin.

pub mod print {
    pub mod count_comparison;
    pub mod count_list;
    pub(crate) mod rows;
}

mod fill;

pub use fill::fill_count;

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::{Analytics, CostAddress};
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kinds::{Division, Employee};
use module_sdk_ledger::meta::{PartyMeta, PartyRole};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::people::{CommissionMember, MVO_ON, check_commission};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldEnum, FieldSet, FromBasis, Kind,
    Ref, Remainder, Taken, TypedRow,
};

use super::ASSETS_LABEL;
use super::asset_disposal::{AssetDisposal, DisposalHeader, DisposalLine, DisposalTables};
use super::common::{check_rows, display_bound, draft_card, entered};
use crate::model::AssetCard;
use crate::model::choice::{AssetState, asset_choices};
use crate::queries::location::location;
use crate::queries::state;
use crate::rules::notices::AssetsNotice;

module_sdk_ledger::document_kind!(
    /// «Інвентаризація необоротних активів».
    pub AssetCount = "assets.count"
);
module_sdk_ledger::typed_document!(
    AssetCount => header = CountHeader, tables = CountTables, totals = CountTotals
);

/// Code of the document type.
pub const COUNT: &str = AssetCount::CODE;

/// RPC method of the form command «Заповнити за даними обліку».
pub const FILL_COUNT: &str = "assets.count.fill";

/// The person whose assets are counted. The condition is soft: a count is due when the person changes
/// (Положення № 879 розд. I п. 7), and what a dismissed employee had is still recorded on them. The
/// one who takes the assets over is named by a transfer, where only a working person is accepted.
fn counted_person(f: FieldMeta) -> FieldMeta {
    f.party(PartyMeta::of(PartyRole::MATERIALLY_RESPONSIBLE).extra()).choice(
        MVO_ON
            .by_context(ChoiceContextKey::Date)
            .soft()
            .message("«{value}» не працює в організації на дату документа: перевірте, чи активи справді обліковуються за цією особою"),
    )
}

/// The header: whose assets are counted, and the order.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct CountHeader {
    #[field(
        label = "Підрозділ",
        hint = "«Заповнити» додає активи цього підрозділу. Порожньо — усіх підрозділів"
    )]
    pub division: Option<Ref<Division>>,
    #[field(
        label = "Матеріально відповідальна особа",
        hint = "«Заповнити» додає активи, за які відповідає ця особа. Опис складають окремо за кожною матеріально відповідальною особою",
        meta = counted_person
    )]
    pub responsible: Option<Ref<Employee>>,
    #[field(
        label = "Підстава",
        hint = "Наказ керівника про проведення інвентаризації"
    )]
    pub reason: Option<String>,
}

/// What the commission found of an asset on the books.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CountResult {
    #[value(code = "PRESENT", label = "Є в наявності")]
    Present,
    #[value(code = "SHORTAGE", label = "Немає в наявності (нестача)")]
    Shortage,
}

/// A row: an asset on the books, its book values and what the commission found.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct CountLine {
    #[field(
        key,
        label = "Необоротний актив",
        meta = |f| asset_choices(
            f,
            &[AssetState::InUse, AssetState::Held],
            "Необоротний актив «{value}» не перебуває в експлуатації і не утримується для продажу (не введений або вже вибув)",
        )
    )]
    pub asset: Ref<FixedAsset>,
    #[field(label = "Первісна вартість", read_only)]
    pub cost: Option<Amount>,
    #[field(label = "Знос", read_only)]
    pub accumulated: Option<Amount>,
    #[field(label = "Залишкова вартість", read_only)]
    pub residual: Option<Amount>,
    /// Blank while the commission has not checked the asset.
    #[field(label = "Результат перевірки")]
    pub check_result: Option<CountResult>,
    #[field(label = "Примітка")]
    pub note: Option<String>,
}

/// Where an asset not on the books came from: the reason of the surplus, which the protocol of the
/// commission names (Положення № 879 розд. IV п. 1). It decides how the asset is recorded.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SurplusOrigin {
    /// Received at the fair value against deferred income (розд. IV п. 4,
    /// [`crate::documents::asset_surplus`]).
    #[value(code = "UNKNOWN", label = "Не встановлено")]
    Unknown,
    /// An error of the earlier years, corrected through 44 at the historical cost (НП(С)БО 6 п. 4).
    #[value(
        code = "EARLIER_YEARS",
        label = "Придбано в минулих роках, документи є"
    )]
    EarlierYears,
    /// A receipt not entered yet: an ordinary one.
    #[value(code = "THIS_YEAR", label = "Придбано цього року, документи є")]
    ThisYear,
    /// Not an asset of the enterprise.
    #[value(code = "FOREIGN", label = "Майно інших осіб")]
    Foreign,
}

/// An asset found that is not on the books.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SurplusLine {
    #[field(label = "Найменування")]
    pub name: String,
    #[field(label = "Заводський номер, ознаки")]
    pub marks: Option<String>,
    #[field(
        label = "Справедлива вартість",
        hint = "Оцінка комісії або суб'єкта оціночної діяльності"
    )]
    pub fair_value: Amount,
    /// Blank counts as [`SurplusOrigin::Unknown`].
    #[field(
        label = "Походження",
        hint = "Причина лишка за протоколом комісії. Невстановлене походження — «Ввести на підставі» → «Оприбуткування лишків необоротних активів»"
    )]
    pub surplus_origin: Option<SurplusOrigin>,
}

/// The table parts of «Інвентаризація необоротних активів».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct CountTables {
    #[table(label = ASSETS_LABEL)]
    pub assets: Vec<CountLine>,
    #[table(label = "Лишки")]
    pub surpluses: Vec<SurplusLine>,
    #[table(label = module_sdk_ledger::people::COMMISSION_LABEL)]
    pub commission: Vec<CommissionMember>,
}

/// The totals: the carrying amount on the books, of the shortages, and the value of the surpluses.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct CountTotals {
    #[field(no_meta)]
    pub residual: Option<Amount>,
    #[field(no_meta)]
    pub shortage: Option<Amount>,
    #[field(no_meta)]
    pub surplus: Option<Amount>,
}

/// The values of an asset on the books at a moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Book {
    pub cost: Amount,
    pub accumulated: Amount,
    pub residual: Amount,
}

impl Book {
    pub fn of(ctx: &dyn BoundedReads, org: &Id, card: &AssetCard, at: MomentBound) -> Result<Book> {
        let b = state::balances(ctx, org, card, at)?;
        // An asset held for sale is on 286 at its carrying amount, without a depreciation
        // (П(С)БО 27).
        Ok(
            if state::usage(ctx, org, card.id, at)?.held_for_sale.is_some() {
                Book {
                    cost: b.held_for_sale,
                    accumulated: Amount::ZERO,
                    residual: b.held_for_sale,
                }
            } else {
                Book {
                    cost: b.cost,
                    accumulated: b.accumulated,
                    residual: b.book_value(),
                }
            },
        )
    }
}

impl DocumentType for AssetCount {
    fn meta(&self) -> DocumentTypeMeta {
        let t = CountTotals::F;
        DocumentTypeMeta::of(
            COUNT,
            "Інвентаризація необоротних активів",
            "Інвентаризації необоротних активів",
        )
        .total_labels(&[
            (t.residual.name(), "Залишкова вартість"),
            (t.shortage.name(), "Нестача"),
            (t.surplus.name(), "Лишки"),
        ])
        .number_prefix("ІНА-")
        .not_postable()
        .command(
            DocumentCommand::new(FILL_COUNT, "Заповнити за даними обліку").hint(
                "Додає активи в експлуатації та утримувані для продажу, які на дату інвентаризації перебувають у підрозділі й у відповідальної особи з шапки; нові рядки — «Є в наявності»",
            ),
        )
        .header_of::<CountHeader>()
        .tables_of::<CountTables>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let (org, at) = (doc.org, display_bound(doc));
        let l = CountLine::F;
        let (mut total, mut shortage) = (Amount::ZERO, Amount::ZERO);
        for row in doc.rows_mut(CountTables::F.assets.name()) {
            let book = match draft_card(ctx, row.read(l.asset)?)? {
                Some(card) => Some(Book::of(ctx, &org, &card, at)?),
                None => None,
            };
            row.write_opt(l.cost, book.map(|b| b.cost));
            row.write_opt(l.accumulated, book.map(|b| b.accumulated));
            row.write_opt(l.residual, book.map(|b| b.residual));
            if let Some(b) = book {
                total += b.residual;
                if row.read(l.check_result)? == Some(CountResult::Shortage) {
                    shortage += b.residual;
                }
            }
        }
        let surplus = doc
            .table_draft(CountTables::F.surpluses)
            .strict()?
            .iter()
            .filter_map(|r| r.fair_value)
            .sum();
        let t = CountTotals::F;
        doc.totals.write(t.residual, total);
        doc.totals.write(t.shortage, shortage);
        doc.totals.write(t.surplus, surplus);
        Ok(())
    }

    /// The warning of a list that mixes the assets of several persons ([`Phase::Edit`]).
    fn check(
        &self,
        ctx: &dyn BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        out.notices(mixed_persons(ctx, doc)?);
        Ok(())
    }
}

/// The warning of a list without a responsible person in the header whose assets several persons
/// answer for: a list is of one person (Положення № 879 розд. III п. 1.2), who signs its receipt.
fn mixed_persons(ctx: &dyn BoundedReads, doc: &Document) -> Result<Option<Notice>> {
    let header = CountHeader::read_draft(&doc.header).strict()?;
    if header.responsible.is_some() {
        return Ok(None);
    }
    let (org, at) = (doc.org, display_bound(doc));
    let mut held: BTreeMap<String, usize> = BTreeMap::new();
    let mut unassigned = 0_usize;
    for line in doc.table_draft(CountTables::F.assets).strict()? {
        let Some(asset) = line.asset else { continue };
        match location(ctx, &org, asset, at)?.responsible {
            Some(person) => {
                *held.entry(ctx.repr(&person.id().to_string())?).or_default() += 1;
            }
            None => unassigned += 1,
        }
    }
    if held.len() + usize::from(unassigned > 0) < 2 {
        return Ok(None);
    }

    let mut parts: Vec<String> = held.iter().map(|(who, n)| format!("{who} — {n}")).collect();
    if unassigned > 0 {
        parts.push(format!("без відповідальної особи — {unassigned}"));
    }
    Ok(Some(Notice::on(
        AssetsNotice::CountOfSeveralPersons,
        FieldError::new(
            CountHeader::F.responsible.name(),
            format!(
                "В описі активи різних матеріально відповідальних осіб: {}. Опис складають окремо за кожною особою: оберіть її в документі й заповніть таблицю",
                parts.join(", ")
            ),
        ),
    )))
}

/// The invariants of «Інвентаризація необоротних активів» ([`check_count`]).
impl DocInvariants for AssetCount {
    type Reading = DocDraft<AssetCount>;

    fn check_reads(
        doc: &Self::Reading,
        _r: &dyn PostingReads,
        _errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        check_count(doc)
    }
}

/// The rules of a count: each asset once, a surplus at a positive value, and the rules of the
/// commission. A count may consist of surpluses only. It is never posted, so its rules are checked
/// where it becomes the basis of the write-off or of the receipt.
pub(crate) fn check_count(count: &DocDraft<AssetCount>) -> Result<()> {
    count.strict_problems()?;
    let mut errors = Vec::new();
    let t = &count.tables;
    if t.surpluses.is_empty() || !t.assets.is_empty() {
        check_rows(t.assets.iter().map(|l| l.asset), &mut errors);
    }
    for (i, row) in t.surpluses.iter().enumerate() {
        if !entered(row.fair_value).is_positive() {
            errors.push(CountTables::F.surpluses.row_error(
                i,
                SurplusLine::F.fair_value,
                "справедлива вартість має бути більшою за нуль",
            ));
        }
    }
    check_commission(
        CountTables::F.commission,
        &t.commission,
        count.header.responsible,
        &mut errors,
    );
    Error::check(errors)
}

/// «Вибуття необоротних активів» на підставі a count: writes off the assets the commission did not
/// find, those still on the books, to 947 «Нестачі і втрати від псування цінностей».
impl FromBasis<AssetCount> for AssetDisposal {
    fn from_basis(
        count: &DocDraft<AssetCount>,
        taken: &Taken,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        check_count(count)?;
        let missing: Vec<Ref<FixedAsset>> = count
            .tables
            .assets
            .iter()
            .filter(|l| l.check_result == Some(CountResult::Shortage))
            .filter_map(|l| l.asset)
            .collect();
        if missing.is_empty() {
            return Err(Error::business(format!(
                "В інвентаризації {} немає нестач — списувати нічого",
                count.doc.number
            )));
        }

        let (org, at) = (doc.org, MomentBound::end_of_day(doc.date));
        let left = taken.rest(|_| {
            let mut left = Vec::new();
            for asset in missing {
                if state::usage(ctx, &org, asset, at)?.on_balance() {
                    left.push(asset);
                }
            }
            Ok(left)
        })?;

        let h = DisposalHeader::F;
        doc.header.write(
            h.expense,
            CostAddress::new(acc::SHORTAGES_AND_SPOILAGE.account(), Analytics::default()),
        );
        doc.header.write(
            h.reason,
            format!(
                "Нестача за інвентаризацією № {} від {}",
                count.doc.number,
                format::date(count.doc.date)
            ),
        );
        let rows = doc.rows_mut(DisposalTables::F.assets.name());
        for asset in left.get() {
            let mut r = Row::new();
            r.write(DisposalLine::F.asset, *asset);
            rows.push(r);
        }
        Ok(left.map(|_| ()))
    }
}

/// Registers the print forms of the document (the list is the default one).
pub(crate) fn register_print_forms(m: &mut ModuleBuilder<'_>) {
    m.print_form(print::count_list::AssetCountList);
    m.print_form(print::count_comparison::AssetCountComparison);
}
