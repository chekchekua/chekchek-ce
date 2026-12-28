//! The entries of the year in № 1-підприємництво: revenue, costs, capital investments and the events
//! of sections 1, 2, 5.

use std::collections::{BTreeMap, HashMap};

use module_sdk_ledger::acc;
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::year_frame::is_opening_entry;

use super::{Survey, starts_any};
use crate::queries::compute::ELEMENT_INTERNAL;
use crate::queries::survey::attrs::{Attrs, StatKind, asset_rows, detail_within};

/// The cost accounts whose debits make up the costs (classes 2 and 9; class 8 is [`CLASS8`]).
const COST: &[&str] = &["23", "24", "91", "92", "93", "94"];
/// Class 8 «Витрати за елементами» (80–84).
const CLASS8: &[&str] = &["80", "81", "82", "83", "84"];
/// Sub-accounts of 94 that count neither as material costs nor as services in гр. 6 (бланк № 202,
/// наказ Держстату від 13.08.2026 № 202). The Роз'яснення від 10.07.2025 № 19.1.2-12/33-25 count in
/// this column the materials consumed and the services paid to third parties (including financial
/// services other than interest) and exclude («не включає») the goods for resale (943, МР № 433
/// п. 3.37), losses from spoilage, fines and penalties. The negative difference of a currency
/// purchase (942), exchange differences, bad debts and write-downs are neither a consumed material
/// nor a paid service. The Роз'яснення were written for an earlier form, and none is published for
/// № 202. The services «performed by third parties» exclude financial assets (Регламент (ЄС)
/// 2020/1197, змінна 240101, read in a secondary copy **(unverified)**). The bank fee of a currency
/// purchase is a financial service of гр. 6: it is posted to 92, not to 942.
const OUTSIDE: &[&str] = &["942", "943", "944", "945", "946", "947", "948"];
/// The revenue (розд. IV.3): 701–703 and the income from the operating lease 713, less the
/// deductions 704 net of their own reversals. The VAT of a return (Дт 643 Кт 704) is not a
/// deduction from the revenue without VAT.
const REVENUE: &[&str] = &["701", "702", "703", "713"];
/// The deductions from the revenue (704).
const DEDUCTIONS: &str = acc::REVENUE_DEDUCTIONS.code();
/// Operating lease income, included in the revenue of the form alongside line 2000 of form 2
/// (Роз'яснення, розд. XIII: «ряд. 300 гр. 2 … рахунок 70 або 70 і 71»).
const LEASE_INCOME: &str = acc::OPERATING_LEASE_INCOME.code();
/// The credits of a capital investment made by the enterprise itself (гр. 3, 4, розд. IV.4–5).
const OWN_PRODUCTION: &[&str] = &[
    "13", "20", "22", "23", "25", "26", "471", "65", "66", "91", "92",
];
/// The taxes of 64 that are not «податки та збори, пов'язані з виробництвом» (ряд. 505, розд. VI.6:
/// «не відображає податку на прибуток підприємств, єдиного внеску …, сум ПДВ», nor the taxes
/// withheld from the employees). These are codes of the core catalog `tax`.
const NOT_PRODUCTION_TAXES: &[&str] = &["pdfo", "military_levy", "vat", "profit_tax", "esv"];
/// The divisions of ОНП of the energy products (ряд. 504, розд. VI.5): coal, oil and gas, coke
/// and oil products, electricity, gas, steam.
const ENERGY: &[&str] = &["05", "06", "19", "35"];
/// The КВЕД classes for the lease of own assets (ряд. 106).
const LEASE_OUT: &[&str] = &["68.20", "77.11", "77.12", "77.3"];
/// The classes of construction (ряд. 501, розд. VI.2): section F.
const CONSTRUCTION: &[&str] = &["41", "42", "43"];

/// The settlements with the suppliers and with the other creditors.
const SUPPLIERS: &[&str] = &["63", "68"];
/// The same with the advances paid and the accountable persons (37).
const PURCHASE_SETTLEMENTS: &[&str] = &["63", "68", "37"];

