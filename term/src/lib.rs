// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! The terminal itself, without any OS call: bytes in, cells out.
#![forbid(unsafe_code)]

pub mod cell;
pub mod input;
pub mod keys;
pub mod parser;
pub mod vt;

pub use cell::*;
pub use keys::{Key, KeyModes, Kind};
pub use vt::{History, Vt};
