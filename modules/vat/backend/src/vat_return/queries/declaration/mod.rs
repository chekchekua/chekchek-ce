//! `vat.declaration.get {org, period}`: a month's VAT return on the form of наказ Мінфіну від
//! 28.01.2016 № 21 у редакції наказу від 09.08.2024 № 400 (J0200126, in force from the October 2024
//! period).
//!
//! Sources (with kopecks): issued tax invoices by rate and basis (`vat.invoices`, out); adjustments
//! of liabilities (increases by document date; decreases registered in ЄРПН in time, in the period
//! they are drawn up in; registered late, in the period of registration, ПКУ пп. «а» пп. 192.1.1
//! and its last paragraph); registered incoming tax invoices by rate (`vat.invoices`, in);
//! registered incoming adjustments of the tax credit; customs VAT by rate
//! ([`crate::queries::customs`]); and the type 14 tax invoices of the recipient of a nonresident's
//! services (п. 208.2 ПКУ).
//!
//! Lines (tag = `R` + line code without dots + `G` + column `A` / `B`):
//!
//! | Line | Source |
//! |---|---|
//! | 1.1 / 1.2 / 1.3 | tax invoices at 20 / 7 / 14 % (types 02, 05, 11, 15 and those given to the buyer; type 05: п. 189.9 ПКУ) |
//! | 2.1 | export volume at the zero rate (код 901, пп. 195.1.1 ПКУ) |
//! | 3 | other zero-rated operations (код 902) |
//! | 4.1 / 4.2 / 4.3 | liabilities under п. 198.5 and п. 199.1 ПКУ (types 04, 06, 08–10, 13) |
//! | 4.1.1 / 4.2.1 / 4.3.1 | adjustments of those tax invoices (Порядок № 21, розд. V п. 3 пп. 5) |
//! | 5 | VAT-exempt supplies (код 903) and supplies that are not an object of VAT (ст. 196, п. 186.2–186.3 ПКУ: the `vat_events` event `NOT_OBJECT`, no tax invoice) |
//! | 5.1 | the exempt supplies within line 5 (ст. 197 ПКУ, код 903, Д4) |
//! | 6.1 / 6.2 | liabilities of the recipient of a nonresident's services (type 14) at 20 / 7 %, with the adjustments of those tax invoices (Порядок № 21, розд. V п. 3 пп. 7) |
//! | 7.1 | other issued adjustments (increases; decreases registered in the month) |
//! | 9 | total liabilities: 1.1Б + 1.2Б + 1.3Б + 4.xБ + 6.xБ + 7.1Б |
//! | 10.1 / 10.2 / 10.3 | registered incoming tax invoices at 20 / 7 / 14 % and the credit without a tax invoice from the documents of п. 201.11 ПКУ ([`document_credit`]) (Д1 т. 2.1) |
//! | 10.4 | purchases without VAT, column A, by the documents of the purchase, whether or not the supplier is a payer and its tax invoice is entered ([`untaxed_volumes`]; Порядок № 21, розд. V п. 4 пп. 1) |
//! | 11.1 / 11.2 / 11.3 | customs declarations (п. 190.1, п. 198.2 ПКУ) |
//! | 13.1 / 13.2 | tax credit from the registered type 14 tax invoices at 20 / 7 % and their adjustments (Порядок № 21, розд. V п. 4 пп. 1) |
//! | 14 | registered incoming adjustments to suppliers' tax invoices (Д1 т. 2.2), minus those whose decrease line 15 of an earlier period already made |
//! | 15 | the month's returns of goods and refunds of prepayments without the supplier's registered decreasing adjustment (пп. «б» пп. 192.1.1 ПКУ; Д1 т. 2.2, графа 3.4; [`line15`]) |
//! | 16.1 | line 21 of the previous period's filed revision (computed from the books if it was not filed) |
//! | 16.2 | the line 21 differences of the month's clarifying calculations routed here |
//! | 16 | 16.1 + 16.2 |
//! | 17 | total tax credit: 10.xБ + 11.xБ + 13.xБ + 14Б + 15Б + 16Б |
//! | 18 | payable: max(0, 9 − 17) |
//! | 19 | negative value: max(0, 17 − 9) (Д2) |
//! | 19.1 | the excess of line 19 over the п. 200¹.3 ПКУ amount at filing (column 3 holds that amount) |
//! | 20, 20.3 | the rest of line 19, within the п. 200¹.3 amount, goes to the next period's tax credit |
//! | 21 | to the next period's tax credit: 19.1 + 20.3 |
//!
//! Rounding (п. 4 розд. III Порядку № 21): every leaf line is rounded half away from zero to whole
//! hryvnias from its sum with kopecks (the volume is not recomputed from the rounded VAT); totals
//! are computed from the rounded lines. The choice of lines 20.1 and 20.2 is kept in the period's
//! return settings (`crate::vat_return::registers::settings`).

