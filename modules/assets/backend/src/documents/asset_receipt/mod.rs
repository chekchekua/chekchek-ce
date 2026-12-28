//! «Надходження необоротних активів»: Dt 152/153/154 Ct 631 (cost without VAT), Dt 644 Ct 631
//! (VAT), the offset of the advance paid (Dt 631 Ct 371) and the registers `settlements` (+,
//! supplier) and `vat_events` (in, shipment). The supplier and advance accounts, the advance offset
//! and the settlements movement come from the core settlements service
//! (`module_sdk_ledger::settlements`).
//!
//! **A contract in a foreign currency**: row amounts are in the contract currency. The initial cost
//! in hryvnias (НП(С)БО 21 п. 5, 6; НП(С)БО 7 п. 8, НП(С)БО 8 п. 10) is valued the same way as in
//! trade (`module_sdk_ledger::settlements::supply_valuation`): the part covered by an earlier advance
//! (371) at the hryvnias of that advance, the rest at the NBU rate of the date of recognition. For
//! a nonresident the debt goes to 632 (the side, not the currency, decides) with the currency
//! amount, the advance is offset Дт 632 Кт 371 with that amount, and the movement of `settlements`
//! carries both. A nonresident charges no Ukrainian VAT. The VAT on imported equipment is charged
//! on the date the customs declaration is filed for customs clearance (п. 187.8 ПКУ). The VAT on a
//! licence or another intangible asset, a service with the place of supply in Ukraine (пп. «а» п.
//! 186.3 ПКУ), is charged by the recipient with its own tax invoice of type 14 on the earlier of
//! the payment and the supply document (абзац третій п. 187.8, п. 208.2 ПКУ; a royalty is not an
//! object of VAT, пп. 196.1.6). Both are separate documents, and the receipt warns about them.
//!
//! **A supplier who is a natural person**: the buyer of movable property (a passenger car, a
//! motorcycle, a moped or another vehicle) is the seller's tax agent (п. 173.3 ПКУ). The core
//! fields «Майно фізичної особи» … ([`module_sdk_ledger::movable_sale::PersonSaleFields`]) compute
//! the ПДФО and the military levy at the rates of п. 173.1, 173.2 ПКУ, and the posting withholds
//! them with Дт 631 Кт 641 / 642. The debt to the seller (631, `settlements`) is the price less the
//! taxes, and the 4ДФ shows the income from the purchase (ознака 105).

pub mod print {
    pub mod receipt_note;
}

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::caps::VatSide;
use module_sdk_ledger::core_catalogs::PURCHASE_CONTRACTS;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::movable_sale::Purchase;
use module_sdk_ledger::movable_sale::SaleStatement;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, Kind, Ref, TypedRow,
};
use module_sdk_ledger::vat::VatRate;
use module_sdk_ledger::vat::VatRates;
use module_sdk_ledger::{settlements, settlements::Side};

use super::common::{
    AssetSource, ContractCurrencyFields, VatLine, check_contract, check_rows,
    counterparty_is_vat_payer, draft_card, draft_valuation, operating_currency_contract, path,
    put_contract_currency, recalc_vat_rows, row_msg,
};
use super::{ASSETS, ASSETS_LABEL};
use crate::model::choice::{AssetState, asset_choices};
use crate::rules::notices::AssetsNotice;
use module_sdk_ledger::notice::Notice;

mod posting;

module_sdk_ledger::document_kind!(
    /// «Надходження необоротних активів».
    pub AssetReceipt = "assets.receipt"
);
module_sdk_ledger::typed_document!(
    AssetReceipt => header = ReceiptHeader, tables = ReceiptTables, totals = ReceiptTotals
);

/// Code of the document type.
pub const RECEIPT: &str = AssetReceipt::CODE;

