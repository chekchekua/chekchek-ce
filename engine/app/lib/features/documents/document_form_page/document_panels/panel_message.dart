import 'package:material_ui/material_ui.dart' hide LoadingIndicator;

import '../../../../core/ui/ds/ds.dart';

/// One line of text (and an optional button) in a panel that may be only ~60 px
/// high: a dense, neutral [NoticeBanner].
class PanelMessage extends StatelessWidget {
  const PanelMessage({super.key, required this.text, this.action});

  final String text;
  final Widget? action;

  @override
  Widget build(BuildContext context) => Align(
    alignment: Alignment.topCenter,
    // In a narrow window (a form beside a module's panel, 760 px) a draft's
    // panel is low: a two-line message scrolls instead of overflowing («…
    // (Ctrl+Shift+Enter)» is longer).
    child: SingleChildScrollView(
      padding: const EdgeInsets.all(DsSpace.md),
      child: NoticeBanner(
        tone: StatusTone.neutral,
        dense: true,
        text: text,
        actions: [?action],
      ),
    ),
  );
}
