import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart' hide LoadingIndicator;

import '../../../core/models/meta.dart';
import '../../../core/providers.dart';
import '../../../core/rpc/rpc_exception.dart';
import '../../../core/ui/actions/action_buttons/action_buttons.dart';
import '../../../core/ui/actions/action_host/action_host.dart';
import '../../../core/ui/actions/action_menu/action_menu.dart';
import '../../../core/ui/actions/action_target/action_target.dart';
import '../../../core/ui/actions/app_action.dart';
import '../../../core/ui/actions/app_commands.dart';
import '../../../core/ui/async_view/async_view.dart';
import '../../../core/ui/ds/ds.dart';
import '../../../core/ui/error_view/error_view.dart';
import '../../../core/ui/first_focus.dart';
import '../../../core/ui/form_builder/form_builder.dart';
import '../../../core/ui/tab_order.dart';
import '../../../core/ui/unsaved_guard/unsaved_guard.dart';
import '../../../core/validation/form_validation.dart';
import '../../../core/validation/validation_errors.dart';
import '../../../core/routes.dart';
import '../../auth/auth_api.dart';
import '../../auth/auth_controller.dart';
import '../../auth/new_password.dart';
import '../../auth/server_admin.dart';
import '../../auth/server_password_dialog/server_password_dialog.dart';
import '../../setup/setup_api.dart';
import '../../setup/setup_start.dart';
import '../base_dialogs/base_dialogs.dart';
import '../base_period.dart';
import '../base_session.dart';
import '../bases_api.dart';
import '../demo_fill.dart';
import 'first_run_choices.dart';
import 'first_run_fields.dart';
import 'first_run_frame.dart';
import 'first_run_making.dart';

export 'first_run_frame.dart' show FirstRunFrame;

part 'first_run_checks.dart';
part 'first_run_create.dart';
part 'first_run_steps.dart';

/// Where the ready-made company goes.
enum FirstRunTarget {
  /// A new database is created and opened (`infobase.create`).
  newBase,

  /// The open database has no organization yet (a new or reset database), so it
  /// is filled in place (`demo.seed`).
  currentBase,
}

/// A step of [FirstRunWizard]: one question, one screen.
enum FirstRunStep {
  /// «Пароль адміністратора програми»: only while the server has none, or
  /// has one this client does not hold.
  admin,

  /// «З чого почнемо?»: a ready-made company or one's own.
  start,

  /// «Яка компанія ближча до вашої?».
  demo,

  /// «Як називається ваша компанія?».
  own,

  /// «Хто працюватиме в базі?»: the first user of the new database.
  user,
}

/// What the step [FirstRunStep.admin] asks.
enum _AdminTask {
  /// Nothing: the password is already held, or this server asks for none.
  none,

  /// The first password of the program (the first start on this computer).
  first,

  /// The password set before.
  enter,
}

const _adminPassword = FieldMeta(
  name: 'adminPassword',
  label: 'Пароль адміністратора програми',
  kind: FieldKind.string,
  masked: true,
  hint: 'Щонайменше $minPasswordLength символів',
);

const _adminRepeat = FieldMeta(
  name: 'adminRepeat',
  label: 'Ще раз той самий пароль',
  kind: FieldKind.string,
  masked: true,
);

/// An existing password: its length is not checked here.
const _adminEnter = FieldMeta(
  name: 'adminPassword',
  label: 'Пароль адміністратора програми',
  kind: FieldKind.string,
  masked: true,
);

const _company = FieldMeta(
  name: 'company',
  label: 'Назва компанії',
  kind: FieldKind.string,
  hint: 'Наприклад: ТОВ «Сонях» або ФОП Коваль О. І.',
);

/// «Назва бази» of a ready company, under «Більше налаштувань».
const _baseName = FieldMeta(
  name: 'baseName',
  label: 'Назва бази',
  kind: FieldKind.string,
);

/// [_baseName] with the template's suggested name as its hint, which is what an
/// empty field gives.
FieldMeta _baseNameWithHint(String? suggested) => FieldMeta(
  name: _baseName.name,
  label: _baseName.label,
  kind: _baseName.kind,
  hint: suggested,
);

const _userName = FieldMeta(
  name: 'name',
  label: 'Ваше ім\'я',
  kind: FieldKind.string,
  hint: 'Наприклад: Олена Коваль',
);

const _userPassword = FieldMeta(
  name: 'password',
  label: 'Ваш пароль для входу',
  kind: FieldKind.string,
  masked: true,
  hint: 'Щонайменше $minPasswordLength символів',
);

