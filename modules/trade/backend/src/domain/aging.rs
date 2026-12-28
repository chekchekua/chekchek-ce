//! Aging of a contract's debt for the report «Стан розрахунків з контрагентами» (`settlements`):
//! the portions of the debt by the documents that created it and their overdue-day buckets, without
//! `ctx`. The covering rules (the oldest debt is paid first) are the aging of the core
//! (`module_sdk_ledger::settlements::aging`).

use std::collections::HashMap;

use module_sdk_ledger::kernel::{CurAmount, Days};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::aging;
use module_sdk_ledger::settlements::opening_debts::Due;

/// An aging bucket: its key (the column key), its label and its overdue days `from..=to`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bucket {
    pub key: String,
    pub label: String,
    pub from: i64,
    pub to: i64,
}

/// Builds the aging buckets from the upper bounds of the overdue-day intervals, in ascending order
/// (the setting `trade.aging_intervals_days`; the law names no intervals, П(С)БО 10 п. 9 says «за
/// строками непогашення»): «Не прострочено», one bucket per bound (key `overdue<bound>`,
/// «Прострочено <from>–<bound> днів») and «Прострочено понад <last> днів» (`overdueMore`). The
/// default 30 / 60 / 90 gives the columns the report has always had.
pub fn buckets(bounds: &[Days]) -> Vec<Bucket> {
    let mut out = vec![Bucket {
        key: "notDue".into(),
        label: "Не прострочено".into(),
        from: i64::MIN,
        to: 0,
    }];
    let mut from = 1;
    for b in bounds {
        let to = b.get();
        out.push(Bucket {
            key: format!("overdue{to}"),
            label: format!("Прострочено {from}–{to} днів"),
            from,
            to,
        });
        from = to + 1;
    }
    out.push(Bucket {
        key: "overdueMore".into(),
        label: format!("Прострочено понад {} днів", from - 1),
        from,
        to: i64::MAX,
    });
    out
}

/// A portion of debt that is due on a date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DebtPortion {
    /// The day it is due; of a debt with an unknown term, the day it was known to be there.
    pub due: Date,
    /// Nobody entered the term of an opening debt: it is neither overdue by a known number of days
    /// nor «не прострочено».
    pub undated: bool,
    pub amount: Amount,
}

impl DebtPortion {
    fn new(due: Due, amount: Amount) -> Self {
        let (due, undated) = match due {
            Due::On(due) => (due, false),
            Due::Unknown { since } => (since, true),
        };
        DebtPortion {
            due,
            undated,
            amount,
        }
    }
}

/// Splits a debt into portions by the documents that created it, newest first, assuming that
/// payments cover the oldest debts first (FIFO; the aging of the core,
/// `module_sdk_ledger::settlements::aging::cover_latest`). `increases` are the `(moment, amount,
/// due)` of the debt-increasing movements; a debt older than the recorded increases (incomplete
/// data) is due with the oldest known document.
pub fn age_debt(debt: Amount, increases: Vec<(Moment, Amount, Due)>) -> Vec<DebtPortion> {
    aging::cover_latest(debt, increases, Due::On(Date::MIN))
        .into_iter()
        .map(|(due, amount)| DebtPortion::new(due, amount))
        .collect()
}

/// Ages the debt of one contract by its increases.
///
/// A foreign-currency debt is a monetary item: its hryvnia balance is the currency balance at the
/// rate of the last revaluation or payment (П(С)БО 21 п. 7). The month-end revaluation and the
/// exchange difference of a payment change only the hryvnias (currency amount 0) and are not new
/// debts with their own due date. Such a debt is therefore aged by its currency amount (the
/// documents' currency amounts, oldest paid first), and the hryvnia balance is split between the
/// portions in proportion to their currency (П(С)БО 10 п. 8;
/// `module_sdk_ledger::settlements::aging::cover_latest_in_currency`).
pub fn age_contract_debt(
    debt_uah: Amount,
    debt_cur: Option<CurAmount>,
    increases: Vec<Increase>,
) -> Result<Vec<DebtPortion>> {
    let debt_cur = match debt_cur {
        Some(c) if c.amount().is_positive() && debt_uah.is_positive() => c,
        _ => {
            let uah = increases
                .into_iter()
                .map(|i| (i.moment, i.uah, i.due))
                .collect();
            return Ok(age_debt(debt_uah, uah));
        }
    };
    let by_cur = increases
        .into_iter()
        .map(|i| (i.moment, i.cur.amount(), i.due))
        .collect();
    Ok(
        aging::cover_latest_in_currency(debt_uah, debt_cur, by_cur, Due::On(Date::MIN))?
            .into_iter()
            .map(|(due, amount)| DebtPortion::new(due, amount))
            .collect(),
    )
}

