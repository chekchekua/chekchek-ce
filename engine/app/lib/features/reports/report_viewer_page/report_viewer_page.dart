import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart' hide LoadingIndicator;

import '../../../core/diagnostics/client_diagnostics.dart';
import '../../../core/diagnostics/page_context_state.dart';
import '../../../core/format/file_format.dart';
import '../../../core/json.dart';
import '../../../core/models/models.dart';
import '../../../core/models/report_variant.dart';
import '../../../core/modules/active_modules.dart';
import '../../../core/providers.dart';
import '../../../core/rpc/rpc_client.dart';
import '../../../core/session.dart';
import '../../../core/ui/actions/action_buttons/action_buttons.dart';
import '../../../core/ui/actions/action_menu/action_menu.dart';
import '../../../core/ui/actions/action_target/action_target.dart';
import '../../../core/ui/actions/back_menu_anchor/back_menu_anchor.dart';
import '../../../core/ui/actions/action_host/action_host.dart';
import '../../../core/ui/actions/app_action.dart';
import '../../../core/ui/actions/app_commands.dart';
import '../../../core/ui/app_dialog/app_dialog.dart';
import '../../../core/ui/async_view/async_view.dart';
import '../../../core/ui/ds/ds.dart';
import '../../../core/ui/error_view/error_view.dart';
import '../../../core/ui/form_builder/form_builder.dart';
import '../../../core/ui/file_saver.dart';
import '../../../core/ui/grid_sort.dart';
import '../../../core/ui/page_frame/page_frame.dart';
import '../../../core/ui/pickers/pickers.dart' show documentDisplay;
import '../../../core/ui_prefs.dart';
import '../../../core/routes.dart';
import '../../analytics/analytics_api.dart' show analyticTypesProvider;
import '../../../core/print/print_actions.dart';
import '../../../core/print/print_button.dart';
import '../param_variants.dart';
import '../../../core/ui/report/report_logic.dart';
import '../report_params.dart';
import '../report_prefs.dart';
import 'report_print.dart';
import '../report_slots.dart';
import '../../../core/ui/report/report_table/report_table.dart';
import '../report_variants.dart';
import '../report_xlsx.dart';
import '../../../core/ui/table_selection/table_selection.dart'
    show TableCopyLabels;
import '../variants_api.dart';
import 'report_visits.dart';

part 'report_viewer_bar.dart';
part 'report_viewer_output.dart';
part 'report_viewer_params.dart';
part 'report_viewer_result.dart';

/// One level of the drill-down navigation stack.
class ReportFrame {
  ReportFrame({required this.code, required this.params});

  final String code;
  JsonMap params;
  ReportResult? result;
  Object? error;
  bool loading = false;

  /// How long the last forming took; `null`: not formed on this page.
  Duration? took;
  Set<String> collapsed = {};

  /// Number of the last `choice.links.calculate` request; older answers are dropped.
  int linkSeq = 0;

  /// The parameters changed whose links are not applied yet: an answer that a
  /// newer change overtook is dropped, so its parameters go with the next
  /// request.
  final Set<String> unlinked = {};

  /// `name=value` pairs of references whose missing name has already been
  /// requested (see `_ensureReprs`), so a failed lookup is not repeated.
  final Set<String> reprAsked = {};

  String title(ReportMeta? meta) =>
      result?.title.isNotEmpty == true ? result!.title : (meta?.label ?? code);
}

/// Generic report viewer: parameter form from `ReportMeta.params`,
/// hierarchical result, drill-down stack with breadcrumbs, CSV export,
/// favourites, saved parameter variants, PDF print forms rendered by the
/// server (Ctrl+P) and a quick on-screen print layout.
class ReportViewerPage extends ConsumerWidget {
  const ReportViewerPage({
    super.key,
    required this.code,
    this.query = const {},
  });

  final String code;

