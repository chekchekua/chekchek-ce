import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../../core/format/formatters.dart';
import '../../../core/routes.dart';
import '../../../core/ui/actions/app_action.dart';
import '../../../core/ui/actions/app_commands.dart';
import '../../../core/ui/actions/push_page.dart';
import '../../../core/ui/app_dialog/app_dialog.dart';
import '../../../core/ui/dense_table/dense_table.dart';
import '../../../core/ui/ds/ds.dart';
import '../../../core/ui/help_topic/help_topic.dart';
import '../../../core/ui/list_builder/list_builder.dart';
import '../../../core/ui/page_frame/page_frame.dart';
import '../service_actions.dart';
import '../service_delivery_texts.dart';
import '../services_api.dart';
import 'service_connect_dialog/service_connect_dialog.dart';

/// The help of the connected services (F1).
const servicesHelp = PageHelpTopic('connected-services');

/// «Адміністрування → Під'єднані сервіси»: the programs that work with this
/// database through the API (a CRM, a site): whether each is on, what it may
/// do, where its events go and whether they get there. Ins connects one, Enter
/// / F2 opens its card ([AppRoutes.connectedService]), Del switches it off or
/// on.
class ServicesPage extends ConsumerStatefulWidget {
  const ServicesPage({super.key});

  @override
  ConsumerState<ServicesPage> createState() => _ServicesPageState();
}

class _ServicesPageState extends ConsumerState<ServicesPage> {
  /// The dialog and the card give the keyboard back to the table.
  final _table = FocusNode(debugLabel: 'services-table');

  @override
  void dispose() {
    _table.dispose();
    super.dispose();
  }

  ConnectedServices? get _services => ref.read(connectedServicesProvider).value;

  Future<String?> _connect() async {
    final done = await showAppDialog<ConnectedService>(
      context,
      builder: (_) => ServiceConnectDialog(
        taken: [
          for (final s in _services?.items ?? const <ServiceInfo>[]) s.code,
        ],
      ),
    );
    if (!mounted) return null;
    ref.invalidate(connectedServicesProvider);
    if (done == null) {
      _table.requestFocus();
      return null;
    }
    // The card says what is next: the trial message, the address refused.
    await _open(done.code);
    return null;
  }

  Future<String?> _open(String code) async {
    await pushPage<void>(context, AppRoutes.connectedService(code));
    if (mounted) _table.requestFocus();
    return null;
  }

  List<AppAction> _actions(ServiceInfo? s) => [
    AppAction(
      id: 'create',
      label: 'Під\'єднати',
      icon: Icons.add_link,
      shortcut: AppCommands.create,
      primary: true,
      run: _connect,
    ),
    AppAction(
      id: 'open',
      label: 'Відкрити',
      shortcut: AppCommands.open,
      enabled: s != null,
      run: () => _open(s!.code),
    ),
    switchServiceAction(ref, s, keepDays: _services?.keepDays ?? 0),
  ];

  @override
  Widget build(BuildContext context) {
    ref.watch(servicesRefreshProvider);
    final services = ref.watch(connectedServicesProvider);
    return HelpTopicScope(
      topic: servicesHelp,
      child: PageFrame(
        title: 'Під\'єднані сервіси',
        subtitle:
            'CRM, сайт чи інша ваша програма, що читає дані цієї бази й '
            'дізнається про зміни в ній',
        copySubtitle: false,
        child: ListBuilder<ServiceInfo>(
          id: 'admin.services',
          focusNode: _table,
          value: services.whenData((s) => s.items),
          onRetry: () => ref.invalidate(connectedServicesProvider),
          rowKey: (s) => s.code,
          actions: _actions,
          emptyText:
              'Тут будуть ваші CRM, сайт чи інша програма, яка читає дані цієї '
              'бази й одразу дізнається про нові документи та зміни. '
              '${AppCommands.withKey(context, 'Під\'єднайте першу', AppCommands.create)}: '
              'програма дасть ключ доступу для програміста сервісу',
          rowTextStyle: (context, s) => s.disabled
              ? TextStyle(color: Theme.of(context).colorScheme.outline)
              : null,
          columns: _columns,
        ),
      ),
    );
  }

  static final _columns = <GridColumn<ServiceInfo>>[
    GridColumn(
      id: 'name',
      label: 'Назва',
      flex: 3,
      sortKey: 'name',
      card: RowCardPlace.title,
      value: (s) => s.name,
    ),
    GridColumn(
      id: 'code',
      role: ColumnRole.code,
      label: 'Код',
      sortKey: 'code',
      value: (s) => s.code,
    ),
    GridColumn(
      id: 'state',
      role: ColumnRole.code,
      label: 'Стан',
      sortKey: 'state',
      value: (s) => s.disabled ? 'вимкнено' : 'увімкнено',
    ),
    GridColumn(
      id: 'roles',
      label: 'Права',
      flex: 2,
      sortKey: 'roles',
      value: (s) => s.rolesText,
    ),
    GridColumn(
      id: 'url',
      label: 'Адреса для повідомлень',
      flex: 3,
      sortKey: 'url',
      value: (s) => s.url ?? '',
    ),
    GridColumn(
      id: 'delivery',
      label: 'Події',
      flex: 3,
      sortKey: 'delivery',
      card: RowCardPlace.state,
      value: (s) => s.disabled ? '' : s.delivery.stateLabel,
      builder: (context, s) =>
          s.disabled ? const SizedBox.shrink() : DeliveryBadge(s.delivery),
    ),
    GridColumn(
      id: 'lastConfirmedAt',
      role: ColumnRole.code,
      label: 'Остання доставка',
      sortKey: 'lastConfirmedAt',
      value: (s) => Fmt.dateTime(s.delivery.lastConfirmedAt),
      sortValue: (s) => s.delivery.lastConfirmedAt,
    ),
    GridColumn(
      id: 'waiting',
      role: ColumnRole.code,
      label: 'Чекає подій',
      sortKey: 'waiting',
      value: (s) => s.delivery.waitingText,
      sortValue: (s) => s.delivery.waiting,
    ),
  ];
}

/// The state of the delivery in its tone; the reason of the last failure shows
/// on hover, the time of the next attempt is on the card of the service.
class DeliveryBadge extends StatelessWidget {
  const DeliveryBadge(this.delivery, {super.key});

  final ServiceDelivery delivery;

  @override
  Widget build(BuildContext context) => StatusBadge(
    tone: delivery.tone,
    icon: noticeIconOf(delivery.tone),
    label: delivery.stateLabel,
    tooltip: delivery.lastError,
  );
}
