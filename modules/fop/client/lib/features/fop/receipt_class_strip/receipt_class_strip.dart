import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/module_sdk.dart';

import '../fop_api.dart';

/// The register every document that moves money writes.
const _moneyNature = 'money_nature';

/// Whether the form in [ctx] shows a posted document that moves money of a
/// payer whose income book reads it: of the single tax, or an entrepreneur on
/// the general system.
bool movesMoneyOfIncomeBook(DocumentFormContext ctx) {
  final org = ctx.ref.watch(orgProfileProvider);
  return (org.paysSingleTax || org.isFop) &&
      ctx.doc.id != null &&
      ctx.doc.isPosted &&
      ctx.meta.related.any(
        (r) => r.kind == RelatedKind.register && r.code == _moneyNature,
      );
}

/// Asks what the document is for the income book and saves it
/// (`fop.receipt.classify`).
Future<void> showReceiptClassDialog(
  BuildContext context, {
  required FopApi api,
  required String docId,
  required ReceiptClass info,
}) => showFormDialog<void>(
  context,
  id: 'receipt-class',
  title: 'Класифікація для книги обліку доходів',
  fields: [
    FieldMeta(
      name: 'kind',
      label: 'Чим є ці кошти',
      kind: FieldKind.enum_,
      required: true,
      enumValues: info.kinds,
    ),
    const FieldMeta(name: 'comment', label: 'Коментар', kind: FieldKind.text),
  ],
  initial: {'kind': info.kind},
  saveLabel: 'Записати',
  save: (v) => api.classifyReceipt(
    docId,
    kind: v['kind']! as String,
    comment: v['comment']?.toString().trim(),
  ),
);

/// A strip over a money document that the income book reads: the program
/// cannot tell whether the money is income (the month does not close until it
/// is said), or the accountant has said it. «Класифікувати» changes it.
class ReceiptClassStrip extends ConsumerWidget {
  const ReceiptClassStrip({super.key, required this.docId});

  final String docId;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final info = ref.watch(receiptClassProvider(docId)).value;
    if (info == null ||
        !info.applies ||
        !(info.needsDecision || info.isManual)) {
      return const SizedBox.shrink();
    }
    final singleTax = ref.watch(orgProfileProvider).paysSingleTax;
    return NoticeBanner(
      key: const Key('receipt-class-strip'),
      tone: info.needsDecision ? StatusTone.warning : StatusTone.neutral,
      strip: true,
      text: info.needsDecision
          ? '${singleTax ? 'Єдиний податок: невідомо' : 'Невідомо'}, чи є '
                'ці кошти доходом. Без відповіді місяць не закриється'
          : 'Книга обліку доходів: ${info.label}, за рішенням бухгалтера',
      actions: [
        TextButton(
          key: const Key('receipt-class-set'),
          onPressed: () => unawaited(
            showReceiptClassDialog(
              context,
              api: ref.read(fopApiProvider),
              docId: docId,
              info: info,
            ),
          ),
          child: const Text('Класифікувати'),
        ),
      ],
    );
  }
}

/// What the income book adds to the form of a money document: the strip and
/// the entry of «⋮».
final receiptClassExtension = DocumentExtension(
  statusBanner: (ctx) => movesMoneyOfIncomeBook(ctx)
      ? ReceiptClassStrip(docId: ctx.doc.id!)
      : null,
  menu: (ctx) => [
    if (movesMoneyOfIncomeBook(ctx))
      DocumentMenuEntry(
        id: 'receiptClass',
        label: 'Класифікувати для книги доходів',
        icon: Icons.rule_outlined,
        onPressed: () => unawaited(_classify(ctx)),
      ),
  ],
);

Future<void> _classify(DocumentFormContext ctx) async {
  final context = ctx.context;
  final docId = ctx.doc.id!;
  final api = ctx.ref.read(fopApiProvider);
  try {
    final info = await api.receiptClass(docId);
    if (!context.mounted) return;
    await showReceiptClassDialog(context, api: api, docId: docId, info: info);
  } on Object catch (e) {
    if (context.mounted) showErrorSnack(context, e);
  }
}