mod d2;
pub mod document_credit;
mod figures;
mod first_return;
pub mod line15;
mod month;
pub mod nomenclature;
mod special_export;
mod totals;
mod untaxed;
pub mod write_off;

pub use crate::vat_return::domain::lines::{
    Figures, LINES, Line, adjustment_in_line, adjustment_out_line, customs_line, export_line,
    in_line, leaves, out_line, round, xml_tag,
};
pub use figures::{
    NotObjectOperation, decrease_deadline, decrease_declared_on, exempt_volumes, export_of,
    figures, filing_day, first_period, incoming_adjustments, issued_adjustments,
    not_object_operations, not_object_supplies, payables, reverse_charge_adjustments,
    reverse_charge_credit, supply_figures,
};
pub use month::{
    ClarifiedPeriod, Month, MonthInput, RoutedCorrection, carried_in, carry_into, month, months_of,
    routed_corrections, span_figures, span_figures_but_10_4, span_of,
};
pub use special_export::{Ground, SpecialAdjustment, lines_act, table_1_3};
pub use totals::{Totals, lines_of};
pub use untaxed::untaxed_volumes;

use std::io::Cursor;

use module_sdk_ledger::calendar::{NormCalendar, PaymentCount};
use module_sdk_ledger::core_catalogs::{OrgKind, OrganizationData};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_profile::VatPeriodKind;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::xml::forms::FormCode;
use quick_xml::Writer;
use quick_xml::events::{BytesDecl, BytesText, Event};
use schemars::JsonSchema;
use serde::Serialize;

use crate::invoices::documents::TAX_ADJUSTMENT;
use crate::invoices::documents::TAX_INVOICE;
use crate::invoices::registers::erpn::{self, Submitted};
use crate::model::rates::{money, ua_date};
use crate::rules::{VatNotice, VatReturnNotice};
use crate::vat_return::complaint;
use crate::vat_return::domain::layers::Layer;
use crate::vat_return::domain::lines::{L5, L5_1, L7_2_2, L7_2_3, L10_1, L10_2, L10_3, L14, L15};
use crate::vat_return::queries::filed::{Filed, Revision};
use crate::vat_return::regforms::j0200126;
use crate::vat_return::registers::settings::ReturnSettings;
use crate::vat_return::share_recalc::{self, D5};
use module_sdk_ledger::notice::{Notice, Notices};

/// A line of the return: volume (column A) and VAT (column B), whole hryvnias.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "VatDeclarationLine")]
pub struct DeclLine {
    /// Line code of the form (`1.1`, `9`, `16.1`, `21`).
    pub code: String,
    pub label: String,
    pub base: Amount,
    pub vat: Amount,
    /// XML tags of the columns (`R11GA`, `R11GB`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag_base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag_vat: Option<String>,
    /// The amounts before rounding (leaf lines).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact_base: Option<Amount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact_vat: Option<Amount>,
}

