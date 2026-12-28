import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart' hide LoadingIndicator;

import '../../../../../core/format/decimal.dart';
import '../../../../../core/format/formatters.dart';
import '../../../../../core/models/models.dart';
import '../../../../../core/ui/app_dialog/app_dialog.dart';
import '../../../../../core/ui/actions/app_commands.dart';
import '../../../../../core/ui/column_policy.dart';
import '../../../../../core/ui/dense_table/dense_table.dart';
import '../../../../../core/ui/ds/ds.dart';
import '../../../../../core/routes.dart';
import '../../../../../core/modules/active_modules.dart';
import '../../../document_slots.dart';
import '../panel_doc.dart';
import '../panel_links.dart';

/// «Дт/Кт»: the GL entries of a document, with account names in the tooltips,
/// the subconto followed by the side's analytics R (its cost object and
/// dimensions, «… · об'єкт витрат «Альфа» · Напрям = Мобільні») and the «Разом»
/// line. The quantity and currency columns appear only if some entry has them.
/// A double click on «Дт» / «Кт» opens the account card of that account with
/// its subconto for the month of the document; Enter or a double click
/// elsewhere offers the account card, the account analysis and the trial
/// balance of either account.
///
/// An entry whose amount is a calculated number of the document
/// (`GlMovement.explains`) has «?» in the narrow first column, which on the
/// current row is a button (`action:explain-entry`). Shift+F1 and the entry
/// «Пояснення розрахунку» of the Enter menu do the same: they open the card of
/// that number.
///
/// «Рахунок витрат» is, for an entry on class 8 (the scheme «класи 8 і 9»), the
/// expense account by function to which the closing writes it off (23, 91–94;
/// `GlMovement.origin`). The column is shown only if some entry has one.
///
/// «Джерело» is the entry's `sourceLabel` from the server: the document itself
/// («Документ»), or the calculator or part of the posting that made the entry,
/// as its owner names it (the same as in the report «Регістри накопичення»).
class GlEntriesTable extends StatefulWidget {
  const GlEntriesTable({
    super.key,
    required this.entries,
    required this.doc,
    this.total,
    this.focusNode,
  });

  final List<GlMovement> entries;

  /// The server's total of [entries] (`glTotal`); if it is `null` (the server
  /// gave none), the footer is not shown.
  final GlTotal? total;
  final PanelDoc doc;
  final FocusNode? focusNode;

  @override
  State<GlEntriesTable> createState() => _GlEntriesTableState();
}

class _GlEntriesTableState extends State<GlEntriesTable> {
  /// The index of the current entry in [GlEntriesTable.entries].
  int _selected = 0;

  List<GlMovement> get entries => widget.entries;
  PanelDoc get doc => widget.doc;

  /// The build's explanation opener ([explanationOpener]); if it is `null`, the
  /// build shows no explanations and the table has no «?».
  ExplanationOpener? _opener(BuildContext context) => explanationOpenerOf(
    ProviderScope.containerOf(
      context,
      listen: false,
    ).read(activeModulesProvider),
  );

  /// Opens the card of the number that gives the amount of [g].
  void _explain(BuildContext context, GlMovement g) {
    final (id, subject) = (doc.id, g.explains);
    final opener = _opener(context);
    if (id == null || subject == null || opener == null) return;
    opener.open(context, (
      doc: id,
      subject: subject,
      version: doc.version,
    )).ignore();
  }

  int _no(GlMovement g) => entries.indexOf(g) + 1;

  /// The object whose currency an entry's amount is in: the entry itself.
  static const _entry = 'entry';

  static bool _has(String? v) {
    if (v == null || v.isEmpty) return false;
    return !(Decimal.tryParse(v)?.isZero ?? false);
  }

  @override
  Widget build(BuildContext context) {
    final total = widget.total;
    return DenseTable<GlMovement>(
      key: const Key('panel-gl-table'),
      // The cells are addressed (`grid:postings/<p>/<column>`): a script and
      // the run of the screens read one value.
      semanticsId: 'postings',
      focusNode: widget.focusNode,
      rows: entries,
      onActivate: (_, g) => _drillMenu(context, g),
      onSelectionChanged: (i, _) {
        if (i != _selected) setState(() => _selected = i);
      },
      onKey: (event, selected) => _onKey(context, event, selected),
      footer: total == null ? null : _footer(total),
      columns: _columns(context),
    );
  }

  KeyEventResult _onKey(BuildContext context, KeyEvent event, int selected) {
    if (!AppCommands.isExplain(event)) return KeyEventResult.ignored;
    if (selected < 0 || selected >= entries.length) {
      return KeyEventResult.ignored;
    }
    final g = entries[selected];
    if (g.explains == null || _opener(context) == null) {
      return KeyEventResult.ignored;
    }
    _explain(context, g);
    return KeyEventResult.handled;
  }

