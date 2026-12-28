import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../../../core/diagnostics/client_diagnostics.dart';
import '../../../../core/providers.dart';
import '../../../../core/ui/actions/app_commands.dart';
import '../../../../core/ui/ds/ds.dart';
import '../../service_secrets_view.dart';

/// Shows a new key or secret of a service once, after the server made it. Enter
/// copies it, Ctrl+Enter and Esc close; no screenshot of a bug report is taken
/// while it is open.
class ServiceSecretDialog extends ConsumerStatefulWidget {
  const ServiceSecretDialog({
    super.key,
    required this.title,
    required this.secret,
  });

  final String title;
  final ServiceSecret secret;

  @override
  ConsumerState<ServiceSecretDialog> createState() =>
      _ServiceSecretDialogState();
}

class _ServiceSecretDialogState extends ConsumerState<ServiceSecretDialog> {
  late final ClientDiagnostics _diagnostics;

  @override
  void initState() {
    super.initState();
    _diagnostics = ref.read(clientDiagnosticsProvider)..showSecret(this);
  }

  @override
  void dispose() {
    _diagnostics.hideSecret(this);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AppDialog(
    key: const Key('service-secret-dialog'),
    semanticsId: 'service-secret',
    title: widget.title,
    fitContent: true,
    dismiss: DialogDismiss.none,
    primary: DialogPrimary.button(
      key: const Key('service-secret-done'),
      onPressed: () => Navigator.of(context).pop(),
      icon: Icons.check,
      label: Text(AppCommands.withKey(context, 'Готово', AppCommands.submit)),
    ),
    child: ServiceSecretsView(items: [widget.secret]),
  );
}
