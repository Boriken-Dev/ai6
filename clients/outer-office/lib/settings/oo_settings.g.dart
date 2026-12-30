// Generated from `OoSettings` in crates/ai6/src/bootstrap/oo.rs; a test there fails when it
// differs. To write it: cargo run -p ai6 --features cli --example settings_reference

import 'package:guatiao/guatiao.dart' as guatiao;

/// `[oo]`'s defaults, by table and key.
abstract final class OoDefaults {
  static const appearanceLook = 'office';
  static const appearanceMode = 'system';
  static const appearanceBackdrop = true;
  static const appearanceTableDensity = 'comfortable';
  static const appearanceMissionsAsTable = false;
  static const appearanceRunsAsTable = false;
  static const chatLayout = 'collapsed';
  static const chatFollowAtOnce = false;
  static const chatMinWidth = 320.0;
  static const chatMaxWidth = 720.0;
  static const chatSide = 'right';
  static const chatWidth = 400.0;
  static const chatWidthStep = 16.0;
  static const chatMinPageWidth = 360.0;
  static const chatTextWidth = 960.0;
  static const chatWindowWidth = 520.0;
  static const chatWindowHeight = 760.0;
  static const chatFloatWidth = 420.0;
  static const chatFloatHeight = 560.0;
  static const chatMinHeight = 240.0;
  static const chatTransitionMs = 200;
  static const chatConnectTimeout = Duration(seconds: 10);
  static const chatRetryDelay = Duration(seconds: 1);
  static const chatRetryMaxDelay = Duration(seconds: 16);
  static const routesTextBytes = 128;
  static const artMaxWidth = 3840;
  static const refreshRuns = Duration(seconds: 3);
  static const refreshOverview = Duration(seconds: 10);
  static const refreshTimeline = Duration(seconds: 10);
  static const refreshPools = Duration(seconds: 15);
  static const refreshSlow = Duration(seconds: 15);
  static const refreshProfile = Duration(seconds: 60);
  static const refreshHidden = Duration(seconds: 60);
  static const refreshSilentIntervals = 3;
  static const refreshRenewBefore = Duration(seconds: 600);
  static const refreshRenewRetry = Duration(seconds: 30);
  static const controlsWait = Duration(seconds: 10);
  static const controlsPoll = Duration(milliseconds: 500);
  static const controlsConfirming = Duration(seconds: 30);
  static const pagesTimeline = 50;
  static const pagesAudit = 100;
  static const pagesSummary = 5;
  static const pagesSearch = 24;
  static const terminalScrollbackLines = 10000;
  static const terminalWaitingOutputBytes = 4194304;
  static const terminalFontSize = 13;
  static const terminalConnectTimeout = Duration(seconds: 10);
  static const terminalRetryDelay = Duration(seconds: 1);
  static const terminalRetryMaxDelay = Duration(seconds: 16);
  static const limitsMissionTitleChars = 512;
  static const limitsMissionPromptChars = 65536;
  static const limitsReasonChars = 512;
  static const limitsNoteBytes = 1024;
  static const assetsCdn = 'none';
  static const agentsUnverified = false;
  static const agentsAi6ctlFromPath = false;
  static const noticesApprovals = false;
  static const noticesAnswers = false;
}

