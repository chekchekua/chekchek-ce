//! Electronic forms of the DPS that the VAT module makes through `regforms`:
//!
//! * J1201016: податкова накладна (one file per issued `vat.tax_invoice`), [`j1201016`];
//! * J1201216: розрахунок коригування, додаток 2 (one file per `vat.tax_adjustment`), [`j1201216`];
//! * J0200126: декларація з ПДВ з додатками Д1 (J0200526), Д2 (J0215226), Д3 (J0299826) і Д4
//!   (J0299326), `crate::vat_return::regforms::j0200126`;
//! * J0217026: уточнюючий розрахунок з ПДВ (one file per `vat.correction`) with the annexes of the
//!   return marked «уточнюючий», `crate::vat_return::regforms::j0217026`;
//! * the same forms of an individual who is a VAT payer: F1201016, F1201216, F0200126 (Д1 F0200426,
//!   Д2 F0215226, Д3 F0299826, Д4 F0299326), F0217026.
//!
//! The fill functions only compute values: `regforms` orders the elements by the XSD, writes the
//! head, the file names and `LINKED_DOCS`, validates the file and keeps the journal of submissions.

mod cells;
pub mod j1201016;
pub mod j1201216;

use crate::domain::text;
use crate::invoices::registers::erpn;
use crate::invoices::registers::erpn::requisites;
use crate::model::rates;
use crate::model::reasons;
use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::core_catalogs::{
    BranchName, CounterpartyData, CounterpartyKind, ItemData, ItemKind, OrgKind, OrganizationData,
    UnitData,
};
use module_sdk_ledger::kinds::{Counterparty, CounterpartyBranch, Organization};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::sections::Visibility;
use module_sdk_ledger::typed::{FieldId, Kind, Ref, TypedRow};
use module_sdk_ledger::xml::PayerKind;
use module_sdk_ledger::xml::ReportPeriod;
use module_sdk_ledger::xml::forms::{Form, FormCode, Int, J1201016, J1201216};
use module_sdk_ledger::xml::taxpayer::TaxpayerKind;
use module_sdk_ledger::xml::{Filled, FormData};

use crate::invoices::documents::TAX_ADJUSTMENT;
use crate::invoices::documents::numbering;
use crate::invoices::documents::rows::InvoiceRow;
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::print::common::NON_PAYER;
use crate::invoices::registers::erpn::requisites::Requisites;
use crate::model::codes::Consolidated;
use crate::model::reasons::{
    IPN_DIPLOMATIC, IPN_EXPORT, IPN_NON_PAYER, IPN_NONRESIDENT, ReasonType,
};
use crate::rules::notices::VatNotice;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::vat::VatRate;

/// Sets who files the VAT form `code` (the return, the clarifying calculation, a tax invoice, an
/// adjustment): a VAT payer (ПКУ розд. V, ст. 180, 183) of the kind of the code, where J… is a
/// legal entity and F… a ФОП ([`module_sdk_ledger::xml::audience`]).
pub fn filed_by_vat_payers(
    package: module_sdk_ledger::xml::FormPackage,
    code: &str,
) -> module_sdk_ledger::xml::FormPackage {
    package.for_payer(PayerKind::of_code(code)).filed_when(
        Visibility::flag(module_sdk_ledger::ProfileFlag::VatPayer),
        "Організація не є платником ПДВ (ст. 180, 183 ПКУ)",
    )
}

/// A text field of a card, trimmed (`""` if blank). A malformed stored value is an error that names
/// the field.
fn text_of(data: &Row, field: FieldId<String, impl Sized>) -> Result<String> {
    Ok(data
        .read(field)?
        .map(|s| s.trim().to_string())
        // saturate: a blank text of a card is blank
        .unwrap_or_default())
}

/// Registers the forms of the tax invoice and the adjustment calculation.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    j1201016::register(m);
    j1201216::register(m);
}

/// A party of a tax invoice as written in the XML: name, ІПН, tax number and its kind (`HKS`,
/// `HKB`: 1 — ЄДРПОУ, 2 — РНОКПП), branch number.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct XmlParty {
    pub name: String,
    pub ipn: String,
    pub tin: String,
    pub tin_kind: Option<u32>,
    pub branch: Option<u32>,
}

impl XmlParty {
    /// Whether the party is written with a conditional ІПН that leaves its tax number out
    /// ([`crate::model::reasons::without_tax_number`]).
    fn conditional(&self) -> bool {
        reasons::without_tax_number(&self.ipn)
    }

    /// The tax number of the party and its kind as the tax invoice and its adjustment write them
    /// (`HTINSEL` / `HKS`, `HTINBUY` / `HKB`). A party with a conditional ІПН has none: «рядок
    /// "Податковий номер платника податку або серія (за наявності) та номер паспорта" не
    /// заповнюється» (Порядок № 1307 п. 11, п. 12; «рядок "код" заповнюється у разі заповнення
    /// рядка "Податковий номер…"», п. 4). The payer written as its own buyer (types 03–06,
    /// 08–10, 13) keeps its name and loses its ЄДРПОУ / РНОКПП here, the one place from which the file for
    /// ЄРПН and the printed copy take them. An adjustment repeats the details of its tax invoice
    /// (п. 21, 22).
    pub fn tax_number(&self) -> Option<(&str, Option<u32>)> {
        if self.tin.is_empty() || self.conditional() {
            return None;
        }
        Some((self.tin.as_str(), self.tin_kind))
    }

