use super::*;
use pretty_assertions::assert_eq;
use rust_decimal_macros::dec;

fn a(s: &str) -> Amount {
    s.parse().unwrap()
}

/// The limits seeded on 05.10.2016 (`deduction_limit_*`): 20 % / 50 % / 70 % / 50 %.
const LIMITS: DeductionLimits = DeductionLimits {
    general: Share::fraction(20, 2),
    writs_total: Share::fraction(50, 2),
    alimony: Share::fraction(70, 2),
    damage: Share::fraction(50, 2),
};

#[test]
fn deduction_limits() {
    use DeductionGroup::*;
    // G6: the net is 23 100; alimony of 5 775 is within 70 %; the union dues and the loan are
    // voluntary.
    let r = limit_deductions(
        a("23100"),
        &[
            DeductionClaim {
                group: Alimony,
                due: a("5775"),
            },
            DeductionClaim {
                group: Voluntary,
                due: a("300"),
            },
            DeductionClaim {
                group: Voluntary,
                due: a("2000"),
            },
        ],
        &LIMITS,
    );
    assert_eq!(r.withheld, vec![a("5775.00"), a("300.00"), a("2000.00")]);
    assert_eq!(r.ceiling, a("16170.00"));
    // G7: net 6 930; alimony 3 512 + arrears 1 500 → 70 % = 4 851: arrears 1 339
    let r = limit_deductions(
        a("6930"),
        &[
            DeductionClaim {
                group: AlimonyDebt,
                due: a("1500"),
            },
            DeductionClaim {
                group: Alimony,
                due: a("3512"),
            },
        ],
        &LIMITS,
    );
    assert_eq!(r.withheld, vec![a("1339.00"), a("3512.00")]);
    assert_eq!(r.ceiling, a("4851.00"));
    // The arrears come after the current alimony: 3 512 were used before them.
    assert_eq!(r.used[0].all, a("3512.00"));
    // Two writs, each ≤ 20 % (variant (а)): 10 000 × 20 % = 2 000 each. The employer's order
    // gets what they left of the general 20 %: 2 000 − 4 000 < 0, so nothing.
    let r = limit_deductions(
        a("10000"),
        &[
            DeductionClaim {
                group: Writ,
                due: a("3000"),
            },
            DeductionClaim {
                group: Writ,
                due: a("3000"),
            },
            DeductionClaim {
                group: Article127,
                due: a("3000"),
            },
        ],
        &LIMITS,
    );
    assert_eq!(r.withheld, vec![a("2000.00"), a("2000.00"), a("0.00")]);
    assert_eq!(r.shared, vec![None, None, None]);
    assert_eq!(
        r.limited_by[2].as_ref().map(Reason::code),
        Some(r::DEDUCTION_LIMIT_ORDERS)
    );
    // Two orders of the employer share one 20 % limit (ст. 128 ч. 1 КЗпП).
    let r = limit_deductions(
        a("15400"),
        &[
            DeductionClaim {
                group: Article127,
                due: a("2000"),
            },
            DeductionClaim {
                group: Article127,
                due: a("2000"),
            },
        ],
        &LIMITS,
    );
    assert_eq!(r.withheld, vec![a("2000.00"), a("1080.00")]);
    // There is nothing to withhold from a non-positive net (voluntary deductions are still
    // requested).
    let r = limit_deductions(
        a("-5"),
        &[DeductionClaim {
            group: Alimony,
            due: a("100"),
        }],
        &LIMITS,
    );
    assert_eq!(r.withheld, vec![Amount::ZERO]);
}

/// The accepted method: the orders of the employer get what the writs left of the general 20 %;
/// the alimony is not counted in it (ч. 3 ст. 128 КЗпП).
#[test]
fn the_orders_get_what_the_writs_left_of_the_general_20_percent() {
    use DeductionGroup::*;
    let net = a("15400");
    let order = || DeductionClaim {
        group: Article127,
        due: a("2000"),
    };
    // A writ 5 000 → 3 080,00 (20 %); the orders 2 000 + 2 000 → 0,00 + 0,00.
    let r = limit_deductions(net, &[writ("5000"), order(), order()], &LIMITS);
    assert_eq!(r.withheld, vec![a("3080.00"), a("0.00"), a("0.00")]);
    // A writ of 1 540 (10 %): the order gets 3 080 − 1 540 = 1 540,00, and the next one gets
    // nothing.
    let r = limit_deductions(net, &[writ("1540"), order(), order()], &LIMITS);
    assert_eq!(r.withheld, vec![a("1540.00"), a("1540.00"), a("0.00")]);
    // No writ: 2 000 + 1 080 (the orders share the 20 % in their order).
    let r = limit_deductions(net, &[order(), order()], &LIMITS);
    assert_eq!(r.withheld, vec![a("2000.00"), a("1080.00")]);
    // Alimony 5 000 is not in the 20 %: the order 2 000 ≤ 3 080; 7 000 ≤ 70 % = 10 780.
    let alimony = DeductionClaim {
        group: Alimony,
        due: a("5000"),
    };
    let r = limit_deductions(net, &[alimony, order()], &LIMITS);
    assert_eq!(r.withheld, vec![a("5000.00"), a("2000.00")]);
}

