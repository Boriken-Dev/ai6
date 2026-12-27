// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Terminal contracts used by AI6's supervisor and AgentHandlers, as Guatiao kinds.
//!
//! A [`Terminal`] provider starts a program on a terminal and hands back a
//! [`TerminalRun`] the caller owns. A provider is a guatiao library in any
//! language; the supervisor finds it on a search path and drives it through
//! these tables. Slot order is the ABI: append, never reorder.

pub use guatiao;

pub use ai6_api::terminal::*;

use guatiao::library::{Object, ProviderError};
use guatiao::{FromValue, Schema, ToValue, Value};
use std::sync::Arc;

/// Starts programs on terminals.
#[guatiao::kind(name = "ai6_terminal")]
pub trait Terminal: Send + Sync {
    /// Starts `spec` (a [`Spec`] as a value) and hands over its run.
    fn spawn(&self, spec: &Value) -> Result<Object<dyn TerminalRun>, ProviderError>;

    /// Whether a program started here has a terminal for its standard input and output. A
    /// provider that gives it plain pipes (`pipe`) answers `false`; the default is `true`.
    fn tty(&self) -> bool {
        true
    }
}

/// How the harness an AgentHandler starts talks over its standard input and output, as the
/// handler declares it; the Station picks a terminal provider that suits it.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[map(crate = ::guatiao, rename_all = "lowercase")]
pub enum HarnessStdio {
    /// An interactive program, which may need a terminal: any provider, `pty` preferred.
    #[default]
    Terminal,
    /// JSON over plain standard input and output: only a provider without a terminal
    /// ([`Terminal::tty`] `false`), `pipe` preferred. A terminal would render the stream, and a
    /// harness may refuse to read its input from one.
    Json,
}

/// The terminal provider preferred for a harness that may want a terminal.
pub const DEFAULT_TERMINAL: &str = "pty";

/// The terminal provider preferred for a harness that speaks JSON over standard input and
/// output.
pub const DEFAULT_PIPE: &str = "pipe";

/// An available terminal provider, as [`choose_terminal`] weighs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalOffer {
    /// The provider ID.
    pub id: String,
    /// What the provider's [`Terminal::tty`] answers.
    pub tty: bool,
}

/// Why no terminal provider suits a harness.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TerminalRefusal {
    /// No terminal provider is available.
    NoneAvailable,
    /// The harness speaks JSON, and every available provider gives it a terminal.
    NoPipe,
    /// The harness speaks JSON, and the pinned provider gives it a terminal.
    PinnedHasTerminal {
        /// The pinned provider ID.
        provider: String,
    },
}

impl std::fmt::Display for TerminalRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoneAvailable => write!(f, "no terminal provider is available"),
            Self::NoPipe => write!(
                f,
                "the harness speaks JSON over standard input and output and needs a terminal \
                 provider without a terminal (`{DEFAULT_PIPE}`), and none is available"
            ),
            Self::PinnedHasTerminal { provider } => write!(
                f,
                "terminal provider `{provider}` is pinned, but it gives the harness a terminal, \
                 and the harness speaks JSON over standard input and output; pin a provider \
                 without one (`{DEFAULT_PIPE}`) or none"
            ),
        }
    }
}

impl std::error::Error for TerminalRefusal {}