/// The header of «Надходження необоротних активів».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ReceiptHeader {
    /// The supplier: the deal party of the purchase, filled from the contract.
    #[field(
        label = "Постачальник",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.contract.name()),
        party(role = SUPPLIER, settles)
    )]
    pub counterparty: Ref<Counterparty>,
    #[field(
        label = "Договір",
        ctor = super::common::asset_contract(Self::F.counterparty.name(), PURCHASE_CONTRACTS),
        meta = module_sdk_ledger::settlements::main_contract::deal_field
    )]
    pub contract: Ref<Contract>,
    #[field(label = "Номер документа постачальника")]
    pub incoming_number: Option<String>,
    #[field(label = "Дата документа постачальника")]
    pub incoming_date: Option<Date>,
    /// The movable property of a supplier who is a natural person and the taxes withheld from their
    /// income (п. 173.3 ПКУ; the core service `module_sdk_ledger::movable_sale`).
    #[field(flatten)]
    pub person_sale: module_sdk_ledger::movable_sale::PersonSaleFields,
    /// The currency of a contract in a foreign currency and its NBU rate.
    #[field(flatten)]
    pub currency: ContractCurrencyFields,
}

/// A row of «Необоротні активи»: the asset bought and its price (in the contract currency).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ReceiptLine {
    #[field(
        key,
        label = "Необоротний актив",
        meta = |f| asset_choices(
            f,
            &[AssetState::New, AssetState::InUse],
            "Необоротний актив «{value}» утримується для продажу або вже вибув; оприбуткуйте новий об'єкт окремою карткою",
        )
    )]
    pub asset: Ref<FixedAsset>,
    #[field(label = "Сума без ПДВ")]
    pub amount: Amount,
    // By the status of the supplier and the contract (`common::LINE_RATE`).
    #[field(
        label = "Ставка ПДВ",
        derived(crate::documents::common::LINE_RATE, &["asset", "counterparty", "contract"])
    )]
    pub vat_rate: VatRate,
    #[field(label = "ПДВ", read_only)]
    pub vat: Option<Amount>,
    #[field(label = "Сума з ПДВ", read_only)]
    pub total: Option<Amount>,
}

impl VatLine for ReceiptLine {
    fn net(&self) -> Amount {
        self.amount
    }
    fn rate(&self) -> Option<VatRate> {
        Some(self.vat_rate)
    }
    fn set_vat(&mut self, vat: Amount, total: Amount) {
        (self.vat, self.total) = (Some(vat), Some(total));
    }
}

/// A draft row: a blank amount counts as zero, as in the recalculation.
impl VatLine for ReceiptLineDraft {
    fn net(&self) -> Amount {
        // saturate: a blank amount of a draft row is zero, as in the VAT recalculation
        self.amount.unwrap_or(Amount::ZERO)
    }
    fn rate(&self) -> Option<VatRate> {
        self.vat_rate
    }
    fn set_vat(&mut self, vat: Amount, total: Amount) {
        (self.vat, self.total) = (Some(vat), Some(total));
    }
}

/// The table parts of «Надходження необоротних активів».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct ReceiptTables {
    #[table(label = ASSETS_LABEL)]
    pub assets: Vec<ReceiptLine>,
}

/// The totals (sums of the lines in the contract currency, not shown under the form) and, for a
/// contract in a foreign currency, the debt in hryvnias that the posting books (`totalUah`:
/// [`valuation_of`]).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct ReceiptTotals {
    #[field(no_meta)]
    pub amount: Option<Amount>,
    #[field(no_meta)]
    pub vat: Option<Amount>,
    #[field(no_meta)]
    pub total: Option<Amount>,
    #[field(no_meta)]
    pub total_uah: Option<Amount>,
}

/// The labels of the totals: in the currency of the contract and the debt in hryvnias.
const TOTAL_LABELS: [(&str, &str); 4] = [
    module_sdk_ledger::meta::total_labels::AMOUNT,
    module_sdk_ledger::meta::total_labels::VAT,
    module_sdk_ledger::meta::total_labels::TOTAL,
    ("totalUah", "Усього, грн"),
];

