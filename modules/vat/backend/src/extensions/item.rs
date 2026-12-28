//! The ordinary price of an item (п. 188.1 ПКУ: the base of the supply of own products is not lower
//! than the ordinary price, пп. 14.1.71 ПКУ) on the core card (`item`, the extension `Of<Item>`).
//! It holds: the fields that the core's minimum base reads, declared by the core
//! (`module_sdk_ledger::vat::min_base::OrdinaryPrice`, read typed) and placed here as a block; the
//! basis of the price; and the excise good flag (пп. «і» п. 201.1 ПКУ: its УКТ ЗЕД code is given in
//! full in the tax invoice).
//!
//! The card also warns about what a tax invoice would refuse or show wrong later: a code that the
//! invoice does not take ([`CardCode`]), and tobacco goods at a taxed rate (п. 197.27 ПКУ).

use module_sdk_ledger::catalog::{CatalogFilter, PAGE_MAX};
use module_sdk_ledger::core_catalogs::{ItemData, ItemKind};
use module_sdk_ledger::extension::{Checks, Draft, Extension, Of, Phase, Read};
use module_sdk_ledger::kinds::{Item, Organization};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{CatalogFields, Kind, NoTables, TypedRow};
use module_sdk_ledger::vat::min_base::OrdinaryPrice;
use module_sdk_ledger::vat::{VatRate, VatRateKind};

use crate::domain::rows::{CodeBreach, FullCode, code_requirement};
use crate::model::retail_price_goods;
use crate::rules::notices::VatNotice;

/// The fields the module adds to the card of an item.
#[derive(CatalogFields, Debug, Clone, PartialEq)]
#[fields(classified)]
pub struct VatOnItem {
    // п. 188.1 ПКУ (пп. 14.1.71 ПКУ): the ordinary price and its date. The minimum base of the core
    // reads these fields, so the core declares them
    // (`module_sdk_ledger::vat::min_base::OrdinaryPrice`) and reads them typed; here they stand on
    // the card, in their place.
    #[field(flatten)]
    pub ordinary: OrdinaryPrice,
    // protected: the basis of the price is a detail for the inspector; no posting reads it.
    #[field(
        protected,
        label = "Звичайна ціна: підстава",
        hint = "Прайс-лист, наказ, дані про ціни (пп. 14.1.71 ПКУ)",
        facet = "Ціни"
    )]
    pub ordinary_price_basis: Option<String>,
    // пп. «і» п. 201.1 ПКУ: the code of an excise good is given in the tax invoice in full;
    // posting_input: the lines of a tax invoice read it (`mod-vat` rows)
    #[field(
        posting_input,
        label = "Підакцизний товар",
        default_value(json!(false)),
        hint = "Для підакцизного товару (ст. 215 ПКУ) код УКТ ЗЕД у податковій накладній зазначається повністю, 10 знаків (пп. «і» п. 201.1 ПКУ)"
    )]
    pub excise_goods: bool,
}

/// What a card says about the code of УКТ ЗЕД / ДКПП in a tax invoice.
#[derive(Debug, Clone, Default)]
pub(crate) struct CardCode {
    /// The code: the ДКПП one of a service when the card has it, else the УКТ ЗЕД one.
    pub(crate) code: Option<String>,
    /// Why the invoice gives it in full.
    pub(crate) full: Option<FullCode>,
    /// The field of the code.
    field: &'static str,
}

impl CardCode {
    /// The code of `card`. A blank mark means not set; a value that is not a mark is an error of its
    /// field.
    pub(crate) fn of(card: &CatalogItem) -> Result<Self> {
        let f = ItemData::F;
        let text =
            |code: Option<String>| code.map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
        let uktzed = text(card.data.read(f.uktzed)?);
        if card.data.read(f.kind)? == Some(ItemKind::Service) {
            let dkpp = text(card.data.read(f.dkpp)?);
            let field = if dkpp.is_some() {
                f.dkpp.name()
            } else {
                f.uktzed.name()
            };
            return Ok(CardCode {
                code: dkpp.or(uktzed),
                full: None,
                field,
            });
        }

        let full = if card.data.flag_at(f.imported)? {
            Some(FullCode::Imported)
        } else if card.data.flag_at(VatOnItem::F.excise_goods)? {
            Some(FullCode::Excise)
        } else {
            None
        };
        Ok(CardCode {
            code: uktzed,
            full,
            field: f.uktzed.name(),
        })
    }

