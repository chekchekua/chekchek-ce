//! What the module posts, with numbers computed by hand from the norm: the environmental tax of a
//! quarter, the land tax of a month, and the limit of the rent for land.

use mod_localtax::LocalTaxModule;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::TestApp;
use pretty_assertions::assert_eq;

const KATOTTG: &str = "UA80000000000093317";

struct World {
    t: TestApp,
    org: Id,
    community: Id,
}

/// A legal entity and a community with the land tax rate of 2 % for the purpose 03.07 from 2026.
fn world() -> World {
    let mut t = TestApp::builder()
        .platform(module_sdk_ledger::print::PrintModule)
        .module(LocalTaxModule)
        .build();
    let org = t.org("ТОВ «Сталь-Конструкція»");
    let office = t.by_code("tax_office", "2650");
    let community = t.catalog(
        "localtax.territorial_community",
        "Київська міська територіальна громада",
        json!({
            "katottg": KATOTTG,
            "taxOffice": office,
            "landRates": [{
                "validFrom": "2026-01-01", "purpose": "03.07", "withNgo": true, "rate": "2",
                "decision": "Рішення ради № 1/1 (вигадане)"
            }],
        }),
    );
    World { t, org, community }
}

fn a(s: &str) -> Amount {
    s.parse().unwrap()
}

fn entry(dr: &str, cr: &str, amount: &str) -> (String, String, Amount) {
    (dr.to_string(), cr.to_string(), a(amount))
}

/// The card of a plot of 3 000 m² with the valuation of 1 000,00 UAH/m² of 2025, with `more` fields.
fn plot(w: &World, more: Value) -> Value {
    let mut data = json!({
        "org": w.org, "community": w.community, "katottg": KATOTTG, "address": "м. Київ, вул. Прикладна, 1",
        "cadastralNumber": "8000000000:91:123:0045", "purpose": "03.07",
        "insideSettlement": true, "areaSqm": "3000", "ngoUnit": "SQM", "ngoPerUnit": "1000",
        "ngoYear": 2025, "expense": {"account": "92"},
    });
    for (name, value) in more.as_object().unwrap() {
        data[name] = value.clone();
    }
    data
}

/// п. 243.1 ПКУ: nitrogen oxides 2 t × 2 574,43 = 5 148,86; carbon monoxide 1,5 t × 96,99 =
/// 145,485 → 145,49 (each substance on its own, п. 249.3); 5 148,86 + 145,49 = 5 294,35.
#[test]
fn the_environmental_tax_of_a_quarter() {
    let mut w = world();
    let source = w.t.catalog(
        "localtax.emission_source",
        "Котельня цеху",
        json!({"org": w.org, "community": w.community, "katottg": KATOTTG, "permit": "Дозвіл № 1 (вигаданий)"}),
    );
    let pollutant = |name: &str| {
        w.t.read(|ctx| ctx.catalog_items("localtax.pollutant", None))
            .into_iter()
            .find(|p| p.name == name)
            .expect(name)
            .id
    };
    let (nox, co) = (pollutant("Азоту оксиди"), pollutant("Вуглецю окис"));

    let doc = w.t.post_doc(
        "localtax.eco_tax_calc",
        w.org,
        "2026-09-30",
        json!({"source": source, "expense": {"account": "92"}}),
        json!({"emissions": [
            {"pollutant": nox, "volume": "2"},
            {"pollutant": co, "volume": "1.5"},
        ]}),
    );

    assert_eq!(w.t.entry_triples(doc), vec![entry("92", "641", "5294.35")]);
}

/// The valuation of 2025 is indexed for 2026 by 1,08 (ст. 289 ПКУ): 1 000,00 × 1,08 = 1 080,00. The
/// tax of the year is 3 000 × 1 080,00 × 2 % = 64 800,00, of a month 64 800 / 12 = 5 400,00
/// (п. 286.2 ПКУ); the expense of the month goes to the result (Дт 791).
#[test]
fn the_land_tax_of_a_month() {
    let mut w = world();
    let owned = json!({
        "rightKind": "OWNERSHIP", "rightDate": "2025-03-15", "rightDocNumber": "301234567",
        "rightRegNumber": "2900000080000",
        "rightDocument": "Витяг з Державного реєстру речових прав",
    });
    let data = plot(&w, owned);
    w.t.catalog("localtax.land_plot", "Ділянка під магазином", data);

    let result = w.t.close_month(json!({"org": w.org, "period": "2026-01"}));

    let doc = Id::parse(result["docId"].as_str().expect("the closing document")).unwrap();
    assert_eq!(
        w.t.entry_triples(doc),
        vec![entry("92", "641", "5400.00"), entry("791", "92", "5400.00"),]
    );
}

/// пп. 288.5.2 ПКУ: the rent is not above 12 % of the valuation, by the norm of the day the right
/// arose. Without that day the limit is unknown, so only the blank day is an error.
#[test]
fn the_limit_of_the_rent_is_of_the_day_of_the_right() {
    let mut w = world();
    let council = w.t.counterparty("Міська рада громади (вигадана)");
    let lease = w.t.catalog(
        "contract",
        "Договір оренди землі № 15/26",
        json!({"org": w.org, "counterparty": council, "kind": "OTHER"}),
    );
    let lease_of = |rate: &str| {
        json!({
            "rightKind": "LEASE", "leaseContract": lease, "leaseContractDate": "2026-03-01",
            "leaseContractNumber": "15/26", "leaseEndDate": "2036-03-15",
            "rightRegNumber": "5600000080000", "leaseRate": rate,
        })
    };
    let mut dated = plot(&w, lease_of("13"));
    dated["rightDate"] = json!("2026-03-16");
    let undated = plot(&w, lease_of("13"));

    let mut errors = |data: Value| -> Vec<String> {
        let e = w.t.err(
            "catalog.save",
            json!({"type": "localtax.land_plot", "item": {"name": "Орендована ділянка", "data": data}}),
        );
        assert_eq!(e.code, 1001, "{e:?}");
        let messages = e.data["messages"].as_array().unwrap();
        messages
            .iter()
            .map(|m| m["field"].as_str().unwrap().to_string())
            .collect()
    };

    assert_eq!(errors(dated), vec!["data.leaseRate"]);
    assert_eq!(errors(undated), vec!["data.rightDate"]);
}
