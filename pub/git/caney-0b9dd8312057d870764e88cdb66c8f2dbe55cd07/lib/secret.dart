/// A secret the person may read and copy: hidden until a button reveals it, and copied for a while. Its words are the shell's
/// `ShellWords`. For a menu entry or a shortcut that copies one, `copySecret` alone.
library;

export 'src/files/secret_clearing.dart';
export 'src/files/secret_copy.dart'
    show
        SecretCopied,
        SecretCopyAnswer,
        SecretCopyRefused,
        SecretFetchFailed,
        SecretNotGiven,
        clearSecretCopy,
        copySecret;
export 'src/secret_field.dart';
export 'src/secret_text.dart';
