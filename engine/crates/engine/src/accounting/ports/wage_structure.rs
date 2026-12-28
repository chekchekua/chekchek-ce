//! The port for the composition of the wages on 23: which part of them is not the basic wage.
//!
//! The overhead of production is distributed by the base the enterprise chose (НП(С)БО 16 «Витрати»
//! п. 16), and one of the bases is the basic wage. What belongs to it is the pay for the work done:
//! the tariff, the salary, the piece rates (Інструкція зі статистики заробітної плати № 5 п. 2.1).
//! The bonuses, the vacation pay and the compensation of an unused vacation are the additional wage
//! (п. 2.2), and the sick pay is outside the wages (розд. 3).
//!
//! The kind of an accrual says it, and the kinds belong to mod-payroll. Without a provider all the
//! wages on 23 are the basic wage, as those entered by hand.

use std::collections::BTreeMap;

use kernel::{Amount, Period};

use crate::error::Result;
use crate::gl::CarriedSide;
use crate::kinds::Organization;
use crate::posting::PostingReads;
use crate::typed::Ref;

/// What the wages on 23 consist of.
#[engine_macros::scoped]
pub trait WageStructure: Send + Sync {
    /// The amounts debited to 23 in `period` that are not the basic wage, by the side of the
    /// entries: the accruals of the other kinds and the provision for vacations. An amount may be
    /// negative (a recalculation).
    fn beyond_basic(
        &self,
        ctx: &dyn PostingReads,
        org: Ref<Organization>,
        period: Period,
    ) -> Result<BTreeMap<CarriedSide, Amount>>;
}
