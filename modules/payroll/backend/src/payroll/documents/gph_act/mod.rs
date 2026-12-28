//! Document `payroll.gph_act` «Акт виконаних робіт за договором ЦПХ» of a contract
//! [`crate::payroll::model::catalogs::gph_contract`].
//!
//! * The contractor is an employee record of the kind «Цивільно-правовий договір» (the same person
//!   may also work in the organization: the maximum ESV base is shared, 4ДФ gets two rows — 101 and
//!   102). A natural person entrepreneur (ФОП) is not a ЦПХ contractor: his income is income code
//!   157 without withholdings.
//! * The act accrues the fee: Dt 23/91/92/93 (item «Винагорода за договорами ЦПХ») — Ct 663 (or 685
//!   by the policy `gphSettlementAccount`), and ESV 22 % on the fee (п. 1 ч. 1 ст. 7 Закону
//!   № 2464-VI): Dt expense (item «ЄСВ») — Ct 651, by months of the act period (the fee of a period
//!   longer than a month is split into equal parts by months, ч. 2 ст. 7 Закону № 2464-VI —
//!   [`month_parts`]; one maximum base with the person's other income; no minimum base of its own
//!   fee).
//! * PDFO 18 % (ПКУ п. 167.1) and military levy 5 % from the whole fee in the month of accrual,
//!   without the social tax benefit (абз. 2 пп. 169.2.3: not «до доходів платника податку, інших
//!   ніж заробітна плата»). **Withheld by the act on its date** — Dt 663 (685) — Ct 641 / 642. The
//!   agent that accrues the income withholds the tax (пп. 168.1.1), the tax of an income accrued
//!   and not paid is due by the monthly term (пп. 168.1.5) — the liability exists from the accrual;
//!   пп. 168.1.2 is only the term of the transfer on payment. Інструкція № 291 рах. 64 — the credit
//!   is the accrued payments to the budget; НП(С)БО 11 п. 5, 11 — the debt to the performer is the
//!   net. The payment of the act posts only the net Dt 663 — Ct 311/301. An advance paid before the
//!   act (a row of a payment on 663 / 685 without an act, with the taxes withheld by it —
//!   пп. 168.1.2: paid before accrued) is not withheld twice and not paid twice: the act takes it
//!   ([`advance`]), the calculator [`crate::payroll::calculators::gph_advance::AdvanceOffset`]
//!   books its taxes back on behalf of the act, and the payments of the act pay the rest of «До
//!   виплати».
//! * The pay for the annual break of a gig specialist the contract sets apart from the fee
//!   ([`breaks`]) is a separate accrual of the act: ПДФО 18 %, no ESV.
//! * The part of an author's contract for the right to use a work is a royalty: income code 103,
//!   no ESV ([`authorship`]).
//! * The premiums of a medical insurance the customer paid for the performer in the month of the act
//!   ([`insurance`]): the taxes of the part above the limit are withheld from the fee.
//! * 4ДФ income code 102; section I of J0500111 row 1.2; Д1 category 26 (unverified).

pub mod advance;
mod authorship;
pub mod breaks;
mod compute;
pub(crate) mod debt;
mod hourly;
mod insurance;
mod limit_change;
mod nonresident_vat;
mod post;
mod withheld;

pub mod print {
    pub mod gph_act;
}

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::kernel::count;
use module_sdk_ledger::meta::derived;
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::tax_treaty::{Certificate, LEVY_IS_WITHHELD};
use module_sdk_ledger::typed::FieldValue;

use chrono::NaiveDate;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::explain::Explain;
use module_sdk_ledger::kernel::trace::{Calc, Source, Trace, Unit, Val};
use module_sdk_ledger::prelude::*;

use crate::hr::{Employee, split_by_month};
use crate::payroll::calc::{T_ESV, T_TAXES};
use crate::payroll::domain::rules;
use crate::payroll::explain::taxes as rule;
use crate::payroll::extensions::person::Nonresident;
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::model::catalogs::gph_contract::{
    AuthorContract, GPH_CONTRACT, GphContract, GphContractData, GphContractDataDraft,
    GphContractKind,
};
use crate::payroll::model::rates::Rates;
use crate::payroll::registers::payroll_accruals::ACCRUALS;
use crate::payroll::registers::payroll_settlements::SETTLEMENTS;
use crate::payroll::registers::payroll_taxes::TAXES;
use crate::payroll::rules::notices::PayrollDocNotice;
use module_sdk_ledger::kinds;
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldEnum, TableId, TypedRow,
};

use module_sdk_ledger::core_catalogs::CountryCatalog;
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::typed::Code;

module_sdk_ledger::document_kind!(
    /// «Акт виконаних робіт» за договором ЦПХ чи гіг-контрактом.
    pub GphAct = "payroll.gph_act"
);

