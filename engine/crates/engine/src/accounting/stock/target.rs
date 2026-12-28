//! The typed place of a valued register in the costing protocol: where the cost of an issue goes
//! besides the expense of its key, that is a transfer to another place ([`super::TRANSFER_TO`]) or
//! a receipt valued by the issue ([`super::RECEIVE_AS`], [`super::LESS`]). The core writes the
//! attributes ([`super::Valuation`], the derived receipt of a transfer of the provider) and reads
//! them back ([`cost_target`]); the provider of the protocol gets the keys, not the JSON.
//!
//! The JSON of the attributes has the same shape as in stored data (`{"register", "location"}`,
//! then `item`, `qty`, `plus` / `amount`, `account` in this order; numbers as strings), so stored
//! requests and movements read the same.

use kernel::{Amount, Id, Qty};
use serde::Serialize;
use serde_json::{Value, json};

use super::costing::{CostingRequest, TRANSFER_TO};
use super::key::StockKey;
use super::valuation::{LESS, RECEIVE_AS, SPLIT_INTO, StockPlace};
use super::valued::valued_register;
use crate::App;
use crate::error::{Error, Result};
use crate::platform::document::Loc;

/// A place of a valued register in an attribute of a costing request: `{"register": …,
/// "location": […]}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PlaceAttr<'a> {
    pub register: &'a str,
    pub location: &'a [String],
}

impl<'a> PlaceAttr<'a> {
    /// The place of a key (the derived receipt of a transfer: where the goods came from).
    pub fn of_key(key: &'a StockKey) -> Self {
        PlaceAttr {
            register: key.register,
            location: key.location.values(),
        }
    }

    /// The place a document names ([`StockPlace`]).
    pub fn of_place(place: &'a StockPlace) -> Self {
        PlaceAttr {
            register: place.register,
            location: place.location.values(),
        }
    }

    /// The attribute: `{"register", "location"}`.
    pub fn value(self) -> Value {
        json!(self)
    }
}

/// The attribute [`RECEIVE_AS`] of an issue: the place and the product received, the quantity
/// this issue brings in and the amount the document adds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ReceiveAttr<'a> {
    #[serde(flatten)]
    pub place: PlaceAttr<'a>,
    pub item: Id,
    pub qty: Qty,
    pub plus: Amount,
}

impl ReceiveAttr<'_> {
    /// `{"register", "location", "item", "qty", "plus"}`.
    pub fn value(self) -> Value {
        json!(self)
    }
}

/// One returnable waste of the attribute [`LESS`]: its place, item, quantity, the fixed amount
/// and the account it is received on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct LessAttr<'a> {
    #[serde(flatten)]
    pub place: PlaceAttr<'a>,
    pub item: Id,
    pub qty: Qty,
    pub amount: Amount,
    pub account: &'a str,
}

impl LessAttr<'_> {
    /// `{"register", "location", "item", "qty", "amount", "account"}`.
    pub fn value(self) -> Value {
        json!(self)
    }
}

/// One part of the attribute [`SPLIT_INTO`]: `{"register", "location", "item", "qty", "weight",
/// "account"}`, that is its place, item, quantity, the weight of its share and the account it is
/// received on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SplitAttr<'a> {
    #[serde(flatten)]
    pub place: PlaceAttr<'a>,
    pub item: Id,
    pub qty: Qty,
    pub weight: Amount,
    pub account: &'a str,
}

/// The attribute [`SPLIT_INTO`]: the parts and, for a kit whose assembly is known, that assembly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitIntoAttr<'a> {
    pub parts: Vec<SplitAttr<'a>>,
    pub as_in: Option<Id>,
}

impl SplitIntoAttr<'_> {
    /// `{"parts": [..], "asIn"}`.
    pub fn value(self) -> Value {
        json!(self)
    }
}

/// Where the cost of an issue goes besides the expense of its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CostTarget {
    /// A transfer (`attrs.transferTo`): the layers move, with their batches, arrival and write-down
    /// (НП(С)БО 9 п. 20, 28), to another key of the same item: another warehouse, or the place of
    /// another valued register (a commission agent, a processor).
    Transfer(StockKey),
    /// The same document receives the cost as another item (`attrs.receiveAs`, the products of
    /// processing), as a new batch of the document.
    Receive(ReceiveSpec),
    /// The same document receives the cost as several items (`attrs.splitInto`, the parts of a kit
    /// taken apart), each as a new batch of the document.
    Split(SplitSpec),
}

