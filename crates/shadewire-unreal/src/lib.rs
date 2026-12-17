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
pub use lower::landscape::LandscapeLayers;
pub use lower::virtual_texture::{
    LandscapeTransform, VIRTUAL_TEXTURE_CHANNELS, VirtualTextureWrite, WriterContext, stored_channels,
    virtual_texture_name, virtual_texture_stub,
};
/// The options and result types of [`to_ir`], re-exported so an Unreal user needs one crate.
pub use shadewire_nodes::{IrOptions, MaterialIr};

use shadewire::Error;

/// The material `material` (by name or path; the document's only one when `None`) of a `shadewire-unreal-graph`
/// document as IR for `options`, with the warnings of what was dropped or approximated. A runtime virtual texture
/// sample is a call of the texture's host stub, `ND_unreal_vt_<asset>` ([`virtual_texture_stub`]).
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

/// [`to_ir`] with `extras` (the ambient occlusion field, as [`to_ir_with_occlusion`]) and, for the primitives of
/// `writer`, the functions of the virtual textures they draw the material into, in `MaterialIr::functions`: for
/// each, `ND_unreal_vt_<asset>` implemented from the material's Runtime Virtual Texture Output inputs (the channels
/// its material type stores) at the function's `position`, which the material's world position reads are. With
/// `writer.landscape`, texture coordinate 0 is the landscape coordinates of `position`. The normal stays a host
/// read, the writer surface's normal where the host calls the function. `shadewire_mtlx::from_ir_with_functions`
/// writes the material and its functions as one document.
pub fn to_ir_with(
    text: &str,
    material: Option<&str>,
    options: &IrOptions,
    extras: Extras,
    writer: Option<&WriterContext>,
) -> Result<MaterialIr, Error> {
    let doc = document::parse(text)?;
    let material = document::pick_material(&doc, material)?;
    lower::lower_with(&doc, material, options, extras, writer)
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
    writer: Option<&WriterContext>,
) -> Result<MaterialIr, Error> {
    let doc = document::parse(text)?;
    let material = document::pick_material(&doc, material)?;
    lower::lower_with_layers(&doc, material, options, extras, Some(layers), writer)
}
