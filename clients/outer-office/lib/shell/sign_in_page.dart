import 'package:caney/appearance.dart' show BrandWidgets;
import 'package:caney/sign_in.dart';
import 'package:material_ui/material_ui.dart';

import '../main.dart';
import '../settings/gateway_address.dart';
import '../theme/oo_backdrop.dart';
import '../theme/oo_looks.dart';
import '../theme/oo_tokens.dart';
import 'sign_in_backend.dart';
import 'sign_in_passkeys.dart';

/// The first page of a board with no sign-in: caney's [SignInFlow] over [OoSignInBackend], with
/// the wallpaper, the wordmark, this app's words and the notice of why the last sign-in or Run
/// ended. The flow and the backend keep no password, code or token; the board keeps the waiting
/// sign-in's token in memory.
class SignInPage extends StatefulWidget {
  const SignInPage({required this.board, super.key});

  final MissionBoard board;

  @override
  State<SignInPage> createState() => _SignInPageState();
}

class _SignInPageState extends State<SignInPage> {
  // One of each for as long as the page stands: a new backend begins the flow again.
  late OoSignInBackend _backend = OoSignInBackend(widget.board);
  late GatewayPasskeys _passkeys = _passkeysFor(widget.board);

  static GatewayPasskeys _passkeysFor(MissionBoard board) =>
      GatewayPasskeys(board.passkeyAuthenticator, board.apiOrigin);

  @override
  void didUpdateWidget(SignInPage old) {
    super.didUpdateWidget(old);
    if (!identical(old.board, widget.board)) {
      _backend = OoSignInBackend(widget.board);
      _passkeys = _passkeysFor(widget.board);
    }
  }

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: _backend.ticketButton,
    builder: (context, ticketButton, _) => OoWallpaperBuilder(
      tokens: OoTokens.of(context),
      builder: (context, wallpaper) => _flow(context, ticketButton, wallpaper),
    ),
  );

  Widget _flow(
    BuildContext context,
    SignInMethodKind? ticketButton,
    ImageProvider? wallpaper,
  ) {
    final tokens = OoTokens.of(context);
    final why = widget.board.loginError;
    final passwordToo =
        widget.board.pendingSignIn != null &&
        widget.board.pendingMethods.contains('password');
    return SignInFlow(
      backend: _backend,
      brand: ooBrand.signIn(),
      // The board swaps this page for the app once it has signed in.
      onSignedIn: () {},
      strings: _stringsWith(ticketButton),
      reasonText: _reasonText,
      labels: {?ticketButton: 'This computer'},
      background: signInBackground(tokens, wallpaper),
      // The account is a directory name or an e-mail address.
      accountHints: const [AutofillHints.username, AutofillHints.email],
      notice: switch (why) {
        final why? => SignInNotice(message: why),
        null when passwordToo => const SignInNotice(
          message:
              'That was accepted. This sign-in asks for your password too.',
          error: false,
        ),
        null => null,
      },
      passkeys: _passkeys,
      frame: switch (widget.board.changeGateway) {
        null => null,
        final change => (context, panel) => Stack(
          children: [
            panel,
            SafeArea(
              child: Align(
                alignment: Alignment.bottomCenter,
                child: TextButton(
                  key: const ValueKey('change-gateway'),
                  onPressed: change,
                  child: Text(
                    '${widget.board.apiOrigin.authority} · Change gateway',
                  ),
                ),
              ),
            ),
          ],
        ),
      },
    );
  }
}

const _organizationNote =
    'Continue with the account authenticated by your organization.';
const _organizationButton = 'Continue with organization sign-in';
const _ticketNote =
    'Continue with the account you are signed in to this computer with.';
const _ticketButton = "Use this computer's account";

/// The words of the page, with those of the computer's ticket on the button [ticket].
SignInStrings _stringsWith(SignInMethodKind? ticket) => _strings(
  certificate: ticket == SignInMethodKind.certificate,
  proxy: ticket == SignInMethodKind.proxy,
);

