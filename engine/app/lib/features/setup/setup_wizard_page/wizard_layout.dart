part of 'setup_wizard_page.dart';

/// The frame of a step: the list of steps, the panel, the messages, the buttons.
extension _WizardLayout on _SetupWizardPageState {
  Widget _stepBody() => switch (_step) {
    SetupStep.kind => _scrolled(_kindStep()),
    SetupStep.requisites => _requisitesStep(),
    SetupStep.tax => _scrolled(_taxStep()),
    SetupStep.policy => _scrolled(_policyStep()),
    SetupStep.chart => _scrolled(_chartStep()),
    SetupStep.start => _scrolled(_startStep()),
    SetupStep.balances => _balancesStep(),
    SetupStep.summary => _summaryStep(),
    // A module step shows the body of its part.
    final step => _scrolled(d.parts.ownStep(step)!.body!(_partContext)),
  };

  /// The list of steps beside the panel (on a tablet or desktop). The step list
  /// and the step's fields are separate groups: Enter / Tab go through the
  /// fields of the step and then to «Далі», not to the step beside the field.
  Widget _stepList(List<SetupStep> steps) {
    final theme = Theme.of(context);
    return Builder(
      // The steps wait while «Створити» runs.
      builder: (context) {
        final busy = ActionHost.of(context).busy;
        return FocusTraversalGroup(
          child: ListView(
            padding: const EdgeInsets.symmetric(vertical: 8),
            children: [
              for (final (i, s) in steps.indexed)
                // `tab:setup-step-<name>`: the steps switch what
                // the panel shows, as tabs do.
                withSemanticsId(
                  'tab:setup-step-${s.name}',
                  ListTile(
                    key: Key('setup-step-${s.name}'),
                    dense: true,
                    selected: i == _index,
                    leading: CircleAvatar(
                      radius: 12,
                      backgroundColor: i < _index
                          ? theme.colorScheme.primary
                          : theme.colorScheme.surfaceContainerHighest,
                      child: i < _index
                          ? Icon(
                              Icons.check,
                              size: 14,
                              color: theme.colorScheme.onPrimary,
                            )
                          : Text('${i + 1}', style: theme.textTheme.labelSmall),
                    ),
                    title: Text(s.label),
                    // Always a callback: a step is a button in the semantics
                    // tree even while an action runs. A tile without one is a
                    // plain node, and the web engine would drop the identifier
                    // of the node when its role came back
                    // (`SemanticsFocusKeeper`).
                    onTap: () {
                      if (!busy) unawaited(_goTo(i));
                    },
                  ),
                ),
            ],
          ),
        );
      },
    );
  }

  /// On a phone ([DsBreakpoint.isPhone]) the steps are a line of tabs above the
  /// panel, scrolled to the current one, so that the fields get the whole width
  /// (a 240 px column would leave the fields 100). The same keys and nodes
  /// (`tab:setup-step-<name>`) as in [_stepList].
  Widget _stepStrip(List<SetupStep> steps) {
    return Builder(
      builder: (context) {
        final busy = ActionHost.of(context).busy;
        return KeyedSubtree(
          key: const Key('setup-steps-strip'),
          child: AppTabBar(
            tabs: [
              for (final (i, s) in steps.indexed)
                AppTab(
                  '${i + 1}. ${s.label}',
                  key: Key('setup-step-${s.name}'),
                  icon: i < _index ? Icons.check : null,
                ),
            ],
            selected: _index,
            onSelected: (i) {
              if (!busy) unawaited(_goTo(i));
            },
          ),
        );
      },
    );
  }

