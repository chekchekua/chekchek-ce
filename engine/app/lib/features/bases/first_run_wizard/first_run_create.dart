part of 'first_run_wizard.dart';

/// The last step: the password of the program, the database, the first entry.
extension _FirstRunCreate on _FirstRunWizardState {
  // --- the database
  // -------------------------------------------------------------

  void _stage(int current) {
    final now = _making;
    if (!mounted || now == null) return;
    _update(
      () => _making = (stages: now.stages, current: current, note: now.note),
    );
  }

  /// The last «Далі»: sets the administrator password, creates the database and
  /// signs in, showing the current stage on screen. A rejection goes back to
  /// the step and the field it is about.
  Future<String?> _create() async {
    // A step that was gone back to and changed is checked again, so nothing is
    // created from a wrong answer (the keyboard may leave a field without
    // «Далі»).
    final t = _own ? null : _chosen;
    if (!_own && !_checkDemo()) return null;
    if (!_newBase) return _fillCurrent(t!);
    final name = _own ? _companyName() : _demoName(t!);
    if (name == null) return null;
    final String? serverPassword;
    if (_admin == _AdminTask.none) {
      // The password has been held since «Керування базами» (`''` on a server
      // without an administrator); if it has been rejected in the meantime, it
      // is asked for again.
      serverPassword = await serverPasswordFor(
        context,
        ref,
        action: 'Створити базу',
      );
      if (serverPassword == null || !mounted) return null;
    } else {
      serverPassword = _text(_adminModel, _adminPassword);
    }
    final saves = _admin == _AdminTask.first && _adminSaved != serverPassword;
    _update(() {
      _failure = null;
      _making = (
        stages: [
          if (saves) 'Зберігаємо пароль адміністратора програми',
          'Створюємо базу «$name»',
          'Входимо в базу',
        ],
        current: 0,
        note: t == null
            ? 'Зазвичай це кілька секунд.'
            : _full
            ? 'Це може тривати до хвилини. Решту місяців програма дозаповнить, '
                  'коли ви вже працюватимете.'
            : _FirstRunWizardState._yearNote,
      );
    });
    var made = false;
    try {
      if (saves) {
        final saved = await _saveAdminPassword(serverPassword);
        if (!saved || !mounted) return null;
      }
      _stage(saves ? 1 : 0);
      final base = await _createBase(name, t, serverPassword);
      if (base == null || !mounted) return null;
      _used = true;
      made = true;
      _stage(saves ? 2 : 1);
      try {
        return await _enter(base, name, t);
      } on RpcException {
        // The database is there: its login, not a second try to make it.
        if (mounted) context.go(AppRoutes.loginPage(base: base.id));
        rethrow;
      }
    } on RpcException catch (e) {
      if (made || !mounted) rethrow;
      _fail(e);
      return null;
    } finally {
      // Once the database is created, this screen stays until the program
      // replaces it. A step shown again under the opening page would give the
      // keyboard to its field, and the field and the page would take it from
      // each other forever.
      if (!made && mounted && _making != null) {
        _update(() => _making = null);
        _focusStep();
      }
    }
  }

  /// Calls `server.adminPassword.set` for the first password; one typed anew
  /// after the database was rejected changes the first one. Returns `false` if
  /// rejected, and the administrator step says why.
  Future<bool> _saveAdminPassword(String password) async {
    // A password set on the server is the session's, even if the wizard has
    // gone meanwhile: the controllers are read before the gap.
    final admin = ref.read(serverAdminProvider.notifier);
    final auth = ref.read(authProvider.notifier);
    try {
      await ref
          .read(authApiProvider)
          .setServerPassword(password: password, serverPassword: _adminSaved);
    } on RpcException catch (e) {
      final message = ValidationErrors.of(e).fieldMessage('password');
      final taken = isServerPasswordRefusal(e);
      if (message == null && !taken) rethrow;
      if (!mounted) return false;
      // Somebody else on this computer set it in the meantime, so it is now
      // asked for.
      if (taken) _admin = _AdminTask.enter;
      _refuse(FirstRunStep.admin, _adminModel, [
        FieldMessage(field: _adminPassword.name, message: message ?? e.message),
      ]);
      return false;
    }
    _adminSaved = password;
    admin.enter(password);
    await auth.refreshStatus();
    return mounted;
  }