/// The VAT return of a period: a month, or the quarter of a ФОП (п. 202.3 ПКУ), keyed by its last
/// month.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "VatDeclaration")]
pub struct Declaration {
    /// The last month of the reporting period.
    pub period: Period,
    /// The reporting period in words: «березень 2027 року», «I квартал 2027 року».
    pub period_label: String,
    /// The period of the return file in «Регламентована звітність»: the month (`2027-03`) or, for a
    /// ФОП, the quarter (`2027-Q1`, п. 202.3 ПКУ).
    pub report_period: module_sdk_ledger::xml::ReportPeriod,
    /// The dates of the period ([`month::span_of`]).
    #[serde(skip)]
    #[schemars(skip)]
    pub span: module_sdk_ledger::tax_profile::VatReturnPeriod,
    /// The last day of filing: 20 calendar days after a month, 40 after a quarter (пп. 49.18.1,
    /// 49.18.2 ПКУ), moved off a day off (п. 49.20).
    pub filing_deadline: Date,
    /// The last day of payment: 10 calendar days after the deadline of filing (п. 57.1, 203.2
    /// ПКУ).
    pub payment_deadline: Date,
    pub lines: Vec<DeclLine>,
    /// Total liabilities (line 9).
    pub liabilities: Amount,
    /// The period's tax credit: line 17 without the negative value carried in (line 16), as the API
    /// contract of earlier versions defined it.
    pub credit: Amount,
    /// Negative value carried from the previous period (line 16.1).
    pub carried_in: Amount,
    /// VAT payable to the budget (line 18).
    pub payable: Amount,
    /// Negative value carried forward to the next period (line 21).
    pub refundable: Amount,
    /// Negative value of the period (line 19).
    pub negative: Amount,
    /// The amount available for the budget refund: line 20 − line 20.1 (ПКУ п. 200.4 «а», «б»;
    /// Порядок № 21 розд. V п. 5 пп. 3, 4). The return settings show it as the limit of line 20.2.
    pub refund_available: Amount,
    /// The amount of п. 200¹.3 ПКУ (ΣНакл of СЕА ПДВ) at the filing (line 19.1, column 3); zero
    /// when line 19 is empty.
    pub sea_amount: Amount,
    /// Annexes the return needs: `D1` (lines 10.1–10.3, 14, 15 or unregistered invoices), `D2`
    /// (line 19), `D3` (line 20.2), `D4` (line 5: exempt supplies and supplies that are not an
    /// object of VAT), `D5` (the share of ст. 199 ПКУ and its annual recalculation), `D6` (the
    /// month's applications with a complaint under п. 201.10 ПКУ).
    pub annexes: Vec<String>,
    /// Notes for the accountant (excluded adjustments etc.) with catalogue codes: [`Self::remarks`]
    /// as the API returns them.
    pub notes: Notices,
    /// The remarks as notices, for the package of the file
    /// (`module_sdk_ledger::xml::Filled::notice`).
    #[serde(skip)]
    #[schemars(skip)]
    pub remarks: Vec<Notice>,
    /// A plain rendering of the lines (UTF-8, indented) for viewing in the client. The file for
    /// the DPS is built by `regforms.preview` / `regforms.export` (form J0200126) and returned in
    /// `dps` by the use case.
    pub xml: String,
    /// The DPS file preview (`regforms`), filled by the use case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dps: Option<Value>,
    /// The filed revision of the period and the differences of the books from it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filed: Option<FiledInfo>,
    /// The rows of table 1 of Д2.
    pub d2: Vec<Layer>,
    /// The clarifying calculations of the month routed to line 16.2 (table «Дані уточнюючих
    /// розрахунків»).
    pub routed_corrections: Vec<RoutedCorrection>,
    /// The settings of the return (budget refund).
    pub settings: ReturnSettings,
}

/// The base and the VAT of a line among `lines`; a line missing from the return is zero, as the form
/// leaves it blank.
pub fn line_amounts(lines: &[DeclLine], line: &Line) -> (Amount, Amount) {
    match lines.iter().find(|l| l.code == line.as_str()) {
        Some(l) => (l.base, l.vat),
        None => (Amount::ZERO, Amount::ZERO),
    }
}

impl Declaration {
    /// Line by code.
    pub fn line(&self, code: &Line) -> Option<&DeclLine> {
        self.lines.iter().find(|l| l.code == code.as_str())
    }
}

/// A difference of a line between the filed revision and the books.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "VatDeclarationLineDiff")]
pub struct LineDiff {
    pub code: String,
    pub base_before: Amount,
    pub base_after: Amount,
    pub vat_before: Amount,
    pub vat_after: Amount,
    /// The line's change as the banner «Дані за … змінилися після подання» names it: the change of
    /// the «ПДВ» column if it changed (`vatAfter − vatBefore`), otherwise of the base
    /// (`baseAfter − baseBefore`); see [`LineDiff::delta_of`].
    pub delta: Amount,
}

