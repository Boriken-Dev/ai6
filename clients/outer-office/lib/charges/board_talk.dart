import 'package:flutter/foundation.dart' show Listenable;

import '../assistant/chat_talk.dart';
import '../main.dart';
import '../routes/oo_route.dart';
import '../shell/missions_board.dart' show MissionBadge, MissionGroup;
import '../shell/oo_freshness.dart' show ooMoment;
import '../shell/oo_shell.dart' show OoPage;
import '../shell/operation_names.dart';
import 'attachment.dart';
import 'charge_talk.dart';
import 'charges_model.dart';
import 'mission_attach.dart' show attachNames;

/// Who the chat may talk to, read from [board]: each Operation's charge the person sees, then M's
/// and the Stations'. They are named as the Charges page names them. A Mission's live Run is
/// opened from its Mission ([mission]) and is not listed.
class BoardTalk implements TalkSource {
  BoardTalk(this.board);

  final MissionBoard board;

  static const operationsGroup = 'Operations';
  static const othersGroup = 'M and Stations';
  static const missionsGroup = 'Mission Runs';

  /// [charge] as somebody to talk to.
  static TalkOption charge(ChargeSummary charge) => TalkOption(
    id: 'charge:${charge.scope}',
    label: charge.title,
    group: charge.operationId == null ? othersGroup : operationsGroup,
    target: ChargeTarget(charge.scope),
    agent: charge.agent,
    canInterrupt: charge.canInterrupt,
    canTalk: charge.canConverse,
    about: chargeNow(charge),
    last: charge.lastMessage,
    lastAt: charge.lastMessageAt,
  );

  /// What [charge] does now, in a few words.
  static String chargeNow(ChargeSummary charge) => switch (charge) {
    ChargeSummary(canConverse: false) =>
      'You can see this charge, but not talk to it',
    ChargeSummary(turnUnderWay: true) => 'Working now',
    ChargeSummary(:final blocked?) => 'Away: ${blocked.words(ooMoment)}',
    ChargeSummary(held: true) => 'Ready',
    ChargeSummary(lastWake: null) => 'Has not started yet',
    _ => 'Away',
  };

  /// The live Run of Mission [missionId] of [operationId] as a Run to talk to.
  static TalkOption mission(
    MissionBoard board,
    String operationId,
    String missionId, {
    String? agent,
  }) => TalkOption(
    id: 'mission:$operationId/$missionId',
    label:
        '${OperationNames.of(operationId)} › ${board.handleOf(operationId, missionId)}',
    group: missionsGroup,
    target: MissionTarget(operationId, missionId),
    agent: agent,
    // The right that lets a person attach to a Mission's Run is the one that interrupts it.
    canInterrupt: true,
  );

  @override
  String? get token => board.demo ? null : board.accessToken;

  @override
  AttachChannel Function() get connect =>
      board.attachChannel ??
      () => connectAttach(board.apiOrigin, links: board.browserLinks);

  @override
  Set<String> get me => attachNames(board.userSession);

  @override
  Duration? get refreshEvery =>
      board.pollInterval == null ? null : board.limits.refresh.slow;

  @override
  ChargeTalk? conversation(TalkOption option) => switch (option.target) {
    ChargeTarget(:final scope) => _BoardChargeTalk(board, scope, option.agent),
    MissionTarget() => null,
  };

  @override
  Future<List<TalkOption>> options() async {
    if (token == null) return const [];
    final List<ChargeSummary> read;
    try {
      read = await board.loadCharges();
    } on GatewayRefused catch (refused) {
      // A gateway that shows this person no charges is no trouble of theirs.
      if (const {403, 404}.contains(refused.statusCode)) return const [];
      rethrow;
    }
    final charges = [
      for (final charge in read)
        if (!charge.missing && !charge.isTemplate && charge.keptBy == null)
          BoardTalk.charge(charge),
    ];
    return [
      for (final group in const [operationsGroup, othersGroup])
        ...charges.where((charge) => charge.group == group),
    ];
  }
}

class _BoardChargeTalk implements ChargeTalk {
  _BoardChargeTalk(this.board, this.scope, this.agent);

  final MissionBoard board;
  final String scope;

  /// The Agent the charge runs, which its Missions name as who proposed them.
  final String? agent;

  @override
  Listenable get changes => board;

  @override
  Future<TalkPage> page({int? before}) =>
      board.chargeConversation(scope, before: before);

  @override
  Future<({KeptMessage kept, WakeBlocked? blocked})> say(String text) =>
      board.sendToCharge(scope, text);

  @override
  List<MissionEnd> get ends {
    if (!scope.startsWith('operation:') || agent == null) return const [];
    final operation = scope.substring('operation:'.length);
    return [
      for (final mission in board.missionGroups())
        if (mission.operationId == operation && _proposed(mission))
          if (mission.latest?.updatedAt case final at?) _end(mission, at),
    ]..sort((a, b) => a.at.compareTo(b.at));
  }

  bool _proposed(MissionGroup mission) {
    if (mission.badge != MissionBadge.ended &&
        mission.badge != MissionBadge.settled) {
      return false;
    }
    final origin = board
        .missionBrief(mission.operationId, mission.missionId)
        ?.origin;
    return origin?.origin == 'proposal' && origin?.principal == agent;
  }

  MissionEnd _end(MissionGroup mission, double at) => MissionEnd(
    id: 'mission-${mission.missionId}',
    at: at,
    text:
        'Mission ${board.handleOf(mission.operationId, mission.missionId)} '
        'ended: ${mission.state}',
    link: const OoRoute(OoPage.missions)
        .withField('operation_id', mission.operationId)
        .withField('mission_id', mission.missionId)
        .toUri(),
  );
}
