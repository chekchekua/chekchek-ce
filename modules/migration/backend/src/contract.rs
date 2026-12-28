//! The import contract: what the migration writes into the cards and the document of the payroll and
//! the assets modules.
//!
//! Those modules are separate, and this one may not depend on them, so the contract is stated here:
//! a structure per card or table with the name and the type of every field written, and the codes the
//! dictionaries give. [`problems`] compares it with the metadata of the modules when the
//! application is built. A renamed field, a field of another type or a dropped code stops the build of
//! the application, and with it every test that builds one, before an import could lose the value.

use module_sdk_ledger::analytics::CostAddress;
use module_sdk_ledger::app::BuildView;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::kinds::Employee;
use module_sdk_ledger::meta::{FieldKind, FieldMeta};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account as AccountCode, DocFields, FieldSet, Kind, Ref};

use crate::dict::dict;
use crate::model::AssetMethodValue;

/// The employment terms on the card of an employee (the payroll module).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub(crate) struct EmploymentTerms {
    #[field(label = "Вид зайнятості")]
    pub employment_type: Option<String>,
    #[field(label = "Оклад")]
    pub salary: Option<Amount>,
    #[field(label = "Ставка")]
    pub work_rate: Option<module_sdk_ledger::kernel::StaffUnits>,
    #[field(label = "Рахунок витрат")]
    pub expense: Option<CostAddress>,
}

/// The code of «Основне місце роботи» in «Вид зайнятості»; a blank field means it too.
pub(crate) const MAIN_EMPLOYMENT: &str = "MAIN";

/// The depreciation on the card of a fixed asset (the assets module).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub(crate) struct DepreciationTerms {
    #[field(label = "Метод амортизації")]
    pub method: Option<String>,
    #[field(label = "Строк корисного використання, міс.")]
    pub useful_life: Option<i64>,
    #[field(label = "Ліквідаційна вартість")]
    pub residual_value: Option<Amount>,
    #[field(label = "Строк корисного використання (податковий облік), міс.")]
    pub tax_useful_life: Option<i64>,
    #[field(label = "Податкова група")]
    pub tax_group: Option<String>,
    #[field(label = "Рахунок зносу")]
    pub depreciation_account: Option<AccountCode>,
}

/// A row of the opening balances of fixed assets (`Cap::AssetOpening`, the assets module).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub(crate) struct AssetOpeningLine {
    #[field(label = "Необоротний актив")]
    pub asset: Ref<FixedAsset>,
    #[field(label = "Дата введення в експлуатацію")]
    pub commissioned_on: Date,
    #[field(label = "Первісна вартість")]
    pub cost: Amount,
    #[field(label = "Накопичений знос")]
    pub accumulated: Option<Amount>,
    #[field(label = "Податкова вартість")]
    pub tax_cost: Option<Amount>,
    #[field(label = "Податковий знос")]
    pub tax_accumulated: Option<Amount>,
    #[field(label = "Уцінки у витратах, не покриті дооцінками")]
    pub prior_writedowns: Option<Amount>,
    #[field(label = "Втрати від зменшення корисності, не відновлені")]
    pub prior_impairment: Option<Amount>,
    #[field(label = "Виробіток з початку амортизації")]
    pub output: Option<Qty>,
}

/// The table of the document with the rows [`AssetOpeningLine`].
pub(crate) const ASSET_OPENING_TABLE: &str = "assets";

/// The disagreements of the contract with the modules the application is built from.
pub(crate) fn problems(view: &BuildView<'_>) -> Vec<String> {
    let cards = [
        (
            Employee::CODE,
            "the payroll module",
            EmploymentTerms::field_metas(),
            employment_codes(),
        ),
        (
            FixedAsset::CODE,
            "the assets module",
            DepreciationTerms::field_metas(),
            depreciation_codes(),
        ),
    ];

    let mut out = Vec::new();
    for (catalog, module, written, codes) in cards {
        let Some(card) = view.catalog_meta(catalog) else {
            continue;
        };
        // A module that is not installed adds none of its fields, so nothing is written either.
        if !written
            .iter()
            .any(|f| find(&card.fields, &f.name).is_some())
        {
            continue;
        }
        let owner = format!("the card `{catalog}` ({module})");
        out.extend(field_problems(&owner, &written, &card.fields));
        out.extend(code_problems(&owner, &codes, &card.fields));
    }

    let openings = view
        .document_metas()
        .filter(|d| d.capabilities.contains(&Cap::AssetOpening.into()));
    for document in openings {
        let owner = format!("the table `{ASSET_OPENING_TABLE}` of `{}`", document.code);
        match document
            .tables
            .iter()
            .find(|t| t.name == ASSET_OPENING_TABLE)
        {
            Some(table) => out.extend(field_problems(
                &owner,
                &AssetOpeningLine::field_metas(),
                &table.fields,
            )),
            None => out.push(format!("{owner} the migration writes does not exist")),
        }
    }
    out
}