/// **Provisional** decisions on the ESV of a civil-law fee (unverified). They apply to **every**
/// employer, not only to a Дія Сіті resident.
pub mod decisions {
    /// The minimum ESV base is one per insured person and month (п. 5 ч. 1 ст. 1 Закону № 2464-VI:
    /// «на місяць, за який нараховується заробітна плата (дохід)»), and for a person at the main
    /// place of work the base is the wages and the civil-law fee together (п. 1 ч. 1 ст. 7; ч. 5
    /// ст. 8 абз. 2; лист ДФС від 03.03.2017 № 4496/6/99-95-42-02-15, за передруком, unverified).
    /// So:
    ///
    /// * a person whose labour record here qualifies for the minimum in the month
    ///   ([`crate::payroll::calc::taxes::esv_minimum_applies`]: main place, full month, no
    ///   disability…): the addition up to the minimum is computed on wages + fee, whichever
    ///   document is posted first; the act itself never adds its own minimum (wages 3 000 + fee
    ///   2 000 → 1 902,34 for the month in total, not 1 902,34 + 440,00);
    /// * a person who works here under a labour contract that does not qualify (a combined job:
    ///   абз. 3 ч. 5 ст. 8, «не за основним місцем роботи … незалежно від її розміру»; a month not
    ///   worked in full: hired or dismissed in it, child-care leave…): no minimum on the fee
    ///   either. The main place of the person is the labour record (п. 12 ч. 1 ст. 1: a civil-law
    ///   contract never makes one), and its rules say «no minimum this month» (unverified for the
    ///   month of hiring: hired 28.10 + fee 5 000 → 1 100,00, not 1 902,34);
    /// * a person with civil-law contracts only: no minimum (a civil-law contract is never the main
    ///   place of work, п. 12 ч. 1 ст. 1, абз. 3 ч. 5 ст. 8 Закону № 2464-VI; the former option
    ///   `esvMinForGph` is rejected, [`crate::model::policy`]).
    ///
    /// Bringing the wages up to the minimum on their own and also adding a minimum to an act posted
    /// before the payroll would depend on the posting order and give 2 342,34 or more instead of
    /// 1 902,34 in the first example. `false` is option Б: the wages get the minimum on their own,
    /// and the fee of a person with a labour record never does (2 342,34).
    pub const GPH_IN_PERSON_MINIMUM: bool = true;
}

pub const GPH_ACT: &str = "payroll.gph_act";
/// Expense item of the civil-law fees (seeded by the module).
pub const GPH_EXPENSE_ITEM: &str = "gph_fee";

/// The fee split into parts by the months of the act period: equal parts, with the remainder in the
/// last month. Закон № 2464-VI, ч. 2 ст. 7: the contribution on the pay «виплаченої за результатами
/// роботи» is charged «на суму, що визначається шляхом ділення заробітної плати (доходу) … на
/// кількість місяців, за які вона нарахована»: 12 000,00 for 01.09–31.10 gives 6 000,00 + 6 000,00,
/// not parts in proportion to the days. The number of months is the calendar months the period
/// touches, incomplete ones included (15.09–14.11 is three months; unverified ЗІР 301.04.07).
pub fn month_parts(
    total: Amount,
    from: NaiveDate,
    to: NaiveDate,
) -> Vec<(Period, NaiveDate, NaiveDate, Amount)> {
    month_parts_t(total, Amount::ZERO, from, to, Explain::OFF)
        .into_iter()
        .map(|(p, f, t, a, _)| (p, f, t, a))
        .collect()
}

/// [`month_parts`] with, while `ex` is recording, the trace of each part (rule `payroll.gph_fee`,
/// the field `amount` of its row): `round2(fee / months)`, and the last part is the fee minus the
/// others ([`rules::split_proportionally_t`]). The part `royalty` of the fee is not for works, so it
/// is not split.
pub fn month_parts_t(
    total: Amount,
    royalty: Amount,
    from: NaiveDate,
    to: NaiveDate,
    ex: Explain<'_>,
) -> Vec<(Period, NaiveDate, NaiveDate, Amount, Option<Trace>)> {
    let months = split_by_month(from, to);
    let parts = |c: &mut Calc| -> Vec<Val> {
        let fee = c.amount("fee", total, || Source::field("amount"));
        let fee = if royalty.is_zero() {
            fee
        } else {
            let of_right = authorship::royalty_operand(c, royalty);
            c.sub(&fee, &of_right)
        };
        let weights: Vec<Val> = months
            .iter()
            .map(|_| c.constant("monthShare", Decimal::ONE, Unit::Count))
            .collect();
        let n = count::len_i64(months.len());
        let all = c.count("months", n, || Source::calendar(from, to));
        rules::split_proportionally_t(c, &fee, &weights, &all)
    };
    let mut out: Vec<(Period, NaiveDate, NaiveDate, Amount, Option<Trace>)> = Vec::new();
    if ex.is_on() {
        for (k, (p, f, t)) in months.iter().enumerate() {
            let mut c = ex.calc();
            let v = parts(&mut c).swap_remove(k);
            out.push((*p, *f, *t, v.amount(), c.finish(rule::GPH_FEE, &v)));
        }
    } else {
        let mut c = Calc::off();
        for ((p, f, t), v) in months.iter().zip(parts(&mut c)) {
            out.push((*p, *f, *t, v.amount(), None));
        }
    }
    out
}

