part of 'setup_logic.dart';

/// Where the field of an `org.create` error path is entered: the step and the
/// field's key on it (a 1001 error is shown under the field that owns the
/// value, not at the bottom of some default step).
typedef SetupFieldRef = ({SetupStep step, String? field});

/// The wizard field for each `draft.organization` key.
const _organizationFields = {
  'name': 'requisites.shortName',
  'fullName': 'requisites.fullName',
  'edrpou': 'requisites.code',
  'kopfg': 'requisites.kopfg',
  'taxOffice': 'requisites.taxOffice',
  'address': 'requisites.address',
  'phone': 'requisites.phone',
  'email': 'requisites.email',
  'director': 'requisites.directorName',
  'directorName': 'requisites.directorName',
  'accountant': 'requisites.accountantName',
  'accountantName': 'requisites.accountantName',
  'directorRnokpp': 'requisites.directorRnokpp',
  'accountantRnokpp': 'requisites.accountantRnokpp',
  'zip': 'requisites.zip',
  'nameEn': 'requisites.nameEn',
  'addressEn': 'requisites.addressEn',
  'katottg': 'requisites.katottg',
  'koatuu': 'requisites.koatuu',
  'taxSystem': 'tax.taxSystem',
  'reportingFramework': 'policy.reportingFramework',
  'enterpriseCategory': 'policy.reportingFramework',
  'accountingStartDate': 'start.date',
};

/// The fields of the balance rows by the keys of `org.create`.
const _balanceFields = {
  'bankAccount': 'account',
  'cashDesk': 'kind',
  'curAmount': 'amountCur',
};

/// A name of an `org.create` error path with its index: `kveds[0]` →
/// (`kveds`, 0), `organization` → (`organization`, `null`).
typedef SetupPathPart = ({String name, int? index});

/// The names of the error path [path] after `draft.`
/// (`draft.modules.fop.kveds[0]` → `modules`, `fop`, `kveds[0]`).
List<SetupPathPart> setupPathParts(String path) {
  final rest = path.length > 6 ? path.substring(6) : '';
  return [
    for (final s in rest.split('.'))
      (
        name: s.split('[').first,
        index: int.tryParse(RegExp(r'\[(\d+)\]').firstMatch(s)?.group(1) ?? ''),
      ),
  ];
}

/// The cell [f] of the row [i] of the table [table] of «Реквізити»
/// (`activities[0].kved`); the table itself without a row.
String setupTableCell(String table, int? i, String f) =>
    i == null ? table : '$table[$i].$f';