impl CostTarget {
    /// The keys the goods are received on.
    pub fn keys(&self) -> Vec<&StockKey> {
        match self {
            CostTarget::Transfer(k) => vec![k],
            CostTarget::Receive(r) => std::iter::once(&r.key)
                .chain(r.less.iter().map(|w| &w.key))
                .collect(),
            CostTarget::Split(s) => s.parts.iter().map(|p| &p.key).collect(),
        }
    }
}

/// An issue received as several items (`attrs.splitInto`, [`super::Valuation::Split`]). The amounts
/// of the parts and of the rest add up to its cost exactly ([`SplitSpec::shares`]); the rest is the
/// expense of the request (its debit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitSpec {
    pub parts: Vec<SplitPart>,
    /// The document that put the parts together: each part returns in the proportion in which its
    /// cost entered the product of that document, corrections included. `None` divides the cost by
    /// the weights.
    pub as_in: Option<Id>,
}

/// A part of a [`SplitSpec`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitPart {
    pub key: StockKey,
    pub qty: Qty,
    pub weight: Amount,
    pub account: String,
}

impl SplitSpec {
    /// The amounts of the parts, in their order, and of the rest for an issue that cost `total`.
    ///
    /// With the `costs` of the parts and the `whole` cost of the product they entered, the parts and
    /// what they leave of the whole share the total in that proportion: an issue of that very batch
    /// gives each part its own cost, and the difference of an average cost is not taken for a loss.
    /// Without them, or when they leave nothing, the parts share the whole total by weights (the
    /// costs, else the weights of the document) and nothing is left. A difference of at most a
    /// kopeck per part is the rounding of the costs, not a rest, so it is shared too. The rounding
    /// rule is the largest remainder ([`Amount::allocate`]): every part gets its exact share cut to
    /// the kopeck, and the kopecks left go to the parts with the largest cut-off remainders (the
    /// first of equal ones). Without any weight the whole total is the rest.
    pub fn shares(
        &self,
        total: Amount,
        costs: Option<(&[Amount], Amount)>,
    ) -> Result<(Vec<Amount>, Amount)> {
        let mut weights: Vec<_> = match costs {
            Some((costs, _)) => costs.iter().map(|c| c.decimal()).collect(),
            None => self.parts.iter().map(|p| p.weight.decimal()).collect(),
        };
        if let Some((costs, whole)) = costs {
            let rest = whole - costs.iter().copied().sum::<Amount>();
            let rounding: Amount = costs.iter().map(|_| Amount::from_scaled(1)).sum();
            if rest > rounding {
                weights.push(rest.decimal());
            }
        }
        if weights.iter().all(|w| w.is_zero()) {
            return Ok((vec![Amount::ZERO; self.parts.len()], total));
        }
        let mut shares = Amount::allocate(total, &weights).map_err(|e| {
            Error::internal(format!(
                "запит собівартості: вартість не поділено на частини: {e}"
            ))
        })?;
        let rest = shares.split_off(self.parts.len()).into_iter().sum();
        Ok((shares, rest))
    }
}

/// A receipt valued by the issue (`attrs.receiveAs`, [`super::Valuation::ReceiptOfIssues`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiveSpec {
    /// The place and the item received.
    pub key: StockKey,
    /// The quantity this issue brings in (zero on the second and later issues of a product).
    pub qty: Qty,
    /// The amount the document adds to the receipt (the services of the processor).
    pub plus: Amount,
    /// The returnable waste of the issue (`attrs.less`).
    pub less: Vec<LessSpec>,
    /// A receipt at a fixed amount instead of the issue's cost (`receiveAs.fixed`): the offset in a
    /// regrading found by a count (Положення № 879, розд. IV п. 5).
    pub fixed: Option<Box<FixedSpec>>,
}

