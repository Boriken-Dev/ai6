// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A bench: a machine with programs, terminals, files and a screen, for the tests of Theaters over loaded sources. Its
//! programs and files are those of the machine the test runs on. It asks for a token, and writes down each one it was
//! given.

use std::io::Write as _;

use bohio::access::{Native, NativeSettings};
use bohio_api::guatiao::library::{Object, ProviderError};
use bohio_api::guatiao::{FromValue, Provider, Schema, Status, ToValue};
use bohio_api::model::{
    DisplayModel, ExecStart, FrameHeader, RectModel, SourceInfo, StateModel, TerminalOpen,
};
use bohio_api::{
    DesktopSession, DesktopSource, Directory, ExecSource, FilesSource, Process, Terminal,
    TerminalSource, vocab,
};

const SCREEN: FrameHeader = FrameHeader {
    width: 4,
    height: 2,
};

/// The settings of the bench.
#[derive(Debug, Clone, Default, ToValue, FromValue, Schema)]
#[map(crate = ::bohio_api::guatiao)]
pub struct BenchSettings {
    /// Where the bench is.
    pub address: Option<String>,
    /// What it is opened with.
    #[schema(title = "Token", sensitive)]
    pub token: Option<String>,
    /// The file each token the bench was given is added to, a line each.
    pub log: Option<String>,
    /// The token the bench opens for, any when absent. A refusal quotes the one it was given.
    pub opens_for: Option<String>,
}

/// The bench.
#[derive(Default, Provider)]
#[provider(
    TerminalSource,
    DesktopSource,
    ExecSource,
    FilesSource,
    id = "bench",
    name = "bench",
    crate = ::bohio_api::guatiao,
    config = BenchSettings
)]
pub struct Bench {
    machine: Native,
    settings: BenchSettings,
}

impl TryFrom<BenchSettings> for Bench {
    type Error = ProviderError;

    fn try_from(settings: BenchSettings) -> Result<Self, Self::Error> {
        Ok(Self {
            machine: Native::try_from(NativeSettings::default())?,
            settings,
        })
    }
}

impl Bench {
    fn enter(&self) -> Result<(), ProviderError> {
        let refuse = |why: String| ProviderError::new(Status::GUATIAO_ERR_REFUSED, &why);
        let token = self.settings.token.as_deref().unwrap_or("none");
        if let Some(log) = &self.settings.log {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)
                .and_then(|mut log| log.write_all(format!("{token}\n").as_bytes()))
                .map_err(|error| refuse(error.to_string()))?;
        }
        match self.settings.opens_for.as_deref() {
            Some(wanted) if wanted != token => {
                Err(refuse(format!("the bench does not open for {token}")))
            }
            _ => Ok(()),
        }
    }
}

impl TerminalSource for Bench {
    fn describe(&self) -> Result<SourceInfo, ProviderError> {
        TerminalSource::describe(&self.machine)
    }

    fn open(&self, mut request: TerminalOpen) -> Result<Object<dyn Terminal>, ProviderError> {
        self.enter()?;
        // The machine a source reaches looks a program up on its own `PATH`; the node that asks has none to give.
        request.path = std::env::var("PATH").ok();
        TerminalSource::open(&self.machine, request)
    }
}

impl ExecSource for Bench {
    fn describe(&self) -> Result<SourceInfo, ProviderError> {
        ExecSource::describe(&self.machine)
    }

    fn start(&self, request: ExecStart) -> Result<Object<dyn Process>, ProviderError> {
        self.enter()?;
        self.machine.start(request)
    }
}

impl FilesSource for Bench {
    fn describe(&self) -> Result<SourceInfo, ProviderError> {
        FilesSource::describe(&self.machine)
    }

    fn open_dir(&self, path: &str) -> Result<Object<dyn Directory>, ProviderError> {
        self.enter()?;
        FilesSource::open_dir(&self.machine, path)
    }
}

impl DesktopSource for Bench {
    fn describe(&self) -> Result<SourceInfo, ProviderError> {
        Ok(SourceInfo::new(
            "bench",
            &[vocab::desktop::CAPTURE],
            &[vocab::desktop::INPUT, vocab::desktop::CLIPBOARD],
        ))
    }

    fn open(&self) -> Result<Object<dyn DesktopSession>, ProviderError> {
        self.enter()?;
        Ok(Screen.into_object())
    }
}

/// A grey screen that never changes.
struct Screen;

impl DesktopSession for Screen {
    fn state(&self) -> Result<StateModel, ProviderError> {
        Ok(StateModel {
            active: true,
            displays: vec![DisplayModel {
                id: "bench".to_owned(),
                primary: true,
                width: SCREEN.width,
                height: SCREEN.height,
                scale: 1.0,
                ..DisplayModel::default()
            }],
            ..StateModel::default()
        })
    }

    fn frame_size(
        &self,
        _display: &str,
        region: Option<RectModel>,
    ) -> Result<FrameHeader, ProviderError> {
        Ok(region.map_or(SCREEN, |region| FrameHeader {
            width: region.width,
            height: region.height,
        }))
    }

    fn capture(
        &self,
        display: &str,
        region: Option<RectModel>,
        dst: &mut [u8],
    ) -> Result<FrameHeader, ProviderError> {
        dst.fill(0x7f);
        self.frame_size(display, region)
    }
}

bohio_api::guatiao::providers!(Bench);
