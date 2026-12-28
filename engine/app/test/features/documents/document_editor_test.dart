import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/api/ledger_api.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/models/models.dart';
import 'package:oblik/core/rpc/rpc_client.dart';
import 'package:oblik/core/rpc/rpc_exception.dart';
import 'package:oblik/features/documents/document_editor.dart';

import '../../support/fake_rpc.dart';
import '../../support/fixtures.dart';

void main() {
  late FakeRpc rpc;
  late DocumentEditor editor;

  setUp(() {
    rpc = standardRpc()..onValue('doc.get', invoiceJson());
    editor = DocumentEditor(api: LedgerApi(rpc), meta: salesInvoiceType);
  });

  tearDown(() => editor.dispose());

  test('loads an existing document clean', () async {
    await editor.loadExisting(invoiceId);
    expect(editor.doc!.number, 'РН-000012');
    expect(editor.dirty, isFalse);
    expect(rpc.lastParams('doc.get'), {'id': invoiceId});
  });

  test(
    'a draft entered «на підставі» passes basedOn and starts unchanged',
    () async {
      rpc.onValue('doc.new', invoiceJson(id: null));
      await editor.loadNew(org: orgId, basedOn: paymentId);
      expect(rpc.lastParams('doc.new'), {
        'type': 'trade.sales_invoice',
        'org': orgId,
        'basedOn': paymentId,
      });
      expect(editor.doc!.isNew, isTrue);
      expect(editor.dirty, isFalse);
    },
  );

  group('the button of a service', () {
    const refresh = ExtActionMeta(
      service: 'crm',
      serviceName: 'CRM',
      code: 'refresh',
      label: 'Оновити з CRM',
    );
    late Completer<Object?> answer;
    late Future<ServiceOutcome?> running;

    /// The button is pressed; the service has not answered yet.
    Future<void> press() async {
      answer = Completer<Object?>();
      rpc
        ..on('doc.recalculate', (p) => recalcInvoice(asJsonMap(p['doc'])))
        ..on('webhook.action.run', (_) => answer.future);
      await editor.loadExisting(invoiceId);
      running = editor.runServiceAction(refresh);
      await pumpEventQueue();
    }

    test('takes everything it answers when nothing was typed', () async {
      await press();
      answer.complete({
        'patch': {
          'header': {'warehouse': null},
          'tables': {'goods': <Object?>[]},
        },
      });
      expect((await running)!.kept, isEmpty);
      expect(editor.doc!.header['warehouse'], isNull);
      expect(editor.doc!.rows('goods'), isEmpty);
    });

    test('keeps the header field typed meanwhile', () async {
      await press();
      editor.setHeader('vatMode', 'INCLUDED', commit: true);
      answer.complete({
        'patch': {
          'header': {'vatMode': 'ON_TOP', 'warehouse': null},
        },
      });
      expect((await running)!.kept, ['ПДВ']);
      expect(editor.doc!.header['vatMode'], 'INCLUDED');
      expect(editor.doc!.header['warehouse'], isNull);
    });

    test('the totals follow an edit made meanwhile, also when the service '
        'gives no values or does not answer', () async {
      // 2 × 600 = 1 200, VAT 240 → 1 440; 3 × 600 = 1 800, VAT 360 → 2 160.
      for (final end in [
        () => answer.complete({'message': 'Нових даних немає'}),
        () => answer.completeError(
          const RpcException(code: 1006, message: 'Сервіс не відповів'),
        ),
      ]) {
        await press();
        editor.setCell('goods', 0, 'qty', '3.000');
        await pumpEventQueue();
        expect(editor.doc!.totals['total'], '1440.00');
        end();
        await running;
        expect(editor.doc!.totals['total'], '2160.00');
      }
      expect(editor.actionError.toString(), contains('Сервіс не відповів'));
    });
  });

  group('what is typed while the server answers stays', () {
    const fill = 'trade.salesInvoice.fill';
    late Completer<Object?> answer;

    setUp(() {
      answer = Completer<Object?>();
      rpc
        ..on('doc.recalculate', (p) => recalcInvoice(asJsonMap(p['doc'])))
        ..on(fill, (_) => answer.future)
        ..on('doc.save', (_) => answer.future);
    });

    /// The document the command filled: 7 pieces, the VAT mode of its own.
    JsonMap filled() {
      final doc = invoiceJson(qty: '7.000');
      return {
        ...doc,
        'header': {...asJsonMap(doc['header']), 'vatMode': 'ON_TOP'},
        'comment': 'Заповнено',
      };
    }

    test('a command: the field typed meanwhile, and the filled rows', () async {
      await editor.loadExisting(invoiceId);
      final running = editor.runCommand(fill);
      await pumpEventQueue();
      editor.setHeader('vatMode', 'INCLUDED', commit: true);
      answer.complete(filled());
      await running;
      expect(editor.doc!.header['vatMode'], 'INCLUDED');
      expect(editor.doc!.rows('goods').single['qty'], '7.000');
      expect(editor.doc!.comment, 'Заповнено');
      // The server recalculates what is on the form now.
      final sent = asJsonMap(rpc.lastParams('doc.recalculate')['doc']);
      expect(asJsonMap(sent['header'])['vatMode'], 'INCLUDED');
      expect(asJsonList(asJsonMap(sent['tables'])['goods']), hasLength(1));
    });

    test('a command: the rows, the date and the comment typed meanwhile, with '
        'the totals of these rows', () async {
      await editor.loadExisting(invoiceId);
      final running = editor.runCommand(fill);
      await pumpEventQueue();
      editor
        ..setCell('goods', 0, 'qty', '3.000')
        ..setDate('2026-03-16', commit: false)
        ..setComment('Мій коментар');
      answer.complete(filled());
      await running;
      expect(editor.doc!.rows('goods').single['qty'], '3.000');
      expect(editor.doc!.date, '2026-03-16');
      expect(editor.doc!.comment, 'Мій коментар');
      // 3 × 600 = 1 800, VAT 360 → 2 160.
      expect(editor.doc!.totals['total'], '2160.00');
    });

    test('a command that gives values: the field typed meanwhile', () async {
      await editor.loadExisting(invoiceId);
      final running = editor.runCommand(fill);
      await pumpEventQueue();
      editor.setHeader('vatMode', 'INCLUDED', commit: true);
      answer.complete({'vatMode': 'ON_TOP'});
      await running;
      expect(editor.doc!.header['vatMode'], 'INCLUDED');
    });

    test(
      'a command of a new draft (onNew): the draft is changed then',
      () async {
        rpc.onValue('doc.new', {
          ...invoiceJson(id: null),
          'availableActions': [
            {'id': fill, 'enabled': true, 'reason': null},
          ],
        });
        final e = DocumentEditor(
          api: LedgerApi(rpc),
          meta: DocumentTypeMeta.fromJson({
            ...salesInvoiceMeta,
            'commands': [
              {'method': fill, 'label': 'Заповнити', 'onNew': true},
            ],
          }),
        );
        addTearDown(e.dispose);
        final running = e.loadNew(org: orgId);
        await pumpEventQueue();
        e.setHeader('vatMode', 'INCLUDED', commit: true);
        answer.complete(invoiceJson(id: null, qty: '5.000'));
        await running;
        expect(e.doc!.header['vatMode'], 'INCLUDED');
        expect(e.doc!.rows('goods').single['qty'], '5.000');
        expect(e.dirty, isTrue);
      },
    );

    test('a save: the document is saved, what was typed meanwhile is a change '
        'of it', () async {
      await editor.loadExisting(invoiceId);
      editor.setHeader('vatMode', 'INCLUDED', commit: false);
      final running = editor.save();
      await pumpEventQueue();
      final sent = asJsonMap(rpc.lastParams('doc.save')['doc']);
      editor.setCell('goods', 0, 'qty', '3.000');
      answer.complete({...sent, 'version': 4});
      expect((await running)!.version, 4);
      expect(editor.doc!.version, 4);
      expect(editor.doc!.rows('goods').single['qty'], '3.000');
      expect(editor.doc!.totals['total'], '2160.00');
      expect(editor.dirty, isTrue);
    });

    test('a save with nothing typed leaves the form without changes', () async {
      await editor.loadExisting(invoiceId);
      editor.setHeader('vatMode', 'INCLUDED', commit: false);
      final running = editor.save();
      await pumpEventQueue();
      answer.complete({
        ...asJsonMap(rpc.lastParams('doc.save')['doc']),
        'version': 4,
      });
      await running;
      expect(editor.dirty, isFalse);
    });

    test(
      'a refused save: the totals follow what was typed meanwhile',
      () async {
        await editor.loadExisting(invoiceId);
        editor.setHeader('vatMode', 'INCLUDED', commit: false);
        final running = editor.save();
        await pumpEventQueue();
        editor.setCell('goods', 0, 'qty', '3.000');
        answer.completeError(
          const RpcException(code: 1006, message: 'Період закрито'),
        );
        expect(await running, isNull);
        expect(editor.doc!.rows('goods').single['qty'], '3.000');
        expect(editor.doc!.totals['total'], '2160.00');
        expect(editor.actionError.toString(), contains('Період закрито'));
      },
    );
  });

  group('a command run on a new draft (onNew)', () {
    const fill = 'vat.complaint.fill';
    DocumentEditor withFill() => DocumentEditor(
      api: LedgerApi(rpc),
      meta: DocumentTypeMeta.fromJson({
        ...salesInvoiceMeta,
        'commands': [
          {'method': fill, 'label': 'Заповнити', 'onNew': true},
        ],
      }),
    );
    JsonMap draft({required bool enabled}) => {
      ...invoiceJson(id: null),
      'availableActions': [
        {'id': fill, 'enabled': enabled, 'reason': enabled ? null : 'Ні'},
      ],
    };

    test(
      'fills the draft by its own request and leaves it unchanged',
      () async {
        final filled = invoiceJson(id: null, qty: '5.000');
        rpc
          ..onValue('doc.new', draft(enabled: true))
          ..onValue(fill, filled);
        final e = withFill();
        addTearDown(e.dispose);
        await e.loadNew(org: orgId);
        expect(rpc.lastParams(fill)['doc'], isNotNull);
        expect(e.doc!.rows('goods').single['qty'], '5.000');
        expect(e.dirty, isFalse);
        expect(e.busy, isFalse);
      },
    );

    test('an unavailable command does not run', () async {
      rpc.onValue('doc.new', draft(enabled: false));
      final e = withFill();
      addTearDown(e.dispose);
      await e.loadNew(org: orgId);
      expect(rpc.count(fill), 0);
      expect(e.doc!.rows('goods').single['qty'], '2.000');
    });
  });

  group('a command run on a change of a field (onChange)', () {
    const fill = 'closing.capitalWithdrawal.fill';
    DocumentEditor withFill() => DocumentEditor(
      api: LedgerApi(rpc),
      meta: DocumentTypeMeta.fromJson({
        ...salesInvoiceMeta,
        'commands': [
          {
            'method': fill,
            'label': 'Заповнити',
            'onChange': ['counterparty'],
          },
        ],
      }),
    );
    JsonMap recalculated(Object? doc, {required bool enabled}) => {
      ...recalcInvoice(asJsonMap(doc)),
      'availableActions': [
        {'id': fill, 'enabled': enabled, 'reason': enabled ? null : 'Ні'},
      ],
    };

    test('runs after the recalculation of an accepted change of the field, '
        'before the recalculation counts as done', () async {
      rpc
        ..on('doc.recalculate', (p) => recalculated(p['doc'], enabled: true))
        ..on(fill, (p) => invoiceJson(qty: '7.000'));
      final e = withFill();
      addTearDown(e.dispose);
      await e.loadExisting(invoiceId);
      e.setHeader('counterparty', paymentId, commit: false);
      await pumpEventQueue();
      expect(rpc.count(fill), 0);
      e.setHeader('counterparty', paymentId, commit: true);
      await pumpEventQueue();
      expect(rpc.count('doc.recalculate'), 1);
      expect(rpc.count(fill), 1);
      expect(e.doc!.rows('goods').single['qty'], '7.000');
      expect(e.dirty, isTrue);
    });

    test(
      'a change of another field or an unavailable command runs nothing',
      () async {
        rpc.on('doc.recalculate', (p) => recalculated(p['doc'], enabled: true));
        final e = withFill();
        addTearDown(e.dispose);
        await e.loadExisting(invoiceId);
        e.setHeader('vatMode', 'INCLUDED', commit: true);
        await pumpEventQueue();
        expect(rpc.count('doc.recalculate'), 1);
        expect(rpc.count(fill), 0);
        rpc.on(
          'doc.recalculate',
          (p) => recalculated(p['doc'], enabled: false),
        );
        e.setHeader('counterparty', paymentId, commit: true);
        await pumpEventQueue();
        expect(rpc.count('doc.recalculate'), 2);
        expect(rpc.count(fill), 0);
      },
    );
  });

  test('new document passes the draft date', () async {
    rpc.onValue('doc.new', invoiceJson(id: null));
    await editor.loadNew(org: orgId, date: '2026-02-28');
    expect(rpc.lastParams('doc.new'), {
      'type': 'trade.sales_invoice',
      'org': orgId,
      'date': '2026-02-28',
    });
  });

  test(
    'committed cell edit triggers recalc; 3 × 600 = 1800 + 20 % VAT',
    () async {
      await editor.loadExisting(invoiceId);
      editor.setCell('goods', 0, 'qty', '3.000');
      expect(editor.dirty, isTrue);
      await pumpEventQueue();
      final sent = Document.fromJson(
        asJsonMap(rpc.lastParams('doc.recalculate')['doc']),
      );
      expect(sent.rows('goods').single['qty'], '3.000');
      expect(editor.doc!.totals, {
        'amount': '1800.00',
        'vat': '360.00',
        'total': '2160.00',
      });
      expect(editor.doc!.rows('goods').single['amount'], '1800.00');
    },
  );

  test('uncommitted keystrokes do not call the server', () async {
    await editor.loadExisting(invoiceId);
    editor.setHeader('vatMode', 'INCLUDED', commit: false);
    editor.setComment('Терміново');
    await pumpEventQueue();
    expect(rpc.count('doc.recalculate'), 0);
    expect(editor.doc!.comment, 'Терміново');
  });

  test('stale recalc responses are discarded', () async {
    await editor.loadExisting(invoiceId);
    final gates = <Completer<void>>[];
    rpc.on('doc.recalculate', (p) async {
      final gate = Completer<void>();
      gates.add(gate);
      await gate.future;
      return recalcInvoice(asJsonMap(p['doc']));
    });
    editor.setCell('goods', 0, 'qty', '3.000');
    await pumpEventQueue();
    editor.setCell('goods', 0, 'qty', '5.000');
    await pumpEventQueue();
    expect(gates, hasLength(2));
    expect(editor.recalculating, isTrue);
    // The newer request finishes first, then the older one.
    gates[1].complete();
    await pumpEventQueue();
    gates[0].complete();
    await pumpEventQueue();
    // 5 × 600 = 3000.00, VAT 600.00: the stale result for 3 units must not win.
    expect(editor.doc!.totals['total'], '3600.00');
    expect(editor.doc!.rows('goods').single['qty'], '5.000');
    expect(editor.recalculating, isFalse);
  });

  test('save keeps posted documents posted; post always posts', () async {
    rpc.onValue('doc.get', invoiceJson(status: 'POSTED'));
    rpc.on('doc.save', (p) {
      final doc = asJsonMap(p['doc']);
      return {
        ...doc,
        'status': p['post'] == true ? 'POSTED' : 'DRAFT',
        'version': 4,
      };
    });
    await editor.loadExisting(invoiceId);
    final revision = editor.revision;
    await editor.save();
    expect(rpc.lastParams('doc.save')['post'], isTrue);
    expect(editor.dirty, isFalse);
    expect(editor.revision, revision + 1);

    rpc.onValue('doc.get', invoiceJson());
    await editor.loadExisting(invoiceId);
    await editor.save();
    expect(rpc.lastParams('doc.save')['post'], isFalse);
    await editor.post();
    expect(rpc.lastParams('doc.save')['post'], isTrue);
    expect(editor.doc!.isPosted, isTrue);
  });

  test('validation errors are exposed per field path', () async {
    await editor.loadExisting(invoiceId);
    rpc.onError(
      'doc.save',
      const RpcException(
        code: RpcErrorCode.validation,
        message: 'Документ містить помилки',
        data: {
          'kind': 'VALIDATION',
          'messages': [
            {'field': 'goods[0].qty', 'message': 'Кількість має бути > 0'},
            {'field': 'header.counterparty', 'message': 'Вкажіть контрагента'},
          ],
        },
      ),
    );
    final result = await editor.post();
    expect(result, isNull);
    expect(editor.fieldErrors, {
      'goods[0].qty': 'Кількість має бути > 0',
      'counterparty': 'Вкажіть контрагента',
    });
    expect(editor.busy, isFalse);
    editor.clearError();
    expect(editor.fieldErrors, isEmpty);
  });

  // Ctrl+Enter right after typing: the save is sent while the recalculation of
  // the typed value is still on its way, and is rejected first. The
  // recalculation response that arrives after it updates the document but keeps
  // the rejection, or the field would stay red without its text.
  test('a posting waits for the recalc answer on its way; the refusal after it '
      'keeps its error', () async {
    await editor.loadExisting(invoiceId);
    final gate = Completer<void>();
    rpc.on('doc.recalculate', (p) async {
      await gate.future;
      return recalcInvoice(asJsonMap(p['doc']));
    });
    rpc.onError(
      'doc.save',
      const RpcException(
        code: RpcErrorCode.validation,
        message: 'Документ містить помилки',
        data: {
          'kind': 'VALIDATION',
          'messages': [
            {'field': 'header.contract', 'message': 'Оберіть договір'},
          ],
        },
      ),
    );
    editor.setCell('goods', 0, 'qty', '3.000');
    await pumpEventQueue();
    expect(editor.recalculating, isTrue);
    // The posting writes the document of the answer to the edit
    // (`DocumentEditor._settle`).
    final posting = editor.post();
    await pumpEventQueue();
    expect(rpc.count('doc.save'), 0, reason: 'the answer is on its way');
    gate.complete();
    expect(await posting, isNull);
    expect(editor.recalculating, isFalse);
    // 3 × 600 = 1800.00 + 20 %: the response is applied.
    expect(editor.doc!.totals['total'], '2160.00');
    expect(editor.fieldErrors, {'contract': 'Оберіть договір'});
    expect(editor.actionCall, (method: 'doc.save', posting: true));
  });

  // The header text field reports its text while the user types (no
  // recalculation) and commits it once more when focus leaves it. Here that
  // happens after the rejection, because the form moves focus to the field with
  // the error. That commit requests a recalculation, but it is not a new edit,
  // so the rejection stays.
  test(
    'the commit of the text a refused posting carried keeps its error',
    () async {
      rpc.on('doc.recalculate', (p) => recalcInvoice(asJsonMap(p['doc'])));
      await editor.loadExisting(invoiceId);
      rpc.onError(
        'doc.save',
        const RpcException(
          code: RpcErrorCode.validation,
          message: 'Документ містить помилки',
          data: {
            'kind': 'VALIDATION',
            'messages': [
              {'field': 'header.contract', 'message': 'Оберіть договір'},
            ],
          },
        ),
      );
      editor.setHeader('purpose', 'Оплата за товар', commit: false);
      final seq = editor.editSeq;
      expect(await editor.post(), isNull);
      final sent = rpc.count('doc.recalculate');
      editor.setHeader('purpose', 'Оплата за товар', commit: true);
      await pumpEventQueue();
      expect(rpc.count('doc.recalculate'), sent + 1);
      expect(rpc.lastParams('doc.recalculate')['changed'], contains('purpose'));
      expect(editor.editSeq, seq);
      expect(editor.fieldErrors, {'contract': 'Оберіть договір'});
      // A new value is a new edit, so its response clears the rejection.
      editor.setHeader('purpose', 'Оплата за товари', commit: true);
      await pumpEventQueue();
      expect(editor.fieldErrors, isEmpty);
    },
  );

  test(
    'a recalc answer clears the error of the action before its edit',
    () async {
      await editor.loadExisting(invoiceId);
      rpc.onError(
        'doc.save',
        const RpcException(
          code: RpcErrorCode.validation,
          message: 'Документ містить помилки',
          data: {
            'kind': 'VALIDATION',
            'messages': [
              {'field': 'goods[0].qty', 'message': 'Кількість має бути > 0'},
            ],
          },
        ),
      );
      expect(await editor.post(), isNull);
      expect(editor.fieldErrors, isNotEmpty);
      editor.setCell('goods', 0, 'qty', '3.000');
      await pumpEventQueue();
      expect(editor.fieldErrors, isEmpty);
    },
  );

  test('rows: add with defaults, move, remove', () async {
    final meta = DocumentTypeMeta.fromJson({
      ...salesInvoiceMeta,
      'tables': [
        {
          'name': 'goods',
          'label': 'Товари',
          'fields': [
            {
              'name': 'qty',
              'label': 'К-сть',
              'kind': 'QTY',
              'default': '1.000',
            },
          ],
        },
      ],
    });
    final e = DocumentEditor(api: LedgerApi(rpc), meta: meta);
    addTearDown(e.dispose);
    await e.loadExisting(invoiceId);
    final i = e.addRow('goods', at: 0);
    expect(i, 0);
    expect(e.doc!.rows('goods').map((r) => r['qty']), ['1.000', '2.000']);
    e.moveRow('goods', 0, 1);
    expect(e.doc!.rows('goods').map((r) => r['qty']), ['2.000', '1.000']);
    e.removeRow('goods', 1);
    await pumpEventQueue();
    expect(e.doc!.rows('goods'), hasLength(1));
  });

  test('unpost, deletion mark and copy call the right methods', () async {
    rpc
      ..onValue('doc.get', invoiceJson(status: 'POSTED'))
      ..onValue('doc.unpost', invoiceJson())
      ..onValue('doc.markDeleted', {...invoiceJson(), 'deletionMark': true})
      ..onValue('doc.copy', invoiceJson(id: null));
    await editor.loadExisting(invoiceId);
    await editor.unpost();
    expect(rpc.lastParams('doc.unpost'), {'id': invoiceId});
    expect(editor.doc!.isPosted, isFalse);
    await editor.toggleDeletionMark();
    expect(rpc.lastParams('doc.markDeleted'), {'id': invoiceId, 'mark': true});
    expect(editor.doc!.deletionMark, isTrue);
    final copy = await editor.copy();
    expect(copy!.isNew, isTrue);
    expect(editor.doc!.id, invoiceId);
  });

  test('load failure is kept for display', () async {
    rpc.onError(
      'doc.get',
      const RpcException(
        code: RpcErrorCode.notFound,
        message: 'Документ не знайдено',
      ),
    );
    await editor.loadExisting('missing');
    expect(editor.isLoaded, isFalse);
    expect((editor.loadError! as RpcException).isNotFound, isTrue);
  });
}
