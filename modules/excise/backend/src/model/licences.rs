//! The licences of the trade in excisable goods (Закон № 3817-IX, ст. 41 ч. 2): those of the
//! wholesaler, which make it file the report № 1-ОП, and that of its buyer, which decides the column
//! of a sale.

use module_sdk_ledger::typed::FieldEnum;

/// What a wholesale licence of the organization is for.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WholesaleGoods {
    #[value(code = "ALCOHOL", label = "Алкогольні напої")]
    Alcohol,
    #[value(code = "TOBACCO", label = "Тютюнові вироби")]
    Tobacco,
    #[value(
        code = "LIQUIDS",
        label = "Рідини, що використовуються в електронних сигаретах"
    )]
    Liquids,
}

/// The licence of a buyer: графи 8.1, 8.2 and 8.3. A buyer with both licences is a wholesaler.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuyerLicence {
    #[value(code = "WHOLESALE", label = "Оптова (або оптова й роздрібна)")]
    Wholesale,
    #[value(code = "RETAIL", label = "Лише роздрібна")]
    Retail,
    #[value(code = "NONE", label = "Ліцензії немає")]
    None,
}
