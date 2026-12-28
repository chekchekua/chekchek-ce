/// Sends a print-ready HTML document to the printer.
///
/// On web the document is printed from a hidden frame through the browser's
/// print dialog; in an installed app on an iPhone or an iPad, where
/// `window.print()` does nothing, it opens in the system viewer instead
/// (`print_service_browser.dart`). On desktop it is written to a temporary file
/// and opened in the default browser, where it is printed with Ctrl+P. Returns
/// a Ukrainian message describing what happened.
///
/// The reconciliation printout of a regulated form (`openPrintout`: the values
/// of a built package) is not printed from a hidden frame of the client,
/// because `window.print()` holds the whole client until the print dialog
/// closes, and if the browser never shows the dialog (a browser driven by
/// automation), «Друк…» would spin forever and only a reload would help. It
/// opens in a new browser tab, and the accountant prints it there, like the PDF
/// of a document; a browser that blocks the new tab gets the frame.
library;

export 'print_failure.dart';
export 'print_service_io.dart'
    if (dart.library.js_interop) 'print_service_web.dart';