    /// Why a tax invoice would refuse the code, for the card.
    fn problem(&self) -> Option<String> {
        let code = self.code.as_deref()?;
        let rule = match code_requirement(code, self.full)? {
            CodeBreach::ShortDkpp => {
                "код послуги за ДКПП — не менше ніж чотири перші цифри".to_string()
            }
            CodeBreach::Level => format!(
                "код УКТ ЗЕД має 4, 6, 8 або 10 знаків, а тут {}",
                code.len()
            ),
            CodeBreach::NotFull(FullCode::Imported) => {
                "для ввезеного товару код УКТ ЗЕД зазначається повністю, 10 знаків".to_string()
            }
            CodeBreach::NotFull(FullCode::Excise) => {
                "для підакцизного товару код УКТ ЗЕД зазначається повністю, 10 знаків".to_string()
            }
        };
        Some(format!(
            "З кодом {code} податкова накладна не проведеться: {rule} (пп. «і» п. 201.1 ПКУ). Виправте код тут, щоб не виправляти його в кожній накладній"
        ))
    }
}

/// The hint about the exemption of tobacco goods with the maximum retail price at a taxed rate.
fn taxed_tobacco(r: &dyn BoundedReads, card: &CatalogItem) -> Result<Option<String>> {
    let f = ItemData::F;
    let taxed = card
        .data
        .read(f.vat_rate)?
        .is_some_and(|rate: VatRate| rate.kind() == VatRateKind::Taxed);
    let code = card.data.read_or_default(f.uktzed)?;
    // The first supply of the producer and of the importer is taxed, so the rate of own products and
    // of imported goods may be right.
    let resold = matches!(card.data.read(f.kind)?, None | Some(ItemKind::Goods))
        && !card.data.flag_at(f.imported)?;
    if !taxed || !resold {
        return Ok(None);
    }
    // now: a card has no date of its own; the advice is about the goods sold from today.
    if !retail_price_goods::lists(r, r.app().today(), &code)? {
        return Ok(None);
    }
    Ok(Some(format!(
        "Товар з кодом {code} продається за максимальною роздрібною ціною: його постачання звільнене від ПДВ, якщо продавець не виробник, не пов'язана з ним особа і не імпортер на першому постачанні (п. 197.27 ПКУ). Тоді виберіть ставку «Звільнено від ПДВ» і впишіть код пільги"
    )))
}

/// Whether an organization of the database is a VAT payer today: without one nobody issues tax
/// invoices, and the rate is not on the card.
fn any_vat_payer(r: &dyn BoundedReads) -> Result<bool> {
    let organizations = CatalogFilter {
        catalog_type: Organization::CODE.to_string(),
        is_group: Some(false),
        limit: Some(PAGE_MAX),
        ..Default::default()
    };
    let today = r.app().today();
    for org in r.catalog_page(&organizations)?.0 {
        if !org.deletion_mark && r.is_vat_payer(&org.id, today)? {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Extension for VatOnItem {
    type On = Of<Item>;
    type Fields = Self;
    type Tables = NoTables;

    fn check(
        r: &dyn BoundedReads,
        on: &Read<Self>,
        _ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        if on.item.is_group {
            return Ok(());
        }

        let code = CardCode::of(&on.item)?;
        let (problem, hint) = (code.problem(), taxed_tobacco(r, &on.item)?);
        if (problem.is_none() && hint.is_none()) || !any_vat_payer(r)? {
            return Ok(());
        }

        if let Some(problem) = problem {
            out.notice(
                Notice::new(VatNotice::ItemCodeRefusedByInvoice, problem)
                    .at(format!("data.{}", code.field)),
            );
        }

        if let Some(hint) = hint {
            out.notice(
                Notice::new(VatNotice::ItemTobaccoTaxed, hint)
                    .at(format!("data.{}", ItemData::F.vat_rate.name())),
            );
        }
        Ok(())
    }
}