/// The first start and every later new database, step by step:
/// [the password of the program administrator] → a ready-made company or one's
/// own → which one → who works in it → the database is created and opened,
/// without a second sign-in. One question per screen; «Назад» loses nothing;
/// the main button is in the same place on the same card at every step
/// ([FirstRunFrame]).
///
/// The same steps are reached from an empty registry, from «Створити базу…» of
/// «Керування базами» and from a database that cannot be opened. In an open
/// database without an organization ([FirstRunTarget.currentBase]) there are
/// two steps: a ready-made company fills the database, one's own goes to «Нова
/// організація».
///
/// Nothing is written before the last step: the administrator password typed at
/// the first start is set on the server together with the first database, so a
/// wizard closed halfway leaves the program as it was, and nobody finds it
/// locked by a password they do not remember. Passwords are kept only in the
/// memory of the wizard.
class FirstRunWizard extends ConsumerStatefulWidget {
  const FirstRunWizard({
    super.key,
    required this.target,
    this.dataDir,
    this.name,
    this.onBack,
    this.frameActions = const [],
    this.reports = false,
  });

  final FirstRunTarget target;

  /// Where the databases are kept, for the step of the choice.
  final String? dataDir;

  /// «Нова база» before the counter of the steps; `null`: the first start.
  final String? name;

  /// «Назад» of the first step: to where the wizard was opened from (the list
  /// of the databases, the login form); `null`: there is nowhere to go back to
  /// (the first start).
  final VoidCallback? onBack;

  /// Icon buttons of the frame (a report of a problem).
  final List<Widget> frameActions;

  /// Whether one of [frameActions] reports a problem; if so, a failure message
  /// names it.
  final bool reports;

  @override
  ConsumerState<FirstRunWizard> createState() => _FirstRunWizardState();
}

/// The program on somebody's computer (`ledgerd app`), not a server.
final _onOwnComputer = systemInfoProvider.select(
  (i) => i.value?.isAppMode ?? false,
);

class _FirstRunWizardState extends ConsumerState<FirstRunWizard> {
  _AdminTask _admin = _AdminTask.none;
  FirstRunStep? _step;

  /// The path chosen at [FirstRunStep.start]. Until one is chosen, Enter takes
  /// the ready-made company for the first database, and one's own for later
  /// ones and for an open one (it was created empty for that). Both paths are
  /// equally long, so the step counter does not change.
  late bool _own = !_newBase || _hasBases;

  /// The user went on from the first step: what the steps are is settled.
  bool _moved = false;

  final _host = GlobalKey<ActionHostState>();
  final _adminModel = FormModel(fields: const [_adminPassword, _adminRepeat]);
  final _companyModel = FormModel(fields: const [_company]);
  final _baseNameModel = FormModel(fields: const [_baseName]);
  late final FormModel _userModel;
  final _forms = <String, GlobalKey<FormBuilderState>>{};

  final _demoCardFocus = FocusNode(debugLabel: 'first-run-demo');
  final _ownCardFocus = FocusNode(debugLabel: 'first-run-own');

  /// A focus node for the radio button of each ready-made company, so the focus
  /// follows ↑ and ↓ and does not jump when the choice changes.
  final _companyFocus = <String, FocusNode>{};

  String? _template;
  int? _year;
  DemoVolume _volume = DemoVolume.full;

  /// «Більше налаштувань» of the ready company is open.
  bool _more = false;
  final _moreKey = GlobalKey();
  final _moreFocus = FocusNode(
    debugLabel: 'first-run-more',
    canRequestFocus: false,
    skipTraversal: true,
  );

  /// The password the server has already accepted as the first one, although
  /// the steps after it failed; a newly typed one changes it.
  String? _adminSaved;

  /// The current progress of creating the database; `null` when it is not being
  /// created.
  ({List<String> stages, int current, String? note})? _making;

  /// Why the database was not created, when the reason concerns no field. It
  /// stays on the step until the next attempt, because a self-dismissing bar at
  /// the bottom would go unnoticed and cover the buttons.
  Object? _failure;
  final _footFocus = FocusNode(
    debugLabel: 'first-run-foot',
    canRequestFocus: false,
    skipTraversal: true,
  );

  /// Rebuilds after [change]; the parts of the wizard call it ([setState] is for
  /// the class itself).
  void _update(VoidCallback change) => setState(change);

  /// The database has been created, so leaving asks no confirmation.
  bool _used = false;