/// The card of a stored contract. A card saved by an earlier version may lack a field, which then
/// reads as blank; a malformed field is reported as that field's error.
fn contract_data(c: &CatalogItem) -> Result<GphContractDataDraft> {
    c.data_draft::<GphContractData>().strict()
}

/// The kind of a contract; `None` if blank, which means a civil-law contract.
fn contract_kind(c: &CatalogItem) -> Result<Option<GphContractKind>> {
    Ok(contract_data(c)?.kind)
}

pub(crate) fn contract_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<CatalogItem>> {
    contract_card(ctx, doc.header.read(GphActHeader::F.contract)?)
}

/// The card of the contract `r`; `None` if there is no contract or the item is not a contract.
fn contract_card(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    r: Option<Ref<GphContract>>,
) -> Result<Option<CatalogItem>> {
    let Some(r) = r else {
        return Ok(None);
    };
    Ok(ctx
        .catalog_item_opt(&r.id())?
        .filter(|c| c.catalog_type == GPH_CONTRACT))
}

/// The header field of the PDFO an advance of the fee withheld before the act ([`advance`]).
pub const ADVANCE_PDFO: &str = GphActHeader::F.pdfo_advance.name();
/// The header field of the military levy an advance of the fee withheld before the act.
pub const ADVANCE_MILITARY_LEVY: &str = GphActHeader::F.military_levy_advance.name();

/// The header field of the net an advance before the act paid ([`advance`]).
pub const ADVANCE_NET: &str = GphActHeader::F.net_advance.name();

/// The fields for what the act takes of the advances, in [`advance::Parts`] order.
pub const ADVANCE_FIELDS: [&str; 3] = [ADVANCE_NET, ADVANCE_PDFO, ADVANCE_MILITARY_LEVY];

/// The advances of the performer changed after the act was saved (an advance entered
/// back-dated, an act of the performer posted or unposted): the books follow at once (the
/// calculator [`crate::payroll::calculators::gph_advance::AdvanceOffset`]), the fields of the act show what it took when saved.
fn advance_changed_warning(
    ctx: &dyn PostingReads,
    doc: &Document,
) -> Result<Option<module_sdk_ledger::notice::Notice>> {
    if doc.status != DocStatus::Posted {
        return Ok(None);
    }
    let Some(employee) = doc.header.read(GphActHeader::F.employee)? else {
        return Ok(None);
    };
    let now = advance::allocate_in_books(ctx, &doc.org, employee, None)?.of(&doc.id);
    let stored: advance::Parts = [
        doc.header.get_amount(ADVANCE_NET)?,
        doc.header.get_amount(ADVANCE_PDFO)?,
        doc.header.get_amount(ADVANCE_MILITARY_LEVY)?,
    ];
    if now.parts == stored {
        return Ok(None);
    }
    Ok(Some(Notice::on(
        PayrollDocNotice::GphActAdvanceChanged,
        FieldError::new(
            ADVANCE_NET,
            format!(
                "Аванси виконавцю змінилися після запису акта: тепер акт зараховує аванс {} грн, ПДФО {} грн і військовий збір {} грн (в акті записано {} / {} / {}). Проводки зарахування вже перераховано; запишіть акт, щоб оновити його поля",
                module_sdk_ledger::kernel::format_amount_ua(now.net()),
                module_sdk_ledger::kernel::format_amount_ua(now.pdfo()),
                module_sdk_ledger::kernel::format_amount_ua(now.military_levy()),
                module_sdk_ledger::kernel::format_amount_ua(stored[0]),
                module_sdk_ledger::kernel::format_amount_ua(stored[1]),
                module_sdk_ledger::kernel::format_amount_ua(stored[2]),
            ),
        ),
    )))
}

module_sdk_ledger::typed_document!(GphAct => header = GphActHeader, tables = GphActTables, totals = GphActTotals);

/// What confirms the works under a gig contract (Закон № 1667-IX, ч. 8 ст. 20).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GigConfirmation {
    #[value(code = "ACT", label = "Акт за підписами обох сторін")]
    Act,
    /// The resident forms it in the program; it needs no signature of the specialist and no act,
    /// on the condition that the works are paid.
    #[value(
        code = "REPORT",
        label = "Звітний документ резидента (без підпису виконавця)"
    )]
    Report,
}