  /// `infobase.create`; `null`: refused, the step the refusal is about is shown
  /// again.
  Future<CreatedBase?> _createBase(
    String name,
    DemoTemplate? t,
    String serverPassword,
  ) async {
    final api = ref.read(basesApiProvider);
    final admin = ref.read(serverAdminProvider.notifier);
    final full = t != null && _full;
    try {
      return await api.createBase(
        name: name,
        template: t?.code ?? 'empty',
        year: t == null || full ? null : _year,
        volume: full ? DemoVolume.full : null,
        firstUser: _asksUser
            ? FirstUserInput(
                name: _text(_userModel, _userName).trim(),
                position: ref.read(authProvider).user?.position,
                password: _text(_userModel, _userPassword),
              )
            : creatorAsFirstUser(ref),
        serverPassword: serverPassword.isEmpty ? null : serverPassword,
      );
    } on RpcException catch (e) {
      if (isServerPasswordRefusal(e)) admin.leave();
      if (!mounted) return null;
      final errors = ValidationErrors.of(e);
      final user = [
        for (final f in [_userName, _userPassword])
          if (errors.fieldMessage('firstUser.${f.name}') case final m?)
            FieldMessage(field: f.name, message: m),
      ];
      if (isServerPasswordRefusal(e)) {
        if (_admin == _AdminTask.none) rethrow;
        // The password was changed in the meantime, so it is now asked for.
        _admin = _AdminTask.enter;
        _refuse(FirstRunStep.admin, _adminModel, [
          FieldMessage(field: _adminPassword.name, message: e.message),
        ]);
      } else if (serverBaseNameError(e) case final message?) {
        // Another client took the name meanwhile.
        _refuseName(t == null ? FirstRunStep.own : FirstRunStep.demo, message);
        ref.invalidate(basesRegistryProvider);
      } else if (user.isNotEmpty && _asksUser) {
        _refuse(FirstRunStep.user, _userModel, user);
      } else {
        rethrow;
      }
      return null;
    }
  }

  /// Opens the new database in this client and shows where work begins: the
  /// home page for a ready-made company, «Нова організація» for one's own. With
  /// an older server that gives no session for the first user, shows its login
  /// form.
  Future<String?> _enter(CreatedBase base, String name, DemoTemplate? t) async {
    final api = ref.read(basesApiProvider);
    final start = ref.read(setupStartProvider.notifier);
    final signedIn = await openBase(ref, base.id, session: base.session);
    if (!mounted) return null;
    if (!signedIn) {
      context.go(AppRoutes.loginPage(base: base.id));
      return null;
    }
    reloadClientState(ref);
    if (t == null) {
      start.offer(name);
      // Not the period of the base opened before.
      await applyWorkingPeriod(ref, currentMonthPeriod(ref));
      if (mounted) context.go(AppRoutes.setup);
      return null;
    }
    if (!_full) {
      final year = _year!;
      await applyWorkingPeriod(ref, t.workingPeriodFor(year));
      if (mounted) context.go(AppRoutes.dashboard);
      return 'Базу «$name» за $year рік створено';
    }
    final seeding = base.seeding;
    if (seeding == null || seeding.complete) {
      await applyWorkingPeriod(
        ref,
        seeding?.lastMonth ?? t.volume?.workingPeriod,
      );
      if (mounted) context.go(AppRoutes.dashboard);
      return 'Базу «$name» створено й заповнено';
    }
    // The months are filled in the background under the session of the new
    // database: the loop outlives this screen, the shell strip shows the
    // progress, and the accountant works in the database meanwhile. The period
    // is set first, then the filling starts (`DemoFillController.run`).
    final fill = ref.read(demoFillProvider.notifier);
    await applyWorkingPeriod(ref, seeding.lastMonth);
    unawaited(fill.run(api, id: base.id, name: name, first: seeding));
    if (!mounted) return null;
    // Shown before the screen closes; otherwise the message would disappear
    // with it.
    showInfoSnack(
      context,
      'Базу «$name» створено. Демо-дані заповнюються у фоні: хід видно '
      'у смузі вгорі вікна, працювати в базі можна вже зараз',
    );
    context.go(AppRoutes.dashboard);
    return null;
  }

  /// The open database without an organization: a year of the ready company.
  Future<String?> _fillCurrent(DemoTemplate t) async {
    final year = _year!;
    _update(() {
      _failure = null;
      _making = (
        stages: ['Заповнюємо базу: ${t.label}'],
        current: 0,
        note: _FirstRunWizardState._yearNote,
      );
    });
    try {
      await ref.read(basesApiProvider).demoSeed(template: t.code, year: year);
    } on RpcException catch (e) {
      if (!mounted) rethrow;
      _fail(e);
      return null;
    }
    if (!mounted) return null;
    // The filling screen stays until the database page replaces it (see
    // [_create]).
    _used = true;
    reloadClientState(ref);
    await applyWorkingPeriod(ref, t.workingPeriodFor(year));
    if (!mounted) return null;
    context.go(AppRoutes.dashboard);
    return 'Базу заповнено: ${t.label}, $year рік';
  }
}
