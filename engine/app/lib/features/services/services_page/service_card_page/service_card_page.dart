import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';

import '../../../../core/ext_definitions.dart';
import '../../../../core/format/formatters.dart';
import '../../../../core/models/models.dart';
import '../../../../core/providers.dart';
import '../../../../core/rpc/rpc_exception.dart';
import '../../../../core/routes.dart';
import '../../../../core/ui/actions/action_buttons/action_buttons.dart';
import '../../../../core/ui/actions/action_host/action_host.dart';
import '../../../../core/ui/actions/action_menu/action_menu.dart';
import '../../../../core/ui/actions/app_action.dart';
import '../../../../core/ui/actions/app_commands.dart';
import '../../../../core/ui/app_dialog/app_dialog.dart';
import '../../../../core/ui/async_view/async_view.dart';
import '../../../../core/ui/ds/ds.dart';
import '../../../../core/ui/form_dialog/form_dialog.dart';
import '../../../../core/ui/help_topic/help_topic.dart';
import '../../../../core/ui/page_frame/page_frame.dart';
import '../../../auth/auth_api.dart';
import '../../service_actions.dart';
import '../../service_delivery_texts.dart';
import '../../service_secrets_view.dart';
import '../../services_api.dart';
import '../service_connect_dialog/service_connect_dialog.dart';
import '../service_roles_dialog/service_roles_dialog.dart';
import '../service_secret_dialog/service_secret_dialog.dart';
import '../services_page.dart';

/// The new address is written: the secret, when the server made one, and
/// whether the old secret goes to another address now.
typedef _AddressChange = ({String? secret, bool moved});

/// The card of a connected service (`/admin/services/<код>`): how the events
/// reach it and what to do when they do not, its key and its rights, and the
/// fields and buttons it added to the documents. F2 changes the name, Del
/// switches the service off or on; «←», Esc and Alt+← go back to the list.
class ServiceCardPage extends ConsumerStatefulWidget {
  const ServiceCardPage({super.key, required this.code});

  final String code;

  @override
  ConsumerState<ServiceCardPage> createState() => _ServiceCardPageState();
}

class _ServiceCardPageState extends ConsumerState<ServiceCardPage> {
  /// How the last trial message of this visit ended.
  ServiceCheck? _checked;

  /// The address was changed during this visit and the secret stayed: the card
  /// advises another secret in case the address is of another program now.
  bool _moved = false;

  ServicesApi get _api => ref.read(servicesApiProvider);

  void _reload() {
    if (mounted) ref.invalidate(connectedServicesProvider);
  }

  Future<String?> _check(ServiceInfo s) async {
    setState(() => _checked = null);
    final done = await _api.check(s.code);
    if (mounted) setState(() => _checked = done);
    return null;
  }

  Future<String?> _deliverAgain(ServiceInfo s) async {
    await _api.deliverAgain(s.code);
    _reload();
    return 'Події надійдуть сервісу за кілька секунд';
  }

  Future<String?> _rename(ServiceInfo s) async {
    final api = ref.read(authApiProvider);
    await showFormDialog<Object>(
      context,
      id: 'service-name',
      title: 'Назва сервісу',
      fields: const [serviceNameField],
      initial: {serviceNameField.name: s.name},
      save: (values) => api.userUpdate(
        id: s.user.id,
        version: s.user.version,
        name: '${values[serviceNameField.name] ?? ''}'.trim(),
      ),
    );
    _reload();
    return null;
  }

  /// Writes the address [url] of [s] (`null` removes it).
  Future<_AddressChange> _setAddress(ServiceInfo s, String? url) async {
    final secret = await _api.address(s.code, url: url);
    final moved = url != null && s.url != null && url != s.url;
    return (secret: secret, moved: moved && secret == null);
  }

