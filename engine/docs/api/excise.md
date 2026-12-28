<!-- Згенеровано `ledgerd api-docs` з документа OpenRPC збірки; не редагуйте вручну. Оновити: `ledgerd api-docs --out engine/docs/api`. -->
# `excise` — Оптова торгівля підакцизними товарами

Місячний звіт про обсяги обігу

[← Зміст](README.md). Методів: 1; типів документів: 1; звітів: 0. Для агента те саме дає `api.module {code: "excise"}`.

## Типи документів

| Код | Назва | Проводиться | Команди форми |
|---|---|---|---|
| `doc:excise.turnover_report` | Звіт № 1-ОП | так | `excise.turnoverReport.fill` |

## Довідники

| Код | Назва |
|---|---|
| `catalog:excise.product_kind` | Вид продукції для звіту № 1-ОП |

## Методи

- [`excise.turnoverReport.fill`](#exciseturnoverreportfill) — Залишки й обіг звіту № 1-ОП з документів за місяць, без запису

### excise.turnoverReport.fill

Залишки й обіг звіту № 1-ОП з документів за місяць, без запису

> Будує рядки документа з даних обліку, не зберігаючи; записати й провести — doc.save {doc, post: true}.

вид `QUERY`; ефект `NONE`; швидкість `SLOW_ON_LARGE_DATA`; заповнює документ `excise.turnover_report`.

| Параметр | Тип | Обов'язковий | Назва | LIVR |
|---|---|---|---|---|
| `doc` | `DocumentInput` | так | Документ | `["required",{"nested_object":{"id":"uuid","type":["required","string"],"org":["r…` |

Результат: `Document`.

| Помилка | Код | Що робити |
|---|---:|---|
| `VALIDATION` | 1001 | Виправте поля з data.messages (pointer) і повторіть |
| `BUSINESS` | 1006 | Правило обліку не дозволяє: прочитайте message, без змін не повторюйте |

Приклад (Сценарій «Звіт № 1-ОП за січень 2027: усі графи; вино 0,75 л — 6,14 дал за формулою проти 6,15 на складі, виправлення підтверджує бухгалтер», крок 16):

```json
{"doc":{"id":"$january","type":"excise.turnover_report","org":"$org","number":"1ОП-000001","date":"2027-02-04","seq":12,"status":"POSTED","deletionMark":false,"version":3,"basedOn":null,"comment":"","header":{"reportKind":"REPORTING","month":"2027-01","reportKind$":"Звітний"},"tables":{"obstacles":[],"turnover":["…","…","…"],"parties":["…","…","…"],"places":["…","…","…"],"licences":["…","…","…"],"…
→ {"id":"$january","type":"excise.turnover_report","org":"$org","number":"1ОП-000001","date":"2027-02-04","seq":12,"status":"POSTED","deletionMark":false,"version":3,"basedOn":null,"comment":"","header":{"reportKind":"REPORTING","month":"2027-01","reportKind$":"Звітний"},"tables":{"obstacles":[],"turnover":["…","…","…"],"parties":["…","…","…"],"places":["…","…","…"],"licences":["…","…","…"],"choices":[],"corrections":["…"],"items":["…","…","…"]},"totals":{"kindsCount":9},"parties":[],"typeLabel":"Звіт № 1-ОП","org$":"ТОВ «Приклад Трейд»","warnings":[{"field":"turnover","message":"Вина виноградні…
```

Помилки з випадків:

- `1006` «Звіт уже подано до ДПС, тому його числа не змінюються. Щоб виправити їх, створіть «Звітний новий» до граничного строку або «Уточнений» після нього. Якщо дату подання введено помилково, спершу очистьте…» — Сценарій «Звіт № 1-ОП: подані числа не змінюються, наступний місяць починається з них — 14,00 проти 13,50 дал на складі; строки», крок 9

