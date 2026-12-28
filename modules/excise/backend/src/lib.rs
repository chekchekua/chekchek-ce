//! The module `excise`: the wholesale of alcohol, tobacco and liquids for electronic cigarettes and
//! its monthly report № 1-ОП (Закон № 3817-IX, ст. 72 ч. 3; наказ Мінфіну від 22.12.2025 № 641).
//!
//! * [`model`]: the catalog of the kinds of product and the licences;
//! * [`extensions`]: what the cards of the core lack for the report (the kind and the capacity of an
//!   item, the licences of the organization, the licence of a buyer, the number of a storage place);
//! * [`domain`]: the pure rules — the units, the columns and their formula, the rounding, the own
//!   shops;
//! * [`queries`]: the report from the movements of the register `stock`;
//! * [`documents`]: «Звіт № 1-ОП» with its print form;
//! * [`review`]: its deadlines.
//!
//! The columns of the report come from the documents of other modules through the port
//! `module_sdk_ledger::ports::GoodsFlows` and the capabilities of the types. The file for the tax
//! service is not made yet: its scheme has not been checked.
#![forbid(unsafe_code)]
#![deny(clippy::float_arithmetic)]
#![cfg_attr(
    test,
    allow(
        clippy::as_conversions,
        clippy::wildcard_enum_match_arm,
        clippy::string_slice,
        clippy::let_underscore_must_use,
        reason = "the `#[cfg(test)]` modules (X1-c): the rules guard the production code, which \
                  the build without `test` checks; clippy.toml exempts unwrap/expect/panic there"
    )
)]

pub mod documents;
pub mod domain;
pub mod extensions;
mod help_pages;
pub mod model;
pub mod queries;
pub mod review;
pub mod rules;
mod setup;
pub mod usecases;

use module_sdk_ledger::prelude::*;

module_sdk_ledger::sdk_requirement!(pub SDK = "2.x");

/// The `excise` module.
pub struct ExciseModule;

impl Module for ExciseModule {
    fn manifest(&self) -> module_sdk_ledger::Manifest {
        module_sdk_ledger::Manifest::new(model::MODULE, "Оптова торгівля підакцизними товарами")
            .applies_to_all("ліцензію на оптову торгівлю алкоголем, тютюном чи рідинами для електронних сигарет може мати і юридична особа, і ФОП; без ліцензії в картці організації модуль нічого не нагадує")
            .version(env!("CARGO_PKG_VERSION"))
            .summary("Місячний звіт про обсяги обігу")
            .rpc_label(model::MODULE, "Підакцизні товари")
            .guide(include_str!("../guides/excise_turnover_report.yaml"))
            .gathers::<dyn module_sdk_ledger::ports::GoodsFlows>()
    }

    fn register(&self, m: &mut ModuleBuilder<'_>) {
        help_pages::register(m);
        model::register(m);
        extensions::register(m);
        documents::register(m);
        rules::register(m);
        usecases::register(m);
        setup::register(m);
        review::register(m);
    }
}