  /// Parameters from the URL (`?account=281&run=1`).
  final Map<String, String> query;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final reports = ref.watch(reportsMetaProvider);
    final org = ref.watch(activeOrganizationProvider);
    if (org.isLoading && !org.hasValue) return const LoadingIndicator();
    return AsyncView<List<ReportMeta>>(
      value: reports,
      onRetry: () => ref.invalidate(reportsMetaProvider),
      data: (all) {
        final meta = all.where((r) => r.code == code).firstOrNull;
        if (meta == null) {
          return PageFrame(
            title: 'Звіт не знайдено',
            child: EmptyState(message: 'Сервер не містить звіту «$code»'),
          );
        }
        final variantId = query['variant'];
        final extensions = reportExtensionsOf(
          ref.watch(activeModulesProvider),
          code,
        );
        if (extensions.variantForms && variantId != null) {
          return _VariantViewer(
            meta: meta,
            all: all,
            variantId: variantId,
            query: query,
          );
        }
        return ReportViewer(
          key: ValueKey('$code?$query'),
          address: '$code?$query',
          rootMeta: meta,
          allReports: all,
          initialParams: initialReportParams(
            meta,
            org: org.value?.id,
            orgName: org.value?.name,
            period: ref.read(workingPeriodProvider),
            query: query,
          ),
          autorun: query['run'] == '1',
          applyDefaultVariant: query.isEmpty,
        );
      },
    );
  }
}

/// A saved variant of a report whose variants bring their own form
/// ([ReportExtension.variantForms], the report builder: `<code> {variant}`):
/// the parameter form is the variant's own (`report.variant.get().params`:
/// period and quick filters), the title is its name.
class _VariantViewer extends ConsumerWidget {
  const _VariantViewer({
    required this.meta,
    required this.all,
    required this.variantId,
    required this.query,
  });

  final ReportMeta meta;
  final List<ReportMeta> all;
  final String variantId;
  final Map<String, String> query;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final variant = ref.watch(variantProvider(variantId));
    final org = ref.watch(activeOrganizationProvider);
    return AsyncView<VariantFull>(
      value: variant,
      onRetry: () => ref.invalidate(variantProvider(variantId)),
      data: (v) {
        final root = ReportMeta(
          code: meta.code,
          label: v.info.name,
          module: meta.module,
          params: v.params,
          printForms: meta.printForms,
          sortable: meta.sortable,
        );
        return ReportViewer(
          key: ValueKey('${meta.code}?$query'),
          address: '${meta.code}?$query',
          rootMeta: meta,
          allReports: all,
          paramsOverride: v.params,
          variant: v.info,
          initialParams: {
            ...initialReportParams(
              root,
              org: org.value?.id,
              orgName: org.value?.name,
              period: ref.read(workingPeriodProvider),
              query: query,
            ),
            'variant': variantId,
          },
          autorun: query['run'] == '1',
        );
      },
    );
  }
}

class ReportViewer extends ConsumerStatefulWidget {
  const ReportViewer({
    super.key,
    required this.address,
    required this.rootMeta,
    required this.allReports,
    required this.initialParams,
    this.autorun = false,
    this.paramsOverride,
    this.variant,
    this.applyDefaultVariant = false,
  });

  /// The report and the parameters of its URL: under it the visit is kept
  /// ([ReportVisits]).
  final String address;

  /// Opened without parameters: the user's default variant applies.
  final bool applyDefaultVariant;

  final ReportMeta rootMeta;
  final List<ReportMeta> allReports;
  final JsonMap initialParams;
  final bool autorun;

  /// Parameters for the root report's form, replacing `ReportMeta.params` (for
  /// a variant with its own form: its period and quick filters).
  final List<FieldMeta>? paramsOverride;

  /// The saved variant the root report shows (a report with
  /// [ReportExtension.variantForms]).
  final VariantInfo? variant;

  @override
  ConsumerState<ReportViewer> createState() => _ReportViewerState();
}

