//! Unreal Engine material graphs as Shadewire IR: the `shadewire-unreal-graph` document the Unreal plugin writes,
//! parsed and lowered through `shadewire-nodes`.
#![doc(
    html_logo_url = "https://raw.githubusercontent.com/rdeioris/shadewire/main/assets/logo/shadewire-mark.svg",
    html_favicon_url = "https://raw.githubusercontent.com/rdeioris/shadewire/main/assets/logo/png/shadewire-mark-64.png"
)]

pub mod document;
pub mod lower;

pub use document::material_names;
/// The options and result types of [`to_ir`], re-exported so an Unreal user needs one crate.
pub use shadewire_nodes::{IrOptions, MaterialIr};

use shadewire::Error;

/// The material `material` (by name or path; the document's only one when `None`) of a `shadewire-unreal-graph`
/// document as IR for `options`, with the warnings of what was dropped or approximated.
pub fn to_ir(text: &str, material: Option<&str>, options: &IrOptions) -> Result<MaterialIr, Error> {
    let doc = document::parse(text)?;
    let material = document::pick_material(&doc, material)?;
    lower::lower(&doc, material, options)
}

/// [`to_ir`], with the material's ambient occlusion as one more surface field, `occlusion` (a float): the
/// AmbientOcclusion pin clamped to 0..1, as Unreal reads it. For a host that darkens its ambient light by it; a
/// material whose pin is unlinked comes out as from [`to_ir`], without the field.
pub fn to_ir_with_occlusion(text: &str, material: Option<&str>, options: &IrOptions) -> Result<MaterialIr, Error> {
    let doc = document::parse(text)?;
    let material = document::pick_material(&doc, material)?;
    lower::lower_with_occlusion(&doc, material, options)
}