  Future<String?> _address(ServiceInfo s) async {
    final done = await showAppDialog<_AddressChange>(
      context,
      builder: (_) => FormDialog<_AddressChange>(
        id: 'service-address',
        title: 'Адреса сервісу «${s.name}»',
        fields: const [serviceUrlField],
        initial: {serviceUrlField.name: s.url},
        message: s.url == null
            ? 'Після запису програма один раз покаже секрет підпису: ним '
                  'сервіс перевіряє, що повідомлення надіслала саме вона.'
            : 'Секрет підпису лишиться той самий. Програма почне надсилати '
                  'події на нову адресу одразу. Якщо там тепер інша програма, '
                  'після запису замініть секрет.',
        check: (values) => [
          if ('${values[serviceUrlField.name] ?? ''}'.trim().isEmpty)
            FieldMessage(
              field: serviceUrlField.name,
              message: s.url == null
                  ? 'Введіть адресу, що починається з https://'
                  : 'Введіть адресу або натисніть «Прибрати адресу»',
            ),
          ...checkServiceUrl(values),
        ],
        save: (values) =>
            _setAddress(s, '${values[serviceUrlField.name] ?? ''}'.trim()),
        actions: [
          if (s.url != null)
            FormDialogAction(
              id: 'remove',
              label: 'Прибрати адресу',
              save: (_) => _setAddress(s, null),
            ),
        ],
      ),
    );
    _reload();
    if (!mounted || done == null) return null;
    setState(() => _moved = done.moved);
    if (done.secret case final secret?) {
      await _showOnce(
        'Секрет підпису сервісу «${s.name}»',
        ServiceSecret.secret(secret),
      );
    }
    return null;
  }

  Future<String?> _roles(ServiceInfo s) async {
    final saved = await showAppDialog<List<String>>(
      context,
      builder: (_) => ServiceRolesDialog(service: s),
    );
    _reload();
    return saved != null ? 'Права сервісу «${s.name}» змінено' : null;
  }

  Future<String?> _newKey(ServiceInfo s) async {
    final key = await _api.newKey(s.code);
    _reload();
    if (!mounted) return null;
    await _showOnce('Новий ключ сервісу «${s.name}»', ServiceSecret.key(key));
    return null;
  }

  Future<String?> _newSecret(ServiceInfo s) async {
    final secret = await _api.newSecret(s.code);
    _reload();
    if (!mounted) return null;
    setState(() => _moved = false);
    await _showOnce(
      'Новий секрет сервісу «${s.name}»',
      ServiceSecret.secret(secret),
    );
    return null;
  }

  Future<void> _showOnce(String title, ServiceSecret secret) =>
      showAppDialog<void>(
        context,
        builder: (_) => ServiceSecretDialog(title: title, secret: secret),
      );

  Future<String?> _history(ServiceInfo s) async {
    // Without the kind of the object: the journal keeps a service both as a
    // user (registered, switched off, its rights) and as a service (its address
    // and secret), under one id. Pushed over the card, so «←» comes back here.
    unawaited(
      context.push<Object?>(AppRoutes.auditJournal(entityId: s.user.id)),
    );
    return null;
  }

  static const _deliveryIds = ['check', 'deliverAgain', 'address', 'newSecret'];
  static const _accessIds = ['roles', 'newKey'];

  List<AppAction> _actions(ServiceInfo s, int keepDays) {
    final noAddress = s.url == null
        ? 'Спершу задайте адресу для повідомлень'
        : null;
    final off = s.disabled ? 'Сервіс вимкнено' : null;
    return [
      AppAction(
        id: 'open',
        label: 'Змінити назву…',
        icon: Icons.edit_outlined,
        shortcut: AppCommands.open,
        run: () => _rename(s),
      ),
      switchServiceAction(ref, s, keepDays: keepDays),
      AppAction(id: 'history', label: 'Історія змін', run: () => _history(s)),
      ..._deliveryActions(s, noAddress: noAddress, off: off),
      AppAction(
        id: 'roles',
        label: 'Змінити права…',
        icon: Icons.verified_user_outlined,
        run: () => _roles(s),
      ),
      AppAction(
        id: 'newKey',
        label: 'Замінити ключ',
        icon: Icons.key,
        destructive: true,
        confirm:
            'Ключ, з яким сервіс «${s.name}» працює тепер, одразу перестане '
            'діяти. Новий програма покаже один раз; доки його не введуть у '
            'сервісі, доступу до бази він не матиме.',
        run: () => _newKey(s),
      ),
    ];
  }

