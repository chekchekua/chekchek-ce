/// The contract of a client module: everything that the client part of a module
/// takes from the program. A module folder (`features/<x>/`, and the package of
/// a module outside `engine/app/`) imports from the program this library only,
/// besides its own files:
///
/// ```dart
/// import 'package:oblik/module_sdk.dart';
/// ```
///
/// test/architecture/module_sdk_test.dart holds the rule. A name is here
/// because a module needs it; what a module must not reach stays out: the
/// screens of the program, the router, the login, the storage, the start of the
/// client. Before adding a line, look for a slot: a module adds to a screen of
/// the program through its slot, not by building the screen from parts.
///
/// Every line of the contract is a promise: taking a name away or changing its
/// meaning breaks the modules that others write. So a file that also has
/// internals is exported with `show`; a file that is one component, or a
/// vocabulary (the models, the design system), is exported whole.
library;

// ---- the module and its slots ----------------------------------------------

/// What a module declares: its code, its name, its pages and its additions.
export 'core/modules/client_module.dart';

/// The additions themselves (`<slot>.add(…)`, `<slot>.on(code, …)`), and a slot
/// for a module that lets other modules add to its own screen.
export 'core/modules/slot.dart';

/// The modules that are on: a module that has a slot reads the additions here.
export 'core/modules/active_modules.dart'
    show ActiveModules, activeModulesProvider;

/// The card of a catalog item: a panel, tabs, buttons, fields around the
/// form (`catalogCard`).
export 'features/catalogs/catalog_extensions.dart'
    show CatalogExtension, CatalogFormContext, CatalogSideTab;
export 'features/catalogs/catalog_slots.dart' show catalogCard;

/// «Закриття періоду»: the reports and the buttons of a month.
export 'features/closing/closing_slots.dart'
    show ClosingExtension, ClosingMonthContext, ClosingReport, closingPage;

/// The dashboard: a panel, and which changes its figures follow.
export 'features/dashboard/dashboard_slots.dart'
    show
        DashboardKey,
        DashboardPanel,
        DashboardPanelContext,
        DashboardPlace,
        dashboardChanged,
        dashboardPanel;

/// The document form (`documentForm`) and the journal of a document type
/// (`documentJournal`). An addition reads and changes the open document through
/// its editor ([DocumentFormContext.editor]).
export 'features/documents/document_editor.dart' show DocumentEditor;
export 'features/documents/document_extensions.dart'
    show DocumentExtension, DocumentFormContext, DocumentMenuEntry;
export 'features/documents/document_slots.dart'
    show JournalCommand, documentForm, documentJournal;

/// The package of a regulated form: a strip over its actions, and what follows
/// an export. The form and its period come in the context.
export 'features/regforms/regform_slots.dart'
    show
        OwnTaxCalendar,
        RegformContext,
        RegformPanel,
        RegformRemedy,
        ownTaxCalendar,
        regformPanel,
        regformRemedy;

/// Where a file of the regulated reporting goes (a module that exports an XML
/// of its own saves it the same way, and a test replaces it once).
export 'features/regforms/regforms_output.dart'
    show RegOutput, regOutputProvider;

/// The screen a module draws for its processor.
export 'features/sections/section_slots.dart'
    show ProcessorButton, ProcessorScreen, processorScreen;

/// The wizard «Нове підприємство»: a part of a step or a step of its own, the
/// draft it edits, the fields it draws and the checks it answers.
export 'features/setup/setup_fields.dart'
    show setupDateField, setupFlagField, setupListField, setupTextField;
export 'features/setup/setup_logic.dart'
    show
        BalanceTab,
        SetupDraft,
        SetupFieldRef,
        SetupPathPart,
        SetupStep,
        StepCheck,
        WizardTax,
        activitiesTable,
        diiaCityResident,
        draftAmount,
        draftEntered,
        draftNonZero,
        draftWire,
        hasBalanceRows,
        onGeneralSystem,
        paysSingleTax,
        asksCouncilRate,
        councilDecisionPath,
        councilPercentPath,
        councilRatePath,
        registrationDatePath,
        setupTableCell;
export 'features/setup/setup_slots.dart'
    show
        SetupBalanceTab,
        SetupBankAccount,
        SetupNext,
        SetupPart,
        SetupPartContext,
        SetupSummaryRow,
        SetupTip,
        SetupTips,
        setupPart;