#[test]
fn deduction_limits_follow_the_parameters() {
    let order = |due| DeductionClaim {
        group: DeductionGroup::Article127,
        due: a(due),
    };
    // A hypothetical general limit of 25 %: 7 700 × 25 % = 1 925.00.
    let limits = DeductionLimits {
        general: Share::fraction(25, 2),
        ..LIMITS
    };
    let r = limit_deductions(a("7700"), &[order("3460")], &limits);
    assert_eq!(r.withheld, vec![a("1925.00")]);
    assert_eq!(
        (r.ceiling, r.ceiling_rate),
        (a("3850.00"), Exact::new(dec!(0.50)))
    );
    // A hypothetical alimony ceiling of 60 %: 10 000 × 60 % = 6 000.00.
    let limits = DeductionLimits {
        alimony: Share::fraction(60, 2),
        ..LIMITS
    };
    let alimony = DeductionClaim {
        group: DeductionGroup::Alimony,
        due: a("7000"),
    };
    let r = limit_deductions(a("10000"), &[alimony], &limits);
    assert_eq!(r.withheld, vec![a("6000.00")]);
    assert_eq!(r.ceiling_rate, Exact::new(dec!(0.60)));
    // Damage to health has its own limit, here a hypothetical 40 %: 15 400 × 40 % = 6 160.00
    // (the 50 % of all the writs would give 7 700.00).
    let damage = DeductionClaim {
        group: DeductionGroup::Damage,
        due: a("10000"),
    };
    let r = limit_deductions(a("15400"), std::slice::from_ref(&damage), &LIMITS);
    assert_eq!(r.withheld, vec![a("7700.00")]);
    let limits = DeductionLimits {
        damage: Share::fraction(40, 2),
        ..LIMITS
    };
    let r = limit_deductions(a("15400"), &[damage], &limits);
    assert_eq!(r.withheld, vec![a("6160.00")]);
}

fn writ(due: &str) -> DeductionClaim {
    DeductionClaim {
        group: DeductionGroup::Writ,
        due: a(due),
    }
}

/// The trace of the writ `index` of a queue under `variant`: its amount and that the trace
/// verifies; the reasons are checked by the callers.
fn queue_trace(
    net: &str,
    claims: &[&str],
    index: usize,
    variant: WritsLimit,
) -> (Amount, module_sdk_ledger::kernel::trace::Trace) {
    let mut c = Calc::on();
    let lim = LimitVals::input(&mut c, &LIMITS, false);
    let net = c.amount("net", a(net), Source::Input);
    let claims: Vec<Val> = claims
        .iter()
        .enumerate()
        .map(|(k, due)| {
            let code = if k == index { "claim" } else { "otherClaim" };
            c.amount(code, a(due), Source::Input)
        })
        .collect();
    let used = UsedVals::input(&mut c, &Used::default());
    let g = GroupClaims {
        claims: &claims,
        index,
        variant,
    };
    let v = withheld_t(
        &mut c,
        &net,
        &claims[index],
        DeductionGroup::Writ,
        &lim,
        &used,
        Some(&g),
    );
    let t = c.finish("payroll.deduction_limits", &v).expect("on");
    assert!(t.verify().is_ok(), "{}", t.formula_text());
    (v.amount(), t)
}

