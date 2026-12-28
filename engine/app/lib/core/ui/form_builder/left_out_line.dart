import 'package:material_ui/material_ui.dart';

/// The line that names the fields a form leaves out: «Ще 9 полів: внутрішній №,
/// ціни, оплатити до». It names as many of them as the width holds and closes
/// the list with «та інші», so that no name is cut in the middle.
class LeftOutLine extends StatelessWidget {
  const LeftOutLine({super.key, required this.head, required this.names});

  /// What stands before the names: «Ще 9 полів».
  final String head;
  final List<String> names;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) => Text(
      _fitting(context, box.maxWidth),
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
    ),
  );

  String _fitting(BuildContext context, double width) {
    final painter = TextPainter(
      textDirection: Directionality.of(context),
      textScaler: MediaQuery.textScalerOf(context),
      maxLines: 1,
    );
    final style = DefaultTextStyle.of(context).style;
    bool fits(String text) {
      painter
        ..text = TextSpan(text: text, style: style)
        ..layout();
      return painter.width.ceilToDouble() <= width;
    }

    try {
      final all = '$head: ${names.join(', ')}';
      if (fits(all)) return all;
      for (var n = names.length - 1; n > 0; n--) {
        final some = '$head: ${names.take(n).join(', ')} та інші';
        if (fits(some)) return some;
      }
      return head;
    } finally {
      painter.dispose();
    }
  }
}