impl LineDiff {
    /// [`LineDiff::delta`] of the columns before and after.
    pub fn delta_of(
        base_before: Amount,
        base_after: Amount,
        vat_before: Amount,
        vat_after: Amount,
    ) -> Amount {
        let vat = vat_after - vat_before;
        if vat.is_zero() {
            base_after - base_before
        } else {
            vat
        }
    }
}

/// The filed revision of the return's period and how the books differ from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "VatFiledInfo")]
pub struct FiledInfo {
    pub source: crate::vat_return::queries::filed::Source,
    pub file_name: String,
    #[schemars(with = "String", extend("enum" = module_sdk_ledger::xml::FORM_STATE_CODES))]
    pub state: module_sdk_ledger::xml::DocState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<Id>,
    pub filed_at: Date,
    pub differs: bool,
    pub diff: Vec<LineDiff>,
}

/// The differences of `lines` from the revision `rev`.
pub fn diff_of(rev: &Revision, lines: &[DeclLine]) -> Result<Vec<LineDiff>> {
    let mut out = Vec::new();
    for l in lines {
        let code = Line::parse(&l.code)
            .map_err(|e| Error::internal(format!("рядок декларації з ПДВ «{}»: {e}", l.code)))?;
        let (b, v) = rev.line(&code);
        let base_after = if l.tag_base.is_some() {
            l.base
        } else {
            Amount::ZERO
        };
        if b != base_after || v != l.vat {
            out.push(LineDiff {
                code: l.code.clone(),
                base_before: b,
                base_after,
                vat_before: v,
                vat_after: l.vat,
                delta: LineDiff::delta_of(b, base_after, v, l.vat),
            });
        }
    }
    Ok(out)
}

/// Builds the return of a period. `sea_amount` replaces the amount of п. 200¹.3 ПКУ computed
/// by the simulated СЕА ПДВ on the filing day.
pub fn build(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
    sea_amount: Option<Amount>,
) -> Result<Declaration> {
    build_with(
        ctx,
        org,
        period,
        &MonthInput {
            sea_amount,
            ..Default::default()
        },
    )
}

/// [`build`] with the month's inputs from outside the books ([`MonthInput`]).
pub fn build_with(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
    input: &MonthInput,
) -> Result<Declaration> {
    let org_item = ctx.catalog_item_of("organization", org)?;
    let filed = Filed::load(ctx, org, None)?;
    let month = month(ctx, org, period, &filed, input)?;
    let t = &month.totals;
    let span = month.span;
    let lines = lines_of(&month.figures, t);
    let breakdown = Breakdown::load(ctx, org, &month)?;
    let annexes = breakdown.annexes(&month);
    let filed_info = match filed.latest(period) {
        Some(rev) => Some(filed_info(rev, &lines)?),
        None => None,
    };
    let kind = org_item.data.read(OrganizationData::F.kind)?;
    let d1_form = if kind == Some(OrgKind::Fop) {
        j0200126::F.d1
    } else {
        j0200126::J.d1
    }
    .as_str();
    let notes = notes_of(ctx, org, &month, breakdown, d1_form, filed_info.as_ref())?;
    let deadlines = span.deadlines(
        &NormCalendar::load(ctx)?,
        PaymentCount::of_policy(&ctx.policy(org, span.to())?)?,
    )?;

    let mut decl = Declaration {
        period,
        period_label: span.label(),
        report_period: match span.kind() {
            VatPeriodKind::Month => module_sdk_ledger::xml::ReportPeriod::month(period),
            VatPeriodKind::Quarter => module_sdk_ledger::xml::ReportPeriod::quarter_of(period),
        },
        span,
        filing_deadline: deadlines.submit,
        payment_deadline: deadlines.pay,
        lines,
        liabilities: t.r9,
        credit: t.credit,
        carried_in: t.r16_1,
        payable: t.r18,
        refundable: t.r21,
        negative: t.r19,
        refund_available: t.refund_available(),
        sea_amount: t.sea,
        annexes,
        notes: notes.iter().cloned().collect(),
        remarks: notes,
        xml: String::new(),
        dps: None,
        filed: filed_info,
        d2: month.layers.clone(),
        routed_corrections: month.routed.clone(),
        settings: month.settings.clone(),
    };
    let f = OrganizationData::F;
    let codes = (
        org_item.data.read_or_default(f.edrpou)?,
        org_item.data.read_or_default(f.ipn)?,
    );
    decl.xml = render_view(&decl, &org_item, &codes)
        .map_err(|e| Error::internal(format!("формування перегляду декларації: {e}")))?;
    Ok(decl)
}

