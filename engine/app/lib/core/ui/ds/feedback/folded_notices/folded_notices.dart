import 'package:material_ui/material_ui.dart';

import '../../../../models/server_notice.dart';
import '../server_notices/server_notices.dart';

/// The notices of the server over the content of a screen (the warnings of a
/// document or a card, the notices of a report), which never take over the
/// screen: otherwise eight of them of four lines each fill a 1280×700 window
/// and put the fields, the table and the totals out of reach. One cause
/// is said once ([noticesByCause]). Of more than [keep] causes the first is
/// shown with «Ще N»; pressing it shows all of them, with everybody they are
/// about, in a separately scrolling box no taller than [share] of the window.
///
/// [noticesKey] is the key of the [ServerNotices]; the button has it with the
/// suffix `-more`. [strip] and [dense] are as in [ServerNotices].
class FoldedNotices extends StatefulWidget {
  const FoldedNotices(
    this.notices, {
    super.key,
    required this.noticesKey,
    this.keep = 2,
    this.strip = false,
    this.dense = false,
  });

  final List<ServerNotice> notices;
  final String noticesKey;

  /// So many causes are shown whole.
  final int keep;
  final bool strip;
  final bool dense;

  /// The largest share of the window height that the open list takes; it
  /// scrolls inside.
  static const double share = 0.25;

  @override
  State<FoldedNotices> createState() => _FoldedNoticesState();
}

class _FoldedNoticesState extends State<FoldedNotices> {
  bool _open = false;

  @override
  Widget build(BuildContext context) {
    final causes = noticesByCause(widget.notices);
    final more = causes.length > widget.keep ? causes.length - 1 : 0;
    final folds = more > 0 || causes.any((c) => c.folds);
    final notices = ServerNotices(
      _open || more == 0 ? widget.notices : causes.first.items,
      key: Key(widget.noticesKey),
      strip: widget.strip,
      dense: widget.dense,
      unfolded: _open,
      actions: [
        if (folds)
          TextButton(
            key: Key('${widget.noticesKey}-more'),
            onPressed: () => setState(() => _open = !_open),
            child: Text(
              _open
                  ? 'Згорнути'
                  : more > 0
                  ? 'Ще $more'
                  : 'Показати всіх',
            ),
          ),
      ],
    );
    if (!_open || !folds) return notices;
    return ConstrainedBox(
      constraints: BoxConstraints(
        maxHeight: MediaQuery.sizeOf(context).height * FoldedNotices.share,
      ),
      child: SingleChildScrollView(child: notices),
    );
  }
}
