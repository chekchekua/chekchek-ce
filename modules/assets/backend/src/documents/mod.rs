//! The documents of the module: one folder per document type with everything about it, namely the
//! metadata, the recalculation, the checks, the posting and its print forms (`print/`); `common`
//! holds the rules several documents share. Every document has the table of assets [`ASSETS`].
//!
//! Every primary document has the mandatory details of Art. 9 of Law 996-XIV (name, date, the
//! enterprise, the content and the extent of the operation, the responsible persons and their
//! signatures in the print form); the acts follow the samples of the standard forms ОЗ-1, ОЗ-2,
//! ОЗ-3 (наказ Мінстату від 29.12.1995 № 352, lost force by наказ Держстату від 22.10.2021 № 266)
//! and НА-1 (наказ Мінфіну від 22.11.2004 № 732), see `print/common.rs`.

pub mod asset_commissioning;
pub mod asset_count;
pub mod asset_disposal;
pub mod asset_held_for_sale;
pub mod asset_held_for_sale_valuation;
pub mod asset_improvement;
pub mod asset_opening;
pub mod asset_output;
pub mod asset_receipt;
pub mod asset_state_change;
pub mod asset_surplus;
pub mod asset_transfer;
pub mod asset_untaxed_use;
pub(crate) mod common;

pub use asset_commissioning::{AssetCommissioning, COMMISSIONING, CostTotal};
pub use asset_count::{AssetCount, COUNT, FILL_COUNT, fill_count};
pub use asset_disposal::{AssetDisposal, DISPOSAL, default_residual_account, residual_account_of};
pub use asset_held_for_sale::{AssetHeldForSale, HELD_FOR_SALE};
pub use asset_held_for_sale_valuation::{AssetHeldForSaleValuation, HELD_FOR_SALE_VALUATION};
pub use asset_improvement::{AssetImprovement, IMPROVEMENT, kind_label as improvement_kind_label};
pub use asset_opening::{AssetOpening, OPENING};
pub use asset_output::{AssetOutput, OUTPUT};
pub use asset_receipt::{AssetReceipt, RECEIPT};
pub use asset_state_change::{AssetStateChange, STATE_CHANGE};
pub use asset_surplus::{AssetSurplus, SURPLUS};
pub use asset_transfer::{AssetTransfer, TRANSFER};
pub use asset_untaxed_use::{AssetUntaxedUse, UNTAXED_USE};

use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::invariants::OPENING_ACCOUNT_ONLY_OPENING_DOCS;
use module_sdk_ledger::settlements::register;
use module_sdk_ledger::vat::supply::SellerCap;
use module_sdk_ledger::{ModuleBuilder, Placement, Visibility};

/// Table of assets used by every document of the module.
pub const ASSETS: &str = "assets";
/// Its label (used in row messages).
pub const ASSETS_LABEL: &str = "Необоротні активи";

/// The asset of a row of the table `assets`: the reference by which the documents of an asset are
/// read (a search key of the row, `#[field(key)]`, form B: the receipts, improvements and untaxed
/// uses of an asset).
pub const ASSET_ROW: &str = "assets.asset";