  List<AppAction> _deliveryActions(
    ServiceInfo s, {
    required String? noAddress,
    required String? off,
  }) {
    final failing = switch (s.delivery.state) {
      ServiceDeliveryState.retrying || ServiceDeliveryState.stopped => true,
      ServiceDeliveryState.off ||
      ServiceDeliveryState.idle ||
      ServiceDeliveryState.pull ||
      ServiceDeliveryState.sending ||
      null => false,
    };
    return [
      AppAction(
        id: 'check',
        label: 'Надіслати пробне повідомлення',
        icon: Icons.outgoing_mail,
        enabled: noAddress == null && off == null,
        disabledReason: off ?? noAddress,
        hint: 'Перевірити зв\'язок: даних обліку в повідомленні немає',
        run: () => _check(s),
      ),
      if (failing)
        AppAction(
          id: 'deliverAgain',
          label: 'Спробувати знову',
          icon: Icons.replay,
          primary: true,
          run: () => _deliverAgain(s),
        ),
      AppAction(
        id: 'address',
        label: s.url == null ? 'Задати адресу…' : 'Змінити адресу…',
        icon: Icons.link,
        run: () => _address(s),
      ),
      AppAction(
        id: 'newSecret',
        label: 'Замінити секрет підпису',
        enabled: noAddress == null,
        disabledReason: noAddress,
        destructive: true,
        confirm:
            'Повідомлення одразу підписуватиме новий секрет, його буде '
            'показано один раз. Доки його не введуть у сервісі «${s.name}», '
            'той не прийматиме подій; програма надішле їх знову сама.',
        run: () => _newSecret(s),
      ),
    ];
  }

  @override
  Widget build(BuildContext context) {
    ref.watch(servicesRefreshProvider);
    final services = ref.watch(connectedServicesProvider);
    final service = services.value?.byCode(widget.code);
    return HelpTopicScope(
      topic: servicesHelp,
      child: service == null
          ? _absent(services)
          : _cardOf(service, services.requireValue.keepDays),
    );
  }

  Widget _absent(AsyncValue<ConnectedServices> services) => PageFrame(
    key: const Key('service-card'),
    title: 'Під\'єднаний сервіс',
    child: AsyncView<ConnectedServices>(
      value: services,
      onRetry: _reload,
      data: (_) => const EmptyState(
        key: Key('service-card-missing'),
        message: 'Такого сервісу в цій базі немає',
        icon: Icons.search_off,
      ),
    ),
  );

  Widget _cardOf(ServiceInfo s, int keepDays) => ActionHost(
    actions: _actions(s, keepDays),
    child: PageFrame(
      key: const Key('service-card'),
      title: s.name,
      subtitle: 'Код: ${s.code}',
      actions: const [
        ActionButtons(only: ['open', 'markDeletion', 'history']),
        ActionMoreButton(),
      ],
      // The keys of the card (F2, Del) work as soon as it opens.
      child: Focus(
        autofocus: true,
        child: ListView(
          padding: DsPage.body,
          children: [
            _deliveryCard(s, keepDays),
            const SizedBox(height: DsSpace.lg),
            _accessCard(s),
            const SizedBox(height: DsSpace.lg),
            _DeclaredCard(service: s),
          ],
        ),
      ),
    ),
  );