  @override
  void initState() {
    super.initState();
    _userModel = FormModel(
      fields: const [_userName, _userPassword],
      // The signed-in user creating another database is its first user too: his
      // name is offered, the password of the new database is his to type.
      initial: {'name': ?ref.read(authProvider).user?.name},
    );
    _resuming = !_newBase;
    if (_resuming) unawaited(_resume());
  }

  /// Whether the wizard is asking the open database if its «Нова організація»
  /// was started.
  late bool _resuming;

  /// A database whose «Нова організація» was started and left resumes it: its
  /// draft is waiting on the server, and asking «З чого почнемо?» again would
  /// look as if everything typed were lost.
  Future<void> _resume() async {
    var begun = false;
    try {
      begun = await ref.read(setupApiProvider).loadDraft() != null;
    } on RpcException {
      // Falls back to the steps: «Нова організація» reports the problem itself.
    }
    if (!mounted) return;
    if (begun) {
      _used = true;
      context.go(AppRoutes.setup);
      return;
    }
    setState(() => _resuming = false);
    _focusStep();
  }

  @override
  void dispose() {
    _adminModel.dispose();
    _companyModel.dispose();
    _baseNameModel.dispose();
    _userModel.dispose();
    _demoCardFocus.dispose();
    _ownCardFocus.dispose();
    for (final node in _companyFocus.values) {
      node.dispose();
    }
    _moreFocus.dispose();
    _footFocus.dispose();
    super.dispose();
  }

  // --- the steps ------------------------------------------------------------

  bool get _newBase => widget.target == FirstRunTarget.newBase;

  /// Whether some database already exists, so this one is not the first.
  bool get _hasBases =>
      ref.read(basesRegistryProvider).value?.bases.isNotEmpty ?? false;

  /// On a server with users, the new database gets its first user here, even
  /// when somebody is signed in, because that person's password in the new
  /// database is not known.
  bool get _asksUser =>
      _newBase && ref.read(authProvider).phase != AuthPhase.open;

  List<FirstRunStep> get _steps => [
    if (_admin != _AdminTask.none) FirstRunStep.admin,
    FirstRunStep.start,
    if (_own) FirstRunStep.own else FirstRunStep.demo,
    if (_asksUser) FirstRunStep.user,
  ];

  /// The state of the server decides what the first step asks; the step follows
  /// that state until the user moves on.
  void _settle(ServerAdminStatus? status) {
    if (_moved) return;
    final held = ref.read(serverAdminProvider) != null;
    _admin = !_newBase || status == null || status.unavailable
        ? _AdminTask.none
        : status.canSetFirst
        ? _AdminTask.first
        : held
        ? _AdminTask.none
        : _AdminTask.enter;
    final first = _steps.first;
    if (_step == first) return;
    _step = first;
    _focusStep();
  }

  GlobalKey<FormBuilderState> _formOf(String field) =>
      _forms.putIfAbsent(field, GlobalKey<FormBuilderState>.new);

  FocusNode _focusOfCompany(String code) => _companyFocus.putIfAbsent(
    code,
    () => FocusNode(debugLabel: 'first-run-company-$code'),
  );

  void _focusField(String field) =>
      _formOf(field).currentState?.focusField(field);

  /// Moves the keyboard to what the step asks, after the frame that shows it.
  /// In the browser the page may appear before the window has the keyboard, so
  /// `autofocus` alone is not enough.
  void _focusStep() => WidgetsBinding.instance.addPostFrameCallback((_) {
    if (!mounted || _making != null) return;
    switch (_step) {
      case FirstRunStep.admin:
        _focusField(_adminPassword.name);
      case FirstRunStep.start:
        (_own ? _ownCardFocus : _demoCardFocus).requestFocus();
      case FirstRunStep.demo:
        _template == null
            ? firstTraversalNode(_footFocus)?.requestFocus()
            : _focusOfCompany(_template!).requestFocus();
      case FirstRunStep.own:
        _focusField(_company.name);
      case FirstRunStep.user:
        _focusField(
          _text(_userModel, _userName).isEmpty
              ? _userName.name
              : _userPassword.name,
        );
      case null:
    }
  });

  void _go(FirstRunStep step) {
    setState(() {
      _moved = true;
      _step = step;
      _failure = null;
    });
    _focusStep();
  }

