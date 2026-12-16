//! Unreal Engine material graphs as Shadewire IR: the `shadewire-unreal-graph` document the Unreal plugin writes,
//! parsed and lowered through `shadewire-nodes`.
#![doc(
    html_logo_url = "https://raw.githubusercontent.com/rdeioris/shadewire/main/assets/logo/shadewire-mark.svg",
    html_favicon_url = "https://raw.githubusercontent.com/rdeioris/shadewire/main/assets/logo/png/shadewire-mark-64.png"
)]

pub mod document;
pub mod lower;

pub use document::material_names;
pub use lower::Extras;
pub use lower::fallback::{
    VIRTUAL_TEXTURE_CHANNELS, VIRTUAL_TEXTURE_PREFIX, parse_virtual_texture_geomprop, virtual_texture_geomprop,
};
pub use lower::landscape::LandscapeLayers;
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

/// [`to_ir`] with `extras`: the ambient occlusion field (as [`to_ir_with_occlusion`]) and what the material writes
/// into runtime virtual textures (`Extras::virtual_texture_output`), for a host that answers other materials'
/// virtual texture samples (the geomprops [`virtual_texture_geomprop`] names) with them.
pub fn to_ir_with(
    text: &str,
    material: Option<&str>,
    options: &IrOptions,
    extras: Extras,
) -> Result<MaterialIr, Error> {
    let doc = document::parse(text)?;
    let material = document::pick_material(&doc, material)?;
    lower::lower_with(&doc, material, options, extras)
}

/// [`to_ir_with`], with the landscape's paint layers read from their images (`layers`, from the layer export's
/// `landscape.json`: [`LandscapeLayers::parse`]) instead of the geomprops `landscape_layer_<name>`: a document that
/// needs no host for them, such as a MaterialX file. The images are read at texture coordinate 0, which on a
/// landscape holds its landscape space coordinates.
pub fn to_ir_with_layers(
    text: &str,
    material: Option<&str>,
    options: &IrOptions,
    extras: Extras,
    layers: &LandscapeLayers,
) -> Result<MaterialIr, Error> {
    let doc = document::parse(text)?;
    let material = document::pick_material(&doc, material)?;
    lower::lower_with_layers(&doc, material, options, extras, Some(layers))
}