/// The terminal provider for a harness that talks over `stdio`, among the available `offers`.
///
/// A `pinned` provider is used when it suits the harness; one that is not among `offers` is
/// returned as is, for the caller's construction to report. Without a pin, a
/// [`HarnessStdio::Json`] harness gets [`DEFAULT_PIPE`], else the first provider without a
/// terminal; any other gets [`DEFAULT_TERMINAL`], else the first with a terminal, else the
/// first offered.
///
/// # Errors
///
/// [`TerminalRefusal`] when no offered provider suits the harness, or the pinned one does not.
pub fn choose_terminal(
    stdio: HarnessStdio,
    offers: &[TerminalOffer],
    pinned: Option<&str>,
) -> Result<String, TerminalRefusal> {
    if let Some(pinned) = pinned {
        let has_terminal = offers.iter().any(|offer| offer.id == pinned && offer.tty);
        return match stdio {
            HarnessStdio::Json if has_terminal => Err(TerminalRefusal::PinnedHasTerminal {
                provider: pinned.to_owned(),
            }),
            _ => Ok(pinned.to_owned()),
        };
    }
    let preferred = |id: &str, tty: bool| {
        offers
            .iter()
            .filter(|offer| offer.tty == tty)
            .find(|offer| offer.id == id)
            .or_else(|| offers.iter().find(|offer| offer.tty == tty))
    };
    let chosen = match stdio {
        HarnessStdio::Json => preferred(DEFAULT_PIPE, false).ok_or(if offers.is_empty() {
            TerminalRefusal::NoneAvailable
        } else {
            TerminalRefusal::NoPipe
        })?,
        HarnessStdio::Terminal => preferred(DEFAULT_TERMINAL, true)
            .or_else(|| offers.first())
            .ok_or(TerminalRefusal::NoneAvailable)?,
    };
    Ok(chosen.id.clone())
}

/// Wraps an AI6-discovered terminal provider in the object handle passed to AgentHandlers.
pub struct TerminalBridge {
    provider: Box<dyn Terminal>,
    watchdog: Option<crate::directorates::medical::watchdog::Watchdog>,
    #[cfg(feature = "publisher")]
    telemetry: Option<std::sync::Arc<crate::station::publisher::RunTelemetry>>,
    /// Whether operator input is written to the program as typed. Off for a harness that
    /// speaks JSON on its pipes, which takes messages instead.
    #[cfg(feature = "publisher")]
    raw_input: bool,
}

#[cfg(feature = "publisher")]
pub(crate) trait TerminalInputTarget: Send + Sync {
    fn write(&self, data: &[u8]) -> Result<(), &'static str>;
    fn resize(&self, rows: i64, cols: i64) -> Result<(), &'static str>;
}

impl TerminalBridge {
    /// Creates the ABI-safe terminal handle given to an AgentHandler.
    pub fn agent_terminal(provider: Box<dyn Terminal>) -> Object<dyn AgentTerminal> {
        Self {
            provider,
            watchdog: None,
            #[cfg(feature = "publisher")]
            telemetry: None,
            #[cfg(feature = "publisher")]
            raw_input: true,
        }
        .into_object()
    }

    #[cfg_attr(
        not(feature = "daemon"),
        allow(dead_code, reason = "used only by the daemon")
    )]
    pub(crate) fn agent_terminal_with_watchdog(
        provider: Box<dyn Terminal>,
        watchdog: crate::directorates::medical::watchdog::Watchdog,
    ) -> Object<dyn AgentTerminal> {
        Self {
            provider,
            watchdog: Some(watchdog),
            #[cfg(feature = "publisher")]
            telemetry: None,
            #[cfg(feature = "publisher")]
            raw_input: true,
        }
        .into_object()
    }

    #[cfg(feature = "publisher")]
    pub(crate) fn agent_terminal_with_watchdog_and_telemetry(
        provider: Box<dyn Terminal>,
        telemetry: std::sync::Arc<crate::station::publisher::RunTelemetry>,
        watchdog: crate::directorates::medical::watchdog::Watchdog,
        raw_input: bool,
    ) -> Object<dyn AgentTerminal> {
        Self {
            provider,
            watchdog: Some(watchdog),
            telemetry: Some(telemetry),
            raw_input,
        }
        .into_object()
    }
}

