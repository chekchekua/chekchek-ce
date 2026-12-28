//! Posting of the act ([`post`]): the fee and the pay for the breaks, the ESV of each month of
//! action, the taxes withheld on the date of the act.

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::Analytics;
use module_sdk_ledger::core_catalogs::require_tax_settlement;
use module_sdk_ledger::costs::Class8Element;
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind as _, Ref, TypedRow as _};

use super::authorship::FeeParts;
use super::insurance::TaxedPremium;
use super::{
    ESV_ROWS, GPH_EXPENSE_ITEM, GphActHeader, GphEsvLine, GphEsvLineDraft, breaks, contract_data,
    contract_kind, contract_of,
};
use crate::hr::{Employee, Timeline, wage_dims_of};
use crate::model::policy::PayrollPolicy;
use crate::payroll::calc::{T_ESV, T_TAXES, accrual_rows};
use crate::payroll::documents::posting::{
    SubValues, cell_of, entry, explained, feature_tax_movements, seeded, tax_movements,
};
use crate::payroll::domain::rules::split_by_weights;
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::model::catalogs::gph_contract::{GphContractDataDraft, GphContractKind};
use crate::payroll::model::income_feature::IncomeFeature;
use crate::payroll::registers::payroll_accruals::AccrualMove;
use crate::payroll::registers::payroll_settlements;
use crate::payroll::registers::payroll_taxes::{PayrollTax, tax};

pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let act = ActPosting::read(ctx, doc)?;
    let mut set = MovementSet::new();

    act.accruals(&mut set)?;
    act.fee(&mut set)?;
    act.breaks(&mut set)?;
    act.esv(&mut set)?;
    act.taxes_of_month(&mut set)?;
    act.withholding(&mut set)?;
    Ok(set)
}

/// The accounts and the analytics the act is posted with.
struct ActPosting<'a> {
    ctx: &'a PostingCtx<'a>,
    doc: &'a Document,
    chart: Chart,
    policy: PayrollPolicy,
    emp: Employee,
    gig: bool,
    /// The number of the contract as the entries quote it.
    contract: String,
    /// The cost address of the contract: the account, the item, the types of R.
    account: String,
    item: Id,
    dims: module_sdk_ledger::analytics::Analytics,
    /// The person's division on the date of the act (a person not on the staff has the card as the
    /// only version).
    division: Option<Id>,
    /// The settlements with the performer.
    credit: String,
    performer: SubValues,
}

impl<'a> ActPosting<'a> {
    fn read(ctx: &'a PostingCtx<'a>, doc: &'a Document) -> Result<Self> {
        let contract = contract_of(ctx, doc)?.ok_or_else(|| {
            Error::field(GphActHeader::F.contract.name(), "Не заповнено договір ЦПХ")
        })?;
        let gig = contract_kind(&contract)? == Some(GphContractKind::Gig);
        let card: GphContractDataDraft = contract_data(&contract)?;
        let policy = PayrollPolicy::for_org(ctx, &doc.org, doc.date)?;
        let employee = doc.header.read_req(GphActHeader::F.employee)?.id();
        let emp = Employee::load(ctx, &employee)?;
        let division = Timeline::load(ctx, &doc.org, &emp)?
            .dims_on(&emp, doc.date)
            .into_value()
            .division;

        let address = card.expense.as_ref();
        let account = address.map_or_else(
            || acc::ADMINISTRATIVE_EXPENSES.code().to_string(),
            |a| a.account.code().to_string(),
        );
        let item = match address.and_then(|a| a.analytics.get(ExpenseItem::CODE)) {
            Some(i) => i,
            None => seeded(ctx, ExpenseItem::CODE, GPH_EXPENSE_ITEM)?,
        };
        let dims = address.map_or_else(Analytics::new, |a| wage_dims_of(&a.analytics));

        let credit = policy.gph_settlement_account.code().to_string();
        let performer = SubValues {
            employee: Some(employee),
            counterparty: card.counterparty.map(|c| c.id()),
            ..Default::default()
        };
        if credit == acc::OTHER_CREDITORS.code() && performer.counterparty.is_none() {
            return Err(Error::field(
                GphActHeader::F.contract.name(),
                "Облікова політика відносить винагороду за ЦПХ на рахунок 685: заповніть контрагента в договорі",
            ));
        }

        Ok(ActPosting {
            ctx,
            doc,
            chart: ctx.chart()?,
            policy,
            emp,
            gig,
            // saturate: an optional value not entered: none (0 / empty) is its meaning, as the form shows it
            contract: card.number.unwrap_or_default(),
            account,
            item,
            dims,
            division,
            credit,
            performer,
        })
    }