    /// Names the branch that is the party of the contract: its name after a comma and its number;
    /// the ІПН and the tax number stay those of the company (Порядок № 1307 п. 1, 7).
    fn put_branch(&mut self, branch: &BranchName) {
        self.name = branch.after(&self.name);
        self.branch = branch_of(branch.number.clone());
    }

    /// The branch number of the buyer (`HFBUY`), written only when the supply is to a branch that
    /// is a party of the contract on behalf of its head company (Порядок № 1307 п. 7). The payer as
    /// its own buyer with a conditional ІПН has none, because «у разі коли податкова накладна
    /// заповнюється самим платником податку, номер філії … не заповнюється» (п. 7 абз. 3).
    pub fn buyer_branch(&self) -> Option<u32> {
        self.branch.filter(|_| !self.conditional())
    }
}

/// The kind of a tax number: ЄДРПОУ (1) for 8 digits, РНОКПП (2) for 10 digits.
pub fn tin_kind(tin: &str) -> Option<u32> {
    let digits = !tin.is_empty() && tin.bytes().all(|b| b.is_ascii_digit());
    match tin.len() {
        8 if digits => Some(1),
        10 if digits => Some(2),
        _ => None,
    }
}

/// A branch number (`branchCode` of the card of the organization or of the counterparty), 1–9999.
fn branch_of(code: String) -> Option<u32> {
    // saturate: a code of a branch that is not a number of 1..9999 is no branch
    code.parse::<u32>().ok().filter(|n| (1..=9999).contains(n))
}

/// What the values of J1201016 / J1201216 are for. The file for ЄРПН and the printed copy of the
/// same form take every value from one function ([`j1201016::values`], [`j1201216::values`]), so
/// the paper never differs from the registered document. `Xml` stops on every problem that the file
/// must not have; `Print` leaves the cell blank instead (a draft without the sequential number, a
/// row without the reason code, a signatory without the РНОКПП, a draft without the buyer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Xml,
    Print,
}

/// The organization as the party of its own tax invoice: the full name (for an individual
/// entrepreneur the name of the person, as `HNAME` of the forms), the ІПН of a VAT payer, the
/// ЄДРПОУ / РНОКПП with its kind and the number of the branch (`branchCode`: «номер філії», п. 7
/// Порядку заповнення ПН). These are the same details as `regforms::Taxpayer`, read without the
/// tax office, which the printed copy does not need.
pub fn own_party(ctx: &dyn module_sdk_ledger::BoundedReads, org: &Id) -> Result<XmlParty> {
    own_party_of(&ctx.catalog_item_of(Organization::CODE, org)?)
}

/// [`own_party`] by the card of the organization.
fn own_party_of(item: &CatalogItem) -> Result<XmlParty> {
    let f = OrganizationData::F;
    let name = full_name(item, f.full_name)?;
    let name = if item.data.read(f.kind)? == Some(OrgKind::Fop) {
        module_sdk_ledger::core_catalogs::entrepreneur_person(&name)
    } else {
        name
    };
    let tin = text_of(&item.data, f.edrpou)?;
    Ok(XmlParty {
        name,
        ipn: text_of(&item.data, f.ipn)?,
        tin_kind: tin_kind(&tin),
        tin,
        branch: branch_of(text_of(&item.data, f.branch_code)?),
    })
}

/// The full name of a card (`fullName`), else its name.
fn full_name(item: &CatalogItem, field: FieldId<String, impl Sized>) -> Result<String> {
    let full = text_of(&item.data, field)?;
    Ok(if full.is_empty() {
        item.name.trim().to_string()
    } else {
        full
    })
}

