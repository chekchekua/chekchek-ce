import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';

import '../../routes.dart';
import '../actions/app_commands.dart';
import '../ds/ds.dart';

/// What a screen is about, for «?» / F1 and the help buttons of forms
/// («Довідка про документ» opens the module page at the
/// anchor `#doc-<code>`).
sealed class HelpTopic {
  const HelpTopic();
}

/// A document type: the page that has the heading `{#doc-<type>}`.
final class DocumentHelpTopic extends HelpTopic {
  const DocumentHelpTopic(this.type, {this.module});

  final String type;
  final String? module;
}

/// A report: the page of its module, at the heading named like the report
/// or at «Звіти».
final class ReportHelpTopic extends HelpTopic {
  const ReportHelpTopic(this.code, {this.module, this.label});

  final String code;
  final String? module;
  final String? label;
}

/// A catalog: the page of its module, at the heading named like the
/// catalog or at «Довідники».
final class CatalogHelpTopic extends HelpTopic {
  const CatalogHelpTopic(this.type, {this.module, this.label});

  final String type;
  final String? module;
  final String? label;
}

/// A fixed page (a special screen: Z-report import, costing, FOP panel).
final class PageHelpTopic extends HelpTopic {
  const PageHelpTopic(this.page, {this.anchor});

  final String page;
  final String? anchor;
}

/// The address of the help about [topic]; [section] is the business section the
/// user is in.
typedef HelpLocator = String Function(HelpTopic topic, {String? section});

/// The help of `features/help`, passed to the screens and the modules (the core
/// cannot import features). Without it (a widget shown on its own, as in some
/// tests) a topic keeps the address that the help viewer resolves itself.
final helpLocatorProvider = Provider<HelpLocator>(
  (ref) => helpLocationUnresolved,
);

/// The address of [topic] without the help index: the help viewer resolves it
/// once it loads (`/help?anchor=doc-…&section=…`).
String helpLocationUnresolved(HelpTopic topic, {String? section}) {
  return switch (topic) {
    DocumentHelpTopic(:final type) => AppRoutes.helpFor(
      anchor: 'doc-$type',
      section: section,
    ),
    PageHelpTopic(:final page, :final anchor) => AppRoutes.help(
      page,
      anchor: anchor,
      section: section,
    ),
    _ => AppRoutes.helpFor(section: section),
  };
}

/// The help topic of the screen that is currently open (set by
/// [HelpTopicScope]).
class ContextHelpNotifier extends Notifier<HelpTopic?> {
  Object? _owner;

  @override
  HelpTopic? build() => null;

  void set(Object owner, HelpTopic? topic) {
    // Callbacks run after a frame: the container may be gone already.
    if (!ref.mounted) return;
    _owner = owner;
    state = topic;
  }

  /// Clears the topic only when [owner] set it (a newer screen may have
  /// replaced it already).
  void clear(Object owner) {
    if (!ref.mounted || !identical(_owner, owner)) return;
    _owner = null;
    state = null;
  }
}

final contextHelpProvider = NotifierProvider<ContextHelpNotifier, HelpTopic?>(
  ContextHelpNotifier.new,
);

/// Declares the help topic of the screen below it for «?» / F1.
class HelpTopicScope extends ConsumerStatefulWidget {
  const HelpTopicScope({super.key, required this.topic, required this.child});

  final HelpTopic? topic;
  final Widget child;

  @override
  ConsumerState<HelpTopicScope> createState() => _HelpTopicScopeState();
}

class _HelpTopicScopeState extends ConsumerState<HelpTopicScope> {
  late final ContextHelpNotifier _notifier;

  void _publish() {
    final topic = widget.topic;
    // Providers may not change during build: publish after the frame.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _notifier.set(this, topic);
    });
  }

  @override
  void initState() {
    super.initState();
    _notifier = ref.read(contextHelpProvider.notifier);
    _publish();
  }

  @override
  void didUpdateWidget(HelpTopicScope old) {
    super.didUpdateWidget(old);
    if (!_sameTopic(old.topic, widget.topic)) _publish();
  }

  @override
  void dispose() {
    final notifier = _notifier;
    final owner = this;
    // Removing the topic during the unmount of the tree is a provider
    // change during build of the next screen; do it after the frame.
    WidgetsBinding.instance.addPostFrameCallback((_) => notifier.clear(owner));
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.child;
}

bool _sameTopic(HelpTopic? a, HelpTopic? b) => switch ((a, b)) {
  (final DocumentHelpTopic a, final DocumentHelpTopic b) => a.type == b.type,
  (final ReportHelpTopic a, final ReportHelpTopic b) => a.code == b.code,
  (final CatalogHelpTopic a, final CatalogHelpTopic b) => a.type == b.type,
  (final PageHelpTopic a, final PageHelpTopic b) =>
    a.page == b.page && a.anchor == b.anchor,
  (null, null) => true,
  _ => false,
};

/// «Можливості» button of a form or a special screen: opens the capability
/// page at the anchor of [topic].
class HelpTopicButton extends ConsumerWidget {
  const HelpTopicButton({
    super.key,
    required this.topic,
    this.section,
    this.label = 'Можливості',
    this.compact = false,
  });

  final HelpTopic topic;
  final String? section;
  final String label;

  /// Icon only (forms with many buttons).
  final bool compact;

  /// F1 opens the help (the shell binds it).
  static const helpKey = SingleActivator(LogicalKeyboardKey.f1);

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    void open() {
      context.go(ref.read(helpLocatorProvider)(topic, section: section));
    }

    if (compact) {
      return ToolbarIconButton(
        key: const Key('help-topic'),
        tooltip: AppCommands.withKey(context, label, helpKey),
        icon: Icons.help_outline,
        onPressed: open,
      );
    }
    return OutlinedButton.icon(
      key: const Key('help-topic'),
      onPressed: open,
      icon: const Icon(Icons.help_outline),
      label: Text(label),
    );
  }
}