/// [`WritsLimit`], the example: net 15 400,00, two writs of 5 000,00. (а) 3 080,00 + 3 080,00,
/// to pay 9 240,00; (б) 1 540,00 + 1 540,00, to pay 12 320,00; (в) 3 080,00 + 0,00. The variant
/// in force is (а).
#[test]
fn the_variants_of_several_writs() {
    assert_eq!(WRITS_LIMIT, WritsLimit::EachWrit);
    let two = [writ("5000"), writ("5000")];
    let net = a("15400");
    let paid = |r: &DeductionResult| net - r.withheld.iter().copied().sum::<Amount>();
    // (а): 15 400 × 20 % = 3 080,00 each; 6 160,00 ≤ 50 % = 7 700,00
    let r = limit_deductions_as(net, &two, &LIMITS, WritsLimit::EachWrit);
    assert_eq!(r.withheld, vec![a("3080.00"), a("3080.00")]);
    assert_eq!(paid(&r), a("9240.00"));
    assert_eq!(r.shared, vec![None, None]);
    assert_eq!(limit_deductions(net, &two, &LIMITS), r);
    // (б): one 3 080,00 × 5 000 / 10 000 = 1 540,00 each
    let r = limit_deductions_as(net, &two, &LIMITS, WritsLimit::SharedInProportion);
    assert_eq!(r.withheld, vec![a("1540.00"), a("1540.00")]);
    assert_eq!(paid(&r), a("12320.00"));
    // (в): one 3 080,00, the first document first
    let r = limit_deductions_as(net, &two, &LIMITS, WritsLimit::SharedInOrder);
    assert_eq!(r.withheld, vec![a("3080.00"), a("0.00")]);
    assert_eq!(paid(&r), a("12320.00"));
    // The traces give the same amounts.
    for (variant, amounts) in [
        (WritsLimit::EachWrit, ["3080.00", "3080.00"]),
        (WritsLimit::SharedInProportion, ["1540.00", "1540.00"]),
        (WritsLimit::SharedInOrder, ["3080.00", "0.00"]),
    ] {
        for (index, amount) in amounts.iter().enumerate() {
            let (v, _) = queue_trace("15400", &["5000", "5000"], index, variant);
            assert_eq!(v, a(amount), "{variant:?}, writ {index}");
        }
    }
}

/// Variant (а): each writ stays within its own 20 %; when the writs exceed the general limit of
/// 50 % (70 % with alimony for children), it is split in proportion to their amounts.
#[test]
fn each_writ_has_its_own_20_percent_within_the_general_limit() {
    use DeductionGroup::*;
    let net = a("15400");
    // 6 000 → 3 080,00 (20 %), 3 000 → 3 000,00; 6 080,00 ≤ 7 700,00
    let r = limit_deductions(net, &[writ("6000"), writ("3000")], &LIMITS);
    assert_eq!(r.withheld, vec![a("3080.00"), a("3000.00")]);
    // Three of 2 000,00: all of them, 6 000,00 ≤ 7 700,00.
    let r = limit_deductions(net, &[writ("2000"), writ("2000"), writ("2000")], &LIMITS);
    assert_eq!(r.withheld, vec![a("2000.00"), a("2000.00"), a("2000.00")]);
    // 5 000, 5 000, 2 000 → 3 080 + 3 080 + 2 000 = 8 160 > 7 700: 7 700 × 3 080 / 8 160 =
    // 2 906,3725… → 2 906,37 (twice), 7 700 × 2 000 / 8 160 = 1 887,2549… → 1 887,25. The total
    // is 7 699,99, so the kopeck goes to the largest remainder (0,0049 > 0,0025): 1 887,26.
    let r = limit_deductions(net, &[writ("5000"), writ("5000"), writ("2000")], &LIMITS);
    assert_eq!(r.withheld, vec![a("2906.37"), a("2906.37"), a("1887.26")]);
    assert_eq!(
        r.shared[2],
        Some(Shared {
            members: vec![0, 1, 2],
            pool: a("7700.00")
        })
    );
    // With alimony of 9 000: 70 % = 10 780 − 9 000 = 1 780 for 3 080 + 3 000; 1 780 × 3 080 /
    // 6 080 = 901,710… → 901,71; 1 780 × 3 000 / 6 080 = 878,289… → 878,29.
    let alimony = DeductionClaim {
        group: Alimony,
        due: a("9000"),
    };
    let r = limit_deductions(net, &[writ("5000"), writ("3000"), alimony], &LIMITS);
    assert_eq!(r.withheld, vec![a("901.71"), a("878.29"), a("9000.00")]);
    // Damage comes first: 50 % = 7 700 − 6 000 = 1 700 for 3 080 + 3 000; 1 700 × 3 080 / 6 080
    // = 861,184… → 861,18; 1 700 × 3 000 / 6 080 = 838,815… → 838,82.
    let damage = DeductionClaim {
        group: Damage,
        due: a("6000"),
    };
    let r = limit_deductions(net, &[writ("5000"), writ("3000"), damage], &LIMITS);
    assert_eq!(r.withheld, vec![a("861.18"), a("838.82"), a("6000.00")]);
    // The trace of a share: allocate(pool, the amounts within 20 %)[index].
    let (v, t) = queue_trace("15400", &["5000", "5000", "2000"], 2, WritsLimit::EachWrit);
    assert_eq!(v, a("1887.26"));
    assert!(t.reason(r::DEDUCTION_LIMIT_WRIT).is_some());
    assert!(t.reason(r::DEDUCTION_LIMIT_WRITS_TOTAL).is_some());
    assert!(t.reason(r::DEDUCTION_SHARED_LIMIT).is_some());
}