/// What the annexes of a return break down besides the lines of its figures.
struct Breakdown {
    /// The day of the filing (`HFILL`).
    filed_on: Date,
    /// Table 1.1 of Д1: the tax invoices «не зареєстрованих в Єдиному реєстрі податкових накладних
    /// на дату подання декларації» (Порядок № 21, розд. V п. 3 пп. 2, the last paragraph), as of
    /// the filing day itself, not the return deadline: an invoice registered late but before the
    /// filing is not in it, the same state as in the ЄРПН registry.
    unregistered: Vec<Document>,
    /// Table 1.2 of Д1: the increasing adjustments not registered on the same day.
    unregistered_increases: Vec<Document>,
    /// The adjustments of lines 13.1 / 13.2 change them.
    reverse_charge_adjusted: bool,
    /// Д5: the share of ст. 199 ПКУ of the months.
    shares: Vec<D5>,
    /// Д6: the applications with a complaint of п. 201.10 ПКУ dated in the period.
    complaints: bool,
}

impl Breakdown {
    fn load(ctx: &dyn PostingReads, org: &Id, month: &Month) -> Result<Self> {
        // The return is filed today.
        let filed_on = ctx.app().today();
        let mut out = Breakdown {
            filed_on,
            unregistered: Vec::new(),
            unregistered_increases: Vec::new(),
            reverse_charge_adjusted: false,
            shares: Vec::new(),
            complaints: false,
        };
        // The quarter of a ФОП covers its months.
        for p in month::months_of(&month.span) {
            out.unregistered
                .extend(unregistered_invoices(ctx, org, p, filed_on)?);
            out.unregistered_increases
                .extend(unregistered_increases(ctx, org, p, filed_on)?);
            out.reverse_charge_adjusted |= reverse_charge_adjustments(ctx, org, p)?
                .iter()
                .any(|(base, vat)| !round(*base).is_zero() || !round(*vat).is_zero());
            out.shares.extend(share_recalc::d5_of(ctx, org, p)?);
            out.complaints |= !complaint::posted_in(ctx, org, p)?.is_empty();
        }
        Ok(out)
    }

    /// The codes of the annexes the return carries.
    fn annexes(&self, month: &Month) -> Vec<String> {
        let (f, t) = (&month.figures, &month.totals);
        let filled = |line: &Line| {
            let (base, vat) = f.rounded(line);
            !base.is_zero() || !vat.is_zero()
        };
        let volume = |line: &Line| !f.rounded(line).0.is_zero();
        // Д1 breaks down lines 7.2.2, 7.2.3 (table 1.3; Порядок № 21, розд. V п. 3 пп. 8),
        // 10.1–10.3, 14, 15 and the adjustments of lines 13.1 / 13.2: the
        // totals of its table 2.2 «переноситься до рядка 13.1 / 13.2», and the return form marks
        // lines 13.1 and 13.2 with the code of Д1.
        let d1 = [L7_2_2, L7_2_3, L10_1, L10_2, L10_3, L14, L15]
            .iter()
            .any(filled)
            || self.reverse_charge_adjusted
            || !self.unregistered.is_empty()
            || !self.unregistered_increases.is_empty();
        // Д4 breaks down line 5: the exempt supplies (код 903, line 5.1, т. 1.1 / т. 2) and the
        // supplies that are not an object of VAT or are made outside the customs territory
        // (т. 1.2). «Для платників податку, які заповнюють рядок 5 … обов'язковим є подання»
        // (Порядок № 21, розд. V п. 3 пп. 6).
        let d4 = volume(&L5) || volume(&L5_1);
        // Д5 (the share of ст. 199 ПКУ) carries table 1 in December (and in the first period of
        // п. 199.3) and table 2 for the annual recalculation (п. 199.4, 199.5).
        let d5 = self.shares.iter().any(|d5| !d5.is_empty());
        [
            ("D1", d1),
            ("D2", t.r19.is_positive()),
            (
                "D3",
                t.r20_2.is_positive() || month.settings.sea_application().is_some(),
            ),
            ("D4", d4),
            ("D5", d5),
            ("D6", self.complaints),
        ]
        .into_iter()
        .filter(|(_, carried)| *carried)
        .map(|(code, _)| code.to_string())
        .collect()
    }
}