/// `[oo]`'s schema and form, as `ai6 config schema oo` states them.
const ooSettingsJson = r'''
{
  "schema": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "type": "object",
    "properties": {
      "appearance": {
        "type": "object",
        "properties": {
          "look": {
            "type": "string",
            "enum": [
              "office",
              "dossier",
              "black-ops",
              "red-file",
              "contrast"
            ],
            "x-enum-labels": {
              "office": "Office: clear daylight, or navy and warm gold.",
              "dossier": "Dossier: paper in brown ink, or evening plum and copper.",
              "black-ops": "Black Ops: quiet greys, or quiet charcoal.",
              "red-file": "Red File: restrained crimson, on white paper or in the dark.",
              "contrast": "High contrast: black, white and strong colours."
            },
            "title": "Theme",
            "description": "The look a person who has chosen none starts with; what a person chooses wins.",
            "default": "office"
          },
          "mode": {
            "type": "string",
            "enum": [
              "system",
              "light",
              "dark"
            ],
            "x-enum-labels": {
              "system": "As the system is set.",
              "light": "Always light.",
              "dark": "Always dark."
            },
            "title": "Mode",
            "description": "Which side of the look is drawn for a person who has not chosen; what a person chooses wins.",
            "default": "system"
          },
          "backdrop": {
            "type": "boolean",
            "title": "Wallpaper",
            "description": "Whether the wallpaper is painted where one may be.",
            "default": true
          },
          "table_density": {
            "type": "string",
            "enum": [
              "compact",
              "comfortable"
            ],
            "x-enum-labels": {
              "compact": "One line per row.",
              "comfortable": "More space for a second line."
            },
            "title": "Table density",
            "description": "How much space rows in a table occupy.",
            "default": "comfortable"
          },
          "missions_as_table": {
            "type": "boolean",
            "title": "Missions table",
            "description": "Whether the Missions queue is shown as a table on a wide page.",
            "default": false
          },
          "runs_as_table": {
            "type": "boolean",
            "title": "Runs table",
            "description": "Whether the Runs page is shown as a table instead of grouped by what needs a person.",
            "default": false
          }
        },
        "additionalProperties": false,
        "title": "Appearance",
        "description": "`[oo.appearance]`.",
        "default": {
          "look": "office",
          "mode": "system",
          "backdrop": true,
          "table_density": "comfortable",
          "missions_as_table": false,
          "runs_as_table": false
        }
      },
      "chat": {
        "type": "object",
        "properties": {
          "layout": {
            "type": "string",
            "enum": [
              "collapsed",
              "docked",
              "expanded",
              "floating",
              "popped"
            ],
            "x-enum-labels": {
              "collapsed": "Hidden.",
              "docked": "Beside the page.",
              "expanded": "In the centre area.",
              "floating": "A panel floating over the page, moved and resized by the person.",
              "popped": "In her own window."
            },
            "title": "Chat layout",
            "description": "Where the chat is shown when the person signs in.",
            "default": "collapsed"
          },
          "follow_at_once": {
            "type": "boolean",
            "title": "Open Moneypenny's links at once",
            "description": "Whether pages Moneypenny offers open without a click.",
            "default": false
          },
          "last_conversation": {
            "type": [
              "string",
              "null"
            ],
            "title": "Last conversation",
            "description": "The conversation the person last opened. Default: none.",
            "x-advanced": true
          },
          "read": {
            "type": "array",
            "items": {
              "type": "string"
            },
            "title": "Read up to",
            "description": "How far the person has read what each charge said to them, each a charge's scope, a space and a Unix time in seconds; the app writes it. Default: none.",
            "x-advanced": true,
            "default": []
          },
          "min_width": {
            "type": "number",
            "minimum": 1e-6,
            "title": "Narrowest docked chat",
            "description": "How narrow the docked chat may be dragged.",
            "default": 320
          },
          "max_width": {
            "type": "number",
            "minimum": 1e-6,
            "title": "Widest docked chat",
            "description": "How wide the docked chat may be dragged.",
            "default": 720
          },
          "side": {
            "type": "string",
            "enum": [
              "left",
              "right"
            ],
            "x-enum-labels": {
              "left": "Left of the page.",
              "right": "Right of the page."
            },
            "title": "Side of the docked chat",
            "description": "Which side of the window the docked chat sits on.",
            "default": "right"
          },
          "width": {
            "type": "number",
            "minimum": 1e-6,
            "title": "Width of the docked chat",
            "description": "The docked chat's width until the person drags it; what they drag to wins.",
            "default": 400
          },
          "width_step": {
            "type": "number",
            "minimum": 1e-6,
            "title": "An arrow key moves it",
            "description": "How far an arrow key moves the drag handle.",
            "default": 16
          },
          "min_page_width": {
            "type": "number",
            "minimum": 1e-6,
            "title": "Page kept beside the chat",
            "description": "The page keeps at least this much beside the docked chat.",
            "default": 360
          },
          "text_width": {
            "type": "number",
            "minimum": 1e-6,
            "title": "Widest column of her text",
            "description": "The widest column her text keeps to when expanded.",
            "default": 960
          },
          "window_width": {
            "type": "number",
            "minimum": 1e-6,
            "title": "Width of her own window",
            "description": "The width her own window opens at (desktop).",
            "default": 520
          },
          "window_height": {
            "type": "number",
            "minimum": 1e-6,
            "title": "Height of her own window",
            "description": "The height her own window opens at (desktop).",
            "default": 760
          },
          "float_left": {
            "type": [
              "number",
              "null"
            ],
            "title": "Floating chat, from the left",
            "description": "The floating chat's distance from the page's left edge, until the person moves it. Default: none, the lower right corner."
          },
          "float_top": {
            "type": [
              "number",
              "null"
            ],
            "title": "Floating chat, from the top",
            "description": "The floating chat's distance from the page's top edge, until the person moves it. Default: none, the lower right corner."
          },
          "float_width": {
            "type": "number",
            "minimum": 1e-6,
            "title": "Width of the floating chat",
            "description": "The floating chat's width until the person resizes it; it stays inside the window.",
            "default": 420
          },
          "float_height": {
            "type": "number",
            "minimum": 1e-6,
            "title": "Height of the floating chat",
            "description": "The floating chat's height until the person resizes it; it stays inside the window.",
            "default": 560
          },
          "min_height": {
            "type": "number",
            "minimum": 1e-6,
            "title": "Shortest floating chat",
            "description": "How short the floating chat may be made.",
            "default": 240
          },
          "transition_ms": {
            "type": "integer",
            "minimum": 0,
            "maximum": 18446744073709551615,
            "title": "The chat moves in",
            "description": "Milliseconds the chat takes to move; none when the system asks for no animations.",
            "default": 200
          },
          "connect_timeout": {
            "type": "number",
            "minimum": 1e-6,
            "format": "seconds",
            "title": "Her socket says it is ready within",
            "description": "Seconds her socket may take to say it is ready before it counts as failed.",
            "default": 10
          },
          "retry_delay": {
            "type": "number",
            "minimum": 1e-6,
            "format": "seconds",
            "title": "First reconnect after",
            "description": "Seconds before her socket's first reconnect; each next one doubles, up to `retry_max_delay`.",
            "default": 1
          },
          "retry_max_delay": {
            "type": "number",
            "minimum": 1e-6,
            "format": "seconds",
            "title": "Longest wait between reconnects",
            "description": "The longest wait between reconnects.",
            "default": 16
          }
        },
        "additionalProperties": false,
        "title": "Moneypenny's chat",
        "description": "`[oo.chat]`: Moneypenny's chat, in logical pixels.",
        "default": {
          "layout": "collapsed",
          "follow_at_once": false,
          "read": [],
          "min_width": 320,
          "max_width": 720,
          "side": "right",
          "width": 400,
          "width_step": 16,
          "min_page_width": 360,
          "text_width": 960,
          "window_width": 520,
          "window_height": 760,
          "float_width": 420,
          "float_height": 560,
          "min_height": 240,
          "transition_ms": 200,
          "connect_timeout": 10,
          "retry_delay": 1,
          "retry_max_delay": 16
        }
      },
      "routes": {
        "type": "object",
        "properties": {
          "text_bytes": {
            "type": "integer",
            "minimum": 1,
            "format": "bytes",
            "title": "Longest text filter in a link",
            "description": "Bytes of the `text` filter of a page link; a web URL or one of Moneypenny's links with a longer one is refused like any other bad link. Keep it equal to the `unex` record's `route_text_bytes`, or her links that one accepts and this one does not show as a refused view.",
            "default": 128
          }
        },
        "additionalProperties": false,
        "title": "Page links",
        "description": "`[oo.routes]`.",
        "default": {
          "text_bytes": 128
        }
      },
      "art": {
        "type": "object",
        "properties": {
          "max_width": {
            "type": "integer",
            "minimum": 1,
            "title": "Widest hero picture",
            "description": "Pixels of the widest hero picture ever fetched; a site on slow links sets 1920.",
            "default": 3840
          }
        },
        "additionalProperties": false,
        "title": "Hero pictures",
        "description": "`[oo.art]`.",
        "default": {
          "max_width": 3840
        }
      },
      "refresh": {
        "type": "object",
        "properties": {
          "runs": {
            "type": "number",
            "minimum": 0,
            "format": "seconds",
            "title": "The page shown",
            "description": "What the page shown displays from the board of Runs, Stations and Missions.",
            "default": 3.0
          },
          "overview": {
            "type": "number",
            "minimum": 0,
            "format": "seconds",
            "title": "The overview",
            "description": "The overview's recent activity.",
            "default": 10.0
          },
          "timeline": {
            "type": "number",
            "minimum": 0,
            "format": "seconds",
            "title": "A timeline",
            "description": "An Operation's timeline.",
            "default": 10.0
          },
          "pools": {
            "type": "number",
            "minimum": 0,
            "format": "seconds",
            "title": "The account pools",
            "description": "The account pools.",
            "default": 15.0
          },
          "slow": {
            "type": "number",
            "minimum": 0,
            "format": "seconds",
            "title": "The bell and the search",
            "description": "What the bell and the search need and the page shown does not display: Runs, Stations, held briefs, green ink requests and Mission proposals; `0` reads them with every refresh.",
            "default": 15.0
          },
          "profile": {
            "type": "number",
            "minimum": 0,
            "format": "seconds",
            "title": "Who the person is",
            "description": "Who the person is and what they may do; `0` reads it only at sign-in and when the operator menu opens.",
            "default": 60.0
          },
          "hidden": {
            "type": "number",
            "minimum": 0,
            "format": "seconds",
            "title": "While nothing can be seen",
            "description": "Everything, while the tab or window cannot be seen; `0` reads nothing until it can.",
            "default": 60.0
          },
          "silent_intervals": {
            "type": "integer",
            "minimum": 1,
            "title": "Intervals before a Station is silent",
            "description": "A Station that has not checked in for this many `runs` intervals shows as silent.",
            "default": 3
          },
          "renew_before": {
            "type": "number",
            "minimum": 0,
            "format": "seconds",
            "title": "Renew a sign-in before it ends",
            "description": "How long before the access token ends the app renews it, and before the sign-in itself ends the person is told; `0` does neither, and the sign-in ends with the token. A shorter lifetime than this is renewed halfway through.",
            "default": 600.0
          },
          "renew_retry": {
            "type": "number",
            "minimum": 1e-6,
            "format": "seconds",
            "title": "Retry a failed renewal after",
            "description": "How soon a failed renewal is tried again when `runs` is off; else it is tried again at `runs`.",
            "default": 30
          }
        },
        "additionalProperties": false,
        "title": "How often pages ask again",
        "description": "`[oo.refresh]`: how often each page asks again; `0` turns that refresh off.",
        "default": {
          "runs": 3.0,
          "overview": 10.0,
          "timeline": 10.0,
          "pools": 15.0,
          "slow": 15.0,
          "profile": 60.0,
          "hidden": 60.0,
          "silent_intervals": 3,
          "renew_before": 600.0,
          "renew_retry": 30
        }
      },
      "controls": {
        "type": "object",
        "properties": {
          "wait": {
            "type": "number",
            "minimum": 0,
            "format": "seconds",
            "title": "Follow a control for",
            "description": "How long to follow a control for the Station's outcome; `0` returns once it is queued.",
            "default": 10.0
          },
          "poll": {
            "type": "number",
            "minimum": 1e-6,
            "format": "seconds",
            "title": "Ask for its status every",
            "description": "How often to ask for its status meanwhile.",
            "default": 0.5
          },
          "confirming": {
            "type": "number",
            "minimum": 1e-6,
            "format": "seconds",
            "title": "A proposal may stay applying",
            "description": "How long a proposal of Moneypenny's may stay applying before its card says the outcome is unknown.",
            "default": 30
          }
        },
        "additionalProperties": false,
        "title": "Following a control",
        "description": "`[oo.controls]`: following a Mission control until the Station reports.",
        "default": {
          "wait": 10.0,
          "poll": 0.5,
          "confirming": 30
        }
      },
      "pages": {
        "type": "object",
        "properties": {
          "timeline": {
            "type": "integer",
            "minimum": 1,
            "title": "Timeline items in a page",
            "description": "Items in one page of an Operation's timeline.",
            "default": 50
          },
          "audit": {
            "type": "integer",
            "minimum": 1,
            "title": "Audit records shown",
            "description": "Records in the audit log.",
            "default": 100
          },
          "summary": {
            "type": "integer",
            "minimum": 1,
            "title": "Items in a summary",
            "description": "Items of recent activity, Operations and Stations a summary lists.",
            "default": 5
          },
          "search": {
            "type": "integer",
            "minimum": 1,
            "title": "Search results listed",
            "description": "Results the top bar's search lists at once.",
            "default": 24
          }
        },
        "additionalProperties": false,
        "title": "How much a page asks for",
        "description": "`[oo.pages]`: how much a page asks for.",
        "default": {
          "timeline": 50,
          "audit": 100,
          "summary": 5,
          "search": 24
        }
      },
      "terminal": {
        "type": "object",
        "properties": {
          "scrollback_lines": {
            "type": "integer",
            "minimum": 1,
            "title": "Lines kept",
            "description": "Lines the terminal keeps.",
            "default": 10000
          },
          "waiting_output_bytes": {
            "type": "integer",
            "minimum": 1,
            "title": "Output kept while it waits to be drawn, in bytes",
            "description": "Bytes of output kept while the terminal has not drawn them yet; of more, the oldest is dropped and the terminal says that output is missing.",
            "default": 4194304
          },
          "font_size": {
            "type": "integer",
            "minimum": 6,
            "maximum": 40,
            "title": "Text size",
            "description": "The size of the text, from 6 to 40. A person who changes it in a terminal keeps their own.",
            "default": 13
          },
          "connect_timeout": {
            "type": "number",
            "minimum": 1e-6,
            "format": "seconds",
            "title": "The socket opens within",
            "description": "How long the socket may take to open.",
            "default": 10
          },
          "retry_delay": {
            "type": "number",
            "minimum": 1e-6,
            "format": "seconds",
            "title": "First reconnect after",
            "description": "The wait before the first reconnect; each next one doubles, up to `retry_max_delay`.",
            "default": 1
          },
          "retry_max_delay": {
            "type": "number",
            "minimum": 1e-6,
            "format": "seconds",
            "title": "Longest wait between reconnects",
            "description": "The longest wait between reconnects.",
            "default": 16
          }
        },
        "additionalProperties": false,
        "title": "The live terminal",
        "description": "`[oo.terminal]`: the live Run terminal.",
        "default": {
          "scrollback_lines": 10000,
          "waiting_output_bytes": 4194304,
          "font_size": 13,
          "connect_timeout": 10,
          "retry_delay": 1,
          "retry_max_delay": 16
        }
      },
      "limits": {
        "type": "object",
        "properties": {
          "mission_title_chars": {
            "type": "integer",
            "minimum": 0,
            "maximum": 18446744073709551615,
            "title": "A new Mission's title",
            "description": "A new Mission's title.",
            "default": 512
          },
          "mission_prompt_chars": {
            "type": "integer",
            "minimum": 0,
            "maximum": 18446744073709551615,
            "title": "A new Mission's instructions",
            "description": "A new Mission's instructions.",
            "default": 65536
          },
          "reason_chars": {
            "type": "integer",
            "minimum": 0,
            "maximum": 18446744073709551615,
            "title": "The reason for lowering a clearance",
            "description": "The reason for lowering an Agent's clearance.",
            "default": 512
          },
          "note_bytes": {
            "type": "integer",
            "minimum": 0,
            "maximum": 18446744073709551615,
            "title": "A green ink note, in bytes",
            "description": "A green ink note, in bytes: the gateway's `[unex.text] green_ink_note_bytes`, so a note is checked before it is sent.",
            "default": 1024
          }
        },
        "additionalProperties": false,
        "title": "How much a text field takes",
        "description": "`[oo.limits]`: how much a text field takes, in characters (a green ink note in bytes); `0` takes the bound away.",
        "default": {
          "mission_title_chars": 512,
          "mission_prompt_chars": 65536,
          "reason_chars": 512,
          "note_bytes": 1024
        }
      },
      "assets": {
        "type": "object",
        "properties": {
          "cdn": {
            "type": "string",
            "enum": [
              "none",
              "fonts",
              "all"
            ],
            "x-enum-labels": {
              "none": "Nothing from outside",
              "fonts": "Fonts",
              "all": "Fonts and the engine"
            },
            "title": "Fetched from outside",
            "description": "What the web page may fetch from outside its own origin; the desktop app reads nothing here.",
            "default": "none"
          }
        },
        "additionalProperties": false,
        "title": "What a web page fetches",
        "description": "`[oo.assets]`: read by the web page's bootstrap, before the app runs.",
        "default": {
          "cdn": "none"
        }
      },
      "agents": {
        "type": "object",
        "properties": {
          "origins": {
            "type": "array",
            "items": {
              "type": "string"
            },
            "title": "Origins a web page may reach agents at",
            "description": "Origins the web page may dial an agent at, each `wss://host` or `ws://host` with an optional port; the reverse proxy's `connect-src` must name the same. A bare `wss:` allows any host, and the Your agents page says so. The desktop app reads nothing here. Default: none.",
            "default": []
          },
          "unverified": {
            "type": "boolean",
            "title": "Connect agents that cannot prove who they are",
            "description": "Whether an agent whose `initialize` says `identity.verified` is false may be connected. Off, it is refused; on, it is connected, and the Your agents page says that such agents may be. Default: off.",
            "default": false
          },
          "ai6ctl_from_path": {
            "type": "boolean",
            "title": "Find ai6ctl on PATH",
            "description": "Whether the desktop app may look for `ai6ctl` on `PATH` when `AI6CTL` names none and it is not beside the app. Off, it uses only those two places; on, any program of that name earlier on `PATH` runs with the app's agent keys, and the Your agents page says so. The web page reads nothing here. Default: off.",
            "default": false
          }
        },
        "additionalProperties": false,
        "title": "Agents added by hand",
        "description": "`[oo.agents]`: agents added by hand and the origins a web page may reach.",
        "default": {
          "origins": [],
          "unverified": false,
          "ai6ctl_from_path": false
        }
      },
      "secret_prompts": {
        "type": "object",
        "properties": {
          "roots": {
            "type": "array",
            "items": {
              "type": "string"
            },
            "title": "Secret prompt trust roots",
            "description": "Ed25519 public keys this deployment trusts to certify secret-prompt identities.",
            "default": []
          }
        },
        "additionalProperties": false,
        "title": "Secret prompts",
        "description": "`[oo.secret_prompts]`: deployment roots, kept on each frontend.",
        "default": {
          "roots": []
        }
      },
      "notices": {
        "type": "object",
        "properties": {
          "approvals": {
            "type": "boolean",
            "title": "A step waits for my approval",
            "description": "Whether a notice says that a step of a Run waits for this person's approval (green ink). It names the kind and the count, never the request. Default: off.",
            "default": false
          },
          "answers": {
            "type": "boolean",
            "title": "Moneypenny has answered",
            "description": "Whether a notice says that Moneypenny has answered. It names the kind, never the message. Default: off.",
            "default": false
          }
        },
        "additionalProperties": false,
        "title": "Notices while you are away",
        "description": "`[oo.notices]`: what to tell a person while no window of the app is looked at.",
        "default": {
          "approvals": false,
          "answers": false
        }
      }
    },
    "additionalProperties": false
  },
  "form": {
    "fields": {
      "appearance": {
        "form": {}
      },
      "chat": {
        "form": {}
      },
      "routes": {
        "form": {}
      },
      "art": {
        "form": {}
      },
      "refresh": {
        "form": {}
      },
      "controls": {
        "form": {}
      },
      "pages": {
        "form": {}
      },
      "terminal": {
        "form": {}
      },
      "limits": {
        "form": {}
      },
      "assets": {
        "form": {}
      },
      "agents": {
        "form": {}
      },
      "secret_prompts": {
        "form": {}
      },
      "notices": {
        "form": {}
      }
    }
  },
  "key": {
    "title": "Outer Office settings",
    "description": "",
    "fixed": "settings"
  }
}
''';