/// Variant (б): one 20 % for the writs of the kind, in proportion to the claims;
/// the kopecks of the rounding go to the largest remainders, the first of equal ones.
#[test]
fn the_writs_of_one_queue_share_the_limit_in_proportion() {
    use DeductionGroup::*;
    let b = WritsLimit::SharedInProportion;
    // 15 400 × 20 % = 3 080: 3 080 × 6 000 / 9 000 = 2 053,33; × 3 000 / 9 000 = 1 026,67
    let r = limit_deductions_as(a("15400"), &[writ("6000"), writ("3000")], &LIMITS, b);
    assert_eq!(r.withheld, vec![a("2053.33"), a("1026.67")]);
    // Three equal claims: 1 026,666… is cut to 1 026,66 × 3 = 3 079,98, and the two kopecks go
    // to the first two.
    let r = limit_deductions_as(
        a("15400"),
        &[writ("2000"), writ("2000"), writ("2000")],
        &LIMITS,
        b,
    );
    assert_eq!(r.withheld, vec![a("1026.67"), a("1026.67"), a("1026.66")]);
    // The claims fit, so nothing is shared.
    let r = limit_deductions_as(a("15400"), &[writ("1000"), writ("2000")], &LIMITS, b);
    assert_eq!(r.withheld, vec![a("1000.00"), a("2000.00")]);
    assert_eq!(r.shared, vec![None, None]);
    // With alimony: 70 % = 10 780 − 9 000 = 1 780 left for the writs → 1 112,50 and 667,50.
    let alimony = DeductionClaim {
        group: Alimony,
        due: a("9000"),
    };
    let r = limit_deductions_as(
        a("15400"),
        &[writ("5000"), writ("3000"), alimony],
        &LIMITS,
        b,
    );
    assert_eq!(r.withheld, vec![a("1112.50"), a("667.50"), a("9000.00")]);
    // A damage first: 50 % = 7 700 − 6 000 = 1 700 → 1 062,50 and 637,50.
    let damage = DeductionClaim {
        group: Damage,
        due: a("6000"),
    };
    let r = limit_deductions_as(
        a("15400"),
        &[writ("5000"), writ("3000"), damage],
        &LIMITS,
        b,
    );
    assert_eq!(r.withheld, vec![a("1062.50"), a("637.50"), a("6000.00")]);
    // The trace of a share: allocate(pool, claims)[index] with the reason of the share.
    let (v, t) = queue_trace("15400", &["6000", "3000"], 0, b);
    assert_eq!(v, a("2053.33"));
    assert!(t.reason(r::DEDUCTION_LIMIT_WRIT).is_some());
    assert!(t.reason(r::DEDUCTION_SHARED_LIMIT).is_some());
}

/// Variant (в): one 20 % for the writs of the kind, in the order of the documents.
#[test]
fn the_writs_of_one_queue_take_the_limit_in_their_order() {
    let v = WritsLimit::SharedInOrder;
    // Of 3 080, 2 000 goes to the first, 1 080 to the second and nothing to the third.
    let r = limit_deductions_as(
        a("15400"),
        &[writ("2000"), writ("2000"), writ("2000")],
        &LIMITS,
        v,
    );
    assert_eq!(r.withheld, vec![a("2000.00"), a("1080.00"), a("0.00")]);
    let (amount, t) = queue_trace("15400", &["2000", "2000", "2000"], 1, v);
    assert_eq!(amount, a("1080.00"));
    assert!(t.reason(r::DEDUCTION_SHARED_LIMIT).is_some());
    let (amount, _) = queue_trace("15400", &["2000", "2000", "2000"], 2, v);
    assert_eq!(amount, Amount::ZERO);
}

