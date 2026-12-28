//! The fields that the module adds to the card of the core catalog `contract`: the fee of a
//! commission agent and the term of the agent's report, shown only for the module's contract kinds.
//! They are the card structure [`AgentContractData`].

use module_sdk_ledger::core_catalogs::ContractData;
use module_sdk_ledger::extension::{Checks, Draft, Extension, Of, Phase, Read};
use module_sdk_ledger::kernel::{Days, Percent};
use module_sdk_ledger::kinds::Contract;
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{CatalogFields, NoTables, TypedRow};

use crate::model::{COMMISSION_AGENT, COMMITTENT, PROCESSOR};

/// The module's section of a contract card: the fee is a term of the contract, and the report term
/// is a time limit (the card's groups «Умови» and «Строки»); how the fee is paid is in «Розрахунки».
#[derive(CatalogFields, Debug, Clone, PartialEq)]
#[fields(classified)]
pub struct AgentContractData {
    /// «Винагорода комісіонера, % від суми продажу» (ЦКУ ст. 1013 ч. 1: the contract sets the fee);
    /// the agent's report takes it as the default, and the income of an agent on the single tax
    /// follows it before the report.
    #[field(posting_input,
        label = "Винагорода комісіонера, % від суми продажу",
        ctor = decimal,
        min(0),
        max(100),
        hint = "ЦКУ ст. 1013: розмір плати комісіонера встановлює договір. «Звіт комісіонера» і «Звіт комітентові» беруть відсоток як типовий",
        visible_when(Condition::field_in(ContractData::F.kind, &[COMMISSION_AGENT, COMMITTENT])),
        facet = "Умови"
    )]
    pub commission_fee_percent: Option<Percent>,
    /// The committent pays our fee by a payment of its own, and the whole proceeds go to it; blank:
    /// we take the fee from the proceeds (ЦКУ ст. 1020). The report takes it as the default.
    #[field(posting_input,
        label = "Винагорода окремим платежем",
        hint = "Комітентові перераховують усю виручку, а винагороду він платить окремо. Без позначки «Звіт комітентові» утримує її з виручки (ЦКУ ст. 1020)",
        visible_when(Condition::field_in(ContractData::F.kind, &[COMMITTENT])),
        facet = "Розрахунки"
    )]
    pub fee_paid_separately: bool,
    /// «Строк звіту контрагента, днів» (ЦКУ ст. 1022 ч. 1, 840 ч. 2): 0 means it is not checked.
    #[field(closing_input,
        label = "Строк звіту контрагента, днів",
        min(0),
        hint = "За скільки днів після передачі контрагент звітує про продаж (комісія) чи використання сировини (переробка); 0 — не контролюється. Закриття місяця попереджає про прострочені звіти (ЦКУ ст. 1022, 840)",
        visible_when(Condition::field_in(ContractData::F.kind, &[COMMISSION_AGENT, PROCESSOR])),
        facet = "Строки"
    )]
    pub report_term_days: Option<Days>,
}

impl AgentContractData {
    /// Reads the section of a stored contract card: a blank value means none, and a malformed one
    /// is an error of its field.
    pub fn of(card: &CatalogItem) -> Result<AgentContractData> {
        let d = card.data_draft::<AgentContractData>().strict()?;
        Ok(AgentContractData {
            commission_fee_percent: d.commission_fee_percent,
            // A blank mark means no: the fee is taken from the proceeds.
            fee_paid_separately: card
                .data
                .read_or_default(AgentContractData::F.fee_paid_separately)?,
            report_term_days: d.report_term_days,
        })
    }

    /// The agent's fee in % (zero if not set).
    pub fn fee_percent(&self) -> Percent {
        // saturate: a blank fee percent of a contract is none
        self.commission_fee_percent.unwrap_or_default()
    }

    /// The fee in % that we take from the proceeds: none when the committent pays it separately.
    pub fn withheld_fee(&self) -> Percent {
        if self.fee_paid_separately {
            Percent::ZERO
        } else {
            self.fee_percent()
        }
    }

    /// The report term in days (zero means it is not checked).
    pub fn report_term(&self) -> Days {
        // saturate: a blank term of the report is none
        self.report_term_days.unwrap_or_default()
    }
}

/// The module's section on a contract card (the core's `contract`, `Of<Contract>`): the fields
/// [`AgentContractData`] at the end of the card and their checks.
pub struct AgentOnContract;

impl Extension for AgentOnContract {
    type On = Of<Contract>;
    type Fields = AgentContractData;
    type Tables = NoTables;

    /// Checks the fields when the card is saved: the percent is 0–100 and the term is not negative.
    fn check(
        _r: &dyn module_sdk_ledger::BoundedReads,
        on: &Read<Self>,
        _ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        match phase {
            Phase::Commit => check(&on.item, out),
            Phase::Edit | Phase::Withdraw => Ok(()),
        }
    }
}

/// Checks the fields: the percent is 0–100 and the term is not negative.
fn check(item: &CatalogItem, out: &mut Checks<AgentOnContract>) -> Result<()> {
    let f = AgentContractData::F;
    let fee = item
        .data
        .read(f.commission_fee_percent)?
        // saturate: a blank fee percent of a contract card is none
        .unwrap_or_default();
    if fee.value().is_sign_negative() || fee > Percent::HUNDRED {
        out.error(
            f.commission_fee_percent,
            "Винагорода комісіонера — від 0 до 100 % суми продажу",
        );
    }
    // saturate: a blank term of the report is not negative
    if item.data.read(f.report_term_days)?.unwrap_or_default() < Days::ZERO {
        out.error(f.report_term_days, "Строк звіту не може бути від'ємним");
    }
    Ok(())
}
