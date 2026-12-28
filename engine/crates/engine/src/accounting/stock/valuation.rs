//! The valuation protocol of any valued register: what a document asks the provider of the costing
//! protocol to value. That is an issue at cost, a transfer whose batches move to another place (of
//! the same or of another valued register), or a receipt valued by the issues of the same document
//! (the products of processing). `set.value(v)` stores the requests ([`super::CostingRequest`]);
//! the calculator [`super::COSTING`] of the provider writes the movements of the registers and the
//! entries at cost, and writes them again whenever an earlier movement changes (НП(С)БО 9 п. 16).
//!
//! ```ignore
//! let agent = StockPlace::of(STOCK_AT_AGENTS, [cp, contract, "COMMISSION"], "283");
//! // Дт 283 Кт 281: the layers of the warehouse move to the commission agent
//! set.value(&chart, Valuation::Transfer { from: StockPlace::stock(wh, "281"), to: agent, item,
//!     qty, content: "Передача на комісію".into(), line: 1 });
//! // Дт 902 Кт 283: the cost of the goods the agent sold
//! set.value(&chart, Valuation::Issue { from: agent, item, qty,
//!     dr: GlSide::new("902").sub("item", item), content: "Собівартість".into(), line: 1 });
//! ```

use kernel::{Amount, Id, Qty};
use serde_json::{Value, json};

use super::costing::BATCH;
use super::register::STOCK;
use super::target::{LessAttr, PlaceAttr, ReceiveAttr, SplitAttr, SplitIntoAttr};
use crate::platform::document::{CostingRequest, Loc, MovementSet};
use crate::platform::ledger::accounts::Chart;

/// Attribute of a transfer request to the place of another valued register (or another place
/// of the same one): `{"register": "...", "location": [...]}`. A transfer of `stock` between
/// warehouses keeps the short form `"transferTo": "<warehouse>"` ([`super::TRANSFER_TO`]).
pub use super::costing::TRANSFER_TO;
/// Attribute of an issue whose cost is received as another item by the same document (the products
/// of processing): `{"register", "location", "item", "qty", "plus"}`, that is the place, the
/// product, the quantity this issue brings in (zero on the second and later issues of one product)
/// and the amount the document adds to the receipt (the services of the processor).
pub const RECEIVE_AS: &str = "receiveAs";
/// Attribute of an issue received as another item ([`RECEIVE_AS`]): the returnable waste valued at
/// a fixed amount, which the product does not take
/// (`[{"register", "location", "item", "qty", "amount", "account"}]`).
pub const LESS: &str = "less";

/// Attribute of an issue whose cost several items of the same document share by weights (the parts of
/// a kit taken apart): `{"parts": [{"register", "location", "item", "qty", "weight", "account"}],
/// "asIn"}`. `asIn` is the document that put the parts together ([`super::SplitSpec::as_in`]).
pub const SPLIT_INTO: &str = "splitInto";

/// A place of a valued register with the account that keeps it: the warehouse of `stock` on a
/// stock account, a commission agent on 283, a processor on 206.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockPlace {
    pub register: &'static str,
    pub location: Loc,
    /// The account of the place (credited for an issue, debited for a receipt).
    pub account: String,
}

impl StockPlace {
    /// A `stock` warehouse kept on `account` (281, 201, 26 …).
    pub fn stock(warehouse: Id, account: &str) -> Self {
        StockPlace {
            register: STOCK,
            location: Loc::one(warehouse),
            account: account.to_string(),
        }
    }

    /// A place of any valued register: its location values in the order of the register.
    pub fn of<I, S>(register: &'static str, location: I, account: &str) -> Self
    where
        I: IntoIterator<Item = S>,
        S: ToString,
    {
        StockPlace {
            register,
            location: Loc::of(location),
            account: account.to_string(),
        }
    }

    fn target(&self) -> Value {
        PlaceAttr::of_place(self).value()
    }
}

/// The debit side of an issue at cost: the account and its subconto by kind. Positions follow the
/// chart at the time of the request, as for an entry, and kinds the account does not have are
/// ignored (`GlEntry::dr_by_kind`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GlSide {
    pub account: String,
    pub subs: Vec<(String, Id)>,
}

impl GlSide {
    pub fn new(account: &str) -> Self {
        GlSide {
            account: account.to_string(),
            subs: Vec::new(),
        }
    }

    /// A subconto of kind `kind`.
    pub fn sub(mut self, kind: &str, value: Id) -> Self {
        self.subs.push((kind.to_string(), value));
        self
    }
}

