//! The retail excise (акцизний податок з реалізації суб'єктами господарювання роздрібної торгівлі
//! підакцизних товарів): who bears it, its rate and its budget.
//!
//! * The object is the sale of beer and alcoholic drinks to consumers (ПКУ пп. 213.1.9, 14.1.212).
//!   Tobacco is not among them: its producer or importer pays the excise (пп. 212.1.17, 213.1.14).
//! * The base is the value with VAT and without this excise (пп. 214.1.4), the rate is 5 %
//!   (пп. 215.3.10), so the excise in a price is `price × 5 / 105`.
//! * The base of VAT does not include it (п. 188.1).
//! * Spoiled, destroyed and missing goods count as sold to consumers (пп. 14.1.212), except the
//!   cases of п. 216.3.
//!
//! The rate and the list of goods are dated norms of the module (`norms/retail.yaml`).

use module_sdk_ledger::core_catalogs::Predefined;
use module_sdk_ledger::kernel::{GrossAmount, Percent, Rounding};
use module_sdk_ledger::kinds::{Tax, Warehouse};
use module_sdk_ledger::norms::keys::def;
use module_sdk_ledger::norms::{
    NUMBER, Norm, NormColumn, NormDef, NormGroup, NormKind, NormList, NormRow, NormUnit,
    NotInForce, in_group,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldEnum, Kind, Ref};
use module_sdk_ledger::{acc, acc::Side};

/// The tax of the catalog `tax` the module seeds.
pub const TAX: Predefined<Tax> = Predefined::new("retail_excise");

/// The expense item of the excise on spoiled and missing goods (949).
pub const LOSS_ITEM: &str = "retail_excise_losses";

/// The code of the budget classification of the excise of retail sellers (Класифікація доходів
/// бюджету, наказ МФУ від 14.01.2011 № 11 (unverified: the code)).
pub const BUDGET_CODE: &str = "14040200";

/// The group of the goods of the retail excise: a row of додаток 5 to the excise return.
#[derive(
    FieldEnum, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExciseGroup {
    /// Row 1.1.
    #[value(code = "SPIRITS", label = "Лікеро-горілчана продукція")]
    Spirits,
    /// Row 1.2.
    #[value(
        code = "WINE",
        label = "Виноробна продукція, інші спиртові дистиляти, продукти з вмістом спирту 8,5 % і більше"
    )]
    Wine,
    /// Row 1.3.
    #[value(code = "BEER", label = "Пиво")]
    Beer,
    /// Row 1.5: goods of any group that count as sold.
    #[value(code = "LOST", label = "Зіпсовані, знищені й відсутні товари")]
    Lost,
}

/// A row of [`EXCISE_GOODS`]: a code of УКТ ЗЕД as the Code writes it (a heading of 4 digits or a
/// longer code, spaces allowed) and its group.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExciseGoodsRow {
    pub code: String,
    pub group: ExciseGroup,
}

impl NormRow for ExciseGoodsRow {
    const COLUMNS: &'static [NormColumn] = &[
        NormColumn {
            name: "code",
            label: "Код товару згідно з УКТ ЗЕД",
            unit: NormUnit::Code,
        },
        NormColumn {
            name: "group",
            label: "Група (SPIRITS — лікеро-горілчана продукція, WINE — виноробна продукція й спиртові дистиляти, BEER — пиво)",
            unit: NormUnit::Code,
        },
    ];
}

/// Ставка акцизного податку з роздрібного продажу, % (пп. 215.3.10 ПКУ).
pub const EXCISE_RATE: Norm<Percent, NotInForce> = Norm::percent(def(
    "retail.excise_rate",
    "Акцизний податок з роздрібного продажу пива й алкогольних напоїв, %",
    NUMBER,
    Some(2),
))
.or_not_in_force();

/// Товари, роздрібний продаж яких оподатковується акцизним податком (пп. 14.1.5, 213.1.9 ПКУ).
pub const EXCISE_GOODS: NormList<ExciseGoodsRow, NotInForce> = NormList::new(def(
    "retail.excise_goods",
    "Товари, з роздрібного продажу яких сплачують акцизний податок: коди УКТ ЗЕД і рядок додатка 5 до декларації",
    NormKind::List,
    None,
))
.or_not_in_force();