/// Reads the entries of the year: revenue, costs, capital investments and the events of sections 1,
/// 2, 5. Returns the ЄСВ of the costs (гр. 10) by the document that charged it; it is spread over
/// the classes by person afterwards ([`super::social::social_by_activity`]).
pub(super) fn ledger(
    ctx: &ReadCtx<'_>,
    s: &mut Survey,
    a: &mut Attrs,
    entries: &[StoredGlEntry],
    start_cards: &BTreeMap<String, Amount>,
) -> Result<BTreeMap<Id, Amount>> {
    let mut year = YearEntries {
        ctx,
        s,
        a,
        start_cards,
        social: BTreeMap::new(),
        capex_docs: HashMap::new(),
        purchases: HashMap::new(),
        vat: HashMap::new(),
    };
    for e in entries {
        let g = &e.entry;
        let of_result = g.dr.starts_with(acc::FINANCIAL_RESULTS.code())
            || g.cr.starts_with(acc::FINANCIAL_RESULTS.code());
        if g.dr.is_empty() || g.cr.is_empty() || is_opening_entry(g) || of_result {
            continue;
        }
        year.add(e)?;
    }
    year.add_investment_vat();
    Ok(year.social)
}

/// The figures of the form that the entries of the year give.
struct YearEntries<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    s: &'a mut Survey,
    a: &'a mut Attrs,
    /// The original cost of the asset cards at the start of the year.
    start_cards: &'a BTreeMap<String, Amount>,
    /// The ЄСВ of the costs by document.
    social: BTreeMap<Id, Amount>,
    /// The capital investments of a document by the row of section 9.1.
    capex_docs: HashMap<Id, Vec<(String, Amount)>>,
    /// The purchases and the VAT of a document.
    purchases: HashMap<Id, Amount>,
    vat: HashMap<Id, Amount>,
}