/// The trace of a cut claim: `min(claim, round2(net × limit))` with the reason of the limit
/// that cut it; the limits that did not cut are not in the tree.
#[test]
fn a_withheld_amount_is_traced_with_the_limit_that_cut_it() {
    let mut c = Calc::on();
    let lim = LimitVals::input(&mut c, &LIMITS, false);
    let net = c.amount("net", a("15400"), Source::Input);
    let claim = c.amount("claim", a("5000"), Source::Input);
    let used = UsedVals::input(&mut c, &Used::default());
    let v = withheld_t(
        &mut c,
        &net,
        &claim,
        DeductionGroup::Writ,
        &lim,
        &used,
        None,
    );
    // 15 400 × 20 % = 3 080,00
    assert_eq!(v.amount(), a("3080.00"));
    let t = c.finish("payroll.deduction_limits", &v).expect("on");
    assert_eq!(t.formula_text(), "min(claim, round2(net × generalLimit))");
    assert!(t.reason(r::DEDUCTION_LIMIT_WRIT).is_some());
    assert!(t.verify().is_ok());
    // The alimony base: taxable 9 000, base 9 000, taxes 2 070; 9 000 − 2 070 = 6 930 (9 000 ×
    // 0,77).
    let mut c = Calc::on();
    let base = c.amount("alimonyBase", a("9000"), Source::Input);
    let taxes = c.amount("taxes", a("2070"), Source::Input);
    let taxable = c.amount("taxable", a("9000"), Source::Input);
    let v = alimony_net_t(&mut c, &base, &taxes, &taxable);
    assert_eq!(v.amount(), a("6930.00"));
}

/// An example: 1 400,00 above in October, a full November, a
/// December short of 850,00 (3 000,00 of 3 850,00): the shortfall is carried in full, the
/// overpayment is not set off; January withholds 4 700,00.
#[test]
fn the_overpayment_of_alimony_does_not_cover_a_later_shortfall() {
    let months = [
        ("525", "1925", "0", "1400"),
        ("3850", "3850", "0", "1400"),
        ("3850", "3000", "850", "1400"),
        ("3850", "4700", "0", "1400"),
    ];
    let mut balance = AlimonyBalance::default();
    for (due, withheld, arrears, over) in months {
        balance = balance.after(a(due), a(withheld));
        assert_eq!(
            (balance.arrears, balance.overpaid),
            (a(arrears), a(over)),
            "{due} {withheld}"
        );
    }
    // Two short months in a row: the run keeps their sums (the operands of the trace).
    let run = AlimonyBalance::default()
        .after(a("3850"), a("3000"))
        .after(a("3850"), a("4000"));
    assert_eq!(run.arrears, a("700"));
    assert_eq!(
        (run.start, run.due, run.withheld),
        (Amount::ZERO, a("7700"), a("7000"))
    );
}

/// The executor's calculation replaces the months before it: 0,00 — the shortfall of December
/// is gone with the overpayment; 500,00 and a January short of 100,00 — 600,00.
#[test]
fn the_calculation_of_the_executor_starts_the_arrears_anew() {
    assert_eq!(
        AlimonyBalance::calculated(Amount::ZERO),
        AlimonyBalance::default()
    );
    let b = AlimonyBalance::calculated(a("500")).after(a("3850"), a("3750"));
    assert_eq!((b.arrears, b.start), (a("600"), a("500")));
    assert_eq!(b.overpaid, Amount::ZERO);
}

proptest::proptest! {
    /// The invariant of the calculation that the payroll runs: alimony by a common fraction
    /// (`Portion::Fraction`, the trace) is `base × num / den` rounded to the kopeck once, the
    /// same as `Amount::part_of` and as the rational value in whole kopecks.
    #[test]
    fn alimony_by_a_fraction_is_rounded_once(
        kopecks in 0i64..10_000_000_000,
        num in 1u64..50,
        extra in 0u64..50,
    ) {
        let f = module_sdk_ledger::kernel::Fraction::new(num, num + extra).unwrap();
        let amount = Amount::from_scaled(kopecks);
        let mut c = Calc::off();
        let base = c.amount("base", amount, Source::Input);
        let n = c.coef("shareNumerator", f.num().into(), Source::Input);
        let d = c.coef("shareDenominator", f.den().into(), Source::Input);
        let (v, raised) =
            alimony_share_t(&mut c, &base, Portion::Fraction { num: &n, den: &d }, None);
        let p = i128::from(kopecks) * i128::from(f.num());
        let q = i128::from(f.den());
        let expected = Amount::from_scaled(i64::try_from((2 * p + q) / (2 * q)).unwrap());
        proptest::prop_assert!(!raised);
        proptest::prop_assert_eq!(v.amount(), expected);
        proptest::prop_assert_eq!(v.amount(), amount.part_of(f, module_sdk_ledger::kernel::Rounding::Kopeck));
    }
}