  /// The database was not created: the step returns with the reason and the
  /// keyboard on the button that retries, not in a field, where a selected
  /// password would look like the culprit.
  void _fail(Object error) {
    setState(() {
      _making = null;
      _failure = error;
    });
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) firstTraversalNode(_footFocus)?.requestFocus();
    });
  }

  // --- «Далі» and «Назад» ---------------------------------------------------

  /// «Далі» (Enter): checks the step's answer and moves to the next step; after
  /// the last one, creates the database.
  Future<String?> _next() async {
    final ok = switch (_step) {
      FirstRunStep.demo => _checkDemo(),
      FirstRunStep.own => _checkCompany(),
      FirstRunStep.user => _checkUser(),
      FirstRunStep.start || null => true,
      FirstRunStep.admin => await _checkAdmin(),
    };
    if (!ok || !mounted) return null;
    final steps = _steps;
    final at = steps.indexOf(_step!);
    if (at < steps.length - 1) {
      _go(steps[at + 1]);
      return null;
    }
    return _create();
  }

  Future<String?> _back() async {
    final steps = _steps;
    final at = steps.indexOf(_step!);
    if (at > 0) {
      _go(steps[at - 1]);
      return null;
    }
    final leave = widget.onBack;
    if (leave == null) return null;
    if (_dirty) {
      final choice = await showUnsavedChangesDialog(
        context,
        title: _leaveTitle,
        message: _leaveMessage,
        canSave: false,
        keyPrefix: 'page-unsaved',
      );
      if (choice == null || !mounted) return null;
    }
    leave();
    return null;
  }

  /// Whether «Назад» has somewhere to go.
  bool get _goesBack => widget.onBack != null || _steps.indexOf(_step!) > 0;

  /// A card of [FirstRunStep.start] chooses the path and moves to the next step
  /// in one action.
  Future<String?> _choose({required bool own}) async {
    setState(() => _own = own);
    // For the open database, the organization wizard asks everything else.
    if (own && !_newBase) {
      _used = true;
      context.go(AppRoutes.setup);
      return null;
    }
    return _next();
  }

  List<DemoTemplate> get _templates =>
      ref.read(demoTemplatesProvider).value ?? const [];

  DemoTemplate? get _chosen =>
      _templates.where((t) => t.code == _template).firstOrNull;

  /// The names of the databases on this computer, none of which a new database
  /// may take (including an older database the program can no longer open).
  List<String> get _takenNames =>
      baseNames(ref.read(basesRegistryProvider).value);

  /// The chosen company is made in full (several years), not as the story of
  /// one year.
  bool get _full =>
      _newBase &&
      DemoTemplatePicker.effectiveVolume(_chosen, _volume) == DemoVolume.full;

  static const _yearNote =
      'Рік операцій заповнюється цілком: це може тривати до хвилини.';

  // --- the screen -----------------------------------------------------------

  bool get _dirty =>
      !_used &&
      (_adminModel.changed ||
          _companyModel.changed ||
          _baseNameModel.changed ||
          _userModel.changed);

  static const _leaveTitle = 'Закрити створення бази?';
  static const _leaveMessage =
      'Базу ще не створено. Якщо закрити, введене доведеться набрати знову.';

  void _run(String id) => unawaited(_host.currentState?.run(id));

  /// The main button of the step.
  void _runMain() => _run(_step == _steps.last ? 'create' : 'next');

  @override
  Widget build(BuildContext context) {
    if (_resuming) return const LoadingIndicator();
    final status = ref.watch(serverAdminStatusProvider);
    final templates = ref.watch(demoTemplatesProvider);
    ref.listen(demoTemplatesProvider, (before, now) {
      // The companies arrived after the step that asks for them was shown.
      if (now.hasValue &&
          before?.hasValue != true &&
          _step == FirstRunStep.demo) {
        _focusStep();
      }
    });
    // The registry: the names a new database must not take.
    ref.watch(basesRegistryProvider);
    _settle(status);
    if (templates.value case final list? when _chosen == null) {
      final first = list.where((t) => t.available).firstOrNull;
      _template = first?.code;
      _year = first?.initialYear;
    }
    // Creating a database is an action of the program administrator: without
    // the password nobody here can create one (`serve --data-dir` before the
    // operator has set it).
    final closed = ref.watch(serverActionRefusalProvider);
    final refusal = _newBase ? closed : null;
    final step = _step!;
    final steps = _steps;
    final making = _making != null;
    final last = step == steps.last;
    final waits = step == FirstRunStep.demo && _chosen == null;
    // No ready-made company can be created, for one shared reason, so the only
    // way is back.
    final noCompany = waits
        ? DemoTemplatePicker.commonRefusal(templates.value ?? const [])
        : null;
    // Leaving the wizard asks for confirmation before the passwords and names
    // are lost.
    return UnsavedGuard(
      dirty: () => _dirty,
      changes: Listenable.merge([
        _adminModel,
        _companyModel,
        _baseNameModel,
        _userModel,
      ]),
      save: null,
      discard: () {},
      title: _leaveTitle,
      message: _leaveMessage,
      child: ActionHost(
        key: _host,
        actions: _actions(
          step,
          last: last,
          making: making,
          waits: waits,
          refusal: refusal,
          noCompany: noCompany,
        ),
        // The step keys also work from a field, where the plain keys of the
        // actions belong to the field: Esc and Alt+← go back, Ctrl+Enter moves
        // on.
        child: CallbackShortcuts(
          bindings: {
            if (_goesBack) ...{
              AppCommands.back: () => _run('back'),
              AppCommands.backAlt: () => _run('back'),
            },
            if (step != FirstRunStep.start) AppCommands.submit: _runMain,
          },
          child: TabOrder.fieldsFirst(
            FirstRunFrame(
              key: Key('first-run-step-${making ? 'making' : step.name}'),
              name: widget.name,
              step: steps.indexOf(step) + 1,
              steps: refusal == null ? steps.length : 0,
              actions: widget.frameActions,
              title: making
                  ? 'Готуємо вашу базу'
                  : refusal != null
                  ? 'Базу звідси ще не створити'
                  : _title(step),
              icon: making
                  ? Icons.hourglass_empty
                  : refusal != null
                  ? Icons.key_off_outlined
                  : _icon(step),
              lead: making || refusal != null ? null : _lead(step),
              foot: making || (step == FirstRunStep.start && !_goesBack)
                  ? null
                  : _Foot(
                      focus: _footFocus,
                      back: _goesBack,
                      main: step == FirstRunStep.start || noCompany != null
                          ? null
                          : last
                          ? 'create'
                          : 'next',
                    ),
              child: switch (_making) {
                final now? => FirstRunMaking(
                  stages: now.stages,
                  current: now.current,
                  note: now.note,
                ),
                null => _withFailure(_body(context, step, templates, refusal)),
              },
            ),
          ),
        ),
      ),
    );
  }

  List<AppAction> _actions(
    FirstRunStep step, {
    required bool last,
    required bool making,
    required bool waits,
    required String? refusal,
    required String? noCompany,
  }) => [
    if (step == FirstRunStep.start) ...[
      AppAction(
        id: 'startDemo',
        label: 'Спробувати на готовій компанії',
        enabled: refusal == null,
        disabledReason: refusal,
        run: () => _choose(own: false),
      ),
      AppAction(
        id: 'startOwn',
        label: 'Почати облік своєї компанії',
        enabled: refusal == null,
        disabledReason: refusal,
        run: () => _choose(own: true),
      ),
    ] else
      AppAction(
        id: last ? 'create' : 'next',
        label: !last
            ? 'Далі'
            : _newBase
            ? 'Створити базу і ввійти'
            : 'Заповнити базу',
        shortcut: const SingleActivator(LogicalKeyboardKey.enter),
        primary: true,
        enabled: !waits && !making,
        disabledReason: noCompany,
        run: _next,
      ),
    if (_goesBack)
      AppAction(
        id: 'back',
        label: 'Назад',
        shortcut: AppCommands.back,
        enabled: !making,
        run: _back,
      ),
  ];
}

