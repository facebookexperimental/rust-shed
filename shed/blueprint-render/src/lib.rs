/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

//! Offline Blueprint document validation, layout, and rendering.
//!
//! ```
//! use blueprint_render::ValidatedDocument;
//! use blueprint_render::svg::SvgOptions;
//!
//! let document = ValidatedDocument::from_json(
//!     r#"{
//!         "$schema": "blueprint/v2.0.0",
//!         "id": "checkout",
//!         "title": "Checkout",
//!         "nodes": {
//!             "api": {"type": "service", "variant": "api", "label": "Checkout API"},
//!             "orders": {"type": "datastore", "variant": "database", "label": "Orders"}
//!         },
//!         "relationships": {
//!             "save-order": {"from": "api", "to": "orders", "type": "write"}
//!         }
//!     }"#,
//! )?;
//!
//! let svg = document.render_svg(&SvgOptions::default())?;
//! assert!(svg.contains("Checkout API"));
//! # Ok::<(), blueprint_render::BlueprintError>(())
//! ```

pub mod api;
pub mod diagnostics;
pub mod document;
mod icons;
pub mod layout;
pub mod mutations;
pub mod scene;
mod shape;
pub mod svg;
mod text;
mod utils;
#[cfg(feature = "wasm")]
mod wasm;

pub use api::BlueprintError;
pub use api::ValidatedDocument;
#[cfg(feature = "wasm")]
pub use wasm::*;
