// A command of a form acts on what the screen shows, the text of the field with
// the keyboard included (`EditorPause.commitTyping`): every kind of field that
// passes its value on only when it is left × every way to give a command (its
// key, its button, the main button of a dialog). Text that cannot be a value
// stops the command with a message: nothing typed is lost unnoticed.
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:intl/date_symbol_data_local.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/models/meta.dart';
import 'package:oblik/core/providers.dart';
import 'package:oblik/core/ui/actions/action_buttons/action_buttons.dart';
import 'package:oblik/core/ui/actions/action_host/action_host.dart';
import 'package:oblik/core/ui/actions/app_action.dart';
import 'package:oblik/core/ui/actions/app_commands.dart';
import 'package:oblik/core/ui/ds/ds.dart';
import 'package:oblik/core/ui/fields/field_editor/field_editor.dart';

import '../../harness_core/harness.dart';
import '../../support/fixtures.dart';

/// A field and what is typed into it without leaving it.
class _Typing {
  const _Typing(
    this.name,
    this.meta,
    this.typed,
    this.value, {
    this.before,
    this.says = 'Значення не змінено',
  });

  final String name;
  final FieldMeta meta;
  final String typed;

  /// What the form must hold when the command reads it.
  final Object? value;
  final Object? before;

  /// The message of a refused text.
  final String says;
}

const _typings = [
  _Typing(
    'рядок',
    FieldMeta(name: 'f', label: 'Примітка', kind: FieldKind.string),
    'Кава',
    'Кава',
  ),
  _Typing(
    'багаторядкове поле',
    FieldMeta(name: 'f', label: 'Опис', kind: FieldKind.text),
    'Кава',
    'Кава',
  ),
  _Typing(
    'сума',
    FieldMeta(name: 'f', label: 'Сума', kind: FieldKind.amount),
    '1500.50',
    '1500.50',
  ),
  _Typing(
    'кількість',
    FieldMeta(name: 'f', label: 'Число', kind: FieldKind.qty),
    '2,5',
    '2.500',
  ),
  _Typing(
    'ціна',
    FieldMeta(name: 'f', label: 'Число', kind: FieldKind.price),
    '12,5',
    '12.5000',
  ),
  _Typing(
    'ціле число',
    FieldMeta(name: 'f', label: 'Число', kind: FieldKind.int_),
    '12',
    12,
  ),
  _Typing(
    'десяткове число',
    FieldMeta(name: 'f', label: 'Число', kind: FieldKind.decimal),
    '2,5',
    '2.5',
  ),
  _Typing(
    'ставка',
    FieldMeta(name: 'f', label: 'Число', kind: FieldKind.rate),
    '2,5',
    '2.5000',
  ),
  _Typing(
    'дата коротко',
    FieldMeta(name: 'f', label: 'Дата', kind: FieldKind.date),
    '221225',
    '2025-12-22',
    before: '2026-03-15',
  ),
  _Typing(
    'місяць коротко',
    FieldMeta(name: 'f', label: 'Місяць', kind: FieldKind.period),
    '12.25',
    '2025-12',
    before: '2026-03',
  ),
  _Typing(
    'перелік рахунків',
    FieldMeta(
      name: 'f',
      label: 'Рахунки',
      kind: FieldKind.account,
      multiple: true,
    ),
    '14, 35',
    ['14', '35'],
  ),
  _Typing(
    'адреса одним рядком',
    FieldMeta(
      name: 'f',
      label: 'Адреса',
      kind: FieldKind.composite,
      semantic: FieldSemantic.address,
      parts: [
        FieldMeta(name: 'country', label: 'Країна', kind: FieldKind.string),
        FieldMeta(name: 'street', label: 'Вулиця', kind: FieldKind.string),
      ],
    ),
    'Via Torino 15, Milano',
    'Via Torino 15, Milano',
  ),
];

