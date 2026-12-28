// What the server says of the postings, the movements and the related documents
// of an invoice, for the tests of the parts of the panel.

import '../../../../support/fake_rpc.dart';
import '../../../../support/fixtures.dart';

/// `doc.movements.get` as the server sends it: account names (`dr$`), subconto
/// ids (`drSub`) and names (`drSub$`).
final panelMovements = <String, Object?>{
  'gl': [
    {
      'lineNo': 1,
      'source': 'primary',
      'sourceLabel': 'Документ',
      'date': '2026-03-15',
      'dr': '361',
      r'dr$': 'Розрахунки з вітчизняними покупцями',
      'drSub': [alphaId, 'contract-5'],
      r'drSub$': ['ТОВ «Альфа»', 'Договір № 5'],
      'cr': '702',
      r'cr$': 'Дохід від реалізації товарів',
      'crSub': <String>[],
      r'crSub$': <String>[],
      'amount': '1440.00',
      'content': 'Реалізація товарів',
    },
    {
      'lineNo': 2,
      'source': 'inventory.costing',
      'sourceLabel': 'Собівартість списання',
      'date': '2026-03-15',
      'dr': '902',
      r'dr$': 'Собівартість реалізованих товарів',
      'drSub': <String>[],
      r'drSub$': <String>[],
      'cr': '281',
      r'cr$': 'Товари на складі',
      'crSub': [itemChairId, warehouseId],
      r'crSub$': ['Стілець офісний', 'Основний склад'],
      'amount': '300.00',
      'content': 'Собівартість',
    },
  ],
  // The server's total (`glTotal`): 1 440,00 + 300,00.
  'glTotal': {'amount': '1740.00'},
  'registers': movementsJson['registers'],
};

/// A currency purchase as `doc.movements.get` sends it: the GL entries with
/// their currency, `cash` with a currency code dimension, and `settlements`,
/// whose currency is that of the contract (`contract$currency`).
final panelCurrencyMovements = <String, Object?>{
  'gl': [
    {
      'lineNo': 1,
      'source': 'primary',
      'sourceLabel': 'Документ',
      'date': '2026-03-15',
      'dr': '312',
      r'dr$': 'Поточні рахунки в іноземній валюті',
      'drSub': ['acc-usd'],
      r'drSub$': ['Валютний рахунок'],
      'cr': '333',
      r'cr$': 'Грошові кошти в дорозі в іноземній валюті',
      'crSub': <String>[],
      r'crSub$': <String>[],
      'amount': '4150.00',
      'curAmount': '100.00',
      'currency': 'USD',
      'content': 'Зарахування валюти',
    },
    {
      'lineNo': 2,
      'source': 'primary',
      'sourceLabel': 'Документ',
      'date': '2026-03-15',
      'dr': '333',
      r'dr$': 'Грошові кошти в дорозі в іноземній валюті',
      'drSub': <String>[],
      r'drSub$': <String>[],
      'cr': '311',
      r'cr$': 'Поточні рахунки в національній валюті',
      'crSub': ['acc-uah'],
      r'crSub$': ['Поточний рахунок'],
      'amount': '4200.00',
      'content': 'Списання гривні',
    },
  ],
  // The server's total (`glTotal`): 4 150,00 + 4 200,00, with the currency
  // amount of the only entry in USD.
  'glTotal': {'amount': '8350.00', 'curAmount': '100.00', 'currency': 'USD'},
  'registers': [
    {
      'register': 'cash',
      'label': 'Грошові кошти',
      'dims': [
        {'name': 'kind', 'label': 'Вид'},
        {'name': 'account', 'label': 'Рахунок / каса', 'refType': 'catalog'},
        {'name': 'currency', 'label': 'Валюта'},
      ],
      'resources': [
        {'name': 'amount', 'label': 'Сума, грн', 'kind': 'AMOUNT'},
        {
          'name': 'curAmount',
          'label': 'Сума у валюті рахунку',
          'kind': 'AMOUNT',
          'currencyOf': 'currency',
        },
      ],
      'rows': [
        {
          'date': '2026-03-15',
          'sign': -1,
          'kind': 'BANK',
          r'kind$': 'Банківський рахунок',
          'account': 'acc-uah',
          r'account$': 'Поточний рахунок',
          r'account$type': 'bank_account',
          'currency': 'UAH',
          'amount': '4200.00',
          'curAmount': '4200.00',
        },
        {
          'date': '2026-03-15',
          'sign': 1,
          'kind': 'BANK',
          r'kind$': 'Банківський рахунок',
          'account': 'acc-usd',
          r'account$': 'Валютний рахунок',
          r'account$type': 'bank_account',
          'currency': 'USD',
          'amount': '4150.00',
          'curAmount': '100.00',
        },
      ],
    },
    {
      'register': 'settlements',
      'label': 'Розрахунки з контрагентами',
      'dims': [
        {
          'name': 'counterparty',
          'label': 'Контрагент',
          'refType': 'counterparty',
        },
        {'name': 'contract', 'label': 'Договір', 'refType': 'contract'},
      ],
      'resources': [
        {'name': 'amount', 'label': 'Сума, грн', 'kind': 'AMOUNT'},
        {
          'name': 'curAmount',
          'label': 'Сума у валюті',
          'kind': 'AMOUNT',
          'currencyOf': 'contract',
        },
        {'name': 'vatAmount', 'label': 'ПДВ', 'kind': 'AMOUNT'},
      ],
      'rows': [
        {
          'date': '2026-03-15',
          'sign': 1,
          'counterparty': alphaId,
          r'counterparty$': 'ТОВ «Альфа»',
          'contract': 'contract-5',
          r'contract$': 'Договір № 5',
          'amount': '1440.00',
          'curAmount': '1440.00',
          'vatAmount': '240.00',
        },
        {
          'date': '2026-03-15',
          'sign': 1,
          'counterparty': alphaId,
          r'counterparty$': 'ТОВ «Альфа»',
          'contract': 'contract-usd',
          r'contract$': 'Контракт № E-1',
          r'contract$currency': 'USD',
          'amount': '4150.00',
          'curAmount': '100.00',
        },
      ],
    },
  ],
};

FakeRpc panelRpc({String status = 'POSTED'}) => standardRpc()
  ..onValue('doc.get', invoiceJson(status: status))
  ..onValue('doc.movements.get', panelMovements)
  ..onValue('links.get', relatedJson)
  ..onValue('doc.version.list', versionsJson)
  ..on('doc.save', (p) {
    final doc = recalcInvoice(Map<String, Object?>.from(p['doc']! as Map));
    return {
      ...doc,
      'version': ((doc['version'] as int?) ?? 0) + 1,
      'status': p['post'] == true ? 'POSTED' : 'DRAFT',
    };
  });