    /// The accruals register by months of the act.
    fn accruals(&self, set: &mut MovementSet) -> Result<()> {
        let kinds = Kinds::load(self.ctx)?;
        for r in &accrual_rows(self.doc, Period::of(self.doc.date))? {
            let kind = kinds.require(&r.kind)?;
            let record = AccrualMove {
                employee: self.emp.reference(),
                kind: Ref::new(kind.id),
                action_period: r.action,
                amount: r.amount.abs(),
                days: r.days.abs(),
                bonus_from: None,
                bonus_to: None,
                esv_period: None,
            };
            set.movement(record.signed(r.amount.is_negative()));
        }
        Ok(())
    }

    /// Кт 663 raises the debt to the performer in `payroll.settlements`. Кт 685 is the settlement
    /// with the counterparty of the contract, which the register does not keep.
    fn fee(&self, set: &mut MovementSet) -> Result<()> {
        let parts = self.fee_parts()?;
        let title = if self.gig {
            "Винагорода за гіг-контрактом"
        } else {
            "Винагорода за цивільно-правовим договором"
        };
        let e = self.accrued(parts.works, title)?;
        // The scheme «Класи 8 і 9»: the account of the costs of a civil-law contract is the choice
        // of the policy, whatever the settlement account 663 / 685 is (811 — Інструкція № 5
        // п. 2.1.8; НП(С)БО 16 п. 23, 26 name no element).
        let e = e.element(self.cost_element());
        if parts.works.is_positive() {
            payroll_settlements::push(set, &self.chart, e);
        }

        // A royalty is not a labour cost (Інструкція № 5 п. 3.14): under the classes 8 and 9 it goes
        // to 84.
        if parts.royalty.is_positive() {
            let e = self
                .accrued(parts.royalty, "Роялті за право використання твору, договір")?
                .element(Class8Element::OtherOperating);
            payroll_settlements::push(set, &self.chart, e);
        }
        Ok(())
    }

    /// The element of the costs of the act: 816 «Інші витрати на оплату праці» for a gig contract,
    /// whatever its settlement account is; for a civil-law contract, the choice of the policy.
    fn cost_element(&self) -> Class8Element {
        if self.gig {
            Class8Element::OtherLabor
        } else {
            self.policy.gph_cost_account.element()
        }
    }

    fn breaks(&self, set: &mut MovementSet) -> Result<()> {
        let pay = breaks::total(self.doc)?;
        if pay.is_positive() {
            let e = self
                .accrued(pay, "Оплата щорічної перерви за гіг-контрактом")?
                .element(self.cost_element());
            payroll_settlements::push(set, &self.chart, e);
        }
        Ok(())
    }

    fn esv(&self, set: &mut MovementSet) -> Result<()> {
        let item = seeded(self.ctx, ExpenseItem::CODE, "esv")?;
        // The ЄСВ and the account of its settlements from the card of the tax.
        let tax = require_tax_settlement(self.ctx, tax::ESV_ITEM)?;
        let to_fund = SubValues {
            tax: Some(tax.id()),
            ..Default::default()
        };
        let rows = self.doc.table_draft(ESV_ROWS).strict()?;
        for (row, line) in rows.into_iter().enumerate() {
            // saturate: a row saved without its month of action acts in the month of the act
            let action = line.action_period.unwrap_or(Period::of(self.doc.date));
            // saturate: an optional value not entered: none (0 / empty) is its meaning, as the form shows it
            let esv = line.esv.unwrap_or_default();
            let e = entry(
                &self.chart,
                &self.account,
                &SubValues {
                    employee: None,
                    ..self.expense(item)
                },
                tax.account(),
                &to_fund,
                esv,
                self.esv_content(&line, action),
            )?;
            // The entry is the ESV of the month of action (`esv/<row>/esv`, `explains`).
            let cell = cell_of(self.doc, T_ESV, row, GphEsvLine::F.esv.name(), esv)?;
            set.entry(explained(e, cell.as_ref()));

            // saturate: an optional value not entered: none (0 / empty) is its meaning, as the form shows it
            let base = line.base_delta.unwrap_or_default();
            for m in tax_movements(self.emp.id, PayrollTax::Esv, action, base, esv) {
                set.movement(m);
            }
        }
        Ok(())
    }

