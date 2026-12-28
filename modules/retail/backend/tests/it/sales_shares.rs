//! «Роздрібні продажі» and the entries of a Z-report say the same for any rows, discounts, rates
//! and forms of payment. Every report is posted, so `retail.sales_match_ledger` compares the
//! revenue and the VAT of each item; the sums of the forms, of the rows and of the retail excise are
//! compared here.

use module_sdk_ledger::prelude::*;
use proptest::prelude::*;

use crate::common::{Shop, shop, shop_without_vat};

const DAY: &str = "2026-11-10";
const DAY_BEFORE: &str = "2026-11-09";
const FORMS: [&str; 3] = ["CASH", "CARD", "OTHER"];

/// A row: which of the [`Goods`], the quantity, the sum of the checks in kopecks (at a price of its own,
/// so with a discount or above the accounting price), the rate.
type Row = (usize, i64, i64, &'static str);

/// The goods of the store: two without the retail excise and one with it.
type Goods = [Id; 3];

/// The goods with the retail excise among the [`Goods`].
const BEER: usize = 2;

/// A return: its row, whether the goods were sold the same day, the form it was paid out in.
type Back = (Row, bool, usize);

#[derive(Debug, Clone)]
struct Shift {
    vat_payer: bool,
    sales: Vec<Row>,
    returns: Vec<Back>,
    /// The shares of the cash and of the card in what is left, per mille.
    cuts: (i64, i64),
    /// The rounding of the cash, in kopecks.
    rounding: i64,
}

fn row() -> impl Strategy<Value = Row> {
    (
        0usize..3,
        1i64..=5,
        1i64..500_000,
        prop::sample::select(vec!["20", "14", "7"]),
    )
}

fn shift() -> impl Strategy<Value = Shift> {
    (
        any::<bool>(),
        prop::collection::vec(row(), 1..9),
        prop::collection::vec((row(), any::<bool>(), 0usize..3), 0..4),
        (0i64..=1000, 0i64..=1000),
        -50i64..=50,
    )
        .prop_map(|(vat_payer, sales, returns, cuts, rounding)| Shift {
            vat_payer,
            sales,
            returns,
            cuts,
            rounding,
        })
}

fn kopecks(sum: i64) -> Amount {
    Amount::from_scaled(sum)
}

impl Shift {
    fn sold(&self) -> i64 {
        self.sales.iter().map(|row| row.2).sum()
    }

    /// The sales by the forms, before the rounding of the cash.
    fn by_form(&self) -> [i64; 3] {
        let cash = self.sold() * self.cuts.0 / 1000;
        let card = (self.sold() - cash) * self.cuts.1 / 1000;
        [cash, card, self.sold() - cash - card]
    }

    /// The rounding, when some cash is left after it.
    fn rounded(&self) -> i64 {
        if self.by_form()[0] + self.rounding > 0 {
            self.rounding
        } else {
            0
        }
    }

    fn returned(&self, form: usize, same_day: Option<bool>) -> i64 {
        self.returns
            .iter()
            .filter(|(_, today, paid)| *paid == form && same_day.is_none_or(|s| s == *today))
            .map(|(row, _, _)| row.2)
            .sum()
    }

    /// The excise of the beer: 5 % in the sums of the day and of the returns of earlier sales,
    /// each to the kopeck (5 / 105 = 1 / 21, so there are no halves).
    fn excise(&self) -> Amount {
        let returned = |same_day: bool| -> i64 {
            self.returns
                .iter()
                .filter(|(row, today, _)| row.0 == BEER && *today == same_day)
                .map(|(row, _, _)| row.2)
                .sum()
        };
        let sold: i64 = self
            .sales
            .iter()
            .filter(|row| row.0 == BEER)
            .map(|row| row.2)
            .sum();
        let part = |sum: i64| (2 * sum + 21).div_euclid(42);
        kopecks(part(sold - returned(true)) - part(returned(false)))
    }

    fn line(&self, goods: &Goods, row: &Row) -> Value {
        let (item, qty, sum, rate) = *row;
        let mut line = json!({"item": goods[item], "qty": qty, "amount": kopecks(sum)});
        if self.vat_payer {
            line["vatRate"] = json!(rate);
        }
        line
    }

    fn post(&self, shop: &mut Shop, goods: &Goods, parties: &Value) -> Id {
        let sales: Vec<Value> = self.sales.iter().map(|row| self.line(goods, row)).collect();
        let returns: Vec<Value> = self
            .returns
            .iter()
            .map(|(row, today, form)| {
                let mut line = self.line(goods, row);
                line["saleDate"] = json!(if *today { DAY } else { DAY_BEFORE });
                line["paymentForm"] = json!(FORMS[*form]);
                line
            })
            .collect();
        let [cash, card, other] = self.by_form();
        let mut header = parties.clone();
        for (field, sum) in [
            ("salesCash", cash + self.rounded()),
            ("salesCard", card),
            ("salesOther", other),
            ("salesRounding", self.rounded()),
            ("returnsCash", self.returned(0, None)),
            ("returnsCard", self.returned(1, None)),
            ("returnsOther", self.returned(2, None)),
        ] {
            header[field] = json!(kopecks(sum));
        }
        shop.z(
            DAY,
            "2",
            header,
            json!({"goods": sales, "returns": returns}),
        )
    }
}

/// The service that takes the other form of payment.
fn parties(shop: &mut Shop) -> Value {
    let agent = shop
        .t
        .catalog("counterparty", "Служба доставки", json!({"kind": "LEGAL"}));
    let contract = shop.t.catalog(
        "contract",
        "Договір про доставку",
        json!({"counterparty": agent, "org": shop.org, "kind": "OTHER"}),
    );
    json!({"agent": agent, "agentContract": contract})
}

/// A store with goods and with the money of the day before, so that any return is covered.
fn open(shop: &mut Shop) -> Goods {
    let unit = shop.t.unit("pcs");
    let beer = shop.t.catalog(
        "item",
        "Пиво",
        json!({"kind": "GOODS", "unit": unit, "vatRate": "20", "uktzed": "2203000100"}),
    );
    let goods = [shop.kettle, shop.cup, beer];

    shop.open(&goods.map(|item| (item, 1000, "900", "500000")));
    let sold = goods.map(|item| json!({"item": item, "qty": 20, "amount": "18000"}));
    shop.z(
        DAY_BEFORE,
        "1",
        json!({"salesCash": "54000"}),
        json!({"goods": sold}),
    );
    goods
}

/// Σ of the entries between a debit and a credit account.
fn booked(entries: &[(String, String, Amount)], dr: &str, cr: &str) -> Amount {
    entries
        .iter()
        .filter(|(d, c, _)| d == dr && c == cr)
        .map(|(_, _, amount)| *amount)
        .sum()
}

/// The sum of a resource in the register: the sales less the returns.
fn net(shop: &Shop, z: Id, register: &str, resource: &str) -> Amount {
    shop.moved(z, register, &[resource])
        .into_iter()
        .map(|(_, sign, _, sums)| if sign > 0 { sums[0] } else { -sums[0] })
        .sum()
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(48),
        ..ProptestConfig::default()
    })]

    #[test]
    fn the_register_the_entries_and_the_payments_agree_to_the_kopeck(shift in shift()) {
        let mut shop = if shift.vat_payer { shop() } else { shop_without_vat() };
        let goods = open(&mut shop);
        let parties = parties(&mut shop);

        let z = shift.post(&mut shop, &goods, &parties);

        let entries = shop.entries(z);
        let gross = net(&shop, z, "retail.sales", "gross");
        let vat = net(&shop, z, "retail.sales", "vat");
        let excise = net(&shop, z, "retail.excise", "excise");

        // The rows: their revenue in the register.
        let returned: i64 = shift.returns.iter().map(|(row, _, _)| row.2).sum();
        prop_assert_eq!(gross, kopecks(shift.sold() - returned));

        // The forms: the money of the entries, the rounded off part of the cash on 949.
        let forms = shift.by_form();
        let not_received = kopecks((-shift.rounded()).max(0));
        prop_assert_eq!(booked(&entries, "949", "702"), not_received);
        for (form, account) in ["308", "333", "377"].into_iter().enumerate() {
            let due = kopecks(forms[form] - shift.returned(form, Some(true)));
            let received = if form == 0 { due - not_received } else { due };
            prop_assert_eq!(booked(&entries, account, "702"), received, "{}", account);
            prop_assert_eq!(
                booked(&entries, "704", account),
                kopecks(shift.returned(form, Some(false)))
            );
        }

        // The VAT and the retail excise.
        let budget = booked(&entries, "702", "641")
            - booked(&entries, "641", "704")
            - booked(&entries, "643", "704");
        prop_assert_eq!(vat + excise, budget);
        prop_assert_eq!(excise, shift.excise());
    }
}