// dart format off

class OoSettings {
  const OoSettings({
    this.appearance,
    this.chat,
    this.routes,
    this.art,
    this.refresh,
    this.controls,
    this.pages,
    this.terminal,
    this.limits,
    this.assets,
    this.agents,
    this.secretPrompts,
    this.notices,
  });

  final OoSettingsAppearance? appearance;

  final OoSettingsChat? chat;

  final OoSettingsRoutes? routes;

  final OoSettingsArt? art;

  final OoSettingsRefresh? refresh;

  final OoSettingsControls? controls;

  final OoSettingsPages? pages;

  final OoSettingsTerminal? terminal;

  final OoSettingsLimits? limits;

  final OoSettingsAssets? assets;

  final OoSettingsAgents? agents;

  final OoSettingsSecretPrompts? secretPrompts;

  final OoSettingsNotices? notices;

  factory OoSettings.fromValue(guatiao.Ref value) =>
    OoSettings.fromJson(value.toDart() as Map<String, dynamic>);

  factory OoSettings.fromJson(Map<String, dynamic> json) => OoSettings(
    appearance: json['appearance'] == null ? null : OoSettingsAppearance.fromJson(json['appearance'] as Map<String, dynamic>),
    chat: json['chat'] == null ? null : OoSettingsChat.fromJson(json['chat'] as Map<String, dynamic>),
    routes: json['routes'] == null ? null : OoSettingsRoutes.fromJson(json['routes'] as Map<String, dynamic>),
    art: json['art'] == null ? null : OoSettingsArt.fromJson(json['art'] as Map<String, dynamic>),
    refresh: json['refresh'] == null ? null : OoSettingsRefresh.fromJson(json['refresh'] as Map<String, dynamic>),
    controls: json['controls'] == null ? null : OoSettingsControls.fromJson(json['controls'] as Map<String, dynamic>),
    pages: json['pages'] == null ? null : OoSettingsPages.fromJson(json['pages'] as Map<String, dynamic>),
    terminal: json['terminal'] == null ? null : OoSettingsTerminal.fromJson(json['terminal'] as Map<String, dynamic>),
    limits: json['limits'] == null ? null : OoSettingsLimits.fromJson(json['limits'] as Map<String, dynamic>),
    assets: json['assets'] == null ? null : OoSettingsAssets.fromJson(json['assets'] as Map<String, dynamic>),
    agents: json['agents'] == null ? null : OoSettingsAgents.fromJson(json['agents'] as Map<String, dynamic>),
    secretPrompts: json['secret_prompts'] == null ? null : OoSettingsSecretPrompts.fromJson(json['secret_prompts'] as Map<String, dynamic>),
    notices: json['notices'] == null ? null : OoSettingsNotices.fromJson(json['notices'] as Map<String, dynamic>),
  );
}

