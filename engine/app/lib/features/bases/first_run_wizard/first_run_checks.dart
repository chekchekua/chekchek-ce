part of 'first_run_wizard.dart';

/// The check of each step before the wizard goes on.
extension _FirstRunChecks on _FirstRunWizardState {
  /// The messages under the fields of [model] on [step] and the focus on the
  /// first of them; `false`: for the caller to stop at.
  bool _refuse(
    FirstRunStep step,
    FormModel model,
    List<FieldMessage> messages,
  ) {
    if (messages.isEmpty) {
      model.errors = null;
      return true;
    }
    _update(() {
      _making = null;
      _failure = null;
      _step = step;
    });
    model.errors = ValidationErrors.of(clientValidationError(messages));
    if (messages.first.field case final field?) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _focusField(field);
      });
    }
    return false;
  }

  // --- the checks -----------------------------------------------------------

  Future<bool> _checkAdmin() async {
    final password = _text(_adminModel, _adminPassword);
    if (_admin == _AdminTask.first) {
      return _refuse(
        FirstRunStep.admin,
        _adminModel,
        newPasswordMessages(
          password,
          missing: 'Придумайте пароль адміністратора програми',
          field: _adminPassword.name,
          repeat: _text(_adminModel, _adminRepeat),
          repeatField: _adminRepeat.name,
        ),
      );
    }
    final refusal = password.isEmpty
        ? 'Введіть пароль адміністратора програми'
        : await serverPasswordRefusal(ref.read(authApiProvider), password);
    if (!mounted) return false;
    if (!_refuse(FirstRunStep.admin, _adminModel, [
      if (refusal != null)
        FieldMessage(field: _adminPassword.name, message: refusal),
    ])) {
      return false;
    }
    // The set of steps stays the same: it was settled at the start.
    _moved = true;
    ref.read(serverAdminProvider.notifier).enter(password);
    return true;
  }

  bool _checkDemo() {
    final t = _chosen;
    if (t == null || !t.available) {
      throw const UserError('Виберіть готову компанію');
    }
    if (_year == null && !_full) {
      throw const UserError('Виберіть рік демо-даних');
    }
    return !_newBase || _demoName(t) != null;
  }

  /// The database name for [t]: the typed one or, if the field is empty, the
  /// one the template offers; `null` if it is rejected, with the error under
  /// the field.
  String? _demoName(DemoTemplate t) => _checkedName(
    FirstRunStep.demo,
    _baseNameModel,
    _baseName,
    suggested: demoBaseName(t, _takenNames),
  );

  bool _checkCompany() {
    if (_text(_companyModel, _company).trim().isEmpty) {
      return _refuse(FirstRunStep.own, _companyModel, [
        FieldMessage(
          field: _company.name,
          message: 'Напишіть, як називається ваша компанія',
        ),
      ]);
    }
    return _companyName() != null;
  }

  String? _companyName() =>
      _checkedName(FirstRunStep.own, _companyModel, _company);

  String? _checkedName(
    FirstRunStep step,
    FormModel model,
    FieldMeta field, {
    String? suggested,
  }) {
    try {
      final name = checkBaseName(
        _text(model, field),
        taken: _takenNames,
        suggested: suggested,
      );
      model.errors = null;
      return name;
    } on RpcException catch (e) {
      _refuseName(step, serverBaseNameError(e) ?? e.message);
      return null;
    }
  }

  void _refuseName(FirstRunStep step, String message) {
    final demo = step == FirstRunStep.demo;
    // A ready-made company's «Назва бази» is under «Більше налаштувань».
    if (demo) _more = true;
    _refuse(step, demo ? _baseNameModel : _companyModel, [
      FieldMessage(
        field: demo ? _baseName.name : _company.name,
        message: message,
      ),
    ]);
  }

  bool _checkUser() {
    final name = _text(_userModel, _userName).trim();
    return _refuse(FirstRunStep.user, _userModel, [
      if (name.isEmpty)
        FieldMessage(field: _userName.name, message: 'Напишіть своє ім\'я'),
      ...newPasswordMessages(
        _text(_userModel, _userPassword),
        missing: 'Придумайте пароль: вхід — лише з паролем',
      ),
    ]);
  }
}

String _text(FormModel model, FieldMeta field) =>
    model.values[field.name]?.toString() ?? '';