/// The counterparty as the tax invoice writes it, by the reason type (Порядок № 1307, п. 10, 12): a
/// VAT payer with its details; a non-payer (including a nonresident buying goods handed over in
/// Ukraine, type 02) as «Неплатник» with the conditional ІПН 100000000000; a nonresident with its
/// name and the conditional ІПН 300000000000 (export, type 07) or 500000000000 (the seller of type
/// 14, the buyer of services of type 21); the buyer of type 12 with its name and 200000000000.
///
/// The status is the one on `date`, the date of the tax invoice (dated card data,
/// `module_sdk_ledger::vat::counterparty_vat_payer_on`).
pub fn counterparty_party(
    ctx: &dyn module_sdk_ledger::PostingReads,
    item: &CatalogItem,
    reason: Option<ReasonType>,
    date: chrono::NaiveDate,
) -> Result<XmlParty> {
    let f = CounterpartyData::F;
    let payer = module_sdk_ledger::vat::counterparty_vat_payer_on(&item.data, date)?;
    let nonresident = item.data.read(f.kind)? == Some(CounterpartyKind::Nonresident);
    if payer && reason.is_none() {
        let tin = text_of(&item.data, f.edrpou)?;
        return Ok(XmlParty {
            name: full_name(item, f.full_name)?,
            ipn: text_of(&item.data, f.ipn)?,
            tin_kind: tin_kind(&tin),
            tin,
            branch: branch_of(text_of(&item.data, f.branch_code)?),
        });
    }
    let conditional = match reason {
        Some(ReasonType::NonresidentServices | ReasonType::NonresidentBuyerServices) => {
            Some(IPN_NONRESIDENT)
        }
        Some(ReasonType::NonPayerNamed) => Some(IPN_DIPLOMATIC),
        Some(ReasonType::Export) => Some(IPN_EXPORT),
        Some(
            ReasonType::CompensationIncrease
            | ReasonType::NonPayer
            | ReasonType::PaymentInKind
            | ReasonType::NonProductionUse
            | ReasonType::AssetLiquidation
            | ReasonType::AssetTransfer
            | ReasonType::NotObjectSupplies
            | ReasonType::ExemptSupplies
            | ReasonType::RegistrationAnnulment
            | ReasonType::DailyTotals
            | ReasonType::NonBusinessUse
            | ReasonType::MinBase
            | ReasonType::ExportSpecial,
        )
        | None => None,
    };
    // A nonresident buying goods handed over in Ukraine (type 02) is a «Неплатник» like any buyer
    // not registered as a VAT payer (Порядок № 1307 п. 12 абз. 1).
    let non_payer = reason == Some(ReasonType::NonPayer);
    if (nonresident && !non_payer) || conditional.is_some() {
        let name = full_name(item, f.full_name)?;
        return Ok(XmlParty {
            name: if nonresident {
                nonresident_name(&name, nonresident_country(ctx, &item.data)?.as_deref())
            } else {
                name
            },
            // saturate: a nonresident without the conditional ІПН of its type of reason takes the
            // conventional one of an export (`IPN_EXPORT`)
            ipn: conditional.unwrap_or(IPN_EXPORT).into(),
            ..Default::default()
        });
    }
    Ok(XmlParty {
        name: NON_PAYER.into(),
        ipn: IPN_NON_PAYER.into(),
        ..Default::default()
    })
}

/// The second part of the number (after «/») of the tax invoice of the type `reason` with `rows`:
/// «7» for an export of separate kinds of goods by a payer of пп. «а» пп. 97.2 п. 97 підрозд. 2
/// розд. XX ПКУ (Порядок № 1307 п. 6, 12). Only such a payer applies 0 % in the tax invoice; the
/// payers of пп. «б» apply 20 or 14 %.
fn number_code(reason: Option<ReasonType>, rows: &[Row]) -> Result<Option<u32>> {
    if reason != Some(ReasonType::ExportSpecial) {
        return Ok(None);
    }
    for r in rows {
        let rate = r.read(InvoiceRow::F.vat_rate)?;
        if rate == Some(VatRate::ZeroExport) {
            return Ok(Some(7));
        }
    }
    Ok(None)
}

/// The date and the number of the contract of an export («Інформація про операцію з вивезення
/// товарів за межі митної території України», Порядок № 1307 п. 12).
fn export_contract(
    ctx: &ReadCtx<'_>,
    contract: Option<Ref<module_sdk_ledger::kinds::Contract>>,
) -> Result<Option<(Option<Date>, String)>> {
    use module_sdk_ledger::core_catalogs::ContractData;
    let Some(c) = contract else {
        return Ok(None);
    };
    let Some(contract) = ctx.catalog_item_opt(&c.id())? else {
        return Ok(None);
    };
    let number = contract
        .data
        .read(ContractData::F.number)?
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| contract.name.trim().to_string());
    Ok(Some((contract.data.read(ContractData::F.date)?, number)))
}

/// The data path of the problem that the file of a tax invoice or an adjustment reports for a
/// nonresident without the country: the field «Країна» of the counterparty card.
pub const NONRESIDENT_COUNTRY_FIELD: &str = "counterparty.country";

/// The message about a nonresident counterparty without «Країна» in its card: its name in the file
/// is «найменування, країна» (`HNAMEBUY`, `HNAMESEL` of type 14; Порядок № 1307 п. 12; for the
/// seller unverified). It is a warning of the document on save and posting, and an error of its
/// file for ЄРПН (`regforms.preview` shows it, `regforms.export` rejects it). It never blocks the
/// posting of a tax invoice made automatically. `None` if there is no counterparty, it is a
/// resident, or its card has the country.
pub fn nonresident_without_country(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    counterparty: Option<Id>,
) -> Result<Option<String>> {
    let Some(cp) = counterparty else {
        return Ok(None);
    };
    let item = ctx.catalog_item_of(Counterparty::CODE, &cp)?;
    if module_sdk_ledger::core_catalogs::counterparty_country(&item.data)?.is_some() {
        return Ok(None);
    }
    Ok(Some(format!(
        "У картці контрагента {} не вказано країну (поле «Країна»): у файлі податкової накладної чи розрахунку коригування найменування нерезидента пишуть через кому з країною його реєстрації (п. 12 Порядку № 1307). Заповніть «Країна» в картці контрагента",
        text::quoted(&item.name)
    )))
}

