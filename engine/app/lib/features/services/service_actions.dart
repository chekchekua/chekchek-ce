import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/ui/actions/app_action.dart';
import '../../core/ui/actions/app_commands.dart';
import '../auth/auth_api.dart';
import 'service_delivery_texts.dart';
import 'services_api.dart';

/// «Вимкнути» / «Увімкнути» (Del) of a service, in the list and in its card.
/// Nothing is deleted: the user of the service is disabled
/// (`user.disable`), so its key does not work and no event is sent.
AppAction switchServiceAction(
  WidgetRef ref,
  ServiceInfo? service, {
  required int keepDays,
}) {
  final on = service == null || !service.disabled;
  return AppAction(
    id: 'markDeletion',
    label: on ? 'Вимкнути' : 'Увімкнути',
    shortcut: AppCommands.markDeletion,
    enabled: service != null,
    destructive: on,
    confirm: on
        ? switchingOffText(service?.name ?? '', keepDays: keepDays)
        : null,
    run: () async {
      // The list belongs to the session: it is read again even if the page is
      // gone by the time the server answers.
      final session = ProviderScope.containerOf(ref.context, listen: false);
      final api = ref.read(authApiProvider);
      final s = service!;
      on ? await api.userDisable(s.user.id) : await api.userEnable(s.user.id);
      session.invalidate(connectedServicesProvider);
      return 'Сервіс «${s.name}» ${on ? 'вимкнено' : 'увімкнено'}';
    },
  );
}