  Widget _footer(GlTotal total) => GridFooter(
    key: const Key('panel-gl-total'),
    children: [
      Text(
        [
          'Разом: ${Fmt.amount(total.amount)}',
          // Kits and kilograms do not add up.
          if (total.qty case final qty?
              when entries.every((g) => g.crQty == null))
            'кількість ${Fmt.qty(qty)}',
          if (total.curAmount case final cur?)
            'вал. сума ${Fmt.amountIn(cur, total.currency)}',
        ].join(' · '),
      ),
    ],
  );

  List<GridColumn<GlMovement>> _columns(BuildContext context) {
    final explains = entries.any((g) => g.explains != null);
    final opener = _opener(context);
    final origins = entries.any((g) => g.origin != null);
    return [
      // «?» of an entry with an explanation: a button on the current row
      // (one on the screen), a mark on the others.
      if (explains && opener != null) _explainColumn(context, opener),
      // Each calculator numbers its own lines (1, 2, 1…), so the panel
      // numbers the document's entries consecutively, in the server's order.
      GridColumn(
        id: 'lineNo',
        role: ColumnRole.code,
        label: '№',
        value: (g) => '${_no(g)}',
        sortValue: _no,
      ),
      GridColumn(
        id: 'dr',
        role: ColumnRole.code,
        label: 'Дт',
        value: (g) => g.dr,
        builder: (context, g) => _AccountCell(
          account: g.dr,
          name: g.drName,
          debit: true,
          onOpen: () =>
              openAccountCard(context, doc, g.dr, g.drSubIds, g.drSub),
        ),
      ),
      GridColumn(
        id: 'drSub',
        label: 'Аналітика Дт',
        value: (g) => _sideText(g.drSub, g.drAnalytics, ' / ', ' · '),
        tooltip: (g) => _sideText(g.drSub, g.drAnalytics, '\n', '\n'),
        flex: 3,
      ),
      if (origins)
        GridColumn(
          id: 'origin',
          role: ColumnRole.code,
          label: 'Рахунок витрат',
          title:
              'Рахунок витрат за функцією, на який закриття місяця спише '
              'витрату класу 8',
          // The account and the analytics R it keeps for the closing.
          value: (g) => [
            g.origin ?? '',
            for (final v in g.originAnalytics) v.text,
          ].where((t) => t.isNotEmpty).join(' · '),
          tooltip: (g) => [
            g.originName,
            for (final v in g.originAnalytics) v.text,
          ].where((t) => t.isNotEmpty).join('\n'),
        ),
      GridColumn(
        id: 'cr',
        role: ColumnRole.code,
        label: 'Кт',
        value: (g) => g.cr,
        builder: (context, g) => _AccountCell(
          account: g.cr,
          name: g.crName,
          debit: false,
          onOpen: () =>
              openAccountCard(context, doc, g.cr, g.crSubIds, g.crSub),
        ),
      ),
      GridColumn(
        id: 'crSub',
        label: 'Аналітика Кт',
        value: (g) => _sideText(g.crSub, g.crAnalytics, ' / ', ' · '),
        tooltip: (g) => _sideText(g.crSub, g.crAnalytics, '\n', '\n'),
        flex: 3,
      ),
      ..._amountColumns(),
      GridColumn(
        id: 'content',
        label: 'Зміст',
        value: (g) => g.content,
        flex: 3,
      ),
      GridColumn(
        id: 'sourceLabel',
        role: ColumnRole.code,
        label: 'Джерело',
        value: (g) => g.sourceLabel,
      ),
    ];
  }

  GridColumn<GlMovement> _explainColumn(
    BuildContext context,
    ExplanationOpener opener,
  ) => GridColumn(
    id: 'explains',
    role: ColumnRole.mark,
    label: '',
    title: opener.label,
    value: (g) => g.explains == null ? '' : '?',
    sortable: false,
    builder: (context, g) => switch (g.explains) {
      null => const SizedBox.shrink(),
      _ when entries.indexOf(g) == _selected => Center(
        child: ExplainButton.cell(
          key: const Key('gl-explain'),
          id: 'explain-entry',
          onPressed: () => _explain(context, g),
        ),
      ),
      _ => Center(
        child: Icon(
          Icons.question_mark,
          size: DsSize.iconSm,
          color: Theme.of(context).colorScheme.onSurfaceVariant,
        ),
      ),
    },
  );

