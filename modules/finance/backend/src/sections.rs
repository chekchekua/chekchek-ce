//! The module's «Створити» actions on the section workplaces («Робоче місце ділянки»): «Нарахування
//! дивідендів» in «Закриття», as key 3 of the page, at place 30, between the core's month closing
//! (10) and the closing module's documents. The payment schedule and the leases stay in the
//! «Створити…» (Ins) menu of «Банк і каса», because the five actions of that page belong to the
//! cash module. The places of the documents in the menu are registered with the types.

use module_sdk_ledger::app::Menu;
use module_sdk_ledger::sections::{Action, Section};
use module_sdk_ledger::{ModuleBuilder, Visibility};

use crate::documents::dividends_accrual::DividendsAccrual;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    // A legal entity only, as the place of the document: a ФОП pays no dividends.
    m.menu(Menu::action(
        Action::create::<DividendsAccrual>(Section::Closing, 30)
            .hint("рішення учасників, рахунок 671")
            .visible(Visibility::legal_entity()),
    ));
}
