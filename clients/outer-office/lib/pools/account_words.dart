import 'package:coqui_acp_chat_ui/accounts.dart';
import 'package:flutter/widgets.dart';

/// Every word Outer Office adds to the shared account screens, in English.
class AccountPageWords {
  const AccountPageWords();

  /// Spanish where the app's locale is, English otherwise, as the shared screens choose theirs.
  static AccountPageWords of(BuildContext context) =>
      Localizations.maybeLocaleOf(context)?.languageCode == 'es'
      ? const SpanishAccountPageWords()
      : const AccountPageWords();

  /// The words of the shared screens.
  AccountWords get dialog => const _DialogWords();

  String get add => 'Add account';
  String get again => 'Sign in again';

  /// Under a form with a password, a code or a key.
  String get destination =>
      'What you type goes to the AI6 server, which stores it encrypted.';
  String get notBegun =>
      'The connection dropped before the sign-in began. Try again.';
  String get signedOut => 'You are signed out of Outer Office.';
  String get nowhere => 'No server can do this now.';
  String get noKeys =>
      'A key is stored as a secret, and you may not store secrets.';
  String get pool => 'Pool';
  String get automatic => 'Chosen for you';
  String automaticAs(String pool) => 'Chosen for you: $pool';
  String get newPool => 'A new pool';
  String get newPoolName => 'Name of the new pool';
  String get newPoolMissing => 'Name the new pool.';
  String poolThere(String pool) => 'There is a pool called $pool already.';
  String taken(String pool, String name) =>
      'Pool $pool has an account called $name already.';
  String get openTo => 'Operations that may use a new pool';
  String get everyOperation => 'Every Operation';
  String get outsideOperations => 'Also M and the Stations\' charges';
  String get noOperation => 'Choose at least one Operation.';
  String get servers => 'Servers that may use the login';
  String get everyServer => 'Every server';
  String get runs => 'Runs at once';
  String get runsHelp => 'Leave it empty for no limit';
  String get runsWrong => 'Runs at once is a whole number, 1 or more.';
}

class _DialogWords extends AccountWords {
  const _DialogWords();

  @override
  String get provider => 'Service';
  @override
  String catalogFailed(String title, String error) =>
      'The server could not say how $title signs in: $error';
  @override
  String asksSecretFirst(String method) =>
      '$method asks for a password or key too early, so it cannot be used here.';
  @override
  String get secretNotSealed =>
      'This sign-in asks for something that cannot be typed safely here.';
}

/// [AccountPageWords] in Spanish.
class SpanishAccountPageWords extends AccountPageWords {
  const SpanishAccountPageWords();

  @override
  AccountWords get dialog => const _SpanishDialogWords();
  @override
  String get add => 'Añadir cuenta';
  @override
  String get again => 'Iniciar sesión de nuevo';
  @override
  String get destination =>
      'Lo que escribas va al servidor de AI6, que lo guarda cifrado.';
  @override
  String get notBegun =>
      'Se cortó la conexión antes de empezar a iniciar la sesión. Inténtalo otra vez.';
  @override
  String get signedOut => 'Se cerró tu sesión de Outer Office.';
  @override
  String get nowhere => 'Ningún servidor puede hacerlo ahora.';
  @override
  String get noKeys =>
      'Una clave se guarda como secreto, y no tienes permiso para guardar secretos.';
  @override
  String get pool => 'Grupo de cuentas';
  @override
  String get automatic => 'Automático';
  @override
  String automaticAs(String pool) => 'Automático: $pool';
  @override
  String get newPool => 'Un grupo nuevo';
  @override
  String get newPoolName => 'Nombre del grupo nuevo';
  @override
  String get newPoolMissing => 'Ponle nombre al grupo nuevo.';
  @override
  String poolThere(String pool) => 'Ya hay un grupo llamado $pool.';
  @override
  String taken(String pool, String name) =>
      'El grupo $pool ya tiene una cuenta llamada $name.';
  @override
  String get openTo => 'Operaciones que pueden usar un grupo nuevo';
  @override
  String get everyOperation => 'Todas las operaciones';
  @override
  String get outsideOperations => 'También M y los encargos de las estaciones';
  @override
  String get noOperation => 'Elige al menos una operación.';
  @override
  String get servers => 'Servidores que pueden usar la cuenta';
  @override
  String get everyServer => 'Todos los servidores';
  @override
  String get runs => 'Ejecuciones a la vez';
  @override
  String get runsHelp => 'Déjalo vacío para no poner límite';
  @override
  String get runsWrong =>
      'Las ejecuciones a la vez son un número entero, 1 o más.';
}

class _SpanishDialogWords extends SpanishAccountWords {
  const _SpanishDialogWords();

  @override
  String get provider => 'Servicio';
  @override
  String asksSecretFirst(String method) =>
      '$method pide una contraseña o clave demasiado pronto, así que no se puede usar aquí.';
  @override
  String get secretNotSealed =>
      'Este inicio de sesión pide algo que no se puede escribir aquí con seguridad.';
}