/// The header of the act.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct GphActHeader {
    #[field(
        label = "Договір ЦПД / гіг-контракт",
        choice(
            ChoiceParam::context("@contractActiveOn", ChoiceContextKey::Date)
                .soft()
                .message("Договір ЦПХ «{value}» не діє на дату акта")
        )
    )]
    pub contract: Ref<GphContract>,
    /// The performer: the employee record of the contract.
    #[field(key, party(role = crate::payroll::model::catalogs::gph_contract::CONTRACTOR),
        label = "Виконавець",
        read_only,
        computed,
        hint = "Заповнюється з договору ЦПХ",
        fill_from(Self::F.contract, "employee")
    )]
    pub employee: Option<Ref<kinds::Employee>>,
    #[field(label = "Роботи виконано з", derived(crate::documents::follow::MONTH_START_RULE, &["date"]))]
    pub period_from: NaiveDate,
    #[field(label = "Роботи виконано по", derived(crate::documents::follow::DOCUMENT_DATE_RULE, &["date"]))]
    pub period_to: NaiveDate,
    /// Blank: an act, as in a document entered before the field.
    #[field(
        label = "Оформлення",
        hint = "Для гіг-контракту факт робіт може підтвердити звітний документ резидента без підпису гіг-спеціаліста, якщо контракт не передбачає іншого, а роботи оплачено (ч. 8 ст. 20 Закону № 1667-IX). Податки ті самі"
    )]
    pub confirmation: Option<GigConfirmation>,
    #[field(
        label = "Сума винагороди",
        read_only,
        hint = "Рахується: сума рядків таблиці «Роботи (послуги)»"
    )]
    pub amount: Option<Amount>,
    /// The kind of the author's contract when the act was calculated: a later change of the card
    /// does not change a posted act.
    #[field(label = "Авторський договір", read_only, hidden)]
    pub author_contract: Option<AuthorContract>,
    #[field(
        label = "З винагороди — за право використання (роялті)",
        hint = "Сума з договору за право використання твору: ознака 103, без ЄСВ. Порожньо — уся винагорода за створення: ознака 102 і ЄСВ",
        visible_when(Condition::field_in(Self::F.author_contract, &[AuthorContract::Mixed.code()]))
    )]
    pub royalty_amount: Option<Amount>,
    /// The pay for the annual break of a gig specialist ([`breaks`]).
    #[field(
        label = "Оплата перерви",
        read_only,
        hint = "Рахується: сума рядків таблиці «Оплата щорічної перерви гіг-спеціаліста»; ПДФО 18 %, без ЄСВ"
    )]
    pub break_pay: Option<Amount>,
    /// The premiums of the performer's insurance ([`insurance`]).
    #[field(
        label = "Страхові платежі за виконавця",
        read_only,
        hint = "З документів «Страхування працівників», датованих місяцем акта: дохід виконавця не грішми, у «До виплати» не входить"
    )]
    pub insurance_premium: Option<Amount>,
    #[field(
        label = "З них не оподатковується",
        read_only,
        hint = "Для гіг-спеціаліста — у межах 30 % винагороди місяця (пп. 164.2.16 «г» ПКУ); за договором ЦПХ межі немає, платіж оподатковується весь"
    )]
    pub insurance_exempt: Option<Amount>,
    #[field(
        label = "ПДФО зі страхових платежів",
        read_only,
        hint = "Оподатковувана частина з коефіцієнтом п. 164.5 ПКУ × 18 %; входить у «ПДФО» акта"
    )]
    pub insurance_pdfo: Option<Amount>,
    #[field(
        label = "ПДФО",
        read_only,
        hint = "Сума винагороди × ставка; утримується в даті акта (пп. 168.1.1, 168.1.5 ПКУ)"
    )]
    pub pdfo: Option<Amount>,
    /// The rate (18 %, 5 %); the field is a number.
    #[field(
        label = "Ставка ПДФО, %",
        ctor = decimal,
        read_only,
        hint = "Визначається за видом договору і датою: 18 % (п. 167.1 ПКУ); гіг-контракт резидента Дія Сіті — 5 % з місяця, наступного за набуттям статусу (пп. 170.14¹.2 ПКУ)"
    )]
    pub pdfo_rate_percent: Option<Percent>,
    #[field(
        label = "Пільгова ставка ПДФО (Дія Сіті)",
        read_only,
        computed,
        hint = "Визначається за видом договору і статусом резидента Дія Сіті організації"
    )]
    pub diia_preferential: bool,
    #[field(
        label = "Військовий збір",
        read_only,
        hint = "Сума винагороди × ставка збору; утримується в даті акта"
    )]
    pub military_levy: Option<Amount>,
    #[field(
        label = "Виплачено авансом",
        read_only,
        hint = "Аванс виконавцю до акта: виплати за актом платять решту «До виплати»"
    )]
    pub net_advance: Option<Amount>,
    #[field(
        label = "ПДФО, утриманий з авансу",
        read_only,
        hint = "Утримано виплатою авансу до акта (пп. 168.1.2 ПКУ); вдруге не утримується"
    )]
    pub pdfo_advance: Option<Amount>,
    #[field(
        label = "Військовий збір, утриманий з авансу",
        read_only,
        hint = "Утримано виплатою авансу до акта; вдруге не утримується"
    )]
    pub military_levy_advance: Option<Amount>,
    #[field(
        label = "ЄСВ",
        read_only,
        hint = "Рахується за місяцями дії: таблиця «ЄСВ за місяцями дії»"
    )]
    pub esv: Option<Amount>,
    #[field(
        label = "До виплати",
        read_only,
        hint = "Рахується: сума винагороди й оплати перерви мінус ПДФО і військовий збір"
    )]
    pub to_pay: Option<Amount>,
    /// The performer is a nonresident on the date of the act (set by the calculation): the mark of
    /// a treaty is shown.
    #[field(label = "Виконавець — нерезидент", read_only, hidden)]
    pub performer_nonresident: bool,
    /// The PDFO is withheld at the rate of a treaty of Ukraine
    /// ([`module_sdk_ledger::tax_treaty`]).
    #[field(
        label = "Міжнародний договір (ст. 103 ПКУ)",
        hint = "Виконавець подав довідку про резидентство країни, з якою Україна має договір про уникнення подвійного оподаткування: ПДФО — за ставкою договору, військовий збір утримується",
        visible_when(Condition::field_in(Self::F.performer_nonresident, &["true"]))
    )]
    pub treaty_exemption: bool,
    #[field(
        label = "Ставка ПДФО за договором, %",
        ctor = decimal,
        hint = "Порожньо — звільнення (0 %). Діє менша зі ставок договору й кодексу (п. 103.1, 103.2 ПКУ)",
        visible_when(Condition::field_in(Self::F.treaty_exemption, &["true"]))
    )]
    pub treaty_rate: Option<Percent>,
    #[field(
        label = "Країна довідки про резидентство",
        max_length(3),
        hint = "Код країни: F4 — вибір і пошук за назвою",
        visible_when(Condition::field_in(Self::F.treaty_exemption, &["true"]))
    )]
    pub residence_certificate_country: Option<Code<CountryCatalog>>,
    #[field(
        label = "Дата довідки про резидентство",
        visible_when(Condition::field_in(Self::F.treaty_exemption, &["true"]))
    )]
    pub residence_certificate_date: Option<NaiveDate>,
    #[field(
        label = "Рік, який підтверджує довідка",
        ctor = int,
        hint = "Рік, названий у довідці, а не рік її видачі: довідка від 15.01.2026 звичайно підтверджує 2025 рік. Дає ставку договору доходам цього року і наступного (п. 103.8 ПКУ)",
        visible_when(Condition::field_in(Self::F.treaty_exemption, &["true"]))
    )]
    pub residence_certificate_year: Option<Year>,
}

