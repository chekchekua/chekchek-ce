import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/ui/ds/ds.dart';

/// A text for the programmer of a service: its key, its secret, the address of
/// the program.
class ServiceSecret {
  const ServiceSecret({
    required this.id,
    required this.label,
    required this.text,
    required this.copyLabel,
    required this.copied,
  });

  const ServiceSecret.key(String text)
    : this(
        id: 'key',
        label: 'Ключ доступу',
        text: text,
        copyLabel: 'Скопіювати ключ',
        copied: 'Ключ скопійовано',
      );

  const ServiceSecret.secret(String text)
    : this(
        id: 'secret',
        label: 'Секрет підпису',
        text: text,
        copyLabel: 'Скопіювати секрет',
        copied: 'Секрет скопійовано',
      );

  const ServiceSecret.programUrl(String text)
    : this(
        id: 'program-url',
        label: 'Адреса програми для сервісу',
        text: text,
        copyLabel: 'Скопіювати адресу',
        copied: 'Адресу скопійовано',
      );

  /// The field `service-<id>`, its button `service-<id>-copy`.
  final String id;
  final String label;
  final String text;
  final String copyLabel;

  /// The message once it is in the clipboard.
  final String copied;
}

/// What the program shows once: every text read-only with «Скопіювати» under
/// it, and the warning that it will not be shown again. One traversal group, so
/// Tab goes through the buttons in order.
class ServiceSecretsView extends StatelessWidget {
  const ServiceSecretsView({super.key, required this.items});

  final List<ServiceSecret> items;

  Future<void> _copy(BuildContext context, ServiceSecret item) async {
    await Clipboard.setData(ClipboardData(text: item.text));
    if (context.mounted) showSnack(context, item.copied);
  }

  @override
  Widget build(BuildContext context) => FocusTraversalGroup(
    child: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const NoticeBanner(
          key: Key('service-once'),
          tone: StatusTone.warning,
          text:
              'Скопіюйте зараз і передайте програмістові сервісу: вдруге '
              'програма цього не покаже. Загубили — замініть на новий у картці '
              'сервісу.',
        ),
        for (final (i, item) in items.indexed) ...[
          const SizedBox(height: DsSpace.lg),
          DsReadOnlyField(
            key: Key('service-${item.id}'),
            label: item.label,
            text: item.text,
          ),
          const SizedBox(height: DsSpace.sm),
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: keyedAction(
              OutlinedButton.icon(
                key: Key('service-${item.id}-copy'),
                autofocus: i == 0,
                onPressed: () => unawaited(_copy(context, item)),
                icon: const Icon(Icons.copy, size: DsSize.iconMd),
                label: Text(item.copyLabel),
              ),
            ),
          ),
        ],
      ],
    ),
  );
}
