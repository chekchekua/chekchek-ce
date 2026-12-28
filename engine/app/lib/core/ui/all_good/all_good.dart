import 'package:material_ui/material_ui.dart';

import '../../theme/app_theme.dart';

/// «Усе гаразд» of a panel: a green tick and [text], what there is nothing left to
/// do about.
class AllGood extends StatelessWidget {
  const AllGood({super.key, required this.text});

  final String text;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 8),
      child: Row(
        children: [
          Icon(Icons.check_circle_outline, color: scheme.posted, size: 18),
          const SizedBox(width: 8),
          Expanded(child: Text(text)),
        ],
      ),
    );
  }
}
