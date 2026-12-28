# mod-consignment — Комісія і переробка

Обліковий модуль. Власні запаси, що перебувають в іншої особи: товари в комісіонера (субрахунок 283) і матеріали в переробника (субрахунок 206, давальницька сировина) — передача, звіт комісіонера, повернення, надходження продукції з переробки, списання запасів у комісіонера чи переробника. І навпаки: чужі запаси в нас, поза балансом — сировина замовника (022), коли ми переробник, і товари комітента (024), коли ми комісіонер.

Власного розрахунку собівартості модуль не має: його документи просять рушій оцінити рух (`module_sdk_ledger::stock::Valuation`), а оцінює постачальник собівартості (`module_sdk_ledger::stock::CostingProvider`, сьогодні це `mod-inventory`). Модуль написано лише через рушій: без залежностей від інших модулів, без прямого SQL до таблиць рушія і без кодів інших модулів.

- **Залежить від:** контракту `module-sdk-ledger`; від інших модулів — ні.
- **Точки розширення:** потребує `CostingProvider` (надає `mod-inventory`); надає `VatLiabilityExplainer`; додає оцінюваний регістр (`ValuedRegisters`), рядки вхідного ПДВ (`VatInputRows`), вкладку вступних залишків (`OpeningContributors`), види договорів (`ContractKinds`) і субконто «Договори» на 283 і 206 (`ChartPatches`).
- **Довідка:** `modules/consignment/docs/help/27-consignment.md`.

## Що реєструє

| Що | Коди |
|---|---|
| Документи | `transfer`, `report`, `return`, `processing_transfer`, `processing_receipt`, `processing_return`, `agent_stock_writeoff`, `tolling_receipt`, `tolling_report`, `goods_receipt`, `goods_sale`, `committent_report`, `goods_return` — усі з префіксом `consignment.` |
| Друковані форми | `waybill`, `report`, `return_waybill`, `processing_transfer_act`, `processing_receipt_act`, `processing_return_waybill`, `agent_writeoff_act`, `tolling_receipt_act`, `tolling_report_form`, `goods_receipt_act`, `goods_sale_waybill`, `committent_report_form`, `goods_return_act` — усі з префіксом `consignment.` |
| Види договорів | `COMMISSION_AGENT` «З комісіонером», `PROCESSOR` «З переробником», `COMMITTENT` «З комітентом» |
| Розширення довідника | поля комісійної винагороди й строку звіту в картці `contract` |
| Регістри | `consignment.stock_at_agents` — оцінюваний, з дзеркалом рахунків 283 і 206; `consignment.committent_sales` — продані товари комітентів, яких ще немає у звіті. Чужі запаси регістру не мають: їх читають з рахунків 022 і 024 |
| Калькулятори | `consignment.conditional`, `consignment.min_base`, `consignment.off_balance` |
| Правила обліку | `consignment.stock_at_agents_matches_ledger`, `consignment.stock_at_agents_qty_matches_ledger`, `consignment.stock_at_agents_zero_qty_zero_amount` |
| Крок закриття | `consignment.checks` — без номера: після закриття собівартості, перед закриттям доходів і витрат; лише перевіряє, нічого не проводить |
| Звіт | `consignment.agent_stock_balance` |
| Методи RPC | `consignment.goods.fill` |

Ще модуль розміщує свої документи й звіт у розділі меню «Склад» і створює потрібні йому статті витрат і доходів (`consignment.items`).

## Будова

```
src/
  lib.rs           ConsignmentModule: маніфест і register()
  sections.rs      розміщення в меню
  model/           код модуля, види договорів, ролі сторін, субконто рахунків
  extensions/      розширення картки рушія contract
  documents/       тека на кожен тип документа з його друкованими формами; спільні поля й рядки
  registers/       регістр запасів у комісіонерів і переробників (оцінка, дзеркало, правила) і регістр проданого без звіту
  calculators/     калькулятори умовного постачання, мінімальної бази ПДВ і позабалансового обліку
  closing/         крок перевірок
  queries/         залишок у контрагента, черга передач
  reports/         звіт про запаси в комісіонерів і переробників
  rules/           повідомлення модуля
  ports/           точка розширення, яку модуль надає
  print/           спільна частина друкованих форм
  usecases/        файл на кожен метод RPC
  setup/           початкове заповнення, зразки друку
templates/         шаблони Typst друкованих форм
```

## Тести

`cargo test -p mod-consignment`: unit-тести черги передач, мінімальної бази ПДВ, позабалансового калькулятора, проведення звіту комісіонера, розміщення в меню й відповіді методу RPC. Інтеграційних тестів у крейті немає: модулю потрібен постачальник собівартості.
