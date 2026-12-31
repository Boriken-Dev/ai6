/// A link between two running instances of an app that share no memory (two tabs, a browser's side panel and a tab, two
/// computers): named streams, calls, one owner's state followed by the other end, and a hand-over, over a [LinkChannel] the app
/// gives.
///
/// Not for a child window, which shares its page's state. Nothing over the link proves who the other end is: [InstanceInfo] is
/// what it says of itself. Not for handing over what may exist only once.
library;

export 'package:cabuya/cabuya.dart' show CloseReason, MuxStream, StreamEnded;

export 'src/link/calls.dart';
export 'src/link/channel.dart' show LinkChannel, memoryChannels;
export 'src/link/instance_link.dart';
export 'src/link/page_channel.dart';
export 'src/link/stream_channel.dart' show streamChannel;
