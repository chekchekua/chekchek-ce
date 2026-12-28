//! The elements of operating expenses of the months before the start of the books (section III of
//! form № 2), from the document «Обороти до початку обліку».

use module_sdk_ledger::acc;
use module_sdk_ledger::format::money;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::year_frame::PreStartData;

use super::{ELEMENT_ACCOUNTS_8, ELEMENT_COST_ACCOUNTS, ItemElements, element_with_item};
use crate::model::edition::Element;
use crate::model::policy::StatementsPolicy;
use crate::rules::notices::StatementsNotice;

/// The expense elements before the start of the books (НП(С)БО 16, пп. 21–26): the turnovers of
/// class 8 by its accounts and of the function accounts 91–94 by their expense items. These data
/// have no corresponding accounts and no closing to 79 (the document «Обороти до початку обліку»),
/// so a reversal is recognized by the account, whereas in the movements of the books it is
/// recognized by the corresponding account. A credit of 92–94 is a storno or an expense moved away
/// (Дт 39 Кт 92), so the element is Дт − Кт. A credit of class 8 or of 91 is their write-off to 23
/// / 9x and the distribution of 91 to 23 (Інструкція № 291, рах. 80–85, 91), which is an internal
/// transfer, so the element is the debit.
///
/// The scheme «класи 8 і 9» collects the expenses on class 8 and writes them off to 23 / 91–94, so
/// the trial balance of the previous program has the same amounts on both. The data have no
/// correspondence to tell this internal turnover (МР № 433 п. 3.37) by, therefore:
/// * with class 8 entered, the elements are class 8 alone;
/// * without it, they are 91–94.
#[derive(Default)]
pub(super) struct PreStartElements {
    /// The turnovers of 80–84.
    class_8: Vec<(Element, String, Amount)>,
    /// The turnovers of 91–94 without the accounts of `elementsExclude`.
    functions: Vec<(Element, String, Amount)>,
    /// The cost of finished goods and services sold (901, 903): it was collected on 23, whose
    /// elements only class 8 knows.
    cost_of_sales: Amount,
}

impl PreStartElements {
    pub(super) fn of(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        pre: &PreStartData,
        policy: &StatementsPolicy,
    ) -> Result<Self> {
        let chart = ctx.chart()?;
        let mut items = ItemElements::default();
        let mut out = Self::default();

        for t in &pre.turnovers {
            if let Some((_, element)) = ELEMENT_ACCOUNTS_8
                .iter()
                .find(|(p, _)| t.account.starts_with(p))
            {
                // A credit of class 8 is its write-off, an internal transfer.
                out.class_8.push((*element, t.account.clone(), t.dr));
            } else if is_function_account(&t.account, policy) {
                let item =
                    module_sdk_ledger::costs::sub_of(&chart, &t.account, &t.subs, "expense_item");
                let item_element = items.of(ctx, item.as_ref())?;
                let element = element_with_item(&t.account, "", item_element.as_deref());
                out.functions.push((
                    element,
                    t.account.clone(),
                    function_expense(&t.account, t.dr, t.cr),
                ));
            } else if COLLECTED_ON_PRODUCTION
                .iter()
                .any(|a| t.account.starts_with(a))
            {
                out.cost_of_sales += t.dr - t.cr;
            }
        }
        Ok(out)
    }

    /// What the form must say: which accounts the elements are of, or which data are missing.
    pub(super) fn note(&self) -> Option<Notice> {
        let class_8 = sum_of(&self.class_8);
        let functions = sum_of(&self.functions);
        if self.class_8.is_empty() {
            return self.cost_of_sales.is_positive().then(|| {
                incomplete_elements(format!(
                    "собівартість {} (рахунки 901, 903) без елементів",
                    money(self.cost_of_sales)
                ))
            });
        }
        if class_8 < functions {
            return Some(incomplete_elements(format!(
                "клас 8 — {}, рахунки 91–94 — {}",
                money(class_8),
                money(functions)
            )));
        }
        (!functions.is_zero()).then(|| {
            Notice::new(
                StatementsNotice::PreStartElementsClass8,
                format!(
                    "Елементи операційних витрат до початку обліку взято з рахунків класу 8 — {}; рахунки 91–94 ({}) вдруге не додано: на них списано клас 8",
                    money(class_8),
                    money(functions)
                ),
            )
        })
    }

    pub(super) fn elements(self) -> Vec<(Element, String, Amount)> {
        if self.class_8.is_empty() {
            self.functions
        } else {
            self.class_8
        }
    }
}

/// The cost of sales accounts whose costs were collected on 23 (901, 903). The cost of goods (902)
/// is not an element.
const COLLECTED_ON_PRODUCTION: &[&str] = &[
    acc::COST_OF_FINISHED_GOODS_SOLD.code(),
    acc::COST_OF_SERVICES.code(),
];

fn sum_of(elements: &[(Element, String, Amount)]) -> Amount {
    elements.iter().map(|(_, _, v)| *v).sum()
}

/// Whether `account` is 91–94 and its expense is an element.
fn is_function_account(account: &str, policy: &StatementsPolicy) -> bool {
    account.starts_with('9')
        && ELEMENT_COST_ACCOUNTS.iter().any(|p| account.starts_with(p))
        && !policy
            .excluded_accounts()
            .iter()
            .any(|p| account.starts_with(p.code()))
}

/// The expense of a turnover of 91–94: a credit of 91 is its distribution to 23, a credit of 92–94
/// is a storno.
fn function_expense(account: &str, dr: Amount, cr: Amount) -> Amount {
    if account.starts_with(acc::OVERHEADS.code()) {
        dr
    } else {
        dr - cr
    }
}

fn incomplete_elements(what: String) -> Notice {
    Notice::new(
        StatementsNotice::PreStartElementsIncomplete,
        format!("Елементи операційних витрат до початку обліку неповні: {what}"),
    )
    .cause("Розділ III форми № 2 показує всі операційні витрати року за елементами: внесіть у документ «Обороти до початку обліку» обороти Дт рахунків 80–84 за всіма витратами, зокрема виробничими (рахунок 23), — у результат документа клас 8 не входить")
}
