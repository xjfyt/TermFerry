import UIKit
import UniformTypeIdentifiers
import WebKit

/// UIKit selection and presentation are confined to the main actor. The picker
/// never sends a document URL into the WebView, only metadata or an error.
@MainActor
final class DocumentPicker: NSObject, UIDocumentPickerDelegate, UIAdaptivePresentationControllerDelegate {
    private weak var host: UIViewController?
    weak var web: WKWebView?
    private let entry: URL
    private weak var controller: UIDocumentPickerViewController?
    private var pending: ((URL?) -> Void)?
    private var ticket: UUID?

    init(host: UIViewController, entry: URL) {
        self.host = host
        self.entry = entry
    }

    func show(ticket: UUID, export: URL?, selected: @escaping (URL?) -> Void) {
        guard let host, host.viewIfLoaded?.window != nil, host.presentedViewController == nil,
              web?.url == entry, pending == nil else { selected(nil); return }
        let picker = export.map { UIDocumentPickerViewController(forExporting: [$0], asCopy: true) }
            ?? UIDocumentPickerViewController(forOpeningContentTypes: [.data], asCopy: false)
        picker.delegate = self
        picker.allowsMultipleSelection = false
        picker.shouldShowFileExtensions = true
        self.ticket = ticket
        pending = selected
        controller = picker
        host.present(picker, animated: true)
        picker.presentationController?.delegate = self
    }

    func dismiss(_ id: UUID) {
        guard id == ticket else { return }
        controller?.dismiss(animated: false)
        ticket = nil
        pending = nil
        controller = nil
    }

    private func complete(_ sender: UIViewController, _ url: URL?) {
        guard sender === controller else { return }
        let completion = pending
        pending = nil
        controller = nil
        ticket = nil
        completion?(url)
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        complete(controller, urls.first)
    }

    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        complete(controller, nil)
    }

    func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
        complete(presentationController.presentedViewController, nil)
    }

    func notify(_ result: [String: Any]) {
        guard let web, web.url == entry else { return }
        web.callAsyncJavaScript("window.termferryFileResult?.(result)", arguments: ["result": result],
                                in: nil, in: .page, completionHandler: nil)
    }
}