/// The rule code of the derived «Сума» of a works row ([`derive_work_amount`]).
pub(crate) const WORK_AMOUNT_RULE: &str = "payroll.gphWorkAmount";

/// The derived «Сума» of a row of the works: the quantity × the price, until the
/// accountant enters the amount of the act himself (a lump sum of the contract).
pub(crate) fn derive_work_amount(
    _ctx: &module_sdk_ledger::ReadCtx<'_>,
    scope: &module_sdk_ledger::meta::derived::DeriveScope<'_>,
) -> Result<Option<serde_json::Value>> {
    let w = WorkLine::F;
    let Some(row) = scope.row else {
        return Ok(None);
    };
    // saturate: a malformed quantity or price in a draft derives nothing; the row check reports it
    let (Ok(Some(q)), Ok(Some(price))) = (row.read(w.qty), row.read(w.price)) else {
        return Ok(None);
    };
    Ok(Some(FieldValue::write_value(&Amount::new(
        (q * price).decimal(),
    ))))
}

/// A row of «Роботи (послуги)».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct WorkLine {
    #[field(label = "Найменування робіт (послуг)")]
    pub name: String,
    #[field(label = "Од. вим.")]
    pub unit: Option<String>,
    /// A number as the act has it (not a quantity of stock).
    #[field(label = "Кількість")]
    pub qty: Option<Exact>,
    #[field(label = "Ціна")]
    pub price: Option<Exact>,
    #[field(label = "Сума", derived("payroll.gphWorkAmount", &["qty", "price"]))]
    pub amount: Amount,
}