impl DocumentType for AssetReceipt {
    fn meta(&self) -> DocumentTypeMeta {
        let (line, totals) = (ReceiptLine::F, ReceiptTotals::F);
        DocumentTypeMeta::of(
            RECEIPT,
            "Надходження необоротних активів",
            "Надходження необоротних активів",
        )
        .total_labels(&TOTAL_LABELS)
        .moves(&[settlements::REGISTER, module_sdk_ledger::vat::VAT_EVENTS])
        // The supplier sells: the rate of the lines follows its status.
        .capability(Cap::VatSide(VatSide::SUPPLIER))
        // A purchase: the supplier's tax invoice for the asset is registered from it («Ввести на
        // підставі», the field «Документ надходження» of the incoming tax invoice), and the payment
        // to the supplier is entered from it (п. 198.2, 198.6 ПКУ).
        .capability(Cap::Supply(Side::Supplier))
        // A purchase of non-current assets: the VAT module marks its tax invoice with «+» in Д1
        // (table 2.1 графа 5, table 2.2 графа 3.2 of the form, наказ Мінфіну № 21).
        .capability(Cap::AssetAcquisition)
        // A natural person may sell the asset: the buyer then withholds their ПДФО and military
        // levy (п. 173.3 ПКУ; the core reads the purchase for the 4ДФ, ознака 105).
        .capability(Cap::PersonPropertyPurchase)
        .number_prefix("НА-")
        // The totals are sums of the lines (`engine.document_lines_equal_totals`).
        .lines_total(totals.amount.name(), ASSETS, line.amount.name())
        .lines_total(totals.vat.name(), ASSETS, line.vat.name())
        .lines_total(totals.total.name(), ASSETS, line.total.name())
        .header_of::<ReceiptHeader>()
        // Semantic groups: the supplier and the contract are the receipt itself; for a seller who
        // is a natural person, the sale is stated and the taxes are computed.
        .facet("Підстава", &["incomingNumber", "incomingDate"])
        .facet(
            "Продавець — фізична особа",
            module_sdk_ledger::movable_sale::STATEMENT_FACET,
        )
        .facet(
            "Міжнародний договір",
            module_sdk_ledger::movable_sale::TREATY_FACET,
        )
        .facet(
            "Продавець сплатив податки",
            module_sdk_ledger::movable_sale::PAID_HIMSELF_FACET,
        )
        .facet(
            "Податки",
            &[
                "sellerIncome",
                "sellerPdfoRate",
                "sellerPdfo",
                "sellerMilitaryLevy",
                "sellerNet",
            ],
        )
        .tables_of::<ReceiptTables>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        // saturate(input): `fill` reads a form, a card or a draft before it is saved; the generic
        // check on save reports a malformed field
        let h = ReceiptHeader::read_draft(&doc.header).value;
        // A supplier that is not a VAT payer charges no VAT (п. 198.6 ПКУ).
        let charged = counterparty_is_vat_payer(ctx, h.counterparty, doc.date)?;
        let table = ReceiptTables::F.assets;
        let mut lines = doc.table_draft(table).strict()?;
        let rates = VatRates::on(ctx, doc.date)?;
        let (net, vat) = recalc_vat_rows(&rates, &mut lines, charged);
        let (line, totals) = (ReceiptLine::F, ReceiptTotals::F);
        for (row, l) in doc.rows_mut(table.name()).iter_mut().zip(&lines) {
            row.write_opt(line.vat, l.vat);
            row.write_opt(line.total, l.total);
        }
        doc.totals.write(totals.amount, net);
        doc.totals.write(totals.vat, vat);
        doc.totals.write(totals.total, net + vat);
        // The taxes of a seller who is a natural person (п. 173.3 ПКУ) are computed on the price
        // with VAT.
        let org = doc.org;
        module_sdk_ledger::movable_sale::fill(
            ctx,
            &org,
            doc.date,
            h.counterparty,
            &mut doc.header,
            net + vat,
        )?;
        // «Усього, грн» of a contract in a foreign currency is the debt that the posting books.
        doc.totals.unset(totals.total_uah);
        if put_contract_currency(ctx, doc, h.contract)?
            && let (Some(cp), Some(contract)) = (h.counterparty, h.contract)
        {
            // A draft the posting refuses (no rate of the date yet) has no hryvnias.
            let v = draft_valuation(ctx, doc, cp, contract, Side::Supplier, net + vat);
            if let Some(v) = module_sdk_ledger::unless_refused(v)? {
                doc.totals.write(totals.total_uah, v.total_uah);
            }
        }
        Ok(())
    }

    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        // saturate(input): `check` reads a form, a card or a draft before it is saved; the generic
        // check on save reports a malformed field
        let h = ReceiptHeader::read_draft(&doc.header).value;
        // saturate(input): `check` reads a form, a card or a draft before it is saved; the generic
        // check on save reports a malformed field
        let lines = doc.table_draft(ReceiptTables::F.assets).value;
        // A natural person sells the asset, so the buyer is the tax agent (п. 173.3 ПКУ). A
        // nonresident person and a ФОП selling a vehicle get their notices.
        let purchase = Purchase::of_rows(&lines, |l| match l.asset {
            Some(asset) => module_sdk_ledger::movable_sale::is_vehicle_asset(ctx, asset.id()),
            None => Ok(false),
        })?;
        out.notices(module_sdk_ledger::movable_sale::seller_warnings(
            ctx,
            &doc.org,
            doc.date,
            (h.counterparty, ReceiptHeader::F.counterparty.name()),
            &doc.header,
            purchase,
        )?);
        // A line of a supplier who is not a VAT payer bears `NON_PAYER`
        // (`apply_line_rates` of the platform).
        let with_vat = lines.iter().any(|l| {
            l.vat_rate
                .is_some_and(|r| r == VatRate::NonPayer || r.is_taxed())
        });
        // A foreign-currency contract of operating activity books the exchange differences of the
        // debt for the asset on 714 / 945.
        if let Some(name) = operating_currency_contract(ctx, h.contract)? {
            out.notice(Notice::on(
                AssetsNotice::ReceiptCurrencyContractOperating,
                FieldError::new(
                ReceiptHeader::F.contract.name(),
                format!(
                    "У договорі «{name}» у валюті не вказано вид діяльності «Інвестиційна»: курсові різниці боргу постачальнику буде віднесено до інших операційних доходів і витрат (714 / 945), а оплати — до операційної діяльності звіту про рух грошових коштів. Придбання необоротних активів — інвестиційна діяльність (НП(С)БО 1 розд. I п. 3), курсові різниці за нею — інші доходи і витрати (744 / 974, НП(С)БО 21 п. 8 абз. 3). Вид діяльності змінюють у картці договору"
                ),
            )));
        }
        // A nonresident charges no Ukrainian VAT: the VAT of the operation is another document
        // (п. 187.8, 208.2 ПКУ).
        if let Some(cp) = h.counterparty
            && settlements::is_nonresident(ctx, &cp.id())?
        {
            let mut intangible = false;
            let mut tangible = false;
            for l in &lines {
                if let Some(card) = draft_card(ctx, l.asset)? {
                    if card.is_intangible() {
                        intangible = true;
                    } else {
                        tangible = true;
                    }
                }
            }
            if intangible && ctx.is_vat_payer(&doc.org, doc.date)? {
                out.notice(Notice::on(
                    AssetsNotice::NonresidentIntangibleVat,
                    FieldError::new(
                        ReceiptHeader::F.counterparty.name(),
                        NONRESIDENT_INTANGIBLE_VAT,
                    ),
                ));
            }
            if tangible {
                out.notice(Notice::on(
                    AssetsNotice::NonresidentImportVat,
                    FieldError::new(ReceiptHeader::F.counterparty.name(), NONRESIDENT_IMPORT_VAT),
                ));
            }
            return Ok(());
        }
        if !with_vat {
            return Ok(());
        }
        if !counterparty_is_vat_payer(ctx, h.counterparty, doc.date)? {
            out.notice(Notice::on(
                    AssetsNotice::SupplierNotVatPayer,
                    FieldError::new(
                ReceiptHeader::F.counterparty.name(),
                "Постачальник не є платником ПДВ (картка контрагента): ПДВ не виділяється і податкового кредиту немає (п. 198.6 ПКУ). Якщо постачальник зареєстрований платником ПДВ, позначте це в його картці",
            ),
                ));
        } else if !ctx.is_vat_payer(&doc.org, doc.date)? {
            out.notice(Notice::on(
                    AssetsNotice::OrgNotVatPayer,
                    FieldError::new(
                ASSETS,
                "Організація не є платником ПДВ: ПДВ постачальника включено до первісної вартості активу (НП(С)БО 7 п. 8), податкового кредиту немає (п. 198.1 ПКУ)",
            ),
                ));
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        posting::post(ctx, doc)
    }
}

