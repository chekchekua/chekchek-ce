import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart' hide LoadingIndicator;

import '../../../core/format/decimal.dart';
import '../../../core/format/formatters.dart';
import '../../../core/format/period.dart';
import '../../../core/format/requisites.dart';
import '../../../core/json.dart';
import '../../../core/models/models.dart';
import '../../../core/models/org_profile.dart';
import '../../../core/rpc/rpc_client.dart';
import '../../../core/providers.dart';
import '../../../core/session.dart';
import '../../../core/ui/async_view/async_view.dart';
import '../../../core/ui/ds/ds.dart';
import '../../../core/ui/actions/action_buttons/action_buttons.dart';
import '../../../core/ui/actions/action_menu/action_menu.dart';
import '../../../core/ui/actions/action_target/action_target.dart';
import '../../../core/ui/actions/action_host/action_host.dart';
import '../../../core/ui/actions/app_action.dart';
import '../../../core/ui/actions/app_commands.dart';
import '../../../core/ui/error_view/error_view.dart';
import '../../../core/ui/fields/field_editor/field_editor.dart';
import '../../../core/ui/first_focus.dart';
import '../../../core/ui/form_builder/form_builder.dart';
import '../../../core/ui/form_dialog/form_dialog.dart';
import '../../../core/ui/form_grid/form_grid.dart';
import '../../../core/ui/page_frame/page_frame.dart';
import '../../../core/ui/pickers/pickers.dart';
import '../../../core/validation/iban.dart';
import '../../../core/validation/validation_errors.dart';
import '../../../core/routes.dart';
import '../../bases/base_session.dart';
import '../../catalogs/catalog_item_page/catalog_tables.dart';
import '../setup_api.dart';
import '../setup_fields.dart';
import '../setup_logic.dart';
import '../setup_slots.dart';
import '../setup_start.dart';
import '../setup_tax_options.dart';

part 'balances_step.dart';
part 'balances_tabs.dart';
part 'chart_step.dart';
part 'kind_step.dart';
part 'policy_step.dart';
part 'requisites_step.dart';
part 'start_step.dart';
part 'summary_step.dart';
part 'tax_step.dart';
part 'wizard_fields.dart';
part 'wizard_part_context.dart';
part 'wizard_rows.dart';
part 'wizard_create.dart';
part 'wizard_layout.dart';
part 'wizard_server.dart';

/// The «Нове підприємство» wizard, like «Помічник» in BAS: steps with «Назад» /
/// «Далі». The draft is saved on the server after each step, [autosaveDelay]
/// after the last edit and when the wizard is left (another page, F1), so what
/// is typed on a step survives leaving and returning. The last step calls one
/// atomic `org.create`.
class SetupWizardPage extends ConsumerStatefulWidget {
  const SetupWizardPage({super.key});

  /// An edit is saved in the draft this long after the last one.
  static const autosaveDelay = Duration(milliseconds: 700);

  /// «Залишки» and «Підсумок» ask `setup.preview` this long after the last
  /// edit ([_SetupWizardPageState._askPreview]).
  static const previewDelay = Duration(milliseconds: 400);

  /// A `setup.preview` with no response for this long counts as a failure that
  /// the wizard reports, not an endless wait.
  static const previewTimeout = Duration(seconds: 30);

  @override
  ConsumerState<SetupWizardPage> createState() => _SetupWizardPageState();
}

class _SetupWizardPageState extends ConsumerState<SetupWizardPage> {
  /// The least height of the «Реквізити» tables: a header and a few rows of the
  /// grid with its tabs.
  static const _tablesMinHeight = 260.0;

  /// The fields of «Реквізити» above the tables.
  final _requisitesScroll = ScrollController();

  SetupDraft? _draft;
  Object? _loadError;
  int _index = 0;
  bool _restored = false;
  StepCheck? _check;
  List<String> _serverErrors = const [];

  /// Messages of the last failed `org.create` under the fields that own
  /// them ([setupFieldOfPath]): `requisites.code`, `bankAccounts[1].iban`,
  /// `balances.cash.<uid>.account`. A field loses its message once edited.
  Map<String, String> _fieldErrors = const {};
  final _tablesKey = GlobalKey<CatalogTablesPanelState>();
  int _bankUid = 0;
  int _uid = 0;

  /// Short name last derived from the full name: replaced while the user
  /// has not edited it.
  String? _autoShort;

  /// The composition of the statements last proposed by the category:
  /// replaced while the user has not chosen another one.
  String? _autoFramework;

  /// The draft's API, kept for [dispose] (there is no `ref` there).
  late final SetupApi _api;

  /// The timer that saves unsaved edits; if the wizard is left before it fires,
  /// [dispose] saves them.
  Timer? _autosave;
  bool _dirty = false;