/// A row of «ЄСВ за місяцями дії» of the act.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct GphEsvLine {
    #[field(party(role = crate::payroll::model::catalogs::gph_contract::CONTRACTOR), label = "Працівник", read_only)]
    pub employee: Option<Ref<kinds::Employee>>,
    #[field(label = "Період дії", read_only)]
    pub action_period: Option<Period>,
    #[field(label = "Нараховано за місяць дії", read_only, default)]
    pub base: Amount,
    #[field(label = "База ЄСВ за місяць", read_only, default)]
    pub total_base: Amount,
    #[field(label = "Ставка, %", ctor = decimal, read_only)]
    pub rate_percent: Option<Percent>,
    #[field(label = "ЄСВ", read_only, default)]
    pub esv: Amount,
    #[field(label = "Примітка", read_only)]
    pub note: Option<String>,
    /// The total accrued for the month of action, the increment of the base by the act and the
    /// difference up to the minimum wage: kept for the payroll, not shown as columns of the form.
    #[field(no_meta, default)]
    pub accrued: Amount,
    #[field(no_meta, default)]
    pub base_delta: Amount,
    #[field(no_meta, default)]
    pub min_add: Amount,
}

/// The table parts of the act. The accruals and the withholdings are those of the separate accrual
/// documents ([`crate::payroll::documents::interim`]).
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct GphActTables {
    #[table(label = "Роботи (послуги)")]
    pub works: Vec<WorkLine>,
    /// The annual break of a gig specialist paid apart from the fee ([`breaks`]).
    #[table(label = "Оплата щорічної перерви гіг-спеціаліста")]
    pub breaks: Vec<breaks::BreakLine>,
    #[table(label = "Нарахування")]
    pub accruals: Vec<crate::payroll::documents::interim::InterimAccrualLine>,
    #[table(label = "Утримання при виплаті")]
    pub taxes: Vec<crate::payroll::documents::interim::InterimTaxLine>,
    #[table(label = "ЄСВ за місяцями дії")]
    pub esv: Vec<GphEsvLine>,
}

/// The totals of the act.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct GphActTotals {
    #[field(no_meta, default)]
    pub total: Amount,
}

/// The works of the act.
pub const WORKS: TableId<WorkLine, GphActTables> = GphActTables::F.works;
/// The act's ESV by months of action.
pub const ESV_ROWS: TableId<GphEsvLine, GphActTables> = GphActTables::F.esv;

/// «Акт приймання-передачі виконаних робіт (наданих послуг)».
pub struct GphActType;

impl DocumentType for GphActType {
    fn meta(&self) -> DocumentTypeMeta {
        let f = GphActHeader::F;
        DocumentTypeMeta::of(
            GPH_ACT,
            // The same document accepts works under a civil-law contract and under a gig contract
            // (Закон № 1667-IX ст. 1 ч. 1 п. 1).
            "Акт виконаних робіт (ЦПД, гіг-контракт)",
            "Акти виконаних робіт (ЦПД, гіг-контракт)",
        )
        .total_labels(&[total_labels::TOTAL])
        .moves(&[ACCRUALS, TAXES, SETTLEMENTS])
        .capability(module_sdk_ledger::Cap::ContractorAct)
        .number_prefix("АЦ-")
        .printable()
        .header_of::<GphActHeader>()
        // groups; the contract and the contractor are the act itself
        .facet("Строки", &[f.period_from.name(), f.period_to.name()])
        .facet(
            "Сума",
            &[
                f.amount.name(),
                f.royalty_amount.name(),
                f.break_pay.name(),
                f.insurance_premium.name(),
                f.insurance_exempt.name(),
                f.to_pay.name(),
            ],
        )
        .facet(
            "Податки",
            &[
                f.pdfo.name(),
                f.pdfo_rate_percent.name(),
                f.diia_preferential.name(),
                f.military_levy.name(),
                f.insurance_pdfo.name(),
                f.esv.name(),
            ],
        )
        .facet(
            "Розрахунки",
            &[ADVANCE_NET, ADVANCE_PDFO, ADVANCE_MILITARY_LEVY],
        )
        .facet(
            "Міжнародний договір",
            &[
                f.treaty_exemption.name(),
                f.treaty_rate.name(),
                f.residence_certificate_country.name(),
                f.residence_certificate_date.name(),
                f.residence_certificate_year.name(),
            ],
        )
        .table(TableMeta::of(WORKS, WORKS.label()))
        .table(TableMeta::of(breaks::BREAKS, breaks::BREAKS.label()))
        .table(crate::payroll::documents::interim::accruals_table())
        .table(crate::payroll::documents::interim::taxes_table(
            f.employee.name(),
        ))
        .table(TableMeta::of(ESV_ROWS, ESV_ROWS.label()))
    }

