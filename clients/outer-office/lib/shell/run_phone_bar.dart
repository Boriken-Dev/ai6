import 'package:material_ui/material_ui.dart';

import '../main.dart';
import '../routes/oo_route.dart';
import '../theme/oo_tokens.dart';
import 'oo_freshness.dart';
import 'oo_shell.dart';
import 'operation_names.dart';
import 'run_detail.dart' show RunMenu;
import 'runs_page.dart' show openRunOf, runsListRoute;

/// The one bar of an open Run on a phone, in the place of the page's: Back, the Run's name over
/// its Operation and Run, [actions] and the Run's menu. While the board does not hold the Run it
/// is [otherwise], the page's own bar.
class RunPhoneBar extends StatelessWidget {
  const RunPhoneBar({
    required this.board,
    required this.route,
    required this.pages,
    required this.onRoute,
    required this.otherwise,
    this.actions = const [],
    this.desktopWindows = false,
    super.key,
  });

  final MissionBoard board;
  final OoRoute route;

  /// The pages the person may open: the menu offers no other.
  final List<OoPage> pages;
  final ValueChanged<OoRoute> onRoute;
  final Widget otherwise;
  final List<Widget> actions;
  final bool desktopWindows;

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
    animation: board,
    builder: (context, _) {
      final run = openRunOf(board, route);
      if (run == null) return otherwise;
      final text = Theme.of(context).textTheme;
      final tokens = OoTokens.of(context);
      return SizedBox(
        height: 60,
        child: AppBar(
          toolbarHeight: 60,
          titleSpacing: 0,
          leading: IconButton(
            tooltip: 'Back to the Runs',
            onPressed: () => onRoute(runsListRoute(board, route)),
            icon: const Icon(Icons.arrow_back),
          ),
          title: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Semantics(
                header: true,
                child: Text(
                  board.handleOf(run.operationId, run.missionId),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: text.titleMedium?.copyWith(
                    fontWeight: FontWeight.w700,
                    color: tokens.text,
                  ),
                ),
              ),
              Text(
                '${OperationNames.of(run.operationId)} · '
                'Run ${shortRunId(run.runId)}',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: text.bodySmall?.copyWith(color: tokens.muted),
              ),
            ],
          ),
          actions: [
            ...actions,
            RunMenu(
              run: run,
              board: board,
              pages: pages,
              onRoute: onRoute,
              desktopWindows: desktopWindows,
            ),
            const SizedBox(width: 4),
          ],
        ),
      );
    },
  );
}