// ---- the server ------------------------------------------------------------

/// Calls of the module's own methods, and the errors they answer with.
export 'core/rpc/rpc_client.dart'
    show FieldMessage, Rpc, RpcErrorCode, RpcException, RpcOutcome, RpcRequest;

/// The common methods (`doc.*`, `catalog.*`, `report.*`) with typed answers.
export 'core/api/ledger_api.dart' show LedgerApi;

/// One command at a time: a second press while the first call runs is dropped.
export 'core/call_gate.dart' show CallGate;

/// Reading the JSON of an answer: by the generated models of the module
/// (`tool/server_api.dart`), and by hand.
export 'core/api/answer.dart';
export 'core/json.dart';

/// A server enum value from its wire code.
export 'core/wire_enum.dart' show parseWire;

/// The errors of fields (1001), and the check of a form before the call.
export 'core/validation/form_validation.dart' show clientValidationError;
export 'core/validation/validation_errors.dart'
    show ValidationError, ValidationErrors;

// ---- the session -----------------------------------------------------------

/// The server and its metadata.
export 'core/providers.dart'
    show
        apiProvider,
        catalogTypeProvider,
        documentTypeProvider,
        documentTypesProvider,
        metaModelOf,
        metaModelProvider,
        policyOptionsProvider,
        reportMetaProvider,
        reportsMetaProvider,
        rpcProvider,
        systemInfoProvider;

/// The organization, the working period and the business day.
export 'core/session.dart'
    show
        WorkingPeriodNotifier,
        activeOrgIdProvider,
        activeOrganizationFutureProvider,
        activeOrganizationProvider,
        businessTodayProvider,
        organizationCatalog,
        organizationsProvider,
        workingPeriodProvider;

/// An answer kept while the session lasts, and no longer.
export 'core/session_epoch.dart' show keepForSession;

/// An answer read again when the books change.
export 'core/reload_on_changes.dart' show reloadOnChanges;

/// The lock date of the organization.
export 'core/period_lock.dart'
    show defaultOpeningDate, isDateLocked, lockDateProvider;

/// Whether the user may run a command, and why not.
export 'core/server_permits.dart'
    show Permit, catalogPermit, createDocumentPermit, methodPermit;

/// The menu of the user: the name the server gives to a screen of the module,
/// and a new reading of it after a change of the organization; the kind and the
/// tax system of the organization that decide what the menu shows.
export 'core/menu.dart' show orgProfileProvider, sectionsProvider;

/// What the user chose for a screen (the width of a pane, «Показати всі
/// розділи»), kept in the database.
export 'core/ui_prefs.dart'
    show UiPrefKeys, interfacePrefsProvider, layoutPrefsProvider;

// ---- the models and the formats --------------------------------------------

/// What the server describes: the documents, the catalogs, the reports, the
/// fields, the notices, and the enums of its API.
export 'core/models/catalog_codes.dart';
export 'core/models/models.dart';
export 'core/models/org_profile.dart';
export 'core/models/sections.dart' show MenuItemKind, MenuObject, SectionInfo;

/// Exact sums, dates, periods and words with numbers, as every screen shows
/// them.
export 'core/format/calendar_date.dart';
export 'core/format/decimal.dart';
export 'core/format/formatters.dart';
export 'core/format/period.dart';
export 'core/format/plural.dart' show counted;
export 'core/format/requisites.dart' show rnokppWarning;
export 'core/format/search_text.dart' show searchFold;

// ---- the pages and the commands --------------------------------------------

/// The addresses of the pages of the program. A module keeps its own in its
/// `<x>_routes.dart`.
export 'core/routes.dart';

/// The page of a menu item and the page opened over another one.
export 'core/ui/actions/push_page.dart' show pushPage;
export 'core/ui/page_frame/page_frame.dart' show PageBack, PageFrame;
export 'core/ui/page_transition/page_transition.dart' show MenuPage;

/// The commands of a page: the buttons, their keys, «⋮», the menu of a row.
export 'core/ui/actions/action_buttons/action_buttons.dart';
export 'core/ui/actions/action_host/action_host.dart';
export 'core/ui/actions/action_menu/action_menu.dart' show ActionMoreButton;
export 'core/ui/actions/action_target/action_target.dart';
export 'core/ui/actions/app_action.dart';
export 'core/ui/actions/app_commands.dart';

