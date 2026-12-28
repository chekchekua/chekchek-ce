//! Report `vat.control`: the control ratios by contract (first event, tax invoices, 643).

use std::collections::BTreeMap;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::PeriodParams;
use module_sdk_ledger::report::{ColumnKey, period_subtitle, std_params};
use module_sdk_ledger::typed::{FieldSet, ReportParams};
use module_sdk_ledger::vat::Kind643;

use crate::control::queries::ratios::{self as control, ContractControl, key_label};
use crate::invoices::queries::first_event::ContractKey;

pub struct ControlReport;

const CONTRACT: ColumnKey<String> = ColumnKey::flow("contract");
const SHIPMENTS: ColumnKey<Amount> = ColumnKey::flow("shipments");
const PAYMENTS: ColumnKey<Amount> = ColumnKey::flow("payments");
const FIRST_EVENT: ColumnKey<Amount> = ColumnKey::flow("firstEvent");
const ISSUED: ColumnKey<Amount> = ColumnKey::flow("issued");
const DIFFERENCE: ColumnKey<Amount> = ColumnKey::flow("difference");
const DECREASE: ColumnKey<Amount> = ColumnKey::flow("decrease");
const DECREASED: ColumnKey<Amount> = ColumnKey::flow("decreased");
// The balances at the end of the range: states, shown at zero too.
const VAT643: ColumnKey<Amount> = ColumnKey::state("vat643");
// The balance of 643 by «Вид залишку ПДВ»; «не визначено» appears only in an upgraded database.
const VAT643_ADVANCE: ColumnKey<Amount> = ColumnKey::state("vat643Advance");
const VAT643_PENDING: ColumnKey<Amount> = ColumnKey::state("vat643PendingAdjustment");
const VAT643_CONSIGNMENT: ColumnKey<Amount> = ColumnKey::state("vat643Consignment");
const VAT643_UNDEFINED: ColumnKey<Amount> = ColumnKey::state("vat643Undefined");
const AWAITING_BUYER: ColumnKey<Amount> = ColumnKey::state("awaitingBuyer");
const EXPECTED643: ColumnKey<Amount> = ColumnKey::state("expected643");