/// The remarks of the return, in the order the form shows them. `d1_form` is the file of Д1 in the
/// package (J0200526 of a legal entity, F0200426 of an individual): the note names the file, not
/// «додаток 1» only, because the package shows its files by code.
fn notes_of(
    ctx: &dyn PostingReads,
    org: &Id,
    month: &Month,
    breakdown: Breakdown,
    d1_form: &'static str,
    filed: Option<&FiledInfo>,
) -> Result<Vec<Notice>> {
    let span = month.span;
    let mut notes: Vec<Notice> = month.figures.notes.clone();
    // For line 15 on a tax invoice whose adjustment can no longer be registered (п. 192.1 абз. 2
    // ПКУ), the note names the invoice and the tax authority's position (тимчасово (б)).
    for p in month::months_of(&span) {
        let credits = line15::return_credit(ctx, org, p)?;
        notes.extend(line15::late_invoice_notes(ctx, org, p, &credits)?);
        notes.extend(line15::former_rule_notes(ctx, org, p)?);
        // One return, one remark: the months of a quarter share the day of the filing.
        if let Some(note) = line15::filing_day_note(ctx, org, p, &credits)?
            && !notes.contains(&note)
        {
            notes.push(note);
        }
    }
    notes.extend(first_return::partial_month_note(ctx, org, &span)?);
    notes.extend(first_return::previous_balance_note(ctx, org, &span)?);
    notes.extend(breakdown.shares.into_iter().flat_map(|d5| d5.notes));
    for d in &breakdown.unregistered {
        notes.push(Notice::new(VatReturnNotice::InvoiceUnregisteredAtFiling, format!(
            "{} від {} не зареєстровано в ЄРПН на дату подання декларації ({}): податкові зобов'язання включено до декларації, ПН наводиться в таблиці 1.1 додатка 1 (Д1, файл {d1_form} у пакеті декларації)",
            d.number,
            ua_date(d.date),
            ua_date(breakdown.filed_on)
        )));
    }
    for d in &breakdown.unregistered_increases {
        notes.push(Notice::new(VatReturnNotice::InvoiceUnregisteredAtFiling, format!(
            "{} від {} не зареєстровано в ЄРПН на дату подання декларації ({}): збільшення податкових зобов'язань включено до декларації, розрахунок наводиться в таблиці 1.2 додатка 1 (Д1, файл {d1_form} у пакеті декларації)",
            d.number,
            ua_date(d.date),
            ua_date(breakdown.filed_on)
        )));
    }
    // Customs VAT from a manual entry has no volume, so column А of line 11.1 falls short by that
    // volume (Порядок № 21, розд. V п. 4 пп. 1: the volumes of imported goods are declared).
    for (id, vat) in
        crate::queries::customs::manual_entries(ctx, org, Some(span.from()), span.to())?
    {
        notes.push(Notice::new(VatReturnNotice::CustomsWithoutDeclaration, format!(
            "Рядок 11.1: ПДВ {} сплачено на митниці без митної декларації ({}), тому обсяг ввезених товарів (графа А) за ним не заповнено. Оформіть митну декларацію на підставі надходження імпортних товарів замість ручної операції (Порядок № 21, розд. V п. 4 пп. 1)",
            money(vat).replace('\u{a0}', " "),
            ctx.repr(&id.to_string())?
        )));
    }
    // A filed return keeps the amount it was filed with.
    if let (Some(sea), None) = (month.sea_by_books, filed) {
        notes.push(Notice::new(
            VatReturnNotice::SeaAmountByBooks,
            sea.text(month.totals.r19, "у «Налаштування декларації»"),
        ));
    }
    let carried = month.totals.r21;
    if !carried.is_zero() {
        notes.push(Notice::new(VatReturnNotice::NegativeValueCarried, format!(
            "Від'ємне значення {} переноситься до складу податкового кредиту наступного періоду (рядок 21)",
            money(carried)
        )));
    }
    notes.extend(refund_notes(month));
    if let Some(first) = filed.and_then(|f| f.diff.first()) {
        notes.push(Notice::new(VatNotice::FiledDiffers, format!(
            "Дані обліку за {} відрізняються від поданої декларації ({}: подано {}, за даними {}). Складіть уточнюючий розрахунок (п. 50.1 ПКУ)",
            span.label(),
            first.code,
            plain(first.vat_before),
            plain(first.vat_after)
        )));
    }
    Ok(notes)
}

