/// Whether the person is at the computer, alone.
///
/// [personHere] says how long nobody has touched it and tells of a lock and a sleep, where the system does ([PersonHereReach]);
/// [WhenAway] calls the app as the person has left and as they are back.
library;

export 'src/presence/away_rule.dart' show AwayReason;
export 'src/presence/person_here.dart'
    show IdleReach, PersonEvent, PersonHere, PersonHereReach, personHere;
export 'src/presence/when_away.dart' show WhenAway;