class OoSettingsAppearance {
  const OoSettingsAppearance({
    this.look,
    this.mode,
    this.backdrop,
    this.tableDensity,
    this.missionsAsTable,
    this.runsAsTable,
  });

  final String? look;

  final String? mode;

  final bool? backdrop;

  final String? tableDensity;

  final bool? missionsAsTable;

  final bool? runsAsTable;

  factory OoSettingsAppearance.fromJson(Map<String, dynamic> json) => OoSettingsAppearance(
    look: json['look'] == null ? null : json['look'] as String,
    mode: json['mode'] == null ? null : json['mode'] as String,
    backdrop: json['backdrop'] == null ? null : json['backdrop'] as bool,
    tableDensity: json['table_density'] == null ? null : json['table_density'] as String,
    missionsAsTable: json['missions_as_table'] == null ? null : json['missions_as_table'] as bool,
    runsAsTable: json['runs_as_table'] == null ? null : json['runs_as_table'] as bool,
  );
}

class OoSettingsChat {
  const OoSettingsChat({
    this.layout,
    this.followAtOnce,
    this.lastConversation,
    this.read = const [],
    this.minWidth,
    this.maxWidth,
    this.side,
    this.width,
    this.widthStep,
    this.minPageWidth,
    this.textWidth,
    this.windowWidth,
    this.windowHeight,
    this.floatLeft,
    this.floatTop,
    this.floatWidth,
    this.floatHeight,
    this.minHeight,
    this.transitionMs,
    this.connectTimeout,
    this.retryDelay,
    this.retryMaxDelay,
  });

