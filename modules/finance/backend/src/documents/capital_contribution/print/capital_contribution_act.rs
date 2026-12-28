//! «Акт приймання-передачі майна до статутного капіталу» (`finance.capital_contribution_act`): the
//! default print form of «Внесок майна до статутного капіталу». The participant hands the property over
//! at the value the participants agreed, and the company receives it.

use module_sdk_ledger::core_catalogs::ItemData;
use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::kinds::{Counterparty, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    PartyPerson, data,
    data::{Col, Table},
    format,
};
use module_sdk_ledger::typed::{FieldSet, Kind, Ref, TypedRow};

use crate::documents::capital_contribution::{
    CapitalContribution, ContributionHeader, ContributionTables, ContributionTotals,
};
use crate::model::draft::or_zero;
use crate::print::capital::{CapitalForm, source};
use crate::print::common::or_blank;

/// Code of the form.
pub const CAPITAL_CONTRIBUTION_PRINT: &str = "finance.capital_contribution_act";

const TITLE: &str = "Акт приймання-передачі майна до статутного капіталу";

pub struct CapitalContributionAct;

impl PrintForm for CapitalContributionAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(CAPITAL_CONTRIBUTION_PRINT, TITLE)
            .document(CapitalContribution::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "акт друкується з документа «Внесок майна до статутного капіталу»",
            ));
        };
        let h = ContributionHeader::read_draft(&doc.header).strict()?;
        let totals = ContributionTotals::read_draft(&doc.totals).strict()?;
        let total = or_zero(totals.total);

        let names = ctx.names();
        let mut info = vec![
            ("Учасник", names.get(&or_blank(h.counterparty))),
            ("Рішення учасників", or_blank(h.decision)),
        ];
        if let (Some(valuation), Some(vat)) = (h.valuation, totals.vat.filter(|v| v.is_positive()))
        {
            info.push((
                "ПДВ",
                format!("{} ({})", format::amount(vat), valuation.label()),
            ));
        }
        source(
            ctx,
            doc,
            CapitalForm {
                title: TITLE,
                info,
                rows: property(ctx, doc, total, totals.vat.is_some_and(|v| v.is_positive()))?,
                total,
                note: "Майно внесено за справедливою вартістю, погодженою учасниками товариства (НП(С)БО 7 п. 10, НП(С)БО 9 п. 11).",
                from: Some(("Передав", participant(ctx, doc, h.counterparty)?)),
            },
        )
    }
}

/// Who signs for the participant: the participant itself if it is a natural person. The signatory of a
/// company is not known to the program and is filled in by hand.
fn participant(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    counterparty: Option<Ref<Counterparty>>,
) -> Result<SignatoryName> {
    let Some(counterparty) = counterparty else {
        return Ok(SignatoryName::BLANK);
    };
    let party = ctx.party(&counterparty.id(), doc.date)?;
    Ok(match party.person {
        Some(PartyPerson::Person | PartyPerson::Entrepreneur) => SignatoryName::of(&party.name),
        _ => SignatoryName::BLANK,
    })
}

/// The unit of an item, blank without one.
fn unit_of(ctx: &PrintCtx<'_>, item: Option<Ref<Item>>) -> Result<String> {
    let Some(item) = item else {
        return Ok(String::new());
    };
    let unit = match ctx.catalog_item_opt(&item.id())? {
        Some(card) => card.data.read(ItemData::F.unit)?,
        None => None,
    };
    match unit {
        Some(unit) => ctx.repr(&unit.id().to_string()),
        None => Ok(String::new()),
    }
}

/// The property handed over, with the units of measure (ст. 9 ч. 2 Закону № 996-XIV).
fn property(ctx: &PrintCtx<'_>, doc: &Document, total: Amount, with_vat: bool) -> Result<Value> {
    let names = ctx.names();
    let mut t = Table::new(vec![
        Col::center("№"),
        Col::text("Майно", 4),
        Col::center("Од. вим."),
        Col::number("Кількість"),
        Col::number("Погоджена вартість"),
    ]);
    let mut n = 0;
    let mut row =
        |t: &mut Table, name: String, unit: String, qty: String, amount: Option<Amount>| {
            n += 1;
            t.row(vec![
                n.to_string(),
                name,
                unit,
                qty,
                or_blank(amount.map(format::amount)),
            ]);
        };

    for r in doc.table_draft(ContributionTables::F.assets).strict()? {
        row(
            &mut t,
            names.get(&or_blank(r.asset)),
            "шт".into(),
            "1".into(),
            r.agreed_value,
        );
    }
    for r in doc.table_draft(ContributionTables::F.goods).strict()? {
        row(
            &mut t,
            names.get(&or_blank(r.item)),
            unit_of(ctx, r.item)?,
            or_blank(r.qty.map(format::qty)),
            r.agreed_value,
        );
    }

    t.bold_row(vec![
        String::new(),
        if with_vat {
            "Разом із ПДВ"
        } else {
            "Разом"
        }
        .into(),
        String::new(),
        String::new(),
        format::amount(total),
    ]);
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok(t.to_json())
}
