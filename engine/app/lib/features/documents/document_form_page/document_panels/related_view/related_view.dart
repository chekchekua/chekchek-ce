import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart' hide LoadingIndicator;

import '../../../../../core/format/formatters.dart';
import '../../../../../core/models/models.dart';
import '../../../../../core/providers.dart';
import '../../../../../core/ui/async_view/async_view.dart';
import '../../../../../core/ui/actions/action_host/action_host.dart';
import '../../../../../core/ui/actions/action_menu/action_menu.dart';
import '../../../../../core/ui/actions/app_action.dart';
import '../../../../../core/ui/actions/app_commands.dart';
import '../../../../../core/ui/actions/entry_menu_button/entry_menu_button.dart';
import '../../../../../core/ui/actions/push_page.dart';
import '../../../../../core/ui/dense_table/dense_table.dart';
import '../../../../../core/ui/ds/ds.dart';
import '../../../../../core/ui/error_view/error_view.dart';
import '../../../../../core/ui/tree_table/tree_table.dart';
import '../../../../../core/ui/overflow_text/overflow_text.dart';
import '../../../../../core/routes.dart';
import '../../../../../core/ui/document_status.dart';
import '../related_rows.dart';
import '../panel_data.dart';
import '../panel_doc.dart';
import '../panel_message.dart';

/// The kinds of «Створити на підставі…» on the empty «Пов'язані документи» tab:
/// the form's «Ввести на підставі» entries (`doc.basedOnOption.list`, the same
/// list as in «⋮» and «На підставі ▾»), watched through the [ref] of the place
/// that shows them. An empty list means that the document has no kinds.
typedef BasedOnEntries = List<ActionMenuEntry> Function(WidgetRef ref);

/// «Пов'язані документи» is the subordination structure (BAS: «Структура
/// подчиненности»): the «на підставі» chain from its root down, as a tree-table
/// ([TreeTable]). A row shows what the journal shows about the document: the
/// kind, number and date (the form's document in bold), whom it concerns, the
/// total and the state; a document marked for deletion is struck through, with
/// its mark.
///
/// The keys are those of a tree («Пов'язані документи»): ↑ ↓ PgUp PgDn Home
/// End; → ← open and close a row or go to a child and to the parent; Enter and
/// a double click open the document. «Назад» from it returns to the same tab
/// and the same row ([PageStorage] keeps the row). If the document is alone in
/// the tree, the tab shows «Пов'язаних документів немає» and «Створити на
/// підставі…» with the kinds of [basedOnEntries] (with no kinds, only the
/// text).
class RelatedView extends ConsumerStatefulWidget {
  const RelatedView({
    super.key,
    required this.panelKey,
    this.focusNode,
    this.basedOnEntries,
  });

  final PanelKey panelKey;

  /// The focus of the panel (Ctrl+Shift+D, «⋮ → Структура
  /// підпорядкованості» put the keyboard there): the tree, or the button
  /// «Створити на підставі…» of an empty one.
  final FocusNode? focusNode;
  final BasedOnEntries? basedOnEntries;

  /// The text of the empty tab.
  static const emptyText = "Пов'язаних документів немає";

  /// The button of the empty tab.
  static const basedOnLabel = 'Створити на підставі…';

  /// «Стан» of a repeat: the document is shown above.
  static const shownAbove = '↑ показано вище';

  /// «Зв'язок» of a document of the group «За розрахунками»
  /// and its tooltip.
  static const bySettlement = 'за розрахунками';
  static const bySettlementHint =
      'Без посилання: закрив борг за цим документом за порядком погашення '
      'в межах договору, як в «Аналізі розрахунків». Після перепроведення '
      'документів заднім числом може змінитися.';

  @override
  ConsumerState<RelatedView> createState() => _RelatedViewState();
}

class _RelatedViewState extends ConsumerState<RelatedView> {
  /// The focus node of «Створити на підставі…» on the empty tab. It is a
  /// separate node, because the node of the panel keeps the key handler of the
  /// table it had before (a `Focus` without its own handler does not replace
  /// it).
  final _basedOnFocus = FocusNode(debugLabel: 'related-based-on');
  FocusScopeNode? _scope;

  /// What is shown now: the tree, or the empty tab.
  bool _empty = false;

