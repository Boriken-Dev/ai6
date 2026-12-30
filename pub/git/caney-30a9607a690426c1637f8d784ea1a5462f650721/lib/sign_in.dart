/// Caney's sign-in screen alone.
///
/// [SignInFlow] is the app's half of a sign-in over a [SignInBackend]; [SignInScreen] is the screen under it.
/// [SignInScreen] takes the methods offered, one callback each, a brand and a background design, and knows no product's routes.
/// [SignOutFlow] stands while a host is told that a session has ended.
/// Passkeys go through [PasskeyAuthenticator] (`navigator.credentials.get` in a browser).
library;

export 'src/sign_in/backend.dart';
export 'src/sign_in/background.dart'
    show
        SignInBackdrop,
        SignInBackground,
        SignInGradient,
        contrastRatio,
        panelOpacityFor,
        signInLabelMaxHeight,
        signInLabelMaxWidth;
export 'src/sign_in/model.dart';
export 'src/sign_in/passkey.dart'
    show
        PasskeyAssertion,
        PasskeyAuthenticator,
        PasskeyCancelled,
        PasskeyRequest,
        PasskeySiteRefused;
export 'src/sign_in/sign_in_flow.dart' show SignInFlow;
export 'src/sign_in/sign_in_screen.dart'
    show SignInScreen, signInMostTabs, signInNarrowWidth;
export 'src/sign_in/sign_out_flow.dart' show SignOutFlow;
export 'src/sign_in/svg.dart' show SignInColour, SignInSvg, recolourSvg;