/// The short name of the country of registration of a nonresident (ПК КС, гр. «Коротка назва») by
/// the alpha-2 code of its card; `None` if the card has no country.
///
/// The name comes from the catalog of countries of the database (the set `engine.countries` of the
/// pack of reference data); without it, the code of the card is used.
fn nonresident_country(
    ctx: &dyn module_sdk_ledger::PostingReads,
    data: &Row,
) -> Result<Option<String>> {
    let Some(code) = module_sdk_ledger::core_catalogs::counterparty_country(data)? else {
        return Ok(None);
    };
    Ok(Some(
        module_sdk_ledger::core_catalogs::country_card(ctx, &code)?
            .map(|c| c.name)
            // saturate: a country that the catalog of the database does not know is named by its
            // code
            .unwrap_or(code),
    ))
}

/// The name of a nonresident in a tax invoice and an adjustment (`HNAMEBUY` of the buyer,
/// `HNAMESEL` of the seller of type 14). Порядок заповнення ПН (наказ Мінфіну № 1307) п. 12
/// requires: «зазначаються найменування (П. І. Б.) нерезидента та через кому - країна, в якій
/// зареєстрований покупець (нерезидент)»; the same applies to a nonresident seller of type 14
/// (п. 12 абз. 4, unverified: the wording «через кому - країна» for the seller is not quoted from
/// the source yet).
///
/// One function serves both parties, so the file and the printed copy never differ. A name that
/// already ends with the country (typed into the card by hand: «…, Німеччина» or «… (Німеччина)»)
/// does not repeat it: the country in brackets becomes «, країна». Without the country in the card
/// the name is written as it is (the card warns about the missing country).
pub fn nonresident_name(name: &str, country: Option<&str>) -> String {
    let name = name.trim();
    let Some(country) = country.map(str::trim).filter(|c| !c.is_empty()) else {
        return name.to_string();
    };
    // The country the accountant already wrote into the name is not repeated.
    let bare = match strip_suffix_ci(name, &format!("({country})"))
        .or_else(|| strip_suffix_ci(name, &format!(", {country}")))
    {
        Some(without_country) => without_country,
        None => name,
    };
    let bare = bare.trim_end().trim_end_matches(',').trim_end();
    if bare.is_empty() {
        return country.to_string();
    }
    format!("{bare}, {country}")
}

/// `text` without the `suffix` at its end, the letters compared without their case.
fn strip_suffix_ci<'a>(text: &'a str, suffix: &str) -> Option<&'a str> {
    let mut rest = text.char_indices().rev();
    let mut cut = text.len();
    for want in suffix.chars().rev() {
        let (i, got) = rest.next()?;
        if !got.to_lowercase().eq(want.to_lowercase()) {
            return None;
        }
        cut = i;
    }
    text.get(..cut)
}

/// The seller and the buyer of a tax invoice / adjustment, as the form names them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Parties {
    pub seller: XmlParty,
    pub buyer: XmlParty,
}

impl Parties {
    /// `HKSEL`: the ІПН of the seller.
    pub fn seller_ipn(&self) -> Int {
        Int::code(self.seller.ipn.as_str())
    }

    /// `HKBUY`: the buyer's ІПН, or «0» if the form has none.
    pub fn buyer_ipn(&self) -> String {
        if self.buyer.ipn.is_empty() {
            "0".to_string()
        } else {
            self.buyer.ipn.clone()
        }
    }
}

/// The person who drew up the document, as the form names them: `HBOS`, `HKBOS` ([`signatory`]). An
/// empty part is left to `regforms`, which fills it from the organization card.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Signatory {
    pub name: Option<String>,
    pub rnokpp: Option<String>,
}

/// The sequential number in the boxes of the form (`HNUM`, `HPODNUM`: DGI7nom). The file always has
/// it ([`Purpose::Xml`] rejects a document without it before the form is built). A draft printed
/// before it is numbered ([`Purpose::Print`]) leaves the boxes empty: the empty code prints as
/// nothing.
pub fn serial_box(serial: Option<u32>) -> Int {
    match serial {
        Some(n) => Int::from(n),
        None => Int::code(String::new()),
    }
}

/// The sequential number of a document as the form takes it (п. 6 Порядку № 1307): from 1 to
/// 9 999 999, or none.
fn form_serial(doc: &Document) -> Option<u32> {
    numbering::serial_of(doc)
        .filter(|n| (1..=numbering::MAX_SERIAL).contains(n))
        // saturate: the range above is within u32, so no number is lost here
        .and_then(|n| u32::try_from(n).ok())
}

/// The code of a consolidated tax invoice (`R01G1`), `None` for an ordinary one.
fn consolidated_code(invoice: &Document) -> Result<Option<u32>> {
    let consolidated = invoice.header.read(TaxInvoiceHeader::F.consolidated)?;
    Ok(consolidated.map(|c| match c {
        Consolidated::NonBusiness => 1,
        Consolidated::PartialUse => 2,
        Consolidated::MinBase => 3,
        Consolidated::Continuous => 4,
    }))
}