/// A step's buttons: «Назад» at the start and the main one at the end, always
/// in the same places. Tab reaches the main one first.
class _Foot extends StatelessWidget {
  const _Foot({required this.back, required this.main, required this.focus});

  final bool back;

  /// The id of the main action; `null`: the cards of the step are its buttons.
  final String? main;

  /// The focus node of the button that leads on: the main one or, without it,
  /// «Назад». The keyboard goes to it when the step asks nothing (after a
  /// failure, or with no company to choose).
  final FocusNode focus;

  @override
  Widget build(BuildContext context) => TabOrder.group(
    Row(
      children: [
        if (back)
          TabOrder.part(
            2,
            main == null
                ? Focus(
                    focusNode: focus,
                    child: const ActionButtons(only: ['back']),
                  )
                : const ActionButtons(only: ['back']),
          ),
        // Drawn only if an action of the step has no button of its own.
        const ActionMoreButton(),
        Expanded(
          child: switch (main) {
            final id? => Align(
              alignment: AlignmentDirectional.centerEnd,
              child: TabOrder.part(
                1,
                Focus(
                  focusNode: focus,
                  child: ActionButtons(only: [id]),
                ),
              ),
            ),
            null => const SizedBox.shrink(),
          },
        ),
      ],
    ),
  );
}
