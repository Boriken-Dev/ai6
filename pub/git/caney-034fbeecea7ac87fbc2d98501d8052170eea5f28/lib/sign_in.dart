/// Caney's sign-in screen alone.
///
/// [SignInScreen] takes the methods offered, one callback each, a brand and a background design, and knows no product's routes.
/// Passkeys go through [PasskeyAuthenticator] (`navigator.credentials.get` in a browser).
library;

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
        PasskeyRequest;
export 'src/sign_in/sign_in_screen.dart'
    show SignInScreen, signInMostTabs, signInNarrowWidth;
export 'src/sign_in/svg.dart' show SignInColour, SignInSvg, recolourSvg;