    /// The period of the works follows the date of the act until the accountant sets it
    /// (`crate::documents::follow`). Choosing a contract in an act without works adds a row with
    /// the contract's subject at its price.
    fn fields_changed(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        changed: &[String],
    ) -> Result<()> {
        let f = GphActHeader::F;
        // The period sets the hours of a fee by the hour.
        let sources = [f.contract.name(), f.period_from.name(), f.period_to.name()];
        if changed.iter().any(|c| sources.contains(&c.as_str())) {
            compute::works_from_contract(ctx, doc)?;
        }
        Ok(())
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        if hourly::is_hourly(ctx, doc)? {
            compute::works_from_contract(ctx, doc)?;
        }
        compute::compute(ctx, doc)
    }

    /// Дія Сіті: the annual limit of 240 000 € (ПКУ пп. 170.14¹.3) only raises a warning. The limit
    /// of the year and the advances read other documents, so these are warnings of the posting, not
    /// of the form.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Commit || !out.shows_warnings() {
            return Ok(());
        }
        let kinds = Kinds::load(ctx)?;
        let rows: Vec<(Id, Amount)> =
            crate::payroll::calc::accrual_rows(doc, Period::of(doc.date))?
                .iter()
                .filter(|r| kinds.get(&r.kind).is_some_and(|k| k.diia_preferential))
                .map(|r| (r.employee, r.amount))
                .collect();
        out.notices(crate::payroll::queries::diia::limit::limit_warnings(
            ctx,
            doc,
            Period::of(doc.date),
            &rows,
            "amount",
        )?);
        out.notices(advance_changed_warning(ctx, doc)?);
        out.notices(breaks::notices(ctx, doc)?);
        out.notices(hourly::notice(ctx, doc)?);
        out.notices(authorship::notice(doc)?);
        out.notices(insurance::notice(ctx, doc)?);
        out.notices(limit_change::notices(ctx, doc)?);
        out.notices(withheld::debt_notice(doc)?);
        out.notices(nonresident_notice(ctx, doc)?);
        out.notices(nonresident_vat::notice(ctx, doc)?);
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        post::post(ctx, doc)
    }
}