/// The latest filed revision of the period against the return by the books as they are now.
fn filed_info(rev: &Revision, lines: &[DeclLine]) -> Result<FiledInfo> {
    let diff = diff_of(rev, lines)?;
    Ok(FiledInfo {
        source: rev.source,
        file_name: rev.submission.file_name.clone(),
        state: rev.submission.state,
        document: rev.document,
        filed_at: rev.submission.d_fill,
        differs: !diff.is_empty(),
        diff,
    })
}

/// A sum in whole hryvnias with plain spaces between the thousands («7 000»).
pub fn plain(a: Amount) -> String {
    let s = money(round(a)).replace('\u{a0}', " ");
    // saturate: an amount without kopecks to drop stays as it is
    s.strip_suffix(",00").map(str::to_string).unwrap_or(s)
}

/// Problems of the budget refund of a month (п. 200.4 ПКУ): errors of the package.
pub fn refund_errors(m: &Month) -> Vec<Notice> {
    let mut out = Vec::new();
    if let Some((asked, available)) = m.totals.refund_excess() {
        out.push(Notice::new(
            VatReturnNotice::RefundAboveAvailable,
            format!(
                "Сума до бюджетного відшкодування (р. 20.2 = {}) більша за від'ємне значення в межах суми за п. 200¹.3 ПКУ за вирахуванням р. 20.1 ({})",
                plain(asked),
                plain(available)
            ),
        ));
    }
    out
}

/// Remarks on the budget refund of a month.
pub fn refund_notes(m: &Month) -> Vec<Notice> {
    let mut out = refund_errors(m);
    if !m.totals.r19.is_positive() && m.settings.refund().is_positive() {
        out.push(Notice::new(
            VatReturnNotice::RefundWithoutNegative,
            "Від'ємного значення немає: бюджетне відшкодування не заявляється (п. 200.4 ПКУ)",
        ));
    }
    if m.layers_incomplete {
        out.push(Notice::new(
            VatReturnNotice::NegativeValueRowsIncomplete,
            "Розшифровку від'ємного значення попереднього періоду в поданому додатку 2 не знайдено повністю: перевірте рядки таблиці 1 додатка 2",
        ));
    }
    out
}

/// The period's issued tax invoices (posted, not deleted) that are not registered in ЄРПН on `on`,
/// the filing day of the return. Their liabilities are declared, and each invoice goes to table 1.1
/// of Д1 (Порядок № 21, розд. V п. 3 пп. 2, the last paragraph: «не зареєстрованих … на дату
/// подання декларації»).
///
/// The table is of the supplies at 20, 7 and 14 % on the customs territory and of the services of a
/// nonresident (the headings of its two parts): an export (types 07, 22) and a tax invoice without
/// VAT are not in it.
pub fn unregistered_invoices(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
    on: Date,
) -> Result<Vec<Document>> {
    use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
    use crate::model::reasons::ReasonType;
    let mut out = Vec::new();
    for d in unregistered(ctx, org, period, on, TAX_INVOICE)? {
        let export = matches!(
            d.header.read(TaxInvoiceHeader::F.reason_type)?,
            Some(ReasonType::Export | ReasonType::ExportSpecial)
        );
        if !export && has_taxed_row(&d)? {
            out.push(d);
        }
    }
    Ok(out)
}

/// The period's issued adjustments that increase the liabilities and are not registered in ЄРПН on
/// `on`: table 1.2 of Д1 (Порядок № 21, розд. V п. 3 пп. 8; the heading of the table). Those of a
/// redundant tax invoice are not in the return.
pub fn unregistered_increases(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
    on: Date,
) -> Result<Vec<Document>> {
    use crate::invoices::documents::tax_adjustment::{is_increase, is_redundant};
    let mut out = Vec::new();
    for d in unregistered(ctx, org, period, on, TAX_ADJUSTMENT)? {
        if is_increase(&d)? && !is_redundant(&d)? {
            out.push(d);
        }
    }
    Ok(out)
}