/// A receipt at a fixed amount (`receiveAs.fixed`): the surplus of a regrading, received at its
/// accounting price against the shortage it offsets (Положення № 879, розд. IV п. 5). The
/// difference between the cost of the issue and the amount goes to the loss account if the cost is
/// higher (a shortage beyond the norms), or to the income account if it is lower (the surplus is
/// worth more: «на збільшення даних обліку відповідних запасів та доходів»).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedSpec {
    /// The amount of the receipt.
    pub amount: Amount,
    /// The account and subconto for the excess of the cost over the amount.
    pub loss_account: String,
    pub loss_sub: [Option<String>; 3],
    /// The account and subconto for the excess of the amount over the cost.
    pub income_account: String,
    pub income_sub: [Option<String>; 3],
}

/// The attribute `receiveAs.fixed` ([`FixedSpec`]):
/// `{"amount", "lossAccount", "lossSub", "incomeAccount", "incomeSub"}` (each subconto holds up to
/// three ids, `null` for none).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FixedAttr<'a> {
    pub amount: Amount,
    pub loss_account: &'a str,
    pub loss_sub: &'a [Option<Id>],
    pub income_account: &'a str,
    pub income_sub: &'a [Option<Id>],
}

impl FixedAttr<'_> {
    /// The attribute value, with the amount as a string, like every number of a target.
    pub fn value(self) -> Value {
        let mut v = json!(self);
        if let Some(obj) = v.as_object_mut() {
            obj.insert("amount".to_string(), Value::String(self.amount.to_string()));
        }
        v
    }
}

/// The subconto of a [`FixedSpec`] side: up to three ids.
fn subs_of(v: Option<&Value>) -> [Option<String>; 3] {
    let mut out: [Option<String>; 3] = [None, None, None];
    if let Some(Value::Array(items)) = v {
        for (slot, item) in out.iter_mut().zip(items) {
            *slot = item.as_str().map(str::to_string);
        }
    }
    out
}

/// The key of the fixed amount of a receipt in [`super::RECEIVE_AS`] ([`FixedAttr`]).
pub const FIXED: &str = "fixed";

/// The [`FixedSpec`] of `receiveAs.fixed` (`None` if the receipt takes the cost of the issue).
fn fixed_of(v: &Value) -> Result<Option<Box<FixedSpec>>> {
    let Some(f) = v.get(FIXED).filter(|f| !f.is_null()) else {
        return Ok(None);
    };
    let account = |key: &str| -> Result<String> {
        f.get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| Error::internal(format!("запит собівартості: «{key}» не вказано")))
    };
    Ok(Some(Box::new(FixedSpec {
        amount: number_of(f, "amount")?,
        loss_account: account("lossAccount")?,
        loss_sub: subs_of(f.get("lossSub")),
        income_account: account("incomeAccount")?,
        income_sub: subs_of(f.get("incomeSub")),
    })))
}

/// Returnable waste received at a fixed amount on a separate key and account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LessSpec {
    pub key: StockKey,
    pub qty: Qty,
    pub amount: Amount,
    pub account: String,
}

/// The key named by `{"register", "location", "item"?}` of a target (the item of the request
/// when absent), in a valued register of the application.
pub fn place_key(app: &App, v: &Value, item: Id) -> Result<StockKey> {
    let bad = || Error::validation("Некоректне місце отримання запасів у запиті собівартості");
    let register = v.get("register").and_then(Value::as_str).ok_or_else(bad)?;
    let valued = valued_register(app, register).ok_or_else(bad)?;
    let location: Vec<String> = v
        .get("location")
        .and_then(Value::as_array)
        .ok_or_else(bad)?
        .iter()
        .map(|x| x.as_str().map(str::to_string).ok_or_else(bad))
        .collect::<Result<_>>()?;
    let item = match v.get("item").filter(|x| !x.is_null()) {
        Some(x) => {
            let s = x.as_str().ok_or_else(bad)?;
            Id::parse(s).map_err(|_| bad())?
        }
        None => item,
    };
    Ok(StockKey::at(valued.register, Loc(location), item))
}

/// A number of a target ([`super::Valuation`] writes it as a string). An absent one is zero; one
/// that does not parse is an error of the request, as with a place that does not parse
/// ([`place_key`]), not zero.
fn number_of<T: std::str::FromStr + Default>(v: &Value, key: &str) -> Result<T> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(T::default()),
        Some(Value::String(s)) => s.parse().map_err(|_| bad_number(key)),
        Some(Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) => {
            Err(bad_number(key))
        }
    }
}

