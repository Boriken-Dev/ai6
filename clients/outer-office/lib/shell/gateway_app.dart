import 'dart:async';

import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../app_name.dart';
import '../main.dart';
import '../settings/gateway_address.dart';
import '../settings/token_store.dart';
import '../theme/oo_theme.dart';

/// Makes the board of the gateway at [origin]. [changeGateway] is null where the address is
/// the build's.
typedef GatewayBoard = Future<MissionBoard> Function(
  Uri origin,
  TokenStore? tokens,
  VoidCallback? changeGateway,
);

/// The app where the gateway's address is the person's to give: asked once, kept, and asked
/// again only when they choose to change it.
class GatewayApp extends StatefulWidget {
  const GatewayApp({
    required this.preferences,
    required this.tokens,
    required this.board,
    this.fixed,
    this.client,
    super.key,
  });

  /// The preference that holds the address.
  static const addressKey = 'oo.gateway';

  final SharedPreferences preferences;
  final TokenStore? tokens;
  final GatewayBoard board;

  /// The address the build names, which nobody is asked for.
  final Uri? fixed;

  /// What tries the address a person typed.
  final http.Client Function()? client;

  @override
  State<GatewayApp> createState() => _GatewayAppState();
}

class _GatewayAppState extends State<GatewayApp> {
  MissionBoard? _board;
  bool _starting = true;
  final _looks = OoAppearance();

  @override
  void initState() {
    super.initState();
    final kept = widget.preferences.getString(GatewayApp.addressKey);
    final origin =
        widget.fixed ??
        (kept == null ? null : parseGatewayAddress(kept).origin);
    if (origin == null) {
      _starting = false;
    } else {
      unawaited(_open(origin));
    }
  }

  Future<void> _open(Uri origin) async {
    final board = await widget.board(
      origin,
      widget.tokens,
      widget.fixed == null ? _change : null,
    );
    if (!mounted) return board.dispose();
    setState(() {
      _board = board;
      _starting = false;
    });
  }

  Future<void> _take(Uri origin) async {
    await widget.preferences.setString(GatewayApp.addressKey, origin.origin);
    await _open(origin);
  }

  Future<void> _change() async {
    final board = _board;
    if (board == null) return;
    await widget.preferences.remove(GatewayApp.addressKey);
    try {
      await widget.tokens?.delete();
    } on Object {
      // A token is only ever sent to the origin it was kept with.
    }
    if (!mounted) return;
    setState(() => _board = null);
    // After the frame that no longer shows it.
    WidgetsBinding.instance.addPostFrameCallback((_) => board.dispose());
  }

  @override
  void dispose() {
    _board?.dispose();
    _looks.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final board = _board;
    if (board != null) {
      return OuterOfficeApp(
        key: ObjectKey(board),
        board: board,
        desktopWindows: false,
      );
    }
    return OoMaterialApp(
      appearance: _looks,
      title: ooAppName,
      home: _starting
          ? const Scaffold(body: Center(child: CircularProgressIndicator()))
          : GatewayAddressPage(onAddress: _take, client: widget.client),
    );
  }
}

/// Asks for the gateway's address and takes it once a gateway answers there.
class GatewayAddressPage extends StatefulWidget {
  const GatewayAddressPage({required this.onAddress, this.client, super.key});

  final Future<void> Function(Uri origin) onAddress;
  final http.Client Function()? client;

  @override
  State<GatewayAddressPage> createState() => _GatewayAddressPageState();
}

class _GatewayAddressPageState extends State<GatewayAddressPage> {
  static const _wait = Duration(seconds: 15);

  final _address = TextEditingController();
  String? _problem;
  bool _trying = false;

  /// The address typed is not encrypted, and the person has been told once.
  Uri? _plain;

  @override
  void dispose() {
    _address.dispose();
    super.dispose();
  }

  Future<void> _continue() async {
    if (_trying) return;
    final (:origin, :problem) = parseGatewayAddress(_address.text);
    if (origin == null) {
      setState(() => _problem = problem);
      return;
    }
    if (origin.scheme == 'http' && origin != _plain) {
      setState(() {
        _plain = origin;
        _problem =
            'This address is not encrypted: your password would cross the network as you '
            'typed it. Press Continue again to use it anyway.';
      });
      return;
    }
    setState(() {
      _problem = null;
      _trying = true;
    });
    final client = widget.client?.call() ?? http.Client();
    String? refused;
    try {
      // Any answer is a server's: the sign-in page says what it makes of it.
      await client.get(origin.resolve('/v1/auth/methods')).timeout(_wait);
    } on Object catch (error) {
      refused = isCertificateRefusal(error)
          ? certificateRefusedWords(await certificateIssuer(origin))
          : 'Nothing answered at ${origin.authority}. Check the address and that this device '
                'can reach it.';
    } finally {
      client.close();
    }
    if (!mounted) return;
    if (refused == null) await widget.onAddress(origin);
    if (!mounted) return;
    setState(() {
      _trying = false;
      _problem = refused;
    });
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    body: SafeArea(
      child: Center(
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(24),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 420),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              spacing: 16,
              children: [
                Text(
                  ooAppName,
                  style: Theme.of(context).textTheme.headlineSmall,
                  textAlign: TextAlign.center,
                ),
                const Text(
                  'Enter the address of your gateway, the one you open Outer Office at in a '
                  'browser.',
                ),
                TextField(
                  key: const ValueKey('gateway-address'),
                  controller: _address,
                  enabled: !_trying,
                  keyboardType: TextInputType.url,
                  autocorrect: false,
                  enableSuggestions: false,
                  textInputAction: TextInputAction.go,
                  onSubmitted: (_) => _continue(),
                  decoration: const InputDecoration(
                    labelText: 'Gateway address',
                    hintText: 'gateway.example.org',
                  ),
                ),
                if (_problem case final problem?)
                  Semantics(liveRegion: true, child: Text(problem)),
                FilledButton(
                  onPressed: _trying ? null : _continue,
                  child: Text(_trying ? 'Connecting…' : 'Continue'),
                ),
              ],
            ),
          ),
        ),
      ),
    ),
  );
}