/// Whether a document has a row at 20, 14 or 7 %.
fn has_taxed_row(doc: &Document) -> Result<bool> {
    use crate::invoices::documents::rows::{InvoiceRow, ROWS};
    for r in doc.rows(ROWS) {
        if r.read(InvoiceRow::F.vat_rate)?
            .is_some_and(module_sdk_ledger::vat::VatRate::is_taxed)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The posted issued documents of the type `doc_type` dated in the period and not registered in
/// ЄРПН by `on`.
fn unregistered(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
    on: Date,
    doc_type: &str,
) -> Result<Vec<Document>> {
    let mut out = Vec::new();
    for d in crate::invoices::registers::erpn::status_lines::issued_documents(
        ctx,
        org,
        period.first_day(),
        period.last_day(),
    )? {
        if d.doc_type != doc_type || !d.is_posted() {
            continue;
        }
        let registered = erpn::submission(ctx, &d.id)?
            .filter(|r| r.status == Submitted::Registered)
            .and_then(|r| r.registered_at)
            .is_some_and(|r| r <= on);
        if !registered {
            out.push(d);
        }
    }
    Ok(out)
}

/// Renders the lines readably for the client's viewer (UTF-8 with indents, the tags of the earlier
/// simplified view). This is not the file for the DPS: `regforms` builds that one (J0200126 with
/// Д1, Д2, Д4) in windows-1251 by the official schema and returns it in `dps`. `codes` are the
/// organization's ЄДРПОУ (РНОКПП) and ІПН (`HTIN`, `HNPDV`).
fn render_view(
    decl: &Declaration,
    org: &CatalogItem,
    codes: &(String, String),
) -> std::io::Result<String> {
    let mut w = Writer::new_with_indent(Cursor::new(Vec::new()), b' ', 2);
    w.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))?;
    w.write_event(Event::Comment(BytesText::new(
        " Перегляд рядків декларації з ПДВ (наказ № 21 у ред. наказу № 400), не для подання до ДПС. Файл J0200126 за XSD формує «Регламентована звітність» (regforms.export) ",
    )))?;
    let period = decl.period;
    w.create_element("DECLAR")
        .with_attribute(("view", "J0200126"))
        .write_inner_content(|w| {
            w.create_element("DECLARBODY").write_inner_content(|w| {
                for (tag, value) in [
                    ("HZY", period.year().to_string()),
                    ("HZM", period.month().to_string()),
                    ("HNAME", org.name.clone()),
                    ("HTIN", codes.0.clone()),
                    ("HNPDV", codes.1.clone()),
                ] {
                    w.create_element(tag)
                        .write_text_content(BytesText::new(&value))?;
                }
                for l in &decl.lines {
                    if !l.base.is_zero() {
                        w.create_element(xml_tag(&l.code, 3).as_str())
                            .write_text_content(BytesText::new(&l.base.to_string()))?;
                    }
                    if !l.vat.is_zero() {
                        w.create_element(xml_tag(&l.code, 4).as_str())
                            .write_text_content(BytesText::new(&l.vat.to_string()))?;
                    }
                }
                Ok(())
            })?;
            Ok(())
        })?;
    let bytes = w.into_inner().into_inner();
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::LineDiff;
    use module_sdk_ledger::kernel::Amount;

    fn a(v: i64) -> Amount {
        Amount::from_int(v)
    }

    /// The change is that of the «ПДВ» column if it changed, otherwise of the base.
    #[test]
    fn the_delta_is_of_the_vat_else_of_the_base() {
        // р. 7.1: база 0 → −5 000, ПДВ 0 → −1 000 — зміна ПДВ
        assert_eq!(LineDiff::delta_of(a(0), a(-5000), a(0), a(-1000)), a(-1000));
        // ПДВ не змінився (рядок бази): база 3 000 → 5 000 — +2 000
        assert_eq!(
            LineDiff::delta_of(a(3000), a(5000), a(600), a(600)),
            a(2000)
        );
    }
}