/// Registers the document types, then their print forms.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    common::register_derived(m);
    // Each type is declared in one chain: «тіло відповідає структурі» (every stored document of the
    // module is read with its structure, `engine.body_matches_structure`), the invariants of the
    // documents on their structures (`module_sdk_ledger::typed::DocInvariants`), «ввести на
    // підставі» (the new document takes the assets in the rows of its base document,
    // `module_sdk_ledger::typed::FromBasis`; the side and the date of the base document come from
    // the metadata) and the legal operations of the core's rules:
    // * the mirror of the core's settlements: a purchase of an asset and its sale move
    //   `settlements`;
    // * a non-current asset bought from a supplier who is not a VAT payer (п. 198.6 ПКУ): mod-vat
    //   names the receipt by its capability `ASSET_ACQUISITION`;
    // * «Введення залишків необоротних активів» is an opening: Дт 10x / 11x / 12x Кт 00, Дт 00 Кт
    //   13x, where 00 is the auxiliary account of the opening balances.
    m.document(AssetReceipt)
        .legal_paths(register::RULES)
        .typed::<AssetReceipt>()
        .invariants();
    m.document(AssetCommissioning)
        .typed::<AssetCommissioning>()
        .invariants()
        .based_on::<AssetReceipt>();
    m.document(AssetHeldForSale)
        .typed::<AssetHeldForSale>()
        .invariants()
        .based_on::<AssetCommissioning>()
        .based_on::<AssetOpening>();
    m.document(AssetDisposal)
        .legal_paths(register::RULES)
        .typed::<AssetDisposal>()
        .supply_lines(&[
            SellerCap::DisposesOfAssets,
            // The organization sells: the rate of the lines follows its status.
            SellerCap::Sells,
        ])
        .invariants()
        .based_on::<AssetCommissioning>()
        .based_on::<AssetOpening>()
        .based_on::<AssetHeldForSale>()
        .based_on::<AssetCount>();
    m.document(AssetOutput).typed::<AssetOutput>().invariants();
    m.document(AssetOpening)
        .legal_path(OPENING_ACCOUNT_ONLY_OPENING_DOCS)
        .typed::<AssetOpening>()
        .invariants()
        // An opening is a manual entry: it is left out of the bricks of its section and granted by
        // `manual_entries`.
        .restricted();
    m.contribute::<module_sdk_ledger::access::Grants>(OPENING_TO_MANUAL_ENTRIES);
    m.document(AssetImprovement)
        .place(crate::model::SECTION, 25)
        .typed::<AssetImprovement>()
        .invariants()
        .based_on::<AssetReceipt>()
        .based_on::<AssetCommissioning>()
        .based_on::<AssetOpening>();
    m.document(AssetHeldForSaleValuation)
        .place(crate::model::SECTION, 35)
        .typed::<AssetHeldForSaleValuation>()
        .invariants()
        .based_on::<AssetHeldForSale>();
    m.document(AssetStateChange)
        .place(crate::model::SECTION, 27)
        .typed::<AssetStateChange>()
        .invariants()
        .based_on::<AssetCommissioning>()
        .based_on::<AssetOpening>();
    m.document(AssetTransfer)
        .place(crate::model::SECTION, 26)
        .typed::<AssetTransfer>()
        .invariants()
        .based_on::<AssetCommissioning>()
        .based_on::<AssetOpening>();
    // п. 198.5 ПКУ: an asset starts being used in untaxed supplies without a sale.
    // Only a payer of VAT compensates a credit.
    m.menu(Menu::place(
        ItemRef::of::<AssetUntaxedUse>(),
        Placement::new(crate::model::SECTION, "documents", 28)
            .visible(Visibility::flag(module_sdk_ledger::ProfileFlag::VatPayer)),
    ));
    m.document(AssetUntaxedUse)
        .typed::<AssetUntaxedUse>()
        .invariants()
        .based_on::<AssetCommissioning>()
        .based_on::<AssetOpening>();
    m.document(AssetCount)
        .place(crate::model::SECTION, 45)
        .typed::<AssetCount>()
        .invariants();
    m.document(AssetSurplus)
        .place(crate::model::SECTION, 46)
        .typed::<AssetSurplus>()
        .invariants()
        .based_on::<AssetCount>();
    // The forms keep the order of `meta.printForms`: the opening note, the receipt, the
    // commissioning (ОЗ-1, НА-1), the output, the improvement (ОЗ-2), the disposal (ОЗ-3, the act
    // to the buyer), the reclassification and the rest. The inventory card is the form of the
    // report `assets.card` (`reports`).
    asset_opening::register_print_forms(m);
    asset_receipt::register_print_forms(m);
    asset_commissioning::register_print_forms(m);
    asset_output::register_print_forms(m);
    asset_improvement::register_print_forms(m);
    asset_disposal::register_print_forms(m);
    asset_held_for_sale::register_print_forms(m);
    asset_held_for_sale_valuation::register_print_forms(m);
    asset_state_change::register_print_forms(m);
    asset_untaxed_use::register_print_forms(m);
    asset_transfer::register_print_forms(m);
    asset_count::register_print_forms(m);
    asset_surplus::register_print_forms(m);
}

/// Every action of «Введення залишків необоротних активів» is in the core brick «Ручні операції й
/// введення залишків».
const OPENING_TO_MANUAL_ENTRIES: module_sdk_ledger::access::Grant =
    module_sdk_ledger::access::Grant::into_brick(
        module_sdk_ledger::access::bricks::MANUAL_ENTRIES,
        &[module_sdk_ledger::access::Part::doc::<AssetOpening>(
            module_sdk_ledger::access::Level::Work,
        )],
    );