  final String? layout;

  final bool? followAtOnce;

  final String? lastConversation;

  final List<String> read;

  final double? minWidth;

  final double? maxWidth;

  final String? side;

  final double? width;

  final double? widthStep;

  final double? minPageWidth;

  final double? textWidth;

  final double? windowWidth;

  final double? windowHeight;

  final double? floatLeft;

  final double? floatTop;

  final double? floatWidth;

  final double? floatHeight;

  final double? minHeight;

  final int? transitionMs;

  final double? connectTimeout;

  final double? retryDelay;

  final double? retryMaxDelay;

  factory OoSettingsChat.fromJson(Map<String, dynamic> json) => OoSettingsChat(
    layout: json['layout'] == null ? null : json['layout'] as String,
    followAtOnce: json['follow_at_once'] == null ? null : json['follow_at_once'] as bool,
    lastConversation: json['last_conversation'] == null ? null : json['last_conversation'] as String,
    read: json['read'] == null ? const [] : [for (final item0 in json['read'] as List<dynamic>) item0 as String],
    minWidth: json['min_width'] == null ? null : (json['min_width'] as num).toDouble(),
    maxWidth: json['max_width'] == null ? null : (json['max_width'] as num).toDouble(),
    side: json['side'] == null ? null : json['side'] as String,
    width: json['width'] == null ? null : (json['width'] as num).toDouble(),
    widthStep: json['width_step'] == null ? null : (json['width_step'] as num).toDouble(),
    minPageWidth: json['min_page_width'] == null ? null : (json['min_page_width'] as num).toDouble(),
    textWidth: json['text_width'] == null ? null : (json['text_width'] as num).toDouble(),
    windowWidth: json['window_width'] == null ? null : (json['window_width'] as num).toDouble(),
    windowHeight: json['window_height'] == null ? null : (json['window_height'] as num).toDouble(),
    floatLeft: json['float_left'] == null ? null : (json['float_left'] as num).toDouble(),
    floatTop: json['float_top'] == null ? null : (json['float_top'] as num).toDouble(),
    floatWidth: json['float_width'] == null ? null : (json['float_width'] as num).toDouble(),
    floatHeight: json['float_height'] == null ? null : (json['float_height'] as num).toDouble(),
    minHeight: json['min_height'] == null ? null : (json['min_height'] as num).toDouble(),
    transitionMs: json['transition_ms'] == null ? null : (json['transition_ms'] as num).toInt(),
    connectTimeout: json['connect_timeout'] == null ? null : (json['connect_timeout'] as num).toDouble(),
    retryDelay: json['retry_delay'] == null ? null : (json['retry_delay'] as num).toDouble(),
    retryMaxDelay: json['retry_max_delay'] == null ? null : (json['retry_max_delay'] as num).toDouble(),
  );
}