  /// The step, its messages and «Назад» / «Далі». On a phone the messages take
  /// at most a third of the screen and scroll, so «Далі» stays in sight.
  Widget _panel(ThemeData theme, StepCheck? check, {bool phone = false}) {
    return FocusTraversalGroup(
      child: Focus(
        focusNode: _panelFocus,
        child: Padding(
          // A phone: the fields take the width of the screen.
          padding: phone
              ? const EdgeInsets.fromLTRB(
                  DsSpace.lg,
                  DsSpace.md,
                  DsSpace.lg,
                  DsSpace.md,
                )
              : const EdgeInsets.fromLTRB(24, 16, 24, 12),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (_restored && _index == 0)
                Padding(
                  padding: const EdgeInsets.only(bottom: 8),
                  child: Text(
                    'Продовжено збережену чернетку майстра.',
                    style: TextStyle(color: theme.colorScheme.primary),
                  ),
                ),
              Expanded(
                child: Focus(focusNode: _stepFocus, child: _stepBody()),
              ),
              // Why «Далі» / «Створити» refused, the warnings
              // of the step and the answer of the server:
              // `status:setup-errors`, `status:setup-warnings`,
              // `status:setup-server-errors`.
              ..._fitMessages(phone, [
                if (check != null && check.errors.isNotEmpty)
                  _messages('setup-errors', [
                    for (final e in check.errors)
                      Text(e, style: TextStyle(color: theme.colorScheme.error)),
                  ]),
                if (_step != SetupStep.balances &&
                    checkStep(_step, d).warnings.isNotEmpty)
                  _messages('setup-warnings', [
                    for (final w in checkStep(_step, d).warnings)
                      Text(
                        '⚠ $w',
                        style: TextStyle(color: theme.colorScheme.tertiary),
                      ),
                  ]),
                if (_serverErrorsToShow case final shown when shown.isNotEmpty)
                  _messages('setup-server-errors', [
                    for (final (i, e) in shown.indexed)
                      Text(
                        e,
                        key: ValueKey('setup-server-error-$i'),
                        style: TextStyle(color: theme.colorScheme.error),
                      ),
                  ]),
              ]),
              const SizedBox(height: 12),
              // Enter in the last field of a step goes to «Далі» («Створити»),
              // not to «Назад», which stands first in the row: the next Enter
              // must not take the step back.
              FocusTraversalGroup(
                policy: OrderedTraversalPolicy(),
                child: _buttonsRow(phone, [
                  FocusTraversalOrder(
                    order: const NumericFocusOrder(2),
                    child: FocusTraversalGroup(
                      child: const ActionButtons(only: ['back']),
                    ),
                  ),
                  FocusTraversalOrder(
                    order: const NumericFocusOrder(1),
                    child: FocusTraversalGroup(
                      child: Focus(
                        focusNode: _primaryFocus,
                        child: const ActionButtons(only: ['next', 'create']),
                      ),
                    ),
                  ),
                ]),
              ),
            ],
          ),
        ),
      ),
    );
  }

  /// The messages under the step: on a phone, in a scrolling box at most a
  /// third of the screen tall, so that «Далі» stays in sight under them.
  List<Widget> _fitMessages(bool phone, List<Widget> messages) {
    if (!phone || messages.isEmpty) return messages;
    return [
      ConstrainedBox(
        constraints: BoxConstraints(
          maxHeight: MediaQuery.sizeOf(context).height / 3,
        ),
        child: SingleChildScrollView(
          key: const Key('setup-messages-scroll'),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: messages,
          ),
        ),
      ),
    ];
  }

  /// The [lines] of messages under the step as the node `status:<id>`.
  Widget _messages(String id, List<Widget> lines) => withSemanticsId(
    'status:$id',
    Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: lines),
  );

  /// «Назад», «Далі» (Ctrl+Enter; «Створити» on the last step) and «Почати
  /// спочатку» (which asks first).
  List<AppAction> _actions({required bool last}) => [
    AppAction(
      id: 'back',
      label: 'Назад',
      enabled: _index > 0,
      disabledReason: 'Це перший крок майстра',
      run: () async {
        await _goTo(_index - 1);
        return null;
      },
    ),
    if (!last)
      AppAction(
        id: 'next',
        label: 'Далі',
        primary: true,
        shortcut: AppCommands.submit,
        run: () async {
          await _next();
          return null;
        },
      )
    else
      AppAction(
        id: 'create',
        label: 'Створити',
        icon: Icons.check,
        primary: true,
        shortcut: AppCommands.submit,
        run: () async {
          await _create();
          return null;
        },
      ),
    // Ins on the step «Залишки» (no button: «Додати рядок» of each tab).
    if (_step == SetupStep.balances)
      AppAction(
        id: 'addRow',
        label: 'Додати рядок',
        shortcut: AppCommands.create,
        run: () async {
          _addBalanceRow();
          return null;
        },
      ),
    AppAction(
      id: 'startOver',
      label: 'Почати спочатку',
      destructive: true,
      confirm: 'Усі відповіді майстра буде очищено.',
      run: () async {
        await _startOver();
        return null;
      },
    ),
  ];
}

/// A step in one vertical scroll; its first row of fields keeps the room
/// of its floating labels, which a scrolled viewport would clip
/// ([DsForm.labelRoom]).
Widget _scrolled(Widget step) => SingleChildScrollView(
  padding: const EdgeInsets.only(top: DsForm.labelRoom),
  child: step,
);

/// «Назад» and «Далі» in a row; on a phone the row wraps.
Widget _buttonsRow(bool phone, List<Widget> buttons) => phone
    ? Wrap(
        spacing: ActionBar.spacing,
        runSpacing: DsSpace.sm,
        children: buttons,
      )
    : Row(
        children: [
          buttons.first,
          const SizedBox(width: ActionBar.spacing),
          ...buttons.skip(1),
        ],
      );
