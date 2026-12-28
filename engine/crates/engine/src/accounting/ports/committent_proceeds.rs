//! The port of the money of committents: what a commission agent (ЦКУ ст. 1011) receives from the
//! buyers of the goods of others, what it reports and what it hands over.
//!
//! The income of an agent on the single tax is its fee alone (п. 292.4 ПКУ), while the register
//! `money_nature` shows the whole payment of a buyer. The module that keeps the goods of committents
//! knows which money is not the agent's; it gives the three dates (the receipt, the report, the
//! transfer) with their sums and no rule of the income. The date of the income is the rule of the
//! module of the income book.

use kernel::{Amount, Id, Moment, Percent};

use crate::accounting::kinds::{Contract, Counterparty};
use crate::error::Result;
use crate::posting::PostingReads;
use crate::typed::{AnyDocRef, Ref};

/// A payment under a contract of commission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommittentMoney {
    /// The money document.
    pub document: Id,
    pub moment: Moment,
    pub amount: Amount,
}

/// A part of a settlement of a buyer that pays for goods of the committent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProceedsPart {
    /// The document that settled the debt: a receipt of money, an offset.
    pub document: Id,
    pub moment: Moment,
    /// When it became the money of the committent's goods: the moment of the settlement, or of the
    /// sale for an advance.
    pub matched: Moment,
    /// Whether the document moves money; an offset does not.
    pub money: bool,
    pub buyer: Ref<Counterparty>,
    pub sale: Id,
    /// The report the part of the sale is in; `None`: not reported yet.
    pub report: Option<Id>,
    /// VAT included.
    pub amount: Amount,
}

/// A report of the agent to the committent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommittentReportFee {
    pub document: Id,
    pub moment: Moment,
    /// The proceeds of the goods reported, VAT included.
    pub proceeds: Amount,
    /// The fee, VAT included.
    pub fee: Amount,
    pub fee_vat: Amount,
    /// The agent takes the fee from the proceeds (ЦКУ ст. 1020); `false`: the committent pays it by
    /// a payment of its own.
    pub withheld: bool,
}

/// A contract of commission where the organization is the agent, over its whole history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommissionDeal {
    pub committent: Ref<Counterparty>,
    pub contract: Ref<Contract>,
    /// The fee of the contract, % of the proceeds: for the proceeds not reported yet.
    pub fee_percent: Percent,
    /// How the contract says the fee is paid; a report may differ.
    pub fee_withheld: bool,
    /// What the buyers paid, in time order.
    pub proceeds: Vec<ProceedsPart>,
    pub reports: Vec<CommittentReportFee>,
    /// The money handed over to the committent.
    pub transfers: Vec<CommittentMoney>,
    /// The money of the committent: a fee paid separately.
    pub received: Vec<CommittentMoney>,
}

/// A payment of a buyer under a contract of sale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuyerPayment {
    /// The document that settled the debt: a receipt of money, an offset.
    pub document: Id,
    pub moment: Moment,
    /// Whether the document moves money; an offset does not.
    pub money: bool,
    pub buyer: Ref<Counterparty>,
    pub contract: Ref<Contract>,
    /// The part of the payment meant, VAT included.
    pub amount: Amount,
}

/// What the paid invoice told of an advance on the day of the payment: the goods it names were on
/// commission when the money came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdvanceInvoice {
    pub invoice: AnyDocRef,
    /// The part of the advance for goods of committents, VAT included; the rest is our own.
    pub committents: Amount,
    /// The fee in that part, VAT included; zero where the committent pays the fee by a payment of
    /// its own.
    pub fee: Amount,
}

/// An advance of a buyer as it stood when the money came: no later sale changes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuyerAdvance {
    /// The amount: what of the payment ran ahead of the debts of that moment.
    pub payment: BuyerPayment,
    /// `None`: no document of that day names goods of committents.
    pub told: Option<AdvanceInvoice>,
}

/// A part of an advance that something other than a sale of goods of a committent used up later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdvanceUse {
    /// The payment of the advance; the amount is that of the part.
    pub payment: BuyerPayment,
    /// The document that used the part up.
    pub used_by: Id,
    pub used: Moment,
    /// Whether `used_by` sells our own goods or services; `false`: the money returned to the buyer
    /// and the like.
    pub own_sale: bool,
}

/// The advances of the buyers of a commission agent and what became of them. Empty for an
/// organization without contracts of commission.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuyersMoney {
    /// In time order.
    pub advances: Vec<BuyerAdvance>,
    /// In the order of [`AdvanceUse::used`]. The parts used up by the goods of committents are in
    /// [`CommissionDeal::proceeds`], with [`ProceedsPart::matched`] later than
    /// [`ProceedsPart::moment`].
    pub uses: Vec<AdvanceUse>,
}

/// The sales of the goods of committents and their money.
#[engine_macros::scoped]
pub trait CommittentProceeds: Send + Sync {
    /// The register the sales and the reports move: a calculator that reads
    /// [`CommittentProceeds::deals`] watches it besides `settlements` and `money_nature`.
    fn sales_register(&self) -> &'static str;

    /// The contracts of commission under which `org` has sold goods.
    fn deals(&self, ctx: &dyn PostingReads, org: &Id) -> Result<Vec<CommissionDeal>>;

    /// The advances of the buyers of `org`: what was known on the day of each, and what other than
    /// the goods of committents used it up.
    fn buyers_money(&self, ctx: &dyn PostingReads, org: &Id) -> Result<BuyersMoney>;
}