/// An issue of a receipt valued by issues ([`Valuation::ReceiptOfIssues`]): what is issued and the
/// returnable waste it yields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub from: StockPlace,
    pub item: Id,
    pub qty: Qty,
    pub less: Vec<Less>,
    /// The line of the request (the row of the document, 1-based; 0 means the next line).
    pub line: i64,
}

/// The returnable waste of an issue (МР № 2 п. 2.13: at the price of possible use): received at a
/// fixed amount on a separate place and account; the product takes the cost of the issue without
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Less {
    pub to: StockPlace,
    pub item: Id,
    pub qty: Qty,
    pub amount: Amount,
}

/// A part received from an issue that is split ([`Valuation::Split`]). Its weight gives its share of
/// the cost, unless the split takes the costs from the document that put the parts together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub to: StockPlace,
    pub item: Id,
    pub qty: Qty,
    pub weight: Amount,
}

/// What a document asks the provider of the costing protocol to value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Valuation {
    /// An issue of `qty` of `item` from a place at cost: Дт `dr` Кт the account of the place.
    Issue {
        from: StockPlace,
        item: Id,
        qty: Qty,
        dr: GlSide,
        content: String,
        /// The line of the request (the row of the document, 1-based; 0 means the next line).
        line: i64,
    },
    /// The layers of `qty` of `item` move from one place to another with their batches, their
    /// arrival at the enterprise and their amounts (НП(С)БО 9 п. 20): Дт the account of `to`
    /// Кт the account of `from`.
    Transfer {
        from: StockPlace,
        to: StockPlace,
        item: Id,
        qty: Qty,
        content: String,
        /// The line of the request (the row of the document, 1-based; 0 means the next line).
        line: i64,
    },
    /// A receipt of `qty` of `item` at a place, valued by the issues `inputs` of the same document
    /// (the products of processing, Інструкція № 291, субрах. 206): the cost of the inputs without
    /// their returnable waste, plus the `plus` that the document adds (the services of the
    /// processor, posted by the document itself). There is one request per input, Дт the account of
    /// `to` Кт the account of the input, and the batch of the receipt is the document.
    ReceiptOfIssues {
        to: StockPlace,
        item: Id,
        qty: Qty,
        plus: Amount,
        inputs: Vec<Input>,
        content: String,
    },
    /// An issue of `qty` of `item` whose cost the `parts` received by the same document share (a kit
    /// taken apart): Дт the account of the part Кт the account of `from`. The parts share the cost
    /// by their weights, or, with `as_in`, return at the cost with which that document wrote them
    /// off, and what is left goes Дт `dr` ([`super::SplitSpec::shares`]). The amounts add up to the
    /// cost of the issue exactly, also after a recalculation or a later correction of the cost.
    Split {
        from: StockPlace,
        item: Id,
        qty: Qty,
        /// The batch issued first (the receipt document), if the document names one.
        batch: Option<Id>,
        parts: Vec<Part>,
        /// The document that put the parts together.
        as_in: Option<Id>,
        dr: GlSide,
        content: String,
        /// The line of the request (1-based; 0 means the next line).
        line: i64,
    },
}

/// `set.value(v)`: the requests of a valuation (`MovementSet::cost` of each).
pub trait ValueExt {
    fn value(&mut self, chart: &Chart, v: Valuation) -> &mut Self;
}

impl ValueExt for MovementSet {
    fn value(&mut self, chart: &Chart, v: Valuation) -> &mut Self {
        for r in requests(chart, v) {
            self.cost(r);
        }
        self
    }
}