/// Typed data is not lost: the question before leaving a page or the browser.
export 'core/ui/unload_guard.dart' show LeaveGuards, LeaveQuestion, UnloadGuard;
export 'core/ui/unsaved_guard/unsaved_guard.dart';

/// The help of a page: «?», F1.
export 'core/ui/help_topic/help_topic.dart'
    show HelpTopicButton, HelpTopicScope, PageHelpTopic;

// ---- the parts of a screen -------------------------------------------------

/// The design system: the buttons, the fields, the panels, the tokens.
export 'core/ui/ds/ds.dart';

/// The colours of the accounting states over the theme (`scheme.posted`).
export 'core/theme/app_theme.dart' show AccountingColors, AppTheme;

/// Loading, an error, nothing to show.
export 'core/ui/all_good/all_good.dart';
export 'core/ui/async_view/async_view.dart';
export 'core/ui/error_view/error_view.dart'
    show
        ErrorBanner,
        ErrorPanel,
        describeError,
        errorDetailsOf,
        errorDiagnosticsText,
        errorSnackText,
        showErrorSnack,
        showInfoSnack;

/// Tables, lists and the list beside its details.
export 'core/ui/column_policy.dart' show ColumnPolicy;
export 'core/ui/dense_table/dense_table.dart';
export 'core/ui/list_builder/list_builder.dart';
export 'core/ui/overflow_text/overflow_text.dart';
export 'core/ui/split_pane/split_pane.dart' show SplitPane, SplitPrefs;

/// Forms from the metadata of the server, the fields, the dialogs, the order
/// of the keyboard.
export 'core/ui/app_dialog/app_dialog.dart' show DialogHost, showAppDialog;
export 'core/ui/fields/field_editor/field_editor.dart'
    show EnterSubmits, FieldEditor;
export 'core/ui/first_focus.dart';
export 'core/ui/form_builder/form_builder.dart'
    show FormBuilder, FormBuilderState;
export 'core/ui/form_builder/form_model.dart';
export 'core/ui/form_dialog/form_dialog.dart'
    show FormDialog, FormDialogAction, FormDialogScope, showFormDialog;
export 'core/ui/form_grid/form_body.dart' show FormBody;
export 'core/ui/pickers/pickers.dart'
    show PickerScaffold, pickCatalogItem, showPageBoundDialog;
export 'core/ui/tab_order.dart';

/// Files: choosing a statement, saving, showing an XML.
export 'core/ui/file_saver.dart' show saveBytesFile, saveTextFile;
export 'core/ui/statement_file.dart'
    show
        PickedFile,
        StatementPicker,
        statementPickerProvider,
        validateStatementFile;
export 'core/ui/xml_viewer/xml_viewer.dart'
    show highlightXml, prettyXml, showXmlViewer;

// ---- the objects of the program inside a module ----------------------------

/// Documents: the state, the latest of some types, those a screen has made.
export 'core/ui/document_status.dart' show DocStatusBadge;
export 'core/ui/made_documents.dart';
export 'core/ui/recent_documents/recent_documents.dart'
    show RecentDocumentsTable, recentIdsMax;

/// Catalog items: the card and the history over a page, the entries of an
/// object and the documents of a party for a panel of its card.
export 'core/ui/catalog_card.dart'
    show CatalogHistoryOpener, catalogHistoryOpenerProvider, openCatalogItem;
export 'core/ui/catalog_panels/object_entries_panel.dart'
    show ObjectEntriesPanel, menuReportsRunnable, objectEntriesShown;
export 'core/ui/catalog_panels/party_documents_panel.dart'
    show PartyDocumentsPanel;

/// Reports: a formed one inside a page, and the parameters of the session.
export 'core/ui/report/embedded_report.dart';
export 'core/ui/report/period_report_view.dart'
    show PeriodReportKey, PeriodReportView;
export 'core/ui/report/report_logic.dart' show defaultReportParams;

/// The remarks of the server with their cause, fix and link.
export 'core/ui/diagnostic_view/diagnostic_view.dart'
    show DiagnosticList, DiagnosticTile, openLink;

/// Print forms (PDF) of a document or a report, and the printout of a
/// regulated form.
export 'core/print/print_actions.dart'
    show
        DocumentPrint,
        PrintTarget,
        ReportPrint,
        openPrintForm,
        pdfOpenerProvider;
export 'core/print/print_service.dart' show openPrintout;
