// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The one module the web page loads. A `cdylib` exports its dependencies'
//! `extern "C"` functions, so linking the three crates is all it takes.

#![cfg(target_family = "wasm")]

use guatiao as _;
use guatiao_intake as _;
use guatiao_serde as _;