fn bad_number(key: &str) -> Error {
    Error::validation(format!(
        "Некоректне число «{key}» місця отримання запасів у запиті собівартості"
    ))
}

/// The [`SplitSpec`] of `attrs.splitInto`.
fn split_of(app: &App, v: &Value, item: Id) -> Result<SplitSpec> {
    // The core writes the parts with their accounts ([`SplitAttr`]), so an attribute without them
    // is a defect.
    let damaged = || Error::internal("запит собівартості: частини набору не читаються");
    let parts = v
        .get("parts")
        .and_then(Value::as_array)
        .ok_or_else(damaged)?;
    Ok(SplitSpec {
        parts: parts
            .iter()
            .map(|p| {
                Ok(SplitPart {
                    key: place_key(app, p, item)?,
                    qty: number_of(p, "qty")?,
                    weight: number_of(p, "weight")?,
                    account: p
                        .get("account")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .ok_or_else(damaged)?,
                })
            })
            .collect::<Result<_>>()?,
        as_in: match v.get("asIn").filter(|d| !d.is_null()) {
            None => None,
            Some(d) => {
                let text = d.as_str().ok_or_else(damaged)?;
                Some(Id::parse(text).map_err(|_| damaged())?)
            }
        },
    })
}

/// The target of a request: a transfer (`attrs.transferTo`: a warehouse of the same register, or
/// `{"register", "location"}`) or a receipt valued by the issue (`attrs.receiveAs`, `attrs.less`);
/// or a receipt of several items that share the cost (`attrs.splitInto`); `None` for a plain issue.
pub fn cost_target(app: &App, r: &CostingRequest) -> Result<Option<CostTarget>> {
    let attrs = r.attrs.as_ref();
    if let Some(v) = attrs
        .and_then(|a| a.get(SPLIT_INTO))
        .filter(|v| !v.is_null())
    {
        return split_of(app, v, r.item).map(|s| Some(CostTarget::Split(s)));
    }
    if let Some(v) = attrs
        .and_then(|a| a.get(RECEIVE_AS))
        .filter(|v| !v.is_null())
    {
        let key = place_key(app, v, r.item)?;
        let less = match attrs.and_then(|a| a.get(LESS)) {
            Some(Value::Array(list)) => list
                .iter()
                .map(|w| {
                    Ok(LessSpec {
                        key: place_key(app, w, r.item)?,
                        qty: number_of(w, "qty")?,
                        amount: number_of(w, "amount")?,
                        // The core writes the account of every waste ([`LessAttr`]), so an
                        // attribute without one is a defect, not «no account».
                        account: match w.get("account") {
                            Some(Value::String(a)) => a.clone(),
                            None
                            | Some(
                                Value::Null
                                | Value::Bool(_)
                                | Value::Number(_)
                                | Value::Array(_)
                                | Value::Object(_),
                            ) => {
                                return Err(Error::internal(
                                    "запит собівартості: відходи без рахунку",
                                ));
                            }
                        },
                    })
                })
                .collect::<Result<_>>()?,
            _ => Vec::new(),
        };
        return Ok(Some(CostTarget::Receive(ReceiveSpec {
            key,
            qty: number_of(v, "qty")?,
            plus: number_of(v, "plus")?,
            less,
            fixed: fixed_of(v)?,
        })));
    }
    let Some(v) = attrs
        .and_then(|a| a.get(TRANSFER_TO))
        .filter(|v| !v.is_null())
    else {
        return Ok(None);
    };
    let from = StockKey::of_request(app, r)
        .ok_or_else(|| Error::validation("Некоректний регістр запиту собівартості"))?;
    let to = match v {
        Value::String(s) => {
            let to = Id::parse(s)
                .map_err(|_| Error::validation("Некоректний склад-отримувач переміщення"))?;
            StockKey::at(from.register, Loc::one(to), r.item)
        }
        Value::Object(_) => place_key(app, v, r.item)?,
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) => {
            return Err(Error::validation("Некоректний склад-отримувач переміщення"));
        }
    };
    if to == from {
        return Err(Error::validation(
            "Склад-отримувач переміщення збігається зі складом-відправником",
        ));
    }
    Ok(Some(CostTarget::Transfer(to)))
}