/// The warning of a licence or another intangible asset of a nonresident (пп. «а» п. 186.3, абзац
/// третій п. 187.8, п. 208.2 ПКУ).
const NONRESIDENT_INTANGIBLE_VAT: &str = "Постачальник — нерезидент: ПДВ у документі не нараховується, податкової накладної нерезидент не складає. Ліцензія чи інший нематеріальний актив від нерезидента — послуга з місцем постачання в Україні (пп. 14.1.185, пп. «а» п. 186.3 ПКУ): податок нараховує отримувач — платник ПДВ (п. 180.2, 208.2 ПКУ). Він складає податкову накладну типу 14 на дату списання коштів в оплату або на дату документа про постачання, залежно від того, що відбулося раніше (абзац третій п. 187.8 ПКУ); база — договірна вартість за курсом НБУ на цю дату (п. 190.2 ПКУ); податковий кредит — на дату складення цієї накладної, якщо її зареєстровано в ЄРПН (п. 198.2, 201.12 ПКУ). Складіть «Податкову накладну» з видом «14 — Складена отримувачем (покупцем) послуг від нерезидента» окремим документом. Якщо платіж за договором є роялті (пп. 14.1.225 ПКУ), він не є об'єктом оподаткування ПДВ (пп. 196.1.6 ПКУ) і податкова накладна не складається";