class OoSettingsRoutes {
  const OoSettingsRoutes({
    this.textBytes,
  });

  final int? textBytes;

  factory OoSettingsRoutes.fromJson(Map<String, dynamic> json) => OoSettingsRoutes(
    textBytes: json['text_bytes'] == null ? null : (json['text_bytes'] as num).toInt(),
  );
}

class OoSettingsArt {
  const OoSettingsArt({
    this.maxWidth,
  });

  final int? maxWidth;

  factory OoSettingsArt.fromJson(Map<String, dynamic> json) => OoSettingsArt(
    maxWidth: json['max_width'] == null ? null : (json['max_width'] as num).toInt(),
  );
}

class OoSettingsRefresh {
  const OoSettingsRefresh({
    this.runs,
    this.overview,
    this.timeline,
    this.pools,
    this.slow,
    this.profile,
    this.hidden,
    this.silentIntervals,
    this.renewBefore,
    this.renewRetry,
  });

  final double? runs;

  final double? overview;

  final double? timeline;

  final double? pools;

  final double? slow;

  final double? profile;

  final double? hidden;

  final int? silentIntervals;

  final double? renewBefore;

  final double? renewRetry;

  factory OoSettingsRefresh.fromJson(Map<String, dynamic> json) => OoSettingsRefresh(
    runs: json['runs'] == null ? null : (json['runs'] as num).toDouble(),
    overview: json['overview'] == null ? null : (json['overview'] as num).toDouble(),
    timeline: json['timeline'] == null ? null : (json['timeline'] as num).toDouble(),
    pools: json['pools'] == null ? null : (json['pools'] as num).toDouble(),
    slow: json['slow'] == null ? null : (json['slow'] as num).toDouble(),
    profile: json['profile'] == null ? null : (json['profile'] as num).toDouble(),
    hidden: json['hidden'] == null ? null : (json['hidden'] as num).toDouble(),
    silentIntervals: json['silent_intervals'] == null ? null : (json['silent_intervals'] as num).toInt(),
    renewBefore: json['renew_before'] == null ? null : (json['renew_before'] as num).toDouble(),
    renewRetry: json['renew_retry'] == null ? null : (json['renew_retry'] as num).toDouble(),
  );
}