impl AgentTerminal for TerminalBridge {
    fn spawn(&self, spec: &Value) -> Result<Object<dyn TerminalRun>, ProviderError> {
        let run = Arc::new(self.provider.spawn(spec)?);
        #[cfg(feature = "publisher")]
        if let Some(telemetry) = &self.telemetry {
            // Only a program a person types to, on a terminal, has a size to tell of.
            let sized = self.raw_input && self.provider.tty();
            if self.raw_input {
                telemetry.attach_terminal_target(Arc::new(TerminalInputBridge {
                    run: run.clone(),
                    sized: sized.then(|| Arc::downgrade(telemetry)),
                }));
            }
            if sized && let Ok(spec) = Spec::from_value(spec) {
                telemetry.publish_terminal_size(spec.cols, spec.rows);
            }
            return Ok(TerminalRunBridge {
                run,
                watchdog: self.watchdog.clone(),
                telemetry: Some(telemetry.clone()),
                sized,
            }
            .into_object());
        }
        if let Some(watchdog) = &self.watchdog {
            return Ok(TerminalRunBridge {
                run,
                watchdog: Some(watchdog.clone()),
                #[cfg(feature = "publisher")]
                telemetry: None,
                #[cfg(feature = "publisher")]
                sized: false,
            }
            .into_object());
        }
        Ok(Arc::try_unwrap(run).unwrap_or_else(|_| unreachable!("no shared terminal handle")))
    }

    fn spawn_private(&self, spec: &Value) -> Result<Object<dyn TerminalRun>, ProviderError> {
        self.provider.spawn(spec)
    }
}

#[cfg(feature = "publisher")]
struct TerminalInputBridge {
    run: Arc<Object<dyn TerminalRun>>,
    /// Who is told of a new size; `None` without a terminal. Weak, since it holds this target.
    sized: Option<std::sync::Weak<crate::station::publisher::RunTelemetry>>,
}

#[cfg(feature = "publisher")]
impl TerminalInputTarget for TerminalInputBridge {
    fn write(&self, data: &[u8]) -> Result<(), &'static str> {
        self.run.write(data).map_err(|_| "terminal input failed")
    }

    fn resize(&self, rows: i64, cols: i64) -> Result<(), &'static str> {
        self.run
            .resize(rows, cols)
            .map_err(|_| "terminal resize failed")?;
        if let Some(telemetry) = self.sized.as_ref().and_then(std::sync::Weak::upgrade) {
            publish_size(&telemetry, rows, cols);
        }
        Ok(())
    }
}

#[cfg(feature = "publisher")]
fn publish_size(telemetry: &crate::station::publisher::RunTelemetry, rows: i64, cols: i64) {
    if let (Ok(columns), Ok(rows)) = (u16::try_from(cols), u16::try_from(rows)) {
        telemetry.publish_terminal_size(columns, rows);
    }
}

struct TerminalRunBridge {
    run: Arc<Object<dyn TerminalRun>>,
    watchdog: Option<crate::directorates::medical::watchdog::Watchdog>,
    #[cfg(feature = "publisher")]
    telemetry: Option<std::sync::Arc<crate::station::publisher::RunTelemetry>>,
    /// Whether the program has a terminal whose size the viewers are told.
    #[cfg(feature = "publisher")]
    sized: bool,
}

impl TerminalRun for TerminalRunBridge {
    fn pid(&self) -> i64 {
        self.run.pid()
    }

    fn read(&self, dst: &mut [u8], timeout_ms: i64) -> Result<i64, ProviderError> {
        let read = self.run.read(dst, timeout_ms)?;
        let Some(output) = usize::try_from(read)
            .ok()
            .filter(|&length| length > 0 && length <= dst.len())
            .map(|length| &dst[..length])
        else {
            return Ok(read);
        };
        if let Some(watchdog) = &self.watchdog {
            watchdog.record_terminal_output(output);
        }
        #[cfg(feature = "publisher")]
        if let Some(telemetry) = &self.telemetry {
            telemetry.publish_terminal(output);
        }
        Ok(read)
    }

    fn write(&self, data: &[u8]) -> Result<(), ProviderError> {
        self.run.write(data)
    }