/// One for each thing a person may be told that caney's own do not say. [certificate] and
/// [proxy]: whether that button is the ticket's.
SignInStrings _strings({
  required bool certificate,
  required bool proxy,
}) => SignInStrings(
  submit: 'Continue',
  waitMessage: 'Too many sign-in tries.',
  certificateNote: certificate ? _ticketNote : _organizationNote,
  certificateButton: certificate ? _ticketButton : _organizationButton,
  certificateRetry: certificate ? _ticketButton : _organizationButton,
  proxyNote: proxy ? _ticketNote : _organizationNote,
  proxyButton: proxy ? _ticketButton : _organizationButton,
  proxyMethod: 'Organization',
  certificateMethod: 'Organization',
  passkeyButton: 'Use a passkey',
  passkeyUnavailable:
      'This sign-in needs a passkey, which a browser can use, and so can this '
      'app on Windows and macOS over https. Open Outer Office in a browser.',
  nothingSetUp:
      'This gateway has no sign-in set up. A gateway on the same computer signs in that '
      "computer's own accounts once it finds their library; otherwise an administrator "
      'can configure one.',
  unreachable: 'Could not connect to Universal Exports.',
);

/// What a refusal says. [reason] is a word of coqui-access-signin's `Refusal` (caney has words for
/// those), or one of this page's own for what the gateway says by status alone.
String _reasonText(String reason, SignInMethodKind? method) {
  final code =
      method == SignInMethodKind.totp ||
      method == SignInMethodKind.recoveryCode;
  return switch (reason) {
    'failed' when method == SignInMethodKind.password =>
      'That account and password did not work.',
    'failed' when code => 'That code did not work.',
    'failed' when method == SignInMethodKind.passkey =>
      'That passkey did not work.',
    'failed' when method == SignInMethodKind.proxy =>
      'Organization sign-in was rejected. Open Outer Office through your authenticated '
          'organization proxy and check its gateway configuration.',
    // A later step's `401` that gave no reason.
    'failed_or_ended' =>
      'That ${method == SignInMethodKind.passkey ? 'passkey' : 'code'} did not work, '
          'or the sign-in ran out. Try again, or start again.',
    'too_many_attempts' => 'Too many sign-in tries.',
    'busy' => 'The gateway is busy checking passwords.',
    'try_later' => 'Too many sign-in tries. Wait a while and try again.',
    'origin' =>
      'Universal Exports does not accept sign-in from this address. An administrator can '
          'check its public origin and reverse proxy.',
    'unavailable' => 'Universal Exports could not check the sign-in. Try again, or ask an administrator.',
    'unreachable' => 'Could not connect to Universal Exports.',
    _ when reason.startsWith('certificate:') => certificateRefusedWords(
      reason.substring('certificate:'.length),
    ),
    'ticket_refused' =>
      "Universal Exports did not accept this computer's account. Sign in another way, or ask "
          'an administrator.',
    'ticket_not_sent' =>
      "This browser did not send this computer's account: it does so only for sites it is told "
          'to trust. Sign in another way, or ask an administrator to add this address.',
    'no_ticket' =>
      'This computer has no sign-in Universal Exports can use. Check that you are signed in to '
          "your organization's domain and can reach it.",
    'server_unproven' =>
      'The server did not prove that it is Universal Exports, so the sign-in was dropped. Ask '
          'an administrator.',
    'passkey_unusable' =>
      'This device could not use that passkey. Try again, or use another way.',
    'passkey_origin' =>
      'This app cannot use a passkey at this gateway: it would state an address the '
          'gateway does not know. Open Outer Office in a browser.',
    'passkey_site' =>
      'This gateway asked for a passkey of another site, so nothing was signed. Check the '
          'address you entered, and tell an administrator.',
    _ when reason.startsWith('http_') =>
      'Universal Exports refused the sign-in (HTTP ${reason.substring(5)}).',
    _ =>
      const SignInStrings().refusal(reason, method) ??
          const SignInStrings().unknownReason,
  };
}

/// The theme's wallpaper as the sign-in screen's background: its [picture], from
/// [OoWallpaperBuilder], behind a panel at [ooArtPanelOpacity]; null when there is none.
SignInBackground? signInBackground(OoTokens tokens, ImageProvider? picture) {
  final wallpaper = tokens.backdrop;
  if (picture == null || wallpaper == null) return null;
  return SignInBackground(
    image: picture,
    scrim: 0,
    panelOpacity: ooArtPanelOpacity,
    label: ooWallpaperLabel(wallpaper),
  );
}
