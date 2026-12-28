// «Пов'язані документи»: the subordination tree with its groups and repeats,
// the empty tab, the keyboard.
import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/format/formatters.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/features/documents/document_form_page/document_form_page.dart';

import '../../../../../harness_core/harness.dart';
import '../../../../../support/fake_rpc.dart';
import '../../../../../support/fixtures.dart';
import '../../../../../support/test_app.dart';
import '../document_panels_fixtures.dart';

import 'package:oblik/features/documents/document_form_page/document_panels/related_view/related_view.dart';

/// The window sizes that every screen is checked at (UX: «Перевіряй на
/// 1280×700, 1440×900, 1920×1080, 2560×1440»).
const _windows = [
  Size(1280, 700),
  Size(1440, 900),
  Size(1920, 1080),
  Size(2560, 1440),
];

void main() {
  group("«Пов'язані документи»", () {
    const rootId = 'doc-customer-invoice-3';
    const root = 'Рахунок на оплату покупцю РП-000003 від 10.03.2026';
    const sale = 'Реалізація товарів і послуг РН-000012 від 15.03.2026';
    const pay = 'Надходження на банківський рахунок НБ-000004 від 20.03.2026';
    // The «на підставі» chain as `links.get` returns it: the invoice, the
    // form's sale under it, the payment marked for deletion.
    final related = <String, Object?>{
      'roots': [
        {
          'id': rootId,
          'type': 'trade.customer_invoice',
          'typeLabel': 'Рахунок на оплату покупцю',
          'number': 'РП-000003',
          'date': '2026-03-10',
          'status': 'DRAFT',
          'deletionMark': false,
          'total': '1440.00',
          'counterparty': alphaId,
          r'counterparty$': 'ТОВ «Альфа»',
          'current': false,
          'children': [
            {
              'id': invoiceId,
              'type': 'trade.sales_invoice',
              'typeLabel': 'Реалізація товарів і послуг',
              'number': 'РН-000012',
              'date': '2026-03-15',
              'status': 'POSTED',
              'deletionMark': false,
              'total': '1440.00',
              'counterparty': alphaId,
              r'counterparty$': 'ТОВ «Альфа»',
              'current': true,
              'children': <JsonMap>[],
            },
            {
              'id': paymentId,
              'type': 'cash.bank_receipt',
              'typeLabel': 'Надходження на банківський рахунок',
              'number': 'НБ-000004',
              'date': '2026-03-20',
              'status': 'DRAFT',
              'deletionMark': true,
              'total': '1440.00',
              'counterparty': alphaId,
              r'counterparty$': 'ТОВ «Альфа»',
              'current': false,
              'children': <JsonMap>[],
            },
          ],
        },
      ],
    };
    // The form's document alone.
    final alone = <String, Object?>{
      'roots': [
        {
          'id': invoiceId,
          'type': 'trade.sales_invoice',
          'number': 'РН-000012',
          'date': '2026-03-15',
          'status': 'POSTED',
          'current': true,
          'children': <JsonMap>[],
        },
      ],
    };

    testWidgets("the tab is «Пов'язані документи», its hint the term of BAS; "
        'a row says the document, whom it concerns, the total and the '
        'state; the marked one is struck through with its mark', (
      tester,
    ) async {
      final app = await pumpApp(
        tester,
        panelRpc()..onValue('links.get', related),
        location: '/documents/$invoiceId',
      );
      final panels = app.documentForm.panels;
      expect(panels.tabs.labels, contains("Пов'язані документи"));
      expect(panels.tabs.labels, isNot(contains('Структура')));
      expect(
        panels.tabs.tooltips[panels.tabs.labels.indexOf("Пов'язані документи")],
        'Структура підпорядкованості',
      );

      await panels.showRelated();
      final tree = panels.related.tree;
      expect(tree.rows, [root, sale, pay]);
      expect(tree.depths, [0, 1, 1]);
      expect(tree.table.columns, ['Документ', 'Контрагент', 'Сума', 'Стан']);
      expect(tree.cell(root, 'Контрагент'), 'ТОВ «Альфа»');
      expect(tree.cell(root, 'Сума'), Fmt.amount('1440.00'));
      expect(tree.cell(sale, 'Стан'), 'Проведено');
      // The form's document is in bold, with the cursor on it.
      expect(tree.isBold(sale), isTrue);
      expect(tree.isBold(root), isFalse);
      expect(tree.current, sale);
      // The deletion mark is stated and the row is struck through.
      expect(tree.cell(pay, 'Стан'), 'Позначено на вилучення');
      expect(tree.isStruck(pay), isTrue);
      expect(tree.isStruck(root), isFalse);
    });

    testWidgets('without a mouse: «⋮ → Структура підпорядкованості» puts the '
        'keyboard on the row of the form, ↑ and Enter open the invoice, '
        '«Назад» comes to the same tab and row', (tester) async {
      // The invoice is marked for deletion in its own form, and the tree read
      // after «Назад» says so.
      final marked = <String, Object?>{
        'roots': [
          {
            ...asJsonMap((related['roots']! as List<Object?>).first),
            'deletionMark': true,
          },
        ],
      };
      var reads = 0;
      final rpc = panelRpc()
        ..on('links.get', (_) => ++reads == 1 ? related : marked)
        ..on('doc.get', (p) => invoiceJson(id: p['id']! as String));
      final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
      final form = app.documentForm;
      await form.openPanel('related');
      final tree = form.panels.related.tree;
      expect(tree.hasFocus, isTrue);
      expect(tree.current, sale);

      await tree.press(LogicalKeyboardKey.arrowDown);
      expect(tree.current, pay);
      await tree.press(LogicalKeyboardKey.home);
      expect(tree.current, root);
      // ← closes the root, → opens it again: the tree of the standard
      await tree.press(LogicalKeyboardKey.arrowLeft);
      expect(tree.rows, [root]);
      await tree.press(LogicalKeyboardKey.arrowRight);
      expect(tree.rows, [root, sale, pay]);

      await tree.press(LogicalKeyboardKey.enter);
      expect(app.location, '/documents/$rootId');

      await app.documentForm.close();
      expect(app.location, '/documents/$invoiceId');
      final back = app.documentForm.panels.related.tree;
      expect(back.isVisible, isTrue);
      expect(back.current, root);
      expect(back.hasFocus, isTrue);
      expect(back.isStruck(root), isTrue);
      expect(back.cell(root, 'Стан'), 'Позначено на вилучення');
    });

    testWidgets("alone in the tree: «Пов'язаних документів немає» and "
        '«Створити на підставі…» with the kinds of «⋮»', (tester) async {
      final rpc = panelRpc()
        ..onValue('links.get', alone)
        ..onValue('doc.basedOnOption.list', [
          {
            'type': 'cash.bank_receipt',
            'label': 'Надходження на банківський рахунок',
            'available': true,
            'needsPost': false,
          },
        ])
        ..onValue('doc.new', {
          'type': 'cash.bank_receipt',
          'org': orgId,
          'date': '2026-03-20',
          'status': 'DRAFT',
          'header': {'counterparty': alphaId, r'counterparty$': 'ТОВ «Альфа»'},
          'tables': <String, Object?>{},
          'totals': <String, Object?>{},
        });
      final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
      final panels = app.documentForm.panels;
      await panels.showRelated();
      expect(
        panels.note('no-related').text,
        contains("Пов'язаних документів немає"),
      );
      expect(panels.related.tree.exists, isFalse);
      final button = panels.related.basedOnButton;
      expect(button.label, contains('Створити на підставі…'));
      final menu = await button.openMenu();
      await menu.choose(const Key('based-on-cash.bank_receipt'));
      expect(rpc.lastParams('doc.new'), {
        'type': 'cash.bank_receipt',
        'org': orgId,
        'basedOn': invoiceId,
        'workDate': '2026-03-20',
      });
      expect(
        app.location,
        '/documents/new/cash.bank_receipt?basedOn=$invoiceId',
      );
    });

    testWidgets('alone, without a mouse: «⋮ → Структура підпорядкованості» '
        'puts the keyboard on «Створити на підставі…», Enter opens its '
        'kinds, ↓ Enter enters one', (tester) async {
      final rpc = panelRpc()
        ..onValue('links.get', alone)
        ..onValue('doc.basedOnOption.list', [
          {
            'type': 'cash.bank_receipt',
            'label': 'Надходження на банківський рахунок',
            'available': true,
            'needsPost': false,
          },
        ])
        ..onValue('doc.new', {
          'type': 'cash.bank_receipt',
          'org': orgId,
          'date': '2026-03-20',
          'status': 'DRAFT',
          'header': {'counterparty': alphaId, r'counterparty$': 'ТОВ «Альфа»'},
          'tables': <String, Object?>{},
          'totals': <String, Object?>{},
        });
      final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
      final form = app.documentForm;
      await form.openPanel('related');
      final button = form.panels.related.basedOnButton;
      expect(button.hasFocus, isTrue);
      await button.press(LogicalKeyboardKey.enter);
      await button.press(LogicalKeyboardKey.arrowDown);
      await button.press(LogicalKeyboardKey.enter);
      expect(rpc.lastParams('doc.new')['basedOn'], invoiceId);
      expect(
        app.location,
        '/documents/new/cash.bank_receipt?basedOn=$invoiceId',
      );
    });

    testWidgets('alone, then «Дт/Кт» and back: the one focus node of the '
        'panel gives every tab its own keys', (tester) async {
      final rpc = panelRpc()
        ..onValue('links.get', alone)
        ..onValue('doc.basedOnOption.list', [
          {
            'type': 'cash.bank_receipt',
            'label': 'Надходження на банківський рахунок',
            'available': true,
            'needsPost': false,
          },
        ]);
      final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
      final form = app.documentForm;
      await form.openPanel('related');
      expect(form.panels.related.basedOnButton.hasFocus, isTrue);

      // The empty tab put its own handler on the panel's node; the table of the
      // entries takes the node back with its keys.
      await form.openPanel('movements');
      final gl = form.panels.glTable;
      expect(gl.hasFocus, isTrue);
      expect(gl.selectedPosition, 0);
      await gl.press(LogicalKeyboardKey.arrowDown);
      expect(gl.selectedPosition, 1);

      await form.openPanel('related');
      final button = form.panels.related.basedOnButton;
      expect(button.hasFocus, isTrue);
      await button.press(LogicalKeyboardKey.enter);
      await button.press(LogicalKeyboardKey.arrowDown);
      await button.press(LogicalKeyboardKey.enter);
      expect(rpc.lastParams('doc.new')['basedOn'], invoiceId);
    });

    testWidgets('alone and without kinds «на підставі»: the text only', (
      tester,
    ) async {
      final rpc = panelRpc()
        ..onValue('links.get', alone)
        ..onValue('doc.basedOnOption.list', <JsonMap>[]);
      final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
      final panels = app.documentForm.panels;
      await panels.showRelated();
      expect(panels.note('no-related'), isShown);
      expect(panels.related.basedOnButton.exists, isFalse);
    });
  });

  // Links of every kind from the fields of the documents, as the server's
  // contract defines its response. The numbers are the server's; the client
  // counts nothing.
  group("«Пов'язані документи»: kinds, groups, repeats", () {
    JsonMap doc(
      String id,
      String typeLabel,
      String number,
      String date, {
      String status = 'POSTED',
      String total = '100.00',
      Map<String, Object?>? link,
      List<JsonMap> children = const [],
      Map<String, Object?> extra = const {},
    }) => {
      'id': id,
      'type': 'any.type',
      'typeLabel': typeLabel,
      'number': number,
      'date': date,
      'status': status,
      'deletionMark': false,
      'total': total,
      'counterparty': alphaId,
      r'counterparty$': 'ТОВ «Альфа»',
      'current': id == invoiceId,
      'link': ?link,
      'children': children,
      ...extra,
    };
    Map<String, Object?> link(
      String kind, {
      String? field,
      String? label,
      List<String> also = const [],
    }) => {'kind': kind, 'field': field, 'fieldLabel': label, 'also': also};

    const rp = 'Рахунок на оплату покупцю РП-000003 від 10.03.2026';
    const payments = 'Оплати (2)';
    const nb4 = 'Надходження на банківський рахунок НБ-000004 від 12.03.2026';
    const pk7 = 'Прибутковий касовий ордер ПК-000007 від 14.03.2026';
    const basedOn = 'Введено на підставі (1)';
    const sale = 'Реалізація товарів і послуг РН-000012 від 15.03.2026';
    const taxDocs = 'Податкові документи (1)';
    const pn = 'Податкова накладна ПН-000005 від 15.03.2026';
    const rk = 'Розрахунок коригування РК-000001 від 20.03.2026';
    const bySettlement = 'За розрахунками (1)';
    const nb10 = 'Надходження на банківський рахунок НБ-000010 від 25.03.2026';

    // The invoice was paid twice, 500,00 «на підставі» with its field «Рахунок
    // на оплату» and 400,00 by the field alone: «оплачено 900,00 з 1 200,00»
    // (InvoicePayments). Under it is the form's sale, whose ПН is corrected by
    // an РК, and a bank receipt with no link closed 1 440,00 of the sale by the
    // order of settlement.
    final forest = <String, Object?>{
      'roots': [
        doc(
          'rp-3',
          'Рахунок на оплату покупцю',
          'РП-000003',
          '2026-03-10',
          total: '1200.00',
          extra: {
            'payment': {'paid': '900.00', 'total': '1200.00'},
          },
          children: [
            doc(
              'nb-4',
              'Надходження на банківський рахунок',
              'НБ-000004',
              '2026-03-12',
              total: '500.00',
              link: link(
                'PAYS',
                field: 'invoice',
                label: 'Рахунок на оплату',
                also: ['BASED_ON'],
              ),
            ),
            doc(
              'pk-7',
              'Прибутковий касовий ордер',
              'ПК-000007',
              '2026-03-14',
              total: '400.00',
              link: link('PAYS', field: 'invoice', label: 'Рахунок на оплату'),
            ),
            doc(
              invoiceId,
              'Реалізація товарів і послуг',
              'РН-000012',
              '2026-03-15',
              total: '1440.00',
              link: link('BASED_ON'),
              children: [
                doc(
                  'pn-5',
                  'Податкова накладна',
                  'ПН-000005',
                  '2026-03-15',
                  total: '1440.00',
                  link: link(
                    'TAX_DOCUMENT',
                    field: 'firstEvent',
                    label: 'Документ першої події',
                    also: ['BASED_ON'],
                  ),
                  children: [
                    doc(
                      'rk-1',
                      'Розрахунок коригування',
                      'РК-000001',
                      '2026-03-20',
                      total: '-240.00',
                      link: link('CORRECTS', field: 'taxInvoice'),
                    ),
                  ],
                ),
                doc(
                  'nb-10',
                  'Надходження на банківський рахунок',
                  'НБ-000010',
                  '2026-03-25',
                  total: '2000.00',
                  extra: {
                    'settlement': {'amount': '1440.00'},
                  },
                ),
              ],
            ),
          ],
        ),
      ],
    };

    testWidgets('the links of every kind: a group a kind under a document '
        'with two kinds or more, the kind and the field in the row, «оплачено '
        'X з Y», «за розрахунками» with its mark', (tester) async {
      final app = await pumpApp(
        tester,
        panelRpc()..onValue('links.get', forest),
        location: '/documents/$invoiceId',
      );
      final panels = app.documentForm.panels;
      await panels.showRelated();
      final tree = panels.related.tree;
      expect(tree.rows, [
        rp,
        payments,
        nb4,
        pk7,
        basedOn,
        sale,
        taxDocs,
        pn,
        rk,
        bySettlement,
        nb10,
      ]);
      expect(tree.depths, [0, 1, 2, 2, 1, 2, 3, 4, 5, 3, 4]);
      expect(tree.table.columns, [
        'Документ',
        "Зв'язок",
        'Контрагент',
        'Сума',
        'Стан',
      ]);
      // The form's document has the cursor and is in bold.
      expect(tree.current, sale);
      expect(tree.isBold(sale), isTrue);
      expect(tree.isBold(payments), isTrue);

      expect(tree.cell(rp, "Зв'язок"), '');
      expect(
        tree.cell(rp, 'Сума'),
        'оплачено ${Fmt.amount('900.00')} з ${Fmt.amount('1200.00')}',
      );
      expect(tree.cell(nb4, "Зв'язок"), 'оплачує');
      expect(tree.cell(pk7, "Зв'язок"), 'оплачує');
      expect(tree.cell(pk7, 'Сума'), Fmt.amount('400.00'));
      expect(tree.cell(sale, "Зв'язок"), 'на підставі');
      expect(tree.cell(pn, "Зв'язок"), 'податковий документ до');
      expect(tree.cell(rk, "Зв'язок"), 'коригує');
      expect(tree.cell(rk, 'Сума'), Fmt.amount('-240.00'));
      // A group row shows only its kind and count.
      expect(tree.cell(payments, 'Сума'), '');
      expect(tree.cell(payments, 'Стан'), '');
      // The tooltip shows the field and the other kinds of the pair.
      expect(
        app.screen,
        showsTooltip('Поле «Рахунок на оплату»\nТакож: на підставі'),
      );
      // The row shows the amount it closed and a mark that it is counted. The
      // table builds only the rows it shows, so the row is brought into view
      // first.
      await tree.focus();
      await tree.press(LogicalKeyboardKey.end);
      expect(tree.current, nb10);
      expect(tree.cell(nb10, "Зв'язок"), 'за розрахунками');
      expect(tree.cell(nb10, 'Сума'), 'закрито ${Fmt.amount('1440.00')}');
      expect(app.screen, showsTooltip(RelatedView.bySettlementHint));
      expect(
        app.screen,
        showsTooltip('Сума документа: ${Fmt.amount('2000.00')}'),
      );
    });

    testWidgets('without a mouse: Enter on a group closes and opens it, a '
        'digit goes to the document of that number, Enter opens it', (
      tester,
    ) async {
      final rpc = panelRpc()
        ..onValue('links.get', forest)
        ..on('doc.get', (p) => invoiceJson(id: p['id']! as String));
      final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
      final form = app.documentForm;
      await form.openPanel('related');
      final tree = form.panels.related.tree;
      expect(tree.hasFocus, isTrue);
      expect(tree.current, sale);

      await tree.press(LogicalKeyboardKey.home);
      await tree.press(LogicalKeyboardKey.arrowDown);
      expect(tree.current, payments);
      await tree.press(LogicalKeyboardKey.enter);
      expect(tree.rows, [
        rp,
        payments,
        basedOn,
        sale,
        taxDocs,
        pn,
        rk,
        bySettlement,
        nb10,
      ]);
      expect(app.location, '/documents/$invoiceId');
      await tree.press(LogicalKeyboardKey.enter);
      expect(tree.shows(nb4), isTrue);

      // «7» finds ПК-000007; «7» again after a pause is a new search, while the
      // same query typed at once is one search: «000007».
      await tree.typeKeys('000007');
      expect(tree.current, pk7);
      await tree.press(LogicalKeyboardKey.enter);
      expect(app.location, '/documents/pk-7');
      await app.documentForm.close();
      final back = app.documentForm.panels.related.tree;
      expect(back.current, pk7);
      expect(back.hasFocus, isTrue);
    });

    testWidgets('Ins on a row: «Створити на підставі…» of its document — '
        'the kinds of the server for another document, its new document '
        'opens; on the row of the form — the kinds of «⋮»', (tester) async {
      final rpc = panelRpc()
        ..onValue('links.get', forest)
        ..on(
          'doc.basedOnOption.list',
          (p) => p['id'] == 'rp-3'
              ? [
                  {
                    'type': 'cash.bank_receipt',
                    'label': 'Надходження на банківський рахунок',
                    'available': true,
                    'needsPost': false,
                  },
                  {
                    'type': 'trade.sales_invoice',
                    'label': 'Реалізація товарів і послуг',
                    'available': false,
                    'reason': 'Рахунок уже відвантажено',
                  },
                ]
              : [
                  {
                    'type': 'vat.tax_invoice',
                    'label': 'Податкова накладна',
                    'available': true,
                    'needsPost': false,
                  },
                ],
        )
        ..onValue('doc.new', {
          'type': 'cash.bank_receipt',
          'org': orgId,
          'date': '2026-03-20',
          'status': 'DRAFT',
          'header': {'counterparty': alphaId, r'counterparty$': 'ТОВ «Альфа»'},
          'tables': <String, Object?>{},
          'totals': <String, Object?>{},
        });
      final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
      final form = app.documentForm;
      await form.openPanel('related');
      final panels = form.panels;

      // On the row of the form itself, the menu offers the kinds of «⋮» (the
      // flow of the form).
      expect(panels.related.tree.current, sale);
      final own = await panels.related.insert();
      expect(own.labels, ['Податкова накладна']);
      expect(
        rpc.paramsOf('doc.basedOnOption.list'),
        isNot(contains(equals({'id': 'rp-3'}))),
      );
      await panels.related.tree.press(LogicalKeyboardKey.escape);
      expect(app.location, '/documents/$invoiceId');

      // On the invoice above it, the menu offers the kinds that the server
      // gives for that invoice.
      await panels.related.tree.press(LogicalKeyboardKey.home);
      expect(panels.related.tree.current, rp);
      final menu = await panels.related.insert();
      expect(rpc.lastParams('doc.basedOnOption.list'), {'id': 'rp-3'});
      expect(menu.labels, [
        'Надходження на банківський рахунок',
        startsWith('Реалізація товарів і послуг'),
      ]);
      await menu.choose(const Key('based-on-cash.bank_receipt'));
      expect(app.location, '/documents/new/cash.bank_receipt?basedOn=rp-3');
      expect(rpc.lastParams('doc.new')['basedOn'], 'rp-3');
    });

    testWidgets('a document under two documents: under each, the second '
        'show muted with «↑ показано вище» and no children; Enter on it '
        'goes to the first show', (tester) async {
      // A consolidated ПН of two sales (CONSOLIDATES): the trees of both.
      const sale11 = 'Реалізація товарів і послуг РН-000011 від 14.03.2026';
      const pn20 = 'Податкова накладна ПН-000020 від 31.03.2026';
      JsonMap pn({bool repeat = false}) => doc(
        'pn-20',
        'Податкова накладна',
        'ПН-000020',
        '2026-03-31',
        link: link('CONSOLIDATES', field: 'sourceDocuments'),
        extra: {if (repeat) 'repeatOf': 'pn-20'},
        children: [
          if (!repeat)
            doc(
              'rk-2',
              'Розрахунок коригування',
              'РК-000002',
              '2026-04-02',
              link: link('CORRECTS'),
            ),
        ],
      );
      final twice = <String, Object?>{
        'roots': [
          doc(
            'rn-11',
            'Реалізація товарів і послуг',
            'РН-000011',
            '2026-03-14',
            children: [pn()],
          ),
          doc(
            invoiceId,
            'Реалізація товарів і послуг',
            'РН-000012',
            '2026-03-15',
            children: [pn(repeat: true)],
          ),
        ],
      };
      final app = await pumpApp(
        tester,
        panelRpc()..onValue('links.get', twice),
        location: '/documents/$invoiceId',
      );
      final form = app.documentForm;
      await form.openPanel('related');
      final tree = form.panels.related.tree;
      expect(tree.rows, [
        sale11,
        pn20,
        'Розрахунок коригування РК-000002 від 02.04.2026',
        sale,
        pn20,
      ]);
      expect(tree.current, sale);
      await tree.press(LogicalKeyboardKey.arrowDown);
      expect(tree.cursor, 4);
      expect(tree.table.textAt(4, 'Стан'), '↑ показано вище');
      expect(tree.table.textAt(4, "Зв'язок"), 'зведена з');
      await tree.press(LogicalKeyboardKey.enter);
      expect(tree.cursor, 1);
      expect(app.location, '/documents/$invoiceId');
    });

    testWidgets('«ще N…»: a group the server cut; Enter brings the next '
        'documents after the shown ones, the cursor on the first of them', (
      tester,
    ) async {
      JsonMap pay(int n) => doc(
        'nb-$n',
        'Надходження на банківський рахунок',
        'НБ-00000$n',
        '2026-03-2$n',
        link: link('PAYS', field: 'invoice', label: 'Рахунок на оплату'),
      );
      final cut = <String, Object?>{
        'roots': [
          doc(
            invoiceId,
            'Реалізація товарів і послуг',
            'РН-000012',
            '2026-03-15',
            extra: {
              'more': [
                {'kind': 'PAYS', 'count': 3},
              ],
            },
            children: [pay(1), pay(2)],
          ),
        ],
      };
      final rpc = panelRpc()
        ..onValue('links.get', cut)
        ..onValue('links.group.list', {
          'children': [pay(3), pay(4)],
          'more': 1,
        });
      final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
      final form = app.documentForm;
      await form.openPanel('related');
      final tree = form.panels.related.tree;
      String line(int n) =>
          'Надходження на банківський рахунок НБ-00000$n від 2$n.03.2026';
      expect(tree.rows, [sale, line(1), line(2), 'ще 3…']);
      await tree.press(LogicalKeyboardKey.end);
      await tree.press(LogicalKeyboardKey.enter);
      expect(rpc.lastParams('links.group.list'), {
        'id': invoiceId,
        'node': invoiceId,
        'kind': 'PAYS',
        'offset': 2,
      });
      expect(tree.rows, [sale, line(1), line(2), line(3), line(4), 'ще 1…']);
      expect(tree.current, line(3));
      expect(tree.hasFocus, isTrue);
    });

    // A type that is never posted: the sales invoice of the fixtures with
    // `postable: false`.
    FakeRpc unposted() {
      final rpc = panelRpc(status: 'DRAFT')..onValue('links.get', forest);
      final types = rpc.handlerOf('meta.documentTypes')!;
      return rpc..on('meta.documentTypes', (p) async {
        final all = await types(p);
        return [
          for (final t in all! as List<Object?>)
            if ((t! as Map)['code'] == 'trade.sales_invoice')
              {...(t as Map<String, Object?>), 'postable': false}
            else
              t,
        ];
      });
    }

    for (final window in _windows) {
      testWidgets('${window.width.toInt()}×${window.height.toInt()}, a type '
          'that is never posted: the panel of its own divider shows at least '
          'five rows of the tree (a draft of a posted type keeps the low one '
          'of PW-08)', (tester) async {
        final app = await pumpApp(
          tester,
          unposted(),
          location: '/documents/$invoiceId',
          window: window,
        );
        final form = app.documentForm;
        expect(form.split.id, docFormUnpostedSplitId);
        await form.openPanel('related');
        final tree = form.panels.related.tree;
        expect(tree.hasFocus, isTrue);
        expect(
          tree.rowsInView,
          greaterThanOrEqualTo(5),
          reason: 'рядків дерева: ${tree.rowsInView}',
        );
      });
    }

    testWidgets('the window resized live, 1280×700 → 2560×1440 → 1440×900: '
        'the tree takes the room at once, nothing of the amounts, links and '
        'states is cut, the keyboard stays in the tree', (tester) async {
      final app = await pumpApp(
        tester,
        unposted(),
        location: '/documents/$invoiceId',
        window: const Size(1280, 700),
      );
      final form = app.documentForm;
      await form.openPanel('related');
      final tree = form.panels.related.tree;
      final small = tree.rowsInView;
      List<String> cut() => [
        for (final c in tree.clippedTexts())
          if (const ['/total', '/link', '/status'].any(c.place.endsWith))
            '${c.place}: ${c.text}',
      ];
      tester.view.physicalSize = const Size(2560, 1440);
      await tree.settle();
      expect(tree.rowsInView, greaterThan(small));
      expect(cut(), isEmpty);
      expect(tree.hasFocus, isTrue);
      tester.view.physicalSize = const Size(1440, 900);
      await tree.settle();
      expect(tree.rowsInView, greaterThanOrEqualTo(5));
      expect(cut(), isEmpty);
      expect(tree.hasFocus, isTrue);
    });

    for (final window in _windows) {
      testWidgets('${window.width.toInt()}×${window.height.toInt()}: no '
          'amount, link or state of the tree is cut', (tester) async {
        // The widest amounts: «оплачено 1 200 000,00 з 1 200 000,00».
        final wide = jsonDecode(
          jsonEncode(forest)
              .replaceAll('"900.00"', '"1200000.00"')
              .replaceAll('"1200.00"', '"1200000.00"')
              .replaceAll('"1440.00"', '"1440000.00"'),
        ) as Map<String, Object?>;
        final app = await pumpApp(
          tester,
          panelRpc()..onValue('links.get', wide),
          location: '/documents/$invoiceId',
          window: window,
        );
        final panels = app.documentForm.panels;
        await panels.showRelated();
        final tree = panels.related.tree;
        expect(
          tree.cell(rp, 'Сума'),
          'оплачено ${Fmt.amount('1200000.00')} з '
          '${Fmt.amount('1200000.00')}',
        );
        // The document and the party may end with «…» (the tooltip shows them
        // in full), as in every table; the amount, the link and the state may
        // not («без обрізаних сум»).
        final cut = [
          for (final c in tree.clippedTexts())
            if (const ['/total', '/link', '/status'].any(c.place.endsWith))
              '${c.place}: ${c.text}',
        ];
        expect(cut, isEmpty);
      });
    }
  });
}