/// The columns of amounts, in the order of the report, with what they show of a contract.
type AmountColumn = (&'static ColumnKey<Amount>, fn(&ContractControl) -> Amount);
const AMOUNTS: &[AmountColumn] = &[
    (&SHIPMENTS, |c| c.shipments),
    (&PAYMENTS, |c| c.payments),
    (&FIRST_EVENT, |c| c.required),
    (&ISSUED, |c| c.issued),
    (&DIFFERENCE, ContractControl::issue_difference),
    (&DECREASE, |c| c.required_decrease),
    (&DECREASED, |c| c.decreased),
    (&VAT643, |c| c.vat643),
    (&VAT643_ADVANCE, |c| {
        c.vat643_kinds[Kind643::Advance.index()]
    }),
    (&VAT643_PENDING, |c| {
        c.vat643_kinds[Kind643::PendingAdjustment.index()]
    }),
    (&VAT643_CONSIGNMENT, |c| {
        c.vat643_kinds[Kind643::Consignment.index()]
    }),
    (&VAT643_UNDEFINED, |c| {
        c.vat643_kinds[Kind643::Undefined.index()]
    }),
    (&AWAITING_BUYER, |c| c.awaiting_buyer),
    (&EXPECTED643, |c| c.expected643),
];

impl Report for ControlReport {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(
            "vat.control",
            "Контроль ПДВ: перша подія і податкові накладні",
        )
        .params(PeriodParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = PeriodParams::from_params(params)?;
        let org = p.org();
        let (from, to) = p.range()?;
        let mut r = ReportResult::new(
            "Контроль ПДВ: перша подія і податкові накладні",
            period_subtitle(from, to),
            vec![
                CONTRACT.column("Контрагент / договір"),
                SHIPMENTS.column("Відвантажено (з ПДВ)"),
                PAYMENTS.column("Оплачено"),
                FIRST_EVENT.column("Перша подія"),
                ISSUED.column("Складено ПН"),
                DIFFERENCE.column("Різниця"),
                DECREASE.column("Зменшення першої події"),
                DECREASED.column("Складено РК (зменшення)"),
                VAT643.column("Сальдо 643"),
                VAT643_ADVANCE.column("643: ПДВ авансу"),
                VAT643_PENDING.column("643: зменшення, що чекає реєстрації РК"),
                VAT643_CONSIGNMENT.column("643: товари в комісіонера"),
                VAT643_UNDEFINED.column("643: не визначено"),
                AWAITING_BUYER.column("РК без реєстрації"),
                EXPECTED643.column(
                    "Очікуване сальдо 643 (аванси + зменшення без зареєстрованого РК + товари в комісіонера)",
                ),
            ],
        );
        let mut sums = vec![Amount::ZERO; AMOUNTS.len()];
        for c in controls_of_range(ctx, &org, from, to)? {
            for (sum, (_, amount)) in sums.iter_mut().zip(AMOUNTS) {
                *sum += amount(&c);
            }
            r.rows.push(contract_row(ctx, &org, from, to, &c)?);
        }
        for ((column, _), sum) in AMOUNTS.iter().zip(sums) {
            r.totals.put(column.key(), sum);
        }
        Ok(r)
    }
}

/// The control figures of the months of a range by contract; the contracts without any figure are
/// left out.
fn controls_of_range(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<ContractControl>> {
    let blank = |key: ContractKey| ContractControl {
        key,
        ..Default::default()
    };
    let mut by_key: BTreeMap<ContractKey, ContractControl> = BTreeMap::new();
    for period in Period::of(from).through(Period::of(to)) {
        for c in control::compute(ctx, org, period)? {
            let e = by_key.entry(c.key).or_insert_with(|| blank(c.key));
            e.shipments += c.shipments;
            e.payments += c.payments;
            e.required += c.required;
            e.issued += c.issued;
            e.required_decrease += c.required_decrease;
            e.decreased += c.decreased;
            // Balances are taken at the end of the range.
            e.vat643 = c.vat643;
            e.awaiting_buyer = c.awaiting_buyer;
            e.awaiting_registration = c.awaiting_registration;
            e.expected643 = c.expected643;
            e.vat643_kinds = c.vat643_kinds;
            e.expected643_kinds = c.expected643_kinds;
        }
    }
    Ok(by_key
        .into_values()
        .filter(|c| *c != blank(c.key))
        .collect())
}

/// The row of a contract with the reports its cells open.
fn contract_row(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
    c: &ContractControl,
) -> Result<ReportRow> {
    let ContractKey {
        counterparty,
        contract,
    } = c.key;
    let params = |extra: Value| std_params(org, from, to, extra);
    let first_event = Drill::report(
        "vat.first_event",
        params(json!({"counterparty": counterparty, "contract": contract})),
    );
    let issued = Drill::report(
        "vat.register_out",
        params(json!({"counterparty": counterparty})),
    );
    let account = module_sdk_ledger::acc::TAX_LIABILITIES.code();
    let card = Drill::report(
        "account_card",
        params(json!({"account": account, "sub1": counterparty, "sub2": contract})),
    );
    let style = if c.is_ok() {
        RowStyle::Normal
    } else {
        RowStyle::Group
    };
    let mut row = ReportRow::new(0)
        .style(style)
        .put(&CONTRACT, &key_label(ctx, c.key)?);
    for (column, amount) in AMOUNTS {
        row = row.put(column, &amount(c));
    }
    Ok(row
        .drill_cells(
            &[
                SHIPMENTS.key(),
                PAYMENTS.key(),
                FIRST_EVENT.key(),
                DECREASE.key(),
            ],
            &first_event,
        )
        .drill_cells(&[ISSUED.key(), DECREASED.key(), DIFFERENCE.key()], &issued)
        .drill_cells(
            &[
                VAT643.key(),
                VAT643_ADVANCE.key(),
                VAT643_PENDING.key(),
                VAT643_CONSIGNMENT.key(),
                VAT643_UNDEFINED.key(),
                EXPECTED643.key(),
            ],
            &card,
        ))
}