/// The document that a debt decrease belongs to. A return (`customer_return.sale`,
/// `supplier_return.receipt`) or a price decrease (`sales_adjustment.sale`) lowers the price
/// obligation of the delivery it was made from, not the oldest debt of the contract (ЦКУ ст. 678,
/// 692: the obligation to pay is that of the delivery; П(С)БО 10 п. 8: the age of the unpaid part
/// of that delivery). Payments and offsets have no base document: they cover the oldest debt first.
pub fn decrease_base(doc: &Document) -> Result<Option<Id>> {
    use crate::documents::codes::{CUSTOMER_RETURN, SALES_ADJUSTMENT, SUPPLIER_RETURN};
    use crate::documents::customer_return::CustomerReturnHeader;
    use crate::documents::sales_adjustment::SalesAdjustmentHeader;
    use crate::documents::supplier_return::SupplierReturnHeader;
    use module_sdk_ledger::typed::TypedRow;
    // The field read by its type: a damaged stored value is an error named by the label of the
    // field («Реалізація», «Надходження»), not by its key.
    Ok(match doc.doc_type.as_str() {
        CUSTOMER_RETURN => doc
            .header
            .read(CustomerReturnHeader::F.sale)?
            .map(|l| l.id()),
        SALES_ADJUSTMENT => doc
            .header
            .read(SalesAdjustmentHeader::F.sale)?
            .map(|l| l.id()),
        SUPPLIER_RETURN => doc
            .header
            .read(SupplierReturnHeader::F.receipt)?
            .map(|l| l.id()),
        _ => None,
    })
}

/// A debt increase of a contract: the document that made it, its amounts and when it is due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Increase {
    pub recorder: Id,
    /// When the debt arose: the order in which payments cover the debts.
    pub moment: Moment,
    pub uah: Amount,
    /// The amount in the currency of the contract.
    pub cur: CurAmount,
    pub due: Due,
}

/// What the decreases take off one delivery, in hryvnias and in the currency of the contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decrease {
    pub uah: Amount,
    pub cur: CurAmount,
}

/// Lowers each increase by the decreases that belong to its recorder (returns and price
/// decreases of that delivery, see [`decrease_base`]), never below zero. `linked` has the decreases
/// by the recorder they were made against. The result is in the order of the moments.
pub fn net_of_linked_decreases(
    mut increases: Vec<Increase>,
    linked: &HashMap<Id, Decrease>,
) -> Vec<Increase> {
    let mut left = linked.clone();
    increases.sort_by_key(|i| i.moment);
    for increase in &mut increases {
        if let Some(left) = left.get_mut(&increase.recorder) {
            let uah = increase.uah.max_of(Amount::ZERO).min_of(left.uah);
            increase.uah -= uah;
            left.uah -= uah;
            let cur = increase.cur.amount().max_of(Amount::ZERO);
            let cur = cur.min_of(left.cur.amount());
            increase.cur = less(increase.cur, cur);
            left.cur = less(left.cur, cur);
        }
    }
    increases
}

/// The amount in a currency less `part` of it.
fn less(from: CurAmount, part: Amount) -> CurAmount {
    CurAmount::new(from.amount() - part, from.currency())
}