  /// The fields and buttons of the step (not the list of steps).
  final _panelFocus = FocusNode(
    debugLabel: 'setup-panel',
    canRequestFocus: false,
    skipTraversal: true,
  );

  /// The rows of each tab of «Залишки»: Ins anywhere on the step adds a
  /// row to the open tab ([_addBalanceRow]).
  final _rowsKeys = <BalanceTab, GlobalKey<DsFieldRowsState>>{};

  /// The tabs of «Залишки» while the step is shown.
  TabController? _balanceTabsController;

  /// The step fields: the first of them gets the focus when a step opens.
  final _stepFocus = FocusNode(
    debugLabel: 'setup-step',
    canRequestFocus: false,
    skipTraversal: true,
  );

  /// «Далі» / «Створити»: the focus of a step without fields («Підсумок»).
  final _primaryFocus = FocusNode(
    debugLabel: 'setup-primary',
    canRequestFocus: false,
    skipTraversal: true,
  );

  /// The `setup.preview` response for the draft [_previewOf]: from it
  /// «Підсумок», the check of 00 on «Залишки» and the values under the rows
  /// show the entries, the balance and the hryvnias the server would post; the
  /// client computes none of them. `null` if not asked yet or rejected
  /// ([_previewRefusal]).
  SetupResult? _preview;

  /// The refusal of the last `setup.preview`: an error of a field of the
  /// draft, as `org.create` would refuse it.
  RpcException? _previewRefusal;

  /// The failure of the last `setup.preview` that is not a refusal of a
  /// field (no answer in [SetupWizardPage.previewTimeout], the connection):
  /// its words.
  String? _previewFailure;

  /// The draft the preview answered ([_draftKey]).
  String? _previewOf;

  /// What the last preview response said about the check of 00 for the kind of
  /// draft it answered ([SetupResult.balanceClosedTo]). It is kept through a
  /// rejection or a failure, so the check does not come and go; `null` if there
  /// is no response yet.
  ({OrgKind kind, String? closedTo})? _balanceRule;
  Timer? _previewTimer;
  int _previewSeq = 0;

  /// The draft and the params `setup.profileDefault.get` was asked for
  /// ([_askDefaults]).
  String? _defaultsAsked;

  /// Whether the profile flags are still to be filled by the kind: a new draft
  /// has none (the client keeps no typical flag) and a new kind («Вид
  /// суб'єкта») clears them; the kind's typical ones
  /// (`setup.profileDefault.get`) fill the blank ones when they arrive. A saved
  /// draft keeps its own.
  bool _profileOfNewKind = true;

  /// The accounts of «Капітал і інше» and «Податки» once fetched
  /// ([_askBalanceTables]); a draft loaded later gets them immediately.
  SetupBalanceTables? _balanceTables;
  bool _balanceTablesAsked = false;

  /// The draft, the kind, the date and the state registration date that the tax
  /// options were asked for ([_askTaxOptions]).
  String? _taxOptionsAsked;

  /// The items of the code catalogs used in the rows of «Залишки» (`currency`,
  /// `country`), by their codes in upper case (`_askCodes`).
  final _codeItems = <String, Map<String, CatalogItem>>{};

  /// The catalogs of [_codeItems] already requested.
  final _codesAsked = <String>{};

  @override
  void initState() {
    super.initState();
    _api = ref.read(setupApiProvider);
    unawaited(_load());
  }