  Widget _deliveryCard(ServiceInfo s, int keepDays) {
    final d = s.delivery;
    return TitledCard(
      key: const Key('service-delivery'),
      icon: Icons.sync_alt,
      title: 'Події',
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          StatusBadge(
            key: const Key('service-delivery-state'),
            tone: d.tone,
            icon: noticeIconOf(d.tone),
            label: d.label,
            emphasis: true,
          ),
          const SizedBox(height: DsSpace.sm),
          Text(
            deliveryExplanation(s, keepDays: keepDays),
            key: const Key('service-delivery-text'),
          ),
          const SizedBox(height: DsSpace.md),
          KeyValueList(
            semanticsId: 'service-delivery',
            items: [
              KeyValue('Адреса для повідомлень', s.url ?? '', id: 'url'),
              KeyValue(
                'Остання вдала доставка',
                Fmt.dateTime(d.lastConfirmedAt),
                id: 'last',
              ),
              KeyValue('Чекає подій', d.waitingText, id: 'waiting'),
              if (d.nextAttemptAt case final at?)
                KeyValue('Наступна спроба', Fmt.dateTime(at), id: 'next'),
              if (d.lastError case final why?)
                KeyValue('Чому не вдалося', why, id: 'error'),
            ],
          ),
          if (_checked case final done?) ...[
            const SizedBox(height: DsSpace.md),
            NoticeBanner(
              key: const Key('service-check'),
              tone: done.accepted ? StatusTone.success : StatusTone.error,
              text: done.message,
              onClose: () => setState(() => _checked = null),
            ),
          ],
          if (_moved) ...[
            const SizedBox(height: DsSpace.md),
            NoticeBanner(
              key: const Key('service-moved'),
              tone: StatusTone.warning,
              text:
                  'Адресу змінено, секрет підпису той самий. Якщо за новою '
                  'адресою тепер інша програма, замініть секрет: старий знає '
                  'попередня.',
              onClose: () => setState(() => _moved = false),
            ),
          ],
          const SizedBox(height: DsSpace.lg),
          const ActionButtons(only: _deliveryIds),
        ],
      ),
    );
  }

  Widget _accessCard(ServiceInfo s) {
    final key = s.key;
    return TitledCard(
      key: const Key('service-access'),
      icon: Icons.key_outlined,
      title: 'Доступ',
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          KeyValueList(
            semanticsId: 'service-access',
            items: [
              KeyValue('Права', s.rolesText, id: 'roles'),
              KeyValue(
                'Ключ доступу',
                key == null
                    ? ''
                    : '…${key.hint}, видано ${Fmt.dateTime(key.createdAt)}',
                id: 'key',
              ),
              KeyValue(
                'Востаннє звертався',
                Fmt.dateTime(key?.lastUsedAt),
                id: 'used',
              ),
            ],
          ),
          const SizedBox(height: DsSpace.lg),
          const ActionButtons(only: _accessIds),
        ],
      ),
    );
  }
}

/// The fields and the buttons the service declared (`ext.list`), to read: the
/// service itself changes them.
class _DeclaredCard extends ConsumerWidget {
  const _DeclaredCard({required this.service});

  final ServiceInfo service;

  static const _columns = [
    SimpleColumn('Де', id: 'where', width: FlexColumnWidth(3)),
    SimpleColumn('Що', id: 'what', width: IntrinsicColumnWidth()),
    SimpleColumn('Назва', id: 'label', width: FlexColumnWidth(3)),
    SimpleColumn('Ключ для програміста', id: 'key', width: FlexColumnWidth(3)),
  ];

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final declared = ref.watch(extDefinitionsProvider);
    final documents = ref.watch(documentTypesProvider).value ?? const [];
    final catalogs = ref.watch(catalogTypesProvider).value ?? const [];

    String place(ExtDefinition d, String? table) {
      switch (d.targetKind) {
        case ExtTargetKind.document:
          final type = documents.where((t) => t.code == d.target).firstOrNull;
          final part = type?.tables
              .where((t) => t.name == table)
              .firstOrNull
              ?.label;
          return [type?.label ?? d.target, ?part].join(', ');
        case ExtTargetKind.catalog:
          final type = catalogs.where((t) => t.code == d.target).firstOrNull;
          return type?.label ?? d.target;
        case null:
          return d.target;
      }
    }

    List<Widget> row(String where, String what, String label, String key) => [
      SimpleCell(where),
      SimpleCell(what),
      SimpleCell(label),
      SimpleCell(key),
    ];

    return TitledCard(
      key: const Key('service-declared'),
      icon: Icons.dashboard_customize_outlined,
      title: 'Що сервіс додав у документи й довідники',
      subtitle: 'Поля й кнопки змінює сам сервіс',
      child: AsyncView<List<ExtDefinition>>(
        value: declared,
        onRetry: () => ref.invalidate(extDefinitionsProvider),
        data: (all) {
          final rows = [
            for (final d in all)
              if (d.service == service.code) ...[
                for (final f in d.fields)
                  row(place(d, f.table), 'Поле', f.meta.label, f.meta.name),
                for (final a in d.actions)
                  row(place(d, null), 'Кнопка', a.label, a.code),
              ],
          ];
          return rows.isEmpty
              ? const Text(
                  'Нічого: своїх полів і кнопок сервіс не оголошував.',
                  key: Key('service-declared-none'),
                )
              : SimpleTable(
                  semanticsId: 'service.declared',
                  selectable: true,
                  columns: _columns,
                  rows: rows,
                );
        },
      ),
    );
  }
}