/// A cost entry with the function account it belongs to.
struct Cost<'e> {
    entry: &'e GlEntry,
    /// The subconto of the function account.
    own: [&'e Option<String>; 3],
    /// The subconto of the resource, then those of the function account.
    subs: [&'e Option<String>; 6],
}

impl YearEntries<'_, '_> {
    fn add(&mut self, e: &StoredGlEntry) -> Result<()> {
        let g = &e.entry;
        self.add_revenue(g)?;
        self.add_cost_of_sales(g)?;
        if starts_any(&g.dr, COST) || starts_any(&g.dr, CLASS8) {
            self.add_cost(g, e.recorder_id)?;
        }
        self.add_stock_purchase(g)?;
        self.note_nonresident_purchase(g)?;
        self.add_purchase_and_vat(g, e.recorder_id);
        if g.dr.starts_with(acc::CAPITAL_INVESTMENTS.code())
            && !g.cr.starts_with(acc::CAPITAL_INVESTMENTS.code())
        {
            self.add_investment(g, e.recorder_id)?;
        }
        self.add_other_income(g)
    }

    fn add_revenue(&mut self, g: &GlEntry) -> Result<()> {
        let (sign, own, other) = if starts_any(&g.cr, REVENUE) || g.cr.starts_with(DEDUCTIONS) {
            (g.amount, &g.cr_sub, &g.dr_sub)
        } else if starts_any(&g.dr, REVENUE) || g.dr.starts_with(DEDUCTIONS) {
            (Amount::ZERO - g.amount, &g.dr_sub, &g.cr_sub)
        } else {
            return Ok(());
        };
        if g.cr.starts_with(LEASE_INCOME) {
            self.s.lease_income += g.amount;
        } else if g.dr.starts_with(LEASE_INCOME) {
            self.s.lease_income -= g.amount;
        }
        let kved = self.a.kved_of(
            self.ctx,
            &[&other[0], &other[1], &other[2], &own[0], &own[1], &own[2]],
        )?;
        let account = if sign.is_negative() { &g.dr } else { &g.cr };
        if self.a.nonresident(self.ctx, &[&other[0], &other[1]])? {
            self.s.abroad.trade = true;
            if account.starts_with(acc::REVENUE_SERVICES.code())
                || account.starts_with(acc::OPERATING_LEASE_INCOME.code())
            {
                self.s.abroad.services = true;
            }
        }
        // An entry without its КВЕД goes to the main activity of the organization.
        let code = match &kved {
            Some(kved) => kved.0.clone(),
            None => self.s.main_kved.0.clone(),
        };
        if starts_any(&code, CONSTRUCTION) {
            self.s.construction += sign;
        }
        if starts_any(&code, LEASE_OUT) && sign.is_positive() {
            self.s.leases.leased_out = true;
        }
        self.s.activity(kved).revenue += sign;
        Ok(())
    }

    /// The cost of sales by КВЕД class (Дт 901–903, less the reversals Кт 90 against accounts other
    /// than 79): the class of the item, the contract or the expense item of the entry, otherwise the
    /// main class. This is the allocation base for the shared workers.
    fn add_cost_of_sales(&mut self, g: &GlEntry) -> Result<()> {
        let sign = if g.dr.starts_with(acc::COST_OF_SALES.code())
            && !g.cr.starts_with(acc::COST_OF_SALES.code())
        {
            g.amount
        } else if g.cr.starts_with(acc::COST_OF_SALES.code())
            && !g.dr.starts_with(acc::COST_OF_SALES.code())
        {
            Amount::ZERO - g.amount
        } else {
            return Ok(());
        };
        let kved = self.a.kved_of(
            self.ctx,
            &[
                &g.dr_sub[0],
                &g.dr_sub[1],
                &g.dr_sub[2],
                &g.cr_sub[0],
                &g.cr_sub[1],
                &g.cr_sub[2],
            ],
        )?;
        self.s.activity(kved).cost_of_sales += sign;
        Ok(())
    }

    /// Adds one cost entry to its column. The social charges (гр. 10) are kept by document, because
    /// they are spread by person at the end ([`super::social::social_by_activity`]).
    fn add_cost(&mut self, g: &GlEntry, recorder: Id) -> Result<()> {
        if starts_any(&g.cr, ELEMENT_INTERNAL) {
            return Ok(());
        }
        // An expense on class 8 keeps the function account it belongs to (the origin).
        let (own_account, own) = match (&g.origin, starts_any(&g.dr, CLASS8)) {
            (Some(o), true) => (o.account.as_str(), &o.sub),
            _ => (g.dr.as_str(), &g.dr_sub),
        };
        if starts_any(own_account, OUTSIDE) || starts_any(&g.dr, OUTSIDE) {
            return Ok(());
        }
        let cost = Cost {
            entry: g,
            own: own.each_ref(),
            subs: [
                &g.cr_sub[0],
                &g.cr_sub[1],
                &g.cr_sub[2],
                &own[0],
                &own[1],
                &own[2],
            ],
        };
        let cr = g.cr.as_str();
        if cr.starts_with(acc::DEPRECIATION.code()) {
            let kved = self.a.kved_of(self.ctx, &cost.own)?;
            self.s.activity(kved).depreciation += g.amount;
            return Ok(());
        }
        if cr.starts_with(acc::INSURANCE_SETTLEMENTS.code()) {
            // The ЄСВ has no employee subconto, so it is spread by person at the end.
            *self.social.entry(recorder).or_default() += g.amount;
            return Ok(());
        }
        let labour_685 = cr.starts_with(acc::OTHER_CREDITORS.code())
            && self
                .a
                .cost_element_of(self.ctx, &cost.own)?
                .starts_with("81");
        if starts_any(cr, &["66", "471", "477"]) || labour_685 {
            return self.add_labour(&cost);
        }
        if cr.starts_with(acc::TAX_SETTLEMENTS.code()) {
            let tax = self.a.code_of(self.ctx, &g.cr_sub[0])?;
            if !NOT_PRODUCTION_TAXES.contains(&tax.as_str()) {
                self.s.taxes += g.amount;
            }
            return Ok(());
        }
        if cr.starts_with(acc::PROVISIONS.code()) {
            return Ok(());
        }
        self.add_materials_and_services(&cost)
    }

    /// Гр. 9, with the employee that the entry names.
    fn add_labour(&mut self, cost: &Cost<'_>) -> Result<()> {
        let amount = cost.entry.amount;
        let kved = self.a.kved_of(self.ctx, &cost.subs)?;
        let person = self.a.employee_of(self.ctx, &cost.subs)?;
        let activity = self.s.activity(kved);
        activity.labor += amount;
        if let Some(p) = person {
            *activity.labor_by_person.entry(p).or_default() += amount;
        }
        Ok(())
    }

    /// Гр. 6 and 7, the row of section 4 by the ОНП code and the details of sections 1, 4 and 5; the
    /// per diem has a row of its own.
    fn add_materials_and_services(&mut self, cost: &Cost<'_>) -> Result<()> {
        let amount = cost.entry.amount;
        let kind = self.a.kind_of(self.ctx, &cost.own)?;
        if kind == Some(StatKind::PerDiem) {
            self.s.per_diem += amount;
            return Ok(());
        }
        let kved = self.a.kved_of(self.ctx, &cost.subs)?;
        let activity = self.s.activity(kved);
        activity.materials += amount;
        if kind == Some(StatKind::Subcontract) {
            activity.subcontract += amount;
        }
        let onp = self.a.onp_of(self.ctx, &cost.subs)?;
        self.add_product(cost, kind, onp.as_deref())?;
        if let Some(o) = onp.as_deref() {
            if starts_any(o, ENERGY) && !starts_any(&cost.entry.cr, &["20", "22"]) {
                self.s.energy += amount;
            }
            if starts_any(o, &["68", "77"]) || kind == Some(StatKind::LeaseOverYear) {
                self.s.leases.leased_in = true;
            }
        }
        Ok(())
    }

    /// The row of section 4; without one, the cost is kept by its expense item for the notice.
    fn add_product(
        &mut self,
        cost: &Cost<'_>,
        kind: Option<StatKind>,
        onp: Option<&str>,
    ) -> Result<()> {
        let amount = cost.entry.amount;
        let edition = &self.s.edition;
        let Some(line) = onp
            .and_then(|o| edition.product_line(o))
            .map(|r| r.line.clone())
        else {
            let label = expense_label(self.ctx, &cost.own, onp)?;
            *self.s.unclassified.entry(label).or_default() += amount;
            return Ok(());
        };
        if kind == Some(StatKind::LeaseOverYear) && edition.lease_of.contains(&line) {
            self.s.lease += amount;
        }
        if kind == Some(StatKind::RecruitmentAgency) && self.s.edition.agency_of.contains(&line) {
            self.s.agency += amount;
        }
        *self.s.products.entry(line).or_default() += amount;
        Ok(())
    }

    fn add_stock_purchase(&mut self, g: &GlEntry) -> Result<()> {
        if !starts_any(&g.cr, PURCHASE_SETTLEMENTS) {
            return Ok(());
        }
        // Energy bought to stock (ряд. 504: «придбання», not the use).
        if starts_any(&g.dr, &["20", "22"]) {
            let onp = self.a.onp_of(self.ctx, &[&g.dr_sub[0]])?;
            if onp.as_deref().is_some_and(|o| starts_any(o, ENERGY)) {
                self.s.energy += g.amount;
            }
        }
        // Goods bought for resale (гр. 17, розд. IV.15).
        if g.dr.starts_with(acc::GOODS.code()) && !starts_any(&g.dr, &["285", "286"]) {
            self.s.goods_bought += g.amount;
        }
        Ok(())
    }

    /// Section 2: goods and services bought from a nonresident. A service is what № 9-ЗЕЗ counts,
    /// «послуг, наданих нерезидентом» (Роз'яснення до № 9-ЗЕЗ, розд. II п. 1): an expense of the
    /// cost accounts or of future periods. The exchange differences on the debt to a nonresident
    /// supplier (Дт 945 Кт 632) and the other sub-accounts 942–948 are not a purchase of a service
    /// (a goods-only import is «Ні» in ряд. 201).
    fn note_nonresident_purchase(&mut self, g: &GlEntry) -> Result<()> {
        if !starts_any(&g.cr, SUPPLIERS)
            || !self
                .a
                .nonresident(self.ctx, &[&g.cr_sub[0], &g.cr_sub[1]])?
        {
            return Ok(());
        }
        let cost = starts_any(&g.dr, COST)
            || starts_any(&g.dr, CLASS8)
            || g.dr.starts_with(acc::PREPAID_EXPENSES.code());
        if cost && !starts_any(&g.dr, OUTSIDE) {
            self.s.abroad.services = true;
            self.s.abroad.trade = true;
        } else if starts_any(&g.dr, &["15", "20", "22", "28"]) {
            self.s.abroad.trade = true;
        }
        Ok(())
    }

    /// The purchases and the VAT of a document, for the VAT of its capital investments.
    fn add_purchase_and_vat(&mut self, g: &GlEntry, recorder: Id) {
        let suppliers = [acc::SUPPLIERS_GROUP.code(), acc::OTHER_DEBTORS_GROUP.code()];
        let from_supplier = starts_any(&g.cr, &suppliers);
        let is_vat = starts_any(&g.dr, &[acc::TAXES.code(), acc::TAX_CREDIT.code()]);
        if from_supplier && !is_vat {
            *self.purchases.entry(recorder).or_default() += g.amount;
        }
        if is_vat && (from_supplier || g.cr.starts_with(acc::OTHER_SETTLEMENTS.code())) {
            *self.vat.entry(recorder).or_default() += g.amount;
        }
    }

    fn add_investment(&mut self, g: &GlEntry, recorder: Id) -> Result<()> {
        let main = self.s.main_kved.clone();
        let amount = g.amount;
        // гр. 3, 4: made by the enterprise itself (розд. IV.4, IV.5)
        if starts_any(&g.cr, OWN_PRODUCTION) {
            let act = self.s.activity(Some(main.clone()));
            act.own_use += amount;
            act.own_invest += amount;
        }
        // The free receipt is no capital investment (розд. X.3).
        if g.cr.starts_with(acc::DONATED_NONCURRENT_ASSETS.code()) {
            return Ok(());
        }
        // гр. 5: the tangible assets 151, 152, 153, 155 (розд. IV.6)
        if starts_any(&g.dr, &["151", "152", "153", "155"]) {
            self.s.activity(Some(main)).capex += amount;
        }
        let card = self.a.asset(self.ctx, &g.dr_sub[0], &g.dr)?;
        let (_, row, detail) = asset_rows(card.kind);
        let improvement = g.dr_sub[0]
            .as_ref()
            .and_then(|c| self.start_cards.get(c))
            .is_some_and(|v| v.is_positive());
        let lease = g.cr.starts_with(acc::FINANCE_LEASE_LIABILITIES.code());
        let details = [Some(detail), detail_within(detail)];
        let rows = std::iter::once(row).chain(details.into_iter().flatten());
        for r in rows.filter(|r| !r.is_empty()) {
            let m = self.s.capex_rows.entry(r.to_string()).or_default();
            if improvement {
                m.improvement += amount;
            } else if card.used {
                m.used += amount;
            } else {
                m.new += amount;
            }
            if lease {
                m.lease += amount;
            }
        }
        let doc = self.capex_docs.entry(recorder).or_default();
        doc.push((row.to_string(), amount));
        for r in details.into_iter().flatten().filter(|r| !r.is_empty()) {
            doc.push((r.to_string(), amount));
        }
        Ok(())
    }

    /// Section 5: the sale of non-current assets and the subsidies.
    fn add_other_income(&mut self, g: &GlEntry) -> Result<()> {
        // ряд. 500: the sale of non-current assets (712, the core item `asset_sale`)
        let sales = acc::OTHER_CURRENT_ASSET_SALES_INCOME.code();
        if g.cr.starts_with(sales) && self.a.code_of(self.ctx, &g.cr_sub[0])? == "asset_sale" {
            self.s.asset_sale += g.amount;
        }
        if g.dr.starts_with(sales) && self.a.code_of(self.ctx, &g.dr_sub[0])? == "asset_sale" {
            self.s.asset_sale -= g.amount;
        }
        // ряд. 502: the targeted financing recognised as income (Дт 48 Кт 71)
        if g.dr.starts_with(acc::TARGET_FINANCING.code())
            && g.cr.starts_with(acc::OTHER_OPERATING_INCOME.code())
        {
            self.s.subsidies += g.amount;
        }
        Ok(())
    }

    /// Section 9.2: takes the VAT of a capital investment document in the share that the investment
    /// has in its purchases (the tax credit, п. 198.1 ПКУ: the VAT that the documents carry
    /// separately).
    fn add_investment_vat(&mut self) {
        for (doc, rows) in std::mem::take(&mut self.capex_docs) {
            let (Some(v), Some(total)) = (self.vat.get(&doc), self.purchases.get(&doc)) else {
                continue;
            };
            if !total.is_positive() {
                continue;
            }
            for (row, amount) in rows {
                let share = amount.decimal() / total.decimal();
                let part = v.mul_dec(share);
                self.s.capex_rows.entry(row).or_default().vat += part;
            }
        }
    }
}

/// The name of the expense item of an entry without a row of section 4, for the notice.
fn expense_label(ctx: &ReadCtx<'_>, subs: &[&Option<String>], onp: Option<&str>) -> Result<String> {
    let mut name = String::new();
    for s in subs.iter().filter_map(|s| s.as_ref()) {
        if let Ok(id) = Id::parse(s)
            && let Some(i) = ctx.catalog_item_opt(&id)?
            && i.catalog_type == ExpenseItem::CODE
        {
            name = i.name;
            break;
        }
    }
    if name.is_empty() {
        name = "без статті витрат".into();
    }
    Ok(match onp {
        Some(o) => format!("{name} (код ОНП {o} не відповідає рядкам бланка)"),
        None => name,
    })
}