class _ReportViewerState extends ConsumerState<ReportViewer>
    with PrintingState<ReportViewer>, PageContextState<ReportViewer> {
  late final List<ReportFrame> _stack = [
    ReportFrame(code: widget.rootMeta.code, params: {...widget.initialParams}),
  ];
  bool _showParams = true;

  /// Keyboard focus of the result table: it receives the focus whenever a
  /// result is shown (after forming, drill-down and going back), so that
  /// arrows and Enter work without a mouse click.
  final _tableFocus = FocusNode(debugLabel: 'report-table');

  /// Bumped when the parameters are replaced as a whole (a variant is applied),
  /// so the form is rebuilt from the new values (otherwise a focused editor
  /// keeps what is typed in it).
  int _paramsGeneration = 0;

  ReportFrame get _frame => _stack.last;

  /// Rebuilds after [change]; the parts of the page call it ([setState] is for
  /// the class itself).
  void _update(VoidCallback change) => setState(change);

  /// `ui.prefs` key of report [code]'s sort order.
  static String _sortPref(String code) => UiPrefKeys.sort('report.$code');

  /// The order of the report [code] as the user left it; `null` for a
  /// report that is not sortable (`ReportMeta.sortable == false`).
  GridSort? _sortOf(String code) {
    if (!(_meta(code)?.sortable ?? true)) return null;
    return GridSort.fromJson(
      ref.read(layoutPrefsProvider.notifier).get(_sortPref(code)),
    );
  }

  void _setSort(String code, GridSort? sort) => ref
      .read(layoutPrefsProvider.notifier)
      .set(_sortPref(code), sort?.toJson());

  ReportMeta? _meta(String code) {
    final meta = widget.allReports.where((r) => r.code == code).firstOrNull;
    final override = widget.paramsOverride;
    if (meta == null || override == null || code != widget.rootMeta.code) {
      return meta;
    }
    return ReportMeta(
      code: meta.code,
      label: widget.variant?.name ?? meta.label,
      module: meta.module,
      params: override,
      printForms: meta.printForms,
      sortable: meta.sortable,
    );
  }

  late final ReportVisits _visits = ref.read(reportVisitsProvider);

  @override
  void initState() {
    super.initState();
    if (_visits.of(widget.address, widget.initialParams) case final visit?) {
      // Back in a report formed in this session: as it was left.
      _stack
        ..clear()
        ..addAll([
          for (final l in visit.levels)
            ReportFrame(code: l.code, params: {...l.params}),
        ]);
      if (visit.quick || widget.autorun) unawaited(_run());
      return;
    }
    if (widget.autorun) unawaited(_run());
    if (widget.applyDefaultVariant && widget.variant == null) {
      unawaited(_applyDefault());
    }
  }

  /// Keeps the levels formed so far for the way back ([ReportVisits]).
  void _keepVisit() => _visits.keep(
    widget.address,
    ReportVisit(
      opened: widget.initialParams,
      levels: [
        for (final f in _stack) (code: f.code, params: {...f.params}),
      ],
      quick: (_frame.took ?? Duration.zero) <= ReportVisit.quickTime,
    ),
  );

  /// The session's organization arrived or changed after the viewer was built
  /// (a reconnect after a server restart, a reload while the organization list
  /// loads, the organization switcher). The root report takes it, with its
  /// name, unless the user chose another organization in the form. Without
  /// this, the «Організація» field would stay empty while the report is formed
  /// for the session's organization.
  @override
  void didUpdateWidget(ReportViewer old) {
    super.didUpdateWidget(old);
    const key = 'org', repr = r'org$';
    final org = widget.initialParams[key];
    final name = widget.initialParams[repr];
    if (org == null) return;
    final root = _stack.first;
    final current = root.params[key];
    final wasSession = current == null || current == old.initialParams[key];
    if (!wasSession) return;
    final renamed =
        current == org &&
        (root.params[repr]?.toString() ?? '').isEmpty &&
        name != null;
    if (current == org && !renamed) return;
    setState(() {
      if (current != null && current != org) {
        // Another organization: the result and the drill-downs of the
        // previous one go away; the report is formed again.
        _stack.removeRange(1, _stack.length);
        root.result = null;
        root.error = null;
      }
      root.params[key] = org;
      if (name != null) {
        root.params[repr] = name;
      } else {
        root.params.remove(repr);
      }
    });
  }

  /// The report and its parameters: for a bug report and the screen context
  /// of the modules.
  @override
  PageContext get pageContext {
    final frame = _frame;
    return PageContext(
      kind: 'report',
      title: _meta(frame.code)?.label ?? frame.code,
      data: {
        'code': frame.code,
        'params': frame.params,
        'drillDepth': _stack.length - 1,
        'formed': frame.result != null,
        if (frame.error case final error?) 'error': describeError(error),
      },
    );
  }

  @override
  void dispose() {
    _tableFocus.dispose();
    super.dispose();
  }

  /// Moves the focus to the result table once it is laid out.
  void _focusTable() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && _frame.result != null) _tableFocus.requestFocus();
    });
  }

  /// A phone, upright or sideways (the window of a phone,
  /// `CompactWindow`, as of the forms).
  bool get _phoneWindow => CompactWindow.of(context);

  Future<void> _run([ReportFrame? target]) async {
    final frame = target ?? _frame;
    setState(() {
      frame.loading = true;
      frame.error = null;
    });
    final time = Stopwatch()..start();
    try {
      final params = {
        for (final e in frame.params.entries)
          if (!e.key.endsWith(r'$')) e.key: e.value,
      };
      final result = await ref.read(apiProvider).reportRun(frame.code, params);
      if (!mounted) return;
      setState(() {
        frame.result = result;
        frame.loading = false;
        frame.took = time.elapsed;
        frame.collapsed = {};
        // On a phone, upright or sideways, the formed report takes the screen
        // and the parameters collapse.
        if (_phoneWindow) _showParams = false;
      });
      if (identical(frame, _frame)) {
        _keepVisit();
        _focusTable();
      }
    } on Object catch (e) {
      if (!mounted) return;
      setState(() {
        frame.error = e;
        frame.loading = false;
      });
    }
  }

  // --- printing ------------------------------------------------------------

  void _back() {
    if (_stack.length > 1) {
      _popTo(_stack.length - 2);
    } else if (context.canPop()) {
      context.pop();
    } else {
      context.go(AppRoutes.reports);
    }
  }

  @override
  Widget build(BuildContext context) {
    final frame = _frame;
    final meta = _meta(frame.code);
    final result = frame.result;
    final buttons = _buttons();
    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.f5): () => unawaited(_run()),
        const SingleActivator(LogicalKeyboardKey.backspace, alt: true): _back,
        const SingleActivator(LogicalKeyboardKey.arrowLeft, alt: true): _back,
        const SingleActivator(LogicalKeyboardKey.escape): _back,
        PrintButton.shortcut: () {
          if (_frame.result != null) unawaited(_printPdf());
        },
        // The web: the default PDF form saved as a file under its name (the
        // menu «Друк ▾» has the entry).
        if (offerPdfSave) PrintButton.saveShortcut: _savePdf,
        for (final b in buttons) ?b.shortcut: b.run,
      },
      child: ActionHost(
        actions: _actions(frame),
        child: Focus(
          autofocus: true,
          child: PageFrame(
            title: meta?.label ?? frame.code,
            // A parameter form: Tab moves through the parameters, then the
            // table and «Сформувати»; the bar has its own keys. After a choice
            // in the last parameter, focus stays on the page (the table or
            // «Сформувати»), not past its end.
            fieldsFirst: true,
            subtitle: result?.subtitle.isNotEmpty == true
                ? result!.subtitle
                : null,
            // «←» of the frame: back through the drill-down first, then to
            // the page under the report or the list of reports.
            onBack: _back,
            actions: DsBreakpoint.isPhone(MediaQuery.sizeOf(context).width)
                ? _phoneBar(frame, meta, buttons)
                : _bar(frame, meta, buttons),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (_stack.length > 1) _breadcrumbs(context),
                if (_showParams && meta != null && meta.params.isNotEmpty)
                  _paramsForm(context, frame, meta),
                BusyBar(busy: frame.loading),
                Expanded(child: _resultView(context, frame)),
              ],
            ),
          ),
        ),
      ),
    );
  }

  /// The padding around a report table.
  static const _tablePadding = EdgeInsets.fromLTRB(12, 4, 12, 12);
}