  /// The sums of the entries: hryvnias, and a quantity and a currency amount
  /// when some entry has them.
  Iterable<GridColumn<GlMovement>> _amountColumns() {
    final showQty = entries.any((g) => _has(g.qty));
    final showCur = entries.any((g) => _has(g.curAmount));
    // «Валюта → Сума у валюті → Сума, грн»: an entry has its own currency
    // (`currency`), shown as the derived column of [_entry].
    final currencyKey = ColumnPolicy.currencyKeyOf(_entry);
    final amounts = ColumnPolicy.order([
      const PolicyColumn('amount', isAmount: true),
      if (showQty) const PolicyColumn('qty'),
      if (showCur)
        const PolicyColumn('curAmount', currencyOf: _entry, isAmount: true),
    ]);
    final columns = <String, GridColumn<GlMovement>>{
      currencyKey: GridColumn(
        id: 'currency',
        role: ColumnRole.code,
        label: 'Валюта',
        value: (g) => g.curAmount == null ? '' : g.currency ?? '',
      ),
      'curAmount': GridColumn(
        id: 'curAmount',
        role: ColumnRole.amount,
        label: 'Сума у валюті',
        value: (g) => ColumnPolicy.showsCurrencyAmount(g.currency)
            ? Fmt.amount(g.curAmount)
            : '',
      ),
      'amount': GridColumn(
        id: 'amount',
        role: ColumnRole.amount,
        label: showCur ? 'Сума, грн' : 'Сума',
        value: (g) => Fmt.amount(g.amount),
        // On a phone the amount of the entry is on the right of its card,
        // whatever numbers follow it (not «Кількість», the last number, which
        // is empty in most entries).
        card: RowCardPlace.amount,
      ),
      'qty': GridColumn(
        id: 'qty',
        role: ColumnRole.amount,
        label: 'Кількість',
        value: _qtyText,
        tooltip: (g) => g.crQty == null ? '' : _qtyText(g),
      ),
    };
    return [for (final key in amounts) ?columns[key]];
  }

  /// The quantity of an entry; both of them with their units when the sides move
  /// different things: «Дт 2,000 компл / Кт 4,000 кг».
  static String _qtyText(GlMovement g) {
    final cr = g.crQty;
    if (cr == null) return Fmt.qty(g.qty);
    return 'Дт ${Fmt.qty(g.qty)} ${g.qtyUnit}'.trimRight() +
        ' / Кт ${Fmt.qty(cr)} ${g.crQtyUnit}'.trimRight();
  }

  Future<void> _drillMenu(BuildContext context, GlMovement g) async {
    final org = doc.org;
    final (from, to) = monthOf(doc.date);
    final options = <(String, VoidCallback)>[
      if ((g.explains, _opener(context)) case (_?, final opener?))
        (
          AppCommands.withKey(context, opener.label, AppCommands.explain),
          () => _explain(context, g),
        ),
      for (final (acc, subs, names) in [
        (g.dr, g.drSubIds, g.drSub),
        (g.cr, g.crSubIds, g.crSub),
      ])
        if (acc.isNotEmpty) ...[
          (
            'Картка рахунку $acc'
                '${names.every((n) => n.isEmpty) ? '' : ' (${joinNames(names, ' / ')})'}',
            () => openAccountCard(context, doc, acc, subs, names),
          ),
          (
            'Аналіз рахунку $acc',
            () => context.push(
              AppRoutes.report(
                'account_analysis',
                params: {'org': org, 'from': from, 'to': to, 'account': acc},
                run: true,
              ),
            ),
          ),
          (
            'ОСВ за рахунком $acc',
            () => context.push(
              AppRoutes.report(
                'trial_balance',
                params: {
                  'org': org,
                  'from': from,
                  'to': to,
                  'account': acc,
                  ...firstDetail(context, acc),
                },
                run: true,
              ),
            ),
          ),
        ],
    ];
    final chosen = await showAppDialog<int>(
      context,
      builder: (context) => DrillMenuDialog<int>(
        key: const Key('gl-drill-menu'),
        title: 'Проводка № ${_no(g)}: Дт ${g.dr} Кт ${g.cr}',
        options: [
          for (var i = 0; i < options.length; i++)
            DrillMenuOption(
              key: Key('gl-drill-$i'),
              value: i,
              label: options[i].$1,
            ),
        ],
      ),
    );
    if (chosen != null && context.mounted) options[chosen].$2();
  }
}

/// The analytics of a side: its subconto joined by [sep], then its analytics
/// R (the cost object, the dimensions) joined by [rSep]:
/// «Розробка / Альфа-Трейд · об'єкт витрат «Альфа» · Напрям = Мобільні».
String _sideText(
  List<String> sub,
  List<SideAnalytic> r,
  String sep,
  String rSep,
) => [
  joinNames(sub, sep),
  for (final v in r) v.text,
].where((t) => t.isNotEmpty).join(rSep);

class _AccountCell extends StatelessWidget {
  const _AccountCell({
    required this.account,
    required this.name,
    required this.debit,
    required this.onOpen,
  });

  final String account;
  final String name;

  /// The debit side (Дт), else the credit side (Кт): «chek chek» colours
  /// the two sides differently.
  final bool debit;
  final VoidCallback onOpen;

  @override
  Widget build(BuildContext context) {
    final grid = GridStyle.of(context);
    final text = Text(
      account,
      maxLines: 1,
      overflow: TextOverflow.clip,
      style: const TextStyle(decoration: TextDecoration.underline)
          .merge(debit ? grid.debitText : grid.creditText),
    );
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onDoubleTap: onOpen,
      child: Align(
        alignment: Alignment.centerLeft,
        child: Tooltip(
          message: name.isEmpty
              ? AppCommands.byInput(
                  context,
                  keys: 'Картка рахунку $account (подвійне клацання)',
                  touch: 'Рахунок $account',
                )
              : AppCommands.byInput(
                  context,
                  keys: '$account $name\nПодвійне клацання — картка рахунку',
                  touch: '$account $name',
                ),
          child: text,
        ),
      ),
    );
  }
}