  @override
  void dispose() {
    _autosave?.cancel();
    _previewTimer?.cancel();
    // Left with unsaved edits (F1, another section): they are saved to the
    // draft now, as the wizard promises «Чернетка зберігається».
    if (_dirty && _draft != null) {
      d.set('step', '$_index');
      unawaited(_api.saveDraft(d).catchError((Object _) {}));
    }
    _requisitesScroll.dispose();
    _panelFocus.dispose();
    _stepFocus.dispose();
    _primaryFocus.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final saved = await _api.loadDraft();
      if (!mounted) return;
      final company = ref.read(setupStartProvider.notifier).take();
      setState(() {
        _draft = saved ?? _newDraft(company);
        _restored = saved != null;
        // A new draft takes the server's profile flags; a saved one keeps its
        // own.
        _profileOfNewKind = saved == null;
        final steps = setupStepsOf(_draft!);
        _index = (int.tryParse(_draft!.str('step')) ?? 0).clamp(
          0,
          steps.length - 1,
        );
        for (final r in bankRows(_draft!)) {
          final id = int.tryParse('${r['uid']}'.replaceAll('b', '')) ?? 0;
          if (id > _bankUid) _bankUid = id;
        }
        for (final tab in allBalanceTabs(_draft!)) {
          for (final r in _draft!.rows('balances.${tab.name}')) {
            final id = int.tryParse('${r['uid']}') ?? 0;
            if (id > _uid) _uid = id;
          }
        }
      });
      _focusStep();
      // A draft restored on «Залишки» or «Підсумок» shows the server's preview.
      _askPreview(now: true);
      // A draft saved with the names of the chosen КВЕД only.
      unawaited(_resolveActivityCodes());
    } on Object catch (e) {
      if (mounted) setState(() => _loadError = e);
    }
  }

  /// A new draft; given [company] (the name typed when its database was
  /// created), its names and its type are already filled in ([companyOfName]).
  SetupDraft _newDraft(String? company) {
    final draft = SetupDraft(_api.parts);
    if (company == null) return draft;
    final start = companyOfName(company);
    draft
      ..set('requisites.fullName', start.fullName)
      ..set('requisites.shortName', start.shortName);
    if (start.legalForm case final form?) draft.set('legalForm', form);
    // The short name follows the full one until someone types their own.
    if (shortNameOf(start.fullName) == start.shortName) {
      _autoShort = start.shortName;
    }
    return draft;
  }

  SetupDraft get d => _draft!;
  List<SetupStep> get _steps => setupStepsOf(d);
  SetupStep get _step => _steps[_index.clamp(0, _steps.length - 1)];

  /// A change that is not an answer of the accountant (the VAT rate the
  /// server gave): the step is drawn again, the draft is not saved.
  void _rebuild(VoidCallback change) => setState(change);

  /// Runs after an answer of the draft changes: the dependent answers follow
  /// ([SetupDraft.normalize]) and the draft is saved. With [normalize] `false`
  /// they do not follow: that is for the server's typical values and options,
  /// which change nothing else in the draft.
  void _changed([String? field, bool normalize = true]) {
    setState(() {
      if (normalize) d.normalize();
      _check = null;
      if (field != null && _fieldErrors.containsKey(field)) {
        _fieldErrors = {..._fieldErrors}..remove(field);
      }
    });
    _dirty = true;
    _autosave?.cancel();
    _autosave = Timer(SetupWizardPage.autosaveDelay, () => unawaited(_save()));
    _askPreview();
  }

  /// The IBANs whose bank has already been asked ([_resolveBankNames]).
  final _askedIbans = <String>{};

  Future<void> _save() async {
    _autosave?.cancel();
    _dirty = false;
    d.set('step', '$_index');
    try {
      await _api.saveDraft(d);
    } on Object catch (e) {
      if (mounted) showErrorSnack(context, e);
    }
  }

  Future<void> _goTo(int index) async {
    if (index == _index) return;
    if (index > _index) {
      // Forward only through valid steps.
      for (var i = _index; i < index; i++) {
        final c = checkStep(_steps[i], d);
        if (!c.ok) {
          setState(() {
            _index = i;
            _check = c;
          });
          return;
        }
      }
    }
    setState(() {
      _index = index;
      _check = null;
      _serverErrors = const [];
      _fieldErrors = const {};
    });
    _focusStep();
    _askPreview(now: true);
    await _save();
  }

  /// Ins on «Залишки» (on the tab bar, a note or «Далі», as well as in the
  /// rows, which handle it themselves) adds a row to the open tab, as the hint
  /// «Додати рядок (Ins)» says.
  void _addBalanceRow() {
    final tabs = _balanceTabs;
    final at = _balanceTabsController?.index ?? 0;
    if (at < 0 || at >= tabs.length) return;
    _rowsKeys[tabs[at]]?.currentState?.add();
  }

  /// After the frame that builds the step, its first field gets focus: the
  /// chosen kind of «Вид суб'єкта», the month of «Дата початку обліку», the tab
  /// strip of «Залишки» (Ins adds a row to the open tab at once, ← / → switch
  /// the tabs, Tab goes into the tab). This happens when the wizard opens and
  /// after every move to another step: a click on a step, «Далі» or «Назад»
  /// pressed with the mouse, Enter or Space, Ctrl+Enter in a field or on a
  /// button (otherwise the first Tab would go to the header of the shell, and
  /// Ctrl+Enter on «Далі» would leave focus on a page node, 18 Tabs from the
  /// first field).
  ///
  /// A step without fields («Підсумок») starts on its main button «Створити»:
  /// Enter and Ctrl+Enter create, and the first Tab goes to «Назад», not to
  /// «Почати спочатку» of the header. The button is disabled while «Далі» is
  /// still saving the draft (with a real server that takes longer than the
  /// frame that shows the step) and cannot take focus then: it gets focus once
  /// it is enabled again, unless the user has moved focus meanwhile (otherwise
  /// focus would stay nowhere and the first Ctrl+Enter would not create).
  void _focusStep() {
    final step = _index;
    var waiting = false;
    void focus(Duration _) {
      if (!mounted || _index != step) return;
      final primary = FocusManager.instance.primaryFocus;
      final held =
          primary != null &&
          primary.context != null &&
          primary.context!.mounted;
      // If focus went to a control while the step waited for its button, the
      // user's choice stays.
      if (waiting &&
          held &&
          primary is! FocusScopeNode &&
          primary.canRequestFocus &&
          !primary.skipTraversal) {
        return;
      }
      final first =
          firstTraversalNode(_stepFocus) ??
          _primaryFocus.traversalDescendants.firstOrNull;
      if (first != null) {
        first.requestFocus();
        return;
      }
      waiting = true;
      WidgetsBinding.instance.addPostFrameCallback(focus);
    }

    WidgetsBinding.instance.addPostFrameCallback(focus);
  }

  Future<void> _next() async {
    final c = checkStep(_step, d);
    if (!c.ok) {
      setState(() => _check = c);
      return;
    }
    // «Залишки» move on when the server accepts the draft: its error is the one
    // `org.create` would give, and the wizard stays on the step of the field,
    // with focus on it.
    if (_step == SetupStep.balances && await _runPreview() == null) {
      if (!mounted) return;
      if (_previewRefusal case final refusal?) {
        _showRefusal(refusal, preview: true);
        return;
      }
    }
    if (!mounted) return;
    await _goTo(_index + 1);
  }

  /// «Почати спочатку»: clears the answers (the action has asked first).
  Future<void> _startOver() async {
    _autosave?.cancel();
    _dirty = false;
    setState(() {
      _draft = SetupDraft(_api.parts);
      _index = 0;
      _restored = false;
      _profileOfNewKind = true;
      _check = null;
    });
    await _api.clearDraft();
  }

  static String shortNameOf(String full) {
    var s = full.trim();
    const forms = {
      'товариство з обмеженою відповідальністю': 'ТОВ',
      'приватне підприємство': 'ПП',
      'приватне акціонерне товариство': 'ПрАТ',
      'акціонерне товариство': 'АТ',
      'фізична особа — підприємець': 'ФОП',
      'фізична особа-підприємець': 'ФОП',
      'фізична особа - підприємець': 'ФОП',
    };
    for (final e in forms.entries) {
      final i = s.toLowerCase().indexOf(e.key);
      if (i >= 0) {
        s = s.replaceRange(i, i + e.key.length, e.value);
        break;
      }
    }
    return s.length > 150 ? s.substring(0, 150) : s;
  }

  @override
  Widget build(BuildContext context) {
    // The metadata that the steps and the result read (the fields of a party of
    // «Залишки», the names of the created objects) is loaded from the start,
    // not when a step first asks: otherwise a row that gained its fields after
    // an `org.create` error would lose the cursor, and the result would name
    // the objects without their types. The accounting policy options too, so
    // the step «Облікова політика» opens with focus on its first option, not on
    // a field below them.
    ref
      ..watch(documentTypesProvider)
      ..watch(policyOptionsProvider);
    final catalogTypes = ref.watch(catalogTypesProvider).value;
    if (_loadError != null) {
      return PageFrame(
        title: 'Нова організація',
        child: ErrorPanel(
          error: _loadError!,
          onRetry: () {
            setState(() => _loadError = null);
            unawaited(_load());
          },
        ),
      );
    }
    if (_draft == null) return const LoadingIndicator();
    // The card `organization` words the requisites for the kind of the draft.
    d.organizationType = catalogTypes
        ?.where((t) => t.code == 'organization')
        .firstOrNull;
    _askTaxOptions();
    _askDefaults();
    _askBalanceTables();
    final theme = Theme.of(context);
    final steps = _steps;
    final last = _index == steps.length - 1;
    final check = _check;
    final phone = DsBreakpoint.isPhone(MediaQuery.sizeOf(context).width);
    return ActionHost(
      actions: _actions(last: last),
      child: PageFrame(
        title: 'Нова організація',
        subtitle: 'Крок ${_index + 1} з ${steps.length}: ${_step.label}',
        actions: const [
          // «⋮» of the host is for the actions that no button shows («Додати
          // рядок» has its own): there are none, so it takes no space.
          Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              ActionButtons(only: ['startOver']),
              ActionMoreButton(),
            ],
          ),
        ],
        child: phone
            ? Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  _stepStrip(steps),
                  const Divider(height: 1),
                  Expanded(child: _panel(theme, check, phone: true)),
                ],
              )
            : Row(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  SizedBox(width: 240, child: _stepList(steps)),
                  const VerticalDivider(width: 1),
                  Expanded(child: _panel(theme, check)),
                ],
              ),
      ),
    );
  }
}