/// The key of the bucket in `buckets` ([`buckets`]) that a debt portion due on `due` falls into on
/// a report date; the buckets cover any number of days, and the last one is open-ended.
pub fn bucket(buckets: &[Bucket], on: Date, due: Date) -> &str {
    let overdue = (on - due).num_days();
    match buckets
        .iter()
        .find(|b| overdue >= b.from && overdue <= b.to)
        .or(buckets.last())
    {
        Some(b) => &b.key,
        None => "overdueMore",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use module_sdk_ledger::testing::{amount, date};

    fn on(day: &str) -> Due {
        Due::On(date(day))
    }

    #[test]
    fn debt_is_aged_newest_first() {
        let m = |d: &str, s: i64| Moment::new(date(d), s);
        // Three shipments 100, 200, 300; debt 350 → 300 (newest) + 50 of the 200.
        let portions = age_debt(
            amount("350"),
            vec![
                (m("2026-01-10", 1), amount("100"), on("2026-01-20")),
                (m("2026-02-10", 2), amount("200"), on("2026-02-20")),
                (m("2026-03-10", 3), amount("300"), on("2026-03-20")),
            ],
        );
        assert_eq!(
            portions,
            vec![
                DebtPortion {
                    due: date("2026-03-20"),
                    undated: false,
                    amount: amount("300")
                },
                DebtPortion {
                    due: date("2026-02-20"),
                    undated: false,
                    amount: amount("50")
                },
            ]
        );
        assert!(age_debt(Amount::ZERO, vec![]).is_empty());
        // Debt without recorded increases is kept in full.
        let p = age_debt(amount("10"), vec![]);
        assert_eq!(p[0].amount, amount("10"));
    }

    #[test]
    fn currency_debt_is_aged_by_its_currency_amount() {
        let usd = |sum: Amount| CurAmount::new(sum, module_sdk_ledger::kernel::Currency::USD);
        let m = |d: &str, s: i64| Moment::new(date(d), s);
        // 2 000 USD sold 20.01 (83 000.00), revalued +600 on 31.01, 1 200 USD paid with a
        // difference +240, 3 000 USD sold 15.02 (124 800.00), revalued −920: 3 800 USD =
        // 157 320.00 → 800 USD of the first sale and 3 000 USD of the second, at 41.40
        let increases = vec![
            Increase {
                recorder: Id::new(),
                moment: m("2026-01-20", 1),
                uah: amount("206600"),
                cur: usd(amount("5000")),
                due: on("2026-02-19"),
            },
            Increase {
                recorder: Id::new(),
                moment: m("2026-01-31", 2),
                uah: amount("600"),
                cur: usd(Amount::ZERO),
                due: on("2026-03-02"),
            },
            Increase {
                recorder: Id::new(),
                moment: m("2026-02-05", 3),
                uah: amount("240"),
                cur: usd(Amount::ZERO),
                due: on("2026-03-07"),
            },
            Increase {
                recorder: Id::new(),
                moment: m("2026-02-15", 4),
                uah: amount("124800"),
                cur: usd(amount("3000")),
                due: on("2026-03-17"),
            },
        ];
        let portions = age_contract_debt(
            amount("157320"),
            Some(CurAmount::new(
                amount("3800"),
                module_sdk_ledger::kernel::Currency::USD,
            )),
            increases.clone(),
        )
        .unwrap();
        assert_eq!(
            portions,
            vec![
                DebtPortion {
                    due: date("2026-03-17"),
                    undated: false,
                    amount: amount("124200")
                },
                DebtPortion {
                    due: date("2026-02-19"),
                    undated: false,
                    amount: amount("33120")
                },
            ]
        );
        // A hryvnia contract keeps the hryvnia aging.
        let uah = age_contract_debt(amount("1000"), None, increases).unwrap();
        assert_eq!(uah[0].amount, amount("1000"));
        assert_eq!(uah[0].due, date("2026-03-17"));
    }

    #[test]
    fn a_return_lowers_the_delivery_it_was_made_from() {
        let m = |d: &str, s: i64| Moment::new(date(d), s);
        let lowered = |sum: &str| Decrease {
            uah: amount(sum),
            cur: CurAmount::uah(amount(sum)),
        };
        // customer-uah-contracts-four-months on 28.02: sale 12.01 10 000 (due 27.01), sale
        // 10.02 3 000 (due 25.02), payments 6 000 + 1 500, return 500 against the 10.02 sale →
        // debt 5 000 = 2 500 of the 10.02 sale + 2 500 of the 12.01 sale
        let (s12, s10) = (Id::new(), Id::new());
        let increases = vec![
            Increase {
                recorder: s10,
                moment: m("2026-02-10", 2),
                uah: amount("3000"),
                cur: CurAmount::uah(amount("3000")),
                due: on("2026-02-25"),
            },
            Increase {
                recorder: s12,
                moment: m("2026-01-12", 1),
                uah: amount("10000"),
                cur: CurAmount::uah(amount("10000")),
                due: on("2026-01-27"),
            },
        ];
        let linked = HashMap::from([(s10, lowered("500"))]);
        let net = net_of_linked_decreases(increases.clone(), &linked);
        let portions = age_contract_debt(amount("5000"), None, net).unwrap();
        assert_eq!(
            portions,
            vec![
                DebtPortion {
                    due: date("2026-02-25"),
                    undated: false,
                    amount: amount("2500")
                },
                DebtPortion {
                    due: date("2026-01-27"),
                    undated: false,
                    amount: amount("2500")
                },
            ]
        );
        // A return without a base document (or of an unknown delivery) is not linked, so it is
        // applied FIFO, like a payment.
        let fifo = net_of_linked_decreases(increases.clone(), &HashMap::new());
        let p = age_contract_debt(amount("5000"), None, fifo).unwrap();
        assert_eq!(p[0].amount, amount("3000"));
        // A return larger than its delivery never makes the delivery negative.
        let big = HashMap::from([(s10, lowered("3500"))]);
        let net = net_of_linked_decreases(increases, &big);
        assert!(
            net.iter()
                .all(|i| !i.uah.is_negative() && !i.cur.amount().is_negative())
        );
        assert_eq!(
            net.iter().find(|i| i.due == on("2026-02-25")).unwrap().uah,
            Amount::ZERO
        );
    }

    #[test]
    fn buckets_by_overdue_days() {
        let b = buckets(&[Days::new(30), Days::new(60), Days::new(90)]);
        let labels: Vec<(&str, &str)> = b
            .iter()
            .map(|x| (x.key.as_str(), x.label.as_str()))
            .collect();
        assert_eq!(
            labels,
            vec![
                ("notDue", "Не прострочено"),
                ("overdue30", "Прострочено 1–30 днів"),
                ("overdue60", "Прострочено 31–60 днів"),
                ("overdue90", "Прострочено 61–90 днів"),
                ("overdueMore", "Прострочено понад 90 днів"),
            ]
        );
        let on = date("2026-03-31");
        let bucket = |due| bucket(&b, on, due);
        assert_eq!(bucket(date("2026-04-10")), "notDue");
        assert_eq!(bucket(on), "notDue");
        assert_eq!(bucket(date("2026-03-30")), "overdue30");
        assert_eq!(bucket(date("2026-03-01")), "overdue30"); // 30 days
        assert_eq!(bucket(date("2026-02-28")), "overdue60"); // 31 days
        assert_eq!(bucket(date("2026-01-30")), "overdue60"); // 60 days
        assert_eq!(bucket(date("2026-01-29")), "overdue90"); // 61 days
        assert_eq!(bucket(date("2025-12-31")), "overdue90"); // 90 days
        assert_eq!(bucket(date("2025-12-30")), "overdueMore"); // 91 days
        let two = buckets(&[Days::new(45), Days::new(180)]);
        assert_eq!(two[2].label, "Прострочено 46–180 днів");
        assert_eq!(two[3].label, "Прострочено понад 180 днів");
        assert_eq!(super::bucket(&two, on, date("2025-12-31")), "overdue180");
    }
}