/// A field and the codes the migration writes into it.
type Codes = (&'static str, Vec<String>);

fn employment_codes() -> Vec<Codes> {
    let codes = dict().employment_types.values().cloned();
    vec![(
        EmploymentTerms::F.employment_type.name(),
        codes.chain([MAIN_EMPLOYMENT.to_string()]).collect(),
    )]
}

fn depreciation_codes() -> Vec<Codes> {
    let methods = dict().asset_methods.values().filter_map(|m| match m {
        AssetMethodValue::Method(code) => Some(code.clone()),
        AssetMethodValue::Unsupported => None,
    });
    let groups = dict().tax_groups_by_account.values().cloned();
    vec![
        (DepreciationTerms::F.method.name(), methods.collect()),
        (DepreciationTerms::F.tax_group.name(), groups.collect()),
    ]
}

fn find<'m>(fields: &'m [FieldMeta], name: &str) -> Option<&'m FieldMeta> {
    fields.iter().find(|f| f.name == name)
}

/// The fields of `written` that `owner` does not have or has with another type.
fn field_problems(owner: &str, written: &[FieldMeta], fields: &[FieldMeta]) -> Vec<String> {
    written
        .iter()
        .filter_map(|ours| match find(fields, &ours.name) {
            None => Some(format!(
                "the field `{}` the migration writes is not a field of {owner}",
                ours.name
            )),
            Some(theirs) if !takes(theirs, ours) => Some(format!(
                "the field `{}` of {owner} is {:?}, the migration writes {:?}",
                ours.name, theirs.kind, ours.kind
            )),
            Some(_) => None,
        })
        .collect()
}

/// Whether the field `theirs` takes a value of `ours`: the same type, or an enumeration for a code
/// that comes from a dictionary or from the file.
fn takes(theirs: &FieldMeta, ours: &FieldMeta) -> bool {
    let code = ours.kind == FieldKind::String && theirs.kind == FieldKind::Enum;
    (theirs.kind == ours.kind || code) && theirs.ref_type == ours.ref_type
}

/// The codes that the enumerations of `owner` do not have. A field without a list of values is
/// already a problem of its type.
fn code_problems(owner: &str, codes: &[Codes], fields: &[FieldMeta]) -> Vec<String> {
    let mut out = Vec::new();
    for (name, written) in codes {
        let Some(values) = find(fields, name).and_then(|f| f.enum_values.as_ref()) else {
            continue;
        };
        let mut unknown: Vec<&String> = written
            .iter()
            .filter(|code| !values.iter().any(|v| v.value == **code))
            .collect();
        unknown.sort();
        unknown.dedup();
        out.extend(unknown.into_iter().map(|code| {
            format!("the code `{code}` the migration writes is not a value of the field `{name}` of {owner}")
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use module_sdk_ledger::EnumValue;

    const CARD: &str = "the card";

    /// The card of the module as it is today: the fields the migration writes, the codes as an
    /// enumeration, and a field of its own.
    fn card() -> Vec<FieldMeta> {
        let mut fields = EmploymentTerms::field_metas();
        fields[0].kind = FieldKind::Enum;
        fields[0].enum_values = Some(vec![
            EnumValue::new("MAIN", "Основне місце роботи"),
            EnumValue::new("GPH", "ЦПД"),
        ]);
        let mut own = fields[1].clone();
        own.name = "allowance".into();
        fields.push(own);
        fields
    }

    #[test]
    fn a_card_with_every_field_agrees() {
        assert_eq!(
            field_problems(CARD, &EmploymentTerms::field_metas(), &card()),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_renamed_field_stops_the_build() {
        let mut fields = card();
        fields[1].name = "monthlySalary".into();

        assert_eq!(
            field_problems(CARD, &EmploymentTerms::field_metas(), &fields),
            ["the field `salary` the migration writes is not a field of the card"]
        );
    }

    #[test]
    fn a_field_of_another_type_stops_the_build() {
        let mut fields = card();
        fields[1].kind = FieldKind::String;

        assert_eq!(
            field_problems(CARD, &EmploymentTerms::field_metas(), &fields),
            ["the field `salary` of the card is String, the migration writes Amount"]
        );
    }

    #[test]
    fn a_dropped_code_stops_the_build() {
        let codes = [("employmentType", vec!["MAIN".into(), "GIG".into()])];

        assert_eq!(
            code_problems(CARD, &codes, &card()),
            [
                "the code `GIG` the migration writes is not a value of the field `employmentType` of the card"
            ]
        );
    }
}