  /// The id under which the form page stores the row the cursor was on: a
  /// rebuilt tree (after the document is saved, or on return from an opened
  /// one) puts the cursor there again.
  String get _cursorId => 'related-cursor-${widget.panelKey.id}';

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final scope = FocusScope.of(context);
    if (!identical(scope, _scope)) {
      _scope?.removeListener(_onScopeFocus);
      _scope = scope..addListener(_onScopeFocus);
    }
  }

  @override
  void dispose() {
    _scope?.removeListener(_onScopeFocus);
    _basedOnFocus.dispose();
    super.dispose();
  }

  /// If the panel itself took the keyboard (Ctrl+Shift+D or «⋮ → Структура
  /// підпорядкованості» put it on the panel's scope, and the tab has no panel
  /// node), passes it to the tree or to «Створити на підставі…».
  void _onScopeFocus() {
    if (!mounted || !(_scope?.hasPrimaryFocus ?? false)) return;
    final node = _empty ? _basedOnFocus : widget.focusNode;
    if (node?.context != null) node!.requestFocus();
  }

  /// The tree: Enter on a repeat goes to where the document is first shown, and
  /// on a group opens or closes it.
  final _tree = GlobalKey<TreeTableState<RelatedRow>>();

  /// The pages that «ще N…» asked for, keyed by [RelatedRows.loadedKey]: the
  /// document, the group and the page offsets in order
  /// ([docRelatedPageProvider]).
  final _asked =
      <String, ({String node, RelatedGroup group, List<int> offsets})>{};

  /// The page whose first document takes the cursor when the page arrives, and
  /// the row its documents go under.
  ({RelatedPageKey page, String under})? _cursorTo;

  @override
  void didUpdateWidget(RelatedView oldWidget) {
    super.didUpdateWidget(oldWidget);
    // Another revision of the document: its tree starts cut again.
    if (oldWidget.panelKey != widget.panelKey) _asked.clear();
  }

  RelatedPageKey _pageKey(String node, RelatedGroup group, int offset) =>
      (panel: widget.panelKey, node: node, group: group, offset: offset);

  @override
  Widget build(BuildContext context) {
    final panelKey = widget.panelKey;
    final value = ref.watch(docRelatedProvider(panelKey));
    return AsyncView<RelatedForest>(
      value: value,
      compact: true,
      onRetry: () => ref.invalidate(docRelatedProvider(panelKey)),
      data: (forest) {
        _takeScopeKeyboard(empty: forest.isAlone);
        if (forest.isAlone) return _emptyTab();
        final (:loaded, :waiting, :failed) = _loadedPages();
        _moveCursorToPage();
        final layout = RelatedRows.of(forest, loaded: loaded);
        final storage = PageStorage.maybeOf(context);
        final current = layout.firstShow[panelKey.id];
        final tree = TreeTable<RelatedRow>(
          key: _tree,
          semanticsId: 'related',
          roots: layout.roots,
          childrenOf: (r) => r.children,
          keyOf: (r) => r.key,
          focusNode: widget.focusNode,
          initialCursor:
              storage?.readState(context, identifier: _cursorId) ?? current,
          onCursorChanged: (r) =>
              storage?.writeState(context, r.key, identifier: _cursorId),
          onActivate: (r) => _activate(r, layout, failed),
          findText: (r) => r is RelatedDocRow ? r.doc.number : '',
          rowTextStyle: (context, r) => _rowStyle(context, r),
          columns: _columns(layout, waiting, failed),
        );
        // Ins runs «Створити на підставі…» for the document of the row under
        // the cursor («Пов'язані документи»).
        return KeyedSubtree(
          key: const Key('related-tree'),
          child: ActionHost(
            actions: [
              AppAction(
                id: 'relatedBasedOn',
                label: RelatedView.basedOnLabel,
                shortcut: AppCommands.create,
                run: () async {
                  final row = _tree.currentState?.current?.node;
                  if (row != null) await _basedOnMenu(row.doc);
                  return null;
                },
              ),
            ],
            child: tree,
          ),
        );
      },
    );
  }

  /// The pages «ще N…» brought, up to one on its way or failed.
  ({Map<String, RelatedLoaded> loaded, Set<String> waiting, Set<String> failed})
  _loadedPages() {
    final loaded = <String, RelatedLoaded>{};
    final waiting = <String>{};
    final failed = <String>{};
    for (final MapEntry(key: k, value: asked) in _asked.entries) {
      final children = <RelatedNode>[];
      int? left;
      pages:
      for (final offset in asked.offsets) {
        switch (ref.watch(
          docRelatedPageProvider(_pageKey(asked.node, asked.group, offset)),
        )) {
          case AsyncData(:final value):
            children.addAll(value.children);
            left = value.more;
          case AsyncError():
            failed.add(k);
            break pages;
          default:
            waiting.add(k);
            break pages;
        }
      }
      if (left != null) loaded[k] = (children: children, more: left);
    }
    return (loaded: loaded, waiting: waiting, failed: failed);
  }

  List<GridColumn<RelatedRow>> _columns(
    RelatedRows layout,
    Set<String> waiting,
    Set<String> failed,
  ) {
    final types = ref.watch(documentTypesProvider).value ?? const [];
    String typeLabel(RelatedNode n) {
      if (n.typeLabel case final label? when label.isNotEmpty) return label;
      for (final t in types) {
        if (t.code == n.type) return t.label;
      }
      return n.type;
    }

    String moreText(RelatedMoreRow m) {
      final k = RelatedRows.loadedKey(m.doc.id, m.group);
      if (waiting.contains(k)) return 'Завантаження…';
      if (failed.contains(k)) {
        return '${m.label} Не вдалося дочитати'
            '${AppCommands.byInput(context, keys: ': Enter — ще раз', touch: '')}';
      }
      return m.label;
    }

    final docs = [
      for (final r in layout.all)
        if (r is RelatedDocRow) r.doc,
    ];
    final party = partyColumnLabelOf([
      for (final n in docs) (n.counterparty, n.employees),
    ]);
    final links = docs.any((n) => n.link != null || n.settlement != null);
    // «Зв'язок» and «Сума» are never cut («оплачено 900,00 з
    // 1 200,00» at 1280×700): measured columns, as wide as their longest
    // text (ColumnRole)
    return [
      GridColumn(
        label: 'Документ',
        value: (r) => switch (r) {
          RelatedDocRow(:final doc) =>
            '${typeLabel(doc)} ${doc.number} від ${Fmt.date(doc.date)}',
          final RelatedGroupRow g => g.label,
          final RelatedMoreRow m => moreText(m),
        },
        flex: 4,
        id: 'document',
        card: RowCardPlace.title,
      ),
      if (links)
        GridColumn(
          role: ColumnRole.code,
          label: 'Зв\'язок',
          value: _linkText,
          tooltip: _linkHint,
          id: 'link',
        ),
      if (party != null)
        GridColumn(
          label: party,
          value: (r) => r is RelatedDocRow ? r.doc.counterparty ?? '' : '',
          flex: 3,
          id: 'party',
        ),
      GridColumn(
        role: ColumnRole.amount,
        label: 'Сума',
        value: _amountText,
        tooltip: _amountHint,
        id: 'total',
        card: RowCardPlace.amount,
      ),
      _statusColumn(),
    ];
  }

  GridColumn<RelatedRow> _statusColumn() => GridColumn(
    role: ColumnRole.status,
    label: 'Стан',
    value: (r) => switch (r) {
      RelatedDocRow(:final doc) when doc.isRepeat => RelatedView.shownAbove,
      RelatedDocRow(:final doc) when doc.damaged.isNotEmpty => damagedLabel,
      RelatedDocRow(:final doc) => docStatusLook(
        doc.status,
        deletionMark: doc.deletionMark,
      ).label,
      RelatedGroupRow() || RelatedMoreRow() => '',
    },
    id: 'status',
    card: RowCardPlace.state,
    builder: (context, r) => switch (r) {
      // A damaged document says so, as in the journal.
      RelatedDocRow(:final doc) when !doc.isRepeat && doc.damaged.isNotEmpty =>
        Align(
          alignment: AlignmentDirectional.centerStart,
          child: StatusPill(
            key: const Key('related-damaged'),
            tone: StatusTone.error,
            label: damagedLabel,
            tooltip: damagedHint(doc.damaged),
          ),
        ),
      RelatedDocRow(:final doc) when !doc.isRepeat => Align(
        alignment: AlignmentDirectional.centerStart,
        child: DocStatusBadge(
          status: doc.status,
          deletionMark: doc.deletionMark,
          withTooltip: false,
        ),
      ),
      _ => OverflowText(
        r is RelatedDocRow ? RelatedView.shownAbove : '',
        style: GridStyle.of(context).cellText().merge(_rowStyle(context, r)),
      ),
    },
  );

  /// The style of a row: the form's document is bold, a document marked for
  /// deletion is struck through, a repeat is muted, a group is bold and «ще N…»
  /// is muted.
  TextStyle? _rowStyle(BuildContext context, RelatedRow r) {
    final grid = GridStyle.of(context);
    return switch (r) {
      RelatedGroupRow() => grid.cellText(emphasis: true),
      RelatedMoreRow() => grid.lookText(GridCellLook.muted),
      RelatedDocRow(:final doc) => () {
        final marked = doc.deletionMark ? grid.deletedRowText : null;
        if (doc.isRepeat) {
          return grid.lookText(GridCellLook.muted).merge(marked);
        }
        if (doc.id != widget.panelKey.id) return marked;
        return (marked ?? const TextStyle()).copyWith(
          fontWeight: DsFontWeight.strong,
        );
      }(),
    };
  }

  /// «Зв'язок»: how the document refers to the one above it.
  static String _linkText(RelatedRow r) => switch (r) {
    RelatedDocRow(:final doc) when doc.settlement != null =>
      RelatedView.bySettlement,
    RelatedDocRow(doc: RelatedNode(:final link?)) => link.kind.label,
    _ => '',
  };

  /// The tooltip of «Зв'язок»: the field that holds the link and the other link
  /// kinds of the pair; for «за розрахунками», that the link is calculated.
  static String _linkHint(RelatedRow r) {
    if (r is! RelatedDocRow) return '';
    final doc = r.doc;
    if (doc.settlement != null) return RelatedView.bySettlementHint;
    final link = doc.link;
    if (link == null) return '';
    return [
      if (link.fieldLabel case final f? when f.isNotEmpty) 'Поле «$f»',
      if (link.also.isNotEmpty)
        'Також: ${link.also.map((k) => k.label).join(', ')}',
    ].join('\n');
  }

  /// «Сума»: the total as in the journal; for an invoice, how much of it is
  /// paid; for «за розрахунками», how much of the debt it closed. The server
  /// gives the numbers.
  static String _amountText(RelatedRow r) {
    if (r is! RelatedDocRow) return '';
    final doc = r.doc;
    final cur = doc.currency;
    if (doc.settlement case final closed?) {
      return 'закрито ${Fmt.amountIn(closed, cur)}';
    }
    if (doc.payment case final p?) {
      return 'оплачено ${Fmt.amountIn(p.paid, cur)} '
          'з ${Fmt.amountIn(p.total, cur)}';
    }
    return Fmt.amountIn(doc.total, cur);
  }

  static String _amountHint(RelatedRow r) {
    if (r is! RelatedDocRow) return '';
    final doc = r.doc;
    if (doc.settlement != null && doc.total != null) {
      return 'Сума документа: ${Fmt.amountIn(doc.total, doc.currency)}';
    }
    return '';
  }

  /// Enter, F2 or a double click: a document opens (except the form's own), a
  /// repeat moves the cursor to where the document is first shown, a group
  /// opens or closes, and «ще N…» asks for the next documents (a failed page is
  /// requested again).
  void _activate(RelatedRow r, RelatedRows layout, Set<String> failed) {
    final tree = _tree.currentState;
    switch (r) {
      case RelatedDocRow(:final doc) when doc.isRepeat:
        if (layout.firstShow[doc.id] case final first?) tree?.reveal(first);
      case RelatedDocRow(:final doc):
        if (doc.id == widget.panelKey.id) return;
        // On return, the tree is read again: the opened document may have been
        // marked for deletion, posted or unposted, and its row shows that at
        // once (the key of the tree is this form's revision).
        unawaited(
          pushPage<void>(context, AppRoutes.document(doc.id)).then((_) {
            if (mounted) ref.invalidate(docRelatedProvider(widget.panelKey));
          }),
        );
      case RelatedGroupRow():
        final at = tree?.rows.indexWhere((x) => x.key == r.key) ?? -1;
        if (at >= 0) tree!.toggle(at);
      case final RelatedMoreRow more:
        _askMore(more, again: failed);
    }
  }

  /// «ще N…»: requests the page of documents after those shown; the cursor goes
  /// to the first of them when it arrives ([_moveCursorToPage]).
  void _askMore(RelatedMoreRow more, {required Set<String> again}) {
    final k = RelatedRows.loadedKey(more.doc.id, more.group);
    final asked = _asked[k];
    if (again.contains(k) && asked != null) {
      ref.invalidate(
        docRelatedPageProvider(
          _pageKey(more.doc.id, more.group, asked.offsets.last),
        ),
      );
      return;
    }
    if (asked?.offsets.contains(more.offset) ?? false) return;
    // The documents of the page go under the same parent row as «ще N…»
    // ([RelatedRows]: `<row of the group>/#<group>…`).
    final under = more.key.substring(0, more.key.lastIndexOf('/#'));
    setState(() {
      _asked[k] = (
        node: more.doc.id,
        group: more.group,
        offsets: [...?asked?.offsets, more.offset],
      );
      _cursorTo = (
        page: _pageKey(more.doc.id, more.group, more.offset),
        under: under,
      );
    });
  }

  /// The page that Enter on «ще N…» asked for has arrived: the cursor goes to
  /// its first document, where «ще N…» was.
  void _moveCursorToPage() {
    final to = _cursorTo;
    if (to == null) return;
    final page = ref.watch(docRelatedPageProvider(to.page));
    if (page is! AsyncData<RelatedPage>) return;
    _cursorTo = null;
    final first = page.value.children.firstOrNull;
    if (first == null) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _tree.currentState?.reveal('${to.under}/${first.id}');
    });
  }

  /// «Створити на підставі…» of [doc] (Ins on its row; on a group or «ще N…»,
  /// of the document they are under): the kinds of «⋮» for the form's document,
  /// or the server's kinds (`doc.basedOnOption.list`) for another one; picking
  /// one opens its new document.
  Future<void> _basedOnMenu(RelatedNode doc) async {
    final place = _tree.currentState?.menuPlace() ?? Offset.zero;
    final List<ActionMenuEntry> entries;
    if (doc.id == widget.panelKey.id) {
      entries = widget.basedOnEntries?.call(ref) ?? const [];
    } else {
      final List<BasedOnOption> options;
      try {
        options = await ref.read(apiProvider).docBasedOnOptions(doc.id);
      } on Object catch (e) {
        if (mounted) showErrorSnack(context, e);
        return;
      }
      if (!mounted) return;
      final posted = doc.status == DocStatus.posted;
      entries = [
        for (final o in options)
          ActionMenuEntry(
            id: 'based-on-${o.type}',
            label: o.label,
            hint: o.reason,
            disabledReason: !o.available
                ? o.reason ?? 'Недоступно для цього документа'
                : o.needsPost && !posted
                ? 'Спершу проведіть ${doc.number}'
                : null,
            onPressed: o.available && (posted || !o.needsPost)
                ? () => unawaited(_enterBasedOn(doc, o))
                : null,
          ),
      ];
    }
    if (!mounted) return;
    if (entries.isEmpty) {
      showSnack(context, 'На підставі ${doc.number} нічого не створюється');
      return;
    }
    await showEntryMenu(context, position: place, entries: entries);
  }

  /// The new document of [option] on [doc] opens (`doc.new` with
  /// `basedOn`, as from a target of the assistant); back from it the tree
  /// is read again.
  Future<void> _enterBasedOn(RelatedNode doc, BasedOnOption option) async {
    await pushPage<void>(
      context,
      AppRoutes.newDocument(option.type, basedOn: doc.id),
    );
    if (mounted) ref.invalidate(docRelatedProvider(widget.panelKey));
  }

  /// The tree or the empty tab has appeared: the keyboard that the panel asked
  /// for while it was loading goes into it.
  void _takeScopeKeyboard({required bool empty}) {
    _empty = empty;
    WidgetsBinding.instance.addPostFrameCallback((_) => _onScopeFocus());
  }

  /// A document with no related documents: the text and, if it has «Ввести на
  /// підставі» kinds, a button with them (the same flow as «⋮»).
  Widget _emptyTab() => Consumer(
    builder: (context, ref, _) {
      final entries = widget.basedOnEntries?.call(ref) ?? const [];
      // The kinds arrive after the tree, so the button that appears with them
      // takes the keyboard that the panel asked for.
      if (entries.isNotEmpty) {
        WidgetsBinding.instance.addPostFrameCallback((_) => _onScopeFocus());
      }
      return PanelMessage(
        key: const Key('panel-no-related'),
        text: RelatedView.emptyText,
        action: entries.isEmpty
            ? null
            // The panel's node (Ctrl+Shift+D, «⋮ → Структура
            // підпорядкованості») passes the keyboard to the button; its own
            // key handler here replaces the table's handler that the node had.
            : Focus(
                focusNode: widget.focusNode,
                skipTraversal: true,
                onKeyEvent: (_, _) => KeyEventResult.ignored,
                onFocusChange: (focused) {
                  if (focused) _basedOnFocus.requestFocus();
                },
                child: EntryMenuButton(
                  key: const Key('related-based-on'),
                  id: 'related-based-on',
                  label: RelatedView.basedOnLabel,
                  icon: Icons.call_split,
                  entries: entries,
                  focusNode: _basedOnFocus,
                ),
              ),
      );
    },
  );
}