/// The performer is a nonresident on the date of the act.
fn nonresident_notice(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<Notice>> {
    let Some(performer) = doc.header.read(GphActHeader::F.employee)? else {
        return Ok(None);
    };
    let emp = Employee::load(ctx, &performer.id())?;
    let Some(nonresident) = Nonresident::of(ctx, &emp, doc.date)? else {
        return Ok(None);
    };
    let f = GphActHeader::F;
    let rate = |r: Percent| r.value().normalize().to_string().replace('.', ",");
    let Some(applied) = doc.header.read(f.pdfo_rate_percent)?.map(rate) else {
        return Ok(None);
    };
    if doc.header.read(f.treaty_exemption)? == Some(true) {
        let due = certificate_remarks(ctx, doc, &emp)?;

        return Ok(Some(Notice::on(
            PayrollDocNotice::GphTreatyRate,
            FieldError::new(
                f.treaty_exemption.name(),
                format!(
                    "{}: ПДФО пораховано за ставкою {applied} % — меншою зі ставок міжнародного договору й кодексу. Право на неї дає стаття договору з країною виконавця, яку визначає бухгалтер, і легалізована та перекладена довідка про резидентство (п. 103.2, 103.4, 103.5 ПКУ). {LEVY_IS_WITHHELD}{due}",
                    emp.name,
                ),
            ),
        )));
    }
    let levy = Rates::of_month(ctx, &doc.org, Period::of(doc.date))?.military_levy_rate;
    Ok(Some(Notice::on(
        PayrollDocNotice::NonresidentAsResident,
        FieldError::new(
            T_TAXES,
            nonresident.act_text(&emp.name, &applied, &rate(levy)),
        ),
    )))
}

/// What the act says of its certificate ([`Certificate::remarks`]); empty when nothing is due.
fn certificate_remarks(ctx: &dyn PostingReads, doc: &Document, emp: &Employee) -> Result<String> {
    let f = GphActHeader::F;
    let rates = Rates::of_month(ctx, &doc.org, Period::of(doc.date))?;
    let of_code = match rates.diia_percent_for(emp) {
        Some(preferential) if doc.header.read(f.diia_preferential)? == Some(true) => preferential,
        _ => rates.pdfo_rate,
    };
    let Some(applied) = doc.header.read(f.pdfo_rate_percent)? else {
        return Ok(String::new());
    };

    let certificate = Certificate {
        date: doc.header.read(f.residence_certificate_date)?,
        year: doc.header.read(f.residence_certificate_year)?,
    };
    Ok(certificate.remarks(doc.date, (applied, of_code)))
}

/// What the statement of the treaty in the act lacks.
fn treaty_errors(doc: &DocDraft<GphAct>, errors: &mut Vec<FieldError>) {
    let h = GphActHeader::F;
    if doc.header.treaty_exemption == Some(true) {
        let treaty = module_sdk_ledger::tax_treaty::Statement {
            rate: (h.treaty_rate.name(), doc.header.treaty_rate),
            country: (
                h.residence_certificate_country.name(),
                doc.header.residence_certificate_country.is_some(),
            ),
            date: (
                h.residence_certificate_date.name(),
                doc.header.residence_certificate_date,
            ),
            year: (
                h.residence_certificate_year.name(),
                doc.header.residence_certificate_year,
            ),
            income: doc.doc.date,
            is_posted: doc.doc.is_posted(),
        };
        errors.extend(treaty.errors());
    }
}

/// Invariants of the act (`module_sdk_ledger::typed::DocInvariants`): the period of the works is
/// within the contract and ends no later than the date of the act, the contract belongs to the
/// organization, and the works have positive amounts; then the stored taxes and ESV must match the
/// current state. The act is read as a draft: a malformed period, contract or amount of a work is
/// reported as that field's error and stops the document's own checks.
impl DocInvariants for GphAct {
    type Reading = DocDraft<GphAct>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let (h, amount) = (GphActHeader::F, WorkLine::F.amount);
        doc.strict_fields(
            &[
                h.period_from.erased(),
                h.period_to.erased(),
                h.contract.erased(),
            ],
            &[WORKS.column(amount)],
        )?;
        let (from, to) = (doc.header.period_from, doc.header.period_to);
        if let (Some(f), Some(t)) = (from, to)
            && t < f
        {
            errors.push(
                h.period_to
                    .error("Період робіт закінчується раніше, ніж починається"),
            );
        }
        if let Some(t) = to
            && t > doc.doc.date
        {
            errors.push(h.period_to.error(
                "Акт складається після виконання робіт: дата документа не може бути ранішою за кінець періоду робіт",
            ));
        }
        let mut contract_draft = None;
        match contract_card(ctx, doc.header.contract)? {
            None => {
                if doc.header.contract.is_some() {
                    errors.push(h.contract.error("Договір ЦПХ не знайдено"));
                }
            }
            Some(c) => {
                if c.org != Some(doc.doc.org) {
                    errors.push(h.contract.error("Договір належить іншій організації"));
                }
                let cd = contract_data(&c)?;
                if let (Some(f), Some(t), Some(cf), Some(ct)) = (from, to, cd.from, cd.to)
                    && (f < cf || t > ct)
                {
                    errors.push(h.period_from.error(format!(
                        "Період робіт має бути в межах строку договору ({}–{})",
                        module_sdk_ledger::kernel::format_date_ua(cf),
                        module_sdk_ledger::kernel::format_date_ua(ct)
                    )));
                }
                if doc.header.confirmation == Some(GigConfirmation::Report)
                    && cd.kind != Some(GphContractKind::Gig)
                {
                    errors.push(h.confirmation.error(
                        "Звітний документ замість акта можливий лише за гіг-контрактом резидента Дія Сіті",
                    ));
                }
                contract_draft = Some(cd);
            }
        }
        if doc.tables.works.is_empty() && doc.tables.breaks.is_empty() {
            errors.push(FieldError::new(
                WORKS.name(),
                hourly::no_works(contract_draft.as_ref(), from, to),
            ));
        }
        breaks::check(&doc.tables.breaks, contract_draft.as_ref(), errors);
        authorship::check(doc, errors);
        treaty_errors(doc, errors);
        for (i, r) in doc.tables.works.iter().enumerate() {
            if !r.amount.is_some_and(|a| a.is_positive()) {
                errors.push(WORKS.row_error(i, amount, "сума має бути більшою за нуль"));
            }
        }
        Error::check(std::mem::take(errors))?;
        let mut fresh = doc.doc.clone();
        compute::compute(ctx, &mut fresh)?;
        let is_stale = fresh.tables.get(T_ESV) != doc.doc.tables.get(T_ESV)
            || fresh.tables.get(T_TAXES) != doc.doc.tables.get(T_TAXES);
        if is_stale && !(doc.doc.is_posted() && limit_change::is_the_only_change(&doc.doc, &fresh)?)
        {
            return Err(Error::business(
                "Податки в акті не відповідають сумі або іншим документам. Перерахуйте документ і запишіть його.",
            ));
        }
        Ok(())
    }
}

/// Registers the document type and its print forms.
pub fn register(m: &mut ModuleBuilder<'_>) {
    // Derives the amount of a row of the works.
    m.derive_rule(WORK_AMOUNT_RULE, derived::or_gone(derive_work_amount));
    m.derive_rule(
        breaks::BREAK_DAYS_RULE,
        derived::or_gone(breaks::derive_break_days),
    );
    m.document(GphActType)
        .place("payroll", 25)
        .print(print::gph_act::GphActForm)
        .typed::<GphAct>()
        .invariants();
    m.calculator(crate::payroll::calculators::gph_advance::AdvanceOffset);
    nonresident_vat::register(m);
}