/// Text that cannot be a value: the command says so and does not run.
const _refused = [
  _Typing(
    'дата, якої немає',
    FieldMeta(name: 'f', label: 'Дата', kind: FieldKind.date),
    '31.02.2026',
    '2026-03-15',
    before: '2026-03-15',
  ),
  _Typing(
    'незавершений місяць',
    FieldMeta(name: 'f', label: 'Місяць', kind: FieldKind.period),
    '13.2026',
    '2026-03',
    before: '2026-03',
  ),
  _Typing(
    'пошук у полі-посиланні, з якого нічого не вибрано',
    FieldMeta(
      name: 'f',
      label: 'Контрагент',
      kind: FieldKind.ref,
      refType: 'counterparty',
    ),
    'Аль',
    null,
    says: '«Аль» не вибрано',
  ),
];

/// The ways to give a command; the action records the value it reads.
final _ways = <String, Future<void> Function(ScreenHarness)>{
  'Ctrl+S': (s) => s.keys.save(),
  'Ctrl+Enter': (s) => s.keys.submit(),
  'Ctrl+P': (s) => s.keys.printForm(),
  'кнопка': (s) => s.byId(WidgetHarness.kind, 'action:save').tap(),
};

class _Form extends StatefulWidget {
  const _Form(this.typing, this.read, {required this.dialog});

  final _Typing typing;
  final void Function(Object? value) read;

  /// The form is a dialog with one main button, not a page with actions.
  final bool dialog;

  @override
  State<_Form> createState() => _FormState();
}

class _FormState extends State<_Form> {
  late Object? _value = widget.typing.before;

  AppAction _action(String id, String label, SingleActivator key) => AppAction(
    id: id,
    label: label,
    icon: Icons.save_outlined,
    shortcut: key,
    run: () async {
      widget.read(_value);
      return null;
    },
  );

  @override
  Widget build(BuildContext context) {
    final field = FieldEditor(
      meta: widget.typing.meta,
      value: _value,
      onChanged: (value, repr, {required commit}) =>
          setState(() => _value = value),
    );
    if (widget.dialog) {
      return AppDialog(
        title: 'Перевірка',
        primary: DialogPrimary.button(
          label: const Text('Застосувати'),
          onPressed: () => widget.read(_value),
        ),
        child: field,
      );
    }
    return ActionHost(
      actions: [
        _action('save', 'Записати', AppCommands.save),
        _action('post', 'Провести', AppCommands.submit),
        _action('print', 'Друк', AppCommands.print),
      ],
      child: Column(children: [const ActionButtons(), field]),
    );
  }
}

Future<(List<Object?>, ScreenHarness)> _type(
  WidgetTester tester,
  _Typing typing, {
  bool dialog = false,
}) async {
  await initializeDateFormatting('uk_UA');
  final read = <Object?>[];
  await tester.pumpWidget(
    ProviderScope(
      overrides: [rpcProvider.overrideWithValue(standardRpc())],
      child: MaterialApp(
        home: Scaffold(body: _Form(typing, read.add, dialog: dialog)),
      ),
    ),
  );
  await tester.pumpAndSettle();
  final screen = ScreenHarness(tester);
  final field = screen.first(FieldHarness.kind);
  if (typing.meta.kind == FieldKind.composite) {
    await field.first(DsCompositeFieldHarness.kind).typeLine(typing.typed);
  } else {
    await field.enterText(typing.typed);
  }
  return (read, screen);
}

void main() {
  final desktop = TargetPlatformVariant.only(TargetPlatform.linux);

  for (final typing in _typings) {
    for (final MapEntry(key: way, value: give) in _ways.entries) {
      testWidgets('${typing.name}: $way діє на набране', (tester) async {
        final (read, screen) = await _type(tester, typing);
        await give(screen);
        expect(read, [typing.value]);
      }, variant: desktop);
    }

    testWidgets('${typing.name}: діалог, Ctrl+Enter і кнопка', (tester) async {
      final (read, screen) = await _type(tester, typing, dialog: true);
      await screen.keys.submit();
      expect(read, [typing.value]);
      await screen.first(AppDialogHarness.kind).primaryButton.tap();
      expect(read, [typing.value, typing.value]);
    }, variant: desktop);
  }

  for (final typing in _refused) {
    for (final MapEntry(key: way, value: give) in _ways.entries) {
      testWidgets('${typing.name}: $way зупиняється з повідомленням', (
        tester,
      ) async {
        final (read, screen) = await _type(tester, typing);
        await give(screen);
        expect(read, isEmpty);
        expect(screen, showsTextContaining(typing.says, times: null));
      }, variant: desktop);
    }
  }
}
