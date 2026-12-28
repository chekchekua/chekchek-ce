import 'package:material_ui/material_ui.dart';

import '../../../core/format/period.dart';
import '../../../core/ui/app_dialog/app_dialog.dart';
import '../../../core/ui/ds/ds.dart';
import '../closing_models.dart';

/// «Нові правила програми»: the exported report was made only to look at, so
/// the month an update left on the former calculation, and the ones after it,
/// are counted by the new rules. Returns the month they start from, or `null`.
///
/// The earliest open month of the report is offered: with a later one, the
/// months of one report would be counted in two ways, and the dialog says so.
Future<Period?> showNewRulesDialog(
  BuildContext context, {
  required HeldMonth held,
}) =>
    showAppDialog<Period>(context, builder: (_) => NewRulesDialog(held: held));

class NewRulesDialog extends StatefulWidget {
  const NewRulesDialog({super.key, required this.held});

  final HeldMonth held;

  @override
  State<NewRulesDialog> createState() => _NewRulesDialogState();
}

class _NewRulesDialogState extends State<NewRulesDialog> {
  late Period _from = widget.held.from;

  @override
  Widget build(BuildContext context) {
    final held = widget.held;
    final later = _from.compareTo(held.from) > 0;
    return AppDialog(
      key: const Key('new-rules-dialog'),
      title: 'Нові правила програми',
      primary: DialogPrimary.button(
        key: const Key('new-rules-confirm'),
        onPressed: () => Navigator.of(context).pop(_from),
        label: const Text('Увімкнути'),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: DsSpace.lg,
        children: [
          withSemanticsId(
            'status:new-rules-text',
            Text(
              'Увімкніть, якщо файл звіту вивантажено лише для перевірки й до '
              'податкової не передано: ${held.reports.join(', ')}. '
              'У журналі подань він лишиться вивантаженим, закриті місяці не '
              'зміняться. Після цього вивантажте звіт заново.',
              key: const Key('new-rules-text'),
            ),
          ),
          DsDropdownField<Period>(
            key: const Key('new-rules-from'),
            label: 'З місяця',
            autofocus: true,
            value: _from,
            items: [
              for (final p in held.months)
                DropdownMenuItem(value: p, child: Text(p.label)),
            ],
            onChanged: (p) => setState(() => _from = p ?? held.from),
          ),
          if (later)
            NoticeBanner(
              key: const Key('new-rules-split'),
              tone: StatusTone.warning,
              dense: true,
              text:
                  'Місяці до ${_from.label} за цей самий звіт рахуватимуться '
                  'так, як до оновлення: суми одного звіту буде пораховано за '
                  'різними правилами',
            ),
        ],
      ),
    );
  }
}
