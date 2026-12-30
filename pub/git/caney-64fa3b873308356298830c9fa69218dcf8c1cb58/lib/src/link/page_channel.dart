import 'package:cabuya/cabuya.dart' show StreamEnded;

import 'channel.dart';
import 'instance_link.dart' show LinkSide;
import 'page_channel_io.dart'
    if (dart.library.js_interop) 'page_channel_web.dart'
    as platform;

/// A channel between two pages of one browser and origin, named [name]: a random name that one page gives the other, in its
/// address. There is no discovery.
///
/// The end that made the name is [LinkSide.first] in `InstanceLink.connect`. Any page of the origin that knows the name could
/// join: the first that joins is linked, and `connect` refuses a third with [StreamEnded] `refused`. A page in a frame of
/// another site does not reach it. An end whose page goes (`pagehide`, which a page put in the back/forward cache says too, or
/// `freeze`) ends the link at the other end at once. An end that dies without a word (a crashed page) is seen to be gone by the
/// link's heartbeat: a ping every 5 seconds, and after 2 minutes of silence the link ends as `silent`. It is that long because a
/// page hidden for minutes may have its timers run once a minute.
///
/// Throws [UnsupportedError] off the web.
LinkChannel pageChannel(String name) => platform.pageChannel(name);