/// The step and field for the `org.create` error [path] in draft [d] (`null` if
/// it is not a path of the draft); the part handles a path of its module
/// ([SetupPart.fieldOfPath]):
/// * `draft.organization.edrpou` → «Реквізити», `requisites.code`;
/// * `draft.bankAccounts[1].iban` → «Реквізити», the cell
///   `bankAccounts[1].iban` of the table of bank accounts (the request sends
///   its rows in order);
/// * `draft.organization.activities[0].kved` → the cell `activities[0].kved`;
/// * `draft.balances.cash[0].bankAccount` → «Залишки», the field `account` of
///   that row (`balances.cash.<uid>.account`);
/// * `draft.diiaCity.statusDate` → «Система оподаткування», the date.
SetupFieldRef? setupFieldOfPath(String? path, SetupDraft d) {
  if (path == null || !path.startsWith('draft')) return null;
  final segments = setupPathParts(path);
  for (final p in d.parts.all) {
    if (p.fieldOfPath?.call(segments, d) case final ref?) return ref;
  }
  final rest = path.length > 6 ? path.substring(6) : '';
  final parts = rest.split('.');
  final head = parts.first;
  final name = head.split('[').first;
  final index = int.tryParse(
    RegExp(r'\[(\d+)\]').firstMatch(head)?.group(1) ?? '',
  );
  final field = parts.length > 1 ? parts[1] : '';
  final fieldName = field.split('[').first;
  final fieldIndex = int.tryParse(
    RegExp(r'\[(\d+)\]').firstMatch(field)?.group(1) ?? '',
  );
  SetupFieldRef at(SetupStep step, [String? f]) => (step: step, field: f);
  switch (name) {
    case 'kind':
      return at(SetupStep.kind);
    case 'organization':
      if (fieldName == 'activities' || fieldName == 'kved') {
        return at(
          SetupStep.requisites,
          setupTableCell(activitiesTable, fieldIndex, 'kved'),
        );
      }
      final key = _organizationFields[fieldName];
      final step = switch (key?.split('.').first) {
        'tax' => SetupStep.tax,
        'policy' => SetupStep.policy,
        'start' => SetupStep.start,
        _ => SetupStep.requisites,
      };
      return at(step, key);
    case 'profile':
      return at(SetupStep.policy);
    case 'policy':
      // An option of the step: its field is named by its path
      // ([setupPolicyPath]); a row of a table option is the option.
      final field = rest.split('[').first;
      return at(SetupStep.policy, parts.length > 1 ? field : null);
    case 'accountingStartDate' || 'lockOpening':
      return at(SetupStep.start, 'start.date');
    case 'bankAccounts':
      return at(
        SetupStep.requisites,
        index == null
            ? null
            : setupTableCell(bankAccountsTable, index, fieldName),
      );
    case 'subaccounts':
      return at(SetupStep.chart);
    case 'balances' when fieldName == 'accounts':
      // A row of «Інші залишки» is a row of «Податки» or «Капітал і інше»
      // ([setupAccountRows]); its sum is the field «Сума».
      final sources = setupAccountRows(d);
      final source = fieldIndex != null && fieldIndex < sources.length
          ? sources[fieldIndex]
          : null;
      final field = switch (parts.length > 2 ? parts[2] : '') {
        'dr' || 'cr' || 'curAmount' || 'qty' => 'amount',
        'account' || 'sub1' when source?.table == 'taxes' => 'tax',
        final f => f,
      };
      return at(
        SetupStep.balances,
        source == null || field.isEmpty
            ? null
            : 'balances.${source.table}.${source.row['uid']}.$field',
      );
    case 'balances':
      final table = fieldName;
      final preStart = table == BalanceTab.preStart.name;
      final rows = preStart ? preStartRows(d) : d.rows('balances.$table');
      // A requisite of the new card (`….counterparty.ipn`) maps to the row's
      // field; its name maps to the field «Покупець» / «Постачальник».
      final rowField = switch (parts.length > 3 ? parts[2] : '') {
        'counterparty' when parts[3] == 'name' => 'counterparty',
        'counterparty' => parts[3],
        // The card of an item or of an employee: its name is the field of the
        // row, its other requisites are fields of their own.
        'item' || 'employee' when parts[3] == 'name' => parts[2],
        'item' || 'employee' => parts[3],
        _ when parts.length <= 2 => '',
        _ when preStart && (parts[2] == 'dr' || parts[2] == 'cr') => 'amount',
        _ => parts.length > 2 ? parts[2] : '',
      };
      final uid = fieldIndex != null && fieldIndex < rows.length
          ? rows[fieldIndex]['uid']
          : null;
      return at(
        SetupStep.balances,
        uid == null || rowField.isEmpty
            ? null
            : 'balances.$table.$uid.${_balanceFields[rowField] ?? rowField}',
      );
    case 'cashDesk' when fieldName == 'limit':
      return at(SetupStep.balances, cashDeskLimitPath);
    case 'cashDesk' || 'warehouse':
      return at(SetupStep.balances);
    case 'diiaCity':
      return at(SetupStep.tax, switch (fieldName) {
        'statusDate' => 'tax.diiaCityStatusDate',
        'specialFrom' => 'tax.diiaCitySpecialFrom',
        'startup' => 'tax.diiaCityStartup',
        'defenceCity' => 'tax.diiaCityDefenceCity',
        _ => null,
      });
    // A path of a module part that no part claims: its values are on the
    // balances.
    case 'modules':
      return at(SetupStep.balances);
  }
  return at(SetupStep.summary);
}

/// The step where the field of an `org.create` error path is entered
/// ([setupFieldOfPath]); `null` for paths outside the draft.
SetupStep? setupStepOfPath(String? path, SetupDraft d) =>
    setupFieldOfPath(path, d)?.step;
