//! Expressions with no meaning outside Unreal, or none here yet: a warning and a neutral value.

use shadewire::{ContextRead, Error, NodeId, Type, Value};

use super::{Lowerer, short};
use crate::document::Expression;

/// Expressions whose neutral value is one (depths and fades read as fully visible, far away).
const ONE: [&str; 6] =
    ["SceneDepth", "PixelDepth", "DepthFade", "DistanceToNearestSurface", "PixelDepthOffset", "AmbientOcclusion"];

pub fn neutral(l: &mut Lowerer, f: usize, x: &Expression) -> Result<NodeId, Error> {
    let o = l.origin(f, x);
    let class = short(&x.class);
    if class == "Custom" {
        let width = match x.text("OutputType").unwrap_or("CMOT_Float1") {
            "CMOT_Float2" => 2,
            "CMOT_Float3" => 3,
            "CMOT_Float4" => 4,
            _ => 1,
        };
        l.warn(f, x, "Custom HLSL replaced by 0");
        return Ok(l.zero(width, &o));
    }
    let value = if ONE.contains(&class) { 1.0 } else { 0.0 };
    l.warn(f, x, format!("not supported, read as {value}"));
    Ok(l.k(value, &o))
}

/// The width of each output of a runtime virtual texture sample: BaseColor, Specular, Roughness, Normal,
/// WorldHeight, Mask, Displacement, Mask4.
pub const VIRTUAL_TEXTURE_OUTPUTS: [usize; 8] = [3, 1, 1, 3, 1, 1, 1, 4];

/// The sample outputs, in order, which are also the names of the Runtime Virtual Texture Output's inputs.
pub const VIRTUAL_TEXTURE_CHANNELS: [&str; 8] =
    ["BaseColor", "Specular", "Roughness", "Normal", "WorldHeight", "Mask", "Displacement", "Mask4"];

/// Prefix of the geomprops a runtime virtual texture sample reads (see [`virtual_texture_geomprop`]).
pub const VIRTUAL_TEXTURE_PREFIX: &str = "unreal_rvt_";

/// The geomprop that output `channel` (one of [`VIRTUAL_TEXTURE_CHANNELS`]) of a sample of the runtime virtual
/// texture at `texture` (an asset path, `/Game/RVT/RVT_Env.RVT_Env`) reads: `unreal_rvt_<channel>_<asset name>`,
/// the asset's object name with anything but letters, digits and `_` made `_`.
pub fn virtual_texture_geomprop(texture: &str, channel: &str) -> String {
    let object = texture.rsplit(['/', '.']).next().unwrap_or(texture);
    let name: String = object.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    format!("{VIRTUAL_TEXTURE_PREFIX}{channel}_{name}")
}

/// A geomprop [`virtual_texture_geomprop`] names, split into its channel and asset name.
pub fn parse_virtual_texture_geomprop(geomprop: &str) -> Option<(&'static str, &str)> {
    let rest = geomprop.strip_prefix(VIRTUAL_TEXTURE_PREFIX)?;
    let (channel, asset) = rest.split_once('_')?;
    let channel = VIRTUAL_TEXTURE_CHANNELS.iter().find(|c| **c == channel)?;
    Some((channel, asset))
}

/// The outputs a runtime virtual texture of material type `ty` (its `MaterialType`) stores; all of them for a type
/// this does not know.
fn stored_channels(ty: Option<&str>) -> &'static [&'static str] {
    match ty {
        Some("BaseColor") => &["BaseColor"],
        Some("BaseColor_Normal_Roughness") => &["BaseColor", "Normal", "Roughness"],
        Some("BaseColor_Normal_Specular") | Some("BaseColor_Normal_Specular_YCoCg") => {
            &["BaseColor", "Normal", "Specular", "Roughness"]
        }
        Some("BaseColor_Normal_Specular_Mask_YCoCg") => &["BaseColor", "Normal", "Specular", "Roughness", "Mask"],
        Some("WorldHeight") => &["WorldHeight"],
        Some("Displacement") => &["Displacement"],
        Some("Mask4") => &["Mask4"],
        _ => &VIRTUAL_TEXTURE_CHANNELS,
    }
}

/// A runtime virtual texture is rendered by the scene that holds it (a landscape writing its material into it), so
/// there is none in the graph. A material that writes one (a Runtime Virtual Texture Output) and samples one is a
/// landscape drawn from its own virtual texture: at a pixel, the sample reads back what the material writes there,
/// so each output is the matching input of the material's output node (0 where it writes nothing), at full
/// resolution where Unreal reads the texture's. Any other sample reads each output the texture's material type
/// stores as the geomprop [`virtual_texture_geomprop`] names (0 by default), for the host to answer with what the
/// landscape writes into that texture at the shading point's world XY: the landscape material's Runtime Virtual
/// Texture Output inputs there (`crate::to_ir_with` `virtual_texture_output`), as Unreal's sample gives them
/// (Unreal's world space, WorldHeight in centimetres, unpacked). Outputs the type does not store read 0. A host
/// without them gets 0 everywhere: materials that blend toward the virtual texture by height
/// (`WorldPosition.z - WorldHeight`) then take their own side above the world origin.
pub fn virtual_texture(l: &mut Lowerer, f: usize, x: &Expression, out: usize) -> Result<NodeId, Error> {
    let o = l.origin(f, x);
    let texture = x.text("VirtualTexture").unwrap_or("").to_string();
    let width = VIRTUAL_TEXTURE_OUTPUTS.get(out).copied().unwrap_or(1);
    let channel = VIRTUAL_TEXTURE_CHANNELS.get(out).copied().unwrap_or("");
    let writer = l.frames[0].exprs.values().copied().find(|e| short(&e.class) == "RuntimeVirtualTextureOutput");
    if let Some(writer) = writer {
        l.warn(
            f,
            x,
            format!(
                "reads the virtual texture {texture} as what the material's own Runtime Virtual Texture Output writes"
            ),
        );
        return match writer.input(channel).and_then(|i| i.from.clone().map(|from| (from, i.mask))) {
            Some((from, mask)) => {
                let value = l.link(0, &from, mask)?;
                l.cast(value, width, &o)
            }
            None => Ok(l.zero(width, &o)),
        };
    }
    if !stored_channels(x.text("MaterialType")).contains(&channel) || texture.is_empty() {
        return Ok(l.zero(width, &o));
    }
    let linked =
        ["Coordinates", "World Position", "WorldPosition"].iter().any(|n| x.input(n).is_some_and(|i| i.from.is_some()));
    if linked {
        l.warn(f, x, "its coordinates are read at the shading point, not where they are linked");
    }
    let name = virtual_texture_geomprop(&texture, channel);
    l.warn(f, x, format!("the runtime virtual texture {texture}'s {channel} reads the geomprop {name} (0 by default)"));
    let (ty, zero) = match width {
        1 => (Type::Float, Value::Float(0.0)),
        3 => (Type::Vector3, Value::Vector3([0.0; 3])),
        _ => (Type::Vector4, Value::Vector4([0.0; 4])),
    };
    l.e.geomprop_defaults.entry(name.clone()).or_insert(zero);
    Ok(l.e.context(ContextRead::GeomProp { name, ty }, &o))
}
