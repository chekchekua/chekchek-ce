import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../../core/api/job_runner.dart';
import '../../../core/models/models.dart';
import '../../../core/ui/app_dialog/app_dialog.dart';
import '../../../core/ui/diagnostic_view/diagnostic_view.dart';
import '../../../core/ui/ds/ds.dart';
import '../../../core/ui/error_view/error_view.dart';
import '../../../core/ui/job_progress/job_progress.dart';

/// Runs the full check of the books and returns what it found.
typedef IntegrityRun = Future<List<Diagnostic>> Function(JobControl control);

/// Shows «Перевірка обліку»: starts [run] at once, shows its progress with
/// «Скасувати», then what it found, each with its cause, advice and the
/// document to open. Closing the dialog stops the check.
Future<void> showIntegrityCheckDialog(
  BuildContext context, {
  required IntegrityRun run,
}) => showAppDialog<void>(
  context,
  builder: (context) => IntegrityCheckDialog(run: run),
);

/// The dialog of [showIntegrityCheckDialog].
class IntegrityCheckDialog extends StatefulWidget {
  const IntegrityCheckDialog({super.key, required this.run});

  final IntegrityRun run;

  @override
  State<IntegrityCheckDialog> createState() => _IntegrityCheckDialogState();
}

class _IntegrityCheckDialogState extends State<IntegrityCheckDialog> {
  /// The check now running; `null` when it is over.
  JobControl? _job;

  /// What the last finished check found.
  List<Diagnostic>? _found;

  /// Why there is no result: the error of the server or the cancellation.
  String? _stopped;

  @override
  void initState() {
    super.initState();
    unawaited(_run());
  }

  @override
  void dispose() {
    // Nobody waits for the result any more, so the server need not go on.
    if (_job case final job?) unawaited(job.cancel());
    super.dispose();
  }

  Future<void> _run() async {
    if (_job != null) return;
    final control = JobControl();
    setState(() {
      _job = control;
      _found = null;
      _stopped = null;
    });

    List<Diagnostic>? found;
    String? stopped;
    try {
      found = await widget.run(control);
    } on JobStopped catch (e) {
      stopped = e.cancelled ? 'Перевірку скасовано' : describeError(e);
    } on Object catch (e) {
      stopped = describeError(e);
    }

    if (mounted) {
      setState(() {
        _job = null;
        _found = found;
        _stopped = stopped;
      });
    } else {
      _job = null;
    }
    control.dispose();
  }

  @override
  Widget build(BuildContext context) => AppDialog(
    key: const Key('integrity-check-dialog'),
    title: 'Перевірка обліку',
    size: DialogSize.large,
    fitContent: true,
    closeButton: true,
    dismiss: DialogDismiss.close,
    actions: [
      OutlinedButton(
        key: const Key('integrity-check-again'),
        onPressed: _job == null ? _run : null,
        child: const Text('Перевірити ще раз'),
      ),
    ],
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const Text(
          'Програма перевіряє всі місяці організації: проводки й документи, '
          'регістри й рахунки, звіти між собою, сальдо після закриття. Дані '
          'не змінюються.',
        ),
        const SizedBox(height: DsSpace.lg),
        ..._state(context),
      ],
    ),
  );

  List<Widget> _state(BuildContext context) {
    if (_job case final job?) {
      return [JobProgressView(control: job, unit: 'Частина')];
    }
    if (_stopped case final text?) {
      return [
        NoticeBanner(
          key: const Key('integrity-check-stopped'),
          tone: StatusTone.warning,
          text: text,
        ),
      ];
    }
    final found = _found ?? const <Diagnostic>[];
    if (found.isEmpty) {
      return const [
        NoticeBanner(
          key: Key('integrity-check-none'),
          tone: StatusTone.success,
          text: 'Порушень і попереджень немає',
        ),
      ];
    }
    final errors = found
        .where((d) => d.severity == DiagnosticSeverity.error)
        .length;
    return [
      NoticeBanner(
        key: const Key('integrity-check-summary'),
        tone: errors > 0 ? StatusTone.error : StatusTone.warning,
        text:
            'Порушень — $errors, попереджень і підказок — '
            '${found.length - errors}',
      ),
      const SizedBox(height: DsSpace.lg),
      DiagnosticList(
        semanticsId: 'closing.integrity',
        diagnostics: found,
        onNavigate: () => Navigator.of(context).pop(),
        shrinkWrap: true,
      ),
    ];
  }
}