class OoSettingsControls {
  const OoSettingsControls({
    this.wait,
    this.poll,
    this.confirming,
  });

  final double? wait;

  final double? poll;

  final double? confirming;

  factory OoSettingsControls.fromJson(Map<String, dynamic> json) => OoSettingsControls(
    wait: json['wait'] == null ? null : (json['wait'] as num).toDouble(),
    poll: json['poll'] == null ? null : (json['poll'] as num).toDouble(),
    confirming: json['confirming'] == null ? null : (json['confirming'] as num).toDouble(),
  );
}

class OoSettingsPages {
  const OoSettingsPages({
    this.timeline,
    this.audit,
    this.summary,
    this.search,
  });

  final int? timeline;

  final int? audit;

  final int? summary;

  final int? search;

  factory OoSettingsPages.fromJson(Map<String, dynamic> json) => OoSettingsPages(
    timeline: json['timeline'] == null ? null : (json['timeline'] as num).toInt(),
    audit: json['audit'] == null ? null : (json['audit'] as num).toInt(),
    summary: json['summary'] == null ? null : (json['summary'] as num).toInt(),
    search: json['search'] == null ? null : (json['search'] as num).toInt(),
  );
}

class OoSettingsTerminal {
  const OoSettingsTerminal({
    this.scrollbackLines,
    this.waitingOutputBytes,
    this.fontSize,
    this.connectTimeout,
    this.retryDelay,
    this.retryMaxDelay,
  });