    /// The taxes of the act in the register (4ДФ графи 4а / 5а) by income feature: ознака 102 —
    /// дохід за цивільно-правовим договором і винагорода за гіг-контрактом, 103 — роялті. The act
    /// rounds each tax once, and the features share it by their income. The taxed insurance premium
    /// has its own code, base and PDFO ([`TaxedPremium`]).
    fn taxes_of_month(&self, set: &mut MovementSet) -> Result<()> {
        let month = Period::of(self.doc.date);
        let premium = TaxedPremium::of(self.ctx, self.doc, &self.emp)?;
        let parts = self.fee_parts()?;
        let incomes = [parts.works + breaks::total(self.doc)?, parts.royalty];
        let features = [IncomeFeature::CIVIL_FEE, IncomeFeature::ROYALTY];
        let f = GphActHeader::F;

        for (tax, field) in [
            (PayrollTax::Pdfo, f.pdfo),
            (PayrollTax::MilitaryLevy, f.military_levy),
        ] {
            // saturate: a field of the document or of its row: a blank or malformed value reads as not entered; the typed check of the document reports a malformed one
            let amount = self.doc.header.read(field)?.unwrap_or_default();
            let of_premium = match (&premium, tax) {
                (None, _) => Amount::ZERO,
                (Some(p), PayrollTax::Pdfo) => p.pdfo,
                (Some(p), PayrollTax::MilitaryLevy | PayrollTax::Psp | PayrollTax::Esv) => {
                    split_by_weights(amount, &[p.taxed, incomes.iter().sum()])[0]
                }
            };
            let shares = split_by_weights(amount - of_premium, &incomes);

            if let Some(p) = &premium {
                let base = if tax == PayrollTax::Pdfo {
                    p.pdfo_base
                } else {
                    p.taxed
                };
                for m in feature_tax_movements(
                    self.emp.id,
                    tax,
                    month,
                    Some(p.feature),
                    base,
                    of_premium,
                ) {
                    set.movement(m);
                }
            }
            for ((feature, income), share) in features.into_iter().zip(incomes).zip(shares) {
                for m in
                    feature_tax_movements(self.emp.id, tax, month, Some(feature), income, share)
                {
                    set.movement(m);
                }
            }
        }
        Ok(())
    }

    /// The withholding of the PDFO and the military levy on the date of the act (ПКУ пп. 168.1.1,
    /// 168.1.5; ВЗ — пп. 1.4 п. 16¹ підрозд. 10 розд. XX; Інструкція № 291 рах. 64) of the whole
    /// fee; what an advance before the act already withheld the calculator
    /// [`crate::payroll::calculators::gph_advance::AdvanceOffset`] books back on behalf of the act.
    fn withholding(&self, set: &mut MovementSet) -> Result<()> {
        let fee = if self.gig {
            "винагороди за гіг-контрактом"
        } else {
            "винагороди за договором ЦПХ"
        };
        for (field, code, label) in [
            ("pdfo", tax::PDFO_ITEM, "ПДФО"),
            ("militaryLevy", tax::MILITARY_LEVY_ITEM, "Військовий збір"),
        ] {
            let withheld = self.doc.header.get_amount(field)?;
            if !withheld.is_positive() {
                continue;
            }
            // The settlement account comes from the card of the tax.
            let settlement = require_tax_settlement(self.ctx, code)?;
            let e = entry(
                &self.chart,
                &self.credit,
                &self.performer,
                settlement.account(),
                &SubValues {
                    tax: Some(settlement.id()),
                    ..Default::default()
                },
                withheld,
                self.content(&format!("{label} з {fee}")),
            )?;
            // The entry is the tax of the act (`taxes/0/<field>`, `explains`).
            let cell = cell_of(self.doc, T_TAXES, 0, field, withheld)?;
            payroll_settlements::push(set, &self.chart, explained(e, cell.as_ref()));
        }
        Ok(())
    }

    fn fee_amount(&self) -> Result<Amount> {
        let fee = self.doc.header.read(GphActHeader::F.amount)?;
        // saturate: an act without an amount has no fee to post
        Ok(fee.unwrap_or_default())
    }

    /// The fee for the works and for the right to use a work.
    fn fee_parts(&self) -> Result<FeeParts> {
        FeeParts::of(self.doc, self.fee_amount()?)
    }

    /// The expense side at the cost address of the contract.
    fn expense(&self, item: Id) -> SubValues {
        SubValues {
            expense_item: Some(item),
            employee: Some(self.emp.id),
            division: self.division,
            dims: self.dims.clone(),
            ..Default::default()
        }
    }

    /// The entry of an income accrued to the performer.
    fn accrued(&self, amount: Amount, title: &str) -> Result<GlEntry> {
        entry(
            &self.chart,
            &self.account,
            &self.expense(self.item),
            &self.credit,
            &self.performer,
            amount,
            self.content(title),
        )
    }

    fn content(&self, title: &str) -> String {
        format!(
            "{title} № {}, акт {}: {}",
            self.contract, self.doc.number, self.emp.name
        )
    }

    fn esv_content(&self, line: &GphEsvLineDraft, action: Period) -> String {
        let (month, name) = (action.label_ua(), &self.emp.name);
        if line.note.is_some() {
            return format!(
                "ЄСВ — мінімальний страховий внесок спеціаліста Дія Сіті за {month}: {name}"
            );
        }
        let rate = line
            .rate_percent
            .map(|r| r.value().normalize().to_string())
            // saturate: an optional value not entered: none (0 / empty) is its meaning, as the form shows it
            .unwrap_or_default();
        format!("ЄСВ {rate}% з винагороди за ЦПХ за {month}: {name}")
    }
}