/// The norms of the retail excise.
pub const NORM_DEFS: &[NormDef] =
    &in_group(NormGroup::Vat, [EXCISE_RATE.def(), EXCISE_GOODS.def()]);

/// The digits of a code of УКТ ЗЕД («2208 20» → «220820»).
fn digits(code: &str) -> String {
    code.chars().filter(char::is_ascii_digit).collect()
}

/// The retail excise in force on a date.
#[derive(Debug, Clone, PartialEq)]
pub struct RetailExcise {
    rate: Percent,
    goods: Vec<(String, ExciseGroup)>,
}

impl RetailExcise {
    /// The rate and the goods on `date`; `None` when either norm is not in force.
    pub fn on(ctx: &dyn module_sdk_ledger::BoundedReads, date: Date) -> Result<Option<Self>> {
        let (Some(rate), Some(goods)) = (EXCISE_RATE.on(ctx, date)?, EXCISE_GOODS.on(ctx, date)?)
        else {
            return Ok(None);
        };
        Ok(Some(RetailExcise {
            rate,
            goods: goods
                .into_iter()
                .map(|row| (digits(&row.code), row.group))
                .collect(),
        }))
    }

    /// The rate in percent.
    pub fn rate(&self) -> Percent {
        self.rate
    }

    /// The group of goods with the code `uktzed`, by the longest code of the list that starts it;
    /// `None` for goods whose sale bears no retail excise.
    pub fn group_of(&self, uktzed: &str) -> Option<ExciseGroup> {
        let code = digits(uktzed);
        self.goods
            .iter()
            .filter(|(prefix, _)| code.starts_with(prefix.as_str()))
            .max_by_key(|(prefix, _)| prefix.len())
            .map(|(_, group)| *group)
    }

    /// The excise in the value `gross` of goods sold (`gross × 5 / 105`, to the kopeck).
    pub fn in_gross(&self, gross: GrossAmount) -> Amount {
        // The same arithmetic as that of the VAT in a price: a tax on top of its base.
        gross.split_vat(self.rate, Rounding::Kopeck).vat()
    }
}

/// The side of 641 with the excise of a shop: the tax and the place of trade (the excise is paid
/// «за місцем здійснення реалізації», пп. 222.3.2 ПКУ).
pub fn side(chart: &Chart, tax: Ref<Tax>, place: Ref<Warehouse>) -> Side {
    Side::by_kind(
        chart,
        &acc::TAXES.account(),
        &[
            (Tax::CODE, tax.to_string()),
            (Warehouse::CODE, place.to_string()),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn excise() -> RetailExcise {
        RetailExcise {
            rate: Percent::from_int(5),
            goods: [
                ("2203", ExciseGroup::Beer),
                ("2208", ExciseGroup::Spirits),
                ("220820", ExciseGroup::Wine),
            ]
            .map(|(code, group)| (code.to_string(), group))
            .to_vec(),
        }
    }

    #[test]
    fn the_longest_code_gives_the_group() {
        let excise = excise();
        assert_eq!(excise.group_of("2203000100"), Some(ExciseGroup::Beer));
        assert_eq!(excise.group_of("2208 60 11 00"), Some(ExciseGroup::Spirits));
        assert_eq!(excise.group_of("2208201200"), Some(ExciseGroup::Wine));
        // Tobacco, a code that is cut short, no code.
        assert_eq!(excise.group_of("2402209020"), None);
        assert_eq!(excise.group_of("220"), None);
        assert_eq!(excise.group_of(""), None);
    }

    #[test]
    fn the_excise_in_a_price() {
        // пп. 214.1.4, 215.3.10 ПКУ: 4 921,00 × 5 / 105 = 234,33; 259,00 × 5 / 105 = 12,33
        let of = |gross: &str| {
            let gross: Amount = gross.parse().expect("an amount");
            excise()
                .in_gross(GrossAmount::from_amount(gross))
                .to_string()
        };
        assert_eq!(of("4921"), "234.33");
        assert_eq!(of("259"), "12.33");
        assert_eq!(of("598"), "28.48");
    }
}
