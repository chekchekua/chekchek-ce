//! The month that a payment of ПДВ is for: the field of an entrepreneur on the general system on the
//! payment of a tax from a bank account. The expenses of the book follow it: the ПДВ of a
//! registered payer is no expense whenever it is paid (пп. 177.4.3 ПКУ,
//! `crate::domain::tax_expense::VatOf`).

use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::extension::{Anchor, Checks, Draft, Extension, Phase, Read, States};
use module_sdk_ledger::field_states::FieldState;
use module_sdk_ledger::format;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kinds::Tax;
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{TaxPaymentBank, TaxPaymentOp, TaxPaymentView};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{ByCap, DocFields, NoTables, Ref};

use crate::domain::tax_expense::{Standing, VatOf};
use crate::model::status::{System, Timeline, org_kind};
use crate::queries::paid_taxes::standing_of;
use crate::rules::notices::FopNotice;

/// The module's field on a payment of a tax.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct VatPaymentMonth {
    #[field(
        label = "ПДВ за місяць",
        hint = "Для витрат ФОП на загальній системі. ПДВ за місяць, у якому ФОП був платником ПДВ, — не витрата, коли б його не сплатили (пп. 177.4.3 ПКУ). За квартал або за останній період перед анулюванням укажіть останній місяць, у якому діяла реєстрація",
        visible_when(Condition::field_in(TaxPaymentView::F.operation, &[TaxPaymentOp::TaxPayment.code()]))
    )]
    pub vat_month: Option<Period>,
}

/// The month that the payment `doc` names.
pub fn month_of(doc: &Document) -> Result<Option<Period>> {
    Ok(doc.ext_draft::<VatPaymentMonth>().strict()?.vat_month)
}

/// The timeline of an entrepreneur on the general system on the date of the payment of ПДВ; `None`
/// for any other payment.
fn of_vat(
    r: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    tax: Option<Ref<Tax>>,
) -> Result<Option<Timeline>> {
    let Some(tax) = tax else {
        return Ok(None);
    };
    // The payment itself reports a tax that is not in the catalog.
    let Some(card) = r.catalog_item_opt(&tax.id())? else {
        return Ok(None);
    };
    if standing_of(&card)? != Standing::Vat || org_kind(r, &doc.org)? == OrgKind::Legal {
        return Ok(None);
    }
    let timeline = Timeline::load(r, &doc.org)?;
    let general = timeline
        .on(doc.date)
        .map(OnDate::into_value)
        .is_some_and(|s| s.system == System::General);
    Ok(general.then_some(timeline))
}

impl Extension for VatPaymentMonth {
    type On = ByCap<TaxPaymentBank>;
    type Fields = Self;
    type Tables = NoTables;
    // Before the amount: the places around the tax are taken by the other modules.
    const ANCHOR: Anchor = Anchor::Before(TaxPaymentView::F.amount.name());

    fn states(
        r: &dyn module_sdk_ledger::BoundedReads,
        on: &Read<Self>,
        _ext: &Draft<Self>,
        out: &mut States<Self>,
    ) -> Result<()> {
        if on.view.operation == Some(TaxPaymentOp::TaxPayment)
            && of_vat(r, &on.doc, on.view.tax)?.is_none()
        {
            out.state(Self::F.vat_month.name(), FieldState::hidden());
        }
        Ok(())
    }

    /// Asks for the month when the registration changed and the payment does not name it.
    fn check(
        r: &dyn module_sdk_ledger::BoundedReads,
        on: &Read<Self>,
        ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        if phase != Phase::Edit || on.view.operation != Some(TaxPaymentOp::TaxPayment) {
            return Ok(());
        }
        let Some(timeline) = of_vat(r, &on.doc, on.view.tax)? else {
            return Ok(());
        };
        if timeline.vat_of(on.doc.date, ext.vat_month) == VatOf::Unclear {
            out.notice(unclear(on.view.amount));
        }
        Ok(())
    }
}

/// The payment of ПДВ whose period is not known.
fn unclear(amount: Option<Amount>) -> Notice {
    let sum = amount.map_or_else(String::new, |a| format!(" {} грн", format::amount(a)));
    Notice::new(
        FopNotice::VatPaymentMonthUnknown,
        format!(
            "Реєстрація платником ПДВ змінювалася, а за який місяць сплачено ПДВ{sum}, не вказано: до витрат суму не включено. Заповніть «ПДВ за місяць»"
        ),
    )
}
