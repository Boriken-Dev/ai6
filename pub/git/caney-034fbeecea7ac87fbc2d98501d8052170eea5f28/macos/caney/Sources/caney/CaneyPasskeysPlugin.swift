import AuthenticationServices
import Cocoa
import FlutterMacOS

/// Passkeys on macOS: the `caney/passkeys` channel's `get` asks AuthenticationServices for an assertion.
///
/// Arguments: `rpId`, `challenge` (bytes), `allowCredentials` (a list of bytes), `userVerification`. The answer is a map of bytes:
/// `credentialId`, `authenticatorData`, `clientDataJSON`, `signature` and `userHandle`. A dismissed sheet is the error code
/// `cancelled`.
@available(macOS 12.0, *)
public final class CaneyPasskeysPlugin: NSObject, FlutterPlugin,
  ASAuthorizationControllerDelegate, ASAuthorizationControllerPresentationContextProviding
{
  private var pending: FlutterResult?
  private var controller: ASAuthorizationController?
  private weak var registrar: FlutterPluginRegistrar?

  public static func register(with registrar: FlutterPluginRegistrar) {
    let channel = FlutterMethodChannel(
      name: "caney/passkeys", binaryMessenger: registrar.messenger)
    let instance = CaneyPasskeysPlugin()
    instance.registrar = registrar
    registrar.addMethodCallDelegate(instance, channel: channel)
  }

  public func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    guard call.method == "get" else {
      result(FlutterMethodNotImplemented)
      return
    }
    guard pending == nil else {
      result(FlutterError(code: "busy", message: "A passkey request is already open.", details: nil))
      return
    }
    guard let arguments = call.arguments as? [String: Any],
      let rpId = arguments["rpId"] as? String,
      let challenge = (arguments["challenge"] as? FlutterStandardTypedData)?.data
    else {
      result(FlutterError(code: "arguments", message: "rpId and challenge are required.", details: nil))
      return
    }
    let provider = ASAuthorizationPlatformPublicKeyCredentialProvider(
      relyingPartyIdentifier: rpId)
    let request = provider.createCredentialAssertionRequest(challenge: challenge)
    let allowed = (arguments["allowCredentials"] as? [FlutterStandardTypedData]) ?? []
    request.allowedCredentials = allowed.map {
      ASAuthorizationPlatformPublicKeyCredentialDescriptor(credentialID: $0.data)
    }
    switch arguments["userVerification"] as? String {
    case "required": request.userVerificationPreference = .required
    case "discouraged": request.userVerificationPreference = .discouraged
    default: request.userVerificationPreference = .preferred
    }
    pending = result
    let controller = ASAuthorizationController(authorizationRequests: [request])
    controller.delegate = self
    controller.presentationContextProvider = self
    self.controller = controller
    controller.performRequests()
  }

  public func presentationAnchor(for controller: ASAuthorizationController) -> ASPresentationAnchor
  {
    return registrar?.view?.window ?? NSApplication.shared.keyWindow ?? ASPresentationAnchor()
  }

  public func authorizationController(
    controller: ASAuthorizationController,
    didCompleteWithAuthorization authorization: ASAuthorization
  ) {
    guard
      let assertion = authorization.credential
        as? ASAuthorizationPlatformPublicKeyCredentialAssertion
    else {
      finish(FlutterError(code: "credential", message: "Not a passkey assertion.", details: nil))
      return
    }
    finish([
      "credentialId": FlutterStandardTypedData(bytes: assertion.credentialID),
      "authenticatorData": FlutterStandardTypedData(bytes: assertion.rawAuthenticatorData),
      "clientDataJSON": FlutterStandardTypedData(bytes: assertion.rawClientDataJSON),
      "signature": FlutterStandardTypedData(bytes: assertion.signature),
      "userHandle": FlutterStandardTypedData(bytes: assertion.userID),
    ])
  }

  public func authorizationController(
    controller: ASAuthorizationController, didCompleteWithError error: Error
  ) {
    if let failure = error as? ASAuthorizationError, failure.code == .canceled {
      finish(FlutterError(code: "cancelled", message: error.localizedDescription, details: nil))
    } else {
      finish(
        FlutterError(
          code: "failed", message: error.localizedDescription, details: "\(error)"))
    }
  }

  private func finish(_ value: Any?) {
    let result = pending
    pending = nil
    controller = nil
    result?(value)
  }
}