/// What the forms of the tax invoice (J1201016) and the adjustment (J1201216) share: the same tags
/// with the same types in both XSDs (and in their F… forms). The mandatory details (the parties'
/// names and ІПН, the numbers) go through `<Form>Required`.
pub trait InvoiceBlank: Form + Clone {
    /// The parties' optional details: the branch number, the tax number and its kind (`HNUM2`,
    /// `HTINSEL`, `HKS`, `HFBUY`, `HTINBUY`, `HKB`).
    fn put_parties(&mut self, parties: &Parties);
    /// `HBOS`, `HKBOS`.
    fn put_signatory(&mut self, signatory: Signatory);
    /// `HORIG1`, `HTYPR`: the document is not given to the buyer, and the reason type.
    fn put_reason(&mut self, reason: Option<ReasonType>);
    /// `R01G1`: the code of a consolidated invoice. `R03G10S`: «Без ПДВ» when every row is exempt
    /// (код 903).
    fn put_kind(&mut self, consolidated: Option<u32>, exempt_only: bool);
}

macro_rules! invoice_blank {
    ($form:ty) => {
        impl InvoiceBlank for $form {
            fn put_parties(&mut self, parties: &Parties) {
                let Parties { seller, buyer } = parties;
                self.HNUM2 = seller.branch.map(Int::from);
                if let Some((tin, kind)) = seller.tax_number() {
                    self.HTINSEL = Some(tin.to_string());
                    self.HKS = kind.map(Int::from);
                }
                self.HFBUY = buyer.buyer_branch().map(Int::from);
                if let Some((tin, kind)) = buyer.tax_number() {
                    self.HTINBUY = Some(tin.to_string());
                    self.HKB = kind.map(Int::from);
                }
            }

            fn put_signatory(&mut self, signatory: Signatory) {
                self.HBOS = signatory.name;
                self.HKBOS = signatory.rnokpp;
            }

            fn put_reason(&mut self, reason: Option<ReasonType>) {
                if let Some(r) = reason {
                    self.HORIG1 = true;
                    self.HTYPR = Some(r.code().to_string());
                }
            }

            fn put_kind(&mut self, consolidated: Option<u32>, exempt_only: bool) {
                self.R01G1 = consolidated.map(Int::from);
                if exempt_only {
                    self.R03G10S = Some("Без ПДВ".to_string());
                }
            }
        }
    };
}

invoice_blank!(J1201016);
invoice_blank!(J1201216);

/// The values of the form of a tax invoice or an adjustment: the form structure
/// (`module_sdk_ledger::xml::forms`) and the form code (J… or F…). The file for ЄРПН
/// ([`Self::filled`]) and the printed copy ([`Self::data`]) are built from them.
#[derive(Debug, Clone)]
pub struct BlankValues<F: Form> {
    pub form: F,
    pub code: F::Code,
    /// `C_DOC_CNT`: the sequential number of the document.
    pub doc_count: Option<u32>,
    /// The table of the goods is left blank by the rules of the form.
    pub blank_table: bool,
    /// Remarks from the file check (details without which ЄРПН rejects the document), with their
    /// catalog codes.
    pub warnings: Vec<module_sdk_ledger::notice::Notice>,
}

impl<F: InvoiceBlank> BlankValues<F> {
    /// The values by tag, as the file and the form show them.
    pub fn data(&self) -> FormData {
        let mut d = self.form.clone().into_data(self.code);
        d.blank_table = self.blank_table;
        match self.doc_count {
            Some(n) => d.with_doc_count(n),
            None => d,
        }
    }

    /// The file for ЄРПН.
    pub fn filled(self) -> Filled {
        let mut filled = Filled::new(self.data());
        for w in self.warnings {
            filled = filled.notice(w);
        }
        filled
    }
}

/// Parses the form code (J… or F…) that a request or a print form names, for the form `F`.
pub fn form_code<C: FormCode>(code: &str) -> Result<C> {
    C::parse(code).ok_or_else(|| {
        Error::internal(format!(
            "Форма {code} не є формою податкової накладної чи розрахунку коригування"
        ))
    })
}

