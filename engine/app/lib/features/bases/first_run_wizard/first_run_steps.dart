part of 'first_run_wizard.dart';

/// The body of each step.
extension _FirstRunSteps on _FirstRunWizardState {
  /// The step body, with the reason why the database was not created above it.
  Widget _withFailure(Widget body) {
    final error = _failure;
    if (error == null) return body;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Semantics(
          liveRegion: true,
          child: NoticeBanner(
            key: const Key('first-run-failure'),
            tone: StatusTone.error,
            strong: _newBase ? 'Базу не створено.' : 'Базу не заповнено.',
            text: [
              'Введене збережено: спробуйте ще раз.',
              if (!_own)
                'Якщо не допоможе, поверніться й оберіть іншу компанію.',
              if (widget.reports)
                'Повідомити нас про помилку — значок угорі праворуч.',
            ].join(' '),
            details: [
              'Причина: ${describeError(error)}',
              ...errorDetailsOf(error),
            ],
            diagnostics: errorDiagnosticsText(error),
          ),
        ),
        const SizedBox(height: DsSpace.xl),
        body,
      ],
    );
  }

  String _title(FirstRunStep step) => switch (step) {
    FirstRunStep.admin => 'Пароль адміністратора програми',
    FirstRunStep.start => 'З чого почнемо?',
    FirstRunStep.demo => 'Яка компанія ближча до вашої?',
    FirstRunStep.own => 'Як називається компанія чи ФОП?',
    FirstRunStep.user => 'Хто працюватиме в базі?',
  };

  IconData _icon(FirstRunStep step) => switch (step) {
    FirstRunStep.admin => Icons.key_outlined,
    FirstRunStep.start => Icons.flag_outlined,
    FirstRunStep.demo => Icons.storefront_outlined,
    FirstRunStep.own => Icons.add_business_outlined,
    FirstRunStep.user => Icons.person_outline,
  };

  String _lead(FirstRunStep step) => switch (step) {
    FirstRunStep.admin =>
      _admin == _AdminTask.first
          ? 'Адміністратор програми — це ви: той, хто поставив її на цей '
                'комп\'ютер. Пароль потрібен зрідка — щоб створити чи '
                'видалити базу. Для щоденної роботи наприкінці задасте '
                'інший.'
          : 'Нову базу створює адміністратор програми. Введіть пароль, який '
                'задали під час першого запуску.',
    FirstRunStep.start =>
      _newBase
          ? 'Натисніть, з чого почати. Друге додасте потім: баз може бути '
                'кілька, вони не змішуються.'
          : 'У цій базі ще немає компанії.',
    FirstRunStep.demo =>
      'Компанії вигадані, облік у них уже ведеться. Пробуйте що завгодно: '
          'справжніх даних тут немає.',
    FirstRunStep.own =>
      'Коротко, як вам зручно: так зватиметься й база. Повну назву для '
          'документів, реквізити, податки й залишки програма спитає після '
          'входу.',
    FirstRunStep.user =>
      'Почніть із себе: ваше ім\'я програма показуватиме в журналі змін. '
          'Інших людей додасте потім.',
  };

  Widget _body(
    BuildContext context,
    FirstRunStep step,
    AsyncValue<List<DemoTemplate>> templates,
    String? refusal,
  ) => switch (step) {
    FirstRunStep.admin => _adminBody(context),
    FirstRunStep.start => _startBody(context, refusal),
    FirstRunStep.demo => templates.when(
      loading: () => const LoadingIndicator(),
      error: (e, _) => ErrorPanel(
        error: e,
        onRetry: () => ref.invalidate(demoTemplatesProvider),
      ),
      data: (list) => _demoBody(context, list),
    ),
    FirstRunStep.own => FirstRunFields(
      model: _companyModel,
      fields: const [_company],
      formOf: _formOf,
      onSubmit: _runMain,
    ),
    FirstRunStep.user => _userBody(context),
  };

  Widget _adminBody(BuildContext context) {
    final first = _admin == _AdminTask.first;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        FirstRunFields(
          model: _adminModel,
          fields: first
              ? const [_adminPassword, _adminRepeat]
              : const [_adminEnter],
          formOf: _formOf,
          onSubmit: _runMain,
        ),
        const SizedBox(height: DsSpace.xl),
        NoticeBanner(
          key: const Key('first-run-admin-note'),
          tone: StatusTone.info,
          icon: first ? Icons.edit_note : Icons.help_outline,
          text: first
              ? 'Запишіть цей пароль: нагадати його програма не зможе. '
                    'Без нього не створити й не видалити базу; працювати у '
                    'створених можна й далі.'
              : ref.watch(_onOwnComputer)
              ? 'Забули пароль? Новий задають на комп\'ютері, де стоїть '
                    'програма. Як саме — $forgottenPasswordPlace.'
              : 'Забули пароль? Новий задає команда «ledgerd server '
                    'set-admin-password» на комп\'ютері, де працює програма.',
        ),
      ],
    );
  }

  Widget _startBody(BuildContext context, String? refusal) {
    // Neither path is available, so only the reason is shown, not two cards
    // that do nothing.
    if (refusal != null) {
      return NoticeBanner(
        key: const Key('first-run-refusal'),
        tone: StatusTone.warning,
        text: refusal,
      );
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        ActionTarget(
          ids: const {'startDemo', 'startOwn'},
          child: ArrowFocus(
            order: ArrowFocusOrder.reading,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              spacing: DsSpace.xl,
              children: [
                FirstRunPathCard(
                  key: const Key('first-run-demo'),
                  semanticsId: 'action:startDemo',
                  icon: Icons.school_outlined,
                  purpose: 'Для знайомства',
                  title: 'Спробувати на готовій компанії',
                  text:
                      'Вигадана компанія, у якій уже є документи, проводки, '
                      'закриті місяці й звіти.',
                  focusNode: _demoCardFocus,
                  onPressed: () => _run('startDemo'),
                ),
                FirstRunPathCard(
                  key: const Key('first-run-own'),
                  semanticsId: 'action:startOwn',
                  icon: Icons.add_business_outlined,
                  purpose: 'Для роботи',
                  title: 'Почати облік своєї компанії',
                  text:
                      'Порожня база для ТОВ чи ФОП — вашого або вашого '
                      'клієнта. Програма проведе вас через реквізити, податки '
                      'й залишки.',
                  focusNode: _ownCardFocus,
                  onPressed: () => _run('startOwn'),
                ),
              ],
            ),
          ),
        ),
        if (widget.dataDir case final dir?) ...[
          const SizedBox(height: DsSpace.xl),
          Text(
            'Усі дані лишаються на цьому комп\'ютері: $dir',
            key: const Key('first-run-data-dir'),
            style: DsText.captionMuted(context),
          ),
        ],
        const SizedBox(height: DsSpace.sm),
        // The help opens before the login: who only looks reads it first.
        TabOrder.afterFields(
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: withSemanticsId(
              'action:firstRunHelp',
              TextButton.icon(
                key: const Key('first-run-help'),
                onPressed: () => context.go(AppRoutes.helpRoot),
                icon: const Icon(Icons.help_outline),
                label: const Text('Що вміє програма'),
              ),
            ),
          ),
        ),
      ],
    );
  }

  /// «Більше налаштувань» of the ready company, open.
  Widget _moreSettings(DemoTemplate? chosen, String? name) => KeyedSubtree(
    key: _moreKey,
    child: Focus(
      focusNode: _moreFocus,
      child: Padding(
        padding: const EdgeInsets.only(bottom: DsSpace.lg),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            DemoDataOptions(
              template: chosen,
              year: _year,
              // A new database offers «Обсяг даних»; the demo year in
              // the open database is still the one-year story.
              volume: _newBase ? _volume : null,
              onVolumeChanged: (v) {
                _update(() => _volume = v);
                // «Короткий приклад» adds the year above the name
                _showMore(focus: false);
              },
              onYearChanged: (y) => _update(() => _year = y),
            ),
            if (_newBase) ...[
              const SizedBox(height: DsSpace.xl),
              FirstRunFields(
                model: _baseNameModel,
                fields: [_baseNameWithHint(name)],
                formOf: _formOf,
                onSubmit: _runMain,
              ),
            ],
          ],
        ),
      ),
    ),
  );

  Widget _demoBody(BuildContext context, List<DemoTemplate> templates) {
    // Shows only the reason, not the same words on five cards that do nothing.
    if (DemoTemplatePicker.commonRefusal(templates) case final refusal?) {
      return NoticeBanner(
        key: const Key('first-run-refusal'),
        tone: StatusTone.warning,
        text: refusal,
      );
    }
    final chosen = _chosen;
    final name = chosen == null ? null : demoBaseName(chosen, _takenNames);
    final typedName = _text(_baseNameModel, _baseName).trim();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        FirstRunCompanies(
          templates: templates,
          chosen: _template,
          focusOf: _focusOfCompany,
          onSubmit: _runMain,
          onChanged: (t) => _update(() {
            _template = t.code;
            _year = t.initialYear;
          }),
        ),
        const SizedBox(height: DsSpace.md),
        TabOrder.afterFields(
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: withSemanticsId(
              'action:firstRunMore',
              TextButton.icon(
                key: const Key('first-run-more'),
                icon: Icon(_more ? Icons.expand_less : Icons.expand_more),
                label: Text(
                  _newBase
                      ? 'Більше налаштувань: обсяг даних, назва бази'
                      : 'Більше налаштувань: рік',
                ),
                onPressed: () {
                  _update(() => _more = !_more);
                  if (_more) _showMore();
                },
              ),
            ),
          ),
        ),
        // What is taken unless changed: closed settings hide no surprise.
        if (!_more && chosen != null)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: DsSpace.lg),
            child: Text(
              [
                if (_full)
                  'Повний приклад: ${_lowerFirst(chosen.volume?.label ?? '')}'
                else
                  'Рік прикладу: ${_year ?? ''}',
                if (_newBase) 'База: «${typedName.isEmpty ? name : typedName}»',
              ].join('. '),
              key: const Key('first-run-more-summary'),
              style: DsText.captionMuted(context),
            ),
          ),
        if (_more) ...[
          const SizedBox(height: DsSpace.md),
          _moreSettings(chosen, name),
        ],
      ],
    );
  }

  /// «Більше налаштувань» opened (or grown) under the edge of the card:
  /// brought into view, with the keyboard in the first of them ([focus]).
  void _showMore({bool focus = true}) =>
      WidgetsBinding.instance.addPostFrameCallback((_) {
        final more = _moreKey.currentContext;
        if (!mounted || more == null) return;
        if (focus) firstTraversalNode(_moreFocus)?.requestFocus();
        unawaited(
          Scrollable.ensureVisible(
            more,
            duration: DsMotion.of(context, DsDuration.scroll),
            curve: DsMotion.standard,
            alignmentPolicy: ScrollPositionAlignmentPolicy.keepVisibleAtEnd,
          ),
        );
      });

  Widget _userBody(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      // Typed once and shown, so a slip is seen immediately and there is no
      // second field to repeat it in; the field's eye button hides it.
      RevealedPasswords(
        child: FirstRunFields(
          model: _userModel,
          fields: const [_userName, _userPassword],
          formOf: _formOf,
          onSubmit: _runMain,
        ),
      ),
      const SizedBox(height: DsSpace.xl),
      Text(
        [
          'Це ваш щоденний пароль: з ним ви входитимете в цю базу. Він '
              'видний, щоб не помилитися, — око праворуч його ховає.',
          if (_hasBases)
            'У кожної бази паролі свої; узяти той самий, що в іншій, можна.',
          if (ref.watch(_onOwnComputer))
            'Забудете — дані не зникнуть. Як задати новий — '
                '$forgottenPasswordPlace.',
        ].join(' '),
        key: const Key('first-run-user-note'),
        style: DsText.muted(context),
      ),
    ],
  );
}

String _lowerFirst(String s) =>
    s.isEmpty ? s : s[0].toLowerCase() + s.substring(1);