/// The warning of an import of a tangible asset from a nonresident (п. 187.8 ПКУ).
const NONRESIDENT_IMPORT_VAT: &str = "Постачальник — нерезидент: ПДВ у документі не нараховується, податкової накладної нерезидент не складає. Ввезення обладнання чи іншого матеріального активу оподатковується під час митного оформлення: податкові зобов'язання виникають на дату подання митної декларації для митного оформлення (п. 187.8 ПКУ), база — договірна вартість, але не нижче митної, з митом і акцизним податком (п. 190.1 ПКУ); податковий кредит — на дату сплати податку за митною декларацією (п. 198.2, 201.12 ПКУ). ПДВ і мито відобразіть окремим документом за митною декларацією; ввізне мито входить до первісної вартості активу (НП(С)БО 7 п. 8)";

/// The invariants of «Надходження необоротних активів» (`module_sdk_ledger::typed::DocInvariants`):
/// rows of assets with a positive amount and a contract of the supplier (in hryvnias if the seller
/// is a natural person).
impl DocInvariants for AssetReceipt {
    type Reading = DocDraft<AssetReceipt>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let (h, lines) = (&doc.header, &doc.tables.assets);
        check_rows(lines.iter().map(|l| l.asset), errors);
        for (i, l) in lines.iter().enumerate() {
            if !l.amount.is_some_and(|v| v.is_positive()) {
                errors.push(FieldError::new(
                    path(i, ReceiptLine::F.amount.name()),
                    row_msg(i, "сума має бути більшою за нуль"),
                ));
            }
        }
        // A natural person selling the asset needs one asset, a complete statement and the РНОКПП
        // (п. 173.2, 173.3 ПКУ).
        errors.extend(module_sdk_ledger::movable_sale::check(
            ctx,
            &doc.doc,
            (h.counterparty, ReceiptHeader::F.counterparty.name()),
            (lines.len(), ASSETS),
        )?);
        if let (Some(cp), Some(contract)) = (h.counterparty, h.contract) {
            let contract_field = ReceiptHeader::F.contract.name();
            check_contract(ctx, &doc.doc.org, cp, contract, contract_field, errors)?;
            // A natural person sells for hryvnias: their income and the taxes withheld are in
            // hryvnias (п. 173.1, 173.3 ПКУ), as in a purchase of goods.
            if SaleStatement::of_header(&doc.doc.header)?.is_some()
                && module_sdk_ledger::fx::contract_is_foreign(ctx, &contract.id())?
            {
                errors.push(FieldError::new(
                    contract_field,
                    "Придбання рухомого майна у фізичної особи з утриманням податків оформлюється за договором у гривні: дохід продавця і податки рахуються в гривнях (п. 173.1, 173.3 ПКУ)",
                ));
            }
        }
        Ok(())
    }
}

/// A base document («на підставі») that supplies the assets received.
impl AssetSource for AssetReceipt {
    fn row_assets(basis: &DocDraft<Self>) -> Vec<Option<Ref<FixedAsset>>> {
        basis.tables.assets.iter().map(|l| l.asset).collect()
    }
}

/// Registers the print form of the document.
pub(crate) fn register_print_forms(m: &mut ModuleBuilder<'_>) {
    m.print_form(print::receipt_note::ReceiptNote);
}
