//! Processes the rows of the catalog sheets: counterparties, the organization's bank accounts,
//! warehouses, items with units, contracts and fixed assets (persons and employees —
//! [`super::people`]). Handles matching, duplicates within a file and update policies.

use std::collections::HashMap;

use module_sdk_ledger::cash::{BankAccountData, BankAccountKind};
use module_sdk_ledger::core_catalogs::ContractVatMode;
use module_sdk_ledger::core_catalogs::{
    ContractData, CounterpartyData, CounterpartyKind, CurrencyData, Item, ItemData, ItemKind, Unit,
    UnitData, Warehouse, WarehouseData, WarehouseKind,
};
use module_sdk_ledger::kernel::Currency;
use module_sdk_ledger::kernel::EdrpouOrRnokpp;
use module_sdk_ledger::kernel::IpnVat;
use module_sdk_ledger::kernel::Mfo;
use module_sdk_ledger::kernel::PersonName;
use module_sdk_ledger::kernel::requisites;
use module_sdk_ledger::kinds::{
    BankAccount, Contract, Counterparty, Currency as CurrencyCard, Employee,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::vat::VatRate;

use crate::report::MigrationNotice as N;
use module_sdk_ledger::kernel::{Address, Edrpou, Iban, Rnokpp};
use module_sdk_ledger::typed::{CatalogKind, FieldId, Kind, Ref, TypedRow};

use super::Run;
use super::catalog::{Desired, Found};
use crate::dict::{dict, normalize_name};
use crate::model::{ContractKindValue, LegalKind};
use crate::read::{Cell, values};
use crate::report::{FieldConflict, ItemRecord, Place};
use crate::run::catalog::UpsertAt;
use crate::sheet::fields::{
    SheetField, SheetKind, bank_accounts as bf, contracts as kf, counterparties as cf,
    items as itf, warehouses as wf,
};
use crate::sheet::{DataRow, Sheet};

/// The order in which the sheet kinds are processed: owners come before what references them.
///
/// Persons and employees come before warehouses, because the materially responsible person of a
/// warehouse is an employee record found by name.
const ORDER: &[SheetKind] = &[
    SheetKind::Counterparties,
    SheetKind::BankAccounts,
    SheetKind::Persons,
    SheetKind::Employees,
    SheetKind::Warehouses,
    SheetKind::Items,
    SheetKind::Contracts,
    SheetKind::FixedAssets,
];

/// The expense account for wages and depreciation if the file has none: 92 «Адміністративні
/// витрати» (with a warning).
pub(super) const DEFAULT_EXPENSE_ACCOUNT: module_sdk_ledger::acc::ChartAccount<(
    Option<module_sdk_ledger::kinds::ExpenseItem>,
)> = module_sdk_ledger::acc::ADMINISTRATIVE_EXPENSES;

/// A contract of the file with its references found.
struct ContractRow {
    name: String,
    counterparty: Id,
    /// The mode «Ціни» of a sale is «Експорт», to be confirmed: a nonresident buyer of a VAT payer.
    export: bool,
    kind: ContractKindValue,
    currency: Option<Id>,
    date: Option<chrono::NaiveDate>,
    payment_days: Option<i64>,
}

impl ContractRow {
    /// The card. A contract with a nonresident buyer has no default «Ціни» mode: choosing between
    /// export and an ordinary mode is up to the accountant
    /// (`engine::core_catalogs::needs_explicit_vat_mode`). The transfer sets «Експорт» and flags it
    /// for confirmation; «Перевірка обліку» lists it. An organization that is not a VAT payer has
    /// the default mode of the card, «Без ПДВ».
    fn card(self, r: &DataRow) -> Desired {
        let f = ContractData::F;
        let kind = self.kind.contract_kind().to_string();
        let mut d = Desired::named(self.name);
        d.set(f.counterparty, Ref::new(self.counterparty));
        if kind == module_sdk_ledger::core_catalogs::CONTRACT_KIND_SALE && self.export {
            d.by_default(f.vat_mode, ContractVatMode::Export);
            d.by_default(f.vat_mode_confirmed, false);
        }
        if r.text(kf::KIND).is_some() {
            d.set(f.kind, kind);
        } else {
            d.by_default(f.kind, kind);
        }
        d.set_opt(f.currency, self.currency.map(Ref::new));
        d.set_opt(f.number, r.text(kf::NUMBER));
        d.set_opt(f.date, self.date);
        d.set_opt(f.payment_days, self.payment_days);
        d
    }
}

/// Rows already seen in a sheet: key → (row, wanted state, id).
pub(super) type Seen = HashMap<String, (usize, Desired, Option<Id>)>;

pub(super) fn place(s: &Sheet, r: &DataRow) -> Place {
    Place {
        file: s.file_name.clone(),
        sheet: s.sheet,
        row: r.num,
    }
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// The counterparty kind.
pub fn counterparty_kind(
    code: Option<&str>,
    legal: Option<LegalKind>,
    nonresident: bool,
    name: &str,
    full_name: Option<&str>,
) -> CounterpartyKind {
    if nonresident {
        return CounterpartyKind::Nonresident;
    }
    let ten = code.is_some_and(|c| c.len() == Rnokpp::LEN && digits(c));
    let fop_like = name.trim().to_lowercase().starts_with("фоп")
        || full_name.is_some_and(|f| f.to_lowercase().contains("підприєм"));
    match legal {
        Some(LegalKind::Legal) => CounterpartyKind::Legal,
        Some(LegalKind::Person) if ten && fop_like => CounterpartyKind::Fop,
        Some(LegalKind::Person) => CounterpartyKind::Person,
        None if ten && fop_like => CounterpartyKind::Fop,
        None if ten => CounterpartyKind::Person,
        None => CounterpartyKind::Legal,
    }
}

/// A field of a card as text (`""` if blank), for matching. A damaged value is an error of the
/// field, not a card that does not match.
pub(super) fn text_of(data: &Row, field: FieldId<String, impl Sized>) -> Result<String> {
    data.read_or_default(field)
}

/// The id of a reference of a card (blank — `None`; a damaged value is the error of the field).
pub(super) fn ref_of<K: CatalogKind>(
    data: &Row,
    field: FieldId<Ref<K>, impl Sized>,
) -> Result<Option<Id>> {
    Ok(data.read(field)?.map(|r| r.id()))
}

impl Run<'_> {
    pub(super) fn lists(&mut self, ctx: &mut WriteCtx<'_>, sheets: &[Sheet]) -> Result<()> {
        for kind in ORDER {
            for s in sheets.iter().filter(|s| s.kind == Some(*kind)) {
                if *kind == SheetKind::FixedAssets && !s.rows.is_empty() {
                    self.area_profile_hint(
                        super::balances::HiddenArea::Assets,
                        super::balances::AreaHintAt::File(&s.file_name),
                    );
                }
                let mut seen = Seen::new();
                for r in &s.rows {
                    match kind {
                        SheetKind::Counterparties => self.counterparty_row(ctx, s, r, &mut seen)?,
                        SheetKind::BankAccounts => self.bank_row(ctx, s, r, &mut seen)?,
                        SheetKind::Warehouses => self.warehouse_row(ctx, s, r, &mut seen)?,
                        SheetKind::Items => self.item_row(ctx, s, r, &mut seen)?,
                        SheetKind::Persons => {
                            self.person_of(ctx, s, r, &mut seen, true)?;
                        }
                        SheetKind::Employees => self.employee_row(ctx, s, r, &mut seen)?,
                        SheetKind::Contracts => self.contract_row(ctx, s, r, &mut seen)?,
                        SheetKind::FixedAssets => {
                            let errors = self.report.errors.len();
                            self.asset_row(ctx, s, r, &mut seen)?;
                            if self.report.errors.len() > errors {
                                self.refuse_asset(r);
                            }
                        }
                        // The balances and the turnovers are read by `balances`, a skipped sheet
                        // not at all.
                        SheetKind::Balances
                        | SheetKind::Turnovers
                        | SheetKind::CashFlows
                        | SheetKind::Equity
                        | SheetKind::TrialBalance
                        | SheetKind::Skip => {}
                    }
                }
            }
        }
        Ok(())
    }

    /// A row that repeats an earlier row of the sheet: no object, conflicts with the first row.
    pub(super) fn duplicate(
        &mut self,
        ty: &str,
        p: &Place,
        source: &str,
        d: &Desired,
        first: &(usize, Desired, Option<Id>),
    ) {
        let (row, fd, id) = first;
        let mut conflicts = Vec::new();
        if !d.name.is_empty() && normalize_name(&d.name) != normalize_name(&fd.name) {
            conflicts.push(FieldConflict {
                field: "name".into(),
                label: "Найменування".into(),
                file: json!(d.name),
                base: json!(fd.name),
            });
        }
        for (k, v) in &d.data {
            if let Some(f) = fd.data.get(k)
                && !super::catalog::is_empty(Some(v))
                && !super::catalog::is_empty(Some(f))
                && !super::catalog::same(Some(v), Some(f))
            {
                conflicts.push(FieldConflict {
                    field: k.clone(),
                    label: k.clone(),
                    file: v.clone(),
                    base: f.clone(),
                });
            }
        }
        self.report.item(ItemRecord {
            id: self.shown(*id),
            conflicts,
            duplicate_of: Some(*row),
            message: Some(format!("Рядок повторює рядок {row} цього файлу")),
            ..ItemRecord::of(p, ty, "duplicate", source, &fd.name)
        });
    }

    pub(super) fn required_name(
        &mut self,
        p: &Place,
        r: &DataRow,
        field: SheetField,
    ) -> Option<String> {
        let n = r.text(field);
        if n.is_none() {
            self.report.error(p.at(
                "name_missing",
                "не заповнено найменування — рядок не переноситься",
            ));
        }
        n
    }

    pub(super) fn date_field(
        &mut self,
        p: &Place,
        r: &DataRow,
        s: &Sheet,
        field: SheetField,
    ) -> Option<Option<chrono::NaiveDate>> {
        match values::date(r.cell(field)) {
            Ok(d) => Some(d),
            Err(_) => {
                let mut i = p.at(
                    "date_format",
                    format!(
                        "«{}» — некоректна дата (колонка «{}»)",
                        r.cell(field).text(),
                        column(s, field)
                    ),
                );
                i.column = Some(column(s, field));
                i.field = Some(field.to_string());
                self.report.error(i);
                None
            }
        }
    }

    pub(super) fn amount_field(
        &mut self,
        p: &Place,
        r: &DataRow,
        s: &Sheet,
        field: SheetField,
    ) -> Option<Option<Amount>> {
        match values::amount(r.cell(field)) {
            Ok(a) => Some(a),
            Err(_) => {
                let mut i = p.at(
                    "amount_format",
                    format!(
                        "«{}» — некоректна сума (колонка «{}»)",
                        r.cell(field).text(),
                        column(s, field)
                    ),
                );
                i.column = Some(column(s, field));
                i.field = Some(field.to_string());
                self.report.error(i);
                None
            }
        }
    }

    /// A whole number (a term in months or days); a text that is not one is an error of the row.
    pub(super) fn integer_field(
        &mut self,
        p: &Place,
        r: &DataRow,
        s: &Sheet,
        field: SheetField,
    ) -> Option<Option<i64>> {
        match values::integer(r.cell(field)) {
            Ok(n) => Some(n),
            Err(_) => {
                let mut i = p.at(
                    "integer_format",
                    format!(
                        "«{}» — некоректне ціле число (колонка «{}»)",
                        r.cell(field).text(),
                        column(s, field)
                    ),
                );
                i.column = Some(column(s, field));
                i.field = Some(field.to_string());
                self.report.error(i);
                None
            }
        }
    }

    fn bool_field(&self, r: &DataRow, field: SheetField) -> Option<bool> {
        match r.cell(field) {
            Cell::Bool(b) => Some(*b),
            c @ (Cell::Empty | Cell::Text(_) | Cell::Number(_) | Cell::Date(_)) => {
                dict().boolean(&c.text())
            }
        }
    }

    // ---------------------------------------------------------------------------------------
    // counterparties

    /// Finds a counterparty by link, ЄДРПОУ, IBAN or normalized name (by name only if the row or
    /// the database item has no code). Returns `Err` if several items have the name.
    pub(super) fn find_counterparty(
        &mut self,
        ctx: &ReadCtx<'_>,
        code: Option<&str>,
        iban: Option<&str>,
        name: &str,
        key: &str,
    ) -> Result<std::result::Result<Option<Found>, usize>> {
        let f = CounterpartyData::F;
        if let Some(id) = self.linked(ctx, Counterparty::CODE, key)? {
            return Ok(Ok(Some(Found::by(id, "link"))));
        }
        if let Some(c) = code {
            let found = self.find_by(ctx, Counterparty::CODE, |i| {
                Ok(text_of(&i.data, f.edrpou)? == c)
            })?;
            if let Some(id) = found.first() {
                return Ok(Ok(Some(Found::by(*id, "code"))));
            }
        }
        if let Some(b) = iban {
            let found = self.find_by(ctx, Counterparty::CODE, |i| {
                Ok(text_of(&i.data, f.iban)? == b)
            })?;
            if let Some(id) = found.first() {
                return Ok(Ok(Some(Found::by(*id, "iban"))));
            }
        }
        let n = normalize_name(name);
        let found = self.find_by(ctx, Counterparty::CODE, |i| {
            Ok(crate::dict::norm(&i.name) == n
                && (code.is_none() || text_of(&i.data, f.edrpou)?.is_empty()))
        })?;
        match found.len() {
            0 => Ok(Ok(None)),
            1 => Ok(Ok(Some(Found::by(found[0], "name")))),
            k => Ok(Err(k)),
        }
    }

    fn counterparty_row(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        s: &Sheet,
        r: &DataRow,
        seen: &mut Seen,
    ) -> Result<()> {
        let p = place(s, r);
        let Some(name) = self.required_name(&p, r, cf::NAME) else {
            return Ok(());
        };
        let code = values::code(r.cell(cf::CODE), &[Edrpou::LEN, Rnokpp::LEN]);
        let (d, iban) = self.counterparty_card(&p, r, &name, code.as_deref());

        let dedup = code
            .as_ref()
            .map(|c| format!("code:{c}"))
            .unwrap_or_else(|| format!("name:{}", normalize_name(&name)));
        if let Some(first) = seen.get(&dedup).cloned() {
            self.duplicate(Counterparty::CODE, &p, &name, &d, &first);
            return Ok(());
        }

        let key = cp_key(code.as_deref(), iban.as_deref(), &name);
        let found =
            self.find_counterparty(&ctx.read(), code.as_deref(), iban.as_deref(), &name, &key)?;
        let Ok(found) = found else {
            self.report.error(p.at(
                "ambiguous_name",
                format!("у базі кілька контрагентів «{name}» — вкажіть код ЄДРПОУ"),
            ));
            return Ok(());
        };
        let (id, rec) = self.upsert(
            ctx,
            UpsertAt {
                ty: Counterparty::CODE,
                place: &p,
                text: &name,
            },
            d.clone(),
            found,
            Some(&key),
        );
        self.report.item(rec);
        seen.insert(dedup, (r.num, d, id));
        Ok(())
    }

    /// The card of a counterparty as the row gives it, and its valid IBAN.
    fn counterparty_card(
        &mut self,
        p: &Place,
        r: &DataRow,
        name: &str,
        code: Option<&str>,
    ) -> (Desired, Option<String>) {
        let f = CounterpartyData::F;
        let ipn = values::code(r.cell(cf::IPN), &[IpnVat::LEGAL_LEN]);
        let full_name = r.text(cf::FULL_NAME);
        let nonresident = self.bool_field(r, cf::NONRESIDENT) == Some(true);
        let legal = r
            .text(cf::LEGAL_KIND)
            .and_then(|t| dict().legal_kinds.get(&t));
        let kind = counterparty_kind(code, legal, nonresident, name, full_name.as_deref());

        let mut d = Desired::named(name);
        if legal.is_some() || nonresident {
            d.set(f.kind, kind);
        } else {
            d.by_default(f.kind, kind);
        }
        d.set_opt(f.full_name, full_name);
        d.set_opt(f.edrpou, code.map(str::to_string));
        d.set_opt(f.ipn, ipn.clone());
        self.counterparty_vat_payer(p, r, ipn.as_deref(), &mut d);
        let iban = self.counterparty_iban(p, r);
        d.set_opt(f.iban, iban.clone());
        d.set_opt(f.address, r.text(cf::ADDRESS).map(Address::Text));
        d.set_opt(f.phone, r.text(cf::PHONE));
        d.set_opt(f.email, r.text(cf::EMAIL));

        if let Some(c) = code
            && kind != CounterpartyKind::Nonresident
            && !check_digit_ok(c)
        {
            let mut w = p.notice_at(
                N::EdrpouChecksum,
                format!(
                    "код {c} має хибний контрольний розряд — перевірте його; код збережено як є"
                ),
            );
            w.field = Some(f.edrpou.name().into());
            self.report.notice(w);
        }
        (d, iban)
    }

    /// «Платник ПДВ»: the column of the file, otherwise a payer by the 12-digit ІПН, with a warning.
    fn counterparty_vat_payer(
        &mut self,
        p: &Place,
        r: &DataRow,
        ipn: Option<&str>,
        d: &mut Desired,
    ) {
        let f = CounterpartyData::F;
        let given = self
            .bool_field(r, cf::VAT_PAYER)
            .filter(|_| r.has(cf::VAT_PAYER));
        if let Some(payer) = given {
            d.set(f.vat_payer, payer);
        } else if ipn.is_some_and(|i| i.len() == IpnVat::LEGAL_LEN) {
            d.by_default(f.vat_payer, true);
            self.report.notice(p.notice_at(N::VatPayerByIpn,
                "колонки «Платник ПДВ» немає — контрагента з 12-значним ІПН позначено платником ПДВ",
            ));
        }
    }

    /// The IBAN of the row by the program's single policy (`module_sdk_ledger::kernel::Iban`, ISO
    /// 13616): a Ukrainian IBAN found in the text of the account, otherwise the whole text. So a
    /// foreign IBAN of a nonresident is accepted, just as the card of the counterparty accepts it.
    /// An invalid one is left out with a warning.
    fn counterparty_iban(&mut self, p: &Place, r: &DataRow) -> Option<String> {
        let text = r.text(cf::IBAN)?;
        let given = values::iban(&text).unwrap_or_else(|| requisites::normalize_iban(&text));
        match Iban::parse(&given) {
            Ok(iban) => Some(iban.as_str().to_string()),
            Err(_) => {
                self.report.notice(p.notice_at(
                    N::IbanInvalid,
                    format!("{} — поле не заповнено", iban_problem(&given)),
                ));
                None
            }
        }
    }

    // ---------------------------------------------------------------------------------------
    // bank accounts of the organization

    /// The currency id of a file value: ISO code, numeric code or name; `Ok(None)` — hryvnia.
    pub(super) fn currency(
        &mut self,
        ctx: &ReadCtx<'_>,
        value: &str,
    ) -> Result<std::result::Result<Option<Id>, ()>> {
        let v = value.trim();
        if v.is_empty() || dict().is_hryvnia(v) {
            return Ok(Ok(None));
        }
        let f = CurrencyData::F;
        let up = v.to_uppercase();
        let low = crate::dict::normalize_value(v);
        let found = self.find_by(ctx, CurrencyCard::CODE, |c| {
            Ok(c.code.to_uppercase() == up
                || text_of(&c.data, f.numeric_code)? == v
                || crate::dict::normalize_value(&c.name) == low
                || crate::dict::normalize_value(&text_of(&c.data, f.full_name)?) == low)
        })?;
        match found.first() {
            Some(id) => {
                let is_uah = self
                    .get(CurrencyCard::CODE, id)
                    .is_some_and(|c| c.code == CurrencyCard::UAH.code());
                Ok(Ok((!is_uah).then_some(*id)))
            }
            None => Ok(Err(())),
        }
    }

    /// The ISO code of a currency in the database (`None` means the hryvnia). A card whose code is
    /// not ISO 4217 also counts as the hryvnia: its rows get no amount in a currency.
    pub(super) fn currency_of(&self, id: Option<&Id>) -> module_sdk_ledger::kernel::Currency {
        id.and_then(|i| self.get(CurrencyCard::CODE, i))
            // saturate: a currency card whose code is not a currency counts as the hryvnia
            .and_then(|c| Currency::parse(&c.code).ok())
            // saturate: an account without a currency is in hryvnias
            .unwrap_or(Currency::UAH)
    }

    /// The currency of a list row: `None` with an error of the row for a currency that is not known.
    fn currency_field(
        &mut self,
        ctx: &ReadCtx<'_>,
        p: &Place,
        r: &DataRow,
        field: SheetField,
    ) -> Result<Option<Option<Id>>> {
        // saturate: a blank currency in the file means the hryvnia
        let text = r.text(field).unwrap_or_default();
        match self.currency(ctx, &text)? {
            Ok(currency) => Ok(Some(currency)),
            Err(()) => {
                self.report
                    .error(p.at("currency_unknown", format!("невідома валюта «{text}»")));
                Ok(None)
            }
        }
    }

    /// The code of a currency in the database, as its card has it (`UAH` for `None`).
    pub(super) fn currency_code(&self, id: Option<&Id>) -> String {
        id.and_then(|i| self.get(CurrencyCard::CODE, i))
            .map(|c| c.code.clone())
            .unwrap_or_else(|| CurrencyCard::UAH.code().into())
    }

    fn bank_row(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        s: &Sheet,
        r: &DataRow,
        seen: &mut Seen,
    ) -> Result<()> {
        let f = BankAccountData::F;
        let p = place(s, r);
        let Some(text) = r.text(bf::IBAN) else {
            self.report
                .error(p.at("iban_invalid", "не заповнено номер рахунку (IBAN)"));
            return Ok(());
        };
        let given = values::iban(&text).unwrap_or_else(|| requisites::normalize_iban(&text));
        // The single IBAN policy (`module_sdk_ledger::kernel::Iban`) and its error text.
        let iban = match Iban::parse(&given) {
            Ok(iban) => iban,
            Err(_) => {
                let mut e = p.at("iban_invalid", iban_problem(&given));
                e.field = Some(f.iban.name().into());
                self.report.error(e);
                return Ok(());
            }
        };
        let Some(currency) = self.currency_field(&ctx.read(), &p, r, bf::CURRENCY)? else {
            return Ok(());
        };
        let bank = r.text(bf::BANK);
        let kind = r
            .text(bf::KIND)
            .and_then(|k| dict().bank_account_kinds.get(&k))
            // saturate: a blank account kind in the file means current (the default of the field)
            .unwrap_or(BankAccountKind::Current);
        let iso = self.currency_code(currency.as_ref());
        let iban = iban.as_str().to_string();
        let name = r.text(bf::NAME).unwrap_or_else(|| {
            format!(
                "{} {iso} *{}",
                bank.clone().unwrap_or_else(|| "Рахунок".into()),
                values::last_four(&iban)
            )
        });
        let mut d = Desired::named(name.clone());
        d.set(f.iban, iban.clone());
        d.set_opt(f.bank_name, bank);
        let mfo = values::code(r.cell(bf::MFO), &[Mfo::LEN]);
        d.set_opt(
            f.bank_code,
            mfo.or_else(|| requisites::iban_bank_code(&iban)),
        );
        d.set_opt(f.currency, currency.map(Ref::new));
        d.set(f.kind, kind);
        let key = format!("iban:{iban}");
        if let Some(first) = seen.get(&key).cloned() {
            self.duplicate(BankAccount::CODE, &p, &text, &d, &first);
            return Ok(());
        }
        let found = match self.linked(&ctx.read(), BankAccount::CODE, &key)? {
            Some(id) => Some(Found::by(id, "link")),
            None => self
                .find_by(&ctx.read(), BankAccount::CODE, |b| {
                    Ok(requisites::normalize_iban(&text_of(&b.data, f.iban)?) == iban)
                })?
                .first()
                .map(|id| Found::by(*id, "iban")),
        };
        let (id, rec) = self.upsert(
            ctx,
            UpsertAt {
                ty: BankAccount::CODE,
                place: &p,
                text: &text,
            },
            d.clone(),
            found,
            Some(&key),
        );
        self.report.item(rec);
        seen.insert(key, (r.num, d, id));
        Ok(())
    }

    // ---------------------------------------------------------------------------------------
    // warehouses

    fn warehouse_row(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        s: &Sheet,
        r: &DataRow,
        seen: &mut Seen,
    ) -> Result<()> {
        let f = WarehouseData::F;
        let p = place(s, r);
        let Some(name) = self.required_name(&p, r, wf::NAME) else {
            return Ok(());
        };
        let mut d = Desired::named(name.clone());
        match r.text(wf::KIND) {
            Some(k) => {
                let kind = dict()
                    .warehouse_kinds
                    .get(&k)
                    // saturate: a blank kind of a warehouse of the file is wholesale (the default of the field)
                    .unwrap_or(WarehouseKind::Wholesale);
                d.set(f.kind, kind);
            }
            None => d.by_default(f.kind, WarehouseKind::Wholesale),
        }
        d.set_opt(f.address, r.text(wf::ADDRESS).map(Address::Text));
        if let Some(text) = r.text(wf::RESPONSIBLE) {
            match self.employee_by_name(&ctx.read(), &text)? {
                Some(e) => d.set(f.responsible, e),
                None => self.report.notice(p.notice(N::WarehouseMvoUnknown,
                    format!(
                        "Матеріально відповідальну особу «{text}» складу «{name}» не знайдено серед працівників організації або знайдено кількох з таким ім'ям: склад записано без неї, оберіть працівника в картці складу"
                    ),
                )),
            }
        }
        let key = format!("name:{}", normalize_name(&name));
        if let Some(first) = seen.get(&key).cloned() {
            self.duplicate(Warehouse::CODE, &p, &name, &d, &first);
            return Ok(());
        }
        let found = self.find_by_name_or_link(&ctx.read(), Warehouse::CODE, &name, &key)?;
        let (id, rec) = self.upsert(
            ctx,
            UpsertAt {
                ty: Warehouse::CODE,
                place: &p,
                text: &name,
            },
            d.clone(),
            found,
            Some(&key),
        );
        self.report.item(rec);
        seen.insert(key, (r.num, d, id));
        Ok(())
    }

    /// The one employee record of the organization named `text` (the full name, or the surname
    /// with initials «Литвин П. І.»); `None` — none or several (the materially
    /// responsible person of a warehouse is an employee record, the text of BAS only finds it).
    fn employee_by_name(&self, ctx: &ReadCtx<'_>, text: &str) -> Result<Option<Ref<Employee>>> {
        let key = normalize_name(text);
        let wanted = PersonName::parse_text(text);
        // «Литвин П.» matches «Литвин Петро Іванович»: the surname is the same, and each given
        // initial is the initial of the corresponding part.
        let initial = |s: &str| {
            s.trim()
                .chars()
                .next()
                .map(|c| c.to_lowercase().to_string())
        };
        let fits =
            |given: &str, part: &str| given.trim().is_empty() || initial(given) == initial(part);
        let found: Vec<Id> = module_sdk_ledger::people::employees(ctx, Some(&self.org_id))?
            .into_iter()
            .filter(|e| {
                let n = PersonName::parse_text(&e.name);
                normalize_name(&e.name) == key
                    || (!wanted.last.is_empty()
                        && normalize_name(&n.last) == normalize_name(&wanted.last)
                        && fits(&wanted.first, &n.first)
                        && fits(&wanted.middle, &n.middle))
            })
            .map(|e| e.id)
            .collect();
        Ok(match found.as_slice() {
            [one] => Some(Ref::new(*one)),
            _ => None,
        })
    }

    /// Link, then a unique normalized name.
    pub(super) fn find_by_name_or_link(
        &mut self,
        ctx: &ReadCtx<'_>,
        ty: &str,
        name: &str,
        key: &str,
    ) -> Result<Option<Found>> {
        if let Some(id) = self.linked(ctx, ty, key)? {
            return Ok(Some(Found::by(id, "link")));
        }
        Ok(self
            .by_name(ctx, ty, name)?
            .first()
            .map(|id| Found::by(*id, "name")))
    }

    // ---------------------------------------------------------------------------------------
    // items and units

    /// A unit by name, full name, КСПОВО or a synonym; created when unknown.
    fn unit(&mut self, ctx: &mut WriteCtx<'_>, p: &Place, text: &str) -> Option<Id> {
        let canonical = dict()
            .unit_synonyms
            .get(text)
            .unwrap_or_else(|| text.trim().trim_end_matches('.').to_string());
        let f = UnitData::F;
        let low = canonical.to_lowercase();
        let raw = text.trim().to_lowercase();
        let found = self.find_by(&ctx.read(), Unit::CODE, |u| {
            let n = u.name.to_lowercase();
            Ok(n == low
                || n == raw
                || text_of(&u.data, f.full_name)?.to_lowercase() == raw
                || u.data
                    .read(f.kspovo)?
                    .is_some_and(|k| k.as_str() == text.trim())
                || u.code.to_lowercase() == raw)
        });
        // A damaged card of a unit is an error of the report, as one not created.
        let Ok(found) = found.map_err(|e| self.report.error(p.at("catalog_error", e.to_string())))
        else {
            return None;
        };
        if let Some(id) = found.first() {
            return Some(*id);
        }
        let mut d = Desired::named(canonical.clone());
        d.set(f.full_name, text.trim().to_string());
        match self.create_ref(ctx, Unit::CODE, p, &canonical, d) {
            Ok(id) => Some(id),
            Err(e) => {
                self.report.error(e);
                None
            }
        }
    }

    /// The item of the catalog a row means: by the link of an earlier run, by the article, by the
    /// name with the unit when only one item has them.
    fn found_item(
        &mut self,
        rctx: &ReadCtx<'_>,
        key: &str,
        sku: Option<&str>,
        name: &str,
        unit: Option<Id>,
    ) -> Result<Option<Found>> {
        let f = ItemData::F;
        if let Some(id) = self.linked(rctx, Item::CODE, key)? {
            return Ok(Some(Found::by(id, "link")));
        }
        if let Some(sku) = sku {
            let by_sku =
                self.find_by(rctx, Item::CODE, |i| Ok(text_of(&i.data, f.sku)? == *sku))?;
            if let Some(id) = by_sku.first() {
                return Ok(Some(Found::by(*id, "sku")));
            }
        }
        let n = normalize_name(name);
        let by_name_unit = self.find_by(rctx, Item::CODE, |i| {
            Ok(crate::dict::norm(&i.name) == n
                && (unit.is_none() || ref_of(&i.data, f.unit)? == unit))
        })?;
        Ok(match by_name_unit.as_slice() {
            [one] => Some(Found::by(*one, "name")),
            _ => None,
        })
    }

    fn item_row(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        s: &Sheet,
        r: &DataRow,
        seen: &mut Seen,
    ) -> Result<()> {
        let f = ItemData::F;
        let p = place(s, r);
        let Some(name) = self.required_name(&p, r, itf::NAME) else {
            return Ok(());
        };
        let sku = r.text(itf::SKU);
        let mut d = Desired::named(name.clone());
        let service = self.bool_field(r, itf::SERVICE) == Some(true);
        let kind = r.text(itf::KIND).and_then(|k| dict().item_kinds.get(&k));
        let kind_unknown = kind.is_none() && !service;
        match kind {
            Some(k) => d.set(f.kind, k),
            None if service => d.set(f.kind, ItemKind::Service),
            None => d.by_default(f.kind, ItemKind::Goods),
        }
        if let Some(rate) = r.text(itf::VAT_RATE) {
            match dict().vat_rates.get(&rate) {
                Some(code) => {
                    if code == VatRate::ZeroDomestic {
                        self.report.notice(p.notice_at(N::VatZeroAmbiguous,
                            format!("ставка «{rate}»: 0 % на митній території (пп. 195.1.3 ПКУ); якщо це експорт — змініть ставку в картці"),
                        ));
                    }
                    d.set(f.vat_rate, code);
                }
                None => self.report.notice(p.notice_at(
                    N::VatRateUnknown,
                    format!("ставку ПДВ «{rate}» не розпізнано — у картці лишиться типова ставка"),
                )),
            }
        }
        // УКТЗЕД is text with leading zeros (a numeric cell keeps what Excel wrote).
        d.set_opt(f.uktzed, r.text(itf::UKTZED).map(|t| t.replace(' ', "")));
        d.set_opt(f.dkpp, r.text(itf::DKPP));
        d.set_opt(f.sku, sku.clone());
        if let Some(price) = self.amount_field(&p, r, s, itf::PRICE) {
            if let Some(a) = price {
                d.set_json(f.default_price, json!(a.to_string()));
            }
        } else {
            return Ok(());
        }
        let key = sku
            .as_ref()
            .map(|k| format!("sku:{k}"))
            .unwrap_or_else(|| format!("name:{}", normalize_name(&name)));
        if let Some(first) = seen.get(&key).cloned() {
            self.duplicate(Item::CODE, &p, &name, &d, &first);
            return Ok(());
        }
        let mut deferred = Vec::new();
        let before = self.report.items.len();
        if let Some(u) = r.text(itf::UNIT)
            && let Some(id) = self.unit(ctx, &p, &u)
        {
            d.set(f.unit, Ref::new(id));
        }
        // The unit created for this row is reported after the item itself.
        deferred.extend(self.report.items.drain(before..));
        let rctx = ctx.read();
        let found =
            self.found_item(&rctx, &key, sku.as_deref(), &name, ref_of(&d.data, f.unit)?)?;
        let (id, rec) = self.upsert(
            ctx,
            UpsertAt {
                ty: Item::CODE,
                place: &p,
                text: &name,
            },
            d.clone(),
            found,
            Some(&key),
        );
        if let Some(id) = id
            && kind_unknown
            && self.created.contains(&id)
        {
            self.kind_unknown.insert(id);
        }
        self.report.item(rec);
        self.report.items.extend(deferred);
        seen.insert(key, (r.num, d, id));
        Ok(())
    }

    // ---------------------------------------------------------------------------------------
    // contracts

    fn contract_row(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        s: &Sheet,
        r: &DataRow,
        seen: &mut Seen,
    ) -> Result<()> {
        let p = place(s, r);
        let Some(name) = self.required_name(&p, r, kf::NAME) else {
            return Ok(());
        };
        if let Some(org) = r.text(kf::ORGANIZATION)
            && normalize_name(&org) != normalize_name(&self.org.name)
        {
            self.report.item(ItemRecord {
                message: Some(format!(
                    "Договір організації «{org}», а не «{}» — не переноситься",
                    self.org.name
                )),
                ..ItemRecord::of(&p, Contract::CODE, "skip", &name, &name)
            });
            return Ok(());
        }
        let Some(date) = self.date_field(&p, r, s, kf::DATE) else {
            return Ok(());
        };
        let Some(payment_days) = self.integer_field(&p, r, s, kf::PAYMENT_DAYS) else {
            return Ok(());
        };
        let kind = self.contract_kind(&p, r);
        let Some(currency) = self.currency_field(&ctx.read(), &p, r, kf::CURRENCY)? else {
            return Ok(());
        };
        // The owner created for this row is reported after the contract.
        let before = self.report.items.len();
        // saturate: a blank owner in the file stays blank
        let owner_name = r.text(kf::OWNER).unwrap_or_default();
        let owner_code = values::code(r.cell(kf::OWNER_CODE), &[Edrpou::LEN, Rnokpp::LEN]);
        let owner = self.owner(ctx, &p, owner_code.as_deref(), &owner_name)?;
        let deferred: Vec<ItemRecord> = self.report.items.drain(before..).collect();
        let Some(Found { id: cp, by: cp_by }) = owner else {
            return Ok(());
        };

        let export = self.org_vat_payer && is_nonresident_cp(ctx, &cp)?;
        let d = ContractRow {
            name: name.clone(),
            counterparty: cp,
            export,
            kind,
            currency,
            date,
            payment_days,
        }
        .card(r);
        let key = format!("contract:{cp}:{}", normalize_name(&name));
        if let Some(first) = seen.get(&key).cloned() {
            self.duplicate(Contract::CODE, &p, &name, &d, &first);
            return Ok(());
        }

        let number = r.text(kf::NUMBER);
        let found = self.find_contract(&ctx.read(), &cp, &name, number.as_deref(), date, &key)?;
        let (id, mut rec) = self.upsert(
            ctx,
            UpsertAt {
                ty: Contract::CODE,
                place: &p,
                text: &name,
            },
            d.clone(),
            found,
            Some(&key),
        );
        rec.counterparty = self.shown(Some(cp));
        rec.counterparty_matched_by = Some(cp_by.to_string());
        self.report.item(rec);
        self.report.items.extend(deferred);
        seen.insert(key, (r.num, d, id));
        Ok(())
    }

    /// The kind of a contract; one with a commission agent has no kind of its own and is
    /// transferred as «Інший», with a warning.
    fn contract_kind(&mut self, p: &Place, r: &DataRow) -> ContractKindValue {
        let Some(text) = r.text(kf::KIND) else {
            return ContractKindValue::Sale;
        };
        let kind = dict()
            .contract_kinds
            .get(&text)
            // saturate: a kind that the dictionary does not know is a sale, the default of the field
            .unwrap_or(ContractKindValue::Sale);
        if kind == ContractKindValue::Commission {
            self.report.notice(p.notice_at(
                N::ContractKindOther,
                format!("вид договору «{text}» перенесено як «Інший»"),
            ));
        }
        kind
    }

    /// Finds a contract of a counterparty by link, (number, date) or normalized name.
    pub(super) fn find_contract(
        &mut self,
        ctx: &ReadCtx<'_>,
        cp: &Id,
        name: &str,
        number: Option<&str>,
        date: Option<chrono::NaiveDate>,
        key: &str,
    ) -> Result<Option<Found>> {
        let f = ContractData::F;
        if let Some(id) = self.linked(ctx, Contract::CODE, key)? {
            return Ok(Some(Found::by(id, "link")));
        }
        if let (Some(n), Some(dt)) = (number, date) {
            let found = self.find_by(ctx, Contract::CODE, |c| {
                Ok(ref_of(&c.data, f.counterparty)? == Some(*cp)
                    && text_of(&c.data, f.number)? == n
                    && c.data.read(f.date)? == Some(dt))
            })?;
            if let Some(id) = found.first() {
                return Ok(Some(Found::by(*id, "number")));
            }
        }
        let n = normalize_name(name);
        let found = self.find_by(ctx, Contract::CODE, |c| {
            Ok(ref_of(&c.data, f.counterparty)? == Some(*cp) && crate::dict::norm(&c.name) == n)
        })?;
        Ok(found.first().map(|id| Found::by(*id, "name")))
    }

    /// The owner of a contract: by its code, then by name; not found — a new
    /// counterparty without a code (`created_without_code`) or `counterparty_not_found`.
    fn owner(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        p: &Place,
        code: Option<&str>,
        name: &str,
    ) -> Result<Option<Found>> {
        if name.is_empty() && code.is_none() {
            self.report
                .error(p.at("counterparty_not_found", "не вказано контрагента договору"));
            return Ok(None);
        }
        let key = cp_key(code, None, name);
        match self.find_counterparty(&ctx.read(), code, None, name, &key)? {
            Ok(Some(found)) => return Ok(Some(found)),
            Ok(None) => {}
            Err(_) => {
                self.report.error(p.at(
                    "ambiguous_name",
                    format!(
                        "у базі кілька контрагентів «{name}» — вкажіть код ЄДРПОУ замість назви"
                    ),
                ));
                return Ok(None);
            }
        }
        if !self.req.options.create_missing {
            self.report.error(p.at(
                "counterparty_not_found",
                format!("контрагента «{name}» не знайдено ні у файлі, ні в базі"),
            ));
            return Ok(None);
        }
        let f = CounterpartyData::F;
        let mut d = Desired::named(name);
        d.by_default(f.kind, counterparty_kind(code, None, false, name, None));
        d.set_opt(f.edrpou, code.map(str::to_string));
        match self.create_ref(ctx, Counterparty::CODE, p, name, d) {
            Ok(id) => {
                if code.is_none() {
                    self.report.notice(p.notice_at(N::CreatedWithoutCode,
                        format!("контрагента «{name}» створено без коду ЄДРПОУ — заповніть його в картці"),
                    ));
                }
                self.set_link(ctx, Counterparty::CODE, &key, id)?;
                Ok(Some(Found::by(id, "created")))
            }
            Err(e) => {
                self.report.error(e);
                Ok(None)
            }
        }
    }
}

/// The header of a field's column in a sheet.
fn column(s: &Sheet, field: SheetField) -> String {
    s.columns
        .iter()
        .find(|c| c.field.as_deref() == Some(field.name()))
        .map(|c| c.header.clone())
        .unwrap_or_else(|| field.to_string())
}

/// The IBAN policy's error text for an IBAN that `module_sdk_ledger::kernel::Iban` rejected
/// (`module_sdk_ledger::kernel::requisites`).
fn iban_problem(iban: &str) -> String {
    // saturate: an IBAN without a problem has none
    requisites::iban_problem(iban).unwrap_or_default()
}

/// Whether the check digit of an ЄДРПОУ (8 digits) or a РНОКПП (10) is correct (`kernel`). The code
/// is saved anyway, because real codes were issued before the current method.
fn check_digit_ok(code: &str) -> bool {
    EdrpouOrRnokpp::parse(code)
        // saturate: a code that is not a ЄДРПОУ nor a РНОКПП is none: the line is reported
        .ok()
        .is_none_or(|c| c.check_digit_ok())
}

/// The link key of a counterparty row: its code, IBAN or name.
pub fn cp_key(code: Option<&str>, iban: Option<&str>, name: &str) -> String {
    match (code, iban) {
        (Some(c), _) => format!("edrpou:{c}"),
        (None, Some(b)) => format!("iban:{b}"),
        _ => format!("name:{}", normalize_name(name)),
    }
}

/// Whether the counterparty card `cp` is a nonresident (its sale contract gets «Експорт», to be
/// confirmed).
pub(super) fn is_nonresident_cp(ctx: &WriteCtx<'_>, cp: &Id) -> Result<bool> {
    Ok(match ctx.read().catalog_item_opt(cp)? {
        Some(c) => c.data.read(CounterpartyData::F.kind)? == Some(CounterpartyKind::Nonresident),
        None => false,
    })
}