/// The costing requests of a valuation.
pub fn requests(chart: &Chart, v: Valuation) -> Vec<CostingRequest> {
    match v {
        Valuation::Issue {
            from,
            item,
            qty,
            dr,
            content,
            line,
        } => {
            let subs = dr.subs.iter().map(|(k, v)| (k.as_str(), *v));
            vec![
                CostingRequest::of_register(
                    from.register,
                    from.location.clone(),
                    item,
                    qty,
                    &dr.account,
                    &from.account,
                )
                .dr_by_kind(chart, subs)
                .content(content)
                .line(line),
            ]
        }
        Valuation::Split {
            from,
            item,
            qty,
            batch,
            parts,
            as_in,
            dr,
            content,
            line,
        } => {
            let subs = dr.subs.iter().map(|(k, v)| (k.as_str(), *v));
            let split = SplitIntoAttr {
                parts: parts
                    .iter()
                    .map(|p| SplitAttr {
                        place: PlaceAttr::of_place(&p.to),
                        item: p.item,
                        qty: p.qty,
                        weight: p.weight,
                        account: &p.to.account,
                    })
                    .collect(),
                as_in,
            };
            let mut r = CostingRequest::of_register(
                from.register,
                from.location.clone(),
                item,
                qty,
                &dr.account,
                &from.account,
            )
            .dr_by_kind(chart, subs)
            .attr_value(SPLIT_INTO, split.value())
            .content(content)
            .line(line);
            if let Some(batch) = batch {
                r = r.attr_value(BATCH, json!(batch));
            }
            vec![r]
        }
        Valuation::Transfer {
            from,
            to,
            item,
            qty,
            content,
            line,
        } => {
            let target = if to.register == from.register && to.register == STOCK {
                json!(to.location.values().first())
            } else {
                to.target()
            };
            vec![
                CostingRequest::of_register(
                    from.register,
                    from.location.clone(),
                    item,
                    qty,
                    &to.account,
                    &from.account,
                )
                .attr_value(TRANSFER_TO, target)
                .content(content)
                .line(line),
            ]
        }
        Valuation::ReceiptOfIssues {
            to,
            item,
            qty,
            plus,
            inputs,
            content,
        } => {
            let mut out = Vec::with_capacity(inputs.len());
            for (i, input) in inputs.into_iter().enumerate() {
                let first = i == 0;
                let receive = ReceiveAttr {
                    place: PlaceAttr::of_place(&to),
                    item,
                    qty: if first { qty } else { Qty::ZERO },
                    plus: if first { plus } else { Amount::ZERO },
                }
                .value();
                let less: Vec<Value> = input
                    .less
                    .iter()
                    .map(|w| {
                        LessAttr {
                            place: PlaceAttr::of_place(&w.to),
                            item: w.item,
                            qty: w.qty,
                            amount: w.amount,
                            account: &w.to.account,
                        }
                        .value()
                    })
                    .collect();
                let mut r = CostingRequest::of_register(
                    input.from.register,
                    input.from.location.clone(),
                    input.item,
                    input.qty,
                    &to.account,
                    &input.from.account,
                )
                .attr_value(RECEIVE_AS, receive)
                .content(content.clone())
                .line(input.line);
                if !less.is_empty() {
                    r = r.attr_value(LESS, Value::Array(less));
                }
                out.push(r);
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::chart_291;

    #[test]
    fn a_transfer_to_another_register_names_the_place_and_one_of_stock_the_warehouse() {
        let chart = Chart::from_accounts(chart_291());
        let (wh, wh2, item, cp, contract) = (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());
        let agent = StockPlace::of(
            "consignment.stock_at_agents",
            [cp.to_string(), contract.to_string(), "COMMISSION".into()],
            "283",
        );
        let [r] = requests(
            &chart,
            Valuation::Transfer {
                from: StockPlace::stock(wh, "281"),
                to: agent.clone(),
                item,
                qty: Qty::from_int(3),
                content: "Передача".into(),
                line: 1,
            },
        )
        .try_into()
        .unwrap();
        assert_eq!(
            (r.dr_account.as_str(), r.cr_account.as_str()),
            ("283", "281")
        );
        assert_eq!(r.warehouse().unwrap(), Some(wh));
        assert_eq!(
            r.attrs,
            Some(
                json!({"transferTo": {"register": "consignment.stock_at_agents",
                "location": [cp.to_string(), contract.to_string(), "COMMISSION"]}})
            )
        );
        let [s] = requests(
            &chart,
            Valuation::Transfer {
                from: StockPlace::stock(wh, "281"),
                to: StockPlace::stock(wh2, "281"),
                item,
                qty: Qty::from_int(1),
                content: String::new(),
                line: 0,
            },
        )
        .try_into()
        .unwrap();
        assert_eq!(s.attrs, Some(json!({"transferTo": wh2.to_string()})));
    }

    #[test]
    fn a_split_names_its_parts_and_its_amounts_add_up_to_the_cost() {
        let chart = Chart::from_accounts(chart_291());
        let (wh, kit, a, b, batch) = (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());
        let part = |item, weight| Part {
            to: StockPlace::stock(wh, "281"),
            item,
            qty: Qty::from_int(1),
            weight: Amount::from_int(weight),
        };
        let [r] = requests(
            &chart,
            Valuation::Split {
                from: StockPlace::stock(wh, "281"),
                item: kit,
                qty: Qty::from_int(1),
                batch: Some(batch),
                parts: vec![part(a, 1), part(b, 2)],
                as_in: Some(batch),
                dr: GlSide::new("949"),
                content: "Розукомплектування".into(),
                line: 1,
            },
        )
        .try_into()
        .unwrap();
        assert_eq!(
            (r.dr_account.as_str(), r.cr_account.as_str()),
            ("949", "281")
        );
        let attrs = r.attrs.as_ref().unwrap();
        assert_eq!(attrs[SPLIT_INTO]["parts"][1]["item"], json!(b));
        assert_eq!(attrs[SPLIT_INTO]["parts"][1]["account"], json!("281"));
        assert_eq!(attrs[SPLIT_INTO]["asIn"], json!(batch));
        assert_eq!(attrs[BATCH], json!(batch));

        let key = |item| super::super::key::StockKey::at(STOCK, Loc::one(wh), item);
        let spec = super::super::target::SplitSpec {
            parts: [(a, 1), (b, 2)]
                .map(|(item, weight)| super::super::target::SplitPart {
                    key: key(item),
                    qty: Qty::from_int(1),
                    weight: Amount::from_int(weight),
                    account: "281".into(),
                })
                .into(),
            as_in: Some(batch),
        };
        let uah = |s: &str| s.parse::<Amount>().unwrap();
        // By weights 1 : 2 of 100,00: 33,333… and 66,666…; the kopeck left goes to the larger
        // remainder
        let (parts, rest) = spec.shares(uah("100"), None).unwrap();
        assert_eq!((parts, rest), (vec![uah("33.33"), uah("66.67")], uah("0")));
        // At their costs: what the parts leave is the rest
        let costs = [uah("640"), uah("160")];
        let (parts, rest) = spec.shares(uah("870"), Some((&costs, uah("870")))).unwrap();
        assert_eq!((parts, rest), (costs.to_vec(), uah("70")));
        // An average cost above that of the assembly: 750,00 in the proportion 400 : 50 : 50
        let costs = [uah("400"), uah("50")];
        let (parts, rest) = spec.shares(uah("750"), Some((&costs, uah("500")))).unwrap();
        assert_eq!((parts, rest), (vec![uah("600"), uah("75")], uah("75")));
        // Nothing was lost: nothing is left, however far the average is from the assembly
        let costs = [uah("400"), uah("100")];
        let (parts, rest) = spec.shares(uah("750"), Some((&costs, uah("500")))).unwrap();
        assert_eq!((parts, rest), (vec![uah("600"), uah("150")], uah("0")));
        // A kopeck of rounding is not a rest
        let costs = [uah("33.33"), uah("66.66")];
        let (parts, rest) = spec.shares(uah("100"), Some((&costs, uah("100")))).unwrap();
        assert_eq!((parts, rest), (vec![uah("33.33"), uah("66.67")], uah("0")));
        // Costs above the whole: shared by them
        let (parts, rest) = spec
            .shares(uah("60"), Some((&[uah("80"), uah("40")], uah("60"))))
            .unwrap();
        assert_eq!((parts, rest), (vec![uah("40"), uah("20")], uah("0")));
    }

    #[test]
    fn a_receipt_of_issues_gives_one_request_per_input_and_its_quantity_to_the_first() {
        let chart = Chart::from_accounts(chart_291());
        let (wh, grain, flour, bran, cp, contract) = (
            Id::new(),
            Id::new(),
            Id::new(),
            Id::new(),
            Id::new(),
            Id::new(),
        );
        let at = StockPlace::of(
            "consignment.stock_at_agents",
            [cp.to_string(), contract.to_string(), "PROCESSING".into()],
            "206",
        );
        let input = |qty: i64, less: Vec<Less>| Input {
            from: at.clone(),
            item: grain,
            qty: Qty::from_int(qty),
            less,
            line: 0,
        };
        let reqs = requests(
            &chart,
            Valuation::ReceiptOfIssues {
                to: StockPlace::stock(wh, "201"),
                item: flour,
                qty: Qty::from_int(700),
                plus: Amount::from_int(1500),
                inputs: vec![
                    input(
                        600,
                        vec![Less {
                            to: StockPlace::stock(wh, "209"),
                            item: bran,
                            qty: Qty::from_int(200),
                            amount: Amount::from_int(500),
                        }],
                    ),
                    input(400, vec![]),
                ],
                content: "Продукція".into(),
            },
        );
        assert_eq!(reqs.len(), 2);
        assert_eq!(
            (reqs[0].dr_account.as_str(), reqs[0].cr_account.as_str()),
            ("201", "206")
        );
        let a = reqs[0].attrs.as_ref().unwrap();
        assert_eq!(a[RECEIVE_AS]["qty"], json!("700.000"));
        assert_eq!(a[RECEIVE_AS]["plus"], json!("1500.00"));
        assert_eq!(a[LESS][0]["account"], json!("209"));
        let b = reqs[1].attrs.as_ref().unwrap();
        assert_eq!(b[RECEIVE_AS]["qty"], json!(Qty::ZERO));
        assert!(b.get(LESS).is_none());
    }
}