    fn resize(&self, rows: i64, cols: i64) -> Result<(), ProviderError> {
        self.run.resize(rows, cols)?;
        #[cfg(feature = "publisher")]
        if self.sized
            && let Some(telemetry) = &self.telemetry
        {
            publish_size(telemetry, rows, cols);
        }
        Ok(())
    }

    fn kill(&self) -> Result<(), ProviderError> {
        self.run.kill()
    }

    fn exit_status(&self, timeout_ms: i64) -> Result<Value, ProviderError> {
        self.run.exit_status(timeout_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A changed required signature affects every built terminal provider.
    #[test]
    fn floor_hashes_are_pinned() {
        assert_eq!(TerminalVtable::FLOOR_HASH, 3690241982);
    }

    fn offers(list: &[(&str, bool)]) -> Vec<TerminalOffer> {
        list.iter()
            .map(|(id, tty)| TerminalOffer {
                id: (*id).to_owned(),
                tty: *tty,
            })
            .collect()
    }

    #[test]
    fn a_json_harness_gets_a_provider_without_a_terminal_preferring_pipe() {
        let both = offers(&[("pty", true), ("other-pipe", false), ("pipe", false)]);
        assert_eq!(
            choose_terminal(HarnessStdio::Json, &both, None).unwrap(),
            "pipe"
        );
        let other = offers(&[("pty", true), ("other-pipe", false)]);
        assert_eq!(
            choose_terminal(HarnessStdio::Json, &other, None).unwrap(),
            "other-pipe"
        );
        assert_eq!(
            choose_terminal(HarnessStdio::Json, &offers(&[("pty", true)]), None),
            Err(TerminalRefusal::NoPipe)
        );
        assert_eq!(
            choose_terminal(HarnessStdio::Json, &[], None),
            Err(TerminalRefusal::NoneAvailable)
        );
    }

    #[test]
    fn an_interactive_harness_prefers_pty_then_any_terminal_then_anything() {
        let both = offers(&[("pipe", false), ("other-pty", true), ("pty", true)]);
        assert_eq!(
            choose_terminal(HarnessStdio::Terminal, &both, None).unwrap(),
            "pty"
        );
        let other = offers(&[("pipe", false), ("other-pty", true)]);
        assert_eq!(
            choose_terminal(HarnessStdio::Terminal, &other, None).unwrap(),
            "other-pty"
        );
        assert_eq!(
            choose_terminal(HarnessStdio::Terminal, &offers(&[("pipe", false)]), None).unwrap(),
            "pipe"
        );
        assert_eq!(
            choose_terminal(HarnessStdio::Terminal, &[], None),
            Err(TerminalRefusal::NoneAvailable)
        );
    }

    #[test]
    fn a_pin_wins_unless_it_gives_a_json_harness_a_terminal() {
        let both = offers(&[("pty", true), ("pipe", false)]);
        assert_eq!(
            choose_terminal(HarnessStdio::Terminal, &both, Some("pipe")).unwrap(),
            "pipe"
        );
        assert_eq!(
            choose_terminal(HarnessStdio::Json, &both, Some("pipe")).unwrap(),
            "pipe"
        );
        let refused = choose_terminal(HarnessStdio::Json, &both, Some("pty")).unwrap_err();
        assert_eq!(
            refused,
            TerminalRefusal::PinnedHasTerminal {
                provider: "pty".to_owned()
            }
        );
        assert!(refused.to_string().contains("`pty` is pinned"), "{refused}");
        // An unknown pin is left for construction to report.
        assert_eq!(
            choose_terminal(HarnessStdio::Json, &both, Some("absent")).unwrap(),
            "absent"
        );
    }

    #[test]
    fn harness_stdio_crosses_as_a_lowercase_name() {
        let json = HarnessStdio::Json.to_value().unwrap();
        assert_eq!(<&str>::try_from(&json).unwrap(), "json");
        assert_eq!(HarnessStdio::from_value(&json).unwrap(), HarnessStdio::Json);
        assert_eq!(HarnessStdio::default(), HarnessStdio::Terminal);
    }

    struct MockTerminal;

    impl Terminal for MockTerminal {
        fn spawn(&self, _spec: &Value) -> Result<Object<dyn TerminalRun>, ProviderError> {
            Ok(MockTerminalRun.into_object())
        }
    }

    struct MockTerminalRun;

    impl TerminalRun for MockTerminalRun {
        fn pid(&self) -> i64 {
            17
        }

        fn read(&self, _dst: &mut [u8], _timeout_ms: i64) -> Result<i64, ProviderError> {
            Ok(0)
        }

        fn write(&self, _data: &[u8]) -> Result<(), ProviderError> {
            Ok(())
        }

        fn resize(&self, _rows: i64, _cols: i64) -> Result<(), ProviderError> {
            Ok(())
        }

        fn kill(&self) -> Result<(), ProviderError> {
            Ok(())
        }

        fn exit_status(&self, _timeout_ms: i64) -> Result<Value, ProviderError> {
            ExitInfo::default().to_value().map_err(|error| {
                ProviderError::new(guatiao::Status::GUATIAO_ERR_INTERNAL, &error.to_string())
            })
        }
    }

    #[test]
    fn agent_terminal_bridge_owns_the_provider_and_returns_a_terminal_run() {
        let terminal = TerminalBridge::agent_terminal(Box::new(MockTerminal));
        let spec = Spec {
            argv: vec!["mock".to_owned()],
            cwd: None,
            env: None,
            rows: 24,
            cols: 80,
        }
        .to_value()
        .unwrap();
        assert_eq!(terminal.spawn(&spec).unwrap().pid(), 17);
    }

    #[test]
    fn terminal_bridge_feeds_raw_output_to_the_shared_watchdog() {
        let watchdog = crate::directorates::medical::watchdog::Watchdog::with_limits(
            std::time::Duration::from_secs(1),
            std::time::Duration::ZERO,
            std::time::Duration::from_secs(1),
            1,
        );
        let terminal = TerminalBridge::agent_terminal_with_watchdog(
            Box::new(OutputTerminal),
            watchdog.clone(),
        );
        let spec = Spec {
            argv: vec!["mock".to_owned()],
            cwd: None,
            env: None,
            rows: 24,
            cols: 80,
        }
        .to_value()
        .unwrap();
        let run = terminal.spawn(&spec).unwrap();
        let mut output = [0; 32];

        assert_eq!(run.read(&mut output, 100).unwrap(), 12);
        assert!(watchdog.is_looping());
    }

    struct OutputTerminal;

    impl Terminal for OutputTerminal {
        fn spawn(&self, _spec: &Value) -> Result<Object<dyn TerminalRun>, ProviderError> {
            Ok(OutputTerminalRun.into_object())
        }
    }

    struct OutputTerminalRun;

    impl TerminalRun for OutputTerminalRun {
        fn pid(&self) -> i64 {
            18
        }

        fn read(&self, dst: &mut [u8], _timeout_ms: i64) -> Result<i64, ProviderError> {
            let output = b"retry\nretry\n";
            dst[..output.len()].copy_from_slice(output);
            Ok(output.len() as i64)
        }

        fn write(&self, _data: &[u8]) -> Result<(), ProviderError> {
            Ok(())
        }

        fn resize(&self, _rows: i64, _cols: i64) -> Result<(), ProviderError> {
            Ok(())
        }

        fn kill(&self) -> Result<(), ProviderError> {
            Ok(())
        }

        fn exit_status(&self, _timeout_ms: i64) -> Result<Value, ProviderError> {
            ExitInfo::default().to_value().map_err(|error| {
                ProviderError::new(guatiao::Status::GUATIAO_ERR_INTERNAL, &error.to_string())
            })
        }
    }
}
