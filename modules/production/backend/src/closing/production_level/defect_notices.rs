//! What the actual cost of a defect changes for its act: the damage that the act withheld from the
//! culprit by the planned cost, and the base of the VAT liabilities that the act took from it.

use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use super::actual_cost::ProductCost;
use super::defects::{ShopDefects, Valued};
use super::division::Division;
use crate::closing::money;
use crate::closing::production_defects::booked_cost;
use crate::documents::defect_act::liabilities_at;
use crate::domain::calc::sub_ref;
use crate::queries::month_data::DefectActRec;
use crate::rules::notices::ProductionNotice;

impl Division<'_> {
    /// The notices of the acts whose defects the step brought to the actual cost.
    pub(super) fn notices_of_acts(
        &self,
        ctx: &ReadCtx<'_>,
        cost: &ProductCost,
        defects: &ShopDefects<'_>,
        valued: &Valued,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let Some(unit) = valued.unit else {
            return Ok(());
        };
        let key = (self.d.clone(), cost.sub());
        for (act, defective) in (defects.acts.iter()).zip(self.defective(&key, &defects.acts)) {
            let damage = (unit * Exact::from(act.qty)).round(Rounding::Kopeck);
            let posted = booked_cost(self.data, &key, act).round(Rounding::Kopeck);
            out.diagnostics.extend(self.compensation(
                cost,
                act,
                (posted, damage),
                defective.reduced,
            ));

            let mut amounts = Vec::new();
            for (article, amount) in cost.divide_by_articles(damage)? {
                if let Some(article) = sub_ref(&article)? {
                    amounts.push((article, amount));
                }
            }
            out.diagnostics
                .extend(self.liabilities(ctx, cost, act, &amounts)?);
        }
        Ok(())
    }

    /// The act took off the loss more than the damage, or withheld less than the damage that the
    /// actual cost shows (КЗпП ст. 135-3: «за фактичними втратами»).
    fn compensation(
        &self,
        cost: &ProductCost,
        act: &DefectActRec,
        (posted, damage): (Amount, Amount),
        reduced: Amount,
    ) -> Option<Diagnostic> {
        let (code, text) = if reduced > damage {
            (
                ProductionNotice::DefectOverCompensated,
                format!(
                    "за фактичною собівартістю брак коштує {}, а за актом уже оприбутковано відходів, утримано й пред'явлено в претензіях на {} — на {} більше. Різниця не є доходом: рахунок 24 за актом закрито в нуль",
                    money(damage),
                    money(reduced),
                    money(reduced - damage)
                ),
            )
        } else if act.withheld.is_positive() && damage > posted && damage > reduced {
            (
                ProductionNotice::DefectRecoveryBelowDamage,
                format!(
                    "за фактичною собівартістю шкода {}, утримано з винного {} — на {} менше. Різницю віднесено на витрати",
                    money(damage - (reduced - act.withheld)),
                    money(act.withheld),
                    money(damage - reduced)
                ),
            )
        } else {
            return None;
        };
        let text = format!(
            "{}: акт про брак {}, «{}»: {text}",
            self.name(),
            act.number,
            cost.name
        );
        let link = Link::Document { id: act.id };
        Some(Diagnostic::from(Notice::new(code, text).link(link)))
    }

    /// The liabilities of the act differ from those on the materials of the actual cost.
    fn liabilities(
        &self,
        ctx: &ReadCtx<'_>,
        cost: &ProductCost,
        act: &DefectActRec,
        amounts: &[(Ref<module_sdk_ledger::kinds::ExpenseItem>, Amount)],
    ) -> Result<Option<Diagnostic>> {
        let Some((charged, actual)) = liabilities_at(ctx, &act.id, amounts)? else {
            return Ok(None);
        };
        if charged.vat == actual.vat {
            return Ok(None);
        }
        let (code, sign) = if actual.vat > charged.vat {
            (ProductionNotice::DefectVatBaseLow, "менше")
        } else {
            (ProductionNotice::DefectVatBaseHigh, "більше")
        };
        let text = format!(
            "{}: акт про брак {}, «{}»: акт нарахував ПЗ з ПДВ від {} матеріалів — {}, а за фактичною собівартістю матеріалів у браку {}, ПЗ {}. База на {} {sign}, ПЗ — на {} {sign} (п. 189.1 ПКУ)",
            self.name(),
            act.number,
            cost.name,
            money(charged.base),
            money(charged.vat),
            money(actual.base),
            money(actual.vat),
            money((actual.base - charged.base).abs()),
            money((actual.vat - charged.vat).abs()),
        );
        let link = Link::Document { id: act.id };
        Ok(Some(Diagnostic::from(Notice::new(code, text).link(link))))
    }
}