  final int? scrollbackLines;

  final int? waitingOutputBytes;

  final int? fontSize;

  final double? connectTimeout;

  final double? retryDelay;

  final double? retryMaxDelay;

  factory OoSettingsTerminal.fromJson(Map<String, dynamic> json) => OoSettingsTerminal(
    scrollbackLines: json['scrollback_lines'] == null ? null : (json['scrollback_lines'] as num).toInt(),
    waitingOutputBytes: json['waiting_output_bytes'] == null ? null : (json['waiting_output_bytes'] as num).toInt(),
    fontSize: json['font_size'] == null ? null : (json['font_size'] as num).toInt(),
    connectTimeout: json['connect_timeout'] == null ? null : (json['connect_timeout'] as num).toDouble(),
    retryDelay: json['retry_delay'] == null ? null : (json['retry_delay'] as num).toDouble(),
    retryMaxDelay: json['retry_max_delay'] == null ? null : (json['retry_max_delay'] as num).toDouble(),
  );
}

class OoSettingsLimits {
  const OoSettingsLimits({
    this.missionTitleChars,
    this.missionPromptChars,
    this.reasonChars,
    this.noteBytes,
  });

  final int? missionTitleChars;

  final int? missionPromptChars;

  final int? reasonChars;

  final int? noteBytes;

  factory OoSettingsLimits.fromJson(Map<String, dynamic> json) => OoSettingsLimits(
    missionTitleChars: json['mission_title_chars'] == null ? null : (json['mission_title_chars'] as num).toInt(),
    missionPromptChars: json['mission_prompt_chars'] == null ? null : (json['mission_prompt_chars'] as num).toInt(),
    reasonChars: json['reason_chars'] == null ? null : (json['reason_chars'] as num).toInt(),
    noteBytes: json['note_bytes'] == null ? null : (json['note_bytes'] as num).toInt(),
  );
}

class OoSettingsAssets {
  const OoSettingsAssets({
    this.cdn,
  });

  final String? cdn;

  factory OoSettingsAssets.fromJson(Map<String, dynamic> json) => OoSettingsAssets(
    cdn: json['cdn'] == null ? null : json['cdn'] as String,
  );
}

class OoSettingsAgents {
  const OoSettingsAgents({
    this.origins = const [],
    this.unverified,
    this.ai6ctlFromPath,
  });

  final List<String> origins;

  final bool? unverified;

  final bool? ai6ctlFromPath;

  factory OoSettingsAgents.fromJson(Map<String, dynamic> json) => OoSettingsAgents(
    origins: json['origins'] == null ? const [] : [for (final item0 in json['origins'] as List<dynamic>) item0 as String],
    unverified: json['unverified'] == null ? null : json['unverified'] as bool,
    ai6ctlFromPath: json['ai6ctl_from_path'] == null ? null : json['ai6ctl_from_path'] as bool,
  );
}

class OoSettingsSecretPrompts {
  const OoSettingsSecretPrompts({
    this.roots = const [],
  });

  final List<String> roots;

  factory OoSettingsSecretPrompts.fromJson(Map<String, dynamic> json) => OoSettingsSecretPrompts(
    roots: json['roots'] == null ? const [] : [for (final item0 in json['roots'] as List<dynamic>) item0 as String],
  );
}

class OoSettingsNotices {
  const OoSettingsNotices({
    this.approvals,
    this.answers,
  });

  final bool? approvals;

  final bool? answers;

  factory OoSettingsNotices.fromJson(Map<String, dynamic> json) => OoSettingsNotices(
    approvals: json['approvals'] == null ? null : json['approvals'] as bool,
    answers: json['answers'] == null ? null : json['answers'] as bool,
  );
}
