//! `hr.tenure.get {person, date, org?}`: the insurance tenure and total tenure of a person on a
//! date, from the periods on the card (`tenure`) and the employments in the database, and the sick
//! pay percentage for the tenure (ст. 17 Закону № 1105-XIV).

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::core_catalogs::Person;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref};
use module_sdk_ledger::usecase::Access;

use crate::hr::queries::card::{Tenure, tenure};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct TenureInput {
        person: ["required", "uuid"],
        date: ["required", "date"],
        org: "uuid",
    }
}

pub struct TenureGet;

impl Query for TenureGet {
    const NAME: &'static str = "hr.tenure.get";
    /// The tenure is a part of the personal file (its screen calls the method).
    const ACCESS: Access = Access::processor("hr.personalFile", ProcAction::View);
    const DESCRIPTION: &'static str = "Страховий і загальний стаж особи на дату (періоди картки і роботи в базі) та відсоток оплати лікарняних за стажем";
    const LABELS: &'static [(&'static str, &'static str)] =
        &[("person", "Фізична особа"), ("date", "Дата")];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = TenureInput;
    type Output = Tenure;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(&self, input: TenureInput, ctx: &module_sdk_ledger::ReadCtx<'_>) -> Result<Tenure> {
        ctx.catalog_item_of(Person::CODE, &input.person)
            .map_err(|_| Error::field("person", "Фізичну особу не знайдено"))?;
        let org = input.org.map(|o| *o);
        tenure(ctx, Ref::new(*input.person), *input.date, org.as_ref())
    }
}