/// Whether every row of a tax invoice or an adjustment is exempt (код 903), so that `R03G10S` says
/// «Без ПДВ».
pub fn exempt_only(rows: &[Row]) -> Result<bool> {
    if rows.is_empty() {
        return Ok(false);
    }
    for r in rows {
        if r.read(InvoiceRow::F.vat_rate)? != Some(VatRate::Exempt) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The state of the cards that the parties of a document are taken from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cards<'a> {
    Now,
    /// As they were at the timestamp.
    RecordedBy(&'a str),
}

impl Cards<'_> {
    fn card(self, ctx: &ReadCtx<'_>, id: &Id) -> Result<CatalogItem> {
        match self {
            Cards::Now => ctx.catalog_item(id),
            Cards::RecordedBy(ts) => ctx.card_recorded_by(id, ts),
        }
    }
}

/// The supply that a tax invoice describes, as far as its parties go: an adjustment takes them from
/// the invoice it corrects.
#[derive(Debug, Clone, Copy)]
pub struct Supply {
    pub counterparty: Option<Ref<Counterparty>>,
    /// The branch that is the party of the contract on behalf of the counterparty.
    pub branch: Option<Ref<CounterpartyBranch>>,
    /// The type of reason; `None` means a buyer that is a VAT payer.
    pub reason: Option<ReasonType>,
    /// The date of the VAT status of the counterparty.
    pub date: chrono::NaiveDate,
}

/// The supply of a tax invoice, or of the invoice that an adjustment corrects.
pub fn supply_of(ctx: &ReadCtx<'_>, doc: &Document) -> Result<Supply> {
    if doc.doc_type == TAX_ADJUSTMENT {
        return j1201216::supply(ctx, doc);
    }
    let h = TaxInvoiceHeader::F;
    Ok(Supply {
        counterparty: doc.header.read(h.counterparty)?,
        branch: doc.header.read(h.buyer_branch)?,
        reason: doc.header.read(h.reason_type)?,
        date: doc.date,
    })
}

/// The requisites of a tax invoice or an adjustment that its file and its printed copy have: those
/// it was submitted to ЄРПН with, or else those of the cards now.
pub fn requisites(ctx: &ReadCtx<'_>, doc: &Document, purpose: Purpose) -> Result<Requisites> {
    match requisites::in_register(ctx, doc)? {
        Some(registered) => Ok(registered),
        None => requisites_by_cards(ctx, doc, Cards::Now, purpose),
    }
}

/// The requisites of a tax invoice or an adjustment by the cards of its parties.
pub fn requisites_by_cards(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    cards: Cards<'_>,
    purpose: Purpose,
) -> Result<Requisites> {
    let parties = if doc.doc_type == TAX_ADJUSTMENT {
        j1201216::parties(ctx, doc, cards, purpose)?
    } else {
        parties_of(ctx, &doc.org, supply_of(ctx, doc)?, cards, purpose)?
    };
    Ok(Requisites {
        parties,
        signatory: signatory(ctx, doc, cards, purpose)?,
    })
}

/// The warnings that the cards of the parties changed after the document not submitted yet was
/// drawn up: its file has them as they are now. A corrected mistake belongs in the file and a later
/// renaming does not (the tax invoice is drawn up on the date of the liabilities, Порядок № 1307
/// п. 5); only the accountant knows which it is.
pub fn changed_party_warnings(ctx: &ReadCtx<'_>, doc: &Document) -> Result<Vec<Notice>> {
    if erpn::status_of(ctx, &doc.id)?.freezes_document() {
        return Ok(Vec::new());
    }
    // An adjustment has the codes of its invoice, so a change of them in the card is not in its file.
    let codes_kept = j1201216::invoice_of_codes(ctx, doc)?.is_some();
    let c = CounterpartyData::F;
    let codes = [c.edrpou.name(), c.ipn.name(), c.branch_code.name()];
    Ok(ctx
        .requisites_changed_since_posting(doc)?
        .into_iter()
        .filter(|change| !(codes_kept && codes.contains(&change.field.as_str())))
        .map(|c| {
            Notice::new(
                VatNotice::PartyRequisitesChanged,
                format!(
                    "Після проведення документа в картці {} змінилося «{}»: було «{}», стало «{}». У файлі — нове значення. Якщо це виправлення помилки, так і має бути; якщо реквізит змінився пізніше за {}, поверніть у картку попереднє значення, вивантажте файл і тоді змініть картку",
                    text::quoted(&c.card_name),
                    c.label,
                    c.printed,
                    c.current,
                    rates::ua_date(doc.date)
                ),
            )
        })
        .collect())
}

/// The sequential number of a document as its form writes it (`HNUM`); blank without a number.
pub fn serial_text(doc: &Document) -> String {
    match form_serial(doc) {
        Some(n) => n.to_string(),
        None => String::new(),
    }
}

/// The parties of the supply of a tax invoice of `org`. For the types of
/// [`reasons::own_recipient`] the payer is the buyer on its own invoice. A tax invoice of type 14
/// is drawn up by the recipient of the services, and the nonresident is the seller.
pub fn parties_of(
    ctx: &ReadCtx<'_>,
    org: &Id,
    supply: Supply,
    cards: Cards<'_>,
    purpose: Purpose,
) -> Result<Parties> {
    let Supply {
        counterparty,
        branch,
        reason,
        date,
    } = supply;
    let own = own_party_of(&cards.card(ctx, org)?)?;
    let cp = match counterparty {
        Some(cp) => Some(cards.card(ctx, &cp.id())?),
        None => None,
    };
    if let Some(r) = reason.filter(|r| r.own_recipient()) {
        // Порядок № 1307, п. 11, 12: the payer gets its own name and the conditional ІПН of the
        // reason type.
        let mut buyer = own.clone();
        if let Some(ipn) = r.conditional_own_ipn() {
            buyer.ipn = ipn.into();
            // п. 11 Порядку № 1307: з умовним ІПН «600000000000» «рядок "Податковий номер платника
            // податку або серія (за наявності) та номер паспорта" не заповнюється», so `HTINBUY`
            // (власний ЄДРПОУ) and `HKB` = 1 are not written.
            if ipn == reasons::IPN_CONSOLIDATED {
                buyer.tin = String::new();
                buyer.tin_kind = None;
            }
        }
        return Ok(Parties { seller: own, buyer });
    }
    let Some(cp) = cp else {
        if reason == Some(ReasonType::NonPayer) {
            // The consolidated tax invoice to all the non-payers (п. 201.4 абз. 4 ПКУ).
            return Ok(Parties {
                seller: own,
                buyer: XmlParty {
                    name: NON_PAYER.into(),
                    ipn: IPN_NON_PAYER.into(),
                    ..Default::default()
                },
            });
        }
        if purpose == Purpose::Print {
            // A draft without a buyer prints with empty buyer cells.
            return Ok(Parties {
                seller: own,
                buyer: XmlParty::default(),
            });
        }
        return Err(Error::field(
            TaxInvoiceHeader::F.counterparty.name(),
            "У документі не вказано отримувача (покупця): заповнити реквізити покупця ПН неможливо",
        ));
    };
    let mut other = counterparty_party(ctx, &cp, reason, date)?;
    if let Some(branch) = branch
        && reason.is_none()
        && !other.conditional()
    {
        other.put_branch(&BranchName::of(&cards.card(ctx, &branch.id())?)?);
    }
    Ok(if reason == Some(ReasonType::NonresidentServices) {
        Parties {
            seller: other,
            buyer: own,
        }
    } else {
        Parties {
            seller: own,
            buyer: other,
        }
    })
}

/// `HBOS`, `HKBOS`: the person who drew up the tax invoice or the adjustment, the same one as on
/// the printed copy ([`crate::invoices::queries::composer`]; Порядок заповнення ПН, наказ Мінфіну
/// № 1307: the document names the person who drew it up and that person's РНОКПП). Anything the
/// resolver does not find is left to `regforms`, which takes the director from the organization
/// card and reports a missing detail in terms of the card. If the chosen person is the chief
/// accountant and has no name or РНОКПП, the file is not made, so that it does not name the
/// director instead.
fn signatory(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    cards: Cards<'_>,
    purpose: Purpose,
) -> Result<Signatory> {
    use crate::invoices::queries::composer::{Role, resolve_by_card};
    let c = resolve_by_card(ctx, &cards.card(ctx, &doc.org)?, doc.date)?;
    if c.role == Role::Accountant && purpose == Purpose::Xml {
        let mut missing = Vec::new();
        if c.name.is_empty() {
            missing.push("ім'я та ПРІЗВИЩЕ головного бухгалтера");
        }
        if c.rnokpp.is_empty() {
            missing.push("РНОКПП головного бухгалтера");
        }
        if !missing.is_empty() {
            return Err(Error::business(format!(
                "За обліковою політикою ПН і РК складає головний бухгалтер, але в картці організації не заповнено {}: без них не заповнити HBOS і HKBOS",
                missing.join(" та ")
            )));
        }
    }
    Ok(Signatory {
        name: Some(c.name.to_string()).filter(|n| !n.is_empty()),
        rnokpp: Some(c.rnokpp.clone()).filter(|n| !n.is_empty()),
    })
}

/// The code of the form for an individual VAT payer that corresponds to a legal entity's form: `F`
/// instead of `J`. Д1 of the return is F0200426 (`C_DOC_SUB` 004, not 005).
pub fn individual_code(code: &str) -> String {
    match code {
        "J0200526" => "F0200426".to_string(),
        // saturate: a code shorter than one character has no rest
        c => format!("F{}", c.get(1..).unwrap_or_default()),
    }
}

/// The code of the legal entity form that corresponds to an individual's form.
pub fn legal_code(code: &str) -> String {
    match code {
        "F0200426" => "J0200526".to_string(),
        // saturate: a code shorter than one character has no rest
        c => format!("J{}", c.get(1..).unwrap_or_default()),
    }
}

/// The VAT forms come in two kinds (наказ № 729: the first letter of the code is J for a legal
/// entity, F for an individual) with the same structure; `HTIN` (and `TIN` in the head) is the
/// ЄДРПОУ or the РНОКПП. A VAT-paying sole proprietor files the F… forms, a legal entity the J…
/// forms.
pub fn require_legal_entity(req: &module_sdk_ledger::xml::FillRequest) -> Result<()> {
    let fop = req.taxpayer.kind == TaxpayerKind::Fop;
    // The VAT forms are filed by VAT payers only (ПКУ ст. 180, п. 201.1, ст. 203); a payer without
    // the ІПН of a VAT payer cannot fill HNPDV / HKSEL.
    if fop && req.taxpayer.ipn.trim().is_empty() {
        return Err(Error::business(format!(
            "Форма {} подається платниками ПДВ, а в картці ФОП немає індивідуального податкового номера платника ПДВ: ФОП не зареєстровано платником ПДВ",
            req.form
        )));
    }
    let individual_form = req.form.starts_with('F');
    if fop && !individual_form {
        return Err(Error::business(format!(
            "Форма {} подається юридичними особами. ФОП — платник ПДВ подає форму {}",
            req.form,
            individual_code(&req.form)
        )));
    }
    if !fop && individual_form {
        return Err(Error::business(format!(
            "Форма {} подається фізичними особами — платниками ПДВ. Юридична особа подає форму {}",
            req.form,
            legal_code(&req.form)
        )));
    }
    Ok(())
}

/// The posted document `doc_id` of type `doc_type` in the request's organization.
pub fn source_document(
    ctx: &ReadCtx<'_>,
    req: &module_sdk_ledger::xml::FillRequest,
    doc_type: &str,
    label: &str,
) -> Result<Document> {
    require_legal_entity(req)?;
    let id = req
        .doc_id
        .ok_or_else(|| Error::field("document", format!("Оберіть документ «{label}»")))?;
    let doc = ctx.document(&id)?;
    if doc.doc_type != doc_type {
        return Err(Error::field(
            "document",
            format!("Форма {} складається на документ «{label}»", req.form),
        ));
    }
    if doc.org != req.org {
        return Err(Error::field(
            "document",
            "Документ належить іншій організації",
        ));
    }
    if !doc.is_posted() || doc.deletion_mark {
        return Err(Error::business(format!(
            "Документ {} не проведено: файл для ЄРПН формується лише з проведеного документа",
            doc.number
        )));
    }
    if req.period != ReportPeriod::month(Period::of(doc.date)) {
        return Err(Error::field(
            "period",
            format!(
                "Період файлу — місяць дати документа: {}",
                Period::of(doc.date).label_ua()
            ),
        ));
    }
    Ok(doc)
}

/// УКТЗЕД (goods) or ДКПП (services) of a row: `(uktzed, dkpp)`.
pub fn codes_of(ctx: &dyn module_sdk_ledger::BoundedReads, row: &Row) -> Result<(String, String)> {
    let r = InvoiceRow::F;
    let i = ItemData::F;
    let item = match row.read(r.item)? {
        Some(id) => ctx.catalog_item_opt(&id.id())?,
        None => None,
    };
    let mut code = text_of(row, r.uktzed)?;
    let service = match &item {
        Some(it) => it.data.read(i.kind)? == Some(ItemKind::Service),
        None => code.contains('.'),
    };
    if code.is_empty()
        && let Some(it) = &item
    {
        code = if service {
            [text_of(&it.data, i.dkpp)?, text_of(&it.data, i.uktzed)?]
                .into_iter()
                .find(|c| !c.is_empty())
                // saturate: an item without УКТ ЗЕД and ДКПП gets an empty code, and the invoice
                // check asks for it
                .unwrap_or_default()
        } else {
            text_of(&it.data, i.uktzed)?
        };
    }
    let code = code.trim().to_string();
    Ok(if service || code.contains('.') {
        (String::new(), code)
    } else {
        (code, String::new())
    })
}

/// Unit symbol and КСПОВО code of a row (from the row or the item).
pub fn unit_of(ctx: &dyn module_sdk_ledger::BoundedReads, row: &Row) -> Result<(String, String)> {
    let r = InvoiceRow::F;
    let unit = match row.read(r.unit)? {
        Some(u) => Some(u),
        None => match row.read(r.item)? {
            Some(i) => match ctx.catalog_item_opt(&i.id())? {
                Some(i) => i.data.read(ItemData::F.unit)?,
                None => None,
            },
            None => None,
        },
    };
    Ok(match unit {
        Some(u) => match ctx.catalog_item_opt(&u.id())? {
            Some(unit) => (
                unit.name.trim().to_string(),
                // ДК 011-96, 4 digits: the card stores it as `kernel::Kspovo`.
                match unit.data.read(UnitData::F.kspovo)? {
                    Some(k) => k.as_str().to_string(),
                    None => String::new(),
                },
            ),
            None => (String::new(), String::new()),
        },
        None => (String::new(), String::new()),
    })
}

/// Whether the item of a row is an imported good (графа 3.2).
pub fn imported(ctx: &ReadCtx<'_>, row: &Row) -> Result<bool> {
    let f = ItemData::F;
    Ok(match row.read(InvoiceRow::F.item)? {
        Some(i) => match ctx.catalog_item_opt(&i.id())? {
            Some(i) => {
                i.data.read(f.imported)? == Some(true)
                    && i.data.read(f.kind)? != Some(ItemKind::Service)
            }
            None => false,
        },
        None => false,
    })
}

#[cfg(test)]
mod tests {
    /// Порядок № 1307 п. 12: «найменування … нерезидента та через кому - країна».
    #[test]
    fn the_name_of_a_nonresident_is_followed_by_its_country() {
        let de = Some("Німеччина");
        assert_eq!(
            nonresident_name("Kaffeehaus Handels GmbH", de),
            "Kaffeehaus Handels GmbH, Німеччина"
        );
        // A country already typed into the card by hand is not added twice.
        assert_eq!(
            nonresident_name("Kaffeehaus Handels GmbH (Німеччина)", de),
            "Kaffeehaus Handels GmbH, Німеччина"
        );
        assert_eq!(
            nonresident_name("Kaffeehaus Handels GmbH, німеччина", de),
            "Kaffeehaus Handels GmbH, Німеччина"
        );
        // Another country in brackets is a part of the name.
        assert_eq!(
            nonresident_name("Vistula Advisory (Kraków) Sp. z o.o.", Some("Польща")),
            "Vistula Advisory (Kraków) Sp. z o.o., Польща"
        );
        // Without a country in the card, the name stays as it is.
        assert_eq!(
            nonresident_name(" Example Software Ltd ", None),
            "Example Software Ltd"
        );
    }

    use super::*;

    #[test]
    fn kinds_of_tax_numbers() {
        assert_eq!(tin_kind("12345678"), Some(1));
        assert_eq!(tin_kind("1234567890"), Some(2));
        assert_eq!(tin_kind("123"), None);
        assert_eq!(tin_kind("1234567a"), None);
    }
}
