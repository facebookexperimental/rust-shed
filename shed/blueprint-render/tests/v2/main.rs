/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

mod v2_api;
mod v2_contract;
mod v2_layout;
mod v2_mutations;
mod v2_quality;
mod v2_scene;
mod v2_svg;

/// Directory holding the fixtures and goldens.
fn test_dir() -> String {
    let package = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR should be set");
    format!("{package}/tests")
}
